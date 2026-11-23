//! Track one declared launch without granting input to whatever happens to be foreground.
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{resolve, WindowId};
use crate::error::{Error, Result};
use crate::win::{action, input, process, shell_apps};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, EVENT_SYSTEM_FOREGROUND, MSG, PM_REMOVE, WINEVENT_OUTOFCONTEXT,
};

// The WinEvent callback executes on the registering thread. Record *every* transition
// since arming, including a switch away and back between two foreground samples.
struct Watch {
    source: isize,
    shell_hosts: [isize; 2],
    saw_shell: bool,
    initial_input: u32,
    sent: Option<u32>,
    candidate: Option<isize>,
    invalid: bool,
}
impl Watch {
    fn record(&mut self, hwnd: isize, at: u32) {
        if hwnd == self.source && self.candidate.is_none() && !self.saw_shell {
            return;
        }
        if hwnd == 0
            || self
                .sent
                .is_none_or(|sent| (at.wrapping_sub(sent) as i32) < 0)
            || self.candidate.is_some_and(|first| first != hwnd)
        {
            self.invalid = true;
        } else if self.shell_hosts.contains(&hwnd)
            && hwnd != self.source
            && self.candidate.is_none()
        {
            // Auto-hiding launchers can return focus to Explorer while the new app starts.
            // This is an intermediate state, never a window granted input by this click.
            self.saw_shell = true;
        } else if self.saw_shell && hwnd == self.source {
            self.invalid = true;
        } else {
            self.candidate = Some(hwnd);
        }
    }
}
thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    static HOOK: Cell<isize> = const { Cell::new(0) };
}

unsafe extern "system" fn foreground_event(
    hook: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    at: u32,
) {
    if HOOK.get() == hook.0 as isize {
        WATCH.with_borrow_mut(|w| {
            if let Some(w) = w {
                w.record(hwnd.0 as isize, at);
            }
        });
    }
}
fn pump() {
    let mut msg = MSG::default();
    unsafe {
        for _ in 0..64 {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            DispatchMessageW(&msg);
        }
    }
}
pub(crate) fn handoff_click_time() -> Result<Option<u32>> {
    if HOOK.get() == 0 {
        return Ok(None);
    }
    pump();
    WATCH.with_borrow_mut(|watch| {
        let w = watch.as_mut().ok_or(Error::ForegroundChanged)?;
        if w.invalid
            || w.sent.is_some()
            || input::foreground_window().0 as isize != w.source
            || input::last_input_time() != Some(w.initial_input)
        {
            return Err(Error::ForegroundChanged);
        }
        // Stamp the whole SendInput batch. Further user input during the launch
        // changes GetLastInputInfo, even if the expected app happens to receive focus.
        w.sent = Some(unsafe { GetTickCount() }.max(1));
        Ok(w.sent)
    })
}

pub struct ForegroundHandoff {
    hook: HWINEVENTHOOK,
    executable: PathBuf,
}
pub enum LaunchWindow {
    Foreground(WindowId),
    Available(WindowId),
}
impl ForegroundHandoff {
    /// Resolve an exact display name through the local Shell catalog before clicking.
    /// The name is not matched to a window title and never used as a launch command.
    pub fn for_app(source: HWND, name: &str) -> Result<Self> {
        if name.trim().is_empty() || name.len() > 260 {
            return Err(Error::InvalidParams {
                detail: "expectApp requires an installed app name".into(),
            });
        }
        let mut matched = shell_apps::enumerate()?
            .into_iter()
            .filter(|app| app.display_name.eq_ignore_ascii_case(name));
        let executable = matched
            .next()
            .and_then(|app| app.executable)
            .filter(|_| matched.next().is_none())
            .ok_or_else(|| Error::InvalidParams {
                detail: format!("no unique Shell executable for app {name}"),
            })?;
        Self::begin(source, &executable)
    }

    pub fn begin(source: HWND, expected_executable: &Path) -> Result<Self> {
        if HOOK.get() != 0 {
            return Err(Error::Internal {
                detail: "nested foreground handoff".into(),
            });
        }
        let executable = expected_executable
            .canonicalize()
            .map_err(|_| Error::InvalidParams {
                detail: "cannot verify the expected executable".into(),
            })?;
        action::ensure_foreground(source)?;
        let initial_input = input::last_input_time().ok_or(Error::ForegroundChanged)?;
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(foreground_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            return Err(Error::Win32 {
                call: "SetWinEventHook",
                code: unsafe { windows::Win32::Foundation::GetLastError().0 },
            });
        }
        HOOK.set(hook.0 as isize);
        let shell = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
        let pid = process::pid_of_window(shell);
        let tray = unsafe {
            windows::Win32::UI::WindowsAndMessaging::FindWindowW(
                windows::core::w!("Shell_TrayWnd"),
                None,
            )
        }
        .ok()
        .filter(|h| pid != 0 && process::pid_of_window(*h) == pid);
        WATCH.replace(Some(Watch {
            source: source.0 as isize,
            shell_hosts: [shell.0 as isize, tray.map_or(0, |h| h.0 as isize)],
            saw_shell: false,
            initial_input,
            sent: None,
            candidate: None,
            invalid: false,
        }));
        Ok(Self { hook, executable })
    }

