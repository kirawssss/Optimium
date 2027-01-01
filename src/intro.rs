//! Premier lancement : le choix entre les deux interfaces.
use crate::{
    client,
    futur::{Futur, scene},
    lang::{T, t},
    stage::{Ease, Sprite, rgb, v2, v3},
    state::*,
    ui::*,
};
use std::time::Instant;
use windows_numerics::Matrix3x2;
use windows::{
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        System::Com::IStream,
        UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
    core::Result,
};

const W: f32 = 680.0;
const H: f32 = 440.0;

pub struct Intro {
    v: ContainerVisual,
    panel: Box<Sprite>,
    glass: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    over: Option<bool>,
}

fn option_rect(futur: bool) -> D2D_RECT_F {
    let x = if futur { W / 2.0 + 10.0 } else { 32.0 };
    rect(x, 96.0, x + W / 2.0 - 42.0, 384.0)
}

/// Échelle et coin du panneau, pour tenir aussi dans une petite fenêtre.
fn panel_at(a: &App) -> (f32, f32, f32) {
    let c = client(a.hwnd);
    let (w, h) = (c.right as f32, c.bottom as f32);
    let k = a.scale.min((w - 16.0) / W).min((h - 16.0) / H).max(0.2);
    (k, ((w - W * k) / 2.0).round(), ((h - H * k) / 2.0).round())
}

/// Propose les deux interfaces, au-dessus de la fenêtre.
pub fn ask() {
    scene(|f, _| {
        let st = f.st.clone();
        let made = (|| -> Result<Intro> {
            let v = st.group()?;
            v.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            let (dark, _) = st.flat(rgb(0x04060A, 0.5))?;
            dark.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            v.Children()?.InsertAtTop(&dark)?;
            let (glass, clip) = (st.group()?, st.round()?);
            glass.SetSize(v2(W, H))?;
            let g = st.glass(22.0)?;
            g.SetSize(v2(W, H))?;
            glass.Children()?.InsertAtTop(&g)?;
            st.clip(&glass, &clip)?;
            let panel = Box::new(st.sprite()?);
            glass.Children()?.InsertAtTop(&panel.v)?;
            glass.SetCenterPoint(v3(W / 2.0, H / 2.0))?;
            v.Children()?.InsertAtTop(&glass)?;
            f.root.Children()?.InsertAtTop(&v)?;
            Ok(Intro { v, panel, glass, clip, over: None })
        })();
        if let Ok(i) = made {
            st.fade(&i.v, 0.0, 0);
            st.fade(&i.v, 1.0, 400);
            f.intro = Some(i);
        }
    });
    redraw();
}

fn stream(data: &[u8]) -> Result<IStream> {
    unsafe { SHCreateMemStream(Some(data)) }.ok_or_else(|| E_FAIL.into())
}
/// Aperçu d'une interface, recadré dans un rectangle arrondi.
fn preview(q: &Painter, r: D2D_RECT_F, image: &ID2D1Bitmap) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let z = image.GetSize();
        let k = (w / z.width).max(h / z.height);
        let m = Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: r.left + (w - z.width * k) / 2.0, M32: r.top + (h - z.height * k) / 2.0 };
        let how = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: m };
        if let Ok(b) = q.rt.CreateBitmapBrush(image, None, Some(&how)) {
            q.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 14.0, radiusY: 14.0 }, &b);
        }
    }
}

