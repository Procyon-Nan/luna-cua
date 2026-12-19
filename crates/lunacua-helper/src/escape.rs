//! A low-level hook runs only while this process owns the desktop lease.
use std::{sync::mpsc, thread};
use lunacua_native::{Error, Result};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PeekMessageW, PostQuitMessage, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, KBDLLHOOKSTRUCT_FLAGS, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN, WM_QUIT,
};

fn physical_escape(message: usize, vk: u32, flags: KBDLLHOOKSTRUCT_FLAGS) -> bool {
    matches!(message, n if n == WM_KEYDOWN as usize || n == WM_SYSKEYDOWN as usize)
        && vk == VK_ESCAPE.0 as u32
        && (flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0)) == 0
}

unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if physical_escape(message.0, key.vkCode, key.flags) {
            lunacua_native::win::action::stop_observed_input();
            // Return to Windows before releasing keys: SendInput can itself enter this hook.
            unsafe { PostQuitMessage(130) };
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub struct EscapeWatch {
    thread: thread::JoinHandle<()>,
    tid: u32,
}

impl EscapeWatch {
    pub fn start() -> Result<Self> {
        let (ready, wait) = mpsc::sync_channel(0);
        let thread = thread::Builder::new().name("physical-escape".into()).spawn(move || unsafe {
            let mut msg = MSG::default();
            // Establish the queue before another thread is allowed to post WM_QUIT.
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let hook = GetModuleHandleW(None).and_then(|module| {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)
            });
            let hook = match hook {
                Ok(hook) => hook,
                Err(e) => {
                    let _ = ready.send(Err(Error::HResult { call: "install physical Escape hook", hr: e.code().0 }));
                    return;
                }
            };
            let status = if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                loop {
                    match GetMessageW(&mut msg, None, 0, 0).0 {
                        -1 => break 130, // Never continue a lease without a working stop key.
                        0 => break msg.wParam.0,
                        _ => {}
                    }
                }
            } else { 0 };
            let _ = UnhookWindowsHookEx(hook);
            if status == 130 {
                // Also works if the dispatcher is blocked in UIA, WGC or a host pipe.
                // The OS releases the named lease when this helper exits.
                lunacua_native::win::input::exit_releasing_buttons(130);
            }
        }).map_err(|e| Error::Internal { detail: format!("cannot start Escape listener: {e}") })?;
        let tid = wait.recv().map_err(|_| Error::Internal { detail: "Escape listener exited during setup".into() })??;
        Ok(Self { thread, tid })
    }

    pub fn stop(self) -> Result<()> {
        unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) }
            .map_err(|e| Error::HResult { call: "stop physical Escape hook", hr: e.code().0 })?;
        self.thread.join().map_err(|_| Error::Internal { detail: "Escape listener failed".into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_KEYUP;
    #[test]
    fn only_a_physical_escape_keydown_stops_control() {
        let vk = VK_ESCAPE.0 as u32;
        assert!(physical_escape(WM_KEYDOWN as usize, vk, KBDLLHOOKSTRUCT_FLAGS(0)));
        assert!(physical_escape(WM_SYSKEYDOWN as usize, vk, KBDLLHOOKSTRUCT_FLAGS(0)));
        assert!(!physical_escape(WM_KEYDOWN as usize, vk, LLKHF_INJECTED));
        assert!(!physical_escape(WM_SYSKEYDOWN as usize, vk, LLKHF_LOWER_IL_INJECTED));
        assert!(!physical_escape(WM_KEYUP as usize, vk, KBDLLHOOKSTRUCT_FLAGS(0)));
        assert!(!physical_escape(WM_KEYDOWN as usize, 65, KBDLLHOOKSTRUCT_FLAGS(0)));
    }
}
