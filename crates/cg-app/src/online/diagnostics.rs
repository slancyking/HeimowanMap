//! Sync-only diagnostics. Never enqueue URLs, player names, arbitrary server
//! messages, local paths, raw grids, invitation codes or certificate material.
use crate::runtime_log::{format_utc_millis, open_log_file, LOG_ROTATE_BYTES};
use std::{
    fmt,
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{sync_channel, SyncSender},
        OnceLock,
    },
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

static SINK: OnceLock<SyncSender<Option<String>>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);

pub(crate) struct LogGuard(Option<JoinHandle<()>>);

pub(crate) fn start(runtime_log: &Path) -> Option<LogGuard> {
    let path = runtime_log.with_file_name("maze-sync.log");
    let file = open_log_file(&path).ok()?;
    let (tx, rx) = sync_channel::<Option<String>>(1024);
    let worker = thread::Builder::new()
        .name("sync-log".into())
        .spawn(move || {
            let mut size = file.metadata().map(|m| m.len()).unwrap_or_default();
            let mut stream = file;
            while let Ok(Some(line)) = rx.recv() {
                if size >= LOG_ROTATE_BYTES {
                    drop(stream);
                    let Ok(next) = open_log_file(&path) else {
                        log::warn!("maze-sync.log rotate failed");
                        return;
                    };
                    stream = next;
                    size = 0;
                }
                if stream.write_all(line.as_bytes()).is_err() {
                    log::warn!("maze-sync.log write failed");
                    return;
                }
                size += line.len() as u64;
            }
        })
        .ok()?;
    SINK.set(tx).ok()?;
    emit(format_args!(
        "session_start version={} profile={} test_tls={}",
        env!("CARGO_PKG_VERSION"),
        cg_game::client::build_profile_id(),
        cfg!(feature = "private-sync")
    ));
    Some(LogGuard(Some(worker)))
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        if let Some(sink) = SINK.get() {
            let _ = sink.send(None);
            // Drain on normal process exit only, never during a UI action.
            if let Some(worker) = self.0.take() {
                let _ = worker.join();
            }
        }
    }
}

pub(super) fn emit(message: fmt::Arguments<'_>) {
    let Some(sink) = SINK.get() else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    let mut line = format!(
        "{} pid={} {}",
        format_utc_millis(now),
        std::process::id(),
        message
    );
    if dropped != 0 {
        line.push_str(&format!(" dropped={dropped}"));
    }
    line.push('\n');
    if sink.try_send(Some(line)).is_err() {
        DROPPED.fetch_add(dropped + 1, Ordering::Relaxed);
    }
}

pub(super) fn cell_counts(cells: &str) -> String {
    let (mut known, mut up, mut down, mut jump) = (0, 0, 0, 0);
    for cell in cells.bytes() {
        match cell {
            b'?' => continue,
            b'U' => up += 1,
            b'D' => down += 1,
            b'J' => jump += 1,
            _ => {}
        }
        known += 1;
    }
    format!("known={known} up={up} down={down} jump={jump}")
}

pub(super) fn reason(code: &str) -> &str {
    match code {
        "limited_overlap"
        | "weak_shape"
        | "isolated_conflict"
        | "dimensions"
        | "stairs"
        | "terrain"
        | "historical"
        | "ambiguous_history"
        | "invalid_join"
        | "invalid_scope"
        | "invalid_character"
        | "invalid_sample"
        | "invalid_update"
        | "delta_resync"
        | "invalid_sequence"
        | "room_not_found"
        | "room_full"
        | "rooms_full"
        | "rate_limited"
        | "storage_unavailable" => code,
        _ => "unknown",
    }
}

pub(super) fn transport_error(error: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match error {
        Error::Http(response) => format!("http_{}", response.status().as_u16()),
        Error::Io(e) => format!("io_{:?} os={:?}", e.kind(), e.raw_os_error()),
        Error::Tls(_) => "tls".into(),
        Error::ConnectionClosed | Error::AlreadyClosed => "closed".into(),
        Error::Protocol(_) => "protocol".into(),
        Error::Capacity(_) => "capacity".into(),
        Error::Url(_) => "url".into(),
        _ => "websocket".into(),
    }
}
