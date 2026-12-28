//! Real-time enumeration of supported game windows.

use crate::client::client_for_process_name;
use cg_core::ClientKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub process_id: u32,
    pub title: String,
    pub client: ClientKind,
}

pub fn looks_like_game_window(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    if lower.contains("launcher")
        || lower.contains("启动器")
        || lower.contains("啟動器")
        || lower.contains("登录器")
        || lower.contains("登入器")
    {
        return false;
    }
    lower.starts_with("bluecg")
        || lower.starts_with("bluehd")
        || lower.starts_with("blue v")
        || (title.contains('[') && lower.contains("map:"))
        || lower.starts_with("cg ")
        || lower.starts_with("魔力宝贝 3.0.0")
        || lower.starts_with("魔力寶貝 3.0.0")
}

pub fn is_supported_game_process_name(name: &str) -> bool {
    client_for_process_name(name).is_some()
}

pub fn list_game_windows() -> Vec<WindowInfo> {
    list_game_windows_and_bluecg_pids().0
}

/// The process may exit or its PID may be reused after the snapshot.
pub fn bluecg_process_directory(process_id: u32) -> Option<PathBuf> {
    let image = platform::process_image_path(process_id)?;
    bluecg_directory_for_image(&image).map(Path::to_path_buf)
}

fn bluecg_directory_for_image(image: &Path) -> Option<&Path> {
    let client = ClientKind::BlueCg;
    let name = image.file_name()?.to_str()?;
    let root = image.parent()?;
    (name.eq_ignore_ascii_case(client.directory_executable()) && client.matches_directory(root))
        .then_some(root)
}

#[cfg(windows)]
mod platform {
    use super::client_for_process_name;
    use super::{looks_like_game_window, WindowInfo};
    use cg_core::ClientKind;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct EnumContext {
        supported_processes: HashMap<u32, ClientKind>,
        windows: Vec<WindowInfo>,
    }

    pub fn list_game_windows_and_bluecg_pids() -> (Vec<WindowInfo>, Vec<u32>) {
        let mut bluecg_pids = Vec::new();
        let mut context = EnumContext {
            supported_processes: supported_process_ids(&mut bluecg_pids),
            windows: Vec::new(),
        };
        // SAFETY: the callback receives a pointer to `windows`, which remains alive and uniquely
        // borrowed for the duration of EnumWindows. Win32 invokes the callback synchronously.
        unsafe {
            EnumWindows(
                Some(enum_window),
                (&mut context as *mut EnumContext) as LPARAM,
            );
        }
        (context.windows, bluecg_pids)
    }

    pub(super) fn process_image_path(pid: u32) -> Option<PathBuf> {
        // SAFETY: any PID is allowed. Only request permission to query process metadata.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: OpenProcess returned a new, valid handle owned by this function.
        let process = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut buffer = vec![0u16; 32768];
        let mut length = buffer.len() as u32;
        // SAFETY: the handle stays live and length is the buffer capacity in UTF-16 units.
        let ok = unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut length)
        };
        (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buffer[..length as usize])))
    }

    fn supported_process_ids(bluecg_pids: &mut Vec<u32>) -> HashMap<u32, ClientKind> {
        let mut result = HashMap::new();
        // SAFETY: Toolhelp snapshots are closed below; entries are only read while the snapshot is
        // alive, and structure sizes are supplied as required by the Win32 API.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
                return result;
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..PROCESSENTRY32W::default()
            };
            if Process32FirstW(snapshot, &mut entry) != 0 {
                loop {
                    let length = entry
                        .szExeFile
                        .iter()
                        .position(|unit| *unit == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
                    if let Some(client) = client_for_process_name(&name) {
                        if client == ClientKind::BlueCg
                            && name.eq_ignore_ascii_case(client.directory_executable())
                        {
                            bluecg_pids.push(entry.th32ProcessID);
                        }
                        result.insert(entry.th32ProcessID, client);
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snapshot);
        }
        result
    }

    unsafe extern "system" fn enum_window(window: HWND, parameter: LPARAM) -> i32 {
        if IsWindowVisible(window) == 0 {
            return 1;
        }
        let length = GetWindowTextLengthW(window);
        if length <= 0 {
            return 1;
        }
        let mut buffer = vec![0_u16; length as usize + 1];
        let copied = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buffer[..copied as usize]);
        if !looks_like_game_window(&title) {
            return 1;
        }
        let mut process_id = 0_u32;
        GetWindowThreadProcessId(window, &mut process_id);
        let context = &mut *(parameter as *mut EnumContext);
        if process_id != 0 {
            if let Some(client) = context.supported_processes.get(&process_id).copied() {
                context.windows.push(WindowInfo {
                    process_id,
                    title,
                    client,
                });
            }
        }
        1
    }
}

#[cfg(not(windows))]
mod platform {
    use super::WindowInfo;
    use std::path::PathBuf;

    pub fn list_game_windows_and_bluecg_pids() -> (Vec<WindowInfo>, Vec<u32>) {
        (Vec::new(), Vec::new())
    }

    pub(super) fn process_image_path(_pid: u32) -> Option<PathBuf> {
        None
    }
}

pub use platform::list_game_windows_and_bluecg_pids;

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn image_lookup_handles_missing_pids_and_rejects_non_bluecg_executables() {
        let pid = std::process::id();
        let image = platform::process_image_path(pid).unwrap();
        assert_eq!(
            image.canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
        assert!(bluecg_process_directory(pid).is_none());
        assert!(bluecg_process_directory(u32::MAX).is_none());
    }
}
