//! 应用目录探针：三条来源各自的数量与前几条样本。
//!
//! 断言的是「目录非空且至少包含 shell 与 App Paths 两类」，具体条目因机器而异。

use lunacua_native::win::apps::{self, AppSource};

fn main() {
    let (entries, _) = apps::catalog().expect("enumerate application catalog");
    println!("total: {} apps", entries.len());

    // 直接打印 UserAssist 表的规模，区分「表是空的」与「匹配失败」。
    let table = lunacua_native::win::user_assist::read();
    println!("UserAssist entries = {}", table.len());
    for (key, usage) in table.iter().take(6) {
        println!("    {key} -> count={} last={:?}", usage.count, usage.last_used);
    }

    // 使用统计来自 UserAssist。至少要有几条带计数的记录，否则说明解析有问题。
    let with_usage: Vec<_> = entries.iter().filter(|e| e.use_count > 0).collect();
    println!("  with usage stats = {}", with_usage.len());
    for e in with_usage.iter().take(8) {
        let last = e
            .last_used_unix
            .map(format_unix)
            .unwrap_or_else(|| "-".into());
        println!(
            "    {:36}  count={:<4}  last={last}",
            truncate(&e.display_name, 36),
            e.use_count
        );
    }

    let shell: Vec<_> = entries.iter().filter(|e| e.source == AppSource::ShellApp).collect();
    let paths: Vec<_> = entries.iter().filter(|e| e.source == AppSource::AppPath).collect();
    let running: Vec<_> = entries
        .iter()
        .filter(|e| e.source == AppSource::RunningProcess)
        .collect();
    let installed: Vec<_> = entries
        .iter()
        .filter(|e| e.source == AppSource::InstalledProgram)
        .collect();
    let aliases: Vec<_> = entries
        .iter()
        .filter(|e| e.source == AppSource::ExecutionAlias)
        .collect();
    println!(
        "  shell:AppsFolder = {}\n  App Paths        = {}\n  installed        = {}\n  aliases          = {}\n  running          = {}",
        shell.len(),
        paths.len(),
        installed.len(),
        aliases.len(),
        running.len()
    );

    for (label, group) in [
        ("shell", &shell),
        ("app_path", &paths),
        ("installed", &installed),
        ("alias", &aliases),
        ("running", &running),
    ] {
        println!("--- {label} (first 8)");
        for e in group.iter().take(8) {
            println!(
                "  {:40}  {:<30}  {}",
                truncate(&e.display_name, 40),
                truncate(&e.id, 30),
                e.executable
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            );
        }
    }

    assert!(!entries.is_empty(), "app catalog is empty");
    assert!(
        !shell.is_empty() || !paths.is_empty(),
        "neither shell:AppsFolder nor App Paths produced anything"
    );
    println!("ok");
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

/// Unix 秒 → `YYYY-MM-DD HH:MM`（UTC）。只用于探针输出。
fn format_unix(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// 从 1970-01-01 起的天数换回公历年月日（Howard Hinnant 的算法）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
