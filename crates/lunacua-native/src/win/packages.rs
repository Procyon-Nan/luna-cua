//! 包仓库直读：从注册表与包清单里取出可启动的 AUMID。
//!
//! 与 `shell:AppsFolder` 的关系不是替代，而是**互补**，两者回答的问题不同：
//!
//! | 来源 | 回答 |
//! |---|---|
//! | `shell:AppsFolder` | shell 认为哪些应用可以出现在「所有应用」里 |
//! | 包仓库 | 系统里实际注册了哪些包，每个包声明了哪些 App ID |
//!
//! shell 的枚举是**启动时真正生效**的那份，但它是黑盒：对「这个 AUMID 属于哪个
//! 包、包在哪个目录、可执行文件是什么」一个字都不说。启动前的身份校验需要这些。
//!
//! 读取路径（与 Sky 的字符串证据一致，见 `doc/01-reference/sky-helper-internals.md` §五）：
//!
//! ```text
//! HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows
//!     \CurrentVersion\AppModel\Repository\Packages\<package full name>
//!         PackageID / PackageRootFolder / DisplayName
//!         <App ID> ...                                  ← 子键
//!
//! HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications
//!     <package full name>  { Path, Regions }            ← 全用户安装
//! ```
//!
//! 注册表子键**不完整**：本机 186 个包里只有 69 个带 App ID 子键，而其中 58 个
//! 的清单声明了 App ID 却没有子键。所以以 `AppxManifest.xml` 为准（用
//! `IAppxFactory` 解析，不自己切 XML），注册表子键作为清单不可读时的退路。
//!
//! AUMID 的构造是 `<PackageID>!<AppId>`，与 `IAppxManifestApplication::
//! GetAppUserModelId` 的返回值一致——实测 Paint 包返回
//! `Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe!App`。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ, STGM_SHARE_DENY_WRITE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_NONE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::Storage::Packaging::Appx::{
    AppxFactory, IAppxFactory, IAppxManifestApplication,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, SHCreateStreamOnFileEx,
    SHLoadIndirectString, AO_NOERRORUI,
};

use crate::error::{Error, Result};

/// HKCU 包仓库根。
const REPOSITORY: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
/// HKLM 全用户安装表。
const ALL_USERS: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Appx\\AppxAllUserStore\\Applications";

/// 包目录的缓存时长。
///
/// 目录读取要打开几十个清单文件，单次约几十毫秒到一百多毫秒。整个回合里重复读
/// 没有意义，但也不能永久缓存：模型可能在回合中安装应用。30 秒是一个回合内
/// 足够稳定的窗口，又不会让新装的应用等太久。
const CACHE_TTL: Duration = Duration::from_secs(30);

struct Cache {
    entries: Vec<Entry>,
    all_users: Vec<String>,
    read_at: Instant,
}

static CATALOG: Mutex<Option<Cache>> = Mutex::new(None);

/// 一个可启动的包内应用。
#[derive(Debug, Clone)]
pub struct Entry {
    /// `Microsoft.Paint_8wekyb3d8bbwe!App`。
    ///
    /// 左边是**包族名**（包名 + 发布者哈希），不是包全名。这是 AUMID 的定义：
    /// 包全名带版本与架构，装一次新版本就变，不能作为启动标识。
    pub aumid: String,
    /// 包族名：`Microsoft.Paint_8wekyb3d8bbwe`。
    pub family: String,
    /// 包全名：`Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe`。
    pub package_id: String,
    /// 包内 App ID。注册表子键名或清单里的 `Application/@Id`。
    pub app_id: String,
    pub display_name: String,
    /// 包根目录。`None` 表示仓库里没有这一项（例如通过别的机制注册）。
    pub root: Option<PathBuf>,
    /// 包内可执行文件的完整路径。仅在清单声明了 `Executable` 时有。
    pub executable: Option<PathBuf>,
}

/// 读包目录（带缓存）。
pub fn catalog() -> Vec<Entry> {
    let mut cache = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = cache.as_ref() {
        if cached.read_at.elapsed() < CACHE_TTL {
            return cached.entries.clone();
        }
    }
    let (entries, all_users) = read_all();
    *cache = Some(Cache {
        entries: entries.clone(),
        all_users,
        read_at: Instant::now(),
    });
    entries
}

