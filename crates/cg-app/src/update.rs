use serde::Deserialize;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

const MANIFEST_URL: &str =
    "https://github.com/slancyking/HeimowanMap/releases/latest/download/latest.json";
const RELEASE_PREFIX: &str = "https://github.com/slancyking/HeimowanMap/releases/download/";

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
            Self::Downloading { .. } => format!("正在下载 v{version} 更新…"),
            Self::Verifying => "正在校验更新包（SHA-256）…".to_owned(),
            Self::Extracting => "正在解压更新包…".to_owned(),
            Self::Preparing => "正在准备替换程序…".to_owned(),
            Self::Restarting => "更新已就绪，正在重启…".to_owned(),
        }
    }

    fn progress(&self) -> f32 {
        match self {
            Self::Downloading { downloaded, total } if *total > 0 => {
                (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
            }
            Self::Restarting => 1.0,
            Self::Downloading { .. } | Self::Verifying | Self::Extracting | Self::Preparing => 0.0,
        }
    }

    fn progress_text(&self) -> Option<String> {
        match self {
            Self::Downloading { downloaded, total } if *total > 0 => {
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
    phase: UpdatePhase,
    update_root: PathBuf,
    receiver: Option<Receiver<Result<UpdateManifest, String>>>,
    install_receiver: Option<Receiver<InstallEvent>>,
    exit_requested: bool,
}

impl UpdateManager {
    pub fn new(current: impl Into<String>) -> Self {
        Self {
            current: current.into(),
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
            UpdatePhase::Checking => "正在检查 GitHub 更新…".to_owned(),
            UpdatePhase::UpToDate => format!("当前已是最新版 v{}", self.current),
            UpdatePhase::Available(manifest) => {
                format!("发现新版本 v{}，可下载并更新", manifest.version)
            }
            UpdatePhase::Installing { version, stage } => stage.status_text(version),
            UpdatePhase::Error(error) => format!("更新失败：{error}"),
        }
    }

    pub fn check_async(&mut self) {
        if self.is_busy() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.phase = UpdatePhase::Checking;
        thread::spawn(move || {
            let result = fetch_manifest();
            let _ = sender.send(result);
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
        self.phase = match result {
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
            let result = download_and_prepare(&manifest, &update_root, |stage| {
                let _ = sender.send(InstallEvent::Stage(stage));
            })
            .and_then(|(new_exe, script)| {
                let _ = sender.send(InstallEvent::Stage(InstallStage::Restarting));
                if launch_replacement(&script, &new_exe) {
                    Ok(())
                } else {
                    Err("无法启动更新辅助程序".to_owned())
                }
            });
            let _ = sender.send(InstallEvent::Finished(result));
        });
    }
}

fn fetch_manifest() -> Result<UpdateManifest, String> {
    let proxy = proxy_for_url(MANIFEST_URL);
    let mut command = hidden_command("curl.exe");
    command.args([
        "-fsSL",
        "--connect-timeout",
        "8",
        "--max-time",
        "20",
        "-H",
        "User-Agent: HeimowanMap-Updater",
    ]);
    apply_proxy(&mut command, proxy.as_ref());
    let output = command
        .arg(MANIFEST_URL)
        .output()
        .map_err(|error| format!("无法启动 curl：{error}"))?;
    if !output.status.success() {
        return Err(describe_curl_failure(
            "GitHub 连接",
            &output.status,
            &output.stderr,
            proxy.as_ref(),
        ));
    }
    let manifest: UpdateManifest = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("更新清单格式无效：{error}"))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn validate_manifest(manifest: &UpdateManifest) -> Result<(), String> {
    if !manifest.asset.url.starts_with(RELEASE_PREFIX) {
        return Err("更新下载地址不是官方仓库".to_owned());
    }
    if manifest.tag.trim().is_empty() {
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
    mut report: F,
) -> Result<(PathBuf, PathBuf), String>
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
    let proxy = proxy_for_url(&manifest.asset.url);
    let mut command = hidden_command("curl.exe");
    command.args([
        "-fsSL",
        "--connect-timeout",
        "10",
        "--max-time",
        "120",
        "-H",
        "User-Agent: HeimowanMap-Updater",
        "-o",
    ]);
    apply_proxy(&mut command, proxy.as_ref());
    command.arg(&zip).arg(&manifest.asset.url);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动下载程序：{error}"))?;

    let mut last_downloaded = 0;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("无法读取下载状态：{error}"))?
        {
            break status;
        }
        let downloaded = fs::metadata(&zip)
            .map(|metadata| metadata.len())
            .unwrap_or(0)
            .min(total);
        if downloaded != last_downloaded {
            last_downloaded = downloaded;
            report(InstallStage::Downloading { downloaded, total });
        }
        thread::sleep(Duration::from_millis(75));
    };
    let downloaded = fs::metadata(&zip)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    report(InstallStage::Downloading {
        downloaded: downloaded.min(total),
        total,
    });
    if !status.success() {
        let mut stderr = Vec::new();
        if let Some(mut error_output) = child.stderr.take() {
            let _ = error_output.read_to_end(&mut stderr);
        }
        return Err(describe_curl_failure(
            "下载更新",
            &status,
            &stderr,
            proxy.as_ref(),
        ));
    }
    if downloaded != total {
        return Err("更新文件大小不符".to_owned());
    }
    report(InstallStage::Verifying);
    if hash_file(&zip)? != manifest.asset.sha256.to_ascii_lowercase() {
        return Err("更新文件 SHA-256 校验失败".to_owned());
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
    let script = root.join("apply-update.ps1");
    write_replacement_script(&script).map_err(|error| error.to_string())?;
    Ok((new_exe, script))
}

fn write_replacement_script(path: &Path) -> io::Result<()> {
    let mut script = Vec::with_capacity(REPLACE_SCRIPT.len() + 3);
    script.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    script.extend_from_slice(REPLACE_SCRIPT.as_bytes());
    fs::write(path, script)
}

fn launch_replacement(script: &Path, new_exe: &Path) -> bool {
    let Ok(current) = std::env::current_exe() else {
        return false;
    };
    hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(script)
        .args(["-OldPid", &std::process::id().to_string(), "-NewExe"])
        .arg(new_exe)
        .args(["-TargetExe"])
        .arg(current)
        .spawn()
        .is_ok()
}

fn hash_file(path: &Path) -> Result<String, String> {
    let output = hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            "(Get-FileHash -Algorithm SHA256 -LiteralPath $env:HEIMOWAN_UPDATE_FILE).Hash.ToLowerInvariant()",
        ])
        .env("HEIMOWAN_UPDATE_FILE", path)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("无法计算下载文件哈希".to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn update_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("HeimowanMap")
        .join("update")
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
        Some(22) => "GitHub 返回 HTTP 错误",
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

const REPLACE_SCRIPT: &str = r#"
param([int]$OldPid, [string]$NewExe, [string]$TargetExe, [switch]$NoStart)
$ErrorActionPreference = "Stop"
$log = if ($env:HEIMOWAN_UPDATE_LOG) {
    $env:HEIMOWAN_UPDATE_LOG
} else {
    Join-Path $env:LOCALAPPDATA "HeimowanMap\update\apply-update.log"
}

function Write-UpdateLog([string]$Message) {
    try {
        $directory = Split-Path -Parent $log
        if ($directory -and -not (Test-Path -LiteralPath $directory)) {
            New-Item -ItemType Directory -Path $directory -Force | Out-Null
        }
        Add-Content -LiteralPath $log -Encoding UTF8 -Value ("{0:o} {1}" -f (Get-Date), $Message)
    } catch {
    }
}

function Clear-ReadOnly([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) {
        return
    }
    $attributes = [System.IO.File]::GetAttributes($Path)
    if (($attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
        $updated = [int]$attributes -band (-bnot [int][System.IO.FileAttributes]::ReadOnly)
        [System.IO.File]::SetAttributes($Path, [System.IO.FileAttributes]$updated)
    }
}

function Show-UpdateError([string]$Message) {
    try {
        Add-Type -AssemblyName PresentationFramework
        [System.Windows.MessageBox]::Show(
            $Message,
            "黑魔丸地图助手 - 更新失败",
            [System.Windows.MessageBoxButton]::OK,
            [System.Windows.MessageBoxImage]::Warning
        ) | Out-Null
    } catch {
    }
}

function Get-Sha256([string]$Path) {
    $stream = [System.IO.File]::OpenRead($Path)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return [System.BitConverter]::ToString($sha.ComputeHash($stream)).Replace("-", "").ToLowerInvariant()
    } finally {
        $sha.Dispose()
        $stream.Dispose()
    }
}

for ($i = 0; $i -lt 120; $i++) {
    if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 500
}
$backup = "$TargetExe.bak"
$staged = "$TargetExe.new"
Write-UpdateLog "Starting replacement: $NewExe -> $TargetExe"
try {
    if (Get-Process -Id $OldPid -ErrorAction SilentlyContinue) {
        throw "旧进程在等待时间内没有退出"
    }
    if (-not (Test-Path -LiteralPath $NewExe)) {
        throw "更新目录中找不到新版本程序"
    }

    Clear-ReadOnly $TargetExe
    Clear-ReadOnly $backup
    Clear-ReadOnly $staged
    if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Force }
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged -Force }

    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        try {
            Copy-Item -LiteralPath $NewExe -Destination $staged -Force
            break
        } catch {
            if ($attempt -eq 19) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
    Clear-ReadOnly $staged

    $expectedHash = Get-Sha256 $NewExe
    $stagedHash = Get-Sha256 $staged
    if ($expectedHash -ne $stagedHash) {
        throw "暂存文件哈希与下载包中的新程序不一致"
    }

    if (Test-Path -LiteralPath $TargetExe) {
        [System.IO.File]::Replace($staged, $TargetExe, $backup, $true)
    } else {
        [System.IO.File]::Move($staged, $TargetExe)
    }
    $installedHash = Get-Sha256 $TargetExe
    if ($installedHash -ne $expectedHash) {
        throw "替换后的程序哈希校验失败"
    }

    Write-UpdateLog "Replacement verified: $installedHash"
    if (-not $NoStart) {
        $started = Start-Process -FilePath $TargetExe -WorkingDirectory (Split-Path -Parent $TargetExe) -PassThru
        Start-Sleep -Milliseconds 700
        $started.Refresh()
        if ($started.HasExited) {
            throw "新版本启动后立即退出"
        }
        Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
    }
    Write-UpdateLog "Update completed"
} catch {
    $message = $_.Exception.Message
    Write-UpdateLog "Update failed: $message"
    $rollbackError = ""
    try {
        if (Test-Path -LiteralPath $backup) {
            Clear-ReadOnly $TargetExe
            Clear-ReadOnly $backup
            [System.IO.File]::Copy($backup, $TargetExe, $true)
        }
        if (-not $NoStart -and (Test-Path -LiteralPath $TargetExe)) {
            Start-Process -FilePath $TargetExe -WorkingDirectory (Split-Path -Parent $TargetExe) | Out-Null
        }
        Write-UpdateLog "Old version restored"
    } catch {
        $rollbackError = $_.Exception.Message
        Write-UpdateLog "Rollback failed: $rollbackError"
    }
    if (-not $NoStart) {
        $details = "自动更新替换失败，已尝试重新打开旧版本。`n`n原因：$message"
        if ($rollbackError) {
            $details += "`n回滚失败：$rollbackError"
        }
        $details += "`n`n请关闭所有正在运行的地图助手实例，或手动下载新版。`n更新日志：$log"
        Show-UpdateError $details
    } else {
        exit 1
    }
}
"#;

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
    }

    #[test]
    fn download_progress_reports_bytes_and_percentage() {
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

    #[cfg(windows)]
    #[test]
    fn replacement_script_overwrites_a_read_only_executable() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("heimowan-map.exe");
        let replacement = temp.path().join("replacement.exe");
        let script = temp.path().join("apply-update.ps1");
        let log = temp.path().join("apply-update.log");
        fs::write(&target, b"old version").unwrap();
        let mut permissions = fs::metadata(&target).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions).unwrap();
        fs::write(&replacement, b"new version payload").unwrap();
        write_replacement_script(&script).unwrap();

        let status = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .args(["-OldPid", "999999", "-NewExe"])
            .arg(&replacement)
            .args(["-TargetExe"])
            .arg(&target)
            .arg("-NoStart")
            .env("HEIMOWAN_UPDATE_LOG", &log)
            .status()
            .unwrap();

        assert!(
            status.success(),
            "replacement script failed: {}",
            fs::read_to_string(&log).unwrap_or_else(|_| "no log written".to_owned())
        );
        assert_eq!(fs::read(&target).unwrap(), b"new version payload");
        assert!(!fs::metadata(&target).unwrap().permissions().readonly());
        assert_eq!(
            fs::read(target.with_extension("exe.bak")).unwrap(),
            b"old version"
        );
        assert!(fs::read_to_string(log)
            .unwrap()
            .contains("Replacement verified"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires network access to GitHub"]
    fn live_manifest_fetch_uses_the_detected_network_route() {
        let manifest = fetch_manifest().unwrap();
        assert!(is_newer("0.2.0", &manifest.version));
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
