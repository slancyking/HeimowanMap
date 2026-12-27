//! The UI holds the only result receiver. Dropping it cancels DNS, connects,
//! reads, writes and backoff without waiting for the network on the UI thread.
use super::{diagnostics, Channel, Composition};
use crate::maze::MazeSample;
use cg_ui::view_model::ShareConfig;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    time::{sleep, timeout, Instant},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message},
    Connector,
};
use uuid::Uuid;

const CREDIT_HEADER: &str = "x-heimowan-contributions";
const JUMP_HEADER: &str = "x-heimowan-jumps";

// Only the private test build reads an application-local client identity.
// A different endpoint must never receive this identity or trust its CA.
#[cfg(feature = "private-sync")]
fn private_connector(
    endpoint: &str,
    dir: &std::path::Path,
) -> Result<Option<Connector>, Box<dyn std::error::Error>> {
    use rustls::{
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        ClientConfig, RootCertStore,
    };
    use std::fs;
    if !endpoint.starts_with("wss://") || !dir.try_exists()? {
        return Ok(None);
    }
    let expected = fs::read_to_string(dir.join("endpoint.txt"))?;
    if endpoint != expected.trim() {
        return Ok(None);
    }
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(fs::read(dir.join("ca.der"))?))?;
    let cert = CertificateDer::from(fs::read(dir.join("client.der"))?);
    let key = PrivatePkcs8KeyDer::from(fs::read(dir.join("client.key"))?);
    #[allow(
        deprecated,
        reason = "Only the temporary private-sync build uses ring; official builds use Windows TLS"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_client_auth_cert(vec![cert], key.into())?;
    Ok(Some(Connector::Rustls(Arc::new(config))))
}

fn connector_for(_endpoint: &str) -> Result<Option<Connector>, Failure> {
    #[cfg(feature = "private-sync")]
    {
        let path = std::env::current_exe().map_err(|_| Failure::Reject("无法定位测试证书"))?;
        private_connector(_endpoint, &path.with_file_name("maze-test"))
            .map_err(|_| Failure::Reject("请检查助手目录中的 maze-test 测试证书"))
    }
    #[cfg(not(feature = "private-sync"))]
    Ok(None)
}

fn wire_sample(samples: &mut watch::Receiver<Arc<MazeSample>>, jumps: bool) -> Arc<MazeSample> {
    let mut sample = Arc::clone(&samples.borrow_and_update());
    if !jumps && sample.cells.contains('J') {
        // Mask only the outbound copy. Local evidence and the map stay intact.
        let cells = sample.cells.replace('J', "?");
        Arc::make_mut(&mut sample).cells = cells;
    }
    sample
}

#[derive(Default, Clone)]
pub(super) struct Report {
    pub cid: Uuid,
    pub revision: u64,
    pub status: String,
    pub grid: Option<Arc<MazeSample>>,
    pub reread: bool,
}

