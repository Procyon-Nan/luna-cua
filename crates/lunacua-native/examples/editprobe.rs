//! 隔离「输入坏了」还是「回读坏了」。
//!
//! 用 Win+R 运行对话框（原生 Win32 `EDIT` 控件）做对照实验：
//! 打开对话框 → 输入含 CJK 与 emoji 的文本 → 读回控件内容 → 关掉对话框不执行。

use std::time::Duration;

use lunacua_native::win::input;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_ValueValuePropertyId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN, VK_R};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetForegroundWindow};

fn main() {
    // 打开运行对话框。
    input::chord(&[VK_LWIN], VK_R).unwrap();
    std::thread::sleep(Duration::from_millis(700));

    let caption: Vec<u16> = "运行".encode_utf16().chain(std::iter::once(0)).collect();
    let class: Vec<u16> = "#32770".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 字符串以 NUL 结尾。
    let dialog = unsafe {
        FindWindowW(
            windows::core::PCWSTR(class.as_ptr()),
            windows::core::PCWSTR(caption.as_ptr()),
        )
    };
    let dialog = match dialog {
        Ok(h) if !h.is_invalid() => h,
        _ => {
            // 英文系统可能是 "Run"。
            let caption: Vec<u16> = "Run".encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                FindWindowW(
                    windows::core::PCWSTR(class.as_ptr()),
                    windows::core::PCWSTR(caption.as_ptr()),
                )
            }
            .unwrap_or_default()
        }
    };
    if dialog.is_invalid() {
        println!("run dialog not found");
        return;
    }
    println!("run dialog = {:#x}", dialog.0 as usize);
    input::activate(dialog).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let text = "abc 中文 😀";
    println!("typing: {:04x?}", text.chars().map(|c| c as u32).collect::<Vec<_>>());
    input::type_text(text).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    println!("after type_text: {:?}", read_edit_value(dialog));

    // 对照：同一个字符串走剪贴板粘贴。
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
    ).unwrap();
    input::press_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    input::paste_text(text).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    println!("after paste: {:?}", read_edit_value(dialog));

    // 对照：代理对按 down/up/down/up 交替发送。
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
    ).unwrap();
    input::press_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    for round in 0..3 {
        for (label, f) in [("paired", 0u8), ("alternating", 1u8)] {
            input::chord(
                &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
                windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
            ).unwrap();
            input::press_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE).unwrap();
            std::thread::sleep(Duration::from_millis(250));
            if f == 0 {
                input::type_text(text).unwrap();
            } else {
                input::type_text_alternating_for_test(text).unwrap();
            }
            std::thread::sleep(Duration::from_millis(450));
            let got = read_edit_value(dialog);
            println!("round {round} {label:12} -> {:?} match={}", got, got.as_deref() == Some(text));
        }
    }

    println!("foreground = {:#x}", unsafe { GetForegroundWindow().0 } as usize);
    let read = read_edit_value(dialog);
    println!("first edit = {read:?}");
    if let Some(s) = &read {
        println!("codepoints = {:04x?}", s.chars().map(|c| c as u32).collect::<Vec<_>>());
        println!("match = {}", s == text);
    }

    // 收尾：Escape 关闭对话框。
    input::press_vk(VK_ESCAPE).unwrap();
}

fn read_edit_value(dialog: HWND) -> Option<String> {
    // SAFETY: COM 在 STA 上初始化后使用，调用结束后不保留元素引用。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let automation: IUIAutomation = windows::Win32::System::Com::CoCreateInstance(
            &CUIAutomation,
            None,
            windows::Win32::System::Com::CLSCTX_ALL,
        )
        .ok()?;
        let root = automation.ElementFromHandle(dialog).ok()?;
        let condition = automation
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0),
            )
            .ok()?;
        let edit: IUIAutomationElement = root.FindFirst(
            windows::Win32::UI::Accessibility::TreeScope_Descendants,
            &condition,
        )
        .ok()?;
        let value = edit
            .GetCurrentPropertyValue(UIA_ValueValuePropertyId)
            .ok()?;
        let bstr = &value.Anonymous.Anonymous.Anonymous.bstrVal;
        if bstr.is_empty() {
            return None;
        }
        // 必须整段解码：逐个码元调用 from_utf16_lossy 会把代理对拆成两个
        // U+FFFD，看起来像「输入坏了」，实际是读取端拆错了。
        let units: Vec<u16> = bstr.iter().copied().collect();
        Some(String::from_utf16_lossy(&units))
    }
}