//! 应用目录与启动。
//!
//! 五条来源，与 Sky 的目录结构对应：
//!
//! 1. **`shell:AppsFolder`**。这是 shell 的「所有应用」命名空间，同时覆盖
//!    传统桌面快捷方式与 UWP 包。通过 `IShellFolder` 枚举拿到 `PKEY_ItemNameDisplay`
//!    （显示名）与 `PKEY_AppUserModel_ID`（AUMID）；AUMID 就是启动标识。
//! 2. **`App Paths`**。`HKCU` / `HKLM` 的 `App Paths`——`Win+R` 能直接运行的
//!    东西，带 `FriendlyAppName` 与完整路径。
//! 3. **`Uninstall` 三视图**（`HKCU` / `HKLM` / `HKLM-WOW64`）。安装器登记的
//!    程序，可执行文件取 `DisplayIcon`。这一步补的是「装了但不在
//!    `App Paths`、也不是现成快捷方式」的那一段。
//! 4. **已运行进程**。`list_windows` 已经拿到进程名，补一次镜像路径就有
//!    完整可执行路径。这条用于「这个名字的窗口对应哪个 exe」。外壳宿主进程
//!    （`ApplicationFrameHost`、`RuntimeBroker` 等）在这里被排除。
//! 5. **包仓库**（`win::packages`）。`shell:AppsFolder` 是黑盒：它给 AUMID
//!    与显示名，但对「这个 AUMID 属于哪个包、包在哪个目录、可执行文件是什么」
//!    一个字都不说。启动前的身份校验需要这些，所以另外读一遍注册表与清单。
//!
//! 五处来源按标识去重，后者补充前者的可执行路径。
//!
//! 使用统计来自 `UserAssist`（见 `win::user_assist`）：启动次数与最近使用时
//! 间。它们只用于排序，缺失时应用目录照常返回。

use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_NONE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::error::{Error, Result};
use crate::win::window::{WindowId, WindowInfo};

/// 一个可启动的应用。
#[derive(Debug, Clone)]
pub struct AppEntry {
    /// 启动标识：可执行名、完整路径或 AUMID。
    pub id: String,
    pub display_name: String,
    pub executable: Option<PathBuf>,
    /// 来源。诊断用，也让调用方知道 `id` 该怎么用。
    pub source: AppSource,
    pub window_ids: Vec<WindowId>,
    /// 累计启动次数（来自 `UserAssist`）。0 表示没有记录。
    pub use_count: u32,
    /// 最后一次使用时间，Unix 秒。`None` 表示没有记录。
    pub last_used_unix: Option<i64>,
}

/// 应用标识的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSource {
    /// `shell:AppsFolder` 的 AUMID（UWP 或桌面桥接应用）。
    ShellApp,
    /// 包仓库直读（`AppModel\Repository\Packages`）。
    Package,
    /// `App Paths` 注册表项。
    AppPath,
    /// 已安装程序（三份 `Uninstall` 视图的 `DisplayIcon`）。
    InstalledProgram,
    /// 应用执行别名目录（`%LOCALAPPDATA%\Microsoft\WindowsApps`）。
    ExecutionAlias,
    /// 正在运行的进程。
    RunningProcess,
}

impl AppSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AppSource::ShellApp => "shell",
            AppSource::Package => "package",
            AppSource::AppPath => "app_path",
            AppSource::InstalledProgram => "installed",
            AppSource::ExecutionAlias => "alias",
            AppSource::RunningProcess => "running",
        }
    }
}