impl Intro {
    pub fn refresh(&mut self, f: &mut Futur, a: &App) {
        let st = f.st.clone();
        let Intro { panel, glass, clip, over, .. } = self;
        let (k, x, y) = panel_at(a);
        let accent = sh(|s| s.config.accent);
        let _ = glass.SetOffset(v3(x - W / 2.0 * (1.0 - k), y - H / 2.0 * (1.0 - k)));
        let _ = glass.SetScale(windows_numerics::Vector3 { X: k, Y: k, Z: 1.0 });
        st.shape(clip, [0.0, 0.0, W, H], 30.0, 0, Ease::Out);
        let now = *over;
        let views = [&include_bytes!("../res/choix/classic.jpg")[..], include_bytes!("../res/choix/future.jpg")]
            .map(|d| stream(d).ok().and_then(|s| st.p.thumb(&s, (250.0 * k) as u32)));
        panel.draw(&st, format!("{now:?}{k}{}", crate::lang::code()), W, H, k.max(1.0), |q| {
            unsafe { q.rt.FillRectangle(&rect(0.0, 0.0, W, H), q.ink(0x151923, 0.84)) };
            q.write(t(T::Choose), &q.letter, rect(20.0, 26.0, W - 20.0, 66.0), 0xFFFFFF, 1.0);
            for futur in [false, true] {
                let r = option_rect(futur);
                let on = now == Some(futur);
                q.fill(r, 22.0, if on { 0x343B4B } else { 0x222733 });
                if on {
                    let e = D2D1_ROUNDED_RECT {
                        rect: rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0),
                        radiusX: 21.0,
                        radiusY: 21.0,
                    };
                    unsafe { q.rt.DrawRoundedRectangle(&e, q.ink(accent, 1.0), 2.0, None) };
                }
                if let Some(b) = &views[futur as usize] {
                    preview(q, rect(r.left + 16.0, r.top + 16.0, r.right - 16.0, r.top + 164.0), b);
                }
                let (name, note) = if futur { (T::Future, T::FutureNote) } else { (T::Classic, T::ClassicNote) };
                q.write(t(name), &q.letter, rect(r.left + 8.0, r.top + 176.0, r.right - 8.0, r.top + 208.0), 0xFFFFFF, 1.0);
                q.write(t(note), &q.note, rect(r.left + 16.0, r.top + 214.0, r.right - 16.0, r.bottom), 0xB6BECC, 1.0);
            }
            q.write(t(T::ChooseNote), &q.label, rect(20.0, 394.0, W - 20.0, 424.0), 0x97A0B0, 1.0);
        });
    }
}

fn choice_at(x: i32, y: i32) -> Option<bool> {
    scene(|_, a| {
        let (k, l, t) = panel_at(a);
        let (x, y) = ((x as f32 - l) / k, (y as f32 - t) / k);
        [false, true].into_iter().find(|f| inside(&option_rect(*f), x, y))
    })
    .flatten()
}

pub fn handle(msg: u32, x: i32, y: i32) -> Option<LRESULT> {
    match msg {
        WM_MOUSEMOVE => {
            set_over(choice_at(x, y));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            if let Some(futur) = choice_at(x, y) {
                choose(futur);
            }
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP
        | WM_MOUSEWHEEL => Some(LRESULT(0)),
        _ => None,
    }
}

fn set_over(o: Option<bool>) {
    let new = scene(|f, _| f.intro.as_mut().is_some_and(|i| std::mem::replace(&mut i.over, o) != o));
    if new == Some(true) {
        redraw();
    }
}

/// Touches du clavier pendant le choix ; vrai si elles ont servi.
pub fn key(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let Some(over) = scene(|f, _| f.intro.as_ref().map(|i| i.over)).flatten() else { return false };
    match (over, VIRTUAL_KEY(vk)) {
        (_, VK_LEFT) => set_over(Some(false)),
        (_, VK_RIGHT) => set_over(Some(true)),
        (Some(f), VK_RETURN) => choose(f),
        _ => {}
    }
    true
}

fn choose(futur: bool) {
    sh(|s| {
        crate::config::set(&s.data, "interface", serde_json::json!(if futur { "future" } else { "classic" }));
        s.config.futur = Some(futur);
    });
    everywhere(|| {
        scene(|f, _| {
            if let Some(i) = f.intro.take() {
                f.st.fade(&i.v, 0.0, 420);
                f.leave(i.v);
                f.coach = Some(Instant::now());
            }
        });
    });
    if futur {
        crate::futur::layout(300);
        crate::tabs::focus_field();
    } else {
        post(Action::Mode(false));
    }
}
