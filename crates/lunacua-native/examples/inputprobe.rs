//! 输入端到端探针：激活窗口 → 点击 → 输入文本 → 截图验证。
//!
//! 用法：inputprobe.exe <进程名片段> <要输入的文本>

use lunacua_native::win::{dpi, input, process, tree, window};

fn main() {
    let _ = dpi::init_dpi_awareness();
    let args: Vec<String> = std::env::args().collect();
    let target = args.get(1).cloned().unwrap_or_else(|| "notepad".into());
    let text = args.get(2).cloned().unwrap_or_else(|| "hello 中文 😀".into());

    let windows = window::list_windows().unwrap_or_default();
    let Some(w) = windows
        .iter()
        .find(|w| w.process_name.to_lowercase().contains(&target.to_lowercase()))
    else {
        println!("no window matching {target:?}; available:");
        for w in &windows { println!("   {}", w.process_name); }
        return;
    };
    let hwnd = windows::Win32::Foundation::HWND(w.id.hwnd as *mut _);
    println!("target: {} [{:x}] bounds={:?}", w.process_name, w.id.hwnd as usize, w.bounds);

    println!("\n[1] integrity check");
    match input::ensure_input_allowed(w.id.pid) {
        Ok(()) => println!("   allowed (own IL {:?})", process::own_integrity_level().map(|i| i.label())),
        Err(e) => { println!("   BLOCKED: {e}"); return; }
    }

    println!("\n[2] activate");
    match input::activate(hwnd) {
        Ok(()) => println!("   foreground = {:x}", input::foreground_window().0 as usize),
        Err(e) => { println!("   FAILED: {e}"); return; }
    }

    println!("\n[3] observe before");
    let session = tree::Session::new().expect("UIA");
    let before = session.snapshot(hwnd, 40, 200).expect("snapshot");
    println!("   {} nodes", tree::flatten(&before).len());

    // 点击窗口中间偏下的位置（大概率是内容区）
    let cx = w.bounds.x + w.bounds.width / 2;
    let cy = w.bounds.y + w.bounds.height / 2;
    println!("\n[4] click at screen ({cx}, {cy})");
    match input::click_at(cx, cy, input::MouseButton::Left, 1) {
        Ok(()) => println!("   dispatched"),
        Err(e) => println!("   FAILED: {e}"),
    }
    std::thread::sleep(std::time::Duration::from_millis(300));

    println!("\n[5] type text: {text:?}");
    match input::type_text(&text) {
        Ok(()) => println!("   dispatched"),
        Err(e) => println!("   FAILED: {e}"),
    }
    std::thread::sleep(std::time::Duration::from_millis(500));

    println!("\n[6] observe after");
    let after = session.snapshot(hwnd, 40, 200).expect("snapshot2");
    let b = tree::identity_set(&before);
    let a = tree::identity_set(&after);
    let added: Vec<_> = a.difference(&b).take(10).collect();
    println!("   {} nodes, {} new identities", tree::flatten(&after).len(), a.difference(&b).count());
    println!("   changed = {}", b != a);
    for line in tree::format_tree(&after, "").lines().take(25) {
        println!("   {line}");
    }
    let _ = added;

    println!("\n[7] clipboard roundtrip");
    match input::set_clipboard_text("lunacua-clip-test") {
        Ok(()) => match input::read_clipboard_text() {
            Ok(t) => println!("   ok: {t:?}"),
            Err(e) => println!("   read failed: {e}"),
        },
        Err(e) => println!("   FAILED: {e}"),
    }
}
