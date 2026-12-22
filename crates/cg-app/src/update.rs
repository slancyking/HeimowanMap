use crate::china_ip::is_mainland_china_ip;
use cg_settings::UpdateSource;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const GITHUB_MANIFEST_URL: &str =
    "https://github.com/slancyking/HeimowanMap/releases/latest/download/latest.json";
const GITHUB_RELEASE_PREFIX: &str = "https://github.com/slancyking/HeimowanMap/releases/download/";
const GITEE_LATEST_RELEASE_API: &str =
    "https://gitee.com/api/v5/repos/slancyking/heimowan-map/releases/latest";
const GITEE_RELEASE_PREFIX: &str = "https://gitee.com/slancyking/heimowan-map/releases/download/";
const DOWNLOAD_ATTEMPTS_PER_SOURCE: usize = 3;
const IP_ECHO_URLS: [&str; 4] = [
    "https://ip.3322.net",
    "https://myip.ipip.net",
    "https://api.ipify.org",
    "https://api64.ipify.org",
];
const IP_DETECTION_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub tag: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub notes: String,
    pub asset: UpdateAsset,
}

#[derive(Clone, Debug, Deserialize)]
pub struct UpdateAsset {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
struct GiteeReleaseIndex {
    #[allow(dead_code)]
    tag_name: String,
    #[serde(default)]
    assets: Vec<GiteeReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GiteeReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfficialSource {
    Gitee,
    GitHub,
}

impl OfficialSource {
    const fn label(self) -> &'static str {
        match self {
            Self::Gitee => "Gitee",
            Self::GitHub => "GitHub",
        }
    }

