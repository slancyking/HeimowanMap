use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;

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
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateManifest),
    Installing,
    Error(String),
}

pub struct UpdateManager {
    current: String,
    phase: UpdatePhase,
    receiver: Option<Receiver<Result<UpdateManifest, String>>>,
    exit_requested: bool,
}

impl UpdateManager {
    pub fn new(current: impl Into<String>) -> Self {
        Self {
            current: current.into(),
            phase: UpdatePhase::Idle,
            receiver: None,
            exit_requested: false,
        }
    }

    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    pub fn can_install(&self) -> bool {
        matches!(self.phase, UpdatePhase::Available(_))
    }

    pub fn status_text(&self) -> String {
        match &self.phase {
            UpdatePhase::Idle => "尚未检查更新".to_owned(),
            UpdatePhase::Checking => "正在检查 GitHub 更新…".to_owned(),
            UpdatePhase::UpToDate => format!("当前已是最新版 v{}", self.current),
            UpdatePhase::Available(manifest) => {
                format!("发现新版本 v{}，可下载并更新", manifest.version)
            }
            UpdatePhase::Installing => "正在下载、校验并准备更新…".to_owned(),
            UpdatePhase::Error(error) => format!("检查更新失败：{error}"),
        }
    }

    pub fn check_async(&mut self) {
        if matches!(self.phase, UpdatePhase::Checking | UpdatePhase::Installing) {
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

    pub fn install_available(&mut self) {
        let UpdatePhase::Available(manifest) = &self.phase else {
            return;
        };
        let manifest = manifest.clone();
        self.phase = UpdatePhase::Installing;
        match download_and_prepare(&manifest) {
            Ok((new_exe, script)) => {
                if launch_replacement(&script, &new_exe) {
                    self.exit_requested = true;
                } else {
                    self.phase = UpdatePhase::Error("无法启动更新辅助程序".to_owned());
                }
            }
            Err(error) => self.phase = UpdatePhase::Error(error),
        }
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

fn download_and_prepare(manifest: &UpdateManifest) -> Result<(PathBuf, PathBuf), String> {
    let root = update_dir();
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).map_err(|error| format!("无法创建更新目录：{error}"))?;
    let zip = root.join(&manifest.asset.name);
    let status = hidden_command("curl.exe")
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
        .status()
        .map_err(|error| format!("无法下载更新：{error}"))?;
    if !status.success() || fs::metadata(&zip).map(|m| m.len()).ok() != Some(manifest.asset.size) {
        return Err("更新下载失败或文件大小不符".to_owned());
    }
    if hash_file(&zip)? != manifest.asset.sha256.to_ascii_lowercase() {
        return Err("更新文件 SHA-256 校验失败".to_owned());
    }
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
}