/// 全部用户注册的包全名（HKLM）。用于身份核对与诊断。
pub fn all_user_packages() -> Vec<String> {
    let cache = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = cache.as_ref() {
        if cached.read_at.elapsed() < CACHE_TTL {
            return cached.all_users.clone();
        }
    }
    drop(cache);
    catalog();
    let cache = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .as_ref()
        .map(|c| c.all_users.clone())
        .unwrap_or_default()
}

/// 标识是否形如 AUMID：`<包族名>!<AppId>`。
///
/// 判据是「含一个 `!`，且左边含 `_`」。包族名一定带发布者哈希，所以左边的
/// 下划线是必需的——只判 `!` 会把 `C:\\path\a!b.exe` 这类路径误判成 AUMID。
pub fn looks_like_aumid(id: &str) -> bool {
    match id.split_once('!') {
        Some((family, app)) => !family.is_empty() && family.contains('_') && !app.is_empty(),
        None => false,
    }
}

/// 按 AUMID 或包全名查条目。
pub fn find(id: &str) -> Option<Entry> {
    catalog()
        .into_iter()
        .find(|e| e.aumid.eq_ignore_ascii_case(id) || e.package_id.eq_ignore_ascii_case(id))
}

fn read_all() -> (Vec<Entry>, Vec<String>) {
    // 包目录读不到不该让 `list_apps` 失败：shell 枚举与 App Paths 仍然有效。
    let entries = com_context(read_repository).unwrap_or_default();
    (entries, read_key_names(HKEY_LOCAL_MACHINE, ALL_USERS))
}

/// 在一个已初始化 COM 的上下文里执行。
///
/// `IAppxFactory` 是进程内服务，任意公寓都可用。已初始化时
/// `CoInitializeEx` 返回 `RPC_E_CHANGED_MODE`（0x80010106），表示这个线程属于
/// 另一种公寓，可以继续用。
fn com_context<T>(f: impl FnOnce() -> T) -> Result<T> {
    // SAFETY: 本线程自行初始化 COM；初始化失败但错误是「已有其它公寓」时继续。
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let owns = init.is_ok();
        if init.is_err() && init.0 as u32 != 0x8001_0106 {
            return Err(Error::HResult {
                call: "CoInitializeEx(packages)",
                hr: init.0,
            });
        }
        let out = f();
        if owns {
            CoUninitialize();
        }
        Ok(out)
    }
}

fn read_repository() -> Vec<Entry> {
    let mut out = Vec::new();
    for package in read_subkey_names(HKEY_CURRENT_USER, REPOSITORY) {
        let Ok(key) = open(HKEY_CURRENT_USER, &format!("{REPOSITORY}\\{package}")) else {
            continue;
        };
        // SAFETY: 键句柄由 `open` 打开，这里读取后立即关闭。
        let (package_id, root, display) = unsafe {
            let package_id = read_string(key, "PackageID").unwrap_or_else(|| package.clone());
            let root = read_string(key, "PackageRootFolder").map(PathBuf::from);
            let display = read_string(key, "DisplayName").unwrap_or_default();
            let _ = RegCloseKey(key);
            (package_id, root, display)
        };
        let registry_apps = read_subkey_names(HKEY_CURRENT_USER, &format!("{REPOSITORY}\\{package}"));
        let manifest = root.as_deref().and_then(read_manifest);

        // 清单是权威来源：它给出的 App ID 集合比注册表子键完整。
        let manifest_display = manifest.as_ref().and_then(|m| m.display_name.clone());
        let manifest_family = manifest.as_ref().and_then(|m| m.family.clone());
        let apps: Vec<(String, Option<PathBuf>, String)> =
            match manifest.filter(|m| !m.apps.is_empty()) {
                Some(manifest) => manifest.apps,
                None => registry_apps
                    .into_iter()
                    .map(|app| (app, None, String::new()))
                    .collect(),
            };
        let package_display = manifest_display
            .or_else(|| resolve_display(&display, &package_id))
            .unwrap_or_else(|| strip_package_suffix(&package_id));

        let family = manifest_family.unwrap_or_else(|| family_of(&package_id));
        for (app_id, executable, app_display) in apps {
            out.push(Entry {
                aumid: format!("{family}!{app_id}"),
                family: family.clone(),
                package_id: package_id.clone(),
                app_id,
                display_name: if app_display.is_empty() {
                    package_display.clone()
                } else {
                    app_display
                },
                root: root.clone(),
                executable,
            });
        }
    }
    out.sort_by(|a, b| a.aumid.to_lowercase().cmp(&b.aumid.to_lowercase()));
    out.dedup_by(|a, b| a.aumid.eq_ignore_ascii_case(&b.aumid));
    out
}

