//! Observe Explorer's desktop list, not the HWND covering the entire screen.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, POINT, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    AccessibleChildren, AccessibleObjectFromWindow, IAccessible,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN,
    VK_SHIFT,
};
use windows::Win32::UI::Shell::{ssfDESKTOP, IShellDispatch, IShellLinkDual, Shell};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetShellWindow, IsWindowVisible, WindowFromPoint, OBJID_CLIENT,
};

use super::{
    action, input, process,
    window::{self, Rect, WindowId},
};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub window: WindowId,
    list: isize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub child: i32,
    pub name: String,
    pub bounds: Rect,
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

/// GetShellWindow identifies the actual shell process. On different Windows
/// configurations, its list lives under Progman itself or a sibling WorkerW.
pub fn surface() -> Result<Surface> {
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return Err(Error::Unsupported {
                feature: "Explorer desktop icons",
            });
        }
        let pid = process::pid_of_window(shell);
        let find = |host: HWND| -> Option<Surface> {
            if process::pid_of_window(host) != pid {
                return None;
            }
            let view = FindWindowExW(Some(host), None, w!("SHELLDLL_DefView"), None).ok()?;
            let list = FindWindowExW(Some(view), None, w!("SysListView32"), None).ok()?;
            if process::pid_of_window(list) != pid || !IsWindowVisible(list).as_bool() {
                return None;
            }
            Some(Surface {
                window: WindowId {
                    hwnd: host.0 as isize,
                    pid,
                },
                list: list.0 as isize,
            })
        };
        if let Some(surface) = find(shell) {
            return Ok(surface);
        }
        let mut prev = None;
        let mut surface = None;
        while let Ok(worker) = FindWindowExW(None, prev, w!("WorkerW"), None) {
            if let Some(found) = find(worker) {
                if surface.replace(found).is_some() {
                    return Err(Error::Unsupported {
                        feature: "ambiguous Explorer desktop icon hosts",
                    });
                }
            }
            prev = Some(worker);
        }
        surface.ok_or(Error::Unsupported {
            feature: "visible Explorer desktop icons",
        })
    }
}

/// Discovery and activation use the same foreground identity. When Progman holds
/// focus and WorkerW hosts the icon list, both refer to the desktop surface.
pub fn foreground_id(hwnd: HWND) -> Option<WindowId> {
    if hwnd.is_invalid() {
        return None;
    }
    if hwnd == unsafe { GetShellWindow() } {
        if let Ok(desktop) = surface() {
            return Some(desktop.window);
        }
    }
    Some(WindowId {
        hwnd: hwnd.0 as isize,
        pid: process::pid_of_window(hwnd),
    })
}

// AccessibleChildren and accHitTest return owning VARIANTs. Clear every slot,
// including dispatch objects for children we don't use.
fn take_child(v: &mut VARIANT) -> Option<i32> {
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        let value = (inner.vt == VT_I4).then(|| inner.Anonymous.lVal);
        let _ = VariantClear(v);
        value.filter(|id| *id > 0)
    }
}

impl Surface {
    fn verify(&self) -> Result<()> {
        window::input_desktop_state()?;
        if surface()? != *self {
            return Err(Error::WindowIdentityChanged);
        }
        Ok(())
    }

    pub fn owns_foreground(&self, foreground: HWND) -> bool {
        !foreground.is_invalid()
            && process::pid_of_window(foreground) == self.window.pid
            && (foreground.0 as isize == self.window.hwnd
                || foreground == unsafe { GetShellWindow() })
    }

    fn accessible(&self) -> Result<IAccessible> {
        let mut ptr = std::ptr::null_mut();
        unsafe {
            AccessibleObjectFromWindow(
                HWND(self.list as _),
                OBJID_CLIENT.0 as u32,
                &IAccessible::IID,
                &mut ptr,
            )
            .map_err(hr("AccessibleObjectFromWindow(desktop list)"))?;
            Ok(IAccessible::from_raw(ptr))
        }
    }