    fn matches_executable(&self, pid: u32) -> bool {
        process::image_path_of_pid(pid)
            .ok()
            .and_then(|path| Path::new(&path).canonicalize().ok())
            .as_ref()
            == Some(&self.executable)
    }

    /// Read-only after the click. A timeout or ambiguous foreground leaves the turn read-only.
    pub fn finish(self) -> std::result::Result<LaunchWindow, &'static str> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            pump();
            let (sent, init, candidate, invalid, hidden_source) = WATCH
                .with_borrow(|w| {
                    let w = w.as_ref()?;
                    Some((
                        w.sent?,
                        w.initial_input,
                        w.candidate,
                        w.invalid,
                        w.saw_shell.then_some(w.source),
                    ))
                })
                .ok_or("no dispatch timestamp")?;
            let last = input::last_input_time().ok_or("no input timestamp")?;
            if invalid {
                return Err("an unexpected foreground transition occurred");
            }
            if last != sent && last != init {
                return Err("another input event followed the click");
            }
            if let Some(hwnd) = candidate {
                let h = HWND(hwnd as *mut _);
                let id = WindowId {
                    hwnd,
                    pid: process::pid_of_window(h),
                };
                if last != sent {
                    return Err("the foreground event was not associated with this click");
                }
                if !self.matches_executable(id.pid) {
                    return Err("another application received focus");
                }
                // A foreground event can precede ShowWindow completing. Keep watching
                // the same HWND during the animation; an intervening event still stops us.
                let source_hidden = hidden_source.is_none_or(|s| {
                    !unsafe {
                        windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(s as _))
                    }
                    .as_bool()
                });
                if source_hidden
                    && input::foreground_window() == h
                    && resolve(id).is_ok()
                    && action::ensure_foreground(h).is_ok()
                {
                    return Ok(LaunchWindow::Foreground(id));
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        // Some single-instance launchers leave an existing panel behind Explorer.
        // Offer it for explicit activation only while the source has retained focus
        // and the last input still belongs to this click. Never adopt it as foreground.
        let wins = super::list_windows().map_err(|_| "could not enumerate launch windows")?;
        let mut targets = wins.iter().filter(|w| self.matches_executable(w.id.pid));
        let single = targets.next().filter(|_| targets.next().is_none());
        pump();
        let unchanged = WATCH.with_borrow(|w| {
            w.as_ref().is_some_and(|w| {
                !w.invalid
                    && !w.saw_shell
                    && w.candidate.is_none()
                    && w.sent.is_some()
                    && input::last_input_time() == w.sent
                    && input::foreground_window().0 as isize == w.source
            })
        });
        if !unchanged {
            return Err("the original foreground or input changed while waiting for launch");
        }
        single
            .map(|w| LaunchWindow::Available(w.id))
            .ok_or("no unique destination window appeared")
    }
}
impl Drop for ForegroundHandoff {
    fn drop(&mut self) {
        HOOK.set(0);
        WATCH.take();
        unsafe {
            let _ = UnhookWinEvent(self.hook);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn armed() -> Watch {
        Watch {
            source: 11,
            shell_hosts: [80, 81],
            saw_shell: false,
            initial_input: 60,
            sent: Some(92),
            candidate: None,
            invalid: false,
        }
    }
    #[test]
    fn shell_can_only_precede_the_destination() {
        let mut w = armed();
        w.record(80, 98);
        w.record(22, 99);
        assert!(w.saw_shell && !w.invalid && w.candidate == Some(22));
        w.record(81, 100);
        assert!(w.invalid);
    }
    #[test]
    fn departure_and_return_does_not_recover_authority() {
        let mut watch = armed();
        watch.record(22, 99);
        watch.record(33, 100);
        watch.record(22, 102);
        assert!(watch.invalid);
    }
    #[test]
    fn queued_focus_event_before_dispatch_is_not_the_result() {
        let mut watch = armed();
        watch.record(22, 91);
        assert!(watch.invalid);
        let mut normal = armed();
        normal.record(11, 90);
        normal.record(22, 93);
        assert!(!normal.invalid);
        assert_eq!(normal.candidate, Some(22));
    }
}