/// 完整应用目录：`shell:AppsFolder` + `App Paths` + `Uninstall` + 已运行进程 +
/// 包仓库。
///
/// 去重规则：同一标识（大小写不敏感）只保留第一条；`shell:AppsFolder` 的
/// AUMID 优先，因为它同时是启动标识与显示名来源。`App Paths` 提供的路径会
/// 补进同名的 AUMID 条目（部分桌面桥接应用的 AUMID 与 exe 同名）。
pub fn catalog() -> Result<(Vec<AppEntry>, Vec<WindowInfo>)> {
    let usage = crate::win::user_assist::read();
    let mut out: Vec<AppEntry> = Vec::new();
    // 来源按优先级排列。重复项沿用首个显示名，只补缺失的可执行路径。
    for entry in list_shell_apps().into_iter().chain(list_packages())
        .chain(list_app_paths()).chain(list_execution_aliases()).chain(list_installed_programs())
    {
        match out.iter_mut().find(|e| e.id.eq_ignore_ascii_case(&entry.id)) {
            Some(existing) if existing.executable.is_none() => existing.executable = entry.executable,
            Some(_) => {}
            None => out.push(entry),
        }
    }
    // 首次读取包目录耗时较长。完成后再取窗口，避免返回几秒前的启动状态。
    let windows = crate::win::window::list_windows()?;
    attach_windows(&mut out, &windows);
    // AppsFolder 也枚举帮助文档、网页和文件夹；模型只接收可启动或已有窗口的项目。
    out.retain(|entry| entry.executable.is_some() || !entry.window_ids.is_empty());
    for entry in &mut out {
        let record = usage_record(&usage, entry);
        entry.use_count = record.0;
        entry.last_used_unix = record.1;
    }
    // 常用应用排在前面，其余按显示名。这是「给模型一个合理默认候选」的排序，
    // 不是产品化的推荐列表。
    out.sort_by(|a, b| {
        b.use_count
            .cmp(&a.use_count)
            .then_with(|| {
                b.last_used_unix
                    .unwrap_or(0)
                    .cmp(&a.last_used_unix.unwrap_or(0))
            })
            .then_with(|| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
            })
            .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase()))
    });
    Ok((out, windows))
}

/// 在 `UserAssist` 表里查一个应用。
///
/// 匹配顺序：可执行文件完整路径 → AUMID → `id`。`UserAssist` 的值名是路径
/// 或 AUMID，转小写后与这两者精确比较。
fn usage_record(usage: &crate::win::user_assist::UsageTable, entry: &AppEntry) -> (u32, Option<i64>) {
    let mut keys: Vec<String> = Vec::with_capacity(3);
    if let Some(path) = &entry.executable {
        keys.push(path.display().to_string().to_lowercase());
    }
    keys.push(entry.id.to_lowercase());
    keys.push(entry.display_name.to_lowercase());
    for key in keys {
        if let Some(record) = usage.get(&key) {
            let last = record.last_used.and_then(crate::win::user_assist::filetime_to_unix);
            return (record.count, last);
        }
    }
    (0, None)
}

/// 枚举 `shell:AppsFolder`。
///
/// 这是资源管理器「所有应用」列表的数据源。用 `IShellFolder` 的 `EnumObjects`
/// 拿到 `IEnumIDList`，逐项读两条属性：`PKEY_ItemNameDisplay`（显示名）与
/// `PKEY_AppUserModel_ID`（AUMID）。
///
/// 失败时返回空列表而不是报错：`shell:AppsFolder` 在某些精简系统上不可用，
/// 那不该让整个目录为空——`App Paths` 仍然有效。
pub fn list_shell_apps() -> Vec<AppEntry> {
    crate::win::shell_apps::enumerate().unwrap_or_default()
}

/// 包仓库里的可启动项。
///
/// 这些是**额外**的：shell 枚举漏掉的包应用（例如只在全用户表里注册的）在这里
/// 出现，同时补上 shell 给不出的可执行路径。
pub fn list_packages() -> Vec<AppEntry> {
    crate::win::packages::catalog()
        .into_iter()
        .map(|entry| AppEntry {
            id: entry.aumid,
            display_name: entry.display_name,
            executable: entry.executable,
            source: AppSource::Package,
            window_ids: Vec::new(),
            use_count: 0,
            last_used_unix: None,
        })
        .collect()
}

