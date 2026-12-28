//! Core TSF COM Text Input Processor (`LutraTextService`).
//!
//! Implements:
//! - `ITfTextInputProcessor` / `ITfTextInputProcessorEx`
//! - `ITfKeyEventSink` (read-only `OnTestKeyDown`, mutating `OnKeyDown`)
//! - `ITfThreadMgrEventSink` (focus tracking & composition cleanup)
//! - `ITfCompositionSink` (host-terminated composition cleanup)
//!
//! Every COM callback is wrapped in `catch_unwind` so a panic can NEVER crash
//! the host application (Excel, Chrome, financial terminals, etc.).

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use lutra_protocol::{CaretRect, Modifiers, Request, Response};
use windows::core::{implement, Interface, Result, HRESULT};
use windows::Win32::Foundation::{BOOL, E_FAIL, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardState, ToUnicode, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::TextServices::{
    ITfComposition, ITfCompositionSink, ITfCompositionSink_Impl, ITfContext, ITfDocumentMgr,
    ITfEditSession, ITfKeyEventSink, ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfSource,
    ITfTextInputProcessorEx, ITfTextInputProcessorEx_Impl, ITfTextInputProcessor_Impl,
    ITfThreadMgr, ITfThreadMgrEventSink, ITfThreadMgrEventSink_Impl, TF_ES_READWRITE, TF_ES_SYNC,
    TF_INVALID_COOKIE,
};

use crate::edit_session::{CompositionSlot, UpdateTextEditSession};
use crate::pipe_client::PipeClient;

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

#[implement(
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfThreadMgrEventSink,
    ITfCompositionSink
)]
pub struct LutraTextService {
    session_id: u64,
    thread_mgr: RefCell<Option<ITfThreadMgr>>,
    client_id: Cell<u32>,
    thread_mgr_sink_cookie: Cell<u32>,
    composition: CompositionSlot,
    pipe: RefCell<PipeClient>,
}

impl LutraTextService {
    pub fn new() -> Self {
        Self {
            session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            thread_mgr: RefCell::new(None),
            client_id: Cell::new(0),
            thread_mgr_sink_cookie: Cell::new(TF_INVALID_COOKIE),
            composition: Rc::new(RefCell::new(None)),
            pipe: RefCell::new(PipeClient::new()),
        }
    }
}

impl LutraTextService_Impl {
    fn activate_inner(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> Result<()> {
        let Some(tm) = ptim else {
            return Err(E_FAIL.into());
        };
        *self.thread_mgr.borrow_mut() = Some(tm.clone());
        self.client_id.set(tid);

        unsafe {
            // Register ITfKeyEventSink.
            if let Ok(keystroke_mgr) = tm.cast::<ITfKeystrokeMgr>() {
                let sink: ITfKeyEventSink = self.cast()?;
                let _ = keystroke_mgr.AdviseKeyEventSink(tid, &sink, true);
            }

            // Register ITfThreadMgrEventSink for focus tracking.
            if let Ok(source) = tm.cast::<ITfSource>() {
                let sink: ITfThreadMgrEventSink = self.cast()?;
                if let Ok(cookie) = source.AdviseSink(&ITfThreadMgrEventSink::IID, &sink) {
                    self.thread_mgr_sink_cookie.set(cookie);
                }
            }
        }
        Ok(())
    }

    fn deactivate_inner(&self) -> Result<()> {
        let _ = self.pipe.borrow_mut().call(&Request::Reset {
            session_id: self.session_id,
        });
        self.composition.borrow_mut().take();

        if let Some(tm) = self.thread_mgr.borrow_mut().take() {
            unsafe {
                if let Ok(keystroke_mgr) = tm.cast::<ITfKeystrokeMgr>() {
                    let _ = keystroke_mgr.UnadviseKeyEventSink(self.client_id.get());
                }
                let cookie = self.thread_mgr_sink_cookie.replace(TF_INVALID_COOKIE);
                if cookie != TF_INVALID_COOKIE {
                    if let Ok(source) = tm.cast::<ITfSource>() {
                        let _ = source.UnadviseSink(cookie);
                    }
                }
            }
        }
        self.client_id.set(0);
        Ok(())
    }

    fn current_modifiers() -> Modifiers {
        unsafe {
            Modifiers {
                shift: (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0,
                ctrl: (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0,
                alt: (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0,
            }
        }
    }

    fn vk_to_ascii(vk_code: u16, lparam: LPARAM) -> Option<char> {
        unsafe {
            let mut key_state = [0u8; 256];
            if GetKeyboardState(&mut key_state).is_err() {
                return None;
            }
            let scan_code = ((lparam.0 as u32) >> 16) & 0xFF;
            let mut out_utf16 = [0u16; 4];
            let written = ToUnicode(vk_code as u32, scan_code, Some(&key_state), &mut out_utf16, 0);
            if written == 1 {
                char::from_u32(out_utf16[0] as u32).filter(|c| c.is_ascii())
            } else {
                None
            }
        }
    }
}

impl ITfTextInputProcessor_Impl for LutraTextService_Impl {
    fn Activate(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> Result<()> {
        catch_unwind(AssertUnwindSafe(|| self.activate_inner(ptim, tid)))
            .unwrap_or_else(|_| Err(E_FAIL.into()))
    }

    fn Deactivate(&self) -> Result<()> {
        catch_unwind(AssertUnwindSafe(|| self.deactivate_inner()))
            .unwrap_or_else(|_| Err(E_FAIL.into()))
    }
}

impl ITfTextInputProcessorEx_Impl for LutraTextService_Impl {
    fn ActivateEx(&self, ptim: Option<&ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        self.Activate(ptim, tid)
    }
}

impl ITfKeyEventSink_Impl for LutraTextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> Result<()> {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _ = self.pipe.borrow_mut().call(&Request::FocusChanged {
                session_id: self.session_id,
                focused: fforeground.as_bool(),
                sensitive: false,
            });
        }));
        Ok(())
    }

    fn OnTestKeyDown(&self, _pic: Option<&ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let eaten = catch_unwind(AssertUnwindSafe(|| {
            let vk = wparam.0 as u16;
            let modifiers = Self::current_modifiers();
            let ascii_char = Self::vk_to_ascii(vk, lparam);
            match self.pipe.borrow_mut().call(&Request::TestKey {
                session_id: self.session_id,
                vk_code: vk,
                ascii_char,
                modifiers,
            }) {
                Some(Response::WillHandle(yes)) => yes,
                // Daemon offline/timeout -> fail open (passthrough English).
                _ => false,
            }
        }))
        .unwrap_or(false);

        Ok(BOOL::from(eaten))
    }

    fn OnTestKeyUp(&self, _pic: Option<&ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL(0))
    }

