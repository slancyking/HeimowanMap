//! 启动与崩溃诊断日志。
//!
//! 发布版程序不创建控制台，因此必须从 `main` 的第一行开始把信息直接写入文件。
//! 每条记录都立即刷新，确保原生渲染器报错、进程退出或 panic 后仍能留下最后一个
//! 已完成的启动阶段。

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::backtrace::Backtrace;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const LOG_FILE_NAME: &str = "heimowan-map.log";
const LOG_ROTATE_BYTES: u64 = 8 * 1024 * 1024;
const LOG_PATH_ENV: &str = "HEIMOWAN_LOG_PATH";

struct RuntimeLogger {
    file: Mutex<File>,
    started: Instant,
    started_wall: SystemTime,
}

impl RuntimeLogger {
    fn elapsed_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }

    fn wall_clock_ms(&self) -> u128 {
        self.started_wall
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .saturating_add(self.started.elapsed().as_millis())
    }
}

impl Log for RuntimeLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let timestamp = format_utc_millis(self.wall_clock_ms());
        let message = record
            .args()
            .to_string()
            .replace("\r\n", " | ")
            .replace(['\r', '\n'], " | ");
        let line = format!(
            "{timestamp} +{:>8}ms {:<5} {}: {message}\n",
            self.elapsed_ms(),
            level_name(record.level()),
            record.target()
        );
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
    }
}

static INIT: Once = Once::new();
static LOGGER: OnceLock<RuntimeLogger> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// 创建日志文件并安装全局日志与 panic 钩子。
///
/// 此函数可以在测试或其他入口中重复调用；只有第一次调用会产生实际效果。
#[must_use]
pub fn init() -> Option<&'static Path> {
    INIT.call_once(|| {
        let override_path = std::env::var_os(LOG_PATH_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let candidates = candidate_log_paths(override_path);
        let mut failures = Vec::new();
        let mut opened = None;

        for (path, is_override) in candidates {
            match open_log_file(&path) {
                Ok(file) => {
                    opened = Some((path, file));
                    break;
                }
                Err(error) => {
                    let kind = if is_override {
                        "环境变量指定路径"
                    } else {
                        "候选路径"
                    };
                    failures.push(format!("{kind} {} 打开失败：{error}", path.display()));
                }
            }
        }

        let Some((path, file)) = opened else {
            // 发布版没有 stderr 可供查看，但保留诊断用途；不因日志失败阻止主程序。
            for failure in failures {
                eprintln!("[HeimowanMap logger] {failure}");
            }
            return;
        };

        let logger = RuntimeLogger {
            file: Mutex::new(file),
            started: Instant::now(),
            started_wall: SystemTime::now(),
        };
        if LOGGER.set(logger).is_err() {
            return;
        }
        let Some(logger) = LOGGER.get() else {
            return;
        };
        if log::set_logger(logger).is_err() {
            return;
        }
        log::set_max_level(LevelFilter::Info);
        let _ = LOG_PATH.set(path.clone());

        let previous_hook = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            log_panic(info);
            previous_hook(info);
        }));

        log::info!(target: "heimowan_map::startup", "================ 会话开始 ================");
        log::info!(
            target: "heimowan_map::startup",
            "日志文件：{}",
            path.display()
        );
        log::info!(
            target: "heimowan_map::startup",
            "进程：pid={}，版本={}，编译目标={} {}，指针宽度={}",
            std::process::id(),
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            usize::BITS
        );
        log::info!(
            target: "heimowan_map::startup",
            "可执行文件：{}",
            std::env::current_exe()
                .map(|value| value.display().to_string())
                .unwrap_or_else(|error| format!("<无法读取：{error}>"))
        );
        log::info!(
            target: "heimowan_map::startup",
            "当前目录：{}",
            std::env::current_dir()
                .map(|value| value.display().to_string())
                .unwrap_or_else(|error| format!("<无法读取：{error}>"))
        );
        for failure in failures {
            log::warn!(target: "heimowan_map::startup", "{failure}");
        }
    });

    LOG_PATH.get().map(PathBuf::as_path)
}

fn candidate_log_paths(override_path: Option<PathBuf>) -> Vec<(PathBuf, bool)> {
    let mut candidates = Vec::new();
    if let Some(path) = override_path {
        candidates.push((path, true));
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push((directory.join(LOG_FILE_NAME), false));
        }
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        candidates.push((
            PathBuf::from(local_app_data)
                .join("HeimowanMap")
                .join("logs")
                .join(LOG_FILE_NAME),
            false,
        ));
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        candidates.push((
            PathBuf::from(app_data)
                .join("HeimowanMap")
                .join("logs")
                .join(LOG_FILE_NAME),
            false,
        ));
    }
    candidates.push((
        std::env::temp_dir()
            .join("HeimowanMap")
            .join("logs")
            .join(LOG_FILE_NAME),
        false,
    ));

    let mut unique = Vec::new();
    for (path, is_override) in candidates {
        if !unique.iter().any(|(existing, _)| existing == &path) {
            unique.push((path, is_override));
        }
    }
    unique
}

fn open_log_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() >= LOG_ROTATE_BYTES) {
        let rotated = path.with_extension("old.log");
        if rotated.exists() {
            let _ = fs::remove_file(&rotated);
        }
        let _ = fs::rename(path, rotated);
    }
    OpenOptions::new().create(true).append(true).open(path)
}

fn log_panic(info: &PanicHookInfo<'_>) {
    let payload = if let Some(message) = info.payload().downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = info.payload().downcast_ref::<String>() {
        message.clone()
    } else {
        "<非字符串 panic 信息>".to_owned()
    };
    let location = info
        .location()
        .map(|value| format!("{}:{}:{}", value.file(), value.line(), value.column()))
        .unwrap_or_else(|| "<未知位置>".to_owned());
    let thread_name = thread::current()
        .name()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{:?}", thread::current().id()));
    log::error!(
        target: "heimowan_map::panic",
        "未捕获 panic：线程={thread_name}，位置={location}，信息={payload}"
    );
    let backtrace = Backtrace::force_capture();
    log::error!(target: "heimowan_map::panic", "回溯：\n{backtrace}");
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Error => "ERROR",
        Level::Warn => "WARN",
        Level::Info => "INFO",
        Level::Debug => "DEBUG",
        Level::Trace => "TRACE",
    }
}

fn format_utc_millis(unix_millis: u128) -> String {
    let seconds = unix_millis / 1_000;
    let millis = unix_millis % 1_000;
    let days = seconds / 86_400;
    let day_seconds = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

// Howard Hinnant's civil-from-days algorithm; days are counted from Unix epoch.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::format_utc_millis;

    #[test]
    fn formats_unix_epoch_in_utc() {
        assert_eq!(format_utc_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_utc_millis(1_798_156_800_123),
            "2026-12-25T00:00:00.123Z"
        );
    }

    #[test]
    fn formats_leap_day() {
        assert_eq!(
            format_utc_millis(1_709_164_800_000),
            "2024-02-29T00:00:00.000Z"
        );
    }
}
