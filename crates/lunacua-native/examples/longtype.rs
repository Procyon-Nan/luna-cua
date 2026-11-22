//! 用 Win32 `EDIT` 控件（Win+R 对话框）做长文本输入的对照实验。
//!
//! 与 Notepad 的 WinUI 控件相比，`EDIT` 是同步的、没有异步文本管线，
//! 能区分「输入通道坏了」与「目标应用处理不过来」。

use std::time::Duration;

use lunacua_native::win::input;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_ValuePatternId,
    IUIAutomationValuePattern,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN, VK_R};

const LONG: &str = "the quick brown fox jumps over the lazy dog 0123456789 the quick brown fox";

fn main() {
    input::chord(&[VK_LWIN], VK_R).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let dialog = find_run_dialog().expect("run dialog");
    input::activate(dialog).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    for (label, chunk, gap) in [
        ("all-at-once", 0usize, 0u64),
        ("chunk16", 16, 2),
        ("chunk8", 8, 2),
        ("chunk1", 1, 1),
    ] {
        clear();
        let started = std::time::Instant::now();
        input::type_text_chunked_for_test(LONG, chunk, gap).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let got = read_edit_value(dialog).unwrap_or_default();
        println!(
            "{label:12} ok={:5} elapsed={:4}ms len={:3} got={got:?}",
            got == LONG,
            started.elapsed().as_millis(),
            got.chars().count()
        );
    }

    input::press_vk(VK_ESCAPE).unwrap();
}

fn clear() {
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(120));
    input::press_vk(VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(250));
}

fn find_run_dialog() -> Option<HWND> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class: Vec<u16> = "#32770".encode_utf16().chain(std::iter::once(0)).collect();
    for caption in ["运行", "Run"] {
        let cap: Vec<u16> = caption.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: 字符串以 NUL 结尾。
        if let Ok(h) = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(cap.as_ptr())) } {
            if !h.is_invalid() {
                return Some(h);
            }
        }
    }
    None
}

fn read_edit_value(dialog: HWND) -> Option<String> {
    // SAFETY: COM 在 STA 上初始化；元素引用不跨调用保留。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
        let root = automation.ElementFromHandle(dialog).ok()?;
        let condition = automation
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0),
            )
            .ok()?;
        let edit: IUIAutomationElement = root.FindFirst(TreeScope_Descendants, &condition).ok()?;
        let pattern: IUIAutomationValuePattern = edit.GetCurrentPatternAs(UIA_ValuePatternId).ok()?;
        Some(pattern.CurrentValue().ok()?.to_string())
    }
}