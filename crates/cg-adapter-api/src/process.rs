//! A narrow read-only wrapper around a Windows process handle.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("client adapter is not compiled into this build")]
    UnsupportedClient,
    #[error("access denied while opening game process")]
    AccessDenied,
    #[error("unable to open game process")]
    Open,
    #[error("invalid read size")]
    InvalidSize,
    #[error("unable to read the requested process memory")]
    Read,
}

#[cfg(windows)]
mod platform {
    use super::ProcessError;
    use core::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Memory::{
        VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE, PAGE_EXECUTE_READ,
        PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    pub struct ReadOnlyProcess {
        handle: HANDLE,
    }

    impl ReadOnlyProcess {
        pub fn open(process_id: u32) -> Result<Self, ProcessError> {
            // This is the complete access mask this module can ever request.
            let access = PROCESS_VM_READ | PROCESS_QUERY_LIMITED_INFORMATION;
            // SAFETY: OpenProcess accepts any PID; an invalid PID simply returns a null handle.
            let mut handle = unsafe { OpenProcess(access, 0, process_id) };
            if handle.is_null() {
                if std::io::Error::last_os_error().raw_os_error() != Some(5) {
                    return Err(ProcessError::Open);
                }
                // Elevated administrators receive SeDebugPrivilege disabled.
                // Some launchers enable it for their children while Explorer
                // and ordinary UAC launches leave it disabled. Enabling it on
                // our own process before retrying gives both launch paths the
                // same read-only access. A standard user remains denied.
                enable_debug_privilege();
                handle = unsafe { OpenProcess(access, 0, process_id) };
                if handle.is_null() {
                    return Err(ProcessError::AccessDenied);
                }
            }
            Ok(Self { handle })
        }

        pub fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError> {
            if size > isize::MAX as usize {
                return Err(ProcessError::InvalidSize);
            }
            let mut output = vec![0_u8; size];
            if size == 0 {
                return Ok(output);
            }
            let mut bytes_read = 0_usize;
            // SAFETY: output is writable for `size` bytes and outlives this call. The source process
            // is only read, and ReadProcessMemory reports failure through its return value.
            let succeeded = unsafe {
                ReadProcessMemory(
                    self.handle,
                    address as *const c_void,
                    output.as_mut_ptr().cast::<c_void>(),
                    size,
                    &mut bytes_read,
                )
            };
            if succeeded == 0 || bytes_read != size {
                return Err(ProcessError::Read);
            }
            Ok(output)
        }

        pub fn read_pe_executable_image(
            &self,
            image_base: usize,
            maximum_size: usize,
        ) -> Result<Vec<u8>, ProcessError> {
            let dos_header = self.read(image_base, 0x40)?;
            if &dos_header[..2] != b"MZ" {
                return Err(ProcessError::Read);
            }
            let pe_offset = u32::from_le_bytes(dos_header[0x3C..0x40].try_into().unwrap()) as usize;
            if pe_offset == 0 || pe_offset > 0x1000 {
                return Err(ProcessError::Read);
            }
            let pe_header = self.read(image_base.saturating_add(pe_offset), 0x58)?;
            if &pe_header[..4] != b"PE\0\0" {
                return Err(ProcessError::Read);
            }
            let size = u32::from_le_bytes(pe_header[0x50..0x54].try_into().unwrap()) as usize;
            if size == 0 || size > maximum_size {
                return Err(ProcessError::Read);
            }
            let image_end = image_base.saturating_add(size);
            let mut image = vec![0_u8; size];
            let mut address = image_base;
            while address < image_end {
                let mut info = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: info is initialized and lives for this call.
                let queried = unsafe {
                    VirtualQueryEx(
                        self.handle,
                        address as *const c_void,
                        &mut info,
                        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                    )
                };
                if queried == 0 || info.RegionSize == 0 {
                    break;
                }
                let executable = info.State == MEM_COMMIT
                    && info.Protect
                        & (PAGE_EXECUTE
                            | PAGE_EXECUTE_READ
                            | PAGE_EXECUTE_READWRITE
                            | PAGE_EXECUTE_WRITECOPY)
                        != 0
                    && info.Protect & PAGE_GUARD == 0;
                let region_start = (info.BaseAddress as usize).max(image_base);
                let region_end = (info.BaseAddress as usize)
                    .saturating_add(info.RegionSize)
                    .min(image_end);
                if executable && region_end > region_start {
                    let destination = region_start - image_base;
                    let length = region_end - region_start;
                    let mut bytes_read = 0_usize;
                    // SAFETY: destination is a slice inside `image`; ReadProcessMemory only reads
                    // from the target process and writes at most `length` bytes to this buffer.
                    unsafe {
                        ReadProcessMemory(
                            self.handle,
                            region_start as *const c_void,
                            image[destination..].as_mut_ptr().cast::<c_void>(),
                            length,
                            &mut bytes_read,
                        );
                    }
                }
                let next = (info.BaseAddress as usize).saturating_add(info.RegionSize);
                if next <= address {
                    break;
                }
                address = next;
            }
            Ok(image)
        }
    }

    fn enable_debug_privilege() -> bool {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: handles and LUIDs are initialized by Win32 and the token is
        // closed before returning. Only this process's privilege is enabled.
        unsafe {
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            ) == 0
            {
                return false;
            }
            let name: Vec<u16> = "SeDebugPrivilege\0".encode_utf16().collect();
            let mut luid = std::mem::zeroed();
            let mut succeeded = false;
            if LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid) != 0 {
                let privileges = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [windows_sys::Win32::Security::LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                succeeded = AdjustTokenPrivileges(
                    token,
                    0,
                    &privileges,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) != 0
                    && std::io::Error::last_os_error().raw_os_error() == Some(0);
            }
            CloseHandle(token);
            succeeded
        }
    }

    impl Drop for ReadOnlyProcess {
        fn drop(&mut self) {
            // SAFETY: this struct owns the valid handle returned by OpenProcess.
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::ProcessError;

    pub struct ReadOnlyProcess;

    impl ReadOnlyProcess {
        pub fn open(_process_id: u32) -> Result<Self, ProcessError> {
            Err(ProcessError::Open)
        }

        pub fn read(&self, _address: usize, _size: usize) -> Result<Vec<u8>, ProcessError> {
            Err(ProcessError::Read)
        }

        pub fn read_pe_executable_image(
            &self,
            _image_base: usize,
            _maximum_size: usize,
        ) -> Result<Vec<u8>, ProcessError> {
            Err(ProcessError::Read)
        }
    }
}

pub use platform::ReadOnlyProcess;
