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

// Never accept a network destination from settings, UI actions or game data.
// Test binaries alone can use an isolated IPv4 loopback listener.
#[derive(Clone, Copy, Default)]
enum SyncEndpoint {
    #[default]
    Public,
    #[cfg(test)]
    Loopback(u16),
    #[cfg(test)]
    SignedLoopback(u16),
}

fn public_sync_url(addr: &str) -> Option<String> {
    let addr = addr.trim().parse::<std::net::Ipv4Addr>().ok()?;
    Some(format!("wss://{addr}:60001/v1/maze/sync"))
}

impl SyncEndpoint {
    #[cfg(test)]
    fn signed_loopback() -> Self {
        let addr = std::env::var("HEIMOWAN_SYNC_TEST_URL").unwrap();
        let port = addr
            .strip_prefix("ws://127.0.0.1:")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        assert_ne!(port, 60001);
        Self::SignedLoopback(port)
    }

    fn url(self) -> Option<String> {
        match self {
            Self::Public => option_env!("SERVER_ADDR").and_then(public_sync_url),
            #[cfg(test)]
            Self::Loopback(port) | Self::SignedLoopback(port) => {
                Some(format!("ws://127.0.0.1:{port}/v1/maze/sync"))
            }
        }
    }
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

fn conflicts(local: &MazeSample, remote: &MazeSample) -> bool {
    !same_layout(local, remote)
        || local
            .cells
            .bytes()
            .zip(remote.cells.bytes())
            .any(|(a, b)| a != b'?' && b != b'?' && a != b)
}

// Most exploration changes a small patch. Compare unchanged blocks as slices
// and only inspect individual cells where the evidence actually changed.
const BLOCK: usize = 128;

fn compatible_growth(previous: &MazeSample, next: &MazeSample, remote: &MazeSample) -> bool {
    if !same_layout(next, remote)
        || previous.explored.len() != next.explored.len()
        || next.explored.len() != next.cells.len()
    {
        return false;
    }
    let old = previous.cells.as_bytes();
    let new = next.cells.as_bytes();
    let shared = remote.cells.as_bytes();
    for start in (0..new.len()).step_by(BLOCK) {
        let range = start..(start + BLOCK).min(new.len());
        if old[range.clone()] == new[range.clone()]
            && previous.explored[range.clone()] == next.explored[range.clone()]
        {
            continue;
        }
        for i in range {
            if (previous.explored[i] && !next.explored[i])
                || (old[i] != b'?' && old[i] != new[i])
                || (new[i] != b'?' && shared[i] != b'?' && new[i] != shared[i])
            {
                return false;
            }
        }
    }
    true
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
    source: LayerSource,
    pub pixels: Arc<MapPixels>,
    pub terrain: Arc<TerrainMap>,
    pub stairs: Vec<StairPoint>,
    pub revision: u64,
    pub count: usize,
    local_count: usize,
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

    fn build(source: LayerSource, revision: u64) -> Option<Self> {
        // A later local read can race an in-flight message from the old layout.
        if !valid_grid(&source.local, &source.remote) || conflicts(&source.local, &source.remote) {
            return None;
        }
        Self::compose_verified(source, revision)
    }

    // The transport validates every grid. Once the current local evidence has
    // also been checked, only one pass over the shared cells is needed.
    fn compose_verified(source: LayerSource, revision: u64) -> Option<Self> {
        let LayerSource {
            local,
            remote,
            pixels: base,
            terrain,
            dark,
        } = &source;
        if terrain.width() != local.width
            || terrain.height() != local.height
            || local.width as usize != base.width
            || local.height as usize != base.height
            || local.explored.len() != base.width * base.height
            || remote.cells.len() != local.explored.len()
        {
            return None;
        }
        let theme = Theme::for_dark_mode(*dark);
        let mut pixels = base.as_ref().clone();
        let mut kinds = terrain.kinds().to_vec();
        let mut mask = vec![false; local.cells.len()];
        let mut stairs = Vec::new();
        let mut shared_stairs = HashSet::new();
        let mut count = 0;
        let mut local_count = 0;
        for (i, c) in remote.cells.bytes().enumerate() {
            if local.explored[i] {
                local_count += 1;
                continue;
            }
            if c == b'?' {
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
            source,
            stairs,
            revision,
            count,
            local_count,
            mask,
            shared_stairs: Arc::new(shared_stairs),
        })
    }

    // Same validated snapshot, monotone local growth. Newly explored cells
    // hide shared cells. A changed import or neighbouring obstacle can also
    // alter the base outside the new exploration, so check all three inputs.
    fn update_local(mut self, next: LayerSource, revision: u64) -> Option<Self> {
        let old = &self.source;
        if !Arc::ptr_eq(&old.remote, &next.remote)
            || old.dark != next.dark
            || old.pixels.width != next.pixels.width
            || old.pixels.height != next.pixels.height
            || old.terrain.width() != next.terrain.width()
            || old.terrain.height() != next.terrain.height()
        {
            return Self::compose_verified(next, revision);
        }
        let mut kinds = self.terrain.kinds().to_vec();
        let pixels = Arc::make_mut(&mut self.pixels);
        let known = &next.local.explored;
        for start in (0..known.len()).step_by(BLOCK) {
            let end = (start + BLOCK).min(known.len());
            if old.local.explored[start..end] == known[start..end]
                && old.pixels.rgba[4 * start..4 * end] == next.pixels.rgba[4 * start..4 * end]
                && old.terrain.kinds()[start..end] == next.terrain.kinds()[start..end]
            {
                continue;
            }
            for i in start..end {
                if known[i] && !old.local.explored[i] {
                    self.local_count += 1;
                    if self.mask[i] {
                        self.mask[i] = false;
                        self.count -= 1;
                    }
                }
                if !self.mask[i] {
                    kinds[i] = next.terrain.kinds()[i];
                    pixels.rgba[4 * i..4 * i + 4]
                        .copy_from_slice(&next.pixels.rgba[4 * i..4 * i + 4]);
                }
            }
        }
        self.stairs
            .retain(|s| self.mask[s.cell.south as usize * pixels.width + s.cell.east as usize]);
        if self.stairs.len() != self.shared_stairs.len() {
            self.shared_stairs = Arc::new(self.stairs.iter().map(|s| s.cell).collect());
        }
        self.terrain = Arc::new(TerrainMap::from_kinds(
            next.local.width,
            next.local.height,
            kinds,
        ));
        self.source = next;
        self.revision = revision;
        Some(self)
    }
}

#[derive(Clone)]
struct LayerSource {
    local: Arc<MazeSample>,
    remote: Arc<MazeSample>,
    pixels: Arc<MapPixels>,
    terrain: Arc<TerrainMap>,
    dark: bool,
}

// One reply per request. Replacing the receiver discards any late result for a
// previous local sample, theme, or connection without waiting for the worker.
#[derive(Clone)]
struct Composition {
    source: LayerSource,
    revision: u64,
    reply: mpsc::SyncSender<Option<Layer>>,
}

impl Composition {
    fn run(self) {
        let layer = Layer::build(self.source, self.revision);
        let _ = self.reply.try_send(layer);
    }
}

#[derive(Default)]
pub(crate) struct Online {
    enabled: bool,
    endpoint: SyncEndpoint,
    character: String,
    fallback: Option<Channel>,
    worker: Option<Worker>,
    restart_after: Option<Instant>,
    report: Report,
    reread: Option<Instant>,
    base: Option<u64>,
    last_layer_log: Option<Instant>,
    pending: Option<mpsc::Receiver<Option<Layer>>>,
    pub layer: Option<Layer>,
}

impl Online {
    /// Restore the preference only. A worker is created when a local maze is read.
    pub fn from_settings(settings: &cg_settings::Settings) -> Self {
        let mut online = Self::default();
        if settings.sync_enabled {
            online.configure(Some(ShareConfig::default()));
        }
        online
    }

