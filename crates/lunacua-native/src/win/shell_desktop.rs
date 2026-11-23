//! Show the Windows desktop. Desktop observation and input use screenshot coordinates.
use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{IShellDispatch, Shell};
use super::{process, window::WindowId};
use crate::error::{Error, Result};

pub fn foreground_id(hwnd: HWND) -> Option<WindowId> {
    (!hwnd.is_invalid()).then(|| WindowId { hwnd: hwnd.0 as isize, pid: process::pid_of_window(hwnd) })
}

fn hr(call: &'static str) -> impl FnOnce(windows::core::Error) -> Error {
    move |e| Error::HResult {
        call,
        hr: e.code().0,
    }
}

fn with_com<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if init != RPC_E_CHANGED_MODE {
        init.ok().map_err(hr("CoInitializeEx"))?;
    }
    let result = f();
    if init.is_ok() {
        unsafe { CoUninitialize() }
    }
    result
}

pub fn show() -> Result<()> {
    with_com(|| unsafe {
        let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_ALL)
            .map_err(hr("CoCreateInstance(Shell)"))?;
        shell.MinimizeAll().map_err(|e| Error::InputOutcomeUnknown {
            detail: format!("Explorer MinimizeAll returned {e}"),
        })
    })
}
