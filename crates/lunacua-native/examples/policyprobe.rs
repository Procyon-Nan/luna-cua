//! 策略、审批、回合的实测探针。

use std::path::Path;

use lunacua_native::win::policy::{Access, AppList, Decision, Policy, Target};
use lunacua_native::win::session::{Guard, Turn, Verdict};

fn target<'a>(process: &'a str, executable: Option<&'a Path>, is_browser: bool) -> Target<'a> {
    Target {
        process,
        executable,
        aumid: None,
        is_browser,
    }
}

fn main() {
    // ---- 策略判定
    println!("=== 策略判定");
    let cases: Vec<(&str, Policy, &str, bool)> = vec![
        ("默认策略", Policy::default(), "notepad.exe", false),
        (
            "整体关闭",
            Policy {
                enabled: false,
                ..Policy::default()
            },
            "notepad.exe",
            false,
        ),
        (
            "浏览器被禁",
            Policy {
                allow_browser_and_computer_use: false,
                ..Policy::default()
            },
            "msedge.exe",
            true,
        ),
        (
            "拒绝名单",
            Policy {
                aumids: AppList {
                    deny: vec!["evil.exe".into()],
                    allow: vec!["evil.exe".into()],
                },
                ..Policy::default()
            },
            "evil.exe",
            false,
        ),
        (
            "默认放行",
            Policy {
                default_app_access: Access::Allow,
                ..Policy::default()
            },
            "notepad.exe",
            false,
        ),
    ];
    for (label, policy, process, browser) in cases {
        let decision = policy.decide(&target(process, None, browser));
        println!(
            "  {label:<12} {process:<12} -> {}{}",
            decision.as_str(),
            match decision {
                Decision::Deny { reason } => format!(" ({reason})"),
                _ => String::new(),
            }
        );
    }

    // ---- 审批
    println!("=== 审批");
    let mut guard = Guard::load().expect("load policy");
    guard.set_policy(Policy {
        allow_persistent_approval: true,
        ..Policy::default()
    });
    let app = target("notepad.exe", None, false);
    match guard.check(&app, "Notepad") {
        Ok(Verdict::NeedsApproval(request)) => println!(
            "  未审批 -> 需要审批 app={} risk={} kinds={:?}",
            request.app, request.risk_level, request.kinds
        ),
        Ok(Verdict::Allowed) => println!("  未审批 -> 直接允许（意外）"),
        Err(e) => println!("  未审批 -> {e}"),
    }
    let persistent = guard.approve("notepad.exe", true);
    println!("  approve(persistent) -> {persistent}");
    guard.consume(&app);
    match guard.check(&app, "Notepad") {
        Ok(Verdict::Allowed) => println!("  持久审批后 -> 允许"),
        Ok(Verdict::NeedsApproval(_)) => println!("  持久审批后 -> 仍需审批（意外）"),
        Err(e) => println!("  持久审批后 -> {e}"),
    }
    let other = target("calc.exe", None, false);
    match guard.check(&other, "Calculator") {
        Ok(Verdict::NeedsApproval(_)) => println!("  另一个应用 -> 需要审批（正确，票据不跨应用）"),
        Ok(Verdict::Allowed) => println!("  另一个应用 -> 允许（意外）"),
        Err(e) => println!("  另一个应用 -> {e}"),
    }

    // ---- 回合
    println!("=== 回合");
    let mut turn = Turn::default();
    println!("  initial active={}", turn.is_active());
    turn.start("t-1").expect("desktop lease");
    let active = turn.is_active();
    let id = turn.id().map(str::to_string);
    let touch = turn.touch();
    println!("  start -> active={active} id={id:?} touch={touch}");
    println!("  end -> was_active={}", turn.end());
    println!("  after end active={} touch={}", turn.is_active(), turn.touch());

    // ---- 分类
    println!("=== 分类");
    for (process, display) in [
        ("WindowsTerminal.exe", "Windows Terminal"),
        ("1Password.exe", "1Password"),
        ("MsMpEng.exe", "Windows Security"),
        ("msedge.exe", "Microsoft Edge"),
        ("notepad.exe", "Notepad"),
    ] {
        let c = lunacua_native::win::classify::classify(process, display);
        println!(
            "  {process:<22} risk={:<5} kinds={:?}",
            c.risk.as_str(),
            c.kinds.iter().map(|k| k.as_str()).collect::<Vec<_>>()
        );
    }
}
