//! Bandeau de mise à jour : ce que la nouvelle version apporte, et le choix de l'installer ou non.
use crate::{
    client,
    lang::{T, t},
    maj,
    state::*,
    ui::*,
};
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Dwm::*, Gdi::*},
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::TME_LEAVE, WindowsAndMessaging::*},
    },
    core::*,
};

const W: f32 = 380.0;
thread_local! {
    /// Le bandeau, la fenêtre qui le porte, son échelle et sa hauteur.
    static SHOWN: Cell<Option<(HWND, HWND, f32, f32)>> = const { Cell::new(None) };
    static OVER: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Boutons « Installer », puis « Plus tard ».
fn buttons(h: f32) -> [D2D_RECT_F; 2] {
    let b = |x: f32, w: f32| rect(x, h - 52.0, x + w, h - 16.0);
    [b(18.0, 166.0), b(196.0, 166.0)]
}
fn offer() -> Option<(String, String)> {
    maj::READY.lock().ok()?.as_ref().map(|o| (format!("Optimium {}", o.version), o.notes.clone()))
}

/// Montre le bandeau au bas de cette fenêtre.
pub fn show(owner: HWND) {
    let Some((_, notes)) = offer() else { return };
    if SHOWN.get().is_some() {
        return;
    }
    let Some(k) = at(owner, || with(|a| a.scale)) else { return };
    let h = 54.0 + sh(|s| s.painter.paragraph_height(&notes, W - 36.0)).min(180.0) + 70.0;
    unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("OptimiumBandeau"), w!("Optimium"), WS_POPUP, 0, 0, (W * k) as i32, (h * k) as i32,
            Some(owner), None, None, None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, size_of_val(&round) as u32);
        SHOWN.set(Some((hwnd, owner, k, h)));
        follow(owner);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}
/// Garde le bandeau à sa place quand sa fenêtre bouge.
pub fn follow(owner: HWND) {
    let Some((hwnd, o, k, h)) = SHOWN.get() else { return };
    if o != owner {
        return;
    }
    let (c, mut p) = (client(owner), POINT::default());
    unsafe {
        let _ = ClientToScreen(owner, &mut p);
        let (x, y) = (p.x + c.right - ((W + 20.0) * k) as i32, p.y + c.bottom - ((h + 20.0) * k) as i32);
        let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some((_, owner, k, h)) = SHOWN.get().filter(|s| s.0 == hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    let hit = || {
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32 / k, (lp.0 >> 16 & 0xFFFF) as i16 as f32 / k);
        buttons(h).iter().position(|r| inside(r, x, y)).map(|i| i == 0)
    };
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let now = if msg == WM_MOUSEMOVE { hit() } else { None };
                if OVER.replace(now) != now {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                if msg == WM_MOUSEMOVE {
                    crate::track(hwnd, TME_LEAVE);
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if let Some(yes) = hit() {
                    let _ = DestroyWindow(hwnd);
                    if yes {
                        post_to(owner, Action::Restart);
                    }
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let p = at(owner, || with(|a| a.palette)).unwrap_or(DARK);
                let ((title, notes), over) = (offer().unwrap_or_default(), OVER.get());
                let c = client(hwnd);
                let _ = sh(|s| {
                    let accent = s.config.accent;
                    s.painter.offscreen(dc, c.right, c.bottom, k, |q| {
                        q.fill(rect(-1.0, -1.0, W + 1.0, h + 1.0), 0.0, p.raised);
                        q.write(&title, &q.strong, rect(18.0, 14.0, W - 18.0, 40.0), p.text, 1.0);
                        q.paragraph(&notes, rect(18.0, 46.0, W - 18.0, h - 66.0), p.dim);
                        let [yes, no] = buttons(h);
                        q.fill(yes, 10.0, accent);
                        q.write(t(T::Install), &q.label, yes, ink_on(accent), 1.0);
                        q.fill(no, 10.0, if over == Some(false) { p.hover } else { p.field });
                        q.write(t(T::Later), &q.label, no, p.text, 1.0);
                    })
                });
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_DESTROY => {
                SHOWN.set(None);
                OVER.set(None);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