    const fn opposite(self) -> Self {
        match self {
            Self::Gitee => Self::GitHub,
            Self::GitHub => Self::Gitee,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NetworkRegion {
    MainlandChina,
    Overseas,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
struct RouteDecision {
    primary: OfficialSource,
    region: Option<NetworkRegion>,
}

struct UpdateCheckOutcome {
    result: Result<UpdateManifest, String>,
    route: RouteDecision,
}

#[derive(Clone, Debug)]
enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateManifest),
    Installing {
        version: String,
        stage: InstallStage,
    },
    Error(String),
}

#[derive(Clone, Debug)]
enum InstallStage {
    Downloading { downloaded: u64, total: u64 },
    Verifying,
    Extracting,
    Preparing,
    Restarting,
}

impl InstallStage {
    fn status_text(&self, version: &str) -> String {
        match self {
            Self::Downloading { downloaded: 0, .. } => "正在连接下载服务器…".to_owned(),
            Self::Downloading { .. } => format!("正在下载 v{version} 更新…"),
            Self::Verifying => "正在校验更新包（SHA-256）…".to_owned(),
            Self::Extracting => "正在解压更新包…".to_owned(),
            Self::Preparing => "正在准备替换程序…".to_owned(),
            Self::Restarting => "更新已就绪，正在确认新版启动…".to_owned(),
        }
    }

    fn progress(&self) -> f32 {
        match self {
            Self::Downloading { downloaded, total } if *downloaded > 0 && *total > 0 => {
                (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
            }
            Self::Restarting => 1.0,
            Self::Downloading { .. } | Self::Verifying | Self::Extracting | Self::Preparing => 0.0,
        }
    }

    fn progress_text(&self) -> Option<String> {
        match self {
            Self::Downloading { downloaded, total } if *downloaded > 0 && *total > 0 => {
                let downloaded = (*downloaded).min(*total);
                let percentage = downloaded as f32 / *total as f32 * 100.0;
                Some(format!(
                    "{} / {} · {:.0}%",
                    format_bytes(downloaded),
                    format_bytes(*total),
                    percentage
                ))
            }
            Self::Restarting => Some("100%".to_owned()),
            Self::Downloading { .. } | Self::Verifying | Self::Extracting | Self::Preparing => None,
        }
    }
}

enum InstallEvent {
    Stage(InstallStage),
    Finished(Result<(), String>),
}

pub struct UpdateManager {
    current: String,
    preference: UpdateSource,
    last_route: Option<RouteDecision>,
    phase: UpdatePhase,
    update_root: PathBuf,
    receiver: Option<Receiver<UpdateCheckOutcome>>,
    install_receiver: Option<Receiver<InstallEvent>>,
    exit_requested: bool,
}

impl UpdateManager {
    pub fn new(current: impl Into<String>) -> Self {
        Self {
            current: current.into(),
            preference: UpdateSource::Auto,
            last_route: None,
            phase: UpdatePhase::Idle,
            update_root: update_dir(),
            receiver: None,
            install_receiver: None,
            exit_requested: false,
        }
    }

    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    pub fn can_install(&self) -> bool {
        matches!(self.phase, UpdatePhase::Available(_))
    }

    pub fn set_preference(&mut self, preference: UpdateSource) {
        self.preference = preference;
        self.last_route = None;
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            UpdatePhase::Checking | UpdatePhase::Installing { .. }
        )
    }

    pub fn is_installing(&self) -> bool {
        matches!(self.phase, UpdatePhase::Installing { .. })
    }

    pub fn progress(&self) -> Option<f32> {
        match &self.phase {
            UpdatePhase::Installing { stage, .. } => Some(stage.progress()),
            _ => None,
        }
    }

    pub fn progress_text(&self) -> Option<String> {
        match &self.phase {
            UpdatePhase::Installing { stage, .. } => stage.progress_text(),
            _ => None,
        }
    }

    pub fn status_text(&self) -> String {
        match &self.phase {
            UpdatePhase::Idle => "尚未检查更新".to_owned(),
            UpdatePhase::Checking => match self.preference {
                UpdateSource::Auto => "正在识别网络地区并检查更新…".to_owned(),
                UpdateSource::Gitee => "正在检查 Gitee 更新…".to_owned(),
                UpdateSource::GitHub => "正在检查 GitHub 更新…".to_owned(),
            },
            UpdatePhase::UpToDate => match self.last_route {
                Some(route) => format!(
                    "当前已是最新版 v{}（优先来源：{}）",
                    self.current,
                    route.primary.label()
                ),
                None => format!("当前已是最新版 v{}", self.current),
            },
            UpdatePhase::Available(manifest) => match self.last_route {
                Some(route) => format!(
                    "发现新版本 v{}，可下载并更新（优先来源：{}）",
                    manifest.version,
                    route.primary.label()
                ),
                None => format!("发现新版本 v{}，可下载并更新", manifest.version),
            },
            UpdatePhase::Installing { version, stage } => stage.status_text(version),
            UpdatePhase::Error(error) => format!("更新失败：{error}"),
        }
    }

    pub fn route_summary(&self) -> String {
        route_summary(self.preference, self.last_route)
    }

    pub fn check_async(&mut self) {
        if self.is_busy() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.phase = UpdatePhase::Checking;
        let preference = self.preference;
        thread::spawn(move || {
            let route = resolve_route(preference);
            let result = fetch_manifest_for_primary(route.primary);
            let _ = sender.send(UpdateCheckOutcome { result, route });
        });
    }

    pub fn poll(&mut self) {
        self.poll_check();
        self.poll_install();
    }

    fn poll_check(&mut self) {
        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        self.receiver = None;
        self.last_route = Some(result.route);
        self.phase = match result.result {
            Ok(manifest) if is_newer(&self.current, &manifest.version) => {
                UpdatePhase::Available(manifest)
            }
            Ok(_) => UpdatePhase::UpToDate,
            Err(error) => UpdatePhase::Error(error),
        };
    }

    fn poll_install(&mut self) {
        let Some(receiver) = self.install_receiver.take() else {
            return;
        };
        let mut finished = false;
        loop {
            match receiver.try_recv() {
                Ok(InstallEvent::Stage(stage)) => {
                    if let UpdatePhase::Installing {
                        stage: current_stage,
                        ..
                    } = &mut self.phase
                    {
                        *current_stage = stage;
                    }
                }
                Ok(InstallEvent::Finished(Ok(()))) => {
                    self.exit_requested = true;
                    finished = true;
                    break;
                }
                Ok(InstallEvent::Finished(Err(error))) => {
                    self.phase = UpdatePhase::Error(error);
                    finished = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.phase = UpdatePhase::Error("更新进程意外中断".to_owned());
                    finished = true;
                    break;
                }
            }
        }
        if !finished {
            self.install_receiver = Some(receiver);
        }
    }

    pub fn install_available(&mut self) {
        let UpdatePhase::Available(manifest) = &self.phase else {
            return;
        };
        let manifest = manifest.clone();
        let version = manifest.version.clone();
        let total = manifest.asset.size;
        let update_root = self.update_root.clone();
        let primary = self
            .last_route
            .map(|route| route.primary)
            .unwrap_or(OfficialSource::Gitee);
        let (sender, receiver) = mpsc::channel();
        self.install_receiver = Some(receiver);
        self.phase = UpdatePhase::Installing {
            version,
            stage: InstallStage::Downloading {
                downloaded: 0,
                total,
            },
        };
        thread::spawn(move || {
            let result = download_and_prepare(&manifest, &update_root, primary, |stage| {
                let _ = sender.send(InstallEvent::Stage(stage));
            })
            .and_then(|new_exe| {
                let _ = sender.send(InstallEvent::Stage(InstallStage::Restarting));
                install_prepared_update(&new_exe)
            });
            let _ = sender.send(InstallEvent::Finished(result));
        });
    }
}

fn resolve_route(preference: UpdateSource) -> RouteDecision {
    resolve_route_with_detector(preference, detect_network_region)
}

fn resolve_route_with_detector<F>(preference: UpdateSource, detect_region: F) -> RouteDecision
where
    F: FnOnce() -> NetworkRegion,
{
    match preference {
        UpdateSource::Gitee => RouteDecision {
            primary: OfficialSource::Gitee,
            region: None,
        },
        UpdateSource::GitHub => RouteDecision {
            primary: OfficialSource::GitHub,
            region: None,
        },
        UpdateSource::Auto => {
            let region = detect_region();
            let primary = match region {
                NetworkRegion::MainlandChina | NetworkRegion::Unknown => OfficialSource::Gitee,
                NetworkRegion::Overseas => OfficialSource::GitHub,
            };
            RouteDecision {
                primary,
                region: Some(region),
            }
        }
    }
}

fn route_summary(preference: UpdateSource, last_route: Option<RouteDecision>) -> String {
    match preference {
        UpdateSource::Gitee => "Gitee 优先（失败自动回退 GitHub）".to_owned(),
        UpdateSource::GitHub => "GitHub 优先（失败自动回退 Gitee）".to_owned(),
        UpdateSource::Auto => match last_route.and_then(|route| route.region) {
            Some(NetworkRegion::MainlandChina) => "自动：检测到中国大陆网络，优先 Gitee".to_owned(),
            Some(NetworkRegion::Overseas) => "自动：检测到非中国大陆网络，优先 GitHub".to_owned(),
            Some(NetworkRegion::Unknown) => "自动：无法识别网络地区，默认优先 Gitee".to_owned(),
            None => "自动：中国大陆优先 Gitee，其他地区优先 GitHub；失败自动回退".to_owned(),
        },
    }
}

fn fetch_manifest_for_primary(primary: OfficialSource) -> Result<UpdateManifest, String> {
    let mut errors = Vec::new();
    for source in [primary, primary.opposite()] {
        let result = match source {
            OfficialSource::Gitee => fetch_gitee_manifest(),
            OfficialSource::GitHub => {
                fetch_manifest_from_url(GITHUB_MANIFEST_URL, "GitHub 更新清单", "GitHub", 8, 20)
            }
        };
        match result {
            Ok(manifest) => return Ok(manifest),
            Err(error) => errors.push(format!("{} 更新源：{error}", source.label())),
        }
    }
    Err(errors.join("；"))
}

fn detect_network_region() -> NetworkRegion {
    let (sender, receiver) = mpsc::channel();
    for url in IP_ECHO_URLS {
        let sender = sender.clone();
        thread::spawn(move || {
            let observed = probe_public_ip(url).map(|ip| (ip, is_mainland_china_ip(ip)));
            let _ = sender.send(observed);
        });
    }
    drop(sender);

    let deadline = Instant::now() + IP_DETECTION_TIMEOUT;
    let mut saw_overseas = false;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(Some((_, true))) => return NetworkRegion::MainlandChina,
            Ok(Some((_, false))) => saw_overseas = true,
            Ok(None) => {}
            Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if saw_overseas {
        NetworkRegion::Overseas
    } else {
        NetworkRegion::Unknown
    }
}

fn probe_public_ip(url: &str) -> Option<IpAddr> {
    let proxy = proxy_for_url(url);
    let mut command = hidden_command("curl.exe");
    command.args([
        "-fsSL",
        "--connect-timeout",
        "2",
        "--max-time",
        "4",
        "-H",
        "User-Agent: HeimowanMap-Updater",
    ]);
    apply_proxy(&mut command, proxy.as_ref());
    let output = command.arg(url).output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_public_ip(&output.stdout)
}

fn parse_public_ip(bytes: &[u8]) -> Option<IpAddr> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.split(|character: char| {
        !(character.is_ascii_hexdigit() || character == '.' || character == ':')
    })
    .find_map(|token| token.parse::<IpAddr>().ok())
}

fn fetch_gitee_manifest() -> Result<UpdateManifest, String> {
    let index = curl_get_bytes(GITEE_LATEST_RELEASE_API, "Gitee 更新索引", "Gitee", 6, 12)?;
    let manifest_url = gitee_manifest_url(&index)?;
    fetch_manifest_from_url(&manifest_url, "Gitee 更新清单", "Gitee", 6, 15)
}

fn gitee_manifest_url(index: &[u8]) -> Result<String, String> {
    let release: GiteeReleaseIndex = serde_json::from_slice(index)
        .map_err(|error| format!("Gitee 最新版本索引格式无效：{error}"))?;
    if release.tag_name.trim().is_empty() {
        return Err("Gitee 最新版本缺少标签".to_owned());
    }
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == "latest.json")
        .ok_or_else(|| "Gitee 最新版本尚未上传 latest.json".to_owned())?;
    if !asset.browser_download_url.starts_with(GITEE_RELEASE_PREFIX) {
        return Err("Gitee 清单地址不是官方仓库".to_owned());
    }
    Ok(asset.browser_download_url.clone())
}

fn fetch_manifest_from_url(
    url: &str,
    context: &str,
    source_label: &str,
    connect_timeout: u64,
    max_time: u64,
) -> Result<UpdateManifest, String> {
    let bytes = curl_get_bytes(url, context, source_label, connect_timeout, max_time)?;
    let manifest: UpdateManifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("更新清单格式无效：{error}"))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn curl_get_bytes(
    url: &str,
    context: &str,
    source_label: &str,
    connect_timeout: u64,
    max_time: u64,
) -> Result<Vec<u8>, String> {
    let proxy = proxy_for_url(url);
    let mut command = hidden_command("curl.exe");
    command
        .args(["-fsSL", "--connect-timeout"])
        .arg(connect_timeout.to_string())
        .arg("--max-time")
        .arg(max_time.to_string())
        .args(["-H", "User-Agent: HeimowanMap-Updater"]);
    apply_proxy(&mut command, proxy.as_ref());
    let output = command
        .arg(url)
        .output()
        .map_err(|error| format!("无法启动 curl：{error}"))?;
    if !output.status.success() {
        return Err(describe_curl_failure(
            context,
            &output.status,
            &output.stderr,
            proxy.as_ref(),
        ));
    }
    if output.stdout.is_empty() {
        return Err(format!("{source_label} 返回了空内容"));
    }
    Ok(output.stdout)
}

fn validate_manifest(manifest: &UpdateManifest) -> Result<(), String> {
    if !manifest.asset.url.starts_with(GITEE_RELEASE_PREFIX)
        && !manifest.asset.url.starts_with(GITHUB_RELEASE_PREFIX)
    {
        return Err("更新下载地址不是官方仓库".to_owned());
    }
    if manifest.tag.trim().is_empty()
        || !manifest
            .tag
            .chars()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-'))
    {
        return Err("更新清单缺少版本标签".to_owned());
    }
    if manifest.asset.sha256.len() != 64
        || !manifest
            .asset
            .sha256
            .chars()
            .all(|value| value.is_ascii_hexdigit())
    {
        return Err("更新清单缺少有效 SHA-256".to_owned());
    }
    if manifest.asset.size == 0 || manifest.asset.size > 200 * 1024 * 1024 {
        return Err("更新文件大小无效".to_owned());
    }
    if !manifest.asset.name.ends_with(".zip") || manifest.asset.name.contains(['/', '\\', ':']) {
        return Err("更新文件名称无效".to_owned());
    }
    Ok(())
}

fn download_and_prepare<F>(
    manifest: &UpdateManifest,
    update_root: &Path,
    primary: OfficialSource,
    mut report: F,
) -> Result<PathBuf, String>
where
    F: FnMut(InstallStage),
{
    let root = update_root.to_path_buf();
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|error| format!("无法创建更新目录：{error}"))?;
    let zip = root.join(&manifest.asset.name);
    let total = manifest.asset.size;
    report(InstallStage::Downloading {
        downloaded: 0,
        total,
    });
    let expected_hash = manifest.asset.sha256.to_ascii_lowercase();
    let mut errors = Vec::new();
    let mut verified = false;
    let candidates = download_candidates(manifest, primary);
    for (index, url) in candidates.iter().enumerate() {
        let source = if url.starts_with(GITEE_RELEASE_PREFIX) {
            "Gitee"
        } else if url.starts_with(GITHUB_RELEASE_PREFIX) {
            "GitHub"
        } else {
            "更新服务器"
        };
        match download_url_with_retries(url, &zip, total, &mut report) {
            Ok(()) => {
                report(InstallStage::Verifying);
                if hash_file(&zip)? == expected_hash {
                    verified = true;
                    break;
                }
                let _ = fs::remove_file(&zip);
                errors.push(format!("{source} 下载的更新包 SHA-256 校验失败"));
            }
            Err(error) => errors.push(format!("{source}：{error}")),
        }
        if index + 1 < candidates.len() {
            report(InstallStage::Downloading {
                downloaded: 0,
                total,
            });
        }
    }
    if !verified {
        return Err(format!("更新下载失败：{}", errors.join("；")));
    }
    report(InstallStage::Extracting);
    let extract = root.join("extract");
    fs::create_dir_all(&extract).map_err(|error| error.to_string())?;
    let status = hidden_command("tar.exe")
        .args(["-xf"])
        .arg(&zip)
        .arg("-C")
        .arg(&extract)
        .status()
        .map_err(|error| format!("无法解压更新：{error}"))?;
    let new_exe = extract.join("heimowan-map.exe");
    if !status.success() || !new_exe.is_file() {
        return Err("更新包中没有可执行文件".to_owned());
    }
    report(InstallStage::Preparing);
    Ok(new_exe)
}

