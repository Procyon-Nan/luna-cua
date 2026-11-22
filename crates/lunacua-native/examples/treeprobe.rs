//! UIA 树遍历探针：在真实窗口上验证深度/子数/耗时。

use std::time::Instant;
use lunacua_native::win::{dpi, tree, window};

fn main() {
    let _ = dpi::init_dpi_awareness();
    let target = std::env::args().nth(1).unwrap_or_else(|| "notepad".into()).to_lowercase();

    let windows = window::list_windows().unwrap_or_default();
    let Some(w) = windows
        .iter()
        .find(|w| w.process_name.to_lowercase().contains(&target))
    else {
        println!("no window matching {target:?}");
        println!("available:");
        for w in &windows {
            println!("   {}", w.process_name);
        }
        return;
    };

    println!("target: {} [{:x}] class={}", w.process_name, w.id.hwnd as usize, w.class_name);
    println!("bounds: {:?}", w.bounds);

    let session = match tree::Session::new() {
        Ok(s) => s,
        Err(e) => { println!("UIA init failed: {e}"); return; }
    };

    let hwnd = windows::Win32::Foundation::HWND(w.id.hwnd as *mut _);

    for (depth, limit) in [(tree::DEFAULT_MAX_DEPTH, tree::DEFAULT_CHILD_LIMIT), (12, 120)] {
        let start = Instant::now();
        match session.snapshot(hwnd, depth, limit) {
            Ok(root) => {
                let elapsed = start.elapsed();
                let nodes = tree::flatten(&root).len();
                let text = tree::format_tree(&root, "");
                println!(
                    "\nmax_depth={depth} child_limit={limit}: {} nodes, {} bytes, {:?}",
                    nodes, text.len(), elapsed
                );
                if depth == 12 {
                    println!("--- first 40 lines ---");
                    for line in text.lines().take(40) {
                        println!("{line}");
                    }
                }
            }
            Err(e) => println!("\nmax_depth={depth}: failed after {:?}: {e}", start.elapsed()),
        }
    }
}
