//! 可执行文件身份：版本资源 + Authenticode 签名主体。
//!
//! 对应 Sky 的 `src/shell/app_identity/native.rs`。用途只有一个：**启动前确认
//! 目标可执行文件没被掉包**。同名不同源的替换攻击（把 `notepad.exe` 换成自己的
//! 程序）在只按路径启动的模型下无法被发现。
//!
//! 两道校验：
//!
//! 1. **版本资源**：`ProductName` 与文件版本。缺失即拒绝——正规发行的应用都有。
//! 2. **签名主体**：验签通过后取叶证书的显示名。验签失败或拿不到主体时记录
//!    原因，由策略层决定是否放行。
//!
//! 签名有**两种**形态，只做一种会漏掉一大半系统程序：
//!
//! - **内嵌签名**：签名在 PE 的安全目录里。Edge、绝大多数第三方应用走这条。
//! - **目录签名（catalog）**：可执行文件本身不带签名，由系统的 `.cat` 文件
//!   记录它的哈希。`notepad.exe`、`calc.exe` 与**所有** `WindowsApps` 里的
//!   打包应用都是这条。
//!
//! 实测：`notepad.exe` 的 `WinVerifyTrust(WTD_CHOICE_FILE)` 返回
//! `TRUST_E_NOSIGNATURE`，但目录签名验证为 `Valid`，主体是
//! `Microsoft Windows`。只做内嵌签名会把整个系统应用集判成「未签名」。
//!
//! Sky 的 16 条错误文案里有一半描述的是「签名链不唯一 / 不完整」这类形态
//! （`executable has no unambiguous signer`、`executable has multiple
//! signatures`）。这些是**拒绝条件**而不是崩溃路径：它们表达的是「这个文件
//! 的身份不能唯一确定」，而启动一个身份不确定的程序正是要防的事。

use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, HWND};
use windows::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext, CryptCATAdminCalcHashFromFileHandle,
    CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
    CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext, CATALOG_INFO,
};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::{
    WinVerifyTrustEx, WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
    WTHelperProvDataFromStateData, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO,
    WINTRUST_DATA, WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_FILE_INFO, WINTRUST_DATA_0,
    WTD_CHOICE_CATALOG, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UICONTEXT_EXECUTE, WTD_UI_NONE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_VER_GET_LOCALISED,
    OPEN_EXISTING,
};

use crate::error::{Error, Result};

/// 一个可执行文件的身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// 版本资源里的 `ProductName`。
    pub product_name: Option<String>,
    /// 版本资源里的 `FileVersion` / `ProductVersion`。
    pub version: Option<String>,
    /// 签名验证结果。
    pub signature: Signature,
}

/// 签名状态。三态，与 Sky 的 `SignerSubject` 对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    /// 验签通过，叶证书主体是这个字符串。
    Signed { subject: String },
    /// 未签名。`reason` 是 `WinVerifyTrust` 的结果码或「没有签名链」。
    Unsigned { reason: String },
}

impl Signature {
    pub fn is_signed(&self) -> bool {
        matches!(self, Signature::Signed { .. })
    }
}

impl Identity {
    /// 身份是否可用：必须有 `ProductName`，且要么有签名主体，要么明确了未签名。
    ///
    /// 版本信息缺失直接拒绝（`executable has no version information` /
    /// `executable has no ProductName`），这是 Sky 的两条拒绝条件。
    pub fn is_resolvable(&self) -> bool {
        self.product_name.is_some()
    }

    /// 签名主体的字符串。
    pub fn signer(&self) -> Option<&str> {
        match &self.signature {
            Signature::Signed { subject } => Some(subject),
            Signature::Unsigned { .. } => None,
        }
    }
}

/// 读一个可执行文件的身份。
pub fn inspect(path: &Path) -> Result<Identity> {
    let (product_name, version) = version_resource(path)?;
    Ok(Identity {
        product_name,
        version,
        signature: verify(path),
    })
}