    pub fn observe(&self) -> Result<Vec<Icon>> {
        self.verify()?;
        with_com(|| unsafe {
            let list = self.accessible()?;
            let count = list
                .accChildCount()
                .map_err(hr("IAccessible.accChildCount"))?;
            if !(0..=4096).contains(&count) {
                return Err(Error::Unsupported {
                    feature: "desktop icon list exceeds 4096 children",
                });
            }
            if count == 0 {
                return Ok(Vec::new());
            }
            let mut children = vec![VARIANT::default(); count as usize];
            let mut fetched = 0;
            let read = AccessibleChildren(&list, 0, &mut children, &mut fetched);
            // Explorer exposes list items as child IDs plus a separate IDispatch
            // object for the list's own window. Only child IDs address icons.
            let ids: Vec<_> = children.iter_mut().filter_map(take_child).collect();
            read.map_err(hr("AccessibleChildren(desktop list)"))?;
            if fetched != count {
                return Err(Error::ObservationInvalidated {
                    reason: "Explorer desktop icons changed during observation",
                });
            }
            ids.into_iter().map(|id| icon(&list, id)).collect()
        })
    }

    /// Resolve the *observed* icon in Explorer's merged desktop namespace. The
    /// target authenticates the next foreground; it is never executed or exposed to JS.
    pub fn target_executable(&self, observed: &Icon) -> Result<PathBuf> {
        self.verify()?;
        with_com(|| unsafe {
            let list = self.accessible()?;
            if icon(&list, observed.child)? != *observed {
                return Err(Error::ObservationInvalidated {
                    reason: "desktop icon changed before launch",
                });
            }
            let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_ALL)
                .map_err(hr("CoCreateInstance(Shell)"))?;
            let folder = shell
                .NameSpace(&VARIANT::from(ssfDESKTOP.0))
                .map_err(hr("Shell.NameSpace(desktop)"))?;
            let items = folder.Items().map_err(hr("Folder.Items"))?;
            let count = items.Count().map_err(hr("FolderItems.Count"))?;
            let mut candidate = None;
            for i in 0..count {
                let item = items
                    .Item(&VARIANT::from(i))
                    .map_err(hr("FolderItems.Item"))?;
                if item.Name().map_err(hr("FolderItem.Name"))? != observed.name {
                    continue;
                }
                if candidate.replace(item).is_some() {
                    return Err(Error::Unsupported {
                        feature: "desktop icons with ambiguous names",
                    });
                }
            }
            let item = candidate.ok_or(Error::ObservationInvalidated {
                reason: "desktop icon no longer matches a shell item",
            })?;
            let path = if item.IsLink().map_err(hr("FolderItem.IsLink"))?.as_bool() {
                let link: IShellLinkDual = item
                    .GetLink()
                    .and_then(|d| d.cast())
                    .map_err(hr("FolderItem.GetLink"))?;
                link.Path().map_err(hr("IShellLinkDual.Path"))?
            } else {
                item.Path().map_err(hr("FolderItem.Path"))?
            };
            let path = PathBuf::from(path.to_string());
            if !path.is_absolute()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Err(Error::Unsupported {
                    feature: "desktop launch without an identifiable executable target",
                });
            }
            Ok(path)
        })
    }

    /// Only enter Show Desktop from the caller's observed application. If already there, leave it shown.
    pub fn show(&self, expected: WindowId) -> Result<()> {
        self.verify()?;
        let foreground = input::foreground_window();
        if self.owns_foreground(foreground) && expected == self.window {
            return action::ensure_foreground(foreground);
        }
        let expected_hwnd = HWND(expected.hwnd as _);
        if process::pid_of_window(expected_hwnd) != expected.pid {
            return Err(Error::WindowIdentityChanged);
        }
        input::ensure_input_allowed(self.window.pid)?;
        let baseline = input::last_input_time().ok_or(Error::ForegroundChanged)?;
        with_com(|| unsafe {
            let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_ALL)
                .map_err(hr("CoCreateInstance(Shell)"))?;
            action::ensure_foreground(expected_hwnd)?;
            if self.owns_foreground(expected_hwnd) {
                return Ok(());
            }
            shell.MinimizeAll().map_err(|e| Error::InputOutcomeUnknown {
                detail: format!("Explorer MinimizeAll returned {e}"),
            })
        })?;
        let start = Instant::now();
        let mut requested_focus = false;
        loop {
            if input::last_input_time() != Some(baseline) {
                return Err(Error::InputOutcomeUnknown {
                    detail: "desktop input changed after showing Explorer".into(),
                });
            }
            let fg = input::foreground_window();
            if self.owns_foreground(fg) {
                break;
            }
            // MinimizeAll does not focus the icons. Explicitly request that once,
            // only if the original foreground or the verified shell still owns focus.
            if !requested_focus
                && start.elapsed() >= Duration::from_millis(180)
                && (fg == expected_hwnd || process::pid_of_window(fg) == self.window.pid)
            {
                self.verify().map_err(|e| Error::InputOutcomeUnknown {
                    detail: e.to_string(),
                })?;
                action::ensure_foreground(fg).map_err(|e| Error::InputOutcomeUnknown {
                    detail: e.to_string(),
                })?;
                requested_focus = true;
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(
                        GetShellWindow(),
                    );
                }
            }
            if start.elapsed() >= Duration::from_millis(1500) {
                return Err(Error::InputOutcomeUnknown { detail: "Explorer was asked to show the desktop, but its icon surface did not gain focus".into() });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.verify().map_err(|e| Error::InputOutcomeUnknown {
            detail: format!("Explorer desktop changed after show: {e}"),
        })
    }

    pub fn double_click(
        &self,
        observed: &Icon,
        observer: &mut dyn action::Observer,
    ) -> Result<action::Receipt> {
        self.verify()?;
        input::ensure_input_allowed(self.window.pid)?;
        let started = Instant::now();
        let b = observed.bounds;
        let (x, y) = (b.x + b.width / 2, b.y + b.height / 2);
        with_com(|| unsafe {
            let list = self.accessible()?;
            if icon(&list, observed.child)? != *observed
                || take_child(
                    &mut list
                        .accHitTest(x, y)
                        .map_err(hr("IAccessible.accHitTest"))?,
                ) != Some(observed.child)
            {
                return Err(Error::ObservationInvalidated {
                    reason: "the desktop icon changed or no longer occupies the observed point",
                });
            }
            Ok(())
        })?;
        self.verify()?;
        let fg = input::foreground_window();
        if !self.owns_foreground(fg) {
            return Err(Error::ForegroundChanged);
        }
        action::ensure_foreground(fg)?;
        if [
            VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
        ]
        .iter()
        .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0)
        {
            return Err(Error::ObservationInvalidated {
                reason: "a modifier or mouse button is held over the desktop",
            });
        }
        if unsafe { WindowFromPoint(POINT { x, y }) }.0 as isize != self.list {
            return Err(Error::PointOutsideTarget {
                x,
                y,
                actual: "another surface covers the desktop icon".into(),
            });
        }
        observer.dispatch(action::DispatchInfo {
            kind: "click",
            route: action::Route::SendInput,
            point: Some((x, y)),
        });
        let (dispatched, warning) = match input::click_at(x, y, input::MouseButton::Left, 2) {
            Ok(()) => (action::Dispatched::Sent, None),
            Err(Error::InputOutcomeUnknown { mut detail }) => {
                if let Err(err) = input::release_buttons() {
                    detail.push_str(&format!("; button cleanup: {err}"));
                }
                (action::Dispatched::PossiblySent, Some(detail))
            }
            Err(err) => return Err(err),
        };
        Ok(action::Receipt {
            dispatched,
            route: action::Route::SendInput,
            elapsed_ms: started.elapsed().as_millis() as u64,
            warning,
        })
    }
}

fn icon(list: &IAccessible, child: i32) -> Result<Icon> {
    let key = VARIANT::from(child);
    let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
    unsafe {
        let name = list
            .get_accName(&key)
            .map_err(hr("IAccessible.get_accName"))?
            .to_string();
        list.accLocation(&mut x, &mut y, &mut width, &mut height, &key)
            .map_err(hr("IAccessible.accLocation"))?;
        let bounds = Rect {
            x,
            y,
            width,
            height,
        };
        if !bounds.is_valid() {
            return Err(Error::ElementHasNoBounds {
                element: child as u64,
            });
        }
        Ok(Icon {
            child,
            name,
            bounds,
        })
    }
}
