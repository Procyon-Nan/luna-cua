//! Notepad 上单次、可验证的粘贴实验。
//!
//! 每次粘贴前清空并**确认已清空**，粘贴后只读一次。用来判断
//! 「剪贴板通道对 WinUI 文本框是否可靠」。

use std::time::Duration;

use lunacua_native::win::input;
use lunacua_native::win::window::list_windows;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TreeScope_Descendants,
    UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_CONTROL, VK_DELETE, VK_V};

fn main() {
    let target = list_windows()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.process_name.eq_ignore_ascii_case("notepad.exe"))
        .expect("notepad must be running");
    let hwnd = HWND(target.id.hwnd as *mut _);

    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    for payload in ["hello world", "中文测试", "a😀b", "mixed 中文 😀 text"] {
        clear(hwnd);
        let before = doc_text(hwnd);
        input::set_clipboard_text(payload).unwrap();
        input::chord(&[VK_CONTROL], VK_V).unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let after = doc_text(hwnd);
        println!(
            "clear={:?} paste={payload:?} -> {:?} ok={}",
            before,
            after,
            after.as_deref() == Some(payload)
        );
    }

    // 对照：逐字输入到清空后的控件。
    clear(hwnd);
    let text = "中文测试";
    input::type_text(text).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    println!("type {text:?} -> {:?}", doc_text(hwnd));
}

fn clear(hwnd: HWND) {
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    input::press_vk(VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(400));
}

fn doc_text(hwnd: HWND) -> Option<String> {
    // SAFETY: COM 在 STA 上初始化；元素引用不跨调用保留。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
        let root = automation.ElementFromHandle(hwnd).ok()?;
        let condition = automation
            .CreatePropertyCondition(
                UIA_IsTextPatternAvailablePropertyId,
                &windows::Win32::System::Variant::VARIANT::from(true),
            )
            .ok()?;
        let owner = root.FindFirst(TreeScope_Descendants, &condition).ok()?;
        let pattern: IUIAutomationTextPattern = owner.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let range = pattern.DocumentRange().ok()?;
        Some(range.GetText(4096).ok()?.to_string())
    }
}