fn download_candidates(manifest: &UpdateManifest, primary: OfficialSource) -> Vec<String> {
    if !manifest.asset.url.starts_with(GITEE_RELEASE_PREFIX)
        && !manifest.asset.url.starts_with(GITHUB_RELEASE_PREFIX)
    {
        return vec![manifest.asset.url.clone()];
    }
    let gitee = format!(
        "{GITEE_RELEASE_PREFIX}{}/{}",
        manifest.tag, manifest.asset.name
    );
    let github = format!(
        "{GITHUB_RELEASE_PREFIX}{}/{}",
        manifest.tag, manifest.asset.name
    );
    let ordered = match primary {
        OfficialSource::Gitee => [gitee, manifest.asset.url.clone(), github],
        OfficialSource::GitHub => [github, manifest.asset.url.clone(), gitee],
    };
    let mut candidates = Vec::new();
    for url in ordered {
        if !candidates.contains(&url) {
            candidates.push(url);
        }
    }
    candidates
}

fn download_url_with_retries<F>(
    url: &str,
    zip: &Path,
    total: u64,
    report: &mut F,
) -> Result<(), String>
where
    F: FnMut(InstallStage),
{
    let proxy = proxy_for_url(url);
    let mut last_error = "下载失败".to_owned();
    for attempt in 1..=DOWNLOAD_ATTEMPTS_PER_SOURCE {
        let existing = fs::metadata(zip)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        if existing == total {
            report(InstallStage::Downloading {
                downloaded: total,
                total,
            });
            return Ok(());
        }
        if existing > total {
            let _ = fs::remove_file(zip);
        }
        let resume = fs::metadata(zip)
            .map(|metadata| metadata.len() > 0)
            .unwrap_or(false);
        let mut command = hidden_command("curl.exe");
        command.args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--speed-time",
            "30",
            "--speed-limit",
            "1024",
            "--max-time",
            "600",
            "-H",
            "User-Agent: HeimowanMap-Updater",
        ]);
        if resume {
            command.args(["-C", "-"]);
        }
        apply_proxy(&mut command, proxy.as_ref());
        command.arg("-o").arg(zip).arg(url);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("无法启动下载程序：{error}"))?;

        let mut last_downloaded = u64::MAX;
        let status = loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("无法读取下载状态：{error}"))?
            {
                break status;
            }
            let downloaded = fs::metadata(zip)
                .map(|metadata| metadata.len())
                .unwrap_or(0)
                .min(total);
            if downloaded != last_downloaded {
                last_downloaded = downloaded;
                report(InstallStage::Downloading { downloaded, total });
            }
            thread::sleep(Duration::from_millis(75));
        };
        let downloaded = fs::metadata(zip)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        report(InstallStage::Downloading {
            downloaded: downloaded.min(total),
            total,
        });
        let mut stderr = Vec::new();
        if let Some(mut error_output) = child.stderr.take() {
            let _ = error_output.read_to_end(&mut stderr);
        }
        if status.success() && downloaded == total {
            return Ok(());
        }
        let error = if status.success() {
            format!("更新文件大小不符（收到 {downloaded} / {total} 字节）")
        } else {
            describe_curl_failure("下载更新", &status, &stderr, proxy.as_ref())
        };
        last_error = format!("{error}（第 {attempt}/{DOWNLOAD_ATTEMPTS_PER_SOURCE} 次）");
        let stderr_text = String::from_utf8_lossy(&stderr).to_ascii_lowercase();
        let range_failure = matches!(status.code(), Some(33) | Some(36))
            || stderr_text.contains("416")
            || stderr_text.contains("byte range");
        if range_failure || downloaded > total {
            let _ = fs::remove_file(zip);
        }
        if attempt < DOWNLOAD_ATTEMPTS_PER_SOURCE {
            thread::sleep(Duration::from_millis(350));
        }
    }
    Err(last_error)
}

