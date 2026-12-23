//! Real-time enumeration of supported game windows.

use crate::client::client_for_process_name;
use cg_core::ClientKind;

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

#[cfg(windows)]
mod platform {
    use super::client_for_process_name;
    use super::{looks_like_game_window, WindowInfo};
    use cg_core::ClientKind;
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct EnumContext {
        supported_processes: HashMap<u32, ClientKind>,
        windows: Vec<WindowInfo>,
    }

    pub fn list_game_windows() -> Vec<WindowInfo> {
        let mut context = EnumContext {
            supported_processes: supported_process_ids(),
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
        context.windows
    }

    fn supported_process_ids() -> HashMap<u32, ClientKind> {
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

    pub fn list_game_windows() -> Vec<WindowInfo> {
        Vec::new()
    }
}

pub use platform::list_game_windows;
