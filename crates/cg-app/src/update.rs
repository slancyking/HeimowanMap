use crate::china_ip::is_mainland_china_ip;
use crate::content::{self, GATHERING_PACK_ID};
use cg_core::ClientKind;
use cg_settings::UpdateSource;
use cg_update_protocol::{
    expected_asset_name, ContentPayload, SemanticVersion, SignedContentManifest,
    SignedUpdateManifest, UpdatePayload, TRUSTED_RELEASE_KEYS, UPDATER_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const GITHUB_LATEST_ASSET_PREFIX: &str =
    "https://github.com/slancyking/HeimowanMap/releases/latest/download/";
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

fn bundled_gathering_revision() -> u64 {
    option_env!("HEIMOWAN_GATHERING_REVISION")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOrigin {
    Startup,
    Manual,
}

struct UpdateCheckOutcome {
    origin: CheckOrigin,
    result: Result<UpdateChoice, String>,
    route: RouteDecision,
}

#[derive(Clone, Debug)]
struct UpdateChoice {
    app: Option<UpdatePayload>,
    gathering: Option<SignedContentManifest>,
}

impl UpdateChoice {
    fn label(&self) -> String {
        match (&self.app, &self.gathering) {
            (Some(app), None) => format!("v{}", app.version),
            (None, Some(content)) => format!("资料包 r{}", content.payload.revision),
            (Some(app), Some(content)) => {
                format!("v{} + 资料包 r{}", app.version, content.payload.revision)
            }
            (None, None) => "当前版本".to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available {
        choice: Box<UpdateChoice>,
        prompt: bool,
    },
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
            Self::Downloading { .. } => format!("正在下载 {version} 更新…"),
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
    profile: ClientKind,
    data_dir: PathBuf,
    preference: UpdateSource,
    last_route: Option<RouteDecision>,
    phase: UpdatePhase,
    update_root: PathBuf,
    receiver: Option<Receiver<UpdateCheckOutcome>>,
    install_receiver: Option<Receiver<InstallEvent>>,
    exit_requested: bool,
}

impl UpdateManager {
    pub fn new(current: impl Into<String>, profile: ClientKind, data_dir: PathBuf) -> Self {
        Self {
            current: current.into(),
            profile,
            data_dir,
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
        matches!(self.phase, UpdatePhase::Available { .. })
    }

    pub fn startup_prompt(&self) -> Option<String> {
        match &self.phase {
            UpdatePhase::Available {
                choice,
                prompt: true,
            } => Some(choice.label()),
            _ => None,
        }
    }

    pub fn dismiss_prompt(&mut self) {
        if let UpdatePhase::Available { prompt, .. } = &mut self.phase {
            *prompt = false;
        }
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
            UpdatePhase::Available { choice, .. } => match self.last_route {
                Some(route) => format!(
                    "发现可用更新 {}，可下载并更新（优先来源：{}）",
                    choice.label(),
                    route.primary.label()
                ),
                None => format!("发现可用更新 {}，可下载并更新", choice.label()),
            },
            UpdatePhase::Installing { version, stage } => stage.status_text(version),
            UpdatePhase::Error(error) => format!("更新失败：{error}"),
        }
    }

    pub fn route_summary(&self) -> String {
        route_summary(self.preference, self.last_route)
    }

    pub fn check_async(&mut self, origin: CheckOrigin) {
        if self.is_busy()
            || (origin == CheckOrigin::Startup && !matches!(self.phase, UpdatePhase::Idle))
        {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.phase = UpdatePhase::Checking;
        let preference = self.preference;
        let profile = self.profile;
        let current = self.current.clone();
        let data_dir = self.data_dir.clone();
        thread::spawn(move || {
            let route = resolve_route(preference);
            let result = fetch_update_choice(
                route.primary,
                profile,
                &current,
                &data_dir,
                preference == UpdateSource::Auto,
            );
            let _ = sender.send(UpdateCheckOutcome {
                origin,
                result,
                route,
            });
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
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.receiver = None;
                self.phase = UpdatePhase::Error("更新检查意外中断".to_owned());
                return;
            }
        };
        self.receiver = None;
        self.last_route = Some(result.route);
        self.phase = match result.result {
            Ok(choice) if choice.app.is_some() || choice.gathering.is_some() => {
                UpdatePhase::Available {
                    choice: Box::new(choice),
                    prompt: result.origin == CheckOrigin::Startup,
                }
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
        let UpdatePhase::Available { choice, .. } = &self.phase else {
            return;
        };
        let choice = choice.clone();
        let version = choice.label();
        let total = choice
            .app
            .as_ref()
            .map(|payload| payload.asset.size)
            .or_else(|| {
                choice
                    .gathering
                    .as_ref()
                    .map(|content| content.payload.asset.size)
            })
            .unwrap_or(0);
        let update_root = self.update_root.clone();
        let data_dir = self.data_dir.clone();
        let primary = self
            .last_route
            .map(|route| route.primary)
            .unwrap_or(OfficialSource::Gitee);
        let profile = self.profile;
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
            let result = (|| -> Result<(), String> {
                let prepared_app = if let Some(payload) = &choice.app {
                    Some(download_and_prepare(
                        payload,
                        profile,
                        &update_root,
                        primary,
                        |stage| {
                            let _ = sender.send(InstallEvent::Stage(stage));
                        },
                    )?)
                } else {
                    None
                };
                let content_zip = if let Some(content) = &choice.gathering {
                    Some(download_content_package(
                        content,
                        &update_root,
                        primary,
                        |stage| {
                            let _ = sender.send(InstallEvent::Stage(stage));
                        },
                    )?)
                } else {
                    None
                };
                if let (Some(content), Some(zip)) = (&choice.gathering, content_zip) {
                    let _ = sender.send(InstallEvent::Stage(InstallStage::Preparing));
                    content::install_content_pack(
                        content,
                        &zip,
                        &update_root,
                        &data_dir,
                        profile,
                        env!("CARGO_PKG_VERSION"),
                    )?;
                }
                let _ = sender.send(InstallEvent::Stage(InstallStage::Restarting));
                if let (Some(prepared), Some(payload)) = (prepared_app, &choice.app) {
                    launch_update_helper(&prepared, payload, profile, &update_root)
                } else {
                    restart_self_after_content_update()
                }
            })();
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

fn channel_manifest_name(profile: ClientKind) -> String {
    format!("update-{}.json", profile.id())
}

fn content_manifest_name(profile: ClientKind) -> String {
    format!("update-{}-{}.json", profile.id(), GATHERING_PACK_ID)
}

fn fetch_update_choice(
    primary: OfficialSource,
    profile: ClientKind,
    current: &str,
    data_dir: &Path,
    compare_sources: bool,
) -> Result<UpdateChoice, String> {
    let app_result = fetch_manifest_for_request(primary, profile, compare_sources);
    let content_result = fetch_content_manifest_for_primary(primary, profile, current);
    let mut errors = Vec::new();
    let app = match app_result {
        Ok(payload) if payload.is_newer_than(current) => Some(payload),
        Ok(_) => None,
        Err(error) => {
            errors.push(error);
            None
        }
    };
    let installed_revision =
        content::installed_content_revision(data_dir, profile, GATHERING_PACK_ID, current)
            .unwrap_or_else(bundled_gathering_revision);
    let gathering = match content_result {
        Ok(manifest) if manifest.payload.revision > installed_revision => Some(manifest),
        Ok(_) => None,
        Err(error) => {
            errors.push(error);
            None
        }
    };
    if app.is_none() && gathering.is_none() && !errors.is_empty() {
        if current.contains('-') {
            // Local/pre-release builds may run before a signed channel is
            // published. Do not show a startup update error while no newer
            // signed artifact exists; stable builds remain strict.
            return Ok(UpdateChoice {
                app: None,
                gathering: None,
            });
        }
        return Err(errors.join("；"));
    }
    Ok(UpdateChoice { app, gathering })
}

fn fetch_content_manifest_for_primary(
    primary: OfficialSource,
    profile: ClientKind,
    current: &str,
) -> Result<SignedContentManifest, String> {
    let mut errors = Vec::new();
    for source in [primary, primary.opposite()] {
        match fetch_content_manifest_from_source(source, profile, current) {
            Ok(manifest) => return Ok(manifest),
            Err(error) => errors.push(format!("{} 资料源：{error}", source.label())),
        }
    }
    Err(errors.join("；"))
}

fn fetch_content_manifest_from_source(
    source: OfficialSource,
    profile: ClientKind,
    current: &str,
) -> Result<SignedContentManifest, String> {
    let manifest_name = content_manifest_name(profile);
    let url = match source {
        OfficialSource::GitHub => format!("{GITHUB_LATEST_ASSET_PREFIX}{manifest_name}"),
        OfficialSource::Gitee => {
            let index = curl_get_bytes(GITEE_LATEST_RELEASE_API, "Gitee 更新索引", "Gitee", 6, 12)?;
            gitee_asset_url(&index, &manifest_name)?
        }
    };
    let bytes = curl_get_bytes(
        &url,
        if source == OfficialSource::Gitee {
            "Gitee 资料清单"
        } else {
            "GitHub 资料清单"
        },
        source.label(),
        6,
        15,
    )?;
    parse_and_verify_content_manifest(&bytes, profile, current)
}

fn fetch_manifest_for_request(
    primary: OfficialSource,
    profile: ClientKind,
    compare_sources: bool,
) -> Result<UpdatePayload, String> {
    if !compare_sources {
        return fetch_manifest_for_primary(primary, profile);
    }
    let (sender, receiver) = mpsc::channel();
    for source in [OfficialSource::Gitee, OfficialSource::GitHub] {
        let sender = sender.clone();
        thread::spawn(move || {
            let _ = sender.send((source, fetch_manifest_from_source(source, profile)));
        });
    }
    drop(sender);
    let mut valid = Vec::new();
    let mut errors = Vec::new();
    while let Ok((source, result)) = receiver.recv() {
        match result {
            Ok(payload) => valid.push((source, payload)),
            Err(error) => errors.push(format!("{} 更新源：{error}", source.label())),
        }
    }
    valid.sort_by(|(left_source, left), (right_source, right)| {
        let left_version = SemanticVersion::parse(&left.version);
        let right_version = SemanticVersion::parse(&right.version);
        right_version.cmp(&left_version).then_with(|| {
            (*left_source == primary)
                .cmp(&(*right_source == primary))
                .reverse()
        })
    });
    if let Some((_, payload)) = valid.into_iter().next() {
        Ok(payload)
    } else {
        Err(errors.join("；"))
    }
}

fn fetch_manifest_for_primary(
    primary: OfficialSource,
    profile: ClientKind,
) -> Result<UpdatePayload, String> {
    let mut errors = Vec::new();
    for source in [primary, primary.opposite()] {
        match fetch_manifest_from_source(source, profile) {
            Ok(manifest) => return Ok(manifest),
            Err(error) => errors.push(format!("{} 更新源：{error}", source.label())),
        }
    }
    Err(errors.join("；"))
}

fn fetch_manifest_from_source(
    source: OfficialSource,
    profile: ClientKind,
) -> Result<UpdatePayload, String> {
    match source {
        OfficialSource::Gitee => fetch_gitee_manifest(profile),
        OfficialSource::GitHub => {
            let url = format!(
                "{GITHUB_LATEST_ASSET_PREFIX}{}",
                channel_manifest_name(profile)
            );
            fetch_manifest_from_url(&url, "GitHub 更新清单", "GitHub", profile, 8, 20)
        }
    }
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

fn fetch_gitee_manifest(profile: ClientKind) -> Result<UpdatePayload, String> {
    let index = curl_get_bytes(GITEE_LATEST_RELEASE_API, "Gitee 更新索引", "Gitee", 6, 12)?;
    let manifest_url = gitee_manifest_url(&index, profile)?;
    fetch_manifest_from_url(&manifest_url, "Gitee 更新清单", "Gitee", profile, 6, 15)
}

fn gitee_manifest_url(index: &[u8], profile: ClientKind) -> Result<String, String> {
    gitee_asset_url(index, &channel_manifest_name(profile))
}

fn gitee_asset_url(index: &[u8], manifest_name: &str) -> Result<String, String> {
    let release: GiteeReleaseIndex = serde_json::from_slice(index)
        .map_err(|error| format!("Gitee 最新版本索引格式无效：{error}"))?;
    if release.tag_name.trim().is_empty() {
        return Err("Gitee 最新版本缺少标签".to_owned());
    }
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == manifest_name)
        .ok_or_else(|| format!("Gitee 最新版本尚未上传 {manifest_name}"))?;
    if !asset.browser_download_url.starts_with(GITEE_RELEASE_PREFIX) {
        return Err("Gitee 清单地址不是官方仓库".to_owned());
    }
    Ok(asset.browser_download_url.clone())
}

fn fetch_manifest_from_url(
    url: &str,
    context: &str,
    source_label: &str,
    profile: ClientKind,
    connect_timeout: u64,
    max_time: u64,
) -> Result<UpdatePayload, String> {
    let bytes = curl_get_bytes(url, context, source_label, connect_timeout, max_time)?;
    parse_and_verify_manifest(&bytes, profile)
}

fn parse_and_verify_manifest(bytes: &[u8], profile: ClientKind) -> Result<UpdatePayload, String> {
    parse_and_verify_manifest_with_keys(bytes, profile, TRUSTED_RELEASE_KEYS)
}

fn parse_and_verify_manifest_with_keys(
    bytes: &[u8],
    profile: ClientKind,
    trusted_keys: &[(&str, &str)],
) -> Result<UpdatePayload, String> {
    let manifest: SignedUpdateManifest =
        serde_json::from_slice(bytes).map_err(|error| format!("更新清单格式无效：{error}"))?;
    manifest
        .verify(trusted_keys)
        .map_err(|error| format!("更新清单签名验证失败：{error}"))?;
    let expected_name = expected_asset_name(profile.id(), &manifest.payload.version)
        .ok_or_else(|| "更新清单中的客户端档案不受支持".to_owned())?;
    manifest
        .payload
        .validate_for(profile.id(), &expected_name, UPDATER_PROTOCOL_VERSION)
        .map_err(|error| format!("更新清单不适用于当前客户端：{error}"))?;
    Ok(manifest.payload)
}

fn parse_and_verify_content_manifest(
    bytes: &[u8],
    profile: ClientKind,
    current: &str,
) -> Result<SignedContentManifest, String> {
    parse_and_verify_content_manifest_with_keys(bytes, profile, current, TRUSTED_RELEASE_KEYS)
}

fn parse_and_verify_content_manifest_with_keys(
    bytes: &[u8],
    profile: ClientKind,
    current: &str,
    trusted_keys: &[(&str, &str)],
) -> Result<SignedContentManifest, String> {
    let manifest: SignedContentManifest =
        serde_json::from_slice(bytes).map_err(|error| format!("资料清单格式无效：{error}"))?;
    manifest
        .verify(trusted_keys)
        .map_err(|error| format!("资料清单签名验证失败：{error}"))?;
    manifest
        .payload
        .validate_for(profile.id(), GATHERING_PACK_ID, current)
        .map_err(|error| format!("资料清单不适用于当前程序：{error}"))?;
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

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PreparedFile {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug)]
struct PreparedUpdate {
    staging_dir: PathBuf,
    files: Vec<PreparedFile>,
    executable_name: String,
}

fn download_and_prepare<F>(
    payload: &UpdatePayload,
    profile: ClientKind,
    update_root: &Path,
    primary: OfficialSource,
    mut report: F,
) -> Result<PreparedUpdate, String>
where
    F: FnMut(InstallStage),
{
    let root = update_root.to_path_buf();
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|error| format!("无法创建更新目录：{error}"))?;
    let zip = root.join(&payload.asset.name);
    let total = payload.asset.size;
    report(InstallStage::Downloading {
        downloaded: 0,
        total,
    });
    let expected_hash = payload.asset.sha256.to_ascii_lowercase();
    let mut errors = Vec::new();
    let mut verified = false;
    let candidates = download_candidates(payload, primary);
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
    let extract = root.join("staged");
    fs::create_dir_all(&extract).map_err(|error| error.to_string())?;
    let prepared = extract_verified_package(&zip, &extract, payload, profile)?;
    report(InstallStage::Preparing);
    Ok(prepared)
}

fn allowed_update_file(name: &str, profile: ClientKind) -> bool {
    name == profile.executable_name()
        || matches!(
            name,
            "build-profile.json"
                | "README.md"
                | "USER_GUIDE.md"
                | "CHANGELOG.md"
                | "PRIVACY.md"
                | "LICENSE"
                | "NOTICE.md"
                | "PROVENANCE.md"
                | "README.txt"
        )
}

fn extract_verified_package(
    zip_path: &Path,
    staging_dir: &Path,
    payload: &UpdatePayload,
    profile: ClientKind,
) -> Result<PreparedUpdate, String> {
    const MAX_ENTRY_SIZE: u64 = 160 * 1024 * 1024;
    const MAX_TOTAL_SIZE: u64 = 320 * 1024 * 1024;
    let archive_file =
        fs::File::open(zip_path).map_err(|error| format!("无法打开更新包：{error}"))?;
    let mut archive = zip::ZipArchive::new(archive_file)
        .map_err(|error| format!("更新包 ZIP 结构无效：{error}"))?;
    let mut seen = BTreeSet::new();
    let mut total = 0_u64;
    let mut prepared_files = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("无法读取更新包条目：{error}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| format!("更新包条目名称无效：{error}"))?
            .into_owned();
        if !allowed_update_file(&name, profile) || name.contains(['/', '\\', ':']) {
            return Err(format!("更新包包含不允许的文件：{name}"));
        }
        if !seen.insert(name.clone()) {
            return Err(format!("更新包包含重复文件：{name}"));
        }
        if entry.size() > MAX_ENTRY_SIZE {
            return Err(format!("更新包文件过大：{name}"));
        }
        let limit = usize::try_from(entry.size()).map_err(|_| "更新包文件过大".to_owned())?;
        let mut bytes = Vec::with_capacity(limit);
        entry
            .by_ref()
            .take(MAX_ENTRY_SIZE + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("无法解压 {name}：{error}"))?;
        if bytes.len() as u64 > MAX_ENTRY_SIZE {
            return Err(format!("更新包文件解压后过大：{name}"));
        }
        total = total
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| "更新包解压后总大小溢出".to_owned())?;
        if total > MAX_TOTAL_SIZE {
            return Err("更新包解压后总大小超过限制".to_owned());
        }
        let hash = cg_update_protocol::sha256_hex(&bytes);
        let destination = staging_dir.join(&name);
        fs::write(&destination, &bytes).map_err(|error| format!("无法暂存 {name}：{error}"))?;
        prepared_files.push(PreparedFile {
            name,
            size: bytes.len() as u64,
            sha256: hash,
        });
    }
    let executable_name = profile.executable_name().to_owned();
    if !seen.contains(&executable_name) {
        return Err(format!("更新包中没有 {executable_name}"));
    }
    let profile_path = staging_dir.join("build-profile.json");
    let profile_text = fs::read_to_string(&profile_path)
        .map_err(|error| format!("更新包缺少有效 build-profile.json：{error}"))?;
    let build_profile: serde_json::Value = serde_json::from_str(&profile_text)
        .map_err(|error| format!("更新包 build-profile.json 无效：{error}"))?;
    if build_profile["client_profile"].as_str() != Some(profile.id())
        || build_profile["version"].as_str() != Some(payload.version.as_str())
        || build_profile["executable_name"].as_str() != Some(executable_name.as_str())
    {
        return Err("更新包档案、版本或可执行文件名与清单不一致".to_owned());
    }
    Ok(PreparedUpdate {
        staging_dir: staging_dir.to_path_buf(),
        files: prepared_files,
        executable_name,
    })
}

fn download_candidates(payload: &UpdatePayload, primary: OfficialSource) -> Vec<String> {
    let gitee = format!(
        "{GITEE_RELEASE_PREFIX}{}/{}",
        payload.tag, payload.asset.name
    );
    let github = format!(
        "{GITHUB_RELEASE_PREFIX}{}/{}",
        payload.tag, payload.asset.name
    );
    let ordered = match primary {
        OfficialSource::Gitee => [gitee, github],
        OfficialSource::GitHub => [github, gitee],
    };
    ordered.into_iter().collect()
}

fn content_download_candidates(content: &ContentPayload, primary: OfficialSource) -> Vec<String> {
    let gitee = format!(
        "{GITEE_RELEASE_PREFIX}{}/{}",
        content.tag, content.asset.name
    );
    let github = format!(
        "{GITHUB_RELEASE_PREFIX}{}/{}",
        content.tag, content.asset.name
    );
    match primary {
        OfficialSource::Gitee => vec![gitee, github],
        OfficialSource::GitHub => vec![github, gitee],
    }
}

fn download_content_package<F>(
    signed: &SignedContentManifest,
    update_root: &Path,
    primary: OfficialSource,
    mut report: F,
) -> Result<PathBuf, String>
where
    F: FnMut(InstallStage),
{
    let payload = &signed.payload;
    let directory = update_root.join("content-download");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).map_err(|error| format!("无法创建资料下载目录：{error}"))?;
    let zip = directory.join(&payload.asset.name);
    let total = payload.asset.size;
    let mut errors = Vec::new();
    for url in content_download_candidates(payload, primary) {
        report(InstallStage::Downloading {
            downloaded: 0,
            total,
        });
        match download_url_with_retries(&url, &zip, total, &mut report) {
            Ok(()) => {
                report(InstallStage::Verifying);
                if hash_file(&zip)? == payload.asset.sha256 {
                    return Ok(zip);
                }
                let _ = fs::remove_file(&zip);
                errors.push(format!("{} 资料包 SHA-256 校验失败", url));
            }
            Err(error) => errors.push(format!("{url}：{error}")),
        }
    }
    Err(format!("资料包下载失败：{}", errors.join("；")))
}

fn restart_self_after_content_update() -> Result<(), String> {
    let current =
        std::env::current_exe().map_err(|error| format!("无法确定当前程序路径：{error}"))?;
    let directory = current
        .parent()
        .ok_or_else(|| "当前程序路径无效".to_owned())?;
    Command::new(&current)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("资料包已安装，但无法启动新窗口：{error}"))?;
    Ok(())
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

const UPDATE_TRANSACTION_SCHEMA: u32 = 1;
const HELPER_ACK_TIMEOUT: Duration = Duration::from_secs(30);
const HELPER_PARENT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateTransaction {
    schema_version: u32,
    nonce: String,
    profile: String,
    old_version: String,
    new_version: String,
    target_dir: PathBuf,
    staging_dir: PathBuf,
    backup_dir: PathBuf,
    executable_name: String,
    parent_pid: u32,
    files: Vec<PreparedFile>,
    started_path: PathBuf,
    ack_path: PathBuf,
    result_path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateAck {
    nonce: String,
    profile: String,
    version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateResultReport {
    success: bool,
    nonce: String,
    profile: String,
    version: String,
    #[serde(default)]
    error: String,
}

#[derive(Clone, Debug)]
struct InstalledFile {
    name: String,
    had_original: bool,
}

fn launch_update_helper(
    prepared: &PreparedUpdate,
    payload: &UpdatePayload,
    profile: ClientKind,
    update_root: &Path,
) -> Result<(), String> {
    let current =
        std::env::current_exe().map_err(|error| format!("无法确定当前程序路径：{error}"))?;
    let target_dir = current
        .parent()
        .ok_or_else(|| "当前程序路径无效".to_owned())?
        .to_path_buf();
    let nonce = update_nonce();
    let helper = update_root.join("updater-helper.exe");
    clear_readonly(&helper);
    fs::copy(&current, &helper).map_err(|error| format!("无法创建更新助手：{error}"))?;
    let transaction = UpdateTransaction {
        schema_version: UPDATE_TRANSACTION_SCHEMA,
        nonce: nonce.clone(),
        profile: profile.id().to_owned(),
        old_version: env!("CARGO_PKG_VERSION").to_owned(),
        new_version: payload.version.clone(),
        target_dir,
        staging_dir: prepared.staging_dir.clone(),
        backup_dir: update_root.join(format!("backup-{nonce}")),
        executable_name: prepared.executable_name.clone(),
        parent_pid: std::process::id(),
        files: prepared.files.clone(),
        started_path: update_root.join(format!("started-{nonce}.txt")),
        ack_path: update_root.join(format!("ack-{nonce}.json")),
        result_path: update_root.join("result.json"),
    };
    let transaction_path = update_root.join("transaction.json");
    fs::write(
        &transaction_path,
        serde_json::to_vec_pretty(&transaction)
            .map_err(|error| format!("无法编码更新事务：{error}"))?,
    )
    .map_err(|error| format!("无法写入更新事务：{error}"))?;
    let mut child = hidden_command(&helper.to_string_lossy())
        .arg("--apply-update")
        .arg(&transaction_path)
        .current_dir(update_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("无法启动更新助手：{error}"))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if transaction.started_path.is_file() {
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("无法检查更新助手：{error}"))?
        {
            return Err(format!("更新助手提前退出（{status}）"));
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    Err("更新助手未能正常启动".to_owned())
}

fn update_nonce() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", std::process::id(), nanos)
}

pub fn run_update_helper(transaction_path: &Path) -> Result<(), String> {
    let bytes = fs::read(transaction_path).map_err(|error| format!("无法读取更新事务：{error}"))?;
    let transaction: UpdateTransaction =
        serde_json::from_slice(&bytes).map_err(|error| format!("更新事务格式无效：{error}"))?;
    let helper_path =
        std::env::current_exe().map_err(|error| format!("更新助手无法确定自身路径：{error}"))?;
    let update_root = helper_path
        .parent()
        .ok_or_else(|| "更新助手路径无效".to_owned())?;
    let target_dir = update_root
        .parent()
        .ok_or_else(|| "更新助手目录无效".to_owned())?;
    if transaction.schema_version != UPDATE_TRANSACTION_SCHEMA
        || !same_path(&transaction.target_dir, target_dir)
        || transaction.executable_name != current_profile().executable_name()
        || transaction.profile != current_profile().id()
    {
        return Err("更新事务与当前客户端档案或安装目录不匹配".to_owned());
    }
    fs::write(&transaction.started_path, b"started")
        .map_err(|error| format!("无法确认更新助手启动：{error}"))?;
    let deadline = Instant::now() + HELPER_PARENT_TIMEOUT;
    while process_is_running(transaction.parent_pid) {
        if Instant::now() >= deadline {
            return finish_helper_error(&transaction, "旧程序未在限定时间内退出");
        }
        thread::sleep(Duration::from_millis(100));
    }

    let installed = match install_transaction_files(&transaction) {
        Ok(installed) => installed,
        Err(error) => {
            write_result(&transaction, Err(&error));
            relaunch_old(&transaction);
            return Err(error);
        }
    };
    let target = transaction.target_dir.join(&transaction.executable_name);
    match launch_new_and_wait_ack(&transaction, &target) {
        Ok(()) => {
            write_result(&transaction, Ok(()));
            let _ = fs::remove_dir_all(&transaction.backup_dir);
            Ok(())
        }
        Err(error) => {
            rollback_transaction_files(&transaction, &installed);
            write_result(&transaction, Err(&error));
            relaunch_old(&transaction);
            Err(error)
        }
    }
}

fn current_profile() -> ClientKind {
    let clients = cg_game::client::available_clients();
    if clients.len() == 1 {
        clients[0]
    } else {
        ClientKind::BlueCg
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

fn install_transaction_files(
    transaction: &UpdateTransaction,
) -> Result<Vec<InstalledFile>, String> {
    let _ = fs::remove_dir_all(&transaction.backup_dir);
    fs::create_dir_all(&transaction.backup_dir)
        .map_err(|error| format!("无法创建更新备份目录：{error}"))?;
    let mut files = transaction.files.clone();
    files.sort_by_key(|file| file.name == transaction.executable_name);
    let mut installed = Vec::new();
    let result = (|| -> Result<(), String> {
        let transaction_profile = ClientKind::ALL
            .into_iter()
            .find(|client| client.id() == transaction.profile)
            .ok_or_else(|| "更新事务包含未知客户端档案".to_owned())?;
        for file in &files {
            if !allowed_update_file(&file.name, transaction_profile)
                || file.name.contains(['/', '\\', ':'])
            {
                return Err(format!("更新事务包含非法文件名：{}", file.name));
            }
            let staged = transaction.staging_dir.join(&file.name);
            let metadata = fs::metadata(&staged)
                .map_err(|error| format!("暂存文件 {} 不可用：{error}", file.name))?;
            if metadata.len() != file.size || hash_file(&staged)? != file.sha256 {
                return Err(format!("暂存文件 {} 校验失败", file.name));
            }
            let target = transaction.target_dir.join(&file.name);
            let backup = transaction.backup_dir.join(&file.name);
            let had_original = target.exists();
            if had_original {
                clear_readonly(&target);
                clear_readonly(&backup);
                if backup.exists() {
                    let _ = fs::remove_file(&backup);
                }
                fs::rename(&target, &backup).map_err(|error| {
                    format!(
                        "无法备份 {}，请先关闭其他正在运行的地图助手实例：{error}",
                        file.name
                    )
                })?;
            }
            installed.push(InstalledFile {
                name: file.name.clone(),
                had_original,
            });
            let temp = transaction
                .target_dir
                .join(format!("{}.heimowan-new", file.name));
            clear_readonly(&temp);
            fs::copy(&staged, &temp).map_err(|error| format!("无法写入 {}：{error}", file.name))?;
            let writer = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&temp)
                .map_err(|error| format!("无法打开 {}：{error}", file.name))?;
            writer
                .sync_all()
                .map_err(|error| format!("无法同步 {}：{error}", file.name))?;
            if hash_file(&temp)? != file.sha256 {
                return Err(format!("写入后的 {} SHA-256 校验失败", file.name));
            }
            fs::rename(&temp, &target)
                .map_err(|error| format!("无法安装 {}：{error}", file.name))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        rollback_transaction_files(transaction, &installed);
        return Err(error);
    }
    Ok(installed)
}

fn rollback_transaction_files(transaction: &UpdateTransaction, installed: &[InstalledFile]) {
    for file in installed.iter().rev() {
        let target = transaction.target_dir.join(&file.name);
        let backup = transaction.backup_dir.join(&file.name);
        clear_readonly(&target);
        clear_readonly(&backup);
        let _ = fs::remove_file(&target);
        let _ = fs::remove_file(
            transaction
                .target_dir
                .join(format!("{}.heimowan-new", file.name)),
        );
        if file.had_original && backup.exists() && fs::rename(&backup, &target).is_err() {
            let _ = fs::copy(&backup, &target);
        }
    }
}

fn launch_new_and_wait_ack(transaction: &UpdateTransaction, target: &Path) -> Result<(), String> {
    let mut child = Command::new(target)
        .current_dir(&transaction.target_dir)
        .arg("--update-ack")
        .arg(&transaction.ack_path)
        .arg(&transaction.nonce)
        .spawn()
        .map_err(|error| format!("无法启动新版本：{error}"))?;
    let deadline = Instant::now() + HELPER_ACK_TIMEOUT;
    while Instant::now() < deadline {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("无法检查新版本进程：{error}"))?
        {
            return Err(format!("新版本在完成初始化前退出（{status}）"));
        }
        if let Ok(bytes) = fs::read(&transaction.ack_path) {
            if let Ok(ack) = serde_json::from_slice::<UpdateAck>(&bytes) {
                if ack.nonce == transaction.nonce
                    && ack.profile == transaction.profile
                    && ack.version == transaction.new_version
                {
                    return Ok(());
                }
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("新版本未在限定时间内完成界面初始化".to_owned())
}

fn relaunch_old(transaction: &UpdateTransaction) {
    let target = transaction.target_dir.join(&transaction.executable_name);
    if target.is_file() {
        let _ = Command::new(&target)
            .current_dir(&transaction.target_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn finish_helper_error<T>(transaction: &UpdateTransaction, error: &str) -> Result<T, String> {
    write_result(transaction, Err(error));
    Err(error.to_owned())
}

fn write_result(transaction: &UpdateTransaction, result: Result<(), &str>) {
    let report = match result {
        Ok(()) => UpdateResultReport {
            success: true,
            nonce: transaction.nonce.clone(),
            profile: transaction.profile.clone(),
            version: transaction.new_version.clone(),
            error: String::new(),
        },
        Err(error) => UpdateResultReport {
            success: false,
            nonce: transaction.nonce.clone(),
            profile: transaction.profile.clone(),
            version: transaction.old_version.clone(),
            error: error.to_owned(),
        },
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
        let _ = fs::write(&transaction.result_path, bytes);
    }
}

#[cfg(windows)]
fn process_is_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: OpenProcess only queries another process and the handle is
    // closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut exit_code = 0_u32;
        let succeeded = GetExitCodeProcess(handle, &mut exit_code) != 0;
        CloseHandle(handle);
        succeeded && exit_code == STILL_ACTIVE
    }
}

#[cfg(not(windows))]
fn process_is_running(_pid: u32) -> bool {
    false
}

pub fn write_update_ack(path: &Path, nonce: &str) {
    let profile = current_profile();
    let ack = UpdateAck {
        nonce: nonce.to_owned(),
        profile: profile.id().to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    if let Ok(bytes) = serde_json::to_vec(&ack) {
        let temp = path.with_extension("json.tmp");
        if fs::write(&temp, bytes).is_ok() && fs::rename(&temp, path).is_err() {
            let _ = fs::remove_file(&temp);
        }
    }
}

pub fn log_last_update_result() {
    let path = update_dir().join("result.json");
    let Ok(bytes) = fs::read(&path) else {
        return;
    };
    if let Ok(report) = serde_json::from_slice::<UpdateResultReport>(&bytes) {
        if report.success {
            log::info!(
                target: "heimowan_map::update",
                "[更新] 已确认新版本 {} 正常启动（档案={}，事务={}）",
                report.version,
                report.profile,
                report.nonce
            );
        } else {
            log::error!(
                target: "heimowan_map::update",
                "[更新] 上次更新失败，已恢复 {}（档案={}，事务={}）：{}",
                report.version,
                report.profile,
                report.nonce,
                report.error
            );
        }
    }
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
    let root = update_dir();
    if !root.exists() {
        return;
    }
    thread::spawn(move || {
        for _ in 0..40 {
            if !root.exists() {
                return;
            }
            if fs::remove_dir_all(&root).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(250));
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

#[cfg(test)]
mod tests {
    use super::*;
    use cg_update_protocol::UpdateAsset;

    fn payload(profile: ClientKind, version: &str) -> UpdatePayload {
        UpdatePayload {
            schema_version: cg_update_protocol::UPDATE_SCHEMA_VERSION,
            channel: cg_update_protocol::STABLE_CHANNEL.to_owned(),
            profile: profile.id().to_owned(),
            version: version.to_owned(),
            tag: format!("v{version}"),
            published_at: "2026-12-23T00:00:00Z".to_owned(),
            min_updater: UPDATER_PROTOCOL_VERSION,
            notes: String::new(),
            asset: UpdateAsset {
                name: expected_asset_name(profile.id(), version).unwrap(),
                sha256: "a".repeat(64),
                size: 123,
            },
        }
    }

    fn tested_keys() -> (String, String, Vec<(&'static str, &'static str)>) {
        let secret = "22".repeat(32);
        let public = cg_update_protocol::public_key_hex(&secret).unwrap();
        (
            secret,
            public.clone(),
            vec![("test-v1", Box::leak(public.into_boxed_str()))],
        )
    }

    fn signed_bytes(payload: UpdatePayload, secret: &str, key_id: &str) -> Vec<u8> {
        serde_json::to_vec_pretty(&SignedUpdateManifest::sign(payload, key_id, secret).unwrap())
            .unwrap()
    }

    #[test]
    fn versions_compare_with_semver_rules() {
        assert!(payload(ClientKind::BlueCg, "0.10.0").is_newer_than("0.2.9"));
        assert!(payload(ClientKind::BlueCg, "0.2.24").is_newer_than("0.2.24-preview"));
        assert!(!payload(ClientKind::BlueCg, "0.2.24").is_newer_than("0.2.24"));
        assert!(!payload(ClientKind::BlueCg, "0.9.9").is_newer_than("1.0.0"));
    }

    #[test]
    fn signed_manifests_are_bound_to_profile_and_key() {
        let (secret, _public, trusted) = tested_keys();
        let blue = signed_bytes(payload(ClientKind::BlueCg, "0.2.24"), &secret, "test-v1");
        assert!(parse_and_verify_manifest_with_keys(&blue, ClientKind::BlueCg, &trusted).is_ok());
        assert!(parse_and_verify_manifest_with_keys(
            &blue,
            ClientKind::MainlandClassic3000,
            &trusted
        )
        .is_err());

        let mut tampered: serde_json::Value = serde_json::from_slice(&blue).unwrap();
        tampered["payload"]["version"] = serde_json::json!("9.9.9");
        let tampered = serde_json::to_vec(&tampered).unwrap();
        assert!(
            parse_and_verify_manifest_with_keys(&tampered, ClientKind::BlueCg, &trusted).is_err()
        );
        assert!(parse_and_verify_manifest_with_keys(
            &blue,
            ClientKind::BlueCg,
            &[("other-key", trusted[0].1)]
        )
        .is_err());
    }

    #[test]
    fn gitee_latest_release_index_selects_its_downloadable_manifest() {
        let index = br#"{
            "id": 123,
            "tag_name": "v0.2.22",
            "assets": [
                {"name":"heimowan-map-0.2.22-win-x64.zip","browser_download_url":"https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/heimowan-map-0.2.22-win-x64.zip"},
                {"name":"update-bluecg.json","browser_download_url":"https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/update-bluecg.json"},
                {"name":"update-mainland-classic-3000.json","browser_download_url":"https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/update-mainland-classic-3000.json"}
            ]
        }"#;
        assert_eq!(
            gitee_manifest_url(index, ClientKind::BlueCg).unwrap(),
            "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/update-bluecg.json"
        );
        assert_eq!(
            gitee_manifest_url(index, ClientKind::MainlandClassic3000).unwrap(),
            "https://gitee.com/slancyking/heimowan-map/releases/download/v0.2.22/update-mainland-classic-3000.json"
        );
        let wrong_host = br#"{"tag_name":"v0.2.22","assets":[{"name":"update-bluecg.json","browser_download_url":"https://example.com/update-bluecg.json"}]}"#;
        assert!(gitee_manifest_url(wrong_host, ClientKind::BlueCg).is_err());
    }

    #[test]
    fn updater_orders_download_candidates_by_preferred_source_with_official_fallback() {
        let manifest = payload(ClientKind::BlueCg, "0.2.22");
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
    fn startup_update_prompt_is_once_only_and_dismissal_preserves_manual_install() {
        let mut manager = UpdateManager::new("0.2.29", ClientKind::BlueCg, PathBuf::new());
        let available = UpdateChoice {
            app: Some(payload(ClientKind::BlueCg, "0.2.30")),
            gathering: None,
        };
        for origin in [CheckOrigin::Startup, CheckOrigin::Manual] {
            let (sender, receiver) = mpsc::channel();
            manager.phase = UpdatePhase::Checking;
            manager.receiver = Some(receiver);
            manager.poll();
            assert!(manager.startup_prompt().is_none());
            sender
                .send(UpdateCheckOutcome {
                    origin,
                    route: resolve_route(UpdateSource::GitHub),
                    result: Ok(available.clone()),
                })
                .unwrap();
            manager.poll();
            assert!(manager.can_install());
            assert_eq!(
                manager.startup_prompt().as_deref(),
                (origin == CheckOrigin::Startup).then_some("v0.2.30")
            );
            manager.dismiss_prompt();
            manager.check_async(CheckOrigin::Startup);
            manager.poll();
            assert!(manager.startup_prompt().is_none());
            assert!(manager.can_install());
            assert!(!manager.is_busy());
        }
    }

    #[test]
    fn startup_check_stays_quiet_when_current_offline_or_interrupted() {
        for result in [
            Some(Ok(UpdateChoice {
                app: None,
                gathering: None,
            })),
            Some(Err("无法连接".to_owned())),
            None,
        ] {
            let mut manager = UpdateManager::new("0.2.29", ClientKind::BlueCg, PathBuf::new());
            let (sender, receiver) = mpsc::channel();
            manager.phase = UpdatePhase::Checking;
            manager.receiver = Some(receiver);
            if let Some(result) = result {
                sender
                    .send(UpdateCheckOutcome {
                        origin: CheckOrigin::Startup,
                        route: resolve_route(UpdateSource::Gitee),
                        result,
                    })
                    .unwrap();
            }
            drop(sender);
            manager.poll();
            assert!(manager.startup_prompt().is_none());
            assert!(!manager.can_install());
            assert!(!manager.is_busy());
        }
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
        assert_eq!(stage.status_text("v0.2.10"), "正在下载 v0.2.10 更新…");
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
            profile: ClientKind::BlueCg,
            data_dir: PathBuf::new(),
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

    fn transaction_fixture(temp: &tempfile::TempDir) -> UpdateTransaction {
        let target_dir = temp.path().join("install");
        let staging_dir = temp.path().join("staging");
        let backup_dir = temp.path().join("backup");
        fs::create_dir_all(&target_dir).unwrap();
        fs::create_dir_all(&staging_dir).unwrap();
        fs::write(target_dir.join("heimowan-map.exe"), b"old exe").unwrap();
        fs::write(target_dir.join("build-profile.json"), b"old profile").unwrap();
        fs::write(staging_dir.join("heimowan-map.exe"), b"new exe").unwrap();
        fs::write(staging_dir.join("build-profile.json"), b"new profile").unwrap();
        fs::write(staging_dir.join("README.md"), b"new readme").unwrap();
        let files = ["build-profile.json", "heimowan-map.exe", "README.md"]
            .into_iter()
            .map(|name| {
                let bytes = fs::read(staging_dir.join(name)).unwrap();
                PreparedFile {
                    name: name.to_owned(),
                    size: bytes.len() as u64,
                    sha256: cg_update_protocol::sha256_hex(&bytes),
                }
            })
            .collect();
        UpdateTransaction {
            schema_version: UPDATE_TRANSACTION_SCHEMA,
            nonce: "test".to_owned(),
            profile: ClientKind::BlueCg.id().to_owned(),
            old_version: "0.2.23".to_owned(),
            new_version: "0.2.24".to_owned(),
            target_dir,
            staging_dir,
            backup_dir,
            executable_name: "heimowan-map.exe".to_owned(),
            parent_pid: 0,
            files,
            started_path: temp.path().join("started"),
            ack_path: temp.path().join("ack.json"),
            result_path: temp.path().join("result.json"),
        }
    }

    fn update_zip(profile: ClientKind, version: &str, extra: Option<(&str, &[u8])>) -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut files = vec![
            (
                profile.executable_name().to_owned(),
                b"new executable".to_vec(),
            ),
            (
                "build-profile.json".to_owned(),
                format!(
                    r#"{{"client_profile":"{}","version":"{version}","executable_name":"{}"}}"#,
                    profile.id(),
                    profile.executable_name()
                )
                .into_bytes(),
            ),
        ];
        if let Some((name, bytes)) = extra {
            files.push((name.to_owned(), bytes.to_vec()));
        }
        for (name, bytes) in files {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn package_payload(profile: ClientKind, version: &str, zip: &[u8]) -> UpdatePayload {
        let mut value = payload(profile, version);
        value.asset.size = zip.len() as u64;
        value.asset.sha256 = cg_update_protocol::sha256_hex(zip);
        value
    }

    #[test]
    fn update_archive_extracts_only_whitelisted_root_files_for_the_profile() {
        let temp = tempfile::tempdir().unwrap();
        let zip = update_zip(ClientKind::BlueCg, "0.2.24", None);
        let payload = package_payload(ClientKind::BlueCg, "0.2.24", &zip);
        let archive = temp.path().join(&payload.asset.name);
        let staging = temp.path().join("staged");
        fs::write(&archive, &zip).unwrap();
        fs::create_dir_all(&staging).unwrap();
        let prepared =
            extract_verified_package(&archive, &staging, &payload, ClientKind::BlueCg).unwrap();
        assert_eq!(prepared.files.len(), 2);
        assert_eq!(
            fs::read(staging.join("heimowan-map.exe")).unwrap(),
            b"new executable"
        );

        let traversal = update_zip(
            ClientKind::BlueCg,
            "0.2.24",
            Some(("../outside.txt", b"blocked")),
        );
        let traversal_payload = package_payload(ClientKind::BlueCg, "0.2.24", &traversal);
        let traversal_archive = temp.path().join("traversal.zip");
        fs::write(&traversal_archive, &traversal).unwrap();
        let traversal_staging = temp.path().join("traversal-stage");
        fs::create_dir_all(&traversal_staging).unwrap();
        assert!(extract_verified_package(
            &traversal_archive,
            &traversal_staging,
            &traversal_payload,
            ClientKind::BlueCg,
        )
        .is_err());
        assert!(!temp.path().join("outside.txt").exists());
    }

    #[test]
    fn update_archive_rejects_a_different_profile_build() {
        let temp = tempfile::tempdir().unwrap();
        let zip = update_zip(ClientKind::BlueCg, "0.2.24", None);
        let payload = package_payload(ClientKind::BlueCg, "0.2.24", &zip);
        let archive = temp.path().join(&payload.asset.name);
        let staging = temp.path().join("staged");
        fs::write(&archive, &zip).unwrap();
        fs::create_dir_all(&staging).unwrap();
        assert!(extract_verified_package(
            &archive,
            &staging,
            &payload,
            ClientKind::MainlandClassic3000,
        )
        .is_err());
    }

    #[test]
    fn staged_install_replaces_files_and_rolls_back_on_request() {
        let temp = tempfile::tempdir().unwrap();
        let transaction = transaction_fixture(&temp);
        let installed = install_transaction_files(&transaction).unwrap();

        assert_eq!(
            fs::read(transaction.target_dir.join("heimowan-map.exe")).unwrap(),
            b"new exe"
        );
        assert_eq!(
            fs::read(transaction.target_dir.join("build-profile.json")).unwrap(),
            b"new profile"
        );
        assert_eq!(
            fs::read(transaction.target_dir.join("README.md")).unwrap(),
            b"new readme"
        );
        rollback_transaction_files(&transaction, &installed);
        assert_eq!(
            fs::read(transaction.target_dir.join("heimowan-map.exe")).unwrap(),
            b"old exe"
        );
        assert_eq!(
            fs::read(transaction.target_dir.join("build-profile.json")).unwrap(),
            b"old profile"
        );
        assert!(!transaction.target_dir.join("README.md").exists());
    }

    #[test]
    fn staged_install_rolls_back_already_copied_files_when_a_later_hash_fails() {
        let temp = tempfile::tempdir().unwrap();
        let mut transaction = transaction_fixture(&temp);
        let exe = transaction
            .files
            .iter_mut()
            .find(|file| file.name == "heimowan-map.exe")
            .unwrap();
        exe.sha256 = "0".repeat(64);

        assert!(install_transaction_files(&transaction).is_err());
        assert_eq!(
            fs::read(transaction.target_dir.join("heimowan-map.exe")).unwrap(),
            b"old exe"
        );
        assert_eq!(
            fs::read(transaction.target_dir.join("build-profile.json")).unwrap(),
            b"old profile"
        );
        assert!(!transaction.target_dir.join("README.md").exists());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires network access to the official update sources"]
    fn live_manifest_fetch_uses_the_detected_network_route() {
        let route = resolve_route(UpdateSource::Auto);
        println!("detected route: {route:?}");
        let manifest = fetch_manifest_for_primary(route.primary, ClientKind::BlueCg).unwrap();
        assert!(manifest.is_newer_than("0.2.0"));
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
    fn download_worker_keeps_the_calling_thread_responsive() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Instant;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = b"small update body".to_vec();
        let server_body = body.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            thread::sleep(Duration::from_millis(350));
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&server_body);
        });
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("test.zip");
        let done = Arc::new(AtomicBool::new(false));
        let worker_done = Arc::clone(&done);
        let url = format!("http://{address}/test.zip");
        let total = body.len() as u64;
        let worker_zip = zip.clone();
        let started = Instant::now();
        let worker = thread::spawn(move || {
            let result = download_url_with_retries(&url, &worker_zip, total, &mut |_| {});
            worker_done.store(true, Ordering::SeqCst);
            result
        });
        assert!(started.elapsed() < Duration::from_millis(100));
        while !done.load(Ordering::SeqCst) {
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(10));
        }
        worker.join().unwrap().unwrap();
        server.join().unwrap();
        assert_eq!(fs::read(zip).unwrap(), body);
    }
}
