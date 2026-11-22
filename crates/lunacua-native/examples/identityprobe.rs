//! 可执行文件身份的实测探针。

use std::path::Path;

fn main() {
    let cases = [
        r"C:\Windows\System32\notepad.exe",
        r"C:\Windows\System32\calc.exe",
        r"C:\Program Files\WindowsApps\Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe\PaintApp\mspaint.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Windows\System32\mspaint_nonexistent.exe",
    ];
    for path in cases {
        let started = std::time::Instant::now();
        match lunacua_native::win::app_identity::inspect(Path::new(path)) {
            Ok(identity) => println!(
                "{path}\n    product={:?} version={:?}\n    signer={:?} resolvable={} ({} ms)",
                identity.product_name,
                identity.version,
                identity.signer(),
                identity.is_resolvable(),
                started.elapsed().as_millis()
            ),
            Err(e) => println!("{path}\n    -> {e}"),
        }
    }
    // 未签名程序：自己。
    let own = std::env::current_exe().expect("current exe");
    match lunacua_native::win::app_identity::inspect(&own) {
        Ok(identity) => println!(
            "{}\n    product={:?} signature={:?}",
            own.display(),
            identity.product_name,
            identity.signature
        ),
        Err(e) => println!("{} -> {e}", own.display()),
    }
}