/// 应用执行别名目录里的可执行文件。
///
/// `%LOCALAPPDATA%\Microsoft\WindowsApps` 是 Windows 为打包应用生成的小型
/// 重执行桩：`wt.exe`、`mspaint.exe`、`notepad.exe`、`winget.exe` 都在这里，
/// 而不在 `App Paths` 里。它们在 PATH 上，所以 `ShellExecuteW` 直接接受文件名，
/// 但「目录里有没有这个名字」这一事实别处拿不到——没有这一步，模型就搜不到
/// `wt`。
///
/// 目录项是重执行桩，不是真实镜像；`id` 用可执行名（PATH 可解析），
/// `executable` 记这个桩本身，好让启动前的身份校验有东西可查。
pub fn list_execution_aliases() -> Vec<AppEntry> {
    let Some(dir) = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("Microsoft").join("WindowsApps"))
    else {
        return Vec::new();
    };
    let Ok(listing) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<AppEntry> = listing
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().ok().is_some_and(|t| t.is_file()))
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .map(|entry| {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            AppEntry {
                display_name: unalias(&name),
                id: name,
                executable: Some(path),
                source: AppSource::ExecutionAlias,
                window_ids: Vec::new(),
                use_count: 0,
                last_used_unix: None,
            }
        })
        .collect();
    out.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    out
}

/// `mspaint.exe` → `mspaint`。别名本身没有显示名，用去掉后缀的名字；
/// 应用目录里同名的 shell 条目优先，所以这里只影响 shell 覆盖不到的那部分。
fn unalias(name: &str) -> String {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name)
        .to_string()
}

/// 窗口归属优先采用系统登记的 AUMID；没有 AUMID 时，仅匹配完整路径。
/// 同一程序的不同启动器可共享 exe，不把窗口同时分给这些启动器。
fn window_owner(apps: &[AppEntry], aumid: Option<&str>, executable: Option<&str>) -> Option<usize> {
    if let Some(id) = aumid {
        if let Some(index) = apps.iter().position(|app| app.id.eq_ignore_ascii_case(id)) {
            return Some(index);
        }
    }
    let path = executable?;
    let matching = |entry: &AppEntry| entry.executable.as_deref()
        .is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(path));
    let by_path_id = || apps.iter().position(|app| app.id.eq_ignore_ascii_case(path));
    // 有明确注册身份的窗口不能归到另一个同路径的启动器。
    if aumid.is_some() { return by_path_id(); }
    let mut shells = apps.iter().enumerate().filter(|(_, app)| app.source == AppSource::ShellApp && matching(app));
    if let Some((first, _)) = shells.next() {
        if shells.next().is_none() { return Some(first); }
    }
    if let Some(index) = by_path_id() {
        return Some(index);
    }
    let mut others = apps.iter().enumerate().filter(|(_, app)| matching(app));
    let (first, _) = others.next()?;
    others.next().is_none().then_some(first)
}

fn attach_windows(apps: &mut Vec<AppEntry>, windows: &[WindowInfo]) {
    let mut identities = std::collections::HashMap::new();
    for window in windows {
        let (aumid, image) = identities.entry(window.id.pid).or_insert_with(|| (
            crate::win::packages::aumid_of_pid(window.id.pid),
            crate::win::process::image_path_of_pid(window.id.pid).ok(),
        ));
        let owner = window_owner(apps, aumid.as_deref(), image.as_deref());
        if let Some(owner) = owner {
            apps[owner].window_ids.push(window.id);
        } else if let Some(path) = image.as_ref() {
            if crate::win::classify::is_discovery_excluded(&window.process_name) { continue; }
            apps.push(AppEntry {
                id: path.clone(),
                display_name: window.process_name.clone(),
                executable: Some(path.into()),
                source: AppSource::RunningProcess,
                window_ids: vec![window.id],
                use_count: 0,
                last_used_unix: None,
            });
        }
    }
}

