//! The UI holds the only result receiver. Dropping it cancels DNS, connects,
//! reads, writes and backoff without waiting for the network on the UI thread.
use super::SyncEndpoint;
use super::{diagnostics, Channel, Composition};
use crate::maze::MazeSample;
use cg_maze_auth::Credential;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    time::{sleep, timeout, Instant},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message},
};
use uuid::Uuid;

#[cfg(test)]
mod auth_tests;
mod delta;
mod packed;

// Discard the remote overlay after two missed heartbeats, including when a
// network path silently stops forwarding packets without closing TCP.
const PING_INTERVAL: Duration = Duration::from_secs(12);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const CREDIT_HEADER: &str = "x-heimowan-contributions";
const JUMP_HEADER: &str = "x-heimowan-jumps";
const DELTA_HEADER: &str = "x-heimowan-deltas";
const PACKED_HEADER: &str = "x-heimowan-packed";

#[derive(Clone)]
struct Reading {
    sample: Arc<MazeSample>,
    // A newer sample may replace a forced read before the network worker runs.
    // Keeping the counter on the watch value preserves that request.
    recheck: u64,
}

fn wire_sample(samples: &mut watch::Receiver<Reading>, jumps: bool) -> Reading {
    let mut reading = samples.borrow_and_update().clone();
    let sample = &mut reading.sample;
    if !jumps && sample.cells.contains('J') {
        // Mask only the outbound copy. Local evidence and the map stay intact.
        let cells = sample.cells.replace('J', "?");
        Arc::make_mut(sample).cells = cells;
    }
    reading
}

#[derive(Default, Clone)]
pub(super) struct Report {
    pub cid: Uuid,
    pub stream: Arc<()>,
    pub instance: Option<Uuid>,
    pub generation: u64,
    pub revision: u64,
    pub status: String,
    pub grid: Option<Arc<MazeSample>>,
    pub reread: bool,
}

pub(super) struct Worker {
    pub channel: Channel,
    input: watch::Sender<Reading>,
    pub output: watch::Receiver<Report>,
    pub jobs: watch::Sender<Option<Composition>>,
}

async fn compose(mut requests: watch::Receiver<Option<Composition>>) {
    while requests.changed().await.is_ok() {
        // Release the watch read lock before scanning the grid. The UI can
        // replace the queued work even while a previous layer is being built.
        let job = requests.borrow_and_update().clone();
        if let Some(job) = job {
            job.run();
        }
    }
}

impl Worker {
    // A manually driven inbox and composition queue for frame-by-frame tests.
    #[cfg(test)]
    pub(super) fn simulated(channel: Channel, sample: MazeSample) -> (Self, watch::Sender<Report>) {
        let (input, _) = watch::channel(Reading {
            sample: Arc::new(sample),
            recheck: 0,
        });
        let (reports, output) = watch::channel(Report::default());
        let (jobs, _) = watch::channel(None);
        (
            Self {
                channel,
                input,
                output,
                jobs,
            },
            reports,
        )
    }

    pub fn current(&self) -> Arc<MazeSample> {
        Arc::clone(&self.input.borrow().sample)
    }

    pub fn submit(&self, sample: Arc<MazeSample>, force: bool) {
        self.input.send_modify(|reading| {
            reading.sample = sample;
            reading.recheck += u64::from(force);
        });
    }

