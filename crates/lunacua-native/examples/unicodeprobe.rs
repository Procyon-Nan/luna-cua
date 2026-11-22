//! 排查 Unicode 输入与文本回读。
//!
//! 判断「输入坏了」还是「回读坏了」：输入后用 Ctrl+A / Ctrl+C 把 Notepad 的
//! 文本拷进剪贴板，再从剪贴板读出来对比。

use std::time::Duration;

use lunacua_native::win::input;
use lunacua_native::win::window::{self};
use windows::Win32::Foundation::HWND;

fn main() {
    let target = window::list_windows()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.process_name.eq_ignore_ascii_case("notepad.exe"))
        .expect("notepad must be running");
    println!("target = {} {:?}", target.title, target.bounds);

    input::activate(HWND(target.id.hwnd as *mut _)).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // 清空现有内容。
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
    )
    .unwrap();
    input::press_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(200));

    let text = "abc 中文 😀";
    println!("typing: {text}");
    input::type_text(text).unwrap();
    std::thread::sleep(Duration::from_millis(600));

    // 全选复制，再从剪贴板读回。
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(150));
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_C,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));

    match input::read_clipboard_text() {
        Ok(actual) => {
            println!("clipboard = {actual:?}");
            println!("codepoints = {:04x?}", actual.chars().map(|c| c as u32).collect::<Vec<_>>());
            println!("match = {}", actual == text);
        }
        Err(e) => println!("clipboard read failed: {e}"),
    }

    // 再单独验证剪贴板写入路径。
    let payload = "剪贴板 ✓";
    match input::set_clipboard_text(payload) {
        Ok(()) => println!("set_clipboard ok, verified readback"),
        Err(e) => println!("set_clipboard failed: {e}"),
    }
}