/// 已注册的应用标识，来自 `App Paths`。
///
/// 结果按标识排序，保证同样的环境给出同样的顺序——模型跨回合引用同一个应用时
/// 不会看到位置漂移。
pub fn list_app_paths() -> Vec<AppEntry> {
    let mut out = Vec::new();
    for (root, view) in [
        (HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths"),
        (HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths"),
        (HKEY_LOCAL_MACHINE, "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths"),
    ] {
        collect_app_paths(root, view, &mut out);
    }
    out.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    out.dedup_by(|a, b| a.id.eq_ignore_ascii_case(&b.id));
    out
}

fn collect_app_paths(root: HKEY, path: &str, out: &mut Vec<AppEntry>) {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 键句柄在函数返回前关闭；缓冲区长度与传入的容量一致。
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            root,
            PCWSTR(wide.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return;
        }

        let mut index = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            if RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            ) != ERROR_SUCCESS
            {
                break;
            }
            index += 1;
            let id = String::from_utf16_lossy(&name[..name_len as usize]);

            let sub: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            let mut subkey = HKEY::default();
            if RegOpenKeyExW(key, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut subkey)
                != ERROR_SUCCESS
            {
                continue;
            }
            // `App Paths\<id>` 的可执行路径是键的**默认值**，名字是空串，
            // 不是字面上的 "Default"——后者是一个叫 `Default` 的普通值。
            let executable = read_string_value(subkey, "");
            let _ = RegCloseKey(subkey);
            let Some(executable) = executable else {
                continue;
            };
            let display_name = read_string_value_display(key, &id).unwrap_or_else(|| id.clone());
            out.push(AppEntry {
                id,
                display_name,
                executable: Some(PathBuf::from(unquote(&executable))),
                source: AppSource::AppPath,
                window_ids: Vec::new(),
                use_count: 0,
                last_used_unix: None,
            });
        }
        let _ = RegCloseKey(key);
    }
}

/// 已安装程序的可执行路径，来自三份 `Uninstall` 视图。
///
/// 这是**只读的一个补充源**：它给出的路径是安装器登记的，比 `App Paths`
/// 覆盖得更广（大量程序只在「应用和功能」里出现，不在 `App Paths` 里）。
///
/// 可执行文件取自 `DisplayIcon`——没有 `InstallLocation` 时它是安装器唯一
/// 保证可用的路径字段。`DisplayIcon` 常见三种形态，都要处理：
/// - `"C:\Program Files\App\app.exe",0`
/// - `C:\Program Files\App\app.exe`
/// - `C:\Windows\Installer\{GUID}\app.ico`（图标资源，不是可执行文件，跳过）
pub fn list_installed_programs() -> Vec<AppEntry> {
    let mut out = Vec::new();
    for (root, view) in [
        (HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (HKEY_LOCAL_MACHINE, "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    ] {
        collect_installed_programs(root, view, &mut out);
    }
    out.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    out.dedup_by(|a, b| a.id.eq_ignore_ascii_case(&b.id));
    out
}

fn collect_installed_programs(root: HKEY, path: &str, out: &mut Vec<AppEntry>) {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 键句柄在函数返回前关闭；缓冲区长度与传入的容量一致。
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            if RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            ) != ERROR_SUCCESS
            {
                break;
            }
            index += 1;
            let sub_name = String::from_utf16_lossy(&name[..name_len as usize]);
            let sub: Vec<u16> = sub_name.encode_utf16().chain(std::iter::once(0)).collect();
            let mut subkey = HKEY::default();
            if RegOpenKeyExW(key, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut subkey)
                != ERROR_SUCCESS
            {
                continue;
            }
            let icon = read_string_value(subkey, "DisplayIcon");
            let display = read_string_value(subkey, "DisplayName");
            let uninstall = read_string_value(subkey, "UninstallString");
            let _ = RegCloseKey(subkey);

            let Some(executable) = icon.as_deref().and_then(executable_from_display_icon) else {
                continue;
            };
            // `DisplayIcon` 指向卸载器本身时，这条登记描述的是「卸载这个程序」，
            // 不是「启动这个程序」。判定不靠文件名：直接把 `UninstallString`
            // 里的可执行文件和它比，相同就是卸载器。
            if uninstall
                .as_deref()
                .and_then(executable_from_command)
                .is_some_and(|target| target.to_string_lossy().eq_ignore_ascii_case(&executable.to_string_lossy()))
            {
                continue;
            }
            let display_name = display.unwrap_or_else(|| {
                executable
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            if display_name.trim().is_empty() {
                continue;
            }
            out.push(AppEntry {
                id: executable.display().to_string(),
                display_name,
                executable: Some(executable),
                source: AppSource::InstalledProgram,
                window_ids: Vec::new(),
                use_count: 0,
                last_used_unix: None,
            });
        }
        let _ = RegCloseKey(key);
    }
}

/// 从 `DisplayIcon` 里取出可执行文件路径。
///
/// 去引号、去 `,<index>` 后缀、展开环境变量，最后要求扩展名是 `.exe`——
/// 图标资源（`.ico`）与安装器缓存的图标不是可启动的东西。
fn executable_from_display_icon(raw: &str) -> Option<PathBuf> {
    let without_index = match raw.rfind(',') {
        // `",0"` 这种只有数字的尾部是图标序号；路径里也可能有逗号，所以只在
        // 尾段全是数字时才切。
        Some(comma) if raw[comma + 1..].trim().parse::<u32>().is_ok() => &raw[..comma],
        _ => raw,
    };
    let path = PathBuf::from(unquote(&expand_env(without_index)));
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        Some(path)
    } else {
        None
    }
}