    #[cfg(test)]
    pub(crate) fn for_loopback(port: u16) -> Self {
        Self {
            endpoint: SyncEndpoint::Loopback(port),
            enabled: true,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn for_signed_loopback() -> Self {
        Self {
            endpoint: SyncEndpoint::signed_loopback(),
            enabled: true,
            ..Self::default()
        }
    }

    pub fn configure(&mut self, config: Option<ShareConfig>) {
        sync_log!("sharing enabled={}", config.is_some());
        *self = Self {
            endpoint: self.endpoint,
            ..Self::default()
        };
        let Some(config) = config else { return };
        if !config.fallback_line.trim().is_empty() {
            let fallback = Channel::parse(&config.fallback_line);
            if !fallback.complete() {
                self.pause("未能识别区服和线路，请检查线路编号");
                return;
            }
            self.fallback = Some(fallback);
        }
        sync_log!("configured manual_line={}", self.fallback.is_some());
        self.enabled = true;
        self.pause("等待开始读取并进入迷宫");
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
        self.enabled
    }

    pub fn composing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn locally_explored(&self, cell: Cell) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let local = worker.current();
        if !(0..local.width).contains(&cell.east) || !(0..local.height).contains(&cell.south) {
            return false;
        }
        let index = cell.south as usize * local.width as usize + cell.east as usize;
        local.explored.get(index) == Some(&true)
    }

    pub fn pause(&mut self, status: &'static str) {
        if self.report.status != status || self.worker.is_some() {
            sync_log!("pause cid={} reason={status:?}", self.report.cid);
        }
        self.worker = None;
        self.restart_after = None;
        self.pending = None;
        self.layer = None;
        self.reread = None;
        self.base = None;
        self.report = Report {
            status: status.into(),
            ..Default::default()
        };
    }

    // A failed thread start must not force a fresh map read on every UI poll.
    fn worker_unavailable(&mut self) {
        self.pause("联机暂不可用，使用本机地图，稍后自动重试");
        self.restart_after = Some(Instant::now() + Duration::from_secs(15));
    }

    fn waiting_to_restart(&self) -> bool {
        self.restart_after.is_some_and(|when| Instant::now() < when)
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
                "当前客户端不支持联机共享"
            });
            return false;
        }
        if self.worker.as_ref().is_some_and(|w| {
            let current = w.current();
            current.profile != profile || current.map != key || w.channel != channel
        }) {
            self.pause("正在切换地图、区服或线路");
        }
        !self.waiting_to_restart()
            && (self.worker.is_none() || self.reread.is_some_and(|when| Instant::now() >= when))
    }

    pub fn sample(&mut self, detected: &str, sample: MazeSample) {
        if !self.enabled {
            return;
        }
        let channel = self.channel(detected);
        if !channel.ready_for(sample.profile) || self.waiting_to_restart() {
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
                    self.pending = None;
                    let invalidated = self.report.grid.as_ref().is_some_and(|remote| {
                        let already_checked = self
                            .layer
                            .as_ref()
                            .is_some_and(|layer| Arc::ptr_eq(&layer.source.remote, remote));
                        !compatible_growth(&current, &sample, remote)
                            || (!already_checked && conflicts(&sample, remote))
                    });
                    if invalidated {
                        // Don't recompose a compatible-looking subset against a
                        // stale floor. A full recheck also survives coalesced reads.
                        self.layer = None;
                        self.report.grid = None;
                    }
                    w.submit(Arc::new(sample), force || invalidated);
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
        self.restart_after = None;
        self.worker = Worker::start(
            self.endpoint,
            channel,
            self.character.clone(),
            Arc::new(sample),
        )
        .ok();
        if self.worker.is_none() {
            self.worker_unavailable();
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
        let mut displayed_grid = None;
        if let Some(report) = latest {
            if self.pending.is_none() && self.layer.is_some() {
                displayed_grid = self.report.grid.take();
            }
            // A queued layer belongs to the previous snapshot and connection.
            self.pending = None;
            // Watch can coalesce the empty report with a fast reconnect or reset.
            if !Arc::ptr_eq(&report.stream, &self.report.stream)
                || report.instance != self.report.instance
                || report.generation != self.report.generation
                || report.cid != self.report.cid
            {
                self.layer = None;
                self.last_layer_log = None;
            }
            self.report = report;
            self.reread = self
                .report
                .reread
                .then(|| Instant::now() + Duration::from_millis(750));
        }
        // Even if the worker exits without a final report, never leave its
        // remote terrain or queued composition active for local navigation.
        if self.report.grid.is_some() && worker.output.has_changed().is_err() {
            self.worker_unavailable();
            return;
        }
        let new_base = self.base != Some(revision);
        // Only sample() can invalidate the base while keeping a compatible
        // layer. Theme changes and unrelated base replacements still clear it.
        let local_update = self.base.is_none() && self.layer.is_some();
        if (new_base && !local_update) || self.report.grid.is_none() {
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
                                "layer_applied cid={cid} revision={rev} local={} shared={} combined={} exits={}",
                                l.local_count, l.count, l.local_count + l.count,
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
        let local = worker.current();
        if changed && self.layer.is_some() {
            // A same-instance terrain correction can contradict a local read.
            if conflicts(&local, remote) {
                self.layer = None;
                return;
            }
            // An echo of our own discoveries only updates the network baseline.
            // Don't invalidate the route again if every visible shared tile agrees.
            if !new_base
                && displayed_grid.is_some_and(|old| {
                    old.cells
                        .bytes()
                        .zip(remote.cells.bytes())
                        .zip(&local.explored)
                        .all(|((a, b), &known)| known || a == b)
                })
            {
                if let Some(layer) = &mut self.layer {
                    layer.source.remote = Arc::clone(remote);
                }
                return;
            }
        }
        *scene_revision += 1;
        let source = LayerSource {
            local,
            remote: Arc::clone(remote),
            pixels: Arc::clone(pixels),
            terrain: Arc::clone(terrain),
            dark,
        };
        if local_update {
            // Publish the new local pixels, routing and shared markers together
            // on this frame. Do not enqueue a second revision for the same read.
            self.layer = self
                .layer
                .take()
                .and_then(|layer| layer.update_local(source, *scene_revision));
            return;
        }
        let (reply, pending) = mpsc::sync_channel(1);
        self.pending = Some(pending);
        worker.jobs.send_replace(Some(Composition {
            source,
            revision: *scene_revision,
            reply,
        }));
    }

    pub fn view(&self, detected: &str) -> ShareView {
        let channel = self.channel(detected);
        let status = if let Some(layer) = &self.layer {
            format!(
                "{} · 本机 {} 格 · 共享补全 {} 格 · 合计 {} 格",
                self.report.status,
                layer.local_count,
                layer.count,
                layer.local_count + layer.count
            )
        } else if self.pending.is_some() {
            "正在绘制共享地图".into()
        } else if self.report.grid.is_some() {
            "等待本机地图与共享地图一致".into()
        } else if self.report.status.is_empty() {
            "已关闭".into()
        } else if self.worker.is_some() {
            format!("{} · 使用本机地图", self.report.status)
        } else {
            self.report.status.clone()
        };
        ShareView {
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