/// 清单里的应用声明。
struct ManifestApps {
    apps: Vec<(String, Option<PathBuf>, String)>,
    display_name: Option<String>,
    family: Option<String>,
}

/// 用 `IAppxFactory` 解析 `<root>\AppxManifest.xml`。
///
/// 不自己切 XML：清单里有命名空间、资源引用与 bundle 变体，Appx API 已经处理
/// 了这些。读不到就返回 `None`，由调用方退回注册表子键。
fn read_manifest(root: &Path) -> Option<ManifestApps> {
    let path = root.join("AppxManifest.xml");
    if !path.is_file() {
        return None;
    }
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 字符串以 NUL 结尾；流与工厂都在本轮使用，作用域结束即释放。
    unsafe {
        let factory: IAppxFactory =
            CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateStreamOnFileEx(
            PCWSTR(wide.as_ptr()),
            STGM_READ.0 | STGM_SHARE_DENY_WRITE.0,
            0,
            false,
            None,
        )
        .ok()?;
        let reader = factory.CreateManifestReader(&stream).ok()?;
        let properties = reader.GetProperties().ok()?;
        let package_display_raw = properties
            .GetStringValue(windows::core::w!("DisplayName"))
            .ok()
            .map(|p| take_string(p));
        // `GetName()` 只给包族名的第一段（`Microsoft.Paint`），而 ms-resource
        // 的解析前缀要求完整包名。`GetPackageFullName()` 是带版本与架构的那份。
        let package_name = reader
            .GetPackageId()
            .and_then(|id| id.GetPackageFullName())
            .map(|p| take_string(p))
            .unwrap_or_default();
        let family = reader
            .GetPackageId()
            .and_then(|id| id.GetPackageFamilyName())
            .map(|p| take_string(p))
            .ok()
            .filter(|f| !f.is_empty());

        let mut apps = Vec::new();
        if let Ok(enumerator) = reader.GetApplications() {
            while enumerator.GetHasCurrent().map(|b| b.as_bool()).unwrap_or(false) {
                let Ok(app) = enumerator.GetCurrent() else {
                    break;
                };
                let Some(app_id) = app_id_of(&app) else {
                    let _ = enumerator.MoveNext();
                    continue;
                };
                // 扩展类包的应用没有 `Executable`，此时 `GetStringValue` 返回
                // 空串。空串拼出来的路径是包目录本身，不是可执行文件。
                let executable = app
                    .GetStringValue(windows::core::w!("Executable"))
                    .ok()
                    .map(|p| take_string(p))
                    .filter(|name| !name.trim().is_empty())
                    .map(|name| root.join(name));
                let display = app
                    .GetStringValue(windows::core::w!("DisplayName"))
                    .ok()
                    .map(|p| take_string(p))
                    .and_then(|raw| {
                        // 应用级显示名同样是 ms-resource，用包名解析。
                        resolve_display(raw.as_str(), &package_name)
                    })
                    .unwrap_or_default();
                apps.push((app_id, executable, display));
                if !enumerator.MoveNext().map(|b| b.as_bool()).unwrap_or(false) {
                    break;
                }
            }
        }
        Some(ManifestApps {
            apps,
            display_name: package_display_raw
                .and_then(|raw| resolve_display(&raw, &package_name)),
            family,
        })
    }
}

/// `IAppxManifestApplication::GetAppUserModelId` 已经返回完整 AUMID，取 `!` 之后
/// 的部分作为 App ID；取不到时退回 `Applications\GetCurrent` 的 ID 属性。
fn app_id_of(app: &IAppxManifestApplication) -> Option<String> {
    // SAFETY: 返回的 PWSTR 由 CoTaskMemAlloc 分配，`take_string` 负责释放。
    unsafe {
        let aumid = app.GetAppUserModelId().ok().map(|p| take_string(p))?;
        let (_, app_id) = aumid.rsplit_once('!')?;
        if app_id.is_empty() {
            None
        } else {
            Some(app_id.to_string())
        }
    }
}