/// 从 `UninstallString` 里取出可执行文件路径。
///
/// 常见形态三种：
/// - `"C:\App\uninst.exe" /S`——带引号，取到第二个引号为止。
/// - `C:\Program Files\App\uninst.exe`——**不带引号且路径含空格**。按空格切会
///   把 `C:\Program` 当成路径，所以从长到短试：第一个「绝对路径且以 .exe
///   结尾」的前缀就是它。
/// - `MsiExec.exe /X{GUID}`——可执行名而不是完整路径，返回 `None`：它无法与
///   `DisplayIcon` 的绝对路径比较。
fn executable_from_command(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let program = rest.split('"').next()?;
        let path = PathBuf::from(expand_env(program));
        return path.is_absolute().then_some(path);
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    for take in (1..=tokens.len()).rev() {
        let candidate = PathBuf::from(expand_env(&tokens[..take].join(" ")));
        if candidate.is_absolute()
            && candidate
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Some(candidate);
        }
    }
    None
}

/// 读 `App Paths\<id>` 的 `Default` 值。Sky 的目录结构里显示名单独存，
/// `App Paths` 没有这个字段，退回用 id。
unsafe fn read_string_value_display(key: HKEY, id: &str) -> Option<String> {
    let sub: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    let mut subkey = HKEY::default();
    if RegOpenKeyExW(key, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut subkey) != ERROR_SUCCESS {
        return None;
    }
    let name = read_string_value(subkey, "FriendlyAppName");
    let _ = RegCloseKey(subkey);
    name
}

unsafe fn read_string_value(key: HKEY, name: &str) -> Option<String> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut kind = REG_VALUE_TYPE(REG_NONE.0);
    let mut size = 0u32;
    if RegQueryValueExW(
        key,
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut kind),
        None,
        Some(&mut size),
    ) != ERROR_SUCCESS
        || size == 0
    {
        return None;
    }
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    if RegQueryValueExW(
        key,
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut kind),
        Some(buffer.as_mut_ptr()),
        Some(&mut size),
    ) != ERROR_SUCCESS
    {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    if units.is_empty() {
        return None;
    }
    let text = String::from_utf16_lossy(&units);
    // REG_EXPAND_SZ 可能含 %ProgramFiles% 一类占位符。
    Some(expand_env(&text))
}