fn install_prepared_update(new_exe: &Path) -> Result<(), String> {
    let current =
        std::env::current_exe().map_err(|error| format!("无法确定当前程序路径：{error}"))?;
    let backup = replace_executable(new_exe, &current)?;
    if let Err(error) = launch_and_confirm(&current) {
        restore_backup(&backup, &current);
        return Err(format!("新版本启动失败，已恢复旧版本：{error}"));
    }
    Ok(())
}

fn replace_executable(new_exe: &Path, target: &Path) -> Result<PathBuf, String> {
    if !new_exe.is_file() {
        return Err("更新目录中找不到新版本程序".to_owned());
    }
    let backup = backup_path(target)?;
    clear_readonly(target);
    clear_readonly(&backup);
    if backup.exists() {
        fs::remove_file(&backup).map_err(|error| format!("无法清理旧更新备份：{error}"))?;
    }
    fs::rename(target, &backup)
        .map_err(|error| format!("无法重命名旧程序，请关闭其他正在运行的地图助手实例：{error}"))?;

    let result = (|| -> Result<(), String> {
        fs::copy(new_exe, target).map_err(|error| format!("无法写入新版本程序：{error}"))?;
        let installed = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(target)
            .map_err(|error| format!("无法打开新版本程序：{error}"))?;
        installed
            .sync_all()
            .map_err(|error| format!("无法同步新版本程序：{error}"))?;
        let expected = hash_file(new_exe)?;
        let actual = hash_file(target)?;
        if actual != expected {
            return Err("替换后的程序 SHA-256 校验失败".to_owned());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(target);
        let _ = fs::rename(&backup, target);
        return Err(error);
    }
    Ok(backup)
}

fn launch_and_confirm(target: &Path) -> Result<(), String> {
    let directory = target
        .parent()
        .ok_or_else(|| "新版本程序路径无效".to_owned())?;
    let mut child = Command::new(target)
        .current_dir(directory)
        .spawn()
        .map_err(|error| error.to_string())?;
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(100));
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!("进程提前退出（{status}）"));
        }
    }
    Ok(())
}

