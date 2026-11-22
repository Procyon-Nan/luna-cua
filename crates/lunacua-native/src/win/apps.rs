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

/// 一个可启动的应用。
#[derive(Debug, Clone)]
pub struct AppEntry {
    /// 启动标识：可执行名、完整路径或 AUMID。
    pub id: String,
    pub display_name: String,
    pub executable: Option<PathBuf>,
    /// 来源。诊断用，也让调用方知道 `id` 该怎么用。
    pub source: AppSource,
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
pub fn list_apps() -> Vec<AppEntry> {
    let usage = crate::win::user_assist::read();
    let mut out = list_shell_apps();
    for entry in list_packages() {
        match out
            .iter_mut()
            .find(|e| e.id.eq_ignore_ascii_case(&entry.id))
        {
            Some(existing) => {
                // shell 的显示名更贴近系统界面（它会做本地化），包仓库的可执行
                // 路径是 shell 给不出的——各取一份。
                if existing.executable.is_none() {
                    existing.executable = entry.executable;
                }
            }
            None => out.push(entry),
        }
    }
    for entry in list_app_paths() {
        match out
            .iter_mut()
            .find(|e| e.id.eq_ignore_ascii_case(&entry.id))
        {
            Some(existing) => {
                if existing.executable.is_none() {
                    existing.executable = entry.executable;
                }
            }
            None => out.push(entry),
        }
    }
    // 执行别名按可执行名匹配：shell 的 AUMID 条目没有可执行路径，
    // 而别名恰好给得出「这个名字在 PATH 上」。
    for entry in list_execution_aliases() {
        match out
            .iter_mut()
            .find(|e| e.id.eq_ignore_ascii_case(&entry.id))
        {
            Some(existing) => {
                if existing.executable.is_none() {
                    existing.executable = entry.executable;
                }
            }
            None => out.push(entry),
        }
    }
    for entry in list_installed_programs() {
        match out
            .iter_mut()
            .find(|e| e.id.eq_ignore_ascii_case(&entry.id))
        {
            Some(existing) => {
                // `App Paths` 与 shell 的条目优先：它们给的是系统认可的启动
                // 标识。`Uninstall` 这里的路径只在别处拿不到时补上。
                if existing.executable.is_none() {
                    existing.executable = entry.executable;
                }
            }
            None => out.push(entry),
        }
    }
    for (name, path) in running_processes() {
        if out.iter().any(|e| e.id.eq_ignore_ascii_case(&name)) {
            continue;
        }
        // 外壳宿主进程不是可启动的应用：把它们列出来只会让模型看到点了
        // 没反应的候选。名单来自 Sky 的 `WindowsDiscoveryExclusionPolicy`。
        if crate::win::classify::is_discovery_excluded(&name) {
            continue;
        }
        // 进程名不是可启动标识（`ShellExecuteW` 找的是 PATH 或 App Paths），
        // 所以用完整路径作为 id。
        out.push(AppEntry {
            id: path.display().to_string(),
            display_name: name,
            executable: Some(path),
            source: AppSource::RunningProcess,
            use_count: 0,
            last_used_unix: None,
        });
    }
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
    out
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

/// 已运行进程的 (进程名, 镜像路径)。
fn running_processes() -> Vec<(String, PathBuf)> {
    let Ok(windows) = crate::win::window::list_windows() else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for window in windows {
        let Ok(path) = crate::win::process::image_path_of_pid(window.id.pid) else {
            continue;
        };
        if seen.insert(window.process_name.to_lowercase()) {
            out.push((window.process_name, PathBuf::from(path)));
        }
    }
    out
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

/// 启动一个应用。
///
/// **打包应用走 `IApplicationActivationManager`，其余交给 shell。** 分流的理由
/// 是失败能被查清：`ActivateApplication` 对未注册的 AUMID 返回
/// `APPMODEL_ERROR_PACKAGE_NOT_FOUND`，而 `ShellExecuteW` 对任何失败都只给一个
/// 小于等于 32 的伪返回值。
///
/// 启动作业的前置校验（身份、策略）在 `launch_verified`。
pub fn launch(app: &str) -> Result<()> {
    if app.trim().is_empty() {
        return Err(Error::InvalidParams {
            detail: "app is required".into(),
        });
    }
    if crate::win::packages::looks_like_aumid(app) {
        crate::win::packages::activate(app)?;
        return Ok(());
    }
    launch_shell(app)
}

/// 交给 shell：可执行名（`notepad.exe`）或完整路径。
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
    /// 完整路径。AUMID 目标取自包清单，其余取自 `App Paths` 或 `PATH`。
    pub executable: Option<PathBuf>,
    /// AUMID。仅打包应用有。
    pub aumid: Option<String>,
    /// 进程名。用于策略匹配与分类。
    pub process: String,
}

/// 解析一个启动标识。
///
/// 三条路径：
///
/// 1. **AUMID**：查包仓库拿 AUMID，包里声明的 `Executable` 就是目标文件。
/// 2. **完整路径**：直接用它，进程名取文件名。
/// 3. **裸可执行名**：查 `App Paths`（那里给的是系统认可的路径），再退回
///    `PATH` 搜索。
pub fn resolve_launch(app: &str) -> Result<LaunchTarget> {
    let id = app.trim();
    if id.is_empty() {
        return Err(Error::InvalidParams {
            detail: "app is required".into(),
        });
    }

    if crate::win::packages::looks_like_aumid(id) {
        let Some(entry) = crate::win::packages::find(id) else {
            return Err(Error::PolicyDenied {
                reason: "app policy requires a registered packaged app".into(),
            });
        };
        let process = entry
            .executable
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| entry.app_id.clone());
        return Ok(LaunchTarget {
            id: id.to_string(),
            display_name: entry.display_name,
            executable: entry.executable,
            aumid: Some(entry.aumid),
            process,
        });
    }

    let path = PathBuf::from(id);
    if path.is_absolute() {
        let process = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or(Error::PolicyDenied {
                reason: "app policy requires an executable launch target".into(),
            })?;
        return Ok(LaunchTarget {
            id: id.to_string(),
            display_name: stem(&process),
            executable: Some(path),
            aumid: None,
            process,
        });
    }

    // 裸名字。`App Paths` 是系统认可的路径来源；它没有时才搜 PATH。
    if let Some(entry) = list_app_paths()
        .into_iter()
        .find(|e| e.id.eq_ignore_ascii_case(id))
    {
        if let Some(executable) = entry.executable {
            let process = executable
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| id.to_string());
            return Ok(LaunchTarget {
                id: id.to_string(),
                display_name: entry.display_name,
                executable: Some(executable),
                aumid: None,
                process,
            });
        }
    }
    if let Some(executable) = search_path(id) {
        return Ok(LaunchTarget {
            id: id.to_string(),
            display_name: stem(id),
            executable: Some(executable),
            aumid: None,
            process: id.to_string(),
        });
    }
    Err(Error::PolicyDenied {
        reason: "app policy requires a resolved executable path".into(),
    })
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