/// 打开已解析的 AppsFolder 项或可执行文件。
fn launch_shell(app: &str) -> Result<()> {
    let wide: Vec<u16> = app.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 两个字符串都以 NUL 结尾，生命周期覆盖调用期。
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW 返回 >32 表示成功。
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(Error::Win32 {
            call: "ShellExecuteW",
            code: result.0 as usize as u32,
        })
    }
}

/// 去掉注册表里偶尔包裹整条路径的引号。
fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(trimmed)
        .to_string()
}

fn expand_env(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open + 1..].find('%') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let var = &rest[open + 1..open + 1 + close];
        match std::env::var(var) {
            Ok(value) => out.push_str(&value),
            Err(_) => {
                out.push('%');
                out.push_str(var);
                out.push('%');
            }
        }
        rest = &rest[open + 1 + close + 1..];
    }
    out.push_str(rest);
    out
}

/// 按标识查找应用。先查 `App Paths`（那里有确定的路径），再查包仓库。
pub fn resolve(app: &str) -> Option<AppEntry> {
    list_app_paths()
        .into_iter()
        .find(|e| e.id.eq_ignore_ascii_case(app))
        .or_else(|| list_packages().into_iter().find(|e| e.id.eq_ignore_ascii_case(app)))
}

/// 启动的目标，带着策略判定与身份校验需要的信息。
#[derive(Debug, Clone)]
pub struct LaunchTarget {
    /// 传进来的原样标识。
    pub id: String,
    pub display_name: String,
    /// 身份校验和应用策略使用的可执行文件。
    pub executable: PathBuf,
    /// 打包应用或 AppsFolder 快捷方式登记的 ID。
    pub aumid: Option<String>,
    /// 进程名。用于策略匹配与分类。
    pub process: String,
}