    pub fn start(
        endpoint: SyncEndpoint,
        channel: Channel,
        character: String,
        initial: Arc<MazeSample>,
    ) -> std::io::Result<Self> {
        let (input, samples) = watch::channel(Reading {
            sample: initial,
            recheck: 0,
        });
        let (reports, output) = watch::channel(Report {
            status: "正在连接".into(),
            ..Default::default()
        });
        let (jobs, requests) = watch::channel(None);
        let scope = channel.clone();
        std::thread::Builder::new()
            .name("maze-sync".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    sync_log!("worker_failed reason=runtime");
                    reports.send_replace(Report {
                        status: "无法初始化联机服务，请关闭共享后重试".into(),
                        ..Default::default()
                    });
                    return;
                };
                runtime.block_on(async {
                    tokio::select! {
                        _ = reports.closed() => {}
                        _ = run(endpoint, &scope, &character,samples, &reports) => {}
                        _ = compose(requests) => {}
                    }
                });
                runtime.shutdown_background();
            })?;
        Ok(Self {
            channel,
            input,
            output,
            jobs,
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply {
    Snapshot {
        code: Option<Uuid>,
        skip_known: Option<bool>,
        instance: Uuid,
        generation: u64,
        revision: u64,
        sample: MazeSample,
    },
    Delta(delta::Delta),
    Pending {
        code: Option<Uuid>,
        reason: String,
    },
    Reset,
    Error {
        reason: String,
    },
}

enum Failure {
    Retry,
    Resync,
    Reject(&'static str),
}

async fn run(
    endpoint: SyncEndpoint,
    channel: &Channel,
    character: &str,
    mut samples: watch::Receiver<Reading>,
    reports: &watch::Sender<Report>,
) {
    let Some(url) = endpoint.url() else {
        reports.send_replace(Report {
            status: "此版本未配置联机服务".into(),
            ..Default::default()
        });
        return;
    };
    let credential = match endpoint {
        // Only local, in-process wire fixtures can omit the challenge.
        #[cfg(test)]
        SyncEndpoint::Loopback(_) => None,
        #[cfg(test)]
        SyncEndpoint::SignedLoopback(_) => {
            // Match the disposable issuer in the server's tests/common. Never use a release key.
            let value = cg_maze_auth::issue(&[1u8; 32].into(), &[2u8; 32].into());
            Some(Credential::parse(&value).expect("test release credential"))
        }
        SyncEndpoint::Public => {
            let Some(key) = option_env!("HEIMOWAN_MAZE_CREDENTIAL").and_then(Credential::parse)
            else {
                reports.send_replace(Report {
                    status: "此版本没有有效的联机凭证，请使用官方发行版".into(),
                    ..Default::default()
                });
                return;
            };
            Some(key)
        }
    };
    let mut delay = 1;
    let mut last_resync: Option<Instant> = None;
    loop {
        sync_log!("connect tls={}", url.starts_with("wss://"));
        let failure = connect(
            &url,
            credential.as_ref(),
            channel,
            character,
            &mut samples,
            reports,
        )
        .await;
        if matches!(failure, Failure::Retry) && reports.borrow().grid.is_some() {
            // A previous outage shouldn't delay recovery from a new disconnect.
            delay = 1;
        }
        let status = match failure {
            Failure::Reject(message) => message,
            Failure::Retry => "联机暂不可用，后台自动重试",
            Failure::Resync => "地图版本不一致，正在重新同步",
        };
        reports.send_replace(Report {
            status: status.into(),
            ..Default::default()
        });
        if matches!(failure, Failure::Reject(_)) {
            sync_log!("stopped reason={status:?}");
            return;
        }
        if matches!(failure, Failure::Resync)
            && last_resync
                .replace(Instant::now())
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
        {
            // Restart from native data immediately, independent of earlier TCP
            // failures. Repeated resync loops still use the ordinary backoff.
            delay = 1;
            continue;
        }
        sync_log!("retry delay_s={delay}");
        sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(15);
    }
}

fn hello(channel: &Channel, character: Option<&str>, sample: &MazeSample) -> String {
    // Keep the full line label expected by earlier sync clients.
    let line = if channel.line.is_empty() {
        channel.server.clone()
    } else {
        format!("{} {}", channel.server, channel.line)
    };
    let mut message = json!({"mode":"public","server":channel.server,"line":line,"sample":sample});
    if let Some(name) = character {
        message["character"] = json!(name);
    }
    message.to_string()
}

#[derive(Default)]
struct Connection {
    cid: Uuid,
    uploads: u64,
    skipped: u64,
    patches: u64,
    snapshots: u64,
    deltas: u64,
    packed: u64,
    sent: u64,
    received: u64,
}
impl Drop for Connection {
    fn drop(&mut self) {
        sync_log!(
            "ws_close cid={} uploads={} upload_deltas={} snapshots={} deltas={} sent_bytes={} received_bytes={} skipped_known={} packed_frames={}",
            self.cid, self.uploads, self.patches, self.snapshots, self.deltas, self.sent, self.received, self.skipped, self.packed
        );
    }
}

async fn connect(
    url: &str,
    credential: Option<&Credential>,
    channel: &Channel,
    character: &str,
    samples: &mut watch::Receiver<Reading>,
    reports: &watch::Sender<Report>,
) -> Failure {
    let limits = WebSocketConfig::default()
        .max_frame_size(Some(280_000))
        .max_message_size(Some(280_000));
    let Ok(mut request) = url.into_client_request() else {
        return Failure::Reject("联机初始化失败");
    };
    for header in [JUMP_HEADER, CREDIT_HEADER, DELTA_HEADER, PACKED_HEADER] {
        request.headers_mut().insert(header, "1".parse().unwrap());
    }
    let started = Instant::now();
    sync_log!("handshake");
    let (mut socket, response) = match timeout(
        Duration::from_secs(8),
        connect_async_with_config(request, Some(limits), false),
    )
    .await
    {
        Err(_) => {
            sync_log!("connect_failed reason=timeout");
            return Failure::Retry;
        }
        Ok(Err(e)) => {
            sync_log!("connect_failed reason={}", diagnostics::transport_error(&e));
            return Failure::Retry;
        }
        Ok(Ok(connected)) => connected,
    };
    if let Some(credential) = credential {
        let Some(proof) = response
            .headers()
            .get("x-heimowan-challenge")
            .and_then(|value| value.to_str().ok())
            .and_then(|challenge| credential.response(challenge))
        else {
            return Failure::Reject("联机服务未提供有效的身份验证请求");
        };
        let result = timeout(Duration::from_secs(5), async {
            socket.send(Message::text(proof)).await.ok()?;
            let Message::Text(text) = socket.next().await?.ok()? else {
                return None;
            };
            serde_json::from_str::<serde_json::Value>(&text).ok()
        })
        .await;
        match result {
            Ok(Some(reply)) if reply == json!({"type":"auth_ok"}) => {}
            Err(_) | Ok(None) => return Failure::Retry,
            _ => return Failure::Reject("联机凭证未获授权，请更新至官方发行版"),
        }
    }
    // Older servers omit the correlation header. Keep compatibility without logging raw headers.
    let cid = response
        .headers()
        .get("x-heimowan-connection")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_default();
    let mut connection = Connection {
        cid,
        ..Default::default()
    };
    let jumps = response
        .headers()
        .get(JUMP_HEADER)
        .is_some_and(|v| v == "1");
    let credit = response
        .headers()
        .get(CREDIT_HEADER)
        .is_some_and(|v| v == "1");
    let deltas = jumps
        && response
            .headers()
            .get(DELTA_HEADER)
            .is_some_and(|v| v == "1");
    let packed = deltas
        && response
            .headers()
            .get(PACKED_HEADER)
            .is_some_and(|v| v == "1");
    let name = (credit && !character.is_empty()).then_some(character);
    sync_log!(
        "ws_open cid={cid} elapsed_ms={} jumps={jumps} deltas={deltas} packed={packed} credit={credit} named={}",
        started.elapsed().as_millis(),
        name.is_some()
    );
    let mut observed = wire_sample(samples, jumps);
    let mut native = Arc::clone(&observed.sample);
    let mut skip_instance = None;
    let mut report = Report {
        cid,
        ..Default::default()
    };
    let mut seq = 0u64;
    let mut additions = 0;
    let mut outgoing = Some(Message::text(hello(channel, name, &native)));
    let mut ping = Instant::now() + PING_INTERVAL;
    let mut deadline = Instant::now() + Duration::from_secs(10);
    let mut ready = false;
    loop {
        if let Some(message) = outgoing.take() {
            let data = message.is_text();
            let bytes = message.len();
            match timeout(Duration::from_secs(5), socket.send(message)).await {
                Ok(Ok(())) if data => {
                    connection.uploads += 1;
                    connection.sent += bytes as u64;
                    connection.patches += u64::from(additions != 0);
                    if seq == 0
                        || seq.is_multiple_of(64)
                        || (additions != 0 && connection.patches == 1)
                    {
                        sync_log!(
                            "upload cid={cid} seq={seq} map={} size={}x{} bytes={bytes} changes={additions} {}",
                            native.map, native.width, native.height, diagnostics::cell_counts(&native.cells)
                        );
                    }
                }
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    sync_log!(
                        "send_failed cid={cid} seq={seq} reason={}",
                        diagnostics::transport_error(&e)
                    );
                    return Failure::Retry;
                }
                Err(_) => {
                    sync_log!("send_timeout cid={cid} seq={seq}");
                    return Failure::Retry;
                }
            }
        }
        let packet = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {sync_log!("receive_timeout cid={cid} ready={ready}");return Failure::Retry;},
            _ = tokio::time::sleep_until(ping) => {
                ping = Instant::now() + PING_INTERVAL;
                outgoing = Some(Message::Ping(Default::default()));
                continue;
            }
            changed = samples.changed(), if ready => {
                if changed.is_err() {
                    sync_log!("input_closed cid={cid}");
                    return Failure::Retry;
                }
                let next = wire_sample(samples, jumps);
                let mut recheck = next.recheck != observed.recheck;
                let permitted = skip_instance.is_some() && skip_instance == report.instance;
                let deferred = !Arc::ptr_eq(&observed.sample, &native);
                if !recheck && (permitted || deferred) {
                    if let Some(shared) = &report.grid {
                        match delta::classify(&observed.sample, &next.sample, shared) {
                            delta::Observation::Covered if permitted => {
                                observed = next;
                                connection.skipped += 1;
                                continue;
                            }
                            delta::Observation::Recheck => recheck = true,
                            _ => {}
                        }
                    }
                }
                observed = next;
                seq += 1;
                let (update, count) = delta::update(deltas && !recheck, report.instance, seq, &native, &observed.sample);
                native = Arc::clone(&observed.sample);
                additions = count;
                outgoing = Some(Message::text(update));
                continue;
            }
            incoming = socket.next() => incoming,
        };
        const INVALID: Failure = Failure::Reject("服务返回无效地图，已停止同步");
        let (reply, bytes, binary) = match packet {
            Some(Ok(Message::Text(text))) => {
                let Ok(reply) = serde_json::from_str::<Reply>(&text) else {
                    sync_log!("invalid_reply cid={cid} bytes={}", text.len());
                    if serde_json::from_str::<serde_json::Value>(&text)
                        .is_ok_and(|value| value["type"] == "delta")
                    {
                        return Failure::Resync;
                    }
                    return INVALID;
                };
                (reply, text.len(), false)
            }
            Some(Ok(Message::Binary(frame))) => {
                if !packed {
                    sync_log!("packed_resync cid={cid} reason=not_negotiated");
                    return Failure::Resync;
                }
                match packed::decode(&frame, &native) {
                    Ok(reply) => (reply, frame.len(), true),
                    Err(reason) => {
                        sync_log!(
                            "packed_resync cid={cid} reason={reason} bytes={}",
                            frame.len()
                        );
                        return Failure::Resync;
                    }
                }
            }
            Some(Ok(Message::Pong(_) | Message::Ping(_))) if ready => {
                sync_log!(
                    "heartbeat cid={cid} seq={seq} revision={} sent_bytes={} received_bytes={} skipped_known={} packed_frames={}",
                    report.revision,
                    connection.sent,
                    connection.received,
                    connection.skipped,
                    connection.packed
                );
                deadline = Instant::now() + IDLE_TIMEOUT;
                continue;
            }
            Some(Err(e)) => {
                sync_log!(
                    "receive_failed cid={cid} reason={}",
                    diagnostics::transport_error(&e)
                );
                return Failure::Retry;
            }
            Some(Ok(Message::Close(frame))) => {
                sync_log!(
                    "peer_closed cid={cid} code={:?}",
                    frame.map(|f| u16::from(f.code))
                );
                return Failure::Retry;
            }
            _ => {
                sync_log!("disconnected cid={cid}");
                return Failure::Retry;
            }
        };
        connection.received += bytes as u64;
        ready = true;
        deadline = Instant::now() + IDLE_TIMEOUT;
        let invitation = match reply {
            Reply::Snapshot {
                code: room,
                skip_known,
                instance: id,
                generation,
                revision: rev,
                sample,
            } => {
                if id.is_nil()
                    || rev == 0
                    || generation == 0
                    || !super::valid_grid(&native, &sample)
                {
                    sync_log!("invalid_snapshot cid={cid} instance={id} generation={generation} revision={rev} size={}x{}",sample.width,sample.height);
                    return if binary { Failure::Resync } else { INVALID };
                }
                let same = report.instance == Some(id);
                if same && report.generation != generation {
                    sync_log!("delta_resync cid={cid} reason=wrong_generation");
                    return Failure::Resync;
                }
                if same && rev < report.revision {
                    sync_log!(
                        "stale_snapshot cid={cid} revision={rev} current={}",
                        report.revision
                    );
                    continue;
                }
                connection.snapshots += 1;
                if !same || connection.snapshots.is_multiple_of(64) {
                    sync_log!(
                        "snapshot cid={cid} instance={id} generation={generation} revision={rev} {}",
                        diagnostics::cell_counts(&sample.cells)
                    );
                }
                if !same {
                    report.stream = Arc::new(());
                }
                skip_instance =
                    (deltas && skip_known == Some(true) && (same || report.instance.is_none()))
                        .then_some(id);
                report.revision = rev;
                report.instance = Some(id);
                report.generation = generation;
                report.reread = false;
                report.status = format!("已同步 · 第 {generation} 版");
                if !jumps {
                    report.status.push_str(" · 服务端未启用跳转点同步");
                }
                if name.is_none() {
                    report.status.push_str(" · 未记录贡献");
                }
                report.grid = Some(Arc::new(sample));
                room
            }
            Reply::Delta(patch) => {
                if !deltas {
                    sync_log!("delta_resync cid={cid} reason=not_negotiated");
                    return Failure::Resync;
                }
                let count = match patch.apply(&mut report, &native) {
                    Ok(count) => count,
                    Err(reason) => {
                        sync_log!(
                            "delta_resync cid={cid} revision={} reason={reason}",
                            report.revision
                        );
                        return Failure::Resync;
                    }
                };
                connection.deltas += 1;
                if connection.deltas == 1 || connection.deltas.is_multiple_of(64) {
                    sync_log!(
                        "delta cid={cid} revision={} changes={count} bytes={}",
                        report.revision,
                        bytes
                    );
                }
                None
            }
            Reply::Pending { code: room, reason } => {
                skip_instance = None;
                report = Report {
                    cid,
                    ..Default::default()
                };
                report.reread = matches!(reason.as_str(), "terrain" | "dimensions" | "stairs");
                sync_log!(
                    "pending cid={cid} reason={} reread={}",
                    diagnostics::reason(&reason),
                    report.reread
                );
                report.status = match reason.as_str() {
                    "historical" | "ambiguous_history" => "旧地图，等待本机更新",
                    "terrain" | "dimensions" | "stairs" => "地图可能刷新，正在复核",
                    "isolated_conflict" => "局部地形或出口不一致，暂缓合并",
                    _ => "等待更多共同探索区域",
                }
                .into();
                room
            }
            Reply::Reset => {
                skip_instance = None;
                sync_log!("reset cid={cid} reread=true");
                report = Report {
                    cid,
                    ..Default::default()
                };
                report.status = "迷宫已刷新，重新核对中".into();
                report.reread = true;
                None
            }
            Reply::Error { reason } => {
                sync_log!(
                    "server_error cid={cid} reason={}",
                    diagnostics::reason(&reason)
                );
                return match reason.as_str() {
                    "delta_resync" => Failure::Resync,
                    "storage_unavailable" => Failure::Retry,
                    "room_full" | "rooms_full" | "rate_limited" => Failure::Retry,
                    _ => Failure::Reject("服务拒绝同步，请检查联机设置"),
                };
            }
        };
        if invitation.is_some() {
            sync_log!("invalid_reply cid={cid} reason=unexpected_invitation");
            return INVALID;
        }
        connection.packed += u64::from(binary);
        reports.send_replace(report.clone());
    }
}