pub(super) struct Worker {
    pub channel: Channel,
    pub input: watch::Sender<Arc<MazeSample>>,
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
    pub fn start(
        config: ShareConfig,
        channel: Channel,
        character: String,
        initial: Arc<MazeSample>,
    ) -> std::io::Result<Self> {
        let (input, samples) = watch::channel(initial);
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
                        _ = run(&config, &scope, &character,samples, &reports) => {}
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
        instance: Uuid,
        generation: u64,
        revision: u64,
        sample: MazeSample,
    },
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
    Reject(&'static str),
}

async fn run(
    config: &ShareConfig,
    channel: &Channel,
    character: &str,
    mut samples: watch::Receiver<Arc<MazeSample>>,
    reports: &watch::Sender<Report>,
) {
    let mut delay = 1;
    loop {
        sync_log!("connect tls={}", config.endpoint.starts_with("wss://"));
        let failure = connect(config, channel, character, &mut samples, reports).await;
        let status = match failure {
            Failure::Reject(message) => message,
            Failure::Retry => "连接中断，正在重试",
        };
        reports.send_replace(Report {
            status: status.into(),
            ..Default::default()
        });
        if matches!(failure, Failure::Reject(_)) {
            sync_log!("stopped reason={status:?}");
            return;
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

struct Connection(Uuid);
impl Drop for Connection {
    fn drop(&mut self) {
        sync_log!("ws_close cid={}", self.0);
    }
}

async fn connect(
    config: &ShareConfig,
    channel: &Channel,
    character: &str,
    samples: &mut watch::Receiver<Arc<MazeSample>>,
    reports: &watch::Sender<Report>,
) -> Failure {
    let limits = WebSocketConfig::default()
        .max_frame_size(Some(280_000))
        .max_message_size(Some(280_000));
    let Ok(mut request) = config.endpoint.as_str().into_client_request() else {
        return Failure::Reject("请检查联机服务地址");
    };
    request
        .headers_mut()
        .insert(JUMP_HEADER, "1".parse().unwrap());
    request
        .headers_mut()
        .insert(CREDIT_HEADER, "1".parse().unwrap());
    let connector = match connector_for(&config.endpoint) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let started = Instant::now();
    sync_log!("handshake identity={}", connector.is_some());
    let (mut socket, response) = match timeout(
        Duration::from_secs(8),
        connect_async_tls_with_config(request, Some(limits), false, connector),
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
    // Older servers omit the correlation header. Keep compatibility without logging raw headers.
    let cid = response
        .headers()
        .get("x-heimowan-connection")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_default();
    let _connection = Connection(cid);
    let jumps = response
        .headers()
        .get(JUMP_HEADER)
        .is_some_and(|v| v == "1");
    let credit = response
        .headers()
        .get(CREDIT_HEADER)
        .is_some_and(|v| v == "1");
    let name = (credit && !character.is_empty()).then_some(character);
    sync_log!(
        "ws_open cid={cid} elapsed_ms={} jumps={jumps} credit={credit} named={}",
        started.elapsed().as_millis(),
        name.is_some()
    );
    let mut native = wire_sample(samples, jumps);
    let mut instance = None;
    let mut revision = 0;
    let mut seq = 0u64;
    let mut outgoing = Some(Message::text(hello(channel, name, &native)));
    let mut ping = Instant::now() + Duration::from_secs(25);
    let mut deadline = Instant::now() + Duration::from_secs(10);
    let mut ready = false;
    loop {
        if let Some(message) = outgoing.take() {
            let data = message.is_text();
            match timeout(Duration::from_secs(5), socket.send(message)).await {
                Ok(Ok(())) if data => sync_log!(
                    "upload cid={cid} seq={seq} map={} size={}x{} {}",
                    native.map,
                    native.width,
                    native.height,
                    diagnostics::cell_counts(&native.cells)
                ),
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
                ping = Instant::now() + Duration::from_secs(25);
                outgoing = Some(Message::Ping(Default::default()));
                continue;
            }
            changed = samples.changed(), if ready => {
                if changed.is_err() {
                    sync_log!("input_closed cid={cid}");
                    return Failure::Retry;
                }
                native = wire_sample(samples, jumps);
                seq += 1;
                let update = json!({"seq": seq, "instance": instance, "sample": &*native});
                outgoing = Some(Message::text(update.to_string()));
                continue;
            }
            incoming = socket.next() => incoming,
        };
        let text = match packet {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Pong(_) | Message::Ping(_))) if ready => {
                sync_log!("heartbeat cid={cid} revision={revision}");
                deadline = Instant::now() + Duration::from_secs(60);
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
        const INVALID: Failure = Failure::Reject("服务返回无效地图，已停止同步");
        let Ok(reply) = serde_json::from_str::<Reply>(&text) else {
            sync_log!("invalid_reply cid={cid} bytes={}", text.len());
            return INVALID;
        };
        ready = true;
        deadline = Instant::now() + Duration::from_secs(60);
        let mut report = Report {
            cid,
            ..Default::default()
        };
        let invitation = match reply {
            Reply::Snapshot {
                code: room,
                instance: id,
                generation,
                revision: rev,
                sample,
            } => {
                if rev == 0 || generation == 0 || !super::valid_grid(&native, &sample) {
                    sync_log!("invalid_snapshot cid={cid} instance={id} generation={generation} revision={rev} size={}x{}",sample.width,sample.height);
                    return INVALID;
                }
                if instance == Some(id) && rev < revision {
                    sync_log!("stale_snapshot cid={cid} revision={rev} current={revision}");
                    continue;
                }
                sync_log!(
                    "snapshot cid={cid} instance={id} generation={generation} revision={rev} {}",
                    diagnostics::cell_counts(&sample.cells)
                );
                report.revision = rev;
                instance = Some(id);
                revision = rev;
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
            Reply::Pending { code: room, reason } => {
                instance = None;
                report.reread = matches!(reason.as_str(), "terrain" | "dimensions" | "stairs");
                sync_log!(
                    "pending cid={cid} reason={} reread={}",
                    diagnostics::reason(&reason),
                    report.reread
                );
                report.status = match reason.as_str() {
                    "historical" | "ambiguous_history" => "旧地图，等待本机更新",
                    "terrain" | "dimensions" | "stairs" => "地图可能刷新，正在复核",
                    _ => "等待更多共同探索区域",
                }
                .into();
                room
            }
            Reply::Reset => {
                sync_log!("reset cid={cid} reread=true");
                instance = None;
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
        reports.send_replace(report);
    }
}

#[cfg(all(test, feature = "private-sync"))]
mod tests {
    use super::private_connector;
    #[test]
    fn private_credentials_only_apply_to_the_exact_tls_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let url = "wss://example.org:60001/v1/maze/sync";
        std::fs::write(dir.path().join("endpoint.txt"), url).unwrap();
        for other in [
            "ws://127.0.0.1:60001/v1/maze/sync",
            "wss://example.org/v1/maze/sync",
            "wss://other.org:60001/v1/maze/sync",
        ] {
            assert!(private_connector(other, dir.path()).unwrap().is_none());
        }
        assert!(private_connector(url, dir.path()).is_err());
    }
}
