//! 选中元素探针：找一个支持多选的窗口，读 `selected_elements`。
use lunacua_native::win::tree::Session;
use lunacua_native::win::window::list_windows;
use windows::Win32::Foundation::HWND;

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();
    let target = list_windows().unwrap_or_default().into_iter()
        .find(|w| w.title.contains("luna selection test"));
    let Some(w) = target else {
        println!("selection test window not found; windows are:");
        for w in list_windows().unwrap_or_default() { println!("  {:?}", w.title); }
        std::process::exit(1);
    };
    let tree = Session::new().expect("uia");
    let snapshot = tree.snapshot_with_text(HWND(w.id.hwnd as *mut _), 12, 200).expect("snapshot");
    println!("window: {:?}", w.title);
    println!("selected_text: {:?}", snapshot.selected_text);
    println!("selected_elements:");
    for (role, name) in &snapshot.selected_elements {
        println!("  {role}  {name}");
    }
    assert!(!snapshot.selected_elements.is_empty(), "multi-select list must report selected elements");
    println!("ok");
}
