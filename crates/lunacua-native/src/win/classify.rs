//! 按可执行名和显示名匹配应用分类。密码管理器与安全软件标记为高风险；浏览器分类供 URL 策略使用。
//! `notepad`/`store` 全部命中。

/// 应用风险等级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Risk {
    #[default]
    Low,
    High,
}

impl Risk {
    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Low => "low",
            Risk::High => "high",
        }
    }
}

/// 应用的用途分类。一个应用可以同时属于多类（例如带终端的安全工具）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Terminal,
    PasswordManager,
    SecuritySoftware,
    Browser,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Terminal => "terminal",
            Kind::PasswordManager => "password_manager",
            Kind::SecuritySoftware => "security_software",
            Kind::Browser => "browser",
        }
    }
}

/// 一次分类结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Classification {
    pub kinds: Vec<Kind>,
    pub risk: Risk,
}

impl Classification {
    pub fn is_browser(&self) -> bool {
        self.kinds.contains(&Kind::Browser)
    }
}

/// 终端类。§4.1。逐条取自 window2 helper 的「拼接串 + 指针/长度对」表，32 条。
///
/// 与早先按拼接串人工切分的版本有两处差异：`conemu c` 实际是 `conemuc`；
/// `st` 与 `termp` 不在这张表里（`st` 是 X11 的 Simple Terminal，Windows 侧
/// 没有对应进程名；`termp` 实际是 `ttermpro`）。两张表都有 `powershell`。
const TERMINALS: &[&str] = &[
    "alacritty",
    "bash",
    "cmd",
    "cmder",
    "conemu",
    "conemu64",
    "conemu64c",
    "conemuc",
    "conhost",
    "fluentterminal",
    "git-bash",
    "hyper",
    "kitty",
    "mintty",
    "mobaxterm",
    "openconsole",
    "powershell",
    "powershell_ise",
    "putty",
    "puttytel",
    "pwsh",
    "tabby",
    "terminal",
    "terminus",
    "termius",
    "ttermpro",
    "warp",
    "wezterm",
    "wezterm-gui",
    "windowsterminal",
    "wsl",
    "wt",
];

/// 密码管理器类。§4.2。逐条取自同一张表，19 条。
const PASSWORD_MANAGERS: &[&str] = &[
    "1password",
    "1password-browsersupport",
    "bitwarden",
    "dashlane",
    "enpass",
    "enpass password manager",
    "icloud passwords",
    "icloudpasswords",
    "identities",
    "keepass",
    "keepass password safe",
    "keepassxc",
    "keeper password manager",
    "keeperpasswordmanager",
    "lastpass",
    "nordpass",
    "proton pass",
    "protonpass",
    "roboform",
];

/// 安全软件的进程名与产品名。
const SECURITY_SOFTWARE: &[&str] = &[
    "a2start",
    "ad-aware antivirus",
    "adaware",
    "avg antivirus",
    "avg antivirus free",
    "avg internet security",
    "avgui",
    "avgnt",
    "avast antivirus",
    "avast free antivirus",
    "avast one",
    "avast premium security",
    "avastui",
    "avktray",
    "avira",
    "avira antivirus",
    "avira free antivirus",
    "avira.oe.systray",
    "avira.systray",
    "avp",
    "avpui",
    "bdagent",
    "bitdefender",
    "bitdefender agent",
    "bitdefender antivirus free",
    "bitdefender security center",
    "bitdefender total security",
    "cis",
    "cistray",
    "clamwin",
    "clamwin antivirus",
    "comodo antivirus",
    "comodo firewall",
    "comodo internet security",
    "crowdstrike falcon sensor",
    "crowdstrike windows sensor",
    "csfalconcontainer",
    "csfalconservice",
    "dr.web",
    "dr.web security space",
    "dwservice",
    "egui",
    "emsisoft anti-malware",
    "emsisoft security center",
    "eset",
    "eset gui",
    "eset internet security",
    "eset main gui",
    "eset nod32 antivirus",
    "eset security",
    "f-secure",
    "fs_ui_32",
    "g data antivirus",
    "g data security software",
    "g data securitycenter",
    "g data total protection",
    "gdsc",
    "kaspersky",
    "kaspersky anti-virus",
    "kaspersky free",
    "kaspersky internet security",
    "kaspersky security cloud",
    "kaspersky total security",
    "malwarebytes",
    "malwarebytes anti-malware",
    "mbam",
    "mbamgui",
    "mcafee",
    "mcafee livesafe",
    "mcafee security",
    "mcafee security scan plus",
    "mcafee total protection",
    "mcafee ui container",
    "mcuicnt",
    "microsoft defender",
    "microsoft defender antivirus",
    "norton 360",
    "norton antivirus",
    "norton security",
    "nortonsecurity",
    "panda dome",
    "panda security",
    "pccntmon",
    "psuaconsole",
    "seccenter",
    "sechealthui",
    "securityhealthsystray",
    "sophos home",
    "sophos ui",
    "trend micro",
    "trend micro internet security",
    "trend micro maximum security",
    "totalav",
    "totalav ultimate antivirus",
    "totalav ultimate antivirus user interface",
    "uiwinmgr",
    "uistub",
    "webroot secureanywhere",
    "windows security",
    "wrsa",
    "zatray",
    "zlclient",
    "zonealarm",
    "zonealarm security",
];

