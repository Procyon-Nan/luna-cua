//! Low-level hooks run only while this process owns the desktop lease.
use crate::guide::{self, Feedback};
use lunacua_native::win::{action, input};
use lunacua_native::{Error, Result};
use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, OnceLock,
    },
    thread,
    time::Instant,
};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F8};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, PeekMessageW, PostQuitMessage, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, KBDLLHOOKSTRUCT_FLAGS,
    LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_MOUSEMOVE, WM_QUIT, WM_SYSKEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_MOUSEHWHEEL,
};

const POINTER_SLOP: u32 = 6;
const QUIET_MS: u64 = 300;
static TAKEN: AtomicBool = AtomicBool::new(false);
static QUIET_UNTIL: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn taken() -> bool {
    TAKEN.load(Ordering::Acquire)
}
pub fn moving() -> bool {
    now_ms() < QUIET_UNTIL.load(Ordering::Acquire)
}

fn take_over() {
    if !TAKEN.swap(true, Ordering::AcqRel) {
        action::invalidate_observations();
        // SendInput can re-enter these hooks. Never release buttons inside a callback.
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

fn physical_keydown(message: u32, flags: KBDLLHOOKSTRUCT_FLAGS) -> bool {
    matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN)
        && (flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0)) == 0
}

unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if physical_keydown(message.0 as u32, key.flags) {
            if key.vkCode == VK_ESCAPE.0 as u32 {
                action::stop_observed_input();
                unsafe { PostQuitMessage(130) };
            } else if guide::active() {
                let event = if key.vkCode == u32::from(VK_F8.0) { Feedback::Confirm } else { Feedback::Key };
                if guide::feedback(event) { return LRESULT(1); }
            } else {
                take_over();
            }
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

thread_local! { static ANCHOR: Cell<POINT> = Cell::new(POINT::default()); }

fn moved(from: POINT, to: POINT) -> bool {
    from.x.abs_diff(to.x).max(from.y.abs_diff(to.y)) >= POINTER_SLOP
}

unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && !taken() {
        let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
        if event.flags & LLMHF_INJECTED != 0 {
            ANCHOR.set(event.pt);
        } else if guide::active() {
            match message.0 as u32 {
                WM_LBUTTONDOWN => { guide::feedback(Feedback::Down(event.pt.x, event.pt.y)); }
                WM_LBUTTONUP => { guide::feedback(Feedback::Up(event.pt.x, event.pt.y)); }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => { guide::feedback(Feedback::Scroll); }
                WM_MOUSEMOVE => {}
                _ => action::invalidate_observations(),
            }
        } else if message.0 as u32 != WM_MOUSEMOVE || input::dragging() {
            take_over();
        } else if moved(ANCHOR.get(), event.pt) || moving() {
            ANCHOR.set(event.pt);
            QUIET_UNTIL.store(now_ms() + QUIET_MS, Ordering::Release);
            action::invalidate_observations();
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub struct InputMonitor {
    thread: thread::JoinHandle<()>,
    tid: u32,
}

impl InputMonitor {
    pub fn start(notify: mpsc::SyncSender<crate::Message>) -> Result<Self> {
        TAKEN.store(false, Ordering::Release);
        QUIET_UNTIL.store(0, Ordering::Release);
        let (ready, wait) = mpsc::sync_channel(0);
        let thread = thread::Builder::new()
            .name("physical-input".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                // Establish the queue before another thread is allowed to post WM_QUIT.
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let hook = GetModuleHandleW(None).and_then(|module| {
                    let mut point = POINT::default();
                    GetCursorPos(&mut point)?;
                    ANCHOR.set(point);
                    let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)?;
                    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(module.into()), 0) {
                        Ok(mouse) => Ok((keyboard, mouse)),
                        Err(e) => {
                            let _ = UnhookWindowsHookEx(keyboard);
                            Err(e)
                        }
                    }
                });
                let (keyboard, mouse) = match hook {
                    Ok(hook) => hook,
                    Err(e) => {
                        let _ = ready.send(Err(Error::HResult {
                            call: "install input hooks",
                            hr: e.code().0,
                        }));
                        return;
                    }
                };
                let mut cleanup = None;
                let status = if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                    loop {
                        match GetMessageW(&mut msg, None, 0, 0).0 {
                            -1 => break 130, // Never continue a lease without a working stop key.
                            0 => break msg.wParam.0,
                            _ if msg.message == WM_APP && taken() && cleanup.is_none() => {
                                let notify = notify.clone();
                                cleanup = Some(thread::spawn(move || {
                                    if input::release_buttons().is_err() {
                                        input::exit_releasing_buttons(1);
                                    }
                                    // Busy dispatchers check the revision before returning their receipt.
                                    let _ = notify.try_send(crate::Message::Takeover);
                                }));
                            }
                            _ => {}
                        }
                    }
                } else {
                    0
                };
                let _ = UnhookWindowsHookEx(mouse);
                let _ = UnhookWindowsHookEx(keyboard);
                if let Some(cleanup) = cleanup {
                    cleanup.join().expect("input cleanup failed");
                }
                if status == 130 {
                    // Also works if the dispatcher is blocked in UIA, WGC or a host pipe.
                    // The OS releases the named lease when this helper exits.
                    lunacua_native::win::input::exit_releasing_buttons(130);
                }
            })
            .map_err(|e| Error::Internal {
                detail: format!("cannot start input monitor: {e}"),
            })?;
        let tid = wait.recv().map_err(|_| Error::Internal {
            detail: "input monitor exited during setup".into(),
        })??;
        Ok(Self { thread, tid })
    }

    pub fn stop(self) -> Result<()> {
        unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) }.map_err(|e| {
            Error::HResult {
                call: "stop input hooks",
                hr: e.code().0,
            }
        })?;
        self.thread.join().map_err(|_| Error::Internal {
            detail: "input monitor failed".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_KEYUP;
    #[test]
    fn only_physical_keydowns_interrupt() {
        assert!(physical_keydown(WM_KEYDOWN, KBDLLHOOKSTRUCT_FLAGS(0)));
        assert!(physical_keydown(WM_SYSKEYDOWN, KBDLLHOOKSTRUCT_FLAGS(0)));
        assert!(!physical_keydown(WM_KEYDOWN, LLKHF_INJECTED));
        assert!(!physical_keydown(WM_SYSKEYDOWN, LLKHF_LOWER_IL_INJECTED));
        assert!(!physical_keydown(WM_KEYUP, KBDLLHOOKSTRUCT_FLAGS(0)));
    }

    #[test]
    fn movement_uses_an_anchor_across_small_steps_and_negative_coordinates() {
        let origin = POINT { x: -4, y: 10 };
        assert!(!moved(origin, POINT { x: 0, y: 11 }));
        assert!(moved(origin, POINT { x: 2, y: 11 }));
    }
}
