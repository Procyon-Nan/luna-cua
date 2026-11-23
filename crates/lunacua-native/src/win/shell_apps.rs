//! `shell:AppsFolder` 枚举。
//!
//! 这是资源管理器「所有应用」列表的数据源。路径：
//!
//! ```text
//! SHGetKnownFolderItem(FOLDERID_AppsFolder) → IShellItem
//!     → BindToHandler(BHID_EnumItems) → IEnumShellItems
//!     → 每项作为 IShellItem2 读 PKEY_AppUserModel_ID / PKEY_ItemNameDisplay
//! ```
//!
//! 用已知文件夹而不是解析字符串 `shell:AppsFolder`：前者不依赖 PIDL
//! 解析规则，后者在部分系统上会因命名空间注册顺序不同而失败。
//!
//! 打包应用由包清单补充可执行路径；传统桌面快捷方式由 AppsFolder ID 启动，
//! `PKEY_Link_TargetParsingPath` 提供应用策略检查所需的可执行路径。

use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, SHGetKnownFolderItem,
    FOLDERID_AppsFolder, KF_FLAG_DEFAULT,
};

use crate::win::apps::{AppEntry, AppSource};
use crate::error::{Error, Result};

/// `PKEY_AppUserModel_ID`。
/// {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// `PKEY_ItemNameDisplay`。
/// {B725F130-47EF-101A-A5F1-02608C9EEBAC}, 10
const PKEY_ITEM_NAME_DISPLAY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac),
    pid: 10,
};

/// 枚举 `shell:AppsFolder`。失败时返回错误，由调用方决定是否降级。
pub fn enumerate() -> Result<Vec<AppEntry>> {
    // SAFETY: 本线程自行初始化 COM。shell 的 `BindToHandler` 要求 STA。
    unsafe {
        let init = windows::Win32::System::Com::CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // RPC_E_CHANGED_MODE：已有其他公寓，可继续使用。
        let owns_init = init.is_ok();
        if init.is_err() && init.0 != 0x8001_0106u32 as i32 {
            return Err(Error::HResult {
                call: "CoInitializeEx(shell)",
                hr: init.0,
            });
        }

        let result = enumerate_inner();
        if owns_init {
            windows::Win32::System::Com::CoUninitialize();
        }
        result
    }
}

unsafe fn enumerate_inner() -> Result<Vec<AppEntry>> {
    let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        .map_err(|e| Error::HResult {
            call: "SHGetKnownFolderItem(AppsFolder)",
            hr: e.code().0,
        })?;
    let enumerator: IEnumShellItems =
        folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| Error::HResult {
                call: "IShellItem.BindToHandler(BHID_EnumItems)",
                hr: e.code().0,
            })?;

    let mut out = Vec::new();
    loop {
        let mut batch: [Option<IShellItem>; 32] = Default::default();
        let mut fetched = 0u32;
        if enumerator
            .Next(&mut batch, Some(&mut fetched))
            .is_err()
            || fetched == 0
        {
            break;
        }
        for item in batch.iter().take(fetched as usize).flatten() {
            let Ok(item2) = item.cast::<IShellItem2>() else {
                continue;
            };
            let Some(aumid) = read_string(&item2, &PKEY_APP_USER_MODEL_ID) else {
                // 没有 AUMID 的项（例如文件夹分组）不是可启动应用。
                continue;
            };
            let display_name = read_string(&item2, &PKEY_ITEM_NAME_DISPLAY)
                .unwrap_or_else(|| aumid.clone());
            out.push(AppEntry {
                id: aumid,
                display_name,
                executable: read_string(&item2, &PROPERTYKEY {
                    // PKEY_Link_TargetParsingPath; a desktop shortcut's actual target.
                    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2,
                }).map(std::path::PathBuf::from).filter(|p| p.is_absolute()
                    && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))),
                source: AppSource::ShellApp,
                window_ids: Vec::new(),
                // 使用统计在 `list_apps` 里统一补齐：那里能一次读取
                // `UserAssist`，不必每个来源各读一遍。
                use_count: 0,
                last_used_unix: None,
            });
        }
    }
    Ok(out)
}

/// 读一个字符串属性。类型不符或读取失败都返回 None。
unsafe fn read_string(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    let mut value: PROPVARIANT = item.GetProperty(key).ok()?;
    let text = prop_string(&value);
    let _ = PropVariantClear(&mut value);
    text
}

/// 从 `PROPVARIANT` 取宽字符串。
unsafe fn prop_string(value: &PROPVARIANT) -> Option<String> {
    // VT_LPWSTR = 31
    const VT_LPWSTR: u16 = 31;
    let inner = &value.Anonymous.Anonymous;
    if inner.vt.0 != VT_LPWSTR {
        return None;
    }
    let ptr: PWSTR = inner.Anonymous.pwszVal;
    if ptr.is_null() {
        return None;
    }
    let text = ptr.to_string().ok()?;
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}
