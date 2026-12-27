//! The UI holds the only result receiver. Dropping it cancels DNS, connects,
//! reads, writes and backoff without waiting for the network on the UI thread.
use super::{Channel, Composition};
use crate::maze::MazeSample;
use cg_ui::view_model::{ShareConfig, ShareMode};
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

const JUMP_HEADER: &str = "x-heimowan-jumps";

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
    pub status: String,
    pub code: Option<Uuid>,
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
                    reports.send_replace(Report {
                        status: "无法初始化联机服务，请关闭共享后重试".into(),
                        ..Default::default()
                    });
                    return;
                };
                runtime.block_on(async {
                    tokio::select! {
                        _ = reports.closed() => {}
                        _ = run(&config, &scope, samples, &reports) => {}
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
    RoomGone,
    Reject(&'static str),
}

async fn run(
    config: &ShareConfig,
    channel: &Channel,
    mut samples: watch::Receiver<Arc<MazeSample>>,
    reports: &watch::Sender<Report>,
) {
    let mut code = Uuid::parse_str(&config.invitation).ok();
    let mut delay = 1;
    loop {
        let failure = connect(config, channel, &mut code, &mut samples, reports).await;
        let status = match failure {
            Failure::RoomGone if config.mode == ShareMode::Create => {
                code = None;
                "原房间已关闭，正在重新创建"
            }
            Failure::RoomGone => "邀请码已失效或区服、线路、地图不一致",
            Failure::Reject(message) => message,
            Failure::Retry => "连接中断，正在重试",
        };
        reports.send_replace(Report {
            status: status.into(),
            code,
            ..Default::default()
        });
        if matches!(failure, Failure::Reject(_))
            || (matches!(failure, Failure::RoomGone) && config.mode != ShareMode::Create)
        {
            return;
        }
        sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(15);
    }
}

fn hello(
    config: &ShareConfig,
    channel: &Channel,
    code: Option<Uuid>,
    sample: &MazeSample,
) -> String {
    let mode = match config.mode {
        ShareMode::Public => "public",
        ShareMode::Create if code.is_none() => "create",
        _ => "join",
    };
    // Keep the full line label expected by earlier sync clients.
    let line = format!("{} {}", channel.server, channel.line);
    json!({"mode":mode,"code":code,"server":channel.server,"line":line,"sample":sample}).to_string()
}

async fn connect(
    config: &ShareConfig,
    channel: &Channel,
    code: &mut Option<Uuid>,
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
    let Ok(Ok((mut socket, response))) = timeout(
        Duration::from_secs(8),
        connect_async_with_config(request, Some(limits), false),
    )
    .await
    else {
        return Failure::Retry;
    };
    let jumps = response
        .headers()
        .get(JUMP_HEADER)
        .is_some_and(|v| v == "1");
    let mut native = wire_sample(samples, jumps);
    let mut instance = None;
    let mut revision = 0;
    let mut seq = 0u64;
    let mut outgoing = Some(Message::text(hello(config, channel, *code, &native)));
    let mut ping = Instant::now() + Duration::from_secs(25);
    let mut deadline = Instant::now() + Duration::from_secs(10);
    let mut ready = false;
    loop {
        if let Some(message) = outgoing.take() {
            if !matches!(
                timeout(Duration::from_secs(5), socket.send(message)).await,
                Ok(Ok(()))
            ) {
                return Failure::Retry;
            }
        }
        let packet = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return Failure::Retry,
            _ = tokio::time::sleep_until(ping) => {
                ping = Instant::now() + Duration::from_secs(25);
                outgoing = Some(Message::Ping(Default::default()));
                continue;
            }
            changed = samples.changed(), if ready => {
                if changed.is_err() {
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
                deadline = Instant::now() + Duration::from_secs(60);
                continue;
            }
            _ => return Failure::Retry,
        };
        const INVALID: Failure = Failure::Reject("服务返回无效地图，已停止同步");
        let Ok(reply) = serde_json::from_str::<Reply>(&text) else {
            return INVALID;
        };
        ready = true;
        deadline = Instant::now() + Duration::from_secs(60);
        let mut report = Report::default();
        let invitation = match reply {
            Reply::Snapshot {
                code: room,
                instance: id,
                generation,
                revision: rev,
                sample,
            } => {
                if rev == 0 || generation == 0 || !super::valid_grid(&native, &sample) {
                    return INVALID;
                }
                if instance == Some(id) && rev < revision {
                    continue;
                }
                instance = Some(id);
                revision = rev;
                report.status = format!("已同步 · 第 {generation} 版");
                if !jumps {
                    report.status.push_str(" · 服务端未启用跳转点同步");
                }
                report.grid = Some(Arc::new(sample));
                room
            }
            Reply::Pending { code: room, reason } => {
                instance = None;
                report.reread = matches!(reason.as_str(), "terrain" | "dimensions" | "stairs");
                report.status = match reason.as_str() {
                    "historical" | "ambiguous_history" => "旧地图，等待本机更新",
                    "terrain" | "dimensions" | "stairs" => "地图可能刷新，正在复核",
                    _ => "等待更多共同探索区域",
                }
                .into();
                room
            }
            Reply::Reset => {
                instance = None;
                report.status = "迷宫已刷新，重新核对中".into();
                report.reread = true;
                *code
            }
            Reply::Error { reason } => {
                return match reason.as_str() {
                    "room_not_found" => Failure::RoomGone,
                    "room_full" | "rooms_full" | "rate_limited" => Failure::Retry,
                    _ => Failure::Reject("服务拒绝同步，请检查联机设置"),
                }
            }
        };
        if (invitation.is_some() != (config.mode != ShareMode::Public))
            || (code.is_some() && invitation != *code)
        {
            return INVALID;
        }
        *code = invitation;
        report.code = invitation;
        reports.send_replace(report);
    }
}
