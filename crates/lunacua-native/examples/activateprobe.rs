//! `IApplicationActivationManager` 的启动实测。

fn main() {
    // AUMID 的左边是包族名，不是带版本的全名。
    let cases = [
        "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        "Microsoft.Paint_8wekyb3d8bbwe!App",
        "Microsoft.NotARealPackage_8wekyb3d8bbwe!App",
    ];
    for aumid in cases {
        let started = std::time::Instant::now();
        match lunacua_native::win::packages::activate(aumid) {
            Ok(pid) => println!("{aumid}\n    -> pid {pid} in {} ms", started.elapsed().as_millis()),
            Err(e) => println!("{aumid}\n    -> {e}"),
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));
    println!("--- windows");
    for w in lunacua_native::win::window::list_windows().unwrap_or_default() {
        println!("  {} | {} | pid {}", w.process_name, w.title, w.id.pid);
    }
}