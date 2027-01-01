//! Glisser-déposer du mode futur : la page n'a pas de fenêtre à elle, on lui relaie donc ce qui arrive.
use crate::{futur, state::at};
use std::cell::RefCell;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CompositionController3;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{Com::IDataObject, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
    },
    core::{Ref, Result, implement},
};

#[implement(IDropTarget)]
struct Drop {
    hwnd: HWND,
    data: RefCell<Option<IDataObject>>,
    /// Page survolée : elle doit être prévenue quand on la quitte.
    page: RefCell<Option<ICoreWebView2CompositionController3>>,
}

impl Drop_Impl {
    fn leave(&self) {
        if let Some(p) = self.page.take() {
            let _ = unsafe { p.DragLeave() };
        }
    }
    fn over(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT, drop: bool) -> Result<()> {
        unsafe {
            let wanted = (*effect).0;
            (*effect) = DROPEFFECT_NONE;
            let mut p = POINT { x: pt.x, y: pt.y };
            let _ = ScreenToClient(self.hwnd, &mut p);
            let Some((c, p)) = at(self.hwnd, || futur::drop_target(p.x, p.y)) else {
                self.leave();
                return Ok(());
            };
            let Some(data) = self.data.borrow().clone() else { return Ok(()) };
            if self.page.borrow().as_ref() != Some(&c) {
                self.leave();
                let mut e = wanted;
                c.DragEnter(&data, keys.0, p, &mut e)?;
                *self.page.borrow_mut() = Some(c.clone());
            }
            let mut e = wanted;
            if drop { c.Drop(&data, keys.0, p, &mut e)? } else { c.DragOver(keys.0, p, &mut e)? }
            (*effect).0 = e;
        }
        Ok(())
    }
}
impl IDropTarget_Impl for Drop_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        *self.data.borrow_mut() = d.cloned();
        self.over(k, p, e, false)
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.over(k, p, e, false)
    }
    fn DragLeave(&self) -> Result<()> {
        self.leave();
        self.data.take();
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        *self.data.borrow_mut() = d.cloned();
        let r = self.over(k, p, e, true);
        self.page.take();
        self.data.take();
        r
    }
}

pub fn accept(hwnd: HWND) {
    let t: IDropTarget = Drop { hwnd, data: RefCell::new(None), page: RefCell::new(None) }.into();
    unsafe {
        if let Err(e) = RegisterDragDrop(hwnd, &t) {
            crate::mark(&format!("glisser-déposer : {e}"));
        }
    }
}
pub fn refuse(hwnd: HWND) {
    let _ = unsafe { RevokeDragDrop(hwnd) };
}
