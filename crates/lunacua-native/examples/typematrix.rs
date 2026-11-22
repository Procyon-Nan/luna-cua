//! 输入时序矩阵：一次性 / 分块 / 逐字符，比较各自的正确率。
//!
//! 用 UIA 文档文本校验（不是剪贴板，剪贴板有竞态）。

use std::time::Duration;

use lunacua_native::win::input;
use lunacua_native::win::tree::Session as TreeSession;
use lunacua_native::win::window::list_windows;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_CONTROL, VK_DELETE};

const TEXT: &str = "abcdefghij klmnopqrst";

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
    let tree = TreeSession::new().expect("accessibility session");
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let mut rows = Vec::new();
    for (label, chunk, gap) in [
        ("all-at-once", 0usize, 0u64),
        ("chunk20", 20, 5),
        ("chunk10", 10, 10),
        ("chunk5", 5, 20),
        ("chunk2", 2, 40),
        ("chunk1", 1, 60),
        ("chunk1-slow", 1, 120),
    ] {
        clear(&tree, hwnd);
        input::type_text_chunked_for_test(TEXT, chunk, gap).unwrap();
        let got = wait_for_text(&tree, hwnd, TEXT);
        let exact = got.as_deref() == Some(TEXT);
        println!("{label:12} exact={exact:5} got={:?}", got.as_deref().unwrap_or("<none>"));
        rows.push((label, exact));
    }

    let bad: Vec<_> = rows.iter().filter(|(_, ok)| !ok).map(|(l, _)| *l).collect();
    println!("\nfailed: {bad:?}");
    if !bad.is_empty() {
        std::process::exit(1);
    }
}

fn clear(tree: &TreeSession, hwnd: HWND) {
    input::activate(hwnd).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    input::chord(&[VK_CONTROL], VK_A).unwrap();
    std::thread::sleep(Duration::from_millis(180));
    input::press_vk(VK_DELETE).unwrap();
    let _ = wait_for_text(tree, hwnd, "");
    std::thread::sleep(Duration::from_millis(200));
}

fn wait_for_text(tree: &TreeSession, hwnd: HWND, expect: &str) -> Option<String> {
    let mut last = None;
    let mut stable_since: Option<(String, u32)> = None;
    for _ in 0..60 {
        if let Ok(snapshot) = tree.snapshot_with_text(hwnd, 8, 64) {
            let text = snapshot.document_text.unwrap_or_default();
            if text == expect {
                return Some(text);
            }
            match &mut stable_since {
                // 文本连续三次采样不变即认为管线已排空。
                Some((prev, count)) if *prev == text => {
                    *count += 1;
                    if *count >= 3 {
                        return Some(text);
                    }
                }
                slot => *slot = Some((text.clone(), 1)),
            }
            last = Some(text);
        }
        std::thread::sleep(Duration::from_millis(101));
    }
    last
}