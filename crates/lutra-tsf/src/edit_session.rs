//! TSF `ITfEditSession` implementations for modifying compositions, committing
//! text, and querying caret screen coordinates safely.

use std::cell::RefCell;
use std::rc::Rc;

use lutra_protocol::CaretRect;
use windows::core::{implement, Interface, Result};
use windows::Win32::Foundation::{BOOL, RECT};
use windows::Win32::UI::TextServices::{
    ITfComposition, ITfCompositionSink, ITfContext, ITfContextComposition, ITfEditSession,
    ITfEditSession_Impl, ITfInsertAtSelection, TF_AE_NONE, TF_IAS_QUERYONLY, TF_SELECTION,
    TF_SELECTIONSTYLE,
};

/// Shared mutable slot holding the active `ITfComposition` on the STA UI thread.
pub type CompositionSlot = Rc<RefCell<Option<ITfComposition>>>;

/// Edit session that commits finalized text and/or updates the active preedit
/// composition, and returns the updated caret screen rectangle if available.
#[implement(ITfEditSession)]
pub struct UpdateTextEditSession {
    context: ITfContext,
    sink: ITfCompositionSink,
    composition_slot: CompositionSlot,
    commit_text: Option<String>,
    preedit_text: String,
    out_caret: Rc<RefCell<Option<CaretRect>>>,
}

impl UpdateTextEditSession {
    pub fn new(
        context: ITfContext,
        sink: ITfCompositionSink,
        composition_slot: CompositionSlot,
        commit_text: Option<String>,
        preedit_text: String,
        out_caret: Rc<RefCell<Option<CaretRect>>>,
    ) -> Self {
        Self {
            context,
            sink,
            composition_slot,
            commit_text,
            preedit_text,
            out_caret,
        }
    }
}

impl ITfEditSession_Impl for UpdateTextEditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        unsafe {
            // 1. If we have finalized text to commit, write it into the active composition
            //    (or directly at selection) and end the composition cleanly.
            if let Some(ref commit) = self.commit_text {
                let wide: Vec<u16> = commit.encode_utf16().collect();
                if let Some(comp) = self.composition_slot.borrow_mut().take() {
                    if let Ok(range) = comp.GetRange() {
                        let _ = range.SetText(ec, 0, &wide);
                        let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_END);
                        let sel = TF_SELECTION {
                            range: std::mem::ManuallyDrop::new(Some(range)),
                            style: TF_SELECTIONSTYLE {
                                ase: TF_AE_NONE,
                                fInterimChar: BOOL(0),
                            },
                        };
                        let _ = self.context.SetSelection(ec, &[sel]);
                    }
                    let _ = comp.EndComposition(ec);
                } else if let Ok(insert) = self.context.cast::<ITfInsertAtSelection>() {
                    if let Ok(range) = insert.InsertTextAtSelection(
                        ec,
                        windows::Win32::UI::TextServices::INSERT_TEXT_AT_SELECTION_FLAGS(0),
                        &wide,
                    ) {
                        let _ = range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_END);
                        let sel = TF_SELECTION {
                            range: std::mem::ManuallyDrop::new(Some(range)),
                            style: TF_SELECTIONSTYLE {
                                ase: TF_AE_NONE,
                                fInterimChar: BOOL(0),
                            },
                        };
                        let _ = self.context.SetSelection(ec, &[sel]);
                    }
                }
            }

            // 2. Update or close the inline preedit composition.
            if self.preedit_text.is_empty() {
                if let Some(comp) = self.composition_slot.borrow_mut().take() {
                    if let Ok(range) = comp.GetRange() {
                        let _ = range.SetText(ec, 0, &[]);
                    }
                    let _ = comp.EndComposition(ec);
                }
            } else {
                let wide: Vec<u16> = self.preedit_text.encode_utf16().collect();
                let mut slot = self.composition_slot.borrow_mut();

                if slot.is_none() {
                    if let (Ok(insert), Ok(ctx_comp)) = (
                        self.context.cast::<ITfInsertAtSelection>(),
                        self.context.cast::<ITfContextComposition>(),
                    ) {
                        if let Ok(range) = insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[]) {
                            if let Ok(comp) = ctx_comp.StartComposition(ec, &range, &self.sink) {
                                *slot = Some(comp);
                            }
                        }
                    }
                }

                if let Some(ref comp) = *slot {
                    if let Ok(range) = comp.GetRange() {
                        let _ = range.SetText(ec, 0, &wide);
                        // Query caret screen coordinates while we hold the edit cookie.
                        if let Ok(view) = self.context.GetActiveView() {
                            let mut rc = RECT::default();
                            let mut clipped = BOOL(0);
                            if view.GetTextExt(ec, &range, &mut rc, &mut clipped).is_ok() {
                                *self.out_caret.borrow_mut() = Some(CaretRect {
                                    left: rc.left,
                                    top: rc.top,
                                    right: rc.right,
                                    bottom: rc.bottom,
                                });
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