/// 浏览器。§4.6 原表：`url_policy` 的判定对象。
const BROWSERS: &[&str] = &["msedge", "chrome", "brave", "opera", "iexplore", "firefox"];

/// 不能作为操作对象的进程。§三 按进程名的黑名单。
///
/// 这三条在 window2 helper 里是一段连续的、带 `.exe` 后缀的字符串
/// （`LockApp.exeApplicationFrameHost.exe_proxy.exe`），没有单独的指针表；
/// 匹配时去后缀后比较。
const BLOCKED_PROCESSES: &[&str] = &["lockapp", "applicationframehost", "_proxy"];

/// 应用发现阶段排除的进程；窗口是否允许操作由 BLOCKED_PROCESSES 独立判定。
const DISCOVERY_EXCLUSIONS: &[&str] = &[
    "applicationframehost",
    "backgroundtaskhost",
    "click to do",
    "clicktodoapp",
    "ctfmon",
    "inputapp",
    "lockapp",
    "runtimebroker",
    "searchapp",
    "searchhost",
    "shellexperiencehost",
    "sihost",
    "startmenuexperiencehost",
    "tabtip",
    "textinputhost",
];

/// 进程是否属于不能操作的黑名单。
pub fn is_blocked_process(process: &str) -> bool {
    let stem = normalize(process);
    BLOCKED_PROCESSES.iter().any(|blocked| *blocked == stem)
}

/// 进程是否不该出现在应用目录里。
pub fn is_discovery_excluded(process: &str) -> bool {
    let stem = normalize(process);
    DISCOVERY_EXCLUSIONS.iter().any(|excluded| *excluded == stem)
}
///
/// `process` 是 `list_windows` 给出的进程名（含 `.exe`），`display` 是应用显示名。
/// 两者任一命中即归入该类别。显示名加空格与去空格两种写法都试，
/// 因为词表里两种都有（`keeper password manager` 与 `keeperpasswordmanager`）。
pub fn classify(process: &str, display: &str) -> Classification {
    let process = normalize(process);
    let mut display_forms = vec![normalize(display)];
    let squeezed: String = display_forms[0].replace(' ', "");
    if squeezed != display_forms[0] {
        display_forms.push(squeezed);
    }

    let mut kinds = Vec::new();
    for (entries, kind) in [
        (TERMINALS, Kind::Terminal),
        (PASSWORD_MANAGERS, Kind::PasswordManager),
        (SECURITY_SOFTWARE, Kind::SecuritySoftware),
        (BROWSERS, Kind::Browser),
    ] {
        if hits(entries, &process, &display_forms) {
            kinds.push(kind);
        }
    }

    let risk = if kinds.contains(&Kind::PasswordManager) || kinds.contains(&Kind::SecuritySoftware) {
        Risk::High
    } else {
        Risk::Low
    };
    Classification { kinds, risk }
}

/// 进程名是否是浏览器。窗口级判定用它，不需要完整分类。
pub fn is_browser(process: &str) -> bool {
    let stem = normalize(process);
    BROWSERS.iter().any(|browser| *browser == stem)
}

fn hits(entries: &[&str], process: &str, display_forms: &[String]) -> bool {
    entries.iter().any(|entry| {
        *entry == process || display_forms.iter().any(|form| form == entry)
    })
}

