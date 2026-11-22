//! 冒烟探针：验证窗口枚举、DPI、完整性级别、桌面状态可用。

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();

    println!("=== own integrity ===");
    match lunacua_native::win::process::own_integrity_level() {
        Ok(il) => println!("own IL = {:?} ({})", il, il.label()),
        Err(e) => println!("own IL failed: {e}"),
    }

    println!("\n=== input desktop ===");
    match lunacua_native::win::window::input_desktop_state() {
        Ok(()) => println!("desktop unlocked"),
        Err(e) => println!("desktop: {e}"),
    }

    println!("\n=== windows ===");
    match lunacua_native::win::window::list_windows() {
        Ok(ws) => {
            println!("count = {}", ws.len());
            for w in ws.iter().take(15) {
                println!(
                    "  [{:>10x}] {:<24} {:?} bounds={:?} title={:?}",
                    w.id.hwnd as usize, w.process_name, w.class_name, w.bounds, w.title
                );
            }
        }
        Err(e) => println!("list_windows failed: {e}"),
    }
}