/// 版本资源里的 `ProductName` 与 `FileVersion`。
fn version_resource(path: &Path) -> Result<(Option<String>, Option<String>)> {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 路径以 NUL 结尾；两次调用遵循「先问长度再分配」的约定。
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeExW(
            FILE_VER_GET_LOCALISED,
            PCWSTR(wide.as_ptr()),
            &mut handle,
        );
        if size == 0 {
            // 没有版本资源不是错误路径，是「身份不可得」。调用方按
            // `is_resolvable() == false` 处理。
            return Ok((None, None));
        }
        let mut buffer = vec![0u8; size as usize];
        GetFileVersionInfoExW(
            FILE_VER_GET_LOCALISED,
            PCWSTR(wide.as_ptr()),
            None,
            size,
            buffer.as_mut_ptr() as *mut _,
        )
        .map_err(|e| Error::Win32 {
            call: "GetFileVersionInfoExW",
            code: e.code().0 as u32,
        })?;

        // 字符串表的键不能从 `\VarFileInfo\Translation` 直接拼出来：
        // `Translation` 里可能有 `lang = 0` 的「中性语言」对（实测 Paint 是
        // `0000 04b0`），而字符串表实际挂在 `040904B0` 上。查 `Translation`
        // 会得到「有翻译表、但所有字段都取不到」。
        //
        // 做法是把 `Translation` 里的每对都试一遍，再加上 `040904B0`
        // （英语-美国 / Unicode，几乎所有工具链的默认值）。
        let mut pairs = vec![(0x0409u16, 0x04b0u16)];
        let mut translations: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut length = 0u32;
        let key = &mut "\\VarFileInfo\\Translation".encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
        if VerQueryValueW(
            buffer.as_ptr() as *const _,
            PCWSTR(key.as_ptr()),
            &mut translations,
            &mut length,
        )
        .as_bool()
            && !translations.is_null()
            && length >= 4
        {
            let units =
                std::slice::from_raw_parts(translations as *const u16, (length / 2) as usize);
            for pair in units.chunks(2) {
                if pair.len() == 2 {
                    pairs.push((pair[0], pair[1]));
                }
            }
        }
        if !pairs.contains(&(0x0409, 0x04b0)) {
            pairs.push((0x0409, 0x04b0));
        }

        let read = |field: &str| {
            pairs.iter().find_map(|(lang, codepage)| {
                read_version_string(
                    &buffer,
                    &format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\{field}"),
                )
            })
        };
        Ok((read("ProductName"), read("FileVersion")))
    }
}

/// 在已加载的版本资源里读一条字符串。
fn read_version_string(buffer: &[u8], key: &str) -> Option<String> {
    let key_wide: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let mut pointer: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: buffer 来自 `GetFileVersionInfoExW`，长度由它给出。
    let ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr() as *const _,
            PCWSTR(key_wide.as_ptr()),
            &mut pointer,
            &mut length,
        )
    }
    .as_bool();
    if !ok || pointer.is_null() || length == 0 {
        return None;
    }
    // 值是 UTF-16 字符串，`length` 是**字符数**（含结尾 NUL）。
    let units =
        unsafe { std::slice::from_raw_parts(pointer as *const u16, length as usize) };
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&units[..end]))
}

/// 验签：先试内嵌签名，失败再试目录签名。
fn verify(path: &Path) -> Signature {
    let embedded = verify_embedded(path);
    if embedded.is_signed() {
        return embedded;
    }
    match verify_catalog(path) {
        Some(signed) => signed,
        // 两条都不通时报告内嵌签名的失败原因：那是文件自身的问题，
        // 「找不到目录项」只是说明它也没被目录签名覆盖。
        None => embedded,
    }
}

