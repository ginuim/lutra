//! COM CLSID and TSF Profile/Category registration (`regsvr32 lutra_tsf.dll`).
//!
//! Explicitly registers `GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT` and
//! `GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT` (critical Weasel lesson for Win10/11 UWP apps).

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HMODULE, MAX_PATH};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CLASSES_ROOT,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, ITfCategoryMgr,
    ITfInputProcessorProfileMgr, GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT, GUID_TFCAT_TIPCAP_UIELEMENTENABLED, GUID_TFCAT_TIP_KEYBOARD,
};

use crate::guid::{CLSID_LUTRA_TEXT_SERVICE, CLSID_STR, GUID_LUTRA_PROFILE, LANGID_ZH_CN};

const PROFILE_DESC: &str = "小水獭输入法 (Lutra)";

pub fn register_server(hmodule: HMODULE) -> windows::core::Result<()> {
    let dll_path = get_module_path(hmodule)?;
    register_com_clsid(&dll_path)?;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> windows::core::Result<()> {
            let profile_mgr: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let desc_w: Vec<u16> = PROFILE_DESC.encode_utf16().collect();
            let icon_w: Vec<u16> = dll_path.encode_utf16().collect();
            profile_mgr.RegisterProfile(
                &CLSID_LUTRA_TEXT_SERVICE,
                LANGID_ZH_CN,
                &GUID_LUTRA_PROFILE,
                &desc_w,
                &icon_w,
                0,
                None,
                0,
                true,
                0,
            )?;

            let cat_mgr: ITfCategoryMgr =
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
            for cat in [
                GUID_TFCAT_TIP_KEYBOARD,
                GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
                GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
                GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
            ] {
                cat_mgr.RegisterCategory(
                    &CLSID_LUTRA_TEXT_SERVICE,
                    &cat,
                    &CLSID_LUTRA_TEXT_SERVICE,
                )?;
            }
            Ok(())
        })();
        CoUninitialize();
        result
    }
}

pub fn unregister_server() -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = (|| -> windows::core::Result<()> {
            let cat_mgr: ITfCategoryMgr =
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
            for cat in [
                GUID_TFCAT_TIP_KEYBOARD,
                GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
                GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
                GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
            ] {
                let _ = cat_mgr.UnregisterCategory(
                    &CLSID_LUTRA_TEXT_SERVICE,
                    &cat,
                    &CLSID_LUTRA_TEXT_SERVICE,
                );
            }

            let profile_mgr: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let _ = profile_mgr.UnregisterProfile(
                &CLSID_LUTRA_TEXT_SERVICE,
                LANGID_ZH_CN,
                &GUID_LUTRA_PROFILE,
                0,
            );
            Ok(())
        })();
        CoUninitialize();

        let subkey = HSTRING::from(format!("CLSID\\{CLSID_STR}"));
        let _ = RegDeleteTreeW(HKEY_CLASSES_ROOT, &subkey);
    }
    Ok(())
}

fn get_module_path(hmodule: HMODULE) -> windows::core::Result<String> {
    let mut buf = [0u16; MAX_PATH as usize];
    let len = unsafe { GetModuleFileNameW(hmodule, &mut buf) } as usize;
    if len == 0 {
        return Err(E_FAIL.into());
    }
    Ok(String::from_utf16_lossy(&buf[..len]))
}

fn register_com_clsid(dll_path: &str) -> windows::core::Result<()> {
    unsafe {
        let clsid_key_path = HSTRING::from(format!("CLSID\\{CLSID_STR}"));
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CLASSES_ROOT,
            &clsid_key_path,
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()?;
        let _ = set_reg_sz(hkey, None, PROFILE_DESC);
        let _ = RegCloseKey(hkey);

        let inproc_path = HSTRING::from(format!("CLSID\\{CLSID_STR}\\InprocServer32"));
        let mut hkey_inproc = HKEY::default();
        RegCreateKeyExW(
            HKEY_CLASSES_ROOT,
            &inproc_path,
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey_inproc,
            None,
        )
        .ok()?;
        let _ = set_reg_sz(hkey_inproc, None, dll_path);
        let _ = set_reg_sz(hkey_inproc, Some(w!("ThreadingModel")), "Apartment");
        let _ = RegCloseKey(hkey_inproc);
    }
    Ok(())
}

unsafe fn set_reg_sz(hkey: HKEY, name: Option<PCWSTR>, value: &str) -> windows::core::Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
    RegSetValueExW(
        hkey,
        name.unwrap_or(PCWSTR::null()),
        0,
        REG_SZ,
        Some(bytes),
    )
    .ok()
}
