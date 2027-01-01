//! Premier lancement : le choix entre les deux interfaces, puis le film qui mène à la nouvelle.
//!
//! Dans le film, un écran fixe change d'interface à chaque année, de plus en plus vite. En 2040, il montre la
//! vraie, puis grandit jusqu'à devenir la fenêtre. Tout est confié d'avance au compositeur : le programme
//! ne travaille à aucune image.
use crate::{
    client,
    futur::{Futur, scene},
    lang::{T, t},
    son,
    stage::{Ease, Sprite, Stage, rgb, v2, v3},
    state::*,
    ui::*,
};
use std::{thread::JoinHandle, time::Instant};
use windows_numerics::Matrix3x2;
use windows::{
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        System::Com::IStream,
        UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
    core::{Interface, Result, h},
};

const TIMER: usize = 73;
const W: f32 = 680.0;
const H: f32 = 440.0;

pub struct Intro {
    v: ContainerVisual,
    kind: Kind,
    sound: Sound,
}
/// La bande-son se prépare pendant que l'on choisit, pour partir avec l'image.
enum Sound {
    Soon(JoinHandle<Vec<u8>>),
    On(#[allow(dead_code)] son::Playing),
    Off,
}
enum Kind {
    Choice { panel: Box<Sprite>, glass: ContainerVisual, clip: CompositionRoundedRectangleGeometry, over: Option<bool> },
    /// Les horloges s'arrêtent dès que plus personne ne les tient.
    Film { size: (i32, i32), _clocks: Vec<CompositionPropertySet> },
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

// ---------------------------------------------------------------- choix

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
            Ok(Intro { v, kind: Kind::Choice { panel, glass, clip, over: None }, sound: Sound::Soon(std::thread::spawn(|| son::render(&cues()))) })
        })();
        if let Ok(i) = made {
            st.fade(&i.v, 0.0, 0);
            st.fade(&i.v, 1.0, 400);
            f.intro = Some(i);
        }
    });
    redraw();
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
        match &mut self.kind {
            Kind::Choice { panel, glass, clip, over } => {
                let (k, x, y) = panel_at(a);
                let accent = sh(|s| s.config.accent);
                let _ = glass.SetOffset(v3(x - W / 2.0 * (1.0 - k), y - H / 2.0 * (1.0 - k)));
                let _ = glass.SetScale(windows_numerics::Vector3 { X: k, Y: k, Z: 1.0 });
                st.shape(clip, [0.0, 0.0, W, H], 30.0, 0, Ease::Out);
                let now = *over;
                let views = [&include_bytes!("../res/film/classic.jpg")[..], include_bytes!("../res/film/future.jpg")]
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
            Kind::Film { size, .. } => {
                let c = client(a.hwnd);
                if (c.right, c.bottom) != *size {
                    // Fenêtre redimensionnée en plein film : ses mesures ne valent plus rien.
                    unsafe {
                        SetTimer(Some(a.hwnd), TIMER, 1, None);
                    }
                }
            }
        }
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

fn choosing() -> Option<Option<bool>> {
    scene(|f, _| match &f.intro {
        Some(Intro { kind: Kind::Choice { over, .. }, .. }) => Some(*over),
        _ => None,
    })
    .flatten()
}

pub fn handle(msg: u32, x: i32, y: i32) -> Option<LRESULT> {
    let choice = choosing().is_some();
    match msg {
        WM_MOUSEMOVE if choice => {
            set_over(choice_at(x, y));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            if !choice {
                finish();
            } else if let Some(futur) = choice_at(x, y) {
                choose(futur);
            }
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP
        | WM_MOUSEWHEEL => Some(LRESULT(0)),
        _ => None,
    }
}

fn set_over(o: Option<bool>) {
    let new = scene(|f, _| match &mut f.intro {
        Some(Intro { kind: Kind::Choice { over, .. }, .. }) => std::mem::replace(over, o) != o,
        _ => false,
    });
    if new == Some(true) {
        redraw();
    }
}

/// Touches du clavier pendant le choix ou le film ; vrai si elles ont servi.
pub fn key(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    if scene(|f, _| f.intro.is_some()) != Some(true) {
        return false;
    }
    match (choosing(), VIRTUAL_KEY(vk)) {
        (None, _) => finish(),
        (Some(_), VK_LEFT) => set_over(Some(false)),
        (Some(_), VK_RIGHT) => set_over(Some(true)),
        (Some(Some(f)), VK_RETURN) => choose(f),
        _ => {}
    }
    true
}

fn choose(futur: bool) {
    sh(|s| {
        crate::config::set(&s.data, "interface", serde_json::json!(if futur { "future" } else { "classic" }));
        s.config.futur = Some(futur);
    });
    let sound = scene(|f, _| f.intro.as_mut().map(|i| std::mem::replace(&mut i.sound, Sound::Off))).flatten();
    everywhere(drop_choice);
    if futur { film(sound) } else { post(Action::Mode(false)) }
}
fn drop_choice() {
    scene(|f, _| {
        if let Some(i) = f.intro.take() {
            let _ = f.root.Children().and_then(|c| c.Remove(&i.v));
        }
    });
}

// ---------------------------------------------------------------- film

/// Une image par année, de 2020 à 2039. La dernière, c'est la vraie interface.
macro_rules! images {
    ($($n:literal)*) => { [$(include_bytes!(concat!("../res/film/", $n, ".jpg"))),*] };
}
static YEARS: [&[u8]; 20] = images!(
    "2020" "2021" "2022" "2023" "2024" "2025" "2026" "2027" "2028" "2029"
    "2030" "2031" "2032" "2033" "2034" "2035" "2036" "2037" "2038" "2039"
);
/// Temps où 2040 reste dans l'écran avant qu'il ne grandisse, puis durée de cet agrandissement.
const HOLD: f32 = 800.0;
const ZOOM: f32 = 950.0;
/// Images superposées pour le flou de mouvement des chiffres, et temps qui les sépare.
const GHOSTS: usize = 6;
const SHUTTER: f32 = 6.0;
/// Le plus petit écart entre deux images : en dessous, l'œil ne voit plus que du papillotement.
const FASTEST: f32 = 120.0;

/// Instants où l'écran change, de 2021 à 2040 : lentement d'abord, puis de plus en plus vite.
fn cuts() -> [f32; 20] {
    let (mut t, mut gap) = (350.0, 560.0f32);
    std::array::from_fn(|_| {
        t += gap.max(FASTEST);
        gap *= 0.88;
        t
    })
}
fn arrival() -> f32 {
    cuts()[19]
}
fn total() -> f32 {
    arrival() + HOLD + ZOOM + 100.0
}
/// Temps qui précède ce changement.
fn gap(cuts: &[f32; 20], i: usize) -> f32 {
    cuts[i] - if i == 0 { 0.0 } else { cuts[i - 1] }
}
/// Années écoulées telles que le compteur les montre : chaque chiffre tourne au moment du changement.
fn years(cuts: &[f32; 20], ms: f32) -> f32 {
    (0..20)
        .map(|i| {
            let turn = (gap(cuts, i) * 0.8).min(200.0);
            let x = ((ms - cuts[i]) / turn + 0.5).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        })
        .sum()
}

/// Les repères de l'image, pour y poser les sons.
fn cues() -> son::Cues {
    let s = |ms: f32| ms / 1000.0;
    son::Cues {
        cuts: cuts()[..19].iter().map(|t| s(*t)).collect(),
        arrival: s(arrival()),
        zoom: s(arrival() + HOLD),
        landed: s(arrival() + HOLD + ZOOM * 0.82),
        end: s(total()) + 1.1,
    }
}

fn stream(data: &[u8]) -> Result<IStream> {
    unsafe { SHCreateMemStream(Some(data)) }.ok_or_else(|| E_FAIL.into())
}
fn mix(a: u32, b: u32, k: f32) -> u32 {
    let c = |s: u32| ((a >> s & 255) as f32 * (1.0 - k) + (b >> s & 255) as f32 * k) as u32;
    c(16) << 16 | c(8) << 8 | c(0)
}

/// Le temps du compteur, échantillonné avec un léger décalage : c'est ce décalage qui fait le flou de mouvement.
fn clock(st: &Stage, late: f32) -> Result<CompositionPropertySet> {
    let set = st.values(&["u", "d", "v", "p"])?;
    let (cuts, total) = (cuts(), total());
    let mut all = [const { vec![] }; 4];
    let steps = (total / 16.0) as u32;
    let mut far = 0.0;
    for i in 0..=steps {
        let ms = i as f32 * 16.0;
        let n = years(&cuts, ms - late);
        // Les dizaines ne tournent qu'au passage de 9 à 0, comme sur un compteur.
        let tens = (n / 10.0).floor() + (n % 10.0 - 9.0).max(0.0);
        let now = cuts.iter().position(|t| *t > ms).map_or(0.0, |i| (560.0 / gap(&cuts, i) - 0.95) / 3.7).clamp(0.0, 1.0);
        far += 0.0015 + now * 0.016;
        for (list, v) in all.iter_mut().zip([n, tens, now, far]) {
            list.push(((i as f32 / steps as f32).min(1.0), v));
        }
    }
    for (name, list) in [h!("u"), h!("d"), h!("v"), h!("p")].into_iter().zip(&all) {
        st.frames(&set, name, list, total as u32, None, false);
    }
    Ok(set)
}

fn film(sound: Option<Sound>) {
    let made = scene(|f, a| {
        if f.st.still {
            return None;
        }
        build(f, a).map_err(|e| crate::mark(&format!("film : {e}"))).ok()
    });
    if made.flatten().is_none() {
        return finish();
    }
    // Les fenêtres d'essai restent muettes.
    if let Some(Sound::Soon(s)) = sound
        && std::env::var_os("OPTIMIUM_DISCRET").is_none()
        && let Ok(wav) = s.join()
    {
        scene(|f, _| f.intro.as_mut().map(|i| i.sound = Sound::On(son::play(wav))));
    }
}

fn build(f: &mut Futur, a: &App) -> Result<()> {
    let st = f.st.clone();
    let c = client(a.hwnd);
    let (w, h, k) = (c.right as f32, c.bottom as f32, a.scale);
    let accent = sh(|s| s.config.accent);
    let (cuts, end, total) = (cuts(), arrival(), total());
    let ms = total as u32;
    let at = |t: f32| (t / total).clamp(0.0, 1.0);
    // Un changement net tient entre deux étapes presque confondues.
    let snap = 1.0 / total;
    let full = v2(1.0, 1.0);

    // L'écran a les proportions de la fenêtre, puisqu'il va la devenir.
    let (small, dh) = (0.7, 96.0f32);
    let (sw, sh) = ((w * small).round(), (h * small).round());
    let (x0, y0) = (((w - sw) / 2.0).round(), ((h - sh - dh * k) * 0.48).round().max(0.0));
    let (cx, cy) = (w / 2.0, y0 + sh / 2.0);

    let v = st.group()?;
    v.SetRelativeSizeAdjustment(full)?;
    let (black, _) = st.flat(rgb(0x05060D, 1.0))?;
    black.SetRelativeSizeAdjustment(full)?;
    v.Children()?.InsertAtTop(&black)?;

    let clocks = (0..GHOSTS).map(|i| clock(&st, (GHOSTS - 1 - i) as f32 * SHUTTER)).collect::<Result<Vec<_>>>()?;
    let now = &clocks[GHOSTS - 1];

    // Derrière l'écran, la lumière de chaque image déborde dans la pièce.
    let room = st.group()?;
    v.Children()?.InsertAtTop(&room)?;
    let (gw, gh) = (sw * 2.1, sh * 2.1);
    let halo = st.c.CreateRadialGradientBrush()?;
    for (o, alpha) in [(0.0, 1.0), (0.42, 0.75), (1.0, 0.0)] {
        halo.ColorStops()?.Append(&st.c.CreateColorGradientStopWithOffsetAndColor(o, rgb(0xFFFFFF, alpha))?)?;
    }

    // Poussières et rayons, qui s'animent à mesure que les années s'emballent.
    let space = st.group()?;
    space.SetOffset(v3(cx, cy))?;
    v.Children()?.InsertAtTop(&space)?;
    let reach = w.hypot(h) * 0.5;
    let tail = |c: u32| -> Result<CompositionLinearGradientBrush> {
        let b = st.c.CreateLinearGradientBrush()?;
        for (o, c) in [(0.0, rgb(c, 0.0)), (0.75, rgb(c, 0.75)), (1.0, rgb(0xFFFFFF, 1.0))] {
            b.ColorStops()?.Append(&st.c.CreateColorGradientStopWithOffsetAndColor(o, c)?)?;
        }
        Ok(b)
    };
    let tails = [tail(0x6FC8FF)?, tail(0xA98BFF)?, tail(0xFF8AC4)?, tail(accent)?];
    for i in 0..84 {
        // Le nombre d'or répartit les angles sans jamais former de motif.
        let (angle, z) = (i as f32 * 2.399_963, (i as f32 * 0.754_877_7).fract());
        let arm = st.group()?;
        arm.SetRotationAngle(angle)?;
        let depth = format!("Mod({z} - t.p + 20.0, 1.0)");
        if i % 2 == 0 {
            let (dot, _) = st.glow(0xCFE0FF, 0.9)?;
            dot.SetSize(v2(6.0 * k, 6.0 * k))?;
            st.bind(&dot, h!("Offset.X"), &format!("{} / ({depth} + 0.1)", reach * 0.12), now)?;
            st.bind(&dot, h!("Opacity"), &format!("0.7 * (1.0 - {depth})"), now)?;
            arm.Children()?.InsertAtTop(&dot)?;
        } else {
            let ray = st.c.CreateSpriteVisual()?;
            ray.SetSize(v2(reach * 0.34, (1.2 + (i % 5) as f32 * 0.5) * k))?;
            ray.SetBrush(&tails[i % 4])?;
            st.bind(&ray, h!("Offset.X"), &format!("{} / ({depth} + 0.1)", reach * 0.12), now)?;
            st.bind(&ray, h!("Scale.X"), &format!("t.v * (1.25 - {depth})"), now)?;
            st.bind(&ray, h!("Opacity"), &format!("0.75 * t.v * (1.0 - {depth})"), now)?;
            arm.Children()?.InsertAtTop(&ray)?;
        }
        space.Children()?.InsertAtTop(&arm)?;
    }

    // L'écran : il ne bouge pas, c'est ce qu'il montre qui change.
    let screen = st.group()?;
    screen.SetSize(v2(sw, sh))?;
    screen.SetCenterPoint(v3(sw / 2.0, sh / 2.0))?;
    screen.SetOffset(v3(x0, y0))?;
    v.Children()?.InsertAtTop(&screen)?;
    let (glass, shape) = (st.group()?, st.round()?);
    glass.SetSize(v2(sw, sh))?;
    st.shape(&shape, [0.0, 0.0, sw, sh], 14.0 * k, 0, Ease::Out);
    st.clip(&glass, &shape)?;
    screen.Children()?.InsertAtTop(&glass)?;
    let px = sw.min(900.0).round();
    let (mut punch, mut sweep, mut shine) = (vec![(0.0, 1.0)], vec![(0.0, -sw)], vec![(0.0, 0.0)]);
    for (i, data) in YEARS.iter().enumerate() {
        let (from, next) = (if i == 0 { 0.0 } else { cuts[i - 1] }, cuts[i]);
        let quick = (next - from).min(260.0);
        let (a0, a1) = (at(from), at(from + quick));
        let visible = |top: f32, soft: f32| {
            let mut l = vec![(0.0, if i == 0 { top } else { 0.0 })];
            if i > 0 {
                l.extend([(a0, 0.0), (at(from + soft).max(a0 + snap), top)]);
            }
            l.extend([(at(next + 160.0), top), (at(next + 160.0 + soft).max(at(next + 160.0) + snap), 0.0)]);
            l
        };
        let image = st.p.image_stream(&stream(data)?).ok_or(E_FAIL)?;
        let mut card = st.sprite()?;
        card.draw(&st, i.to_string(), 3.0, 2.0, px / 3.0, |q| q.image(&image, rect(0.0, 0.0, 3.0, 2.0), 1.0));
        let brush: CompositionSurfaceBrush = card.v.Brush()?.cast()?;
        brush.SetStretch(CompositionStretch::UniformToFill)?;

        let tiny = st.p.thumb(&stream(data)?, 18).ok_or(E_FAIL)?;
        let mut blob = st.sprite()?;
        blob.draw(&st, i.to_string(), 18.0, 12.0, 1.0, |q| q.image(&tiny, rect(0.0, 0.0, 18.0, 12.0), 1.0));
        let light = st.c.CreateMaskBrush()?;
        light.SetSource(&blob.v.Brush()?)?;
        light.SetMask(&halo)?;
        let g = st.c.CreateSpriteVisual()?;
        g.SetBrush(&light)?;
        g.SetSize(v2(gw, gh))?;
        g.SetOffset(v3(cx - gw / 2.0, cy - gh / 2.0))?;
        st.frames(&g, h!("Opacity"), &visible(0.62, 90.0), ms, None, false);
        room.Children()?.InsertAtTop(&g)?;

        // La nouvelle image claque en place ; ses copies, décalées, font le filé.
        for j in 0..5 {
            let g = st.c.CreateSpriteVisual()?;
            g.SetBrush(&brush)?;
            g.SetSize(v2(sw, sh))?;
            g.SetCenterPoint(v3(sw / 2.0, sh / 2.0))?;
            if j == 0 {
                st.frames(&g, h!("Opacity"), &visible(1.0, 0.0), ms, None, false);
            } else {
                g.SetOpacity(0.0)?;
                if i == 0 {
                    continue;
                }
                let way = if i % 2 == 0 { 1.0 } else { -1.0 } * sw * 0.02 * j as f32;
                st.frames(&g, h!("Opacity"), &[(0.0, 0.0), (a0, 0.0), (a0 + snap, 0.7 / (j + 1) as f32), (a1, 0.0), (1.0, 0.0)], ms, None, false);
                st.frames(&g, h!("Offset.X"), &[(0.0, way), (a0, way), (a1, 0.0), (1.0, 0.0)], ms, Some(Ease::Out), false);
            }
            if i > 0 {
                for axis in [h!("Scale.X"), h!("Scale.Y")] {
                    st.frames(&g, axis, &[(0.0, 1.06), (a0, 1.06), (a1, 1.0), (1.0, 1.0)], ms, Some(Ease::Out), false);
                }
            }
            glass.Children()?.InsertAtTop(&g)?;
        }
        if i > 0 {
            punch.extend([(a0, 1.0), (a0 + snap, 1.014), (a1 - snap, 1.0)]);
            sweep.extend([(a0, -sw), (a1 - snap * 2.0, sw), (a1 - snap, -sw)]);
            shine.extend([(a0, 0.0), (a0 + snap, 0.5), (a1 - snap * 2.0, 0.0)]);
        }
    }
    for list in [&mut punch, &mut sweep, &mut shine] {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        list.dedup_by(|a, b| a.0 <= b.0);
    }
    for axis in [h!("Scale.X"), h!("Scale.Y")] {
        st.frames(&screen, axis, &punch, ms, None, false);
    }
    // Un reflet balaie la vitre à chaque changement.
    let gleam = st.c.CreateSpriteVisual()?;
    let b = st.c.CreateLinearGradientBrush()?;
    b.SetEndPoint(v2(1.0, 0.35))?;
    for (o, alpha) in [(0.3, 0.0), (0.5, 0.6), (0.7, 0.0)] {
        b.ColorStops()?.Append(&st.c.CreateColorGradientStopWithOffsetAndColor(o, rgb(0xFFFFFF, alpha))?)?;
    }
    gleam.SetBrush(&b)?;
    gleam.SetSize(v2(sw, sh))?;
    st.frames(&gleam, h!("Offset.X"), &sweep, ms, None, false);
    st.frames(&gleam, h!("Opacity"), &shine, ms, None, false);
    glass.Children()?.InsertAtTop(&gleam)?;
    // Le fin liseré de la vitre.
    let (edge, line) = (st.c.CreateShapeVisual()?, st.round()?);
    edge.SetSize(v2(sw + 4.0, sh + 4.0))?;
    edge.SetOffset(v3(-2.0, -2.0))?;
    st.shape(&line, [1.0, 1.0, sw + 2.0, sh + 2.0], 15.0 * k, 0, Ease::Out);
    let stroke = st.c.CreateSpriteShapeWithGeometry(&line)?;
    stroke.SetStrokeBrush(&st.c.CreateColorBrushWithColor(rgb(0xFFFFFF, 0.28))?)?;
    stroke.SetStrokeThickness(1.5 * k)?;
    edge.Shapes()?.Append(&stroke)?;
    screen.Children()?.InsertAtTop(&edge)?;

    // Le compteur : ses bords s'estompent, et ses chiffres laissent une traînée.
    let dw = st.p.measure("0", &st.p.year).ceil();
    let inner = st.group()?;
    inner.SetSize(v2(dw * 4.0, dh))?;
    let strip = |text: &str, cells: f32| -> Result<CompositionBrush> {
        let mut s = st.sprite()?;
        s.draw(&st, text.into(), dw * cells, dh * text.lines().count() as f32, k, |q| {
            for (i, l) in text.lines().enumerate() {
                let y = i as f32 * dh;
                q.write(l, &q.year, rect(0.0, y, dw * cells, y + dh), 0xFFFFFF, 1.0);
            }
        });
        s.v.Brush()
    };
    let units = (0..=20).map(|i| (i % 10).to_string()).collect::<Vec<_>>().join("\n");
    let still = st.c.CreateSpriteVisual()?;
    still.SetBrush(&strip("20", 2.0)?)?;
    still.SetSize(v2(dw * 2.0, dh))?;
    inner.Children()?.InsertAtTop(&still)?;
    for (brush, x, rows, name) in [(strip("2\n3\n4", 1.0)?, 2.0, 3.0, "d"), (strip(&units, 1.0)?, 3.0, 21.0, "u")] {
        for (i, t) in clocks.iter().enumerate() {
            let g = st.c.CreateSpriteVisual()?;
            g.SetBrush(&brush)?;
            g.SetSize(v2(dw, dh * rows))?;
            g.SetOffset(v3(dw * x, 0.0))?;
            st.bind(&g, h!("Offset.Y"), &format!("t.{name} * {}", -dh), t)?;
            let fast = if i == 0 { "(1.0 - 0.6 * t.v)".into() } else { format!("{}", 1.0 / (i + 1) as f32) };
            st.bind(&g, h!("Opacity"), &fast, t)?;
            inner.Children()?.InsertAtTop(&g)?;
        }
    }
    let view = st.c.CreateVisualSurface()?;
    view.SetSourceVisual(&inner)?;
    view.SetSourceSize(v2(dw * 4.0, dh))?;
    let source = st.c.CreateSurfaceBrushWithSurface(&view)?;
    source.SetStretch(CompositionStretch::Fill)?;
    let soft = st.c.CreateLinearGradientBrush()?;
    soft.SetEndPoint(v2(0.0, 1.0))?;
    for (o, alpha) in [(0.02, 0.0), (0.26, 1.0), (0.74, 1.0), (0.98, 0.0)] {
        soft.ColorStops()?.Append(&st.c.CreateColorGradientStopWithOffsetAndColor(o, rgb(0xFFFFFF, alpha))?)?;
    }
    let masked = st.c.CreateMaskBrush()?;
    masked.SetSource(&source)?;
    masked.SetMask(&soft)?;
    let digits = st.c.CreateSpriteVisual()?;
    digits.SetBrush(&masked)?;
    let (nw, nh) = (dw * 4.0 * k, dh * k);
    digits.SetSize(v2(nw, nh))?;
    digits.SetCenterPoint(v3(nw / 2.0, nh / 2.0))?;
    let under = y0 + sh;
    digits.SetOffset(v3(((w - nw) / 2.0).round(), (under + (h - under - nh) / 2.0).round()))?;
    st.frames(&digits, h!("Opacity"), &[(0.0, 0.0), (at(250.0), 1.0), (at(end + HOLD), 1.0), (at(end + HOLD + 350.0), 0.0), (1.0, 0.0)], ms, None, false);
    for axis in [h!("Scale.X"), h!("Scale.Y")] {
        st.frames(&digits, axis, &[(0.0, 1.0), (at(end), 1.0), (at(end + 130.0), 1.18), (at(end + 520.0), 1.08), (1.0, 1.1)], ms, Some(Ease::Out), false);
    }

    // L'arrivée : un souffle de lumière derrière l'écran.
    let d = w.max(h) * 1.6;
    let (burst, _) = st.glow(mix(accent, 0xFFFFFF, 0.45), 1.0)?;
    burst.SetSize(v2(d, d))?;
    burst.SetCenterPoint(v3(d / 2.0, d / 2.0))?;
    burst.SetOffset(v3(cx - d / 2.0, cy - d / 2.0))?;
    for axis in [h!("Scale.X"), h!("Scale.Y")] {
        st.frames(&burst, axis, &[(0.0, 0.5), (at(end), 0.5), (at(end + 700.0), 1.2), (1.0, 1.3)], ms, Some(Ease::Out), false);
    }
    st.frames(&burst, h!("Opacity"), &[(0.0, 0.0), (at(end), 0.0), (at(end + 40.0), 1.0), (at(end + HOLD), 0.5), (1.0, 0.2)], ms, None, false);
    room.Children()?.InsertAtTop(&burst)?;
    v.Children()?.InsertAtTop(&digits)?;

    st.trim();
    // Sous la vraie interface : en 2040, c'est elle que l'écran montre.
    f.root.Children()?.InsertAtBottom(&v)?;
    f.emerge(&[x0, y0, small, 14.0 * k], &[at(end), at(end) + snap, at(end + HOLD), at(end + HOLD + ZOOM)], ms)?;
    unsafe {
        SetTimer(Some(a.hwnd), TIMER, ms, None);
    }
    f.intro = Some(Intro { v, kind: Kind::Film { size: (c.right, c.bottom), _clocks: clocks }, sound: Sound::Off });
    Ok(())
}

pub fn finish() {
    let was = scene(|f, a| {
        unsafe {
            let _ = KillTimer(Some(a.hwnd), TIMER);
        }
        let i = f.intro.take()?;
        f.st.fade(&i.v, 0.0, 420);
        f.arrive();
        f.leave(i.v);
        f.coach = Some(Instant::now());
        Some(())
    });
    if was.flatten().is_some() {
        crate::futur::layout(300);
        crate::tabs::focus_field();
    }
}

pub fn is_timer(id: usize) -> bool {
    id == TIMER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annees_de_plus_en_plus_vite() {
        let c = cuts();
        assert!((1..20).all(|i| gap(&c, i) <= gap(&c, i - 1) + 0.1 && gap(&c, i) >= FASTEST - 0.1));
        assert_eq!((years(&c, 0.0), years(&c, 99_999.0)), (0.0, 20.0));
        // Entre deux changements, le compteur montre une année entière.
        assert_eq!(years(&c, c[2] + gap(&c, 3) / 2.0), 3.0);
        assert!((3500.0..6000.0).contains(&arrival()));
    }

    /// Écrit la bande-son pour l'écouter ou l'analyser hors de l'application.
    #[test]
    fn bande_son() {
        let wav = son::render(&cues());
        let all: Vec<f32> = wav[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0).collect();
        let level = |from: f32, to: f32| {
            let s = &all[(from * 88_200.0) as usize..(to * 88_200.0) as usize];
            (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
        };
        let hit = arrival() / 1000.0;
        assert!(all.iter().all(|x| x.abs() < 0.95) && level(0.0, 6.0) > 0.01);
        assert!(level(hit - 0.8, hit - 0.2) > 1.3 * level(1.0, 1.6) && level(hit, hit + 0.2) > 2.0 * level(hit - 0.05, hit));
        if let Some(p) = std::env::var_os("OPTIMIUM_SON") {
            std::fs::write(p, wav).unwrap();
        }
    }
}
