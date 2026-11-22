//! 隔离测试：只做「激活 → 清空 → 输入 → 截图」。
//!
//! 目的是排除 helper 协议层的干扰，直接确认 `SendInput` 在每个字符上的行为。

use std::time::Duration;

use lunacua_native::win::input;
use lunacua_native::win::window::{list_windows, resolve, WindowId};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_CONTROL, VK_DELETE};

fn main() {
    let target = list_windows()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.process_name.eq_ignore_ascii_case("notepad.exe"))
        .expect("notepad must be running");
    let id = WindowId {
        hwnd: target.id.hwnd,
        pid: target.id.pid,
    };
    resolve(id).expect("window must resolve");
    let hwnd = HWND(id.hwnd as *mut _);

    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    clear(hwnd);

    let text = "hello world";
    println!("typing {text:?}");
    input::type_text(text).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    println!("after fast type: {:?}", read_back());

    let long = "the quick brown fox jumps over the lazy dog 0123456789 the quick brown fox";
    for (label, chunk, gap) in [("all-at-once", 0usize, 0u64), ("chunk8", 8, 2), ("chunk4", 4, 3), ("chunk1", 1, 1)] {
        clear(hwnd);
        let started = std::time::Instant::now();
        input::type_text_chunked_for_test(long, chunk, gap).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        let got = read_back();
        println!(
            "{label:12} ok={:5} elapsed={:4}ms got={got:?}",
            got == long,
            started.elapsed().as_millis()
        );
    }
}

fn clear(hwnd: HWND) {
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    input::press_vk(VK_DELETE).unwrap();
    std::thread::sleep(Duration::from_millis(400));
}

/// 全选复制后读剪贴板。
fn read_back() -> String {
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    input::chord(&[VK_CONTROL], windows::Win32::UI::Input::KeyboardAndMouse::VK_C).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    input::read_clipboard_text().unwrap_or_default()
}