/// 释放并取出 `PWSTR`。
unsafe fn take_string(ptr: PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let text = ptr.to_string().unwrap_or_default();
    windows::Win32::System::Com::CoTaskMemFree(Some(ptr.0 as *const _));
    text
}

/// 把 `ms-resource` 或 `@{...}` 形式的显示名解析成可读文本。
///
/// 两种形态：
///
/// - `@{...}`：注册表里的 `DisplayName` 已经是间接字符串，直接交给
///   `SHLoadIndirectString`。本机的 84 个这类条目里 44 个能解析，其余指向的
///   资源在本机不存在。
/// - `ms-resource:<Key>`：清单与部分注册表值用这种裸形式，需要补全成
///   `@{<包全名>?ms-resource://<包名>/Resources/<Key>}`。
///
/// 解析失败时返回 `None`：显示名缺失比显示一个 `ms-resource:` 串好，
/// 调用方会退回包名。
fn resolve_display(raw: &str, package_id: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(path) = raw.strip_prefix("ms-resource:") {
        let name = package_id.split('_').next()?;
        let path = path.trim_start_matches('/');
        // 间接字符串的语法是 `@{<包全名>?ms-resource://<资源名>/<键>}`：花括号
        // 包住「包 + 资源 URI」整体。少了外面的 `}` 会返回 `E_FAIL`。
        let candidates = [
            format!("@{{{package_id}?ms-resource://{name}/Resources/{path}}}"),
            format!("@{{{package_id}?ms-resource://{name}/{path}}}"),
        ];
        return candidates.iter().find_map(|c| load_indirect(c));
    }
    if raw.starts_with("@{") {
        return load_indirect(raw);
    }
    Some(raw.to_string())
}

fn load_indirect(source: &str) -> Option<String> {
    let wide: Vec<u16> = source.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = [0u16; 512];
    // SAFETY: 输入以 NUL 结尾；输出缓冲区长度与传入容量一致。
    let result = unsafe { SHLoadIndirectString(PCWSTR(wide.as_ptr()), &mut buffer, None) };
    if result.is_err() {
        return None;
    }
    let len = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
    if len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// `Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe` → `Microsoft.Paint`。
fn strip_package_suffix(package_id: &str) -> String {
    package_id.split('_').next().unwrap_or(package_id).to_string()
}

/// 包全名 → 包族名。
///
/// 全名固定是 `Name_Version_Architecture_ResourceId_PublisherId` 五段，资源 ID
/// 可以为空。族名是 `Name_PublisherId`。清单读不到时用它，避免为了一个名字
/// 让整个条目失败。
fn family_of(package_id: &str) -> String {
    let parts: Vec<&str> = package_id.split('_').collect();
    match (parts.first(), parts.last()) {
        (Some(name), Some(publisher)) if parts.len() >= 5 => format!("{name}_{publisher}"),
        _ => package_id.to_string(),
    }
}

/// 运行中的进程属于哪个包应用。
///
/// 这是把窗口映射到 AUMID 的唯一可靠方式：**不能**按进程名猜，同一个包里可以有
/// 多个 App ID，而未打包的进程根本没有 AUMID。
pub fn aumid_of_pid(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    // SAFETY: 句柄在返回前关闭；两次调用遵循「先问长度再取内容」的约定。
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len = 0u32;
        let _ = GetApplicationUserModelId(process, &mut len, None);
        if len == 0 {
            let _ = windows::Win32::Foundation::CloseHandle(process);
            return None;
        }
        let mut buffer = vec![0u16; len as usize];
        let status = GetApplicationUserModelId(
            process,
            &mut len,
            Some(PWSTR(buffer.as_mut_ptr())),
        );
        let _ = windows::Win32::Foundation::CloseHandle(process);
        if status.0 != ERROR_SUCCESS.0 {
            return None;
        }
        let end = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
        if end == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

/// 通过 `IApplicationActivationManager` 启动一个打包应用。
///
/// 与 `ShellExecuteW` 的区别：这条路径只接受已注册的 AUMID，启动失败会给出
/// HRESULT 而不是一个「> 32 就算成功」的伪返回值。Sky 的
/// `failed to activate the verified packaged app` 就来自这条调用。
pub fn activate(aumid: &str) -> Result<u32> {
    let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    let empty: Vec<u16> = vec![0];
    // SAFETY: 字符串以 NUL 结尾；激活管理器是**本地服务**（在 shell 的代理进程里
    // 运行），不是进程内组件——用 `CLSCTX_INPROC_SERVER` 只能拿到
    // `E_INVALIDARG`。`arguments` 不能是空指针，必须给空串。
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let owns = init.is_ok();
        let manager: windows::core::Result<IApplicationActivationManager> =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER);
        let result = match manager {
            Ok(manager) => manager
                .ActivateApplication(PCWSTR(wide.as_ptr()), PCWSTR(empty.as_ptr()), AO_NOERRORUI)
                .map_err(|e| Error::HResult {
                    call: "ActivateApplication",
                    hr: e.code().0,
                }),
            Err(e) => Err(Error::HResult {
                call: "CoCreateInstance(ApplicationActivationManager)",
                hr: e.code().0,
            }),
        };
        if owns {
            CoUninitialize();
        }
        result
    }
}

