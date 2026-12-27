//! Only the original client sample goes to the socket. Shared pixels and stairs
//! form a temporary layer with routing terrain, separate from local evidence.
macro_rules! sync_log {
    ($($arg:tt)*) => { $crate::online::diagnostics::emit(format_args!($($arg)*)) };
}
mod channel;
pub(crate) mod diagnostics;
#[cfg(test)]
mod tests;
mod transport;

use crate::maze::{candidate_key, exit_kind, MazeSample};
use cg_core::{Cell, CellKind, ClientKind};
use cg_map::{MapPixels, TerrainMap};
use cg_ui::{
    theme::Theme,
    view_model::{ShareConfig, ShareView, StairPoint},
};
use channel::Channel;
use std::{
    collections::HashSet,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use transport::{Report, Worker};
use url::{Host, Url};

fn endpoint(address: &str) -> Option<String> {
    let mut url = Url::parse(address.trim()).ok()?;
    let local = match url.host()? {
        Host::Domain("localhost") => true,
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        _ => false,
    };
    if !(url.scheme() == "wss" || (url.scheme() == "ws" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    if url.path() == "/" {
        url.set_path("/v1/maze/sync")
    }
    (url.path() == "/v1/maze/sync").then(|| url.into())
}

fn same_map(native: &MazeSample, remote: &MazeSample) -> bool {
    native.profile == remote.profile
        && native.mode == remote.mode
        && native.map == remote.map
        && native.width == remote.width
        && native.height == remote.height
}

fn same_layout(native: &MazeSample, remote: &MazeSample) -> bool {
    same_map(native, remote) && native.cells.len() == remote.cells.len()
}

fn valid_grid(native: &MazeSample, remote: &MazeSample) -> bool {
    same_layout(native, remote)
        && remote
            .cells
            .bytes()
            .all(|c| matches!(c, b'?' | b'.' | b'#') || exit_kind(c).is_some())
        && remote
            .cells
            .bytes()
            .filter(|&b| exit_kind(b).is_some())
            .take(257)
            .count()
            <= 256
}

pub(crate) struct Layer {
    pub pixels: Arc<MapPixels>,
    pub terrain: Arc<TerrainMap>,
    pub stairs: Vec<StairPoint>,
    pub revision: u64,
    pub count: usize,
    mask: Vec<bool>,
    shared_stairs: Arc<HashSet<Cell>>,
}

impl Layer {
    pub fn shared(&self, cell: Cell) -> bool {
        cell.east >= 0
            && cell.south >= 0
            && (cell.east as usize) < self.pixels.width
            && (cell.south as usize) < self.pixels.height
            && self.mask[cell.south as usize * self.pixels.width + cell.east as usize]
    }

    fn build(
        local: &MazeSample,
        remote: &MazeSample,
        base: &MapPixels,
        terrain: &TerrainMap,
        dark: bool,
        revision: u64,
    ) -> Option<Self> {
        if !valid_grid(local, remote)
            || terrain.width() != local.width
            || terrain.height() != local.height
            || local.width as usize != base.width
            || local.height as usize != base.height
            || local.explored.len() != base.width * base.height
            || remote.cells.len() != local.explored.len()
        {
            return None;
        }
        // A later local read can race an in-flight message from the old layout.
        if local
            .cells
            .bytes()
            .zip(remote.cells.bytes())
            .any(|(a, b)| a != b'?' && b != b'?' && a != b)
        {
            return None;
        }
        let theme = Theme::for_dark_mode(dark);
        let mut pixels = base.clone();
        let mut kinds = terrain.kinds().to_vec();
        let mut mask = vec![false; local.cells.len()];
        let mut stairs = Vec::new();
        let mut shared_stairs = HashSet::new();
        let mut count = 0;
        for (i, c) in remote.cells.bytes().enumerate() {
            if local.explored[i] || c == b'?' {
                continue;
            }
            // The local exploration mask takes priority, even for local-only
            // special tiles omitted from the wire sample. Never mutate loaded terrain.
            kinds[i] = match c {
                b'.' => CellKind::Walkable,
                b'#' => CellKind::Wall,
                b'U' | b'D' | b'J' => CellKind::Teleport,
                _ => return None,
            };
            mask[i] = true;
            count += 1;
            let color = if c == b'#' {
                theme.shared_wall()
            } else {
                theme.shared_road()
            };
            pixels.rgba[4 * i..4 * i + 4].copy_from_slice(&color.to_array());
            if let Some(kind) = exit_kind(c) {
                let cell = Cell::new((i % base.width) as i32, (i / base.width) as i32);
                shared_stairs.insert(cell);
                stairs.push(StairPoint { cell, kind });
            }
        }
        Some(Self {
            pixels: Arc::new(pixels),
            terrain: Arc::new(TerrainMap::from_kinds(local.width, local.height, kinds)),
            stairs,
            revision,
            count,
            mask,
            shared_stairs: Arc::new(shared_stairs),
        })
    }
}

// One reply per request. Replacing the receiver discards any late result for a
// previous local sample, theme, or connection without waiting for the worker.
#[derive(Clone)]
struct Composition {
    local: Arc<MazeSample>,
    remote: Arc<MazeSample>,
    pixels: Arc<MapPixels>,
    terrain: Arc<TerrainMap>,
    dark: bool,
    revision: u64,
    reply: mpsc::SyncSender<Option<Layer>>,
}

impl Composition {
    fn run(self) {
        let layer = Layer::build(
            &self.local,
            &self.remote,
            &self.pixels,
            &self.terrain,
            self.dark,
            self.revision,
        );
        let _ = self.reply.try_send(layer);
    }
}

#[derive(Default)]
pub(crate) struct Online {
    config: Option<ShareConfig>,
    character: String,
    fallback: Option<Channel>,
    worker: Option<Worker>,
    report: Report,
    reread: Option<Instant>,
    base: Option<u64>,
    last_layer_log: Option<Instant>,
    pending: Option<mpsc::Receiver<Option<Layer>>>,
    pub layer: Option<Layer>,
    pub seen: bool,
}

impl Online {
    /// Restore the preference only. A worker is created when a local maze is read.
    pub fn from_settings(settings: &cg_settings::Settings) -> Self {
        let mut online = Self::default();
        if settings.sync_enabled {
            online.configure(Some(ShareConfig {
                endpoint: settings.sync_endpoint.clone(),
                ..Default::default()
            }));
        }
        online
    }

    pub fn configure(&mut self, config: Option<ShareConfig>) -> Option<String> {
        sync_log!("sharing enabled={}", config.is_some());
        *self = Self::default();
        let mut config = config?;
        let Some(url) = endpoint(&config.endpoint) else {
            self.pause("请填写 wss:// 服务地址，本机可用 ws://127.0.0.1:60001");
            return None;
        };
        if !config.fallback_line.trim().is_empty() {
            let fallback = Channel::parse(&config.fallback_line);
            if !fallback.complete() {
                self.pause("未能识别区服和线路，请检查线路编号");
                return None;
            }
            self.fallback = Some(fallback);
            config.fallback_line.clear();
        }
        sync_log!(
            "configured tls={} manual_line={}",
            url.starts_with("wss://"),
            self.fallback.is_some()
        );
        config.endpoint = url.clone();
        self.config = Some(config);
        self.pause("等待开始读取并进入迷宫");
        Some(url)
    }

    fn channel(&self, detected: &str) -> Channel {
        let current = Channel::parse(detected);
        if let Some(manual) = &self.fallback {
            if current.line.is_empty()
                && (current.server.is_empty() || current.server == manual.server)
            {
                return manual.clone();
            }
        }
        current
    }

    pub fn enabled(&self) -> bool {
        self.config.is_some()
    }

    pub fn composing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn pause(&mut self, status: &'static str) {
        if self.report.status != status || self.worker.is_some() {
            sync_log!("pause cid={} reason={status:?}", self.report.cid);
        }
        self.worker = None;
        self.pending = None;
        self.layer = None;
        self.reread = None;
        self.base = None;
        self.report = Report {
            status: status.into(),
            ..Default::default()
        };
    }

    pub fn set_character(&mut self, name: &str) {
        let name = name.trim();
        let name = if name.len() <= 96 && !name.chars().any(char::is_control) && !name.contains('�')
        {
            name
        } else {
            ""
        };
        if name != self.character {
            sync_log!("character_change named={}", !name.is_empty());
            self.pause("正在切换角色");
            self.character = name.to_owned();
        }
    }

    pub fn prepare(&mut self, path: &str, profile: ClientKind, detected: &str) -> bool {
        self.seen = true;
        if !self.enabled() {
            return false;
        }
        let channel = self.channel(detected);
        if self.fallback.is_some() && (!channel.complete() || Channel::parse(detected).complete()) {
            // Never fall back to a previous session's manual channel after a switch.
            self.fallback = None;
        }
        let Some(key) = candidate_key(path) else {
            self.pause("等待进入迷宫");
            return false;
        };
        if !channel.ready_for(profile) {
            self.pause(if profile == ClientKind::BlueCg {
                "等待识别区服"
            } else {
                "等待识别区服和线路，若一直未识别可关闭共享后补填"
            });
            return false;
        }
        if self.worker.as_ref().is_some_and(|w| {
            let current = w.current();
            current.profile != profile || current.map != key || w.channel != channel
        }) {
            self.pause("正在切换地图、区服或线路");
        }
        self.worker.is_none() || self.reread.is_some_and(|when| Instant::now() >= when)
    }

    pub fn sample(&mut self, detected: &str, sample: MazeSample) {
        let Some(config) = &self.config else { return };
        let channel = self.channel(detected);
        if !channel.ready_for(sample.profile) {
            return;
        }
        let force = self.reread.take().is_some();
        if let Some(w) = &self.worker {
            // A late snapshot on the old socket must never be validated against
            // a newly refreshed floor with the same map key but different size.
            let current = w.current();
            let compatible = w.channel == channel && same_layout(&current, &sample);
            if compatible {
                if force || *current != sample {
                    w.submit(Arc::new(sample), force);
                    self.base = None;
                }
                return;
            }
        }
        self.layer = None;
        self.base = None;
        self.pending = None;
        self.report = Report {
            status: "正在连接".into(),
            ..Default::default()
        };
        sync_log!(
            "scope profile={:?} realm={:?} line={:?} map={} mode={} size={}x{} named={}",
            sample.profile,
            channel.server,
            channel.line,
            sample.map,
            sample.mode,
            sample.width,
            sample.height,
            !self.character.is_empty()
        );
        self.worker = Worker::start(
            config.clone(),
            channel,
            self.character.clone(),
            Arc::new(sample),
        )
        .ok();
        if self.worker.is_none() {
            self.pause("无法启动联机线程")
        }
    }

    pub fn refresh(
        &mut self,
        pixels: &Arc<MapPixels>,
        terrain: &Arc<TerrainMap>,
        revision: u64,
        dark: bool,
        scene_revision: &mut u64,
    ) {
        let Some(worker) = &mut self.worker else {
            return;
        };
        let latest = {
            let report = worker.output.borrow_and_update();
            report.has_changed().then(|| report.clone())
        };
        let changed = latest.is_some();
        if let Some(report) = latest {
            // A queued layer belongs to the previous snapshot and connection.
            self.pending = None;
            // Watch can coalesce the empty report with a fast reconnect or reset.
            if !Arc::ptr_eq(&report.stream, &self.report.stream) {
                self.layer = None;
                self.last_layer_log = None;
            }
            self.report = report;
            self.reread = self
                .report
                .reread
                .then(|| Instant::now() + Duration::from_millis(750));
        }
        let new_base = self.base != Some(revision);
        if new_base || self.report.grid.is_none() {
            self.pending = None;
            self.layer = None;
        } else if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(layer) => {
                    let cid = self.report.cid;
                    let rev = self.report.revision;
                    if let Some(l) = &layer {
                        if self
                            .last_layer_log
                            .is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
                        {
                            self.last_layer_log = Some(Instant::now());
                            sync_log!(
                                "layer_applied cid={cid} revision={rev} shared={} exits={}",
                                l.count,
                                l.stairs.len()
                            );
                        }
                    } else {
                        sync_log!(
                            "layer_skipped cid={cid} revision={rev} reason=grid_or_local_conflict"
                        );
                    }
                    self.layer = layer;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    sync_log!("layer_cancelled cid={}", self.report.cid);
                    self.pending = None;
                    self.layer = None;
                }
            }
        }
        if !new_base && !changed {
            return;
        }
        self.base = Some(revision);
        let Some(remote) = &self.report.grid else {
            return;
        };
        *scene_revision += 1;
        let (reply, pending) = mpsc::sync_channel(1);
        self.pending = Some(pending);
        worker.jobs.send_replace(Some(Composition {
            local: worker.current(),
            remote: Arc::clone(remote),
            pixels: Arc::clone(pixels),
            terrain: Arc::clone(terrain),
            dark,
            revision: *scene_revision,
            reply,
        }));
    }

    pub fn view(&self, endpoint: &str, detected: &str) -> ShareView {
        let channel = self.channel(detected);
        let status = if let Some(layer) = &self.layer {
            format!("{} · 共享 {} 格", self.report.status, layer.count)
        } else if self.pending.is_some() {
            "正在绘制共享地图".into()
        } else if self.report.grid.is_some() {
            "等待本机地图与共享地图一致".into()
        } else if self.report.status.is_empty() {
            "已关闭".into()
        } else {
            self.report.status.clone()
        };
        ShareView {
            endpoint: endpoint.into(),
            server: channel.server,
            line: channel.line,
            enabled: self.enabled(),
            connected: self.layer.is_some(),
            status,
            stairs: self
                .layer
                .as_ref()
                .map(|l| l.shared_stairs.clone())
                .unwrap_or_default(),
        }
    }
}
