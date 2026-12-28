//! `lutra-tsf`: 64-bit Windows TSF COM DLL frontend for Lutra IME (小水獭).
//!
//! Exports standard COM in-process server entry points:
//! - `DllMain`
//! - `DllGetClassObject`
//! - `DllCanUnloadNow`
//! - `DllRegisterServer`
//! - `DllUnregisterServer`

pub mod guid;

#[cfg(windows)]
mod edit_session;
#[cfg(windows)]
mod pipe_client;
#[cfg(windows)]
mod register;
#[cfg(windows)]
mod text_service;

#[cfg(windows)]
mod win_exports {
    use std::ffi::c_void;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::core::{implement, IUnknown, Interface, Result, GUID, HRESULT};
    use windows::Win32::Foundation::{
        BOOL, CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_POINTER, HMODULE,
        S_FALSE, S_OK,
    };
    use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
    use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
    use windows::Win32::UI::TextServices::ITfTextInputProcessorEx;

    use crate::guid::CLSID_LUTRA_TEXT_SERVICE;
    use crate::register::{register_server, unregister_server};
    use crate::text_service::LutraTextService;

    static DLL_HMODULE: AtomicIsize = AtomicIsize::new(0);

    #[implement(IClassFactory)]
    struct LutraClassFactory;

    impl IClassFactory_Impl for LutraClassFactory_Impl {
        fn CreateInstance(
            &self,
            punkouter: Option<&IUnknown>,
            riid: *const GUID,
            ppvobject: *mut *mut c_void,
        ) -> Result<()> {
            if punkouter.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            if riid.is_null() || ppvobject.is_null() {
                return Err(E_POINTER.into());
            }
            unsafe {
                let svc: ITfTextInputProcessorEx = LutraTextService::new().into();
                svc.query(&*riid, ppvobject).ok()
            }
        }

        fn LockServer(&self, _flock: BOOL) -> Result<()> {
            Ok(())
        }
    }

    #[no_mangle]
    pub extern "system" fn DllMain(hmodule: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
        if reason == DLL_PROCESS_ATTACH {
            DLL_HMODULE.store(hmodule.0 as isize, Ordering::SeqCst);
        }
        BOOL(1)
    }

    #[no_mangle]
    pub extern "system" fn DllGetClassObject(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        catch_unwind(AssertUnwindSafe(|| unsafe {
            if rclsid.is_null() || riid.is_null() || ppv.is_null() {
                return E_POINTER;
            }
            *ppv = std::ptr::null_mut();
            if *rclsid != CLSID_LUTRA_TEXT_SERVICE {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            let factory: IClassFactory = LutraClassFactory.into();
            factory.query(&*riid, ppv)
        }))
        .unwrap_or(E_FAIL)
    }

    #[no_mangle]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        // Keep loaded while host process holds TSF references.
        S_FALSE
    }

    #[no_mangle]
    pub extern "system" fn DllRegisterServer() -> HRESULT {
        catch_unwind(AssertUnwindSafe(|| {
            let hmod = HMODULE(DLL_HMODULE.load(Ordering::SeqCst) as *mut c_void);
            match register_server(hmod) {
                Ok(()) => S_OK,
                Err(e) => e.code(),
            }
        }))
        .unwrap_or(E_FAIL)
    }

    #[no_mangle]
    pub extern "system" fn DllUnregisterServer() -> HRESULT {
        catch_unwind(AssertUnwindSafe(|| match unregister_server() {
            Ok(()) => S_OK,
            Err(e) => e.code(),
        }))
        .unwrap_or(E_FAIL)
    }
}
