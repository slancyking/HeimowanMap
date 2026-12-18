use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
    let output = hidden_command("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "8",
            "--max-time",
            "20",
            "-H",
            "User-Agent: HeimowanMap-Updater",
            MANIFEST_URL,
        ])
        .output()
        .map_err(|error| format!("无法启动 curl：{error}"))?;
    if !output.status.success() {
        return Err("无法连接 GitHub Release".to_owned());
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
    let mut child = hidden_command("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "-H",
            "User-Agent: HeimowanMap-Updater",
            "-o",
        ])
        .arg(&zip)
        .arg(&manifest.asset.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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
        return Err("更新下载失败".to_owned());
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
    fs::write(&script, REPLACE_SCRIPT).map_err(|error| error.to_string())?;
    Ok((new_exe, script))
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
param([int]$OldPid, [string]$NewExe, [string]$TargetExe)
for ($i = 0; $i -lt 90; $i++) {
    if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 500
}
$backup = "$TargetExe.bak"
$staged = "$TargetExe.new"
try {
    if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Force }
    Copy-Item -LiteralPath $NewExe -Destination $staged -Force
    Move-Item -LiteralPath $TargetExe -Destination $backup -Force
    Move-Item -LiteralPath $staged -Destination $TargetExe -Force
    Start-Process -FilePath $TargetExe
    Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
} catch {
    if (Test-Path -LiteralPath $backup) {
        Copy-Item -LiteralPath $backup -Destination $TargetExe -Force
    }
    Start-Process -FilePath $TargetExe -ErrorAction SilentlyContinue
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

        let deadline = Instant::now() + Duration::from_secs(10);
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