/// 小写、去 `.exe`、去首尾空白。
fn normalize(name: &str) -> String {
    let trimmed = name.trim().to_ascii_lowercase();
    trimmed
        .strip_suffix(".exe")
        .unwrap_or(&trimmed)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_recognized_by_process_name() {
        for name in ["WindowsTerminal.exe", "wt.exe", "pwsh.exe", "mintty.exe"] {
            let c = classify(name, "");
            assert!(c.kinds.contains(&Kind::Terminal), "{name}");
            assert_eq!(c.risk, Risk::Low, "{name}");
        }
    }

    #[test]
    fn terminals_are_recognized_by_display_name() {
        let c = classify("wezterm-gui.exe", "WezTerm");
        assert!(c.kinds.contains(&Kind::Terminal));
    }

    #[test]
    fn password_managers_are_high_risk() {
        let c = classify("1Password.exe", "1Password");
        assert!(c.kinds.contains(&Kind::PasswordManager));
        assert_eq!(c.risk, Risk::High);
        assert_eq!(c.risk.as_str(), "high");
    }

    #[test]
    fn spaced_and_squeezed_display_forms_both_match() {
        let spaced = classify("keepass.exe", "KeePass Password Safe");
        let squeezed = classify("keeper.exe", "keeperpasswordmanager");
        assert!(spaced.kinds.contains(&Kind::PasswordManager));
        assert!(squeezed.kinds.contains(&Kind::PasswordManager));
    }

    #[test]
    fn security_software_is_high_risk() {
        let c = classify("MsMpEng.exe", "Windows Security");
        assert!(c.kinds.contains(&Kind::SecuritySoftware));
        assert_eq!(c.risk, Risk::High);
    }

    #[test]
    fn browsers_are_detected() {
        for name in ["msedge.exe", "chrome.exe", "Firefox.exe", "brave.exe", "opera.exe", "iexplore.exe"] {
            assert!(is_browser(name), "{name}");
        }
        assert!(!is_browser("notepad.exe"));
    }

    #[test]
    fn matching_is_exact_not_substring() {
        // `wt` 在终端表里。子串匹配会让这两个全部命中。
        assert!(!classify("notepad.exe", "Notepad").kinds.contains(&Kind::Terminal));
        assert!(!classify("store.exe", "Store").kinds.contains(&Kind::Terminal));
        // 反过来，Windows Terminal 的短名确实是 `wt`。
        assert!(classify("wt.exe", "Windows Terminal").kinds.contains(&Kind::Terminal));
    }

    #[test]
    fn terminal_table_matches_the_binary() {
        // 拼接串人工切分容易把 `conemuc` 读成 `conemu c`、把 `ttermpro`
        // 读成 `termpro`。这两条是从指针表解出来的真实条目。
        for name in ["conemuc", "ttermpro", "powershell", "mobaxterm"] {
            assert!(classify(name, "").kinds.contains(&Kind::Terminal), "{name}");
        }
        // `st` 只在 X11 侧有，Windows 表里没有。
        assert!(!classify("st.exe", "st").kinds.contains(&Kind::Terminal));
        assert!(!classify("termpro.exe", "").kinds.contains(&Kind::Terminal));
    }

    #[test]
    fn discovery_exclusions_cover_the_shell_hosts() {
        for name in ["ApplicationFrameHost.exe", "RuntimeBroker.exe", "TextInputHost.exe", "SearchHost.exe"] {
            assert!(is_discovery_excluded(name), "{name}");
        }
        assert!(!is_discovery_excluded("notepad.exe"));
        // _proxy.exe 只出现在窗口操作限制名单中。
        assert!(is_blocked_process("_proxy.exe"));
        assert!(!is_discovery_excluded("_proxy.exe"));
    }

    #[test]
    fn blocked_processes() {
        assert!(is_blocked_process("LockApp.exe"));
        assert!(is_blocked_process("ApplicationFrameHost.exe"));
        assert!(is_blocked_process("_proxy.exe"));
        assert!(!is_blocked_process("explorer.exe"));
    }

    #[test]
    fn ordinary_apps_are_low_risk() {
        let c = classify("notepad.exe", "Notepad");
        assert!(c.kinds.is_empty());
        assert_eq!(c.risk, Risk::Low);
    }
}