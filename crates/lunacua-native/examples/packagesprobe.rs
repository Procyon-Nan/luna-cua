//! 包仓库直读的实测探针。

fn main() {
    let started = std::time::Instant::now();
    let catalog = lunacua_native::win::packages::catalog();
    println!(
        "catalog: {} entries in {} ms",
        catalog.len(),
        started.elapsed().as_millis()
    );
    println!("all-user packages: {}", lunacua_native::win::packages::all_user_packages().len());
    println!("--- first 15");
    for entry in catalog.iter().take(15) {
        println!(
            "{}\n    display={:?} exe={:?}",
            entry.aumid,
            entry.display_name,
            entry.executable.as_ref().map(|p| p.display().to_string())
        );
    }
    for wanted in ["Microsoft.Paint", "Microsoft.WindowsNotepad", "Microsoft.WindowsCalculator"] {
        if let Some(entry) = catalog
            .iter()
            .find(|e| e.package_id.starts_with(wanted))
        {
            println!("=== {wanted}");
            println!("  aumid   {}", entry.aumid);
            println!("  display {}", entry.display_name);
            println!("  exe     {:?}", entry.executable);
        } else {
            println!("=== {wanted}: not found");
        }
    }
    let resolved = catalog
        .iter()
        .filter(|e| !e.display_name.is_empty() && !e.display_name.starts_with("ms-resource:"))
        .count();
    println!("resolved display names: {resolved}/{}", catalog.len());
    let with_exe = catalog.iter().filter(|e| e.executable.is_some()).count();
    println!("entries with executable: {with_exe}");
    let second = std::time::Instant::now();
    let _ = lunacua_native::win::packages::catalog();
    println!("cached read: {} ms", second.elapsed().as_millis());

    // 运行中的打包进程 → AUMID。
    println!("--- running packaged processes");
    let windows = lunacua_native::win::window::list_windows().unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    for w in &windows {
        if !seen.insert(w.id.pid) {
            continue;
        }
        match lunacua_native::win::packages::aumid_of_pid(w.id.pid) {
            Some(aumid) => println!("  {} (pid {}) -> {aumid}", w.process_name, w.id.pid),
            None => println!("  {} (pid {}) -> not packaged", w.process_name, w.id.pid),
        }
    }
}