    fn OnKeyDown(&self, pic: Option<&ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let eaten = catch_unwind(AssertUnwindSafe(|| {
            let Some(ctx) = pic else {
                return false;
            };
            let vk = wparam.0 as u16;
            let modifiers = Self::current_modifiers();
            let ascii_char = Self::vk_to_ascii(vk, lparam);

            let resp = self.pipe.borrow_mut().call(&Request::ProcessKey {
                session_id: self.session_id,
                vk_code: vk,
                ascii_char,
                modifiers,
            });

            let Some(Response::KeyOutcome {
                handled,
                commit,
                preedit,
                ..
            }) = resp
            else {
                return false;
            };

            if !handled {
                return false;
            }

            let out_caret: Rc<RefCell<Option<CaretRect>>> = Rc::new(RefCell::new(None));
            if let Ok(comp_sink) = unsafe { self.cast::<ITfCompositionSink>() } {
                let session: ITfEditSession = UpdateTextEditSession::new(
                    ctx.clone(),
                    comp_sink,
                    Rc::clone(&self.composition),
                    commit,
                    preedit,
                    Rc::clone(&out_caret),
                )
                .into();
                unsafe {
                    let _hr: Result<HRESULT> =
                        ctx.RequestEditSession(self.client_id.get(), &session, TF_ES_SYNC | TF_ES_READWRITE);
                }
            }

            if let Some(rect) = *out_caret.borrow() {
                if rect.is_valid() {
                    let _ = self.pipe.borrow_mut().call(&Request::UpdateCaret {
                        session_id: self.session_id,
                        rect,
                    });
                }
            }

            true
        }))
        .unwrap_or(false);

        Ok(BOOL::from(eaten))
    }

    fn OnKeyUp(&self, _pic: Option<&ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL(0))
    }

    fn OnPreservedKey(&self, _pic: Option<&ITfContext>, _rguid: *const windows::core::GUID) -> Result<BOOL> {
        Ok(BOOL(0))
    }
}

impl ITfThreadMgrEventSink_Impl for LutraTextService_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Option<&ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnUninitDocumentMgr(&self, _pdim: Option<&ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnSetFocus(
        &self,
        pdimfocus: Option<&ITfDocumentMgr>,
        _pdimprevfocus: Option<&ITfDocumentMgr>,
    ) -> Result<()> {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let focused = pdimfocus.is_some();
            if !focused {
                self.composition.borrow_mut().take();
            }
            let _ = self.pipe.borrow_mut().call(&Request::FocusChanged {
                session_id: self.session_id,
                focused,
                sensitive: false,
            });
        }));
        Ok(())
    }

    fn OnPushContext(&self, _pic: Option<&ITfContext>) -> Result<()> {
        Ok(())
    }

    fn OnPopContext(&self, _pic: Option<&ITfContext>) -> Result<()> {
        Ok(())
    }
}

impl ITfCompositionSink_Impl for LutraTextService_Impl {
    fn OnCompositionTerminated(&self, _ecwrite: u32, _pcomposition: Option<&ITfComposition>) -> Result<()> {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.composition.borrow_mut().take();
            let _ = self.pipe.borrow_mut().call(&Request::Reset {
                session_id: self.session_id,
            });
        }));
        Ok(())
    }
}