impl LaunchTarget {
    fn new(
        id: &str,
        display_name: String,
        path: Option<PathBuf>,
        aumid: Option<String>,
    ) -> Result<Self> {
        let executable = path
            .filter(|p| p.is_absolute() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
            .ok_or_else(|| Error::PolicyDenied {
                reason: "app policy requires a resolved executable path".into(),
            })?;
        let process = executable.file_name().expect("path has an exe extension").to_string_lossy().into_owned();
        Ok(Self { id: id.to_owned(), display_name, executable, aumid, process })
    }

    pub fn launch(&self) -> Result<()> {
        match self.aumid.as_deref() {
            Some(id) if crate::win::packages::looks_like_aumid(id) => {
                crate::win::packages::activate(id)?;
                Ok(())
            }
            // 通过注册项启动，保留快捷方式自带的参数与工作目录。
            Some(id) => launch_shell(&format!(r"shell:AppsFolder\{id}")),
            // 授权和派发使用同一个文件，不让 shell 按裸名字再次搜索。
            None => launch_shell(&self.executable.to_string_lossy()),
        }
    }
}

/// 打包应用从包清单解析；传统应用支持完整路径、AppsFolder ID 和可执行名。
pub fn resolve_launch(app: &str) -> Result<LaunchTarget> {
    let id = app.trim();
    if id.is_empty() {
        return Err(Error::InvalidParams {
            detail: "app is required".into(),
        });
    }

    let path = PathBuf::from(id);
    if path.is_absolute() {
        return LaunchTarget::new(id, stem(id), Some(path), None);
    }

    if crate::win::packages::looks_like_aumid(id) {
        let Some(entry) = crate::win::packages::find(id) else {
            return Err(Error::PolicyDenied {
                reason: "app policy requires a registered packaged app".into(),
            });
        };
        return LaunchTarget::new(id, entry.display_name, entry.executable, Some(entry.aumid));
    }

    if let Some(entry) = list_shell_apps()
        .into_iter()
        .find(|e| e.executable.is_some() && e.id.eq_ignore_ascii_case(id))
    {
        return LaunchTarget::new(id, entry.display_name, entry.executable, Some(entry.id));
    }

    // 裸名字。`App Paths` 是系统认可的路径来源；它没有时才搜 PATH。
    if let Some(entry) = list_app_paths()
        .into_iter()
        .find(|e| e.id.eq_ignore_ascii_case(id))
    {
        return LaunchTarget::new(id, entry.display_name, entry.executable, None);
    }
    LaunchTarget::new(id, stem(id), search_path(id), None)
}

/// 在 `PATH` 里找一个可执行文件。
fn search_path(name: &str) -> Option<PathBuf> {
    let has_extension = Path::new(name).extension().is_some();
    let candidates: Vec<String> = if has_extension {
        vec![name.to_string()]
    } else {
        vec![format!("{name}.exe"), name.to_string()]
    };
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn stem(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_do_not_cross_app_identities_or_ambiguous_shortcuts() {
        let path = r"C:\Apps\Browser.exe";
        let entry = |id: &str, executable: &str| AppEntry {
            id: id.into(), display_name: id.into(), executable: Some(executable.into()),
            source: AppSource::ShellApp, window_ids: Vec::new(), use_count: 0, last_used_unix: None,
        };
        let mut apps = vec![entry("WorkProfile", path)];
        assert_eq!(window_owner(&apps, None, Some(path)), Some(0));
        assert_eq!(window_owner(&apps, None, Some(r"D:\Other\Browser.exe")), None);
        apps.push(entry("HomeProfile", path));
        assert_eq!(window_owner(&apps, Some("HomeProfile"), Some(path)), Some(1));
        assert_eq!(window_owner(&apps, None, Some(path)), None);
        assert_eq!(window_owner(&apps, Some("UnregisteredProfile"), Some(path)), None);
        apps.push(entry(path, path));
        assert_eq!(window_owner(&apps, None, Some(path)), Some(2));
    }

    #[test]
    fn registered_id_and_executable_keep_their_distinct_policy_identities() {
        let path = PathBuf::from(r"C:\Apps\Code.exe");
        let id = "Microsoft.VisualStudioCode";
        let target = LaunchTarget::new(id, "Code".into(), Some(path.clone()), Some(id.into())).unwrap();
        assert_eq!(target.executable, path);
        assert_eq!(target.process, "Code.exe");
        assert_eq!(target.aumid.as_deref(), Some(id));
        let marked_path = r"C:\Apps_private\Code!\Code.exe";
        let direct = resolve_launch(marked_path).unwrap();
        assert_eq!(direct.executable, Path::new(marked_path));
        assert_eq!(direct.aumid, None);
        for doc in [r"C:\Apps\Help.chm", r"Apps\Code.exe"] {
            assert!(LaunchTarget::new(id, "Code".into(), Some(doc.into()), None).is_err());
        }
    }

    #[test]
    fn quoted_paths_are_unwrapped() {
        assert_eq!(unquote("\"C:\\x y\\a.exe\""), "C:\\x y\\a.exe");
        assert_eq!(unquote(" C:\\a.exe "), "C:\\a.exe");
    }

    #[test]
    fn env_expansion_keeps_unknown_vars() {
        assert_eq!(expand_env("%LUNA_NONEXISTENT_VAR%\\x"), "%LUNA_NONEXISTENT_VAR%\\x");
    }

    #[test]
    fn env_expansion_replaces_known_vars() {
        std::env::set_var("LUNA_TEST_VAR", "abc");
        assert_eq!(expand_env("%LUNA_TEST_VAR%\\x"), "abc\\x");
        std::env::remove_var("LUNA_TEST_VAR");
    }
}