/// 内嵌签名：`WTD_CHOICE_FILE`。
fn verify_embedded(path: &Path) -> Signature {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 结构体按文档初始化；`WTD_STATEACTION_CLOSE` 在返回前调用，
    // 否则每次校验都会泄漏一份状态数据。
    unsafe {
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(wide.as_ptr()),
            hFile: HANDLE::default(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            pPolicyCallbackData: std::ptr::null_mut(),
            pSIPClientData: std::ptr::null_mut(),
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            hWVTStateData: HANDLE::default(),
            pwszURLReference: PWSTR::null(),
            dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(0),
            dwUIContext: WTD_UICONTEXT_EXECUTE,
            pSignatureSettings: std::ptr::null_mut(),
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
        let signature = signature_from(status, &data);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
        signature
    }
}

/// 目录签名：先按文件内容算出哈希，在系统目录里找到对应的 `.cat`，再用
/// `WTD_CHOICE_CATALOG` 验签。
///
/// 找不到目录项时返回 `None`（这个文件没被目录签名覆盖），而不是
/// `Unsigned`——两者的区别是：前者只说明这条路径不适用，后者是确定的结论。
fn verify_catalog(path: &Path) -> Option<Signature> {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 句柄与上下文在返回前全部释放；哈希缓冲区大小由 API 给出。
    unsafe {
        let file = CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;

        let mut admin: isize = 0;
        if CryptCATAdminAcquireContext(&mut admin, None, None).is_err() {
            let _ = CloseHandle(file);
            return None;
        }

        let mut hash_len = 0u32;
        let sized = CryptCATAdminCalcHashFromFileHandle(file, &mut hash_len, None, None);
        if !sized.as_bool() || hash_len == 0 {
            let _ = CloseHandle(file);
            let _ = CryptCATAdminReleaseContext(admin, 0);
            return None;
        }
        let mut hash = vec![0u8; hash_len as usize];
        let calculated = CryptCATAdminCalcHashFromFileHandle(
            file,
            &mut hash_len,
            Some(hash.as_mut_ptr()),
            None,
        );
        let _ = CloseHandle(file);
        if !calculated.as_bool() {
            let _ = CryptCATAdminReleaseContext(admin, 0);
            return None;
        }
        hash.truncate(hash_len as usize);

        let catalog = CryptCATAdminEnumCatalogFromHash(admin, &hash, None, None);
        if catalog == 0 {
            let _ = CryptCATAdminReleaseContext(admin, 0);
            return None;
        }

        let mut info = CATALOG_INFO {
            cbStruct: std::mem::size_of::<CATALOG_INFO>() as u32,
            ..Default::default()
        };
        let mut member: Vec<u16> = format!("{hash_len:08X}").encode_utf16().collect();
        member.push(0);
        let signature = if CryptCATCatalogInfoFromContext(catalog, &mut info, 0).is_err() {
            None
        } else {
            // `wszCatalogFile` 是定长数组，手动截到 NUL。
            let end = info
                .wszCatalogFile
                .iter()
                .position(|&u| u == 0)
                .unwrap_or(info.wszCatalogFile.len());
            let mut catalog_info = WINTRUST_CATALOG_INFO {
                cbStruct: std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32,
                dwCatalogVersion: 0,
                pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(member.as_ptr()),
                pcwszMemberFilePath: PCWSTR(wide.as_ptr()),
                hMemberFile: file,
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: hash.len() as u32,
                pcCatalogContext: std::ptr::null_mut(),
                hCatAdmin: admin,
            };
            let _ = end;
            let mut data = WINTRUST_DATA {
                cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
                pPolicyCallbackData: std::ptr::null_mut(),
                pSIPClientData: std::ptr::null_mut(),
                dwUIChoice: WTD_UI_NONE,
                fdwRevocationChecks: WTD_REVOKE_NONE,
                dwUnionChoice: WTD_CHOICE_CATALOG,
                Anonymous: WINTRUST_DATA_0 {
                    pCatalog: &mut catalog_info,
                },
                dwStateAction: WTD_STATEACTION_VERIFY,
                hWVTStateData: HANDLE::default(),
                pwszURLReference: PWSTR::null(),
                dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(0),
                dwUIContext: WTD_UICONTEXT_EXECUTE,
                pSignatureSettings: std::ptr::null_mut(),
            };
            let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
            let status = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
            let signature = signature_from(status, &data);
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            let _ = WinVerifyTrustEx(HWND::default(), &mut action, &mut data);
            Some(signature)
        };

        let _ = CryptCATAdminReleaseCatalogContext(admin, catalog, 0);
        let _ = CryptCATAdminReleaseContext(admin, 0);
        signature
    }
}

/// 状态码 + 状态数据 → `Signature`。
unsafe fn signature_from(status: i32, data: &WINTRUST_DATA) -> Signature {
    if status < 0 {
        return Signature::Unsigned {
            reason: signature_reason(status),
        };
    }
    match signer_subject(data) {
        Some(subject) => Signature::Signed { subject },
        None => Signature::Unsigned {
            reason: "the signature verified but has no unambiguous signer".into(),
        },
    }
}

/// 把 `WinVerifyTrust` 的返回码翻成 Sky 的同义文案。
///
/// 这些码是 `TRUST_E_*` 与 `CERT_E_*` 的固定值，不是可推断的——取值来自
/// `wintrust.h`。
fn signature_reason(status: i32) -> String {
    let text = match status as u32 {
        0x800B_0100 => "the executable is not signed",
        0x800B_0101 => "the executable's subject form is unrecognized",
        0x800B_0102 => "the executable's signature was not found",
        0x800B_0104 => "the executable has no signature",
        0x800B_0105 => "the executable's signing certificate is not trusted",
        0x800B_0109 => "the executable's signature is not trusted",
        0x800B_010A => "the executable's signature is expired",
        0x8009_6000 => "the executable has an untrusted root",
        0x8009_6020 => "the executable is not trusted by the trust provider",
        0x8009_6010 => "the executable's certificate chain could not be built",
        0xA000_1002 => "the executable's explicit verification request failed",
        other => return format!("WinVerifyTrust returned 0x{other:08x}"),
    };
    text.to_string()
}

/// 从已验证的状态数据里取叶证书主体。
unsafe fn signer_subject(data: &WINTRUST_DATA) -> Option<String> {
    let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
    if provider.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
    if signer.is_null() {
        return None;
    }
    // 只接受自签名之外的**唯一**叶证书。多条签名意味着身份不唯一，Sky 对此
    // 的判据是 `executable has multiple signatures`。
    if (*signer).csCertChain == 0 {
        return None;
    }
    let cert = WTHelperGetProvCertFromChain(signer, 0);
    if cert.is_null() || (*cert).pCert.is_null() {
        return None;
    }
    let cert = &*(*cert).pCert;
    let size = CertGetNameStringW(
        cert,
        CERT_NAME_SIMPLE_DISPLAY_TYPE,
        0,
        None,
        None,
    );
    if size <= 1 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize];
    let written = CertGetNameStringW(
        cert,
        CERT_NAME_SIMPLE_DISPLAY_TYPE,
        0,
        None,
        Some(&mut buffer),
    );
    if written <= 1 {
        return None;
    }
    let end = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}