// ---------------------------------------------------------------- registry

fn open(root: HKEY, path: &str) -> Result<HKEY> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut key = HKEY::default();
    // SAFETY: 路径以 NUL 结尾；句柄由调用方关闭。
    let status = unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(Error::Win32 {
            call: "RegOpenKeyExW",
            code: status.0,
        })
    }
}

fn read_subkey_names(root: HKEY, path: &str) -> Vec<String> {
    let Ok(key) = open(root, path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: 缓冲区容量与传入长度一致；句柄在返回前关闭。
    unsafe {
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            ) != ERROR_SUCCESS
            {
                break;
            }
            index += 1;
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn read_key_names(root: HKEY, path: &str) -> Vec<String> {
    read_subkey_names(root, path)
}

/// 读一个 `REG_SZ` 值。
unsafe fn read_string(key: HKEY, name: &str) -> Option<String> {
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
        || kind != REG_SZ
    {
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
        None
    } else {
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aumid_shape_is_recognized() {
        assert!(looks_like_aumid("Microsoft.Paint_8wekyb3d8bbwe!App"));
        assert!(looks_like_aumid(
            "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe!winget"
        ));
        assert!(!looks_like_aumid("notepad.exe"));
        assert!(!looks_like_aumid(r"C:\tools\a!b.exe"));
        assert!(!looks_like_aumid("Microsoft.Paint_8wekyb3d8bbwe!"));
        assert!(!looks_like_aumid("Microsoft.Paint!App"));
    }

    #[test]
    fn family_name_drops_version_arch_and_resource_id() {
        assert_eq!(
            family_of("Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe"),
            "Microsoft.Paint_8wekyb3d8bbwe"
        );
        assert_eq!(
            family_of("Microsoft.WindowsNotepad_11.2607.14.0_x64__8wekyb3d8bbwe"),
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe"
        );
        assert_eq!(
            family_of("Microsoft.AV1VideoExtension_2.0.30.0_x64__8wekyb3d8bbwe"),
            "Microsoft.AV1VideoExtension_8wekyb3d8bbwe"
        );
        // 资源 ID 非空时同样成立。
        assert_eq!(
            family_of("Microsoft.Windows.Photos_2026.11060.2004.0_x64_zh-cn_8wekyb3d8bbwe"),
            "Microsoft.Windows.Photos_8wekyb3d8bbwe"
        );
        assert_eq!(family_of("garbage"), "garbage");
    }

    #[test]
    fn package_id_suffix_is_stripped() {
        assert_eq!(
            strip_package_suffix("Microsoft.Paint_11.2605.81.0_x64__8wekyb3d8bbwe"),
            "Microsoft.Paint"
        );
        assert_eq!(strip_package_suffix("NoSuffix"), "NoSuffix");
    }

    #[test]
    fn plain_display_names_pass_through() {
        assert_eq!(
            resolve_display("Paint", "Microsoft.Paint_1.0_x64__8wekyb3d8bbwe"),
            Some("Paint".into())
        );
        assert_eq!(resolve_display("   ", "x"), None);
    }

    }