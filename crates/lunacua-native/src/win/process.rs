//! 进程信息与完整性级别。

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevationType, TokenIntegrityLevel, TOKEN_ELEVATION_TYPE,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use crate::error::{Error, Result};

/// Windows 完整性级别。数值与 `SECURITY_MANDATORY_*_RID` 一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct IntegrityLevel(pub u32);

impl IntegrityLevel {
    pub const UNTRUSTED: IntegrityLevel = IntegrityLevel(0x0000);
    pub const LOW: IntegrityLevel = IntegrityLevel(0x1000);
    pub const MEDIUM: IntegrityLevel = IntegrityLevel(0x2000);
    pub const MEDIUM_PLUS: IntegrityLevel = IntegrityLevel(0x2100);
    pub const HIGH: IntegrityLevel = IntegrityLevel(0x3000);
    pub const SYSTEM: IntegrityLevel = IntegrityLevel(0x4000);

    pub fn label(self) -> &'static str {
        match self {
            IntegrityLevel(0x0000) => "UNTRUSTED",
            IntegrityLevel(0x1000) => "LOW",
            IntegrityLevel(0x2000) => "MEDIUM",
            IntegrityLevel(0x2100) => "MEDIUM+",
            IntegrityLevel(0x3000) => "HIGH",
            IntegrityLevel(0x4000) => "SYSTEM",
            _ => "OTHER",
        }
    }
}

/// 打开进程并读取完整性级别。
///
/// **可能失败**：本机实测 `OpenProcess` 对某些进程直接返回失败
/// （`easytier-gui` 为 `OPENPROC_FAIL`）。调用方必须处理这种情况，
/// 不能假设总能拿到。
pub fn integrity_level_of_pid(pid: u32) -> Result<IntegrityLevel> {
    // SAFETY: 句柄在返回前关闭。
    unsafe {
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| Error::Win32 {
                call: "OpenProcess",
                code: e.code().0 as u32,
            })?;
        let mut token = HANDLE::default();
        let open_result = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        open_result.map_err(|e| Error::Win32 {
            call: "OpenProcessToken",
            code: e.code().0 as u32,
        })?;

        let mut size = 0u32;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut size);
        if size == 0 {
            let _ = CloseHandle(token);
            return Err(Error::Win32 {
                call: "GetTokenInformation(TokenIntegrityLevel)",
                code: 0,
            });
        }

        let mut buffer = vec![0u8; size as usize];
        let read = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr() as *mut _),
            size,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.map_err(|e| Error::Win32 {
            call: "GetTokenInformation(TokenIntegrityLevel)",
            code: e.code().0 as u32,
        })?;

        let label = &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sub_authority =
            windows::Win32::Security::GetSidSubAuthority(label.Label.Sid, 0);
        if sub_authority.is_null() {
            return Err(Error::Win32 {
                call: "GetSidSubAuthority",
                code: 0,
            });
        }
        Ok(IntegrityLevel(*sub_authority))
    }
}

/// 当前进程的完整性级别。
pub fn own_integrity_level() -> Result<IntegrityLevel> {
    integrity_level_of_pid(std::process::id())
}

/// 窗口所属进程 id。
pub fn pid_of_window(hwnd: windows::Win32::Foundation::HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: hwnd 由调用方保证有效；pid 写入本地变量。
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

/// 进程可执行文件的完整路径。
pub fn image_path_of_pid(pid: u32) -> Result<String> {
    // SAFETY: 句柄在返回前关闭；缓冲区按 API 要求预分配。
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|e| {
            Error::Win32 {
                call: "OpenProcess",
                code: e.code().0 as u32,
            }
        })?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.map_err(|e| Error::Win32 {
            call: "QueryFullProcessImageNameW",
            code: e.code().0 as u32,
        })?;
        Ok(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// 进程可执行文件名（不含路径，保留 `.exe`）。
pub fn process_name_of_pid(pid: u32) -> String {
    match image_path_of_pid(pid) {
        Ok(path) => path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&path)
            .to_string(),
        Err(_) => format!("pid-{pid}"),
    }
}

/// 进程是否已提升（UAC 提权）。
pub fn is_elevated_of_pid(pid: u32) -> Result<bool> {
    // SAFETY: 句柄在返回前关闭。
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|e| {
            Error::Win32 {
                call: "OpenProcess",
                code: e.code().0 as u32,
            }
        })?;
        let mut token = HANDLE::default();
        let r = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        r.map_err(|e| Error::Win32 {
            call: "OpenProcessToken",
            code: e.code().0 as u32,
        })?;

        let mut elevation = TOKEN_ELEVATION_TYPE::default();
        let mut size = 0u32;
        let r = GetTokenInformation(
            token,
            TokenElevationType,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        r.map_err(|e| Error::Win32 {
            call: "GetTokenInformation(TokenElevationType)",
            code: e.code().0 as u32,
        })?;
        Ok(elevation == windows::Win32::Security::TokenElevationTypeFull)
    }
}