fn restore_backup(backup: &Path, target: &Path) {
    clear_readonly(target);
    clear_readonly(backup);
    let _ = fs::remove_file(target);
    if fs::rename(backup, target).is_err() {
        let _ = fs::copy(backup, target);
    }
}

fn backup_path(target: &Path) -> Result<PathBuf, String> {
    let file_name = target
        .file_name()
        .ok_or_else(|| "当前程序文件名无效".to_owned())?;
    let mut backup_name = file_name.to_os_string();
    backup_name.push(".bak");
    Ok(target.with_file_name(backup_name))
}

#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

pub fn cleanup_update_backup() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let Ok(backup) = backup_path(&current) else {
        return;
    };
    if !backup.exists() {
        return;
    }
    thread::spawn(move || {
        for _ in 0..30 {
            clear_readonly(&backup);
            if !backup.exists() || fs::remove_file(&backup).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
    });
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("无法打开文件计算哈希：{error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("无法读取文件计算哈希：{error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn update_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(std::env::temp_dir)
        .join(".heimowan-update")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProxyRoute {
    url: String,
    source: ProxySource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProxySource {
    Environment,
    WindowsSystem,
}

impl ProxySource {
    fn label(self) -> &'static str {
        match self {
            Self::Environment => "环境变量代理",
            Self::WindowsSystem => "Windows 系统代理",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProxyEnvironment {
    https_proxy: Option<String>,
    all_proxy: Option<String>,
    no_proxy: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WindowsProxySettings {
    enabled: bool,
    server: String,
    bypass: String,
}

fn proxy_for_url(url: &str) -> Option<ProxyRoute> {
    select_proxy(
        url,
        &process_proxy_environment(),
        &read_windows_proxy_settings(),
    )
}

fn process_proxy_environment() -> ProxyEnvironment {
    let read = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    ProxyEnvironment {
        https_proxy: read(&["HTTPS_PROXY", "https_proxy"]),
        all_proxy: read(&["ALL_PROXY", "all_proxy"]),
        no_proxy: read(&["NO_PROXY", "no_proxy"]),
    }
}

fn select_proxy(
    url: &str,
    environment: &ProxyEnvironment,
    system: &WindowsProxySettings,
) -> Option<ProxyRoute> {
    let host = url_host(url)?;
    if let Some(server) = environment
        .https_proxy
        .as_deref()
        .or(environment.all_proxy.as_deref())
    {
        if should_bypass_proxy(host, environment.no_proxy.as_deref().unwrap_or("")) {
            return None;
        }
        return Some(ProxyRoute {
            url: normalize_proxy_url(server, None),
            source: ProxySource::Environment,
        });
    }
    if !system.enabled || should_bypass_proxy(host, &system.bypass) {
        return None;
    }
    proxy_server_for_https(&system.server).map(|url| ProxyRoute {
        url,
        source: ProxySource::WindowsSystem,
    })
}

fn url_host(url: &str) -> Option<&str> {
    let authority = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if authority.starts_with('[') {
        authority
            .strip_prefix('[')?
            .split_once(']')
            .map(|(host, _)| host)
    } else {
        Some(authority.split(':').next().unwrap_or(authority))
    }
}

fn normalize_proxy_url(server: &str, hint: Option<&str>) -> String {
    let server = server.trim();
    if server.contains("://") {
        server.to_owned()
    } else if hint.is_some_and(|hint| hint.eq_ignore_ascii_case("socks")) {
        format!("socks5h://{server}")
    } else {
        format!("http://{server}")
    }
}

fn proxy_server_for_https(server: &str) -> Option<String> {
    let server = server.trim();
    if server.is_empty() {
        return None;
    }
    if !server.contains('=') {
        return Some(normalize_proxy_url(server, None));
    }
    let mut http_fallback = None;
    let mut socks_fallback = None;
    for entry in server.split(';') {
        let Some((protocol, address)) = entry.split_once('=') else {
            continue;
        };
        let protocol = protocol.trim();
        let address = address.trim();
        if address.is_empty() {
            continue;
        }
        if protocol.eq_ignore_ascii_case("https") {
            return Some(normalize_proxy_url(address, None));
        }
        if protocol.eq_ignore_ascii_case("http") {
            http_fallback = Some(normalize_proxy_url(address, None));
        } else if protocol.eq_ignore_ascii_case("socks") {
            socks_fallback = Some(normalize_proxy_url(address, Some("socks")));
        }
    }
    http_fallback.or(socks_fallback)
}

fn should_bypass_proxy(host: &str, rules: &str) -> bool {
    let host = host.trim_matches('.').to_ascii_lowercase();
    for raw in rules.split([';', ',']) {
        let mut rule = raw.trim().to_ascii_lowercase();
        if rule.is_empty() {
            continue;
        }
        if rule == "<local>" {
            if !host.contains('.') {
                return true;
            }
            continue;
        }
        if let Some((_, rest)) = rule.split_once("://") {
            rule = rest.to_owned();
        }
        if let Some((_, host)) = rule.rsplit_once('@') {
            rule = host.to_owned();
        }
        if rule.starts_with('[') {
            rule = rule
                .strip_prefix('[')
                .unwrap_or(&rule)
                .split_once(']')
                .map_or_else(|| rule.clone(), |(host, _)| host.to_owned());
        } else if rule.matches(':').count() == 1 {
            rule = rule.split(':').next().unwrap_or(&rule).to_owned();
        }
        if rule == "*" {
            return true;
        }
        if rule.contains('*') {
            if wildcard_host_match(rule.trim_end_matches('.'), &host) {
                return true;
            }
            continue;
        }
        let pattern = rule.trim_start_matches('.').trim_end_matches('.');
        if !pattern.is_empty() && (host == pattern || host.ends_with(&format!(".{pattern}"))) {
            return true;
        }
    }
    false
}

fn wildcard_host_match(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let (mut pattern_index, mut value_index) = (0, 0);
    let (mut star, mut retry) = (None, 0);
    while value_index < value.len() {
        if pattern_index < pattern.len() && pattern[pattern_index] == value[value_index] {
            pattern_index += 1;
            value_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
            star = Some(pattern_index);
            retry = value_index;
            pattern_index += 1;
        } else if let Some(star_index) = star {
            retry += 1;
            value_index = retry;
            pattern_index = star_index + 1;
        } else {
            return false;
        }
    }
    while pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

fn apply_proxy(command: &mut Command, proxy: Option<&ProxyRoute>) {
    if let Some(proxy) = proxy {
        command.arg("--proxy").arg(&proxy.url);
    }
}

#[cfg(windows)]
fn read_windows_proxy_settings() -> WindowsProxySettings {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    const INTERNET_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_dword(key: &[u16], value: &str) -> Option<u32> {
        let name = wide(value);
        let mut data = 0_u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut data as *mut u32).cast::<c_void>(),
                &mut size,
            )
        };
        (status == 0).then_some(data)
    }

    fn read_string(key: &[u16], value: &str) -> Option<String> {
        let name = wide(value);
        let mut size = 0_u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        if status != 0 || size == 0 {
            return None;
        }
        let mut buffer = vec![0_u16; (size as usize).div_ceil(2)];
        let mut actual = size;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast::<c_void>(),
                &mut actual,
            )
        };
        if status != 0 {
            return None;
        }
        let units = (actual as usize / 2).min(buffer.len());
        let units = buffer[..units]
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(units);
        String::from_utf16(&buffer[..units]).ok()
    }

    let key = wide(INTERNET_SETTINGS);
    WindowsProxySettings {
        enabled: read_dword(&key, "ProxyEnable").unwrap_or(0) != 0,
        server: read_string(&key, "ProxyServer").unwrap_or_default(),
        bypass: read_string(&key, "ProxyOverride").unwrap_or_default(),
    }
}

#[cfg(not(windows))]
fn read_windows_proxy_settings() -> WindowsProxySettings {
    WindowsProxySettings::default()
}

fn describe_curl_failure(
    context: &str,
    status: &ExitStatus,
    stderr: &[u8],
    proxy: Option<&ProxyRoute>,
) -> String {
    let code = status.code();
    let reason = match code {
        Some(5) => "无法解析代理服务器",
        Some(6) => "无法解析域名",
        Some(7) => "无法连接服务器或代理",
        Some(18) => "下载被中断",
        Some(22) => "服务器返回 HTTP 错误",
        Some(23) => "无法写入更新文件",
        Some(28) => "连接超时",
        Some(35) => "TLS 握手失败",
        Some(56) => "网络连接中断",
        Some(60) => "证书校验失败",
        _ => "curl 请求失败",
    };
    let route = proxy.map_or("直连", |proxy| proxy.source.label());
    let code = code.map_or_else(|| "未知退出码".to_owned(), |code| format!("curl {code}"));
    let mut message = format!("{context}：{reason}（{route}，{code}）");
    if let Some(detail) = summarize_curl_stderr(stderr) {
        message.push('：');
        message.push_str(&detail);
    }
    message
}

fn summarize_curl_stderr(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let line = line.strip_prefix("curl: ").unwrap_or(line);
    let line = line
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map_or(line, |(_, rest)| rest.trim());
    if line.is_empty() {
        return None;
    }
    Some(line.chars().take(140).collect())
}

fn hidden_command(program: &str) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    let bytes_float = bytes as f64;
    if bytes_float >= MIB {
        format!("{:.1} MB", bytes_float / MIB)
    } else if bytes_float >= KIB {
        format!("{:.0} KB", bytes_float / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn is_newer(current: &str, candidate: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

fn parse_version(version: &str) -> (u64, u64, u64) {
    let mut parts = version
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(|character| character.is_ascii_digit())
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(0)
        });
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.2.0", "v0.10.0"));
        assert!(is_newer("0.2.9", "0.3.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("1.0.0", "0.9.9"));
    }

    #[test]
    fn updater_only_accepts_official_release_assets() {
        let mut manifest: UpdateManifest = serde_json::from_str(
            r#"{"version":"0.2.1","tag":"v0.2.1","asset":{"name":"heimowan-map-0.2.1-win-x64.zip","url":"https://github.com/slancyking/HeimowanMap/releases/download/v0.2.1/heimowan-map-0.2.1-win-x64.zip","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":123}}"#,
        )
        .unwrap();
        assert!(validate_manifest(&manifest).is_ok());
        manifest.asset.url = "https://example.com/evil.zip".into();
        assert!(validate_manifest(&manifest).is_err());

        manifest.asset.url = "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.1/heimowan-map-0.2.1-win-x64.zip".into();
        assert!(validate_manifest(&manifest).is_ok());

        manifest.tag = "../other".into();
        assert!(validate_manifest(&manifest).is_err());
    }

    #[test]
    fn gitee_latest_release_index_selects_its_downloadable_manifest() {
        let index = br#"{
            "id": 123,
            "tag_name": "v0.2.22",
            "assets": [
                {"name":"heimowan-map-0.2.22-win-x64.zip","browser_download_url":"https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip"},
                {"name":"latest.json","browser_download_url":"https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/latest.json"}
            ]
        }"#;
        assert_eq!(
            gitee_manifest_url(index).unwrap(),
            "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/latest.json"
        );
        let wrong_host = br#"{"tag_name":"v0.2.22","assets":[{"name":"latest.json","browser_download_url":"https://example.com/latest.json"}]}"#;
        assert!(gitee_manifest_url(wrong_host).is_err());
    }

    #[test]
    fn updater_orders_download_candidates_by_preferred_source_with_official_fallback() {
        let manifest = UpdateManifest {
            version: "0.2.22".to_owned(),
            tag: "v0.2.22".to_owned(),
            notes: String::new(),
            asset: UpdateAsset {
                name: "heimowan-map-0.2.22-win-x64.zip".to_owned(),
                url: "https://github.com/slancyking/HeimowanMap/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip".to_owned(),
                sha256: "a".repeat(64),
                size: 123,
            },
        };
        assert_eq!(
            download_candidates(&manifest, OfficialSource::Gitee),
            vec![
                "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip",
                "https://github.com/slancyking/HeimowanMap/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip",
            ]
        );
        assert_eq!(
            download_candidates(&manifest, OfficialSource::GitHub),
            vec![
                "https://github.com/slancyking/HeimowanMap/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip",
                "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip",
            ]
        );
    }

    #[test]
    fn auto_update_source_prefers_gitee_for_mainland_and_github_elsewhere() {
        let mainland =
            resolve_route_with_detector(UpdateSource::Auto, || NetworkRegion::MainlandChina);
        assert_eq!(mainland.primary, OfficialSource::Gitee);
        assert_eq!(mainland.region, Some(NetworkRegion::MainlandChina));

        let overseas = resolve_route_with_detector(UpdateSource::Auto, || NetworkRegion::Overseas);
        assert_eq!(overseas.primary, OfficialSource::GitHub);
        assert_eq!(overseas.region, Some(NetworkRegion::Overseas));

        let unknown = resolve_route_with_detector(UpdateSource::Auto, || NetworkRegion::Unknown);
        assert_eq!(unknown.primary, OfficialSource::Gitee);
        assert_eq!(unknown.region, Some(NetworkRegion::Unknown));
    }

    #[test]
    fn manual_update_sources_do_not_run_ip_detection() {
        let gitee = resolve_route_with_detector(UpdateSource::Gitee, || {
            panic!("manual source must not probe the public IP")
        });
        assert_eq!(gitee.primary, OfficialSource::Gitee);
        assert_eq!(gitee.region, None);

        let github = resolve_route_with_detector(UpdateSource::GitHub, || {
            panic!("manual source must not probe the public IP")
        });
        assert_eq!(github.primary, OfficialSource::GitHub);
        assert_eq!(github.region, None);
    }

    #[test]
    fn public_ip_parser_reads_plain_and_text_responses() {
        assert_eq!(
            parse_public_ip(b"64.176.45.23\r\n"),
            Some("64.176.45.23".parse().unwrap())
        );
        assert_eq!(
            parse_public_ip("当前 IP：115.152.56.4  来自于：中国 江西 九江  电信".as_bytes()),
            Some("115.152.56.4".parse().unwrap())
        );
        assert_eq!(
            parse_public_ip(b"2401:c080:3800:29ae:5400:5ff:fe2c:d498\n"),
            Some("2401:c080:3800:29ae:5400:5ff:fe2c:d498".parse().unwrap())
        );
        assert_eq!(parse_public_ip(b"<html>challenge</html>"), None);
    }

    #[test]
    fn download_progress_reports_bytes_and_percentage() {
        let connecting = InstallStage::Downloading {
            downloaded: 0,
            total: 2 * 1024 * 1024,
        };
        assert_eq!(connecting.status_text("0.2.10"), "正在连接下载服务器…");
        assert!(connecting.progress_text().is_none());

        let stage = InstallStage::Downloading {
            downloaded: 1024 * 1024,
            total: 2 * 1024 * 1024,
        };

        assert_eq!(stage.progress(), 0.5);
        assert_eq!(
            stage.progress_text().as_deref(),
            Some("1.0 MB / 2.0 MB · 50%")
        );
    }

    #[test]
    fn post_download_stages_are_busy_and_indeterminate() {
        for stage in [
            InstallStage::Verifying,
            InstallStage::Extracting,
            InstallStage::Preparing,
        ] {
            assert_eq!(stage.progress(), 0.0);
            assert!(stage.progress_text().is_none());
        }
        assert_eq!(InstallStage::Restarting.progress(), 1.0);

        let manager = UpdateManager {
            current: "0.2.1".to_owned(),
            preference: UpdateSource::Auto,
            last_route: None,
            phase: UpdatePhase::Installing {
                version: "0.2.2".to_owned(),
                stage: InstallStage::Verifying,
            },
            update_root: PathBuf::new(),
            receiver: None,
            install_receiver: None,
            exit_requested: false,
        };
        assert!(manager.is_busy());
        assert_eq!(manager.progress(), Some(0.0));
        assert_eq!(manager.status_text(), "正在校验更新包（SHA-256）…");
    }

    #[test]
    fn windows_system_proxy_is_used_for_https_requests() {
        let system = WindowsProxySettings {
            enabled: true,
            server: "127.0.0.1:7890".to_owned(),
            bypass: "<local>;*.local.example".to_owned(),
        };
        let route = select_proxy(
            "https://github.com/slancyking/HeimowanMap/releases/latest",
            &ProxyEnvironment::default(),
            &system,
        )
        .unwrap();

        assert_eq!(route.url, "http://127.0.0.1:7890");
        assert_eq!(route.source, ProxySource::WindowsSystem);
    }

    #[test]
    fn protocol_specific_and_socks_system_proxies_are_supported() {
        assert_eq!(
            proxy_server_for_https("http=127.0.0.1:8080;https=127.0.0.1:7890;socks=127.0.0.1:7891")
                .as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            proxy_server_for_https("socks=127.0.0.1:7891").as_deref(),
            Some("socks5h://127.0.0.1:7891")
        );
    }

    #[test]
    fn environment_proxy_wins_and_no_proxy_bypasses_the_request() {
        let environment = ProxyEnvironment {
            https_proxy: Some("socks5://127.0.0.1:1080".to_owned()),
            all_proxy: None,
            no_proxy: None,
        };
        let system = WindowsProxySettings {
            enabled: true,
            server: "127.0.0.1:7890".to_owned(),
            bypass: String::new(),
        };
        let route = select_proxy("https://github.com/releases", &environment, &system).unwrap();
        assert_eq!(route.url, "socks5://127.0.0.1:1080");
        assert_eq!(route.source, ProxySource::Environment);

        let bypassed = ProxyEnvironment {
            no_proxy: Some("github.com,example.com".to_owned()),
            ..environment
        };
        assert!(select_proxy("https://github.com/releases", &bypassed, &system).is_none());
        assert!(should_bypass_proxy(
            "api.github.com",
            "*.github.com;localhost"
        ));
        assert!(!should_bypass_proxy("github.com", "*.github.com;localhost"));
        assert!(!should_bypass_proxy("github.com", "<local>;localhost"));
        assert!(should_bypass_proxy("127.0.0.1", "localhost;127.*"));
    }

    #[test]
    fn curl_errors_are_reduced_to_a_useful_reason() {
        assert_eq!(
            summarize_curl_stderr(
                b"curl: (28) Failed to connect to github.com port 443 after 8002 ms: Timeout\n"
            )
            .as_deref(),
            Some("Failed to connect to github.com port 443 after 8002 ms: Timeout")
        );
    }

    #[test]
    fn native_replacement_overwrites_a_read_only_executable() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("heimowan-map.exe");
        let replacement = temp.path().join("replacement.exe");
        fs::write(&target, b"old version").unwrap();
        let mut permissions = fs::metadata(&target).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions).unwrap();
        fs::write(&replacement, b"new version payload").unwrap();
        let backup = replace_executable(&replacement, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new version payload");
        assert!(!fs::metadata(&target).unwrap().permissions().readonly());
        assert_eq!(backup, target.with_file_name("heimowan-map.exe.bak"));
        assert_eq!(fs::read(backup).unwrap(), b"old version");
    }

    #[test]
    fn native_replacement_leaves_target_unchanged_when_new_file_is_missing() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("heimowan-map.exe");
        fs::write(&target, b"old version").unwrap();

        assert!(replace_executable(&temp.path().join("missing.exe"), &target).is_err());
        assert_eq!(fs::read(target).unwrap(), b"old version");
    }

    #[cfg(windows)]
    #[test]
    fn native_replacement_can_rename_a_running_executable() {
        let system_cmd = PathBuf::from(r"C:\Windows\System32\cmd.exe");
        if !system_cmd.is_file() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("running.exe");
        let replacement = temp.path().join("replacement.exe");
        fs::copy(&system_cmd, &target).unwrap();
        fs::write(&replacement, b"new payload").unwrap();
        let mut child = Command::new(&target)
            .args(["/C", "ping", "127.0.0.1", "-n", "10"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_millis(150));

        let backup = replace_executable(&replacement, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new payload");
        assert!(fs::metadata(backup).unwrap().len() > 1024);
        let _ = child.kill();
        let _ = child.wait();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires network access to the official update sources"]
    fn live_manifest_fetch_uses_the_detected_network_route() {
        let route = resolve_route(UpdateSource::Auto);
        println!("detected route: {route:?}");
        let manifest = fetch_manifest_for_primary(route.primary).unwrap();
        assert!(is_newer("0.2.0", &manifest.version));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires network access to public IP echo services"]
    fn live_region_detection_is_not_unknown() {
        let region = detect_network_region();
        println!("detected region: {region:?}");
        assert_ne!(region, NetworkRegion::Unknown);
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_download_resumes_with_http_range_and_succeeds() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body: Arc<Vec<u8>> = Arc::new((0..65_536).map(|value| (value % 251) as u8).collect());
        let server_body = Arc::clone(&body);
        let saw_range = Arc::new(AtomicBool::new(false));
        let server_range = Arc::clone(&saw_range);
        let server = thread::spawn(move || {
            let first = {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut byte = [0_u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream
                    .write_all(&server_body[..server_body.len() / 2])
                    .unwrap();
                stream.flush().unwrap();
                stream
            };
            drop(first);

            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0_u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
            server_range.store(request.contains("range: bytes="), Ordering::SeqCst);
            let start = server_body.len() / 2;
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                server_body.len() - start,
                start,
                server_body.len() - 1,
                server_body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&server_body[start..]).unwrap();
            stream.flush().unwrap();
        });

        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("resumed.zip");
        let mut saw_partial = false;
        download_url_with_retries(
            &format!("http://{address}/asset.zip"),
            &zip,
            body.len() as u64,
            &mut |stage| {
                if let InstallStage::Downloading { downloaded, .. } = stage {
                    saw_partial |= downloaded > 0 && downloaded < body.len() as u64;
                }
            },
        )
        .unwrap();
        server.join().unwrap();

        assert!(saw_partial);
        assert!(saw_range.load(Ordering::SeqCst));
        assert_eq!(fs::read(zip).unwrap().as_slice(), body.as_slice());
    }

    #[cfg(windows)]
    #[test]
    fn slow_download_never_blocks_ui_polling() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::Instant;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = b"not-a-real-update";
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            thread::sleep(Duration::from_millis(350));
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        });
        let temp = tempfile::tempdir().unwrap();
        let manifest = UpdateManifest {
            version: "9.9.9".to_owned(),
            tag: "v9.9.9".to_owned(),
            notes: String::new(),
            asset: UpdateAsset {
                name: "test.zip".to_owned(),
                url: format!("http://{address}/test.zip"),
                sha256: "0".repeat(64),
                size: body.len() as u64,
            },
        };
        let mut manager = UpdateManager {
            current: "0.2.3".to_owned(),
            preference: UpdateSource::Auto,
            last_route: None,
            phase: UpdatePhase::Available(manifest),
            update_root: temp.path().join("update"),
            receiver: None,
            install_receiver: None,
            exit_requested: false,
        };

        let started = Instant::now();
        manager.install_available();
        assert!(started.elapsed() < Duration::from_millis(150));
        assert!(manager.is_installing());

        let deadline = Instant::now() + Duration::from_secs(45);
        let mut saw_progress = false;
        while Instant::now() < deadline && manager.is_installing() {
            let poll_started = Instant::now();
            manager.poll();
            assert!(poll_started.elapsed() < Duration::from_millis(50));
            saw_progress |= manager.progress().is_some();
            thread::sleep(Duration::from_millis(20));
        }

        assert!(saw_progress);
        assert!(!manager.is_installing());
        assert!(matches!(manager.phase, UpdatePhase::Error(_)));
        server.join().unwrap();
    }
}
