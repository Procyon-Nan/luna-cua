//! 物理逐字输入（`SendInput` + `KEYEVENTF_UNICODE`）的回归测试。
//!
//! 用 UIA 文本验证而不是剪贴板回读：后者有竞态，`Ctrl+A`/`Ctrl+C` 发出后
//! 立刻读到的可能是上一次的内容，而 WinUI 的文本管线是异步的。
//!
//! 这条通道在 WinUI 上要求逐字符间隔 30 ms（见 `input::type_text` 的实测表），
//! 因此 9 个用例需要几秒。生产路径的 `type_text` 默认走剪贴板，这个探针专门
//! 守住「物理输入仍然可用」这条底线。

use std::time::Duration;

use lunacua_native::win::input;
use lunacua_native::win::tree::Session as TreeSession;
use lunacua_native::win::window::{list_windows, WindowId};
use windows::Win32::Foundation::HWND;

const CASES: &[(&str, &str)] = &[
    ("short-ascii", "hello world"),
    ("cjk", "中文测试"),
    ("emoji", "a😀b"),
    ("mixed", "abc 中文 😀 end"),
    ("long", "the quick brown fox jumps over the lazy dog 0123456789"),
    ("punct", "a,b.c;d:e/f?g!h-i_j+k=l"),
    ("very-long", "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua."),
    ("cjk-long", "这是一段较长的中文文本用来验证分批输入是否完整。"),
    ("emoji-multi", "start 😀 middle 🎉 end 👍"),
];

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();
    let Some(notepad) = list_windows()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.process_name.eq_ignore_ascii_case("notepad.exe"))
    else {
        println!("notepad is not running");
        std::process::exit(1);
    };
    let hwnd = HWND(notepad.id.hwnd as *mut _);
    let id = WindowId {
        hwnd: notepad.id.hwnd,
        pid: notepad.id.pid,
    };

    let tree = TreeSession::new().expect("accessibility session");
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let mut failures = 0;
    for (label, text) in CASES {
        clear(&tree, hwnd, id);
        input::type_text(text).unwrap();

        // 等文档文本稳定：WinUI 的文本管线是异步的，读早了必然读到中间态。
        let got = wait_for_text(&tree, hwnd, |s| s.contains(text).then(|| s.to_string()));
        let exact = got.as_deref() == Some(*text);
        println!(
            "{label:12} exact={exact:5} got={:?}",
            got.as_deref().unwrap_or("<none>")
        );
        if !exact {
            failures += 1;
        }
    }

    println!("\n{failures} of {} cases did not match exactly", CASES.len());
    if failures > 0 {
        std::process::exit(1);
    }
}

/// 清空文档：全选后删除，并等到文本为空。
fn clear(tree: &TreeSession, hwnd: HWND, id: WindowId) {
    let _ = id;
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    input::chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_A,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(150));
    input::press_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE).unwrap();
    wait_for_text(tree, hwnd, |s| s.trim().is_empty().then_some(String::new()));
    std::thread::sleep(Duration::from_millis(150));
}

/// 轮询文档文本，直到 `accept` 接受它或超时。
fn wait_for_text(
    tree: &TreeSession,
    hwnd: HWND,
    accept: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut last = None;
    for _ in 0..40 {
        if let Ok(snapshot) = tree.snapshot_with_text(hwnd, 8, 64) {
            if let Some(text) = snapshot.document_text {
                if let Some(done) = accept(&text) {
                    return Some(done);
                }
                last = Some(text);
            }
        }
        std::thread::sleep(Duration::from_millis(151));
    }
    last
}