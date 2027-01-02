//! Mode futur : ni onglets ni barre. Une capsule de verre, des pages vivantes autour.
//!
//! Chaque page est une carte du compositeur : on la rétrécit, on la pousse ou on la range sans la
//! recharger. `arrange` décide de la place de chaque chose, `refresh` de ce qui est dessiné.
use crate::{
    client, config,
    intro::Intro,
    lang::{T, t},
    panel, stage,
    stage::{Ease, Sprite, Stage, rgb, v2},
    state::*,
    store, tabs,
    touches::{self, Cmd, Item},
    ui::*,
    web,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use webview2_com::{ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    UI::Composition::{Desktop::DesktopWindowTarget, *},
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Gdi::ScreenToClient},
        System::{Com::IStream, Threading::GetCurrentThreadId},
        UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface, PCWSTR, Result, h},
};

/// Bande du haut des pages natives, où vit la capsule. Une page web, elle, prend toute la hauteur.
pub const BAND: f32 = 48.0;
/// Au-dessus d'une page web : hauteur par laquelle on attrape la fenêtre quand la capsule est sortie.
const GRAB: f32 = 40.0;
/// La souris appelle la capsule en arrivant aussi près du haut.
const CALL: f32 = 12.0;
const GRIP: f32 = 64.0;
const PILL: f32 = 32.0;
const FIELD: f32 = 56.0;
const ROW: f32 = 44.0;
const ACT: f32 = 42.0;
/// Largeur de la boîte qui contient la capsule, quelle que soit sa forme.
const BOX: f32 = 760.0;
const LABEL: f32 = 34.0;
const CAPS: f32 = 138.0;
const TOP_W: f32 = 84.0;
const GAP: f32 = 4.0;
const SETTLE: usize = 71;
const BLINK: usize = 72;
const TUCK: usize = 73;
const WONDER: usize = 75;
const MS: u32 = 420;

struct Bg {
    base: [CompositionColorGradientStop; 2],
    glows: [(SpriteVisual, [CompositionColorGradientStop; 2]); 2],
    shown: (u32, bool),
}

struct Pill {
    v: ContainerVisual,
    glass: SpriteVisual,
    /// Fond, contour, lueur de chargement et découpe partagent la même forme.
    geo: [CompositionRoundedRectangleGeometry; 4],
    fill: [CompositionColorGradientStop; 2],
    line: CompositionColorBrush,
    ring: CompositionSpriteShape,
    ring_color: CompositionColorBrush,
    at: [f32; 4],
    loading: bool,
}

/// Place d'une carte, en pixels réels : position, échelle, taille visible, arrondi, opacité.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Spot {
    x: f32,
    y: f32,
    k: f32,
    w: f32,
    h: f32,
    r: f32,
    a: f32,
}

struct Card {
    v: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    face: CompositionColorBrush,
    tile: Sprite,
    shot: Sprite,
    /// Image de la page plus haute que large : hauteur pour une largeur de 1.
    ratio: f32,
    web: ContainerVisual,
    label: Sprite,
    linked: bool,
    /// Le moteur dessine cette page en ce moment.
    live: bool,
    leaving: bool,
    at: Option<Spot>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Split {
    left: u32,
    right: u32,
    ratio: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Peek,
    Side(bool),
    Space,
}
struct Pull {
    from: (i32, i32),
    moving: bool,
    other: Option<u32>,
    zone: Zone,
}
struct Carry {
    id: u32,
    from: (i32, i32),
    moving: bool,
}

/// La page cache la souris, d'après le moteur. Il oublie pourtant d'annoncer le changement suivant :
/// tant que la souris bouge, on demande donc à la page le curseur qu'elle veut.
struct Ghost {
    page: u32,
    /// Curseur réellement voulu, 0 s'il est bien caché.
    shown: u32,
    asked: Option<Instant>,
    moved: Instant,
}

pub struct Futur {
    pub st: std::rc::Rc<Stage>,
    _target: DesktopWindowTarget,
    pub root: ContainerVisual,
    ui: ContainerVisual,
    bg: Bg,
    cards: ContainerVisual,
    map: HashMap<u32, Card>,
    dying: Vec<(ContainerVisual, SpriteVisual)>,
    /// Choix de l'interface, qui finit de s'effacer.
    veil: Option<(ContainerVisual, Instant)>,
    labels: ContainerVisual,
    sheet: Sprite,
    scrim: SpriteVisual,
    tops: Sprite,
    pill: Pill,
    idle: Sprite,
    tools: Sprite,
    body: Sprite,
    caret: SpriteVisual,
    /// Curseur de la recherche des pages natives, en pixels de l'écran.
    find_caret: SpriteVisual,
    caps: Sprite,
    /// Trait qui reste quand la capsule est rangée.
    grip: Sprite,
    /// Voile sous la capsule et les boutons, pour les lire sur n'importe quelle page.
    shade: SpriteVisual,
    shade_ink: [CompositionColorGradientStop; 2],
    divider: Sprite,
    hint: Sprite,
    /// Le champ est déplié au-dessus de la page.
    pub open: bool,
    /// Toutes les pages sont visibles.
    pub space: bool,
    more: bool,
    over: bool,
    /// La souris a appelé la capsule et les boutons de la fenêtre.
    bar: bool,
    /// La souris est encore assez près pour qu'ils restent.
    near: bool,
    /// La capsule se montre un instant : on vient de changer de site.
    flash: bool,
    told: (u32, String),
    scroll: f32,
    tall: f32,
    split: Option<Split>,
    pull: Option<Pull>,
    carry: Option<Carry>,
    slide: Option<(i32, bool)>,
    selecting: bool,
    zones: Vec<(Hit, D2D_RECT_F)>,
    cells: Vec<(u32, D2D_RECT_F)>,
    size: (i32, i32),
    view: f32,
    sel: (u32, u32),
    /// Ce que le clavier désigne, et où était la souris à ce moment.
    mark: Option<Hit>,
    still: (i32, i32),
    tints: HashMap<String, Option<u32>>,
    /// Page qui reçoit la souris tant qu'un bouton est tenu.
    held: Option<u32>,
    ghost: Option<Ghost>,
    down: Option<(Instant, u32, (i32, i32))>,
    pub coach: Option<Instant>,
    pub intro: Option<Intro>,
}

/// Exécute `f` avec la scène de la fenêtre en cours, si elle est en mode futur.
pub fn scene<R>(f: impl FnOnce(&mut Futur, &mut App) -> R) -> Option<R> {
    with(|a| {
        let mut s = a.fut.take()?;
        let r = f(&mut s, a);
        a.fut = Some(s);
        Some(r)
    })
    .flatten()
}
pub fn on() -> bool {
    with(|a| a.futur) == Some(true)
}
pub fn in_space() -> bool {
    scene(|f, _| f.space) == Some(true)
}

// ---------------------------------------------------------------- création

fn pill(st: &Stage) -> Result<Pill> {
    let v = st.group()?;
    v.SetSize(v2(BOX, 900.0))?;
    let geo = [st.round()?, st.round()?, st.round()?, st.round()?];
    let glass = st.glass(22.0)?;
    glass.SetSize(v2(BOX, 900.0))?;
    v.Children()?.InsertAtTop(&glass)?;
    let shape = st.c.CreateShapeVisual()?;
    shape.SetSize(v2(BOX, 900.0))?;
    let brush = st.c.CreateLinearGradientBrush()?;
    brush.SetEndPoint(v2(0.0, 1.0))?;
    let clear = rgb(0, 0.0);
    let fill = [
        st.c.CreateColorGradientStopWithOffsetAndColor(0.0, clear)?,
        st.c.CreateColorGradientStopWithOffsetAndColor(1.0, clear)?,
    ];
    brush.ColorStops()?.Append(&fill[0])?;
    brush.ColorStops()?.Append(&fill[1])?;
    let (line, ring_color) = (st.c.CreateColorBrushWithColor(clear)?, st.c.CreateColorBrushWithColor(clear)?);
    let back = st.c.CreateSpriteShapeWithGeometry(&geo[0])?;
    back.SetFillBrush(&brush)?;
    let edge = st.c.CreateSpriteShapeWithGeometry(&geo[1])?;
    edge.SetStrokeBrush(&line)?;
    edge.SetStrokeThickness(1.5)?;
    let ring = st.c.CreateSpriteShapeWithGeometry(&geo[2])?;
    ring.SetStrokeBrush(&ring_color)?;
    ring.SetStrokeThickness(4.0)?;
    for s in [&back, &edge, &ring] {
        shape.Shapes()?.Append(s)?;
    }
    v.Children()?.InsertAtTop(&shape)?;
    st.clip(&v, &geo[3])?;
    Ok(Pill { v, glass, geo, fill, line, ring, ring_color, at: [0.0; 4], loading: false })
}

impl Futur {
    pub fn new(h: HWND, scale: f32) -> Option<Self> {
        let st = stage::stage()?;
        let made = (|| -> Result<Self> {
            let (target, root) = st.target(h)?;
            let full = v2(1.0, 1.0);
            let clear = rgb(0, 0.0);
            let base = [
                st.c.CreateColorGradientStopWithOffsetAndColor(0.0, clear)?,
                st.c.CreateColorGradientStopWithOffsetAndColor(1.0, clear)?,
            ];
            let b = st.c.CreateLinearGradientBrush()?;
            b.SetEndPoint(full)?;
            b.ColorStops()?.Append(&base[0])?;
            b.ColorStops()?.Append(&base[1])?;
            let back = st.c.CreateSpriteVisual()?;
            back.SetRelativeSizeAdjustment(full)?;
            back.SetBrush(&b)?;
            let glows = [st.glow(0, 0.0)?, st.glow(0, 0.0)?];
            let (cards, labels, ui) = (st.group()?, st.group()?, st.group()?);
            ui.SetScale(windows_numerics::Vector3 { X: scale, Y: scale, Z: 1.0 })?;
            let (scrim, _) = st.flat(rgb(0x05070B, 1.0))?;
            scrim.SetRelativeSizeAdjustment(full)?;
            scrim.SetOpacity(0.0)?;
            let sheet = st.sprite()?;
            sheet.v.SetOpacity(0.0)?;
            let world = st.group()?;
            world.SetRelativeSizeAdjustment(full)?;
            root.Children()?.InsertAtTop(&world)?;
            let top = world.Children()?;
            for v in [back.cast::<Visual>()?, glows[0].0.cast()?, glows[1].0.cast()?, cards.cast()?, sheet.v.cast()?, scrim.cast()?, ui.cast()?] {
                top.InsertAtTop(&v)?;
            }
            let (find_caret, _) = st.flat(rgb(0xFFFFFF, 1.0))?;
            find_caret.SetOpacity(0.0)?;
            sheet.v.Children()?.InsertAtTop(&find_caret)?;
            let pill = pill(&st)?;
            let (idle, tools, body) = (st.sprite()?, st.sprite()?, st.sprite()?);
            let (tops, caps, divider, hint) = (st.sprite()?, st.sprite()?, st.sprite()?, st.sprite()?);
            let (caret, _) = st.flat(rgb(0xFFFFFF, 1.0))?;
            caret.SetSize(v2(2.0, 24.0))?;
            for v in [&idle.v, &tools.v, &body.v, &caret] {
                v.SetOpacity(0.0)?;
                pill.v.Children()?.InsertAtTop(v)?;
            }
            for v in [&tops.v, &divider.v, &hint.v] {
                v.SetOpacity(0.0)?;
            }
            let u = ui.Children()?;
            let grip = st.sprite()?;
            grip.v.SetOpacity(0.0)?;
            let shade_ink = [
                st.c.CreateColorGradientStopWithOffsetAndColor(0.0, clear)?,
                st.c.CreateColorGradientStopWithOffsetAndColor(1.0, clear)?,
            ];
            let b = st.c.CreateLinearGradientBrush()?;
            b.SetEndPoint(v2(0.0, 1.0))?;
            b.ColorStops()?.Append(&shade_ink[0])?;
            b.ColorStops()?.Append(&shade_ink[1])?;
            let shade = st.c.CreateSpriteVisual()?;
            shade.SetBrush(&b)?;
            shade.SetOpacity(0.0)?;
            for v in [shade.cast::<Visual>()?, labels.cast()?, tops.v.cast()?, divider.v.cast()?, grip.v.cast()?, caps.v.cast()?, hint.v.cast()?, pill.v.cast()?] {
                u.InsertAtTop(&v)?;
            }
            Ok(Self {
                st: st.clone(),
                _target: target,
                root,
                ui,
                bg: Bg { base, glows, shown: (1, false) },
                cards,
                map: HashMap::new(),
                dying: vec![],
                veil: None,
                labels,
                sheet,
                scrim,
                tops,
                pill,
                idle,
                tools,
                body,
                caret,
                find_caret,
                caps,
                grip,
                shade,
                shade_ink,
                divider,
                hint,
                open: false,
                space: false,
                more: false,
                over: false,
                bar: false,
                near: false,
                flash: false,
                told: (0, String::new()),
                scroll: 0.0,
                tall: 0.0,
                split: None,
                pull: None,
                carry: None,
                slide: None,
                selecting: false,
                ghost: None,
                zones: vec![],
                cells: vec![],
                size: (0, 0),
                view: 0.0,
                sel: (0, 0),
                mark: None,
                still: (0, 0),
                tints: HashMap::new(),
                held: None,
                down: None,
                coach: None,
                intro: None,
            })
        })();
        made.map_err(|e| crate::mark(&format!("mode futur : {e}"))).ok()
    }
}

fn card(st: &Stage, cards: &ContainerVisual, labels: &ContainerVisual) -> Result<Card> {
    let (v, web, clip) = (st.group()?, st.group()?, st.round()?);
    let (back, face) = st.flat(rgb(0, 0.0))?;
    back.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
    let (tile, shot, label) = (st.sprite()?, st.sprite()?, st.sprite()?);
    for x in [back.cast::<Visual>()?, tile.v.cast()?, shot.v.cast()?, web.cast()?] {
        v.Children()?.InsertAtTop(&x)?;
    }
    st.clip(&v, &clip)?;
    v.SetOpacity(0.0)?;
    label.v.SetOpacity(0.0)?;
    cards.Children()?.InsertAtTop(&v)?;
    labels.Children()?.InsertAtTop(&label.v)?;
    Ok(Card { v, clip, face, tile, shot, ratio: 1.0, web, label, linked: false, live: false, leaving: false, at: None })
}

// ---------------------------------------------------------------- places

/// Place des cartes : une grille stable, dans l'ordre des pages, qui défile quand elle déborde.
fn cells(n: usize, w: f32, h: f32, top: f32, aspect: f32) -> (Vec<D2D_RECT_F>, f32) {
    if n == 0 {
        return (vec![], 0.0);
    }
    let gap = 24.0;
    let room = w - 64.0;
    let cols = n.min(5).min((((room + gap) / (232.0 + gap)) as usize).max(1));
    let mut cw = ((room - (cols - 1) as f32 * gap) / cols as f32).min(if n < 3 { 460.0 } else { 400.0 });
    if n <= cols {
        // Une seule rangée : elle doit tenir en hauteur.
        cw = cw.min(((h - top - LABEL - 40.0) / aspect).max(160.0));
    }
    let (ch, rows) = (cw * aspect, n.div_ceil(cols));
    let all = rows as f32 * (ch + LABEL + gap) - gap;
    let y0 = top + ((h - top - 24.0 - all) * 0.4).max(0.0);
    let list = (0..n).map(|i| {
        let (r, c) = (i / cols, i % cols);
        let in_row = if r + 1 == rows && rows == 1 { n } else { cols };
        let x = (w - in_row as f32 * (cw + gap) + gap) / 2.0 + c as f32 * (cw + gap);
        let y = y0 + r as f32 * (ch + LABEL + gap);
        rect(x.round(), y.round(), (x + cw).round(), (y + ch).round())
    });
    (list.collect(), (y0 + all + 32.0 - h).max(0.0))
}

fn logical(a: &App) -> (f32, f32) {
    let c = client(a.hwnd);
    (c.right as f32 / a.scale, c.bottom as f32 / a.scale)
}
/// Place d'une page pleine, en pixels logiques : toute la fenêtre, sans marge ni contour.
fn page_area(a: &App) -> D2D_RECT_F {
    let (w, h) = logical(a);
    rect(0.0, 0.0, w, h)
}
fn halves(r: D2D_RECT_F, ratio: f32) -> (D2D_RECT_F, D2D_RECT_F) {
    let m = (r.left + (r.right - r.left) * ratio).round();
    (rect(r.left, r.top, m - GAP / 2.0, r.bottom), rect(m + GAP / 2.0, r.top, r.right, r.bottom))
}
fn blank(a: &App) -> bool {
    a.tabs.get(a.active_index()).is_none_or(|t| t.url.is_empty())
}
fn shown(f: &Futur, a: &App) -> Vec<u32> {
    let mut v = vec![];
    if a.tabs.iter().any(|t| t.id == a.active && t.shows_page()) {
        v.push(a.active);
    }
    if let Some(s) = f.split {
        v.extend([s.left, s.right]);
    }
    if let Some(Pull { moving: true, other: Some(o), .. }) = f.pull {
        v.push(o);
    }
    v
}
/// Page regardée juste avant celle-ci.
pub fn previous(a: &App) -> Option<u32> {
    a.tabs.iter().filter(|t| t.id != a.active && !t.url.is_empty()).max_by_key(|t| t.seen).map(|t| t.id)
}

impl Futur {
    /// Laisse un élément s'effacer avant de le retirer de la scène.
    pub fn leave(&mut self, v: ContainerVisual) {
        self.veil = Some((v, Instant::now()));
    }
    /// Désigne un élément au clavier, ou plus rien. Il prend l'aspect du survol.
    fn point(&mut self, a: &mut App, h: Option<Hit>) {
        if h.is_some() || self.mark.is_some() {
            a.hover = h.unwrap_or(Hit::None);
        }
        self.mark = h;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.still = (p.x, p.y);
    }
    fn is_space(&self, a: &App) -> bool {
        self.space || blank(a)
    }
    /// Le champ occupe la capsule.
    fn is_field(&self, a: &App) -> bool {
        self.open || self.is_space(a)
    }
    /// Les boutons de la fenêtre sont là, et le haut de la page sert à la déplacer.
    fn bar_up(&self, a: &App) -> bool {
        self.bar || a.page.is_some() || self.is_field(a) || self.intro.is_some()
    }
    /// La capsule est sortie.
    fn pill_up(&self, a: &App) -> bool {
        self.bar_up(a) || self.flash || self.over || self.pull.is_some() || self.coach.is_some()
    }
    /// Commandes de la capsule ; les plus rares se trouvent en tapant leur nom.
    fn acts(&self, a: &App, s: &Shared) -> Vec<Item> {
        let space = self.is_space(a);
        let rare = |c: Cmd| matches!(c, Cmd::Links | Cmd::Tabs | Cmd::Mute | Cmd::Extensions | Cmd::Clear | Cmd::Shortcuts);
        let page = |c: Cmd| matches!(c, Cmd::Space | Cmd::Find | Cmd::Print | Cmd::Side);
        touches::all(a, s).into_iter().filter(|i| !rare(i.cmd) && !(space && page(i.cmd))).collect()
    }
    fn body_rows(&self, a: &App, s: &Shared) -> (usize, usize) {
        if !a.sugg.is_empty() || a.tabs_only {
            return (a.sugg.len(), 0);
        }
        let acts = if self.more || (self.open && !self.is_space(a)) { self.acts(a, s).len() } else { 0 };
        (0, acts)
    }
    /// Taille de la capsule selon ce qu'elle montre.
    fn pill_size(&self, a: &App, s: &Shared, w: f32) -> (f32, f32) {
        if self.is_field(a) && self.pull.is_none() {
            let (sugg, acts) = self.body_rows(a, s);
            let pw = 620.0f32.min(w - 32.0);
            let two = pw >= 460.0;
            let rows = if sugg > 0 { sugg as f32 * ROW } else { (if two { acts.div_ceil(2) } else { acts }) as f32 * ACT };
            return (pw, FIELD + if rows > 0.0 { rows + 16.0 } else { 0.0 });
        }
        if self.over && self.pull.is_none() {
            return (self.tool_width(a, s).min(w - 2.0 * CAPS - 8.0).max(200.0), PILL + 4.0);
        }
        (self.label_width(a, s).min(w - 2.0 * CAPS - 8.0).max(120.0), PILL)
    }
    fn caption(&self, a: &App) -> (String, Option<&'static str>) {
        if let Some(p) = self.pull.as_ref().filter(|p| p.moving) {
            let k = match p.zone {
                Zone::Peek => T::ReleaseBack,
                Zone::Side(_) => T::SideBySide,
                Zone::Space => T::AllPages,
            };
            return (t(k).into(), Some(match p.zone {
                Zone::Peek => "\u{E72B}",
                Zone::Side(_) => "\u{F57E}",
                Zone::Space => "\u{F0E2}",
            }));
        }
        let Some(tab) = a.tabs.get(a.active_index()) else { return (String::new(), None) };
        if !tab.shows_page() {
            let g = match tab.url.as_str() {
                HISTORY => "\u{E81C}",
                FAVORITES => "\u{E734}",
                _ => "\u{E713}",
            };
            return (tab.label().into(), Some(g));
        }
        let host = store::bare_host(&tab.url);
        (if host.is_empty() { tab.label().into() } else { host.to_string() }, None)
    }
    fn signs(&self, a: &App) -> String {
        let Some(t) = a.tabs.get(a.active_index()).filter(|t| t.shows_page()) else { return String::new() };
        let mut s = String::new();
        if t.url.starts_with("http://") && !["localhost", "127.0.0.1"].contains(&config::host(&t.url).split(':').next().unwrap_or("")) {
            s.push('\u{E7BA}');
        }
        if t.sound {
            s.push(if t.muted { '\u{E74F}' } else { '\u{E767}' });
        }
        s
    }
    fn label_width(&self, a: &App, _: &Shared) -> f32 {
        let text = self.caption(a).0;
        let signs = if self.pull.is_some() { 0 } else { self.signs(a).chars().count() };
        14.0 + 24.0 + self.st.p.width(&text).min(260.0) + 20.0 * signs as f32 + 16.0
    }
    fn tool_width(&self, a: &App, s: &Shared) -> f32 {
        let page = a.tabs.get(a.active_index()).is_some_and(Tab::shows_page);
        let exts = if a.private { 0 } else { s.exts.len() };
        let zoom = if a.tabs.get(a.active_index()).and_then(Tab::zoomed).is_some() { 50.0 } else { 0.0 };
        let right = if page { 3 + exts } else { 1 };
        4.0 + 68.0 + self.label_width(a, s) + zoom + 34.0 * right as f32 + 4.0
    }

    /// Calcule où se trouve chaque bouton de la capsule, en pixels logiques de la fenêtre.
    fn place_zones(&mut self, a: &App, s: &Shared, w: f32, x: f32, y: f32, pw: f32, ph: f32) {
        let mut z = vec![];
        if !self.pill_up(a) {
            // Rangée : le haut de la page reste à la page.
        } else if self.is_field(a) {
            z.push((Hit::More, rect(x + pw - 48.0, y + 8.0, x + pw - 8.0, y + 48.0)));
            z.push((Hit::Entry, rect(x, y, x + pw - 48.0, y + FIELD)));
            let (sugg, acts) = self.body_rows(a, s);
            let y0 = y + FIELD + 4.0;
            for i in 0..sugg {
                z.push((Hit::Sugg(i), rect(x + 8.0, y0 + i as f32 * ROW, x + pw - 8.0, y0 + (i + 1) as f32 * ROW)));
            }
            let two = pw >= 460.0;
            for i in 0..acts {
                let (c, r) = if two { (i % 2, i / 2) } else { (0, i) };
                let cw = (pw - 16.0) / if two { 2.0 } else { 1.0 };
                let (l, t) = (x + 8.0 + c as f32 * cw, y0 + r as f32 * ACT);
                z.push((Hit::Act(i), rect(l, t, l + cw, t + ACT)));
            }
            z.push((Hit::Nothing, rect(x, y, x + pw, y + ph)));
        } else {
            if self.over {
                let tab = a.tabs.get(a.active_index());
                let page = tab.is_some_and(Tab::shows_page);
                let (t, b) = (y + 2.0, y + ph - 2.0);
                z.push((Hit::Back, rect(x + 4.0, t, x + 36.0, b)));
                z.push((Hit::Forward, rect(x + 38.0, t, x + 70.0, b)));
                let mut r = x + pw - 4.0;
                let mut add = |h: Hit, w: f32| {
                    z.push((h, rect(r - w, t, r, b)));
                    r -= w + 2.0;
                };
                add(Hit::Space, 32.0);
                if page {
                    for i in (0..if a.private { 0 } else { s.exts.len() }).rev() {
                        add(Hit::Ext(i), 32.0);
                    }
                    add(Hit::Star, 32.0);
                    add(Hit::Reload, 32.0);
                    if tab.and_then(Tab::zoomed).is_some() {
                        add(Hit::Zoom, 48.0);
                    }
                    z.push((Hit::Lock, rect(x + 76.0, t, x + 106.0, b)));
                }
            }
            z.push((Hit::Address, rect(x, 0.0, x + pw, y + ph + 2.0)));
        }
        if a.fullscreen.is_none() && self.bar_up(a) {
            for (i, h) in [Hit::Min, Hit::Max, Hit::Close].into_iter().enumerate() {
                let l = w - CAPS + i as f32 * CAPS / 3.0;
                z.insert(0, (h, rect(l, 0.0, l + CAPS / 3.0, 34.0)));
            }
        }
        if self.is_space(a) && a.sugg.is_empty() && !self.more {
            let (n, y) = self.tops_at(a, s, w);
            let x0 = (w - n as f32 * TOP_W) / 2.0;
            for i in 0..n {
                z.push((Hit::Top(i), rect(x0 + i as f32 * TOP_W, y, x0 + (i + 1) as f32 * TOP_W, y + 86.0)));
            }
        }
        if let (Some(sp), false) = (self.split, self.is_space(a)) {
            let r = page_area(a);
            let m = r.left + (r.right - r.left) * sp.ratio;
            z.push((Hit::Divider, rect(m - 7.0, r.top, m + 7.0, r.bottom)));
        }
        self.zones = z;
    }

    fn count(a: &App) -> usize {
        a.tabs.iter().filter(|t| !t.url.is_empty()).count()
    }
    fn field_y(&self, a: &App) -> f32 {
        let (_, h) = logical(a);
        match self.is_space(a) {
            true if Self::count(a) == 0 => (h * 0.3).round().max(BAND + 8.0),
            true => 20.0,
            false => 8.0,
        }
    }
    fn tops_at(&self, a: &App, s: &Shared, w: f32) -> (usize, f32) {
        let n = if a.private { 0 } else { s.tops().min(((w - 32.0) / TOP_W) as usize) };
        (n, self.field_y(a) + FIELD + 22.0 - self.scroll)
    }

    // ------------------------------------------------------------ mise en place

    /// Range toute la scène ; `ms` est la durée du mouvement, nulle pendant un redimensionnement.
    pub fn arrange(&mut self, a: &mut App, s: &Shared, ms: u32) {
        let st = self.st.clone();
        let (w, h) = logical(a);
        let (k, c) = (a.scale, client(a.hwnd));
        let fresh = self.size != (c.right, c.bottom);
        self.size = (c.right, c.bottom);
        let ms = if fresh { 0 } else { ms };
        self.sync(a);
        let (space, full) = (self.is_space(a), a.fullscreen.is_some());
        if full {
            self.open = false;
        }

        // Cartes.
        let area = page_area(a);
        let px = |r: D2D_RECT_F| rect((r.left * k).round(), (r.top * k).round(), (r.right * k).round(), (r.bottom * k).round());
        let (pw, ph) = ((area.right - area.left).max(1.0), (area.bottom - area.top).max(1.0));
        let aspect = (ph / pw).clamp(0.5, 0.72);
        let ids: Vec<u32> = a.tabs.iter().filter(|t| !t.url.is_empty()).map(|t| t.id).collect();
        let (n_tops, ty) = self.tops_at(a, s, w);
        let top = if n_tops > 0 { ty + self.scroll + 86.0 + 22.0 } else { self.field_y(a) + FIELD + 26.0 };
        let (list, over) = cells(ids.len(), w, h, top, aspect);
        self.tall = over;
        self.scroll = if space { self.scroll.clamp(0.0, over) } else { 0.0 };
        let at = |r: &D2D_RECT_F| rect(r.left, r.top - self.scroll, r.right, r.bottom - self.scroll);
        self.cells = ids.iter().copied().zip(list.iter().map(at)).collect();
        let active = a.active;
        // Windows arrondit la fenêtre, donc la page seule ; une paire arrondit en plus ses angles intérieurs.
        let corner = if full || unsafe { IsZoomed(a.hwnd) }.as_bool() { 0.0 } else { 8.0 * k };
        let sides = self.split.filter(|_| !space).map(|sp| (sp, halves(area, sp.ratio)));
        for (id, cell) in &self.cells {
            let Some(card) = self.map.get_mut(id) else { continue };
            if self.carry.as_ref().is_some_and(|c| c.moving && c.id == *id) {
                continue;
            }
            let (page, cell) = (px(area), px(*cell));
            let mut want = match &sides {
                Some((sp, (l, _))) if sp.left == *id => whole(px(*l), corner),
                Some((sp, (_, r))) if sp.right == *id => whole(px(*r), corner),
                _ if *id == active && !space => whole(page, 0.0),
                _ => {
                    // Une page encore à moitié de la fenêtre garde sa largeur : pas de remise en page pour rien.
                    let part = match self.split {
                        Some(s) if s.left == *id => s.ratio,
                        Some(s) if s.right == *id => 1.0 - s.ratio,
                        _ => 1.0,
                    };
                    let wide = ((page.right - page.left) * part - if part < 1.0 { GAP / 2.0 * k } else { 0.0 }).max(1.0);
                    let scale = (cell.right - cell.left) / wide;
                    Spot {
                        x: cell.left,
                        y: cell.top,
                        k: scale,
                        w: wide,
                        h: (cell.bottom - cell.top) / scale.max(0.01),
                        r: 14.0 * k / scale.max(0.01),
                        a: 1.0,
                    }
                }
            };
            let front = !space && (*id == active || sides.as_ref().is_some_and(|x| x.0.left == *id || x.0.right == *id));
            if !space && !front {
                // Rangée hors de vue, un peu en retrait de sa place.
                let d = 0.06;
                want.x += (cell.right - cell.left) * d / 2.0;
                want.y += (cell.bottom - cell.top) * d / 2.0;
                want.k *= 1.0 - d;
                want.a = 0.0;
            } else if space && !matches_query(a, *id) {
                want.a = 0.22;
            } else if space && a.hover_card() == Some(*id) {
                let d = 0.025;
                want.x -= (cell.right - cell.left) * d / 2.0;
                want.y -= (cell.bottom - cell.top) * d / 2.0;
                want.k *= 1.0 + d;
            }
            let native = a.tabs.iter().find(|t| t.id == *id).is_some_and(|t| is_native(&t.url));
            if native && front {
                want.a = 0.0;
            }
            if card.at.is_none() && !space {
                // Une page neuve sort de la capsule.
                let s = Spot { x: c.right as f32 / 2.0 - want.w * 0.1, y: 20.0 * k, k: 0.2, a: 0.0, ..want };
                card.put(&st, s, 0);
            }
            card.move_to(&st, want, ms);
            let size = v2(want.w, want.h.max(page.bottom - page.top));
            let _ = card.v.SetSize(size);
            let _ = card.web.SetSize(size);
            let _ = card.shot.v.SetSize(v2(want.w, want.w * card.ratio));
            let _ = card.tile.v.SetSize(v2(want.w, want.h));
            st.fade(&card.label.v, if space { want.a } else { 0.0 }, ms / 2);
            let logical_cell = self.cells.iter().find(|c| c.0 == *id).map(|c| c.1).unwrap_or_default();
            st.place(&card.label.v, logical_cell.left, logical_cell.bottom + 4.0, if space { ms } else { 0 }, Ease::Out);
        }
        if let Some(card) = self.map.get(&active)
            && let Ok(all) = self.cards.Children()
        {
            let _ = all.Remove(&card.v);
            let _ = all.InsertAtTop(&card.v);
        }

        // Page native : historique, favoris, réglages.
        let native = a.page.is_some() && !space;
        st.fade(&self.sheet.v, if native { 1.0 } else { 0.0 }, ms / 2);
        if !native && !self.sheet.empty() {
            self.sheet.clear();
            st.trim();
        }
        st.fade(&self.scrim, if self.open && !space { 0.42 } else { 0.0 }, ms);

        // Capsule.
        let _ = self.ui.SetIsVisible(!full);
        let _ = self.ui.SetScale(windows_numerics::Vector3 { X: k, Y: k, Z: 1.0 });
        let (up, bar) = (self.pill_up(a), self.bar_up(a));
        let (pw, ph) = if up { self.pill_size(a, s, w) } else { (GRIP, 4.0) };
        let y = if !up { 2.0 } else if self.is_field(a) { self.field_y(a) } else if self.over { 6.0 } else { 8.0 };
        // Elle se fond dans le trait en se rangeant, et en sort de même.
        st.fade(&self.pill.v, if up { 1.0 } else { 0.0 }, if up { 120 } else { ms.min(260) });
        st.fade(&self.grip.v, if up { 0.0 } else { 1.0 }, if up { 120 } else { ms.min(300) });
        st.place(&self.grip.v, ((w - GRIP) / 2.0).round(), 2.0, 0, Ease::Out);
        st.fade(&self.caps.v, if bar { 1.0 } else { 0.0 }, 200);
        let _ = self.shade.SetSize(v2(w, 76.0));
        st.fade(&self.shade, if (self.bar || self.open) && !space && a.page.is_none() { 1.0 } else { 0.0 }, 240);
        let (x, pulled) = (((w - pw) / 2.0).round(), self.pull.as_ref().is_some_and(|p| p.moving));
        self.place_zones(a, s, w, x, y, pw, ph);
        if !pulled {
            st.place(&self.pill.v, ((w - BOX) / 2.0).round(), y, ms, Ease::Out);
        }
        let to = [pw, ph, y, 0.0];
        if self.pill.at != to || fresh {
            self.pill.at = to;
            let r = if ph > 40.0 { 24.0 } else { ph / 2.0 };
            let bx = ((BOX - pw) / 2.0).round();
            let e = if self.is_field(a) { Ease::Out } else { Ease::Soft };
            for (i, g) in self.pill.geo.iter().enumerate() {
                let d = [0.0, 0.75, 1.0, 0.0][i];
                st.shape(g, [bx + d, d, pw - 2.0 * d, ph - 2.0 * d], r - d, ms.min(360), e);
            }
        }
        let field = self.is_field(a) && !pulled;
        let _ = self.pill.glass.SetIsVisible(up && (field || self.over || pulled || a.page.is_none()));
        st.fade(&self.body.v, if field { 1.0 } else { 0.0 }, 160);
        st.fade(&self.tools.v, if !field && self.over && !pulled { 1.0 } else { 0.0 }, 140);
        st.fade(&self.idle.v, if up && !field && (!self.over || pulled) { 1.0 } else { 0.0 }, 140);

        // Sites fréquents.
        let n = if space && a.sugg.is_empty() && !self.more { n_tops } else { 0 };
        st.fade(&self.tops.v, if n > 0 || (space && a.private) { 1.0 } else { 0.0 }, ms / 2);
        let tw = if a.private { 460.0f32.min(w - 32.0) } else { (n_tops as f32 * TOP_W).max(1.0) };
        st.place(&self.tops.v, ((w - tw) / 2.0).round(), ty, 0, Ease::Out);
        st.place(&self.caps.v, w - CAPS, 0.0, 0, Ease::Out);
        let split = self.split.is_some() && !space;
        st.fade(&self.divider.v, if split { 1.0 } else { 0.0 }, 160);
        if let Some(sp) = self.split {
            let m = area.left + (area.right - area.left) * sp.ratio;
            st.place(&self.divider.v, (m - 7.0).round(), ((area.top + area.bottom) / 2.0 - 28.0).round(), ms, Ease::Out);
        }
        self.glows(a, c, space, fresh);
        unsafe {
            SetTimer(Some(a.hwnd), SETTLE, ms + 80, None);
        }
    }

    /// Lumière d'ambiance : elle prend la couleur du site, et respire un peu quand on voit tout.
    fn glows(&mut self, a: &App, c: RECT, space: bool, fresh: bool) {
        let st = &self.st;
        let (w, h) = (c.right as f32, c.bottom as f32);
        let d = w.max(h);
        if fresh || self.bg.shown.1 != space {
            self.bg.shown.1 = space;
            for (i, (v, _)) in self.bg.glows.iter().enumerate() {
                let size = d * if i == 0 { 1.25 } else { 1.05 };
                let _ = v.SetSize(v2(size, size));
                let (x, y) = if i == 0 { (w * 0.5 - size / 2.0, -size * 0.55) } else { (w - size * 0.5, h - size * 0.42) };
                st.stop(v, h!("Offset"));
                st.place(v, x, y, if fresh { 0 } else { 900 }, Ease::Out);
                st.fade(v, if space { 1.0 } else { 0.62 }, 600);
                if space && !fresh {
                    // Une seule respiration, puis plus rien ne bouge : au repos, l'ordinateur aussi se repose.
                    let s = if i == 0 { 1.0 } else { -1.0 };
                    st.frames(v, h!("Offset.X"), &[(0.5, x + s * d * 0.09), (1.0, x)], 14_000, Some(Ease::InOut), false);
                }
            }
        }
        let _ = a;
    }

    /// Crée les cartes des pages ouvertes et laisse partir les autres.
    fn sync(&mut self, a: &mut App) {
        let st = self.st.clone();
        let gone: Vec<u32> = self.map.keys().copied().filter(|id| !a.tabs.iter().any(|t| t.id == *id)).collect();
        for id in gone {
            if let Some(c) = self.map.remove(&id) {
                st.fade(&c.v, 0.0, 200);
                st.fade(&c.label.v, 0.0, 120);
                self.dying.push((c.v, c.label.v));
            }
        }
        if let Some(s) = self.split
            && ![s.left, s.right].iter().all(|i| self.map.contains_key(i) || a.tabs.iter().any(|t| t.id == *i))
        {
            self.split = None;
        }
        for t in &a.tabs {
            if !self.map.contains_key(&t.id)
                && let Ok(c) = card(&st, &self.cards, &self.labels)
            {
                self.map.insert(t.id, c);
            }
            if let Some(c) = self.map.get_mut(&t.id) {
                match &t.ctrl {
                    Some(x) if !c.linked => unsafe {
                        if let Ok(x) = x.cast::<ICoreWebView2CompositionController>() {
                            let _ = x.SetRootVisualTarget(&c.web);
                            c.linked = true;
                        }
                    },
                    None => (c.linked, c.live) = (false, false),
                    _ => {}
                }
            }
        }
    }

    // ------------------------------------------------------------ dessin

    /// Redessine ce qui a changé. Les images identiques ne sont pas refaites.
    pub fn refresh(&mut self, a: &App, s: &Shared, max: bool) {
        let st = self.st.clone();
        let (p, k) = (a.palette, a.scale);
        let accent = if a.private { PRIVATE_ACCENT } else { s.config.accent };
        let (w, h) = logical(a);
        let tab = a.tabs.get(a.active_index());
        let space = self.is_space(a);

        // Couleurs d'ambiance.
        let host = tab.map(|t| config::host(&t.url).to_string()).unwrap_or_default();
        let site = match tab.and_then(|t| t.icon.as_ref().or(s.icons.get(&host))) {
            Some(b) if !a.private => *self.tints.entry(host).or_insert_with(|| st.dominant(b)),
            _ => None,
        };
        let color = site.unwrap_or(accent);
        let key = color ^ p.base.rotate_left(3) ^ accent.rotate_left(5);
        if self.bg.shown.0 != key {
            self.bg.shown.0 = key;
            st.tint(&self.bg.base[0], rgb(p.base, 1.0), 700);
            st.tint(&self.bg.base[1], rgb(p.raised, 1.0), 700);
            let a = if p.dark { [0.46, 0.34] } else { [0.5, 0.36] };
            for (i, (_, stops)) in self.bg.glows.iter().enumerate() {
                let c = if i == 0 { color } else { accent };
                st.tint(&stops[0], rgb(c, a[i]), 700);
                st.tint(&stops[1], rgb(c, a[i] * 0.34), 700);
            }
            let (top, low) = if p.dark { (rgb(0x3A404C, 0.72), rgb(0x1B1F28, 0.82)) } else { (rgb(0xFFFFFF, 0.86), rgb(0xF4F7FA, 0.8)) };
            let (top, low) = if a_private(p) { (rgb(0x463A68, 0.8), rgb(0x251D3C, 0.86)) } else { (top, low) };
            st.tint(&self.pill.fill[0], top, 400);
            st.tint(&self.pill.fill[1], low, 400);
            st.tint(&self.shade_ink[0], rgb(p.base, 0.94), 400);
            st.tint(&self.shade_ink[1], rgb(p.base, 0.0), 400);
            st.tint(&self.pill.line, if p.dark { rgb(0xFFFFFF, 0.2) } else { rgb(0x223040, 0.16) }, 400);
            st.tint(&self.pill.ring_color, rgb(color, 1.0), 400);
            for b in [&self.caret, &self.find_caret].into_iter().filter_map(|c| c.Brush().ok()) {
                st.tint(&b, rgb(accent, 1.0), 1);
            }
        }
        let loading = tab.is_some_and(|t| t.loading) && !space;
        self.grip.draw(&st, format!("{loading}{:x}{accent:x}", p.base), GRIP, 5.0, k, |q| {
            q.fill(rect(0.0, 0.0, GRIP, 5.0), 2.5, if p.dark { 0x14171D } else { 0xFFFFFF });
            q.fill(rect(1.0, 1.0, GRIP - 1.0, 4.0), 1.5, if loading { accent } else { p.dim });
        });
        if self.pill.loading != loading {
            self.pill.loading = loading;
            let _ = self.pill.ring.SetStrokeThickness(if loading { 4.0 } else { 0.0 });
            let g = &self.pill.geo[2];
            if loading {
                // Un éclat de lumière fait le tour de la capsule.
                let _ = g.SetTrimEnd(0.22);
                st.frames(g, h!("TrimOffset"), &[(0.0, 0.0), (1.0, 1.0)], 1100, None, true);
            } else {
                st.stop(g, h!("TrimOffset"));
                let _ = g.SetTrimEnd(1.0);
            }
        }

        // Capsule au repos.
        let hover = |h: Hit| a.hover == h;
        let (text, glyph) = self.caption(a);
        let signs = if self.pull.is_some() { String::new() } else { self.signs(a) };
        let icon = tab.and_then(|t| t.icon.clone().or_else(|| s.icons.get(config::host(&t.url)).cloned()));
        let lw = self.label_width(a, s).min(w - 2.0 * CAPS - 8.0).max(120.0);
        let label = |q: &Painter, x: f32, h: f32, lw: f32, over: bool| {
            let m = h / 2.0;
            if over {
                q.fill(rect(x + 2.0, 2.0, x + 32.0, h - 2.0), (h - 4.0) / 2.0, p.hover);
            }
            match (&icon, glyph) {
                (_, Some(g)) => q.write(g, &q.icon, rect(x + 8.0, 0.0, x + 32.0, h), p.text, 1.0),
                (Some(b), None) => q.image(b, rect(x + 9.0, m - 8.0, x + 25.0, m + 8.0), 1.0),
                _ => q.write("\u{E774}", &q.icon, rect(x + 5.0, 0.0, x + 29.0, h), p.dim, 1.0),
            }
            let mut end = x + lw - 14.0;
            for g in signs.chars().rev() {
                let c = if g == '\u{E7BA}' { 0xE8A33D } else { accent };
                q.write(&g.to_string(), &q.icon, rect(end - 18.0, 0.0, end + 2.0, h), c, 1.0);
                end -= 20.0;
            }
            q.write(&text, &q.text, rect(x + 34.0, 0.0, end.max(x + 34.0), h), p.text, 1.0);
        };
        let id = tab.map_or(0, |t| t.id);
        let base = format!("{text}|{glyph:?}|{signs}|{id}|{}|{}|{:x}{:x}", icon.is_some(), lw, p.base, accent);
        self.idle.draw(&st, format!("{base}{}", icon.as_ref().map_or(0, |i| i.as_raw() as usize)), lw, PILL, k, |q| label(q, 0.0, PILL, lw, false));
        let _ = self.idle.v.SetOffset(stage::v3(((BOX - lw) / 2.0).round(), 0.0));
        let _ = self.idle.v.SetCenterPoint(stage::v3(lw / 2.0, 0.0));

        // Capsule survolée.
        if self.over && !self.is_field(a) {
            let tw = self.tool_width(a, s).min(w - 2.0 * CAPS - 8.0).max(200.0);
            let th = PILL + 4.0;
            let x0 = ((w - tw) / 2.0).round();
            let fav = tab.is_some_and(|t| s.favs.iter().any(|f| f.url == t.url));
            let (back, forward) = tab.map_or((false, false), |t| (t.back, t.forward));
            let busy = tab.is_some_and(|t| t.loading);
            let zoom = tab.and_then(Tab::zoomed);
            let key = format!("{base}|{:?}|{fav}{back}{forward}{busy}{zoom:?}|{}|{tw}", a.hover, s.exts.len());
            let zones = &self.zones;
            self.tools.draw(&st, key, tw, th, k, |q| {
                for (h, r) in zones {
                    let r = rect(r.left - x0, r.top - 6.0, r.right - x0, r.bottom - 6.0);
                    let (g, on) = match h {
                        Hit::Back => ("\u{E72B}", back),
                        Hit::Forward => ("\u{E72A}", forward),
                        Hit::Reload => (if busy { "\u{E711}" } else { "\u{E72C}" }, true),
                        Hit::Star => (if fav { "\u{E735}" } else { "\u{E734}" }, true),
                        Hit::Space => ("\u{F0E2}", true),
                        Hit::Ext(_) | Hit::Zoom => ("", true),
                        _ => continue,
                    };
                    if a.hover == *h && on {
                        q.fill(r, 16.0, p.hover);
                    }
                    let c = if *h == Hit::Star && fav { accent } else { p.text };
                    match h {
                        Hit::Ext(i) => {
                            let m = rect(r.left + 8.0, r.top + 8.0, r.right - 8.0, r.bottom - 8.0);
                            match s.exts.get(*i).and_then(|e| e.icon.as_ref()) {
                                Some(b) => q.image(b, m, 1.0),
                                None if s.exts.get(*i).is_some_and(|e| e.man.folder == crate::blocker::FOLDER) => {
                                    q.write("\u{EA18}", &q.icon, r, p.text, 1.0)
                                }
                                None => q.write("\u{EA86}", &q.icon, r, p.text, 1.0),
                            }
                        }
                        Hit::Zoom => {
                            q.write(&format!("{} %", (zoom.unwrap_or(1.0) * 100.0).round()), &q.label, r, p.text, 1.0)
                        }
                        _ => q.write(g, &q.icon, r, c, if on { 1.0 } else { 0.3 }),
                    }
                }
                label(q, 74.0, th, lw, hover(Hit::Lock));
            });
            let _ = self.tools.v.SetOffset(stage::v3(((BOX - tw) / 2.0).round(), 0.0));
        }
        if self.is_field(a) {
            self.draw_field(a, s, accent, w);
        } else {
            st.fade(&self.caret, 0.0, 0);
        }

        // Boutons de la fenêtre, discrets tant qu'on ne les approche pas.
        let near = [Hit::Min, Hit::Max, Hit::Close].contains(&a.hover);
        let key = format!("{:?}{max}{:x}", near.then_some(a.hover), p.base);
        self.caps.draw(&st, key, CAPS, 34.0, k, |q| {
            let glyphs = ["\u{E921}", if max { "\u{E923}" } else { "\u{E922}" }, "\u{E8BB}"];
            for (i, h) in [Hit::Min, Hit::Max, Hit::Close].into_iter().enumerate() {
                let c = 23.0 + i as f32 * 46.0;
                let red = h == Hit::Close && hover(h);
                if hover(h) {
                    q.fill(rect(c - 15.0, 5.0, c + 15.0, 31.0), 13.0, if red { 0xE5484D } else { p.hover });
                }
                let ink = if red { 0xFFFFFF } else { p.text };
                q.write(glyphs[i], &q.small, rect(c - 20.0, 1.0, c + 20.0, 35.0), ink, if near { 1.0 } else { 0.55 });
            }
        });

        if space {
            self.draw_space(a, s, w, accent);
        }
        if a.page.is_some() && !space {
            let text = crate::text_of(a.search);
            let sel = selection(a.search);
            let f = panel::frame(a, a.futur_bar());
            self.sheet.draw(&st, format!("{:?}", Instant::now()), w, h, k, |q| {
                q.page(a, s, w, h, a.futur_bar());
                let r = f.field();
                q.write("", &q.text, r, p.text, 1.0);
                q.entry(&text, t(T::Filter), &q.text, rect(r.left + 38.0, r.top, r.right - 12.0, r.bottom), 0.0, sel, p, accent);
            });
            let _ = self.sheet.v.SetSize(v2(w * k, h * k));
            let r = f.field();
            let x = r.left + 38.0 + st.p.caret_x(&text, &st.p.text, sel.1);
            let _ = self.find_caret.SetSize(v2((1.5 * k).round().max(1.0), 18.0 * k));
            let _ = self.find_caret.SetOffset(stage::v3((x * k).round(), ((r.top + r.bottom) / 2.0 - 9.0) * k));
            let on = sel.0 == sel.1 && x < r.right - 12.0 && unsafe { GetFocus() } == a.search;
            let _ = self.find_caret.SetOpacity(if on { 1.0 } else { 0.0 });
        }
        if self.split.is_some() {
            let on = a.hover == Hit::Divider;
            self.divider.draw(&st, format!("{on}{:x}", p.base), 14.0, 56.0, k, |q| {
                if on {
                    q.fill(rect(0.0, 0.0, 14.0, 56.0), 7.0, p.hover);
                    q.write("\u{E8BB}", &q.small, rect(-6.0, 18.0, 20.0, 38.0), p.text, 1.0);
                } else {
                    q.fill(rect(5.0, 8.0, 9.0, 48.0), 2.0, p.dim);
                }
            });
        }
        let coach = self.coach.is_some() && !self.is_field(a);
        if coach && self.hint.empty() {
            let text = t(T::CapsuleHint);
            let hw = st.p.width(text) + 40.0;
            self.hint.draw(&st, text.into(), hw, 40.0, k, |q| {
                q.fill(rect(0.0, 0.0, hw, 40.0), 20.0, accent);
                q.write(text, &q.text, rect(20.0, 0.0, hw, 40.0), ink_on(accent), 1.0);
            });
            let x = ((w - hw) / 2.0).round();
            let _ = self.hint.v.SetOffset(stage::v3(x, 62.0));
            st.place(&self.hint.v, x, 52.0, 600, Ease::Soft);
            st.fade(&self.hint.v, 1.0, 400);
        } else if !coach && !self.hint.empty() {
            st.fade(&self.hint.v, 0.0, 200);
        }
    }

    fn draw_field(&mut self, a: &App, s: &Shared, accent: u32, w: f32) {
        let (st, p, k) = (self.st.clone(), a.palette, a.scale);
        let (pw, ph) = self.pill_size(a, s, w);
        let (x0, y0) = (((w - pw) / 2.0).round(), self.field_y(a));
        let text = crate::text_of(a.edit);
        self.sel = selection(a.edit);
        let room = pw - 52.0 - 56.0;
        let cx = st.p.caret_x(&text, &st.p.field, self.sel.1);
        let end = st.p.caret_x(&text, &st.p.field, text.encode_utf16().count() as u32);
        // Tout sélectionné : on montre le début de l'adresse, comme ailleurs.
        let all = self.sel.0 == 0 && self.sel.1 > 0;
        self.view = if all { 0.0 } else { self.view.clamp((cx - room + 4.0).max(0.0), cx.max(0.0)).min((end - room + 4.0).max(0.0)) };
        let caret = self.sel.0 == self.sel.1;
        let _ = self.caret.SetOffset(stage::v3((BOX - pw) / 2.0 + 52.0 + cx - self.view, 16.0));
        st.fade(&self.caret, if caret { 1.0 } else { 0.0 }, 0);

        let acts = if a.sugg.is_empty() { self.acts(a, s) } else { vec![] };
        let (_, n) = self.body_rows(a, s);
        let rows: Vec<String> = a.sugg.iter().map(|g| format!("{}{}{:?}{}", g.url, g.title, g.tab, g.fav)).collect();
        let key = format!(
            "{text}|{:?}|{}|{:?}|{:?}|{rows:?}|{n}{}|{pw}x{ph}|{:x}{accent:x}|{}", self.sel, self.view, a.hover, a.lit(), self.more, p.base,
            s.icons.len() + s.updated as usize,
        );
        let (view, sel, zones, more) = (self.view, self.sel, &self.zones, self.more);
        self.body.draw(&st, key, pw, ph, k, |q| {
            q.write("\u{E721}", &q.icon, rect(16.0, 0.0, 44.0, FIELD), p.dim, 1.0);
            let r = rect(52.0, 0.0, pw - 56.0, FIELD);
            q.entry(&text, t(T::Address), &q.field, r, view, sel, p, accent);
            if a.hover == Hit::More || more {
                q.fill(rect(pw - 46.0, 10.0, pw - 10.0, 46.0), 18.0, p.hover);
            }
            q.write(if more { "\u{E70E}" } else { "\u{E712}" }, &q.icon, rect(pw - 46.0, 10.0, pw - 10.0, 46.0), p.text, 1.0);
            for (h, r) in zones {
                let r = rect(r.left - x0, r.top - y0, r.right - x0, r.bottom - y0);
                match h {
                    Hit::Sugg(i) => {
                        let Some(g) = a.sugg.get(*i) else { continue };
                        if a.lit() == Some(*i) || a.hover == *h {
                            q.fill(r, 14.0, p.hover);
                        }
                        if let Some((_, glyph)) = g.cmd {
                            let kw = if g.url.is_empty() { 0.0 } else { q.width(&g.url) + 8.0 };
                            q.write(glyph, &q.icon, rect(r.left + 4.0, r.top, r.left + 36.0, r.bottom), accent, 1.0);
                            q.write(&g.title, &q.text, rect(r.left + 44.0, r.top, r.right - kw - 20.0, r.bottom), p.text, 1.0);
                            q.write(&g.url, &q.text, rect(r.right - kw - 8.0, r.top, r.right, r.bottom), p.dim, 0.8);
                            continue;
                        }
                        q.site(s, &g.url, r.left + 12.0, r.top + 14.0, p.dim);
                        let mid = r.left + 44.0 + (r.right - r.left - 60.0) * 0.56;
                        let title = if g.title.is_empty() { &g.url } else { &g.title };
                        q.write(title, &q.text, rect(r.left + 44.0, r.top, mid - 12.0, r.bottom), p.text, 1.0);
                        let (u, c) = match g.tab {
                            Some(_) => (t(T::SwitchTab), accent),
                            None => (g.url.split_once("://").map_or(g.url.as_str(), |x| x.1).trim_start_matches("www.").trim_end_matches('/'), p.dim),
                        };
                        q.write(u, &q.text, rect(mid, r.top, r.right - 30.0, r.bottom), c, 1.0);
                        if g.fav {
                            q.write("\u{E735}", &q.small, rect(r.right - 30.0, r.top, r.right - 6.0, r.bottom), accent, 1.0);
                        }
                    }
                    Hit::Act(i) => {
                        let Some(Item { glyph: g, name, keys: key, .. }) = acts.get(*i) else { continue };
                        if a.hover == *h {
                            q.fill(r, 14.0, p.hover);
                        }
                        q.write(g, &q.icon, rect(r.left + 8.0, r.top, r.left + 40.0, r.bottom), accent, 1.0);
                        let kw = if key.is_empty() { 0.0 } else { q.width(key) + 8.0 };
                        q.write(key, &q.text, rect(r.right - kw - 8.0, r.top, r.right, r.bottom), p.dim, 0.8);
                        q.write(t(*name), &q.text, rect(r.left + 46.0, r.top, r.right - kw - 14.0, r.bottom), p.text, 1.0);
                    }
                    _ => {}
                }
            }
        });
        let _ = self.body.v.SetOffset(stage::v3(((BOX - pw) / 2.0).round(), 0.0));
    }

    fn draw_space(&mut self, a: &App, s: &Shared, w: f32, accent: u32) {
        let (st, p, k) = (self.st.clone(), a.palette, a.scale);
        for (id, r) in &self.cells {
            let (Some(c), Some((i, tab))) = (self.map.get_mut(id), a.tabs.iter().enumerate().find(|x| x.1.id == *id)) else { continue };
            let cw = r.right - r.left;
            let over = matches!(a.hover, Hit::Tab(n) | Hit::TabClose(n) | Hit::TabSound(n) if n == i);
            let icon = tab.icon.as_ref().or_else(|| s.icons.get(config::host(&tab.url)));
            let glyph = match tab.url.as_str() {
                HISTORY => "\u{E81C}",
                FAVORITES => "\u{E734}",
                SETTINGS => "\u{E713}",
                _ => "\u{E774}",
            };
            let raw = icon.map_or(0, |b| b.as_raw() as usize);
            let key = format!("{}|{raw}|{:?}|{}{}{}|{cw}|{:x}|{}", tab.label(), over.then_some(a.hover), tab.pinned, tab.sound, tab.muted, p.base, tab.id == a.active);
            c.label.draw(&st, key, cw, LABEL - 4.0, k, |q| {
                let mut end = cw - 4.0;
                if over {
                    let b = rect(cw - 30.0, 1.0, cw - 2.0, 29.0);
                    q.fill(b, 14.0, if a.hover == Hit::TabClose(i) { 0xE5484D } else { p.hover });
                    q.write("\u{E8BB}", &q.small, b, if a.hover == Hit::TabClose(i) { 0xFFFFFF } else { p.text }, 1.0);
                    end -= 30.0;
                }
                if tab.sound {
                    let b = rect(end - 26.0, 1.0, end, 29.0);
                    if a.hover == Hit::TabSound(i) {
                        q.fill(b, 13.0, p.hover);
                    }
                    q.write(if tab.muted { "\u{E74F}" } else { "\u{E767}" }, &q.icon, b, accent, 1.0);
                    end -= 28.0;
                }
                if tab.pinned {
                    q.write("\u{E718}", &q.small, rect(end - 20.0, 0.0, end, 30.0), p.dim, 1.0);
                    end -= 22.0;
                }
                match icon {
                    Some(b) => q.image(b, rect(4.0, 7.0, 20.0, 23.0), 1.0),
                    None => q.write(glyph, &q.icon, rect(0.0, 0.0, 24.0, 30.0), p.dim, 1.0),
                }
                let f = if tab.id == a.active { &q.strong } else { &q.text };
                q.write(tab.label(), f, rect(28.0, 0.0, end - 4.0, 30.0), p.text, if over || tab.id == a.active { 1.0 } else { 0.8 });
            });
            if c.shot.empty() && !c.live {
                let ch = r.bottom - r.top;
                c.tile.draw(&st, format!("{raw}{cw}{ch}{:x}", p.base), cw, ch, k, |q| {
                    let (x, y) = (cw / 2.0, ch / 2.0);
                    match icon {
                        Some(b) => q.image(b, rect(x - 16.0, y - 16.0, x + 16.0, y + 16.0), 1.0),
                        None => q.write(glyph, &q.icon, rect(x - 10.0, y - 20.0, x + 30.0, y + 20.0), p.dim, 1.0),
                    }
                });
                if let Some(at) = c.at {
                    let _ = c.tile.v.SetSize(v2(at.w, at.h));
                }
            }
            let _ = c.face.SetColor(rgb(p.field, 1.0));
        }
        if a.private {
            let tw = 460.0f32.min(w - 32.0);
            self.tops.draw(&st, format!("p{tw}{}", crate::lang::code()), tw, 96.0, k, |q| {
                q.write(t(T::PrivateNote), &q.note, rect(0.0, 0.0, tw, 96.0), p.dim, 1.0)
            });
            return;
        }
        let (n, _) = self.tops_at(a, s, w);
        let top = match a.hover {
            Hit::Top(i) => i as i32,
            _ => -1,
        };
        let known: usize = s.top.iter().take(n).map(|u| s.icons.contains_key(config::host(u)) as usize).sum();
        self.tops.draw(&st, format!("{:?}{top}{known}{:x}", &s.top[..n], p.base), (n as f32 * TOP_W).max(1.0), 86.0, k, |q| {
            for (i, url) in s.top.iter().enumerate().take(n) {
                let (x, name) = ((i as f32 + 0.5) * TOP_W, store::bare_host(url));
                let b = rect(x - 25.0, 2.0, x + 25.0, 52.0);
                q.fill(b, 25.0, if top == i as i32 { p.hover } else { p.field });
                match s.icons.get(config::host(url)) {
                    Some(icon) => q.image(icon, rect(x - 11.0, 16.0, x + 11.0, 38.0), 1.0),
                    None => {
                        let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                        q.write(&first, &q.letter, b, p.text, 1.0);
                    }
                }
                q.write(name, &q.label, rect(x - TOP_W / 2.0 + 3.0, 56.0, x + TOP_W / 2.0 - 3.0, 82.0), p.dim, 1.0);
            }
        });
    }
}

fn a_private(p: Palette) -> bool {
    p.base == PRIVATE.base
}
fn whole(r: D2D_RECT_F, radius: f32) -> Spot {
    Spot { x: r.left, y: r.top, k: 1.0, w: r.right - r.left, h: r.bottom - r.top, r: radius, a: 1.0 }
}
/// Dans l'espace, taper met en avant les pages qui correspondent.
fn matches_query(a: &App, id: u32) -> bool {
    if a.sugg.is_empty() || a.typed.trim().is_empty() {
        return true;
    }
    let words = store::words(&a.typed);
    a.tabs.iter().find(|t| t.id == id).is_some_and(|t| store::matches(&words, &t.url, t.label()))
}
pub fn selection(e: HWND) -> (u32, u32) {
    let v = unsafe { SendMessageW(e, EM_GETSEL, None, None).0 as u32 };
    (v & 0xFFFF, v >> 16)
}

impl Card {
    fn put(&mut self, st: &Stage, s: Spot, ms: u32) {
        self.at = Some(s);
        st.place(&self.v, s.x, s.y, ms, Ease::Out);
        st.grow(&self.v, s.k, ms, Ease::Out);
        st.fade(&self.v, s.a, if s.a < 1.0 { ms / 2 } else { ms * 2 / 3 });
        st.shape(&self.clip, [0.0, 0.0, s.w, s.h], s.r, ms, Ease::Out);
    }
    fn move_to(&mut self, st: &Stage, s: Spot, ms: u32) {
        if self.at != Some(s) {
            self.put(st, s, ms);
        }
    }
}

impl App {
    fn hover_card(&self) -> Option<u32> {
        match self.hover {
            Hit::Tab(i) | Hit::TabClose(i) | Hit::TabSound(i) => self.tabs.get(i).map(|t| t.id),
            _ => None,
        }
    }
    pub fn futur_bar(&self) -> f32 {
        BAND - 4.0
    }
}

// ---------------------------------------------------------------- actions de la capsule

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    Next,
    Back,
    Up,
    Down,
    Left,
    Right,
}

/// Élément voisin dans une direction. `None` : le champ lui-même, avant le premier et après le dernier.
fn neighbour(list: &[D2D_RECT_F], now: Option<usize>, first: usize, d: Dir) -> Option<usize> {
    let n = list.len();
    let Some(i) = now else {
        return match d {
            _ if n == 0 => None,
            Dir::Up => Some(n - 1),
            Dir::Back => Some((first + n - 1) % n),
            _ => Some(first),
        };
    };
    let mid = |r: &D2D_RECT_F| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (x, y) = mid(&list[i]);
    let row = |down: bool| {
        let far = list.iter().enumerate().filter_map(|(j, r)| {
            let (a, b) = mid(r);
            let dy = if down { b - y } else { y - b };
            (dy > 8.0).then_some((j, dy, (a - x).abs()))
        });
        // La rangée la plus proche d'abord, puis l'élément le plus en face.
        far.min_by(|a, b| a.1.round().total_cmp(&b.1.round()).then(a.2.total_cmp(&b.2))).map(|x| x.0)
    };
    match d {
        // Un tour complet, d'où qu'on soit parti.
        Dir::Next => Some((i + 1) % n).filter(|j| *j != first),
        Dir::Back => (i != first).then_some((i + n - 1) % n),
        Dir::Left => Some(i.saturating_sub(1)),
        Dir::Right => Some((i + 1).min(n - 1)),
        Dir::Down => row(true).or(Some(i)),
        Dir::Up => row(false),
    }
}

/// Parcourt au clavier les commandes ou les pages ouvertes ; faux s'il n'y a rien à parcourir.
pub fn walk(d: Dir) -> bool {
    let r = scene(|f, a| {
        if !a.sugg.is_empty() || matches!(d, Dir::Left | Dir::Right) && f.mark.is_none() {
            return None;
        }
        let acts = sh(|s| f.body_rows(a, s)).1 > 0;
        let space = f.is_space(a);
        let mut list: Vec<(Hit, D2D_RECT_F)> = vec![];
        if !acts && space {
            list.extend(f.cells.iter().filter_map(|(id, r)| Some((Hit::Tab(a.tabs.iter().position(|t| t.id == *id)?), *r))));
        }
        list.extend(f.zones.iter().filter(|z| matches!(z.0, Hit::Act(_)) && acts || matches!(z.0, Hit::Top(_)) && !acts));
        if list.is_empty() {
            return None;
        }
        // La page vue juste avant est à une touche.
        let last = previous(a).and_then(|id| a.tabs.iter().position(|t| t.id == id)).map(Hit::Tab);
        let first = list.iter().position(|x| Some(x.0) == last).unwrap_or(0);
        let now = f.mark.and_then(|m| list.iter().position(|x| x.0 == m));
        let rects: Vec<_> = list.iter().map(|x| x.1).collect();
        let to = neighbour(&rects, now, first, d);
        f.point(a, to.map(|i| list[i].0));
        if let Some((Hit::Tab(_), r)) = to.map(|i| list[i]) {
            let (_, h) = logical(a);
            let (low, high) = (r.bottom + LABEL + 16.0 - h, r.top - FIELD - 36.0);
            f.scroll += if low > 0.0 { low } else { high.min(0.0) };
        } else if !acts {
            f.scroll = 0.0;
        }
        Some(acts)
    })
    .flatten();
    match r {
        Some(true) => redraw(),
        Some(false) => layout(180),
        None => return false,
    }
    true
}

/// Entrée : ouvre ce que le clavier désigne.
pub fn enter(new: bool) -> bool {
    let Some(Some(h)) = scene(|f, a| f.mark.take().filter(|_| f.is_field(a))) else { return false };
    match h {
        Hit::Top(_) => crate::click(h, new),
        _ => run_click(h, new),
    }
    true
}
/// Page désignée au clavier dans la vue d'ensemble.
pub fn pointed() -> Option<u32> {
    match mark()? {
        Hit::Tab(i) => with(|a| a.tabs.get(i).map(|t| t.id)).flatten(),
        _ => None,
    }
}
pub fn mark() -> Option<Hit> {
    scene(|f, a| f.mark.filter(|_| f.is_field(a))).flatten()
}
/// Après une fermeture, la page qui a pris la place est désignée à son tour.
pub fn mark_again(m: Option<Hit>) {
    let Some(Hit::Tab(i)) = m else { return };
    scene(|f, a| {
        let to = (0..=i.min(a.tabs.len().saturating_sub(1))).rev().find(|i| a.tabs.get(*i).is_some_and(|t| !t.url.is_empty()));
        f.point(a, to.map(Hit::Tab));
    });
    layout(180);
}
/// La saisie reprend : plus rien n'est désigné.
pub fn unmark() {
    if scene(|f, a| f.mark.is_some().then(|| f.point(a, None))).flatten().is_some() {
        redraw();
    }
}

/// Met la page précédente à côté de celle-ci, ou rend toute la place.
pub fn side() {
    let other = scene(|f, a| {
        if f.split.take().is_some() || !a.tabs.iter().any(|t| t.id == a.active && t.shows_page()) {
            return None;
        }
        let other = a.tabs.iter().filter(|t| t.id != a.active && t.shows_page()).max_by_key(|t| t.seen)?.id;
        (f.space, f.open) = (false, false);
        f.split = Some(Split { left: a.active, right: other, ratio: 0.5 });
        let c = a.tab(other).and_then(|t| t.ctrl.clone());
        if let Some(card) = f.map.get_mut(&other) {
            card.live = c.is_some();
        }
        Some((other, c))
    });
    if let Some(Some((_, Some(c)))) = &other {
        unsafe {
            let _ = c.SetIsVisible(true);
        }
    }
    layout(MS);
    if let Some(Some((o, _))) = other {
        wake(o);
    }
    dirty();
}

/// Range la scène et met les moteurs web à leur place.
pub fn layout(ms: u32) {
    let Some(r) = scene(|f, a| {
        sh(|s| f.arrange(a, s, ms));
        let (w, k) = (logical(a).0, a.scale);
        let area = page_area(a);
        let mut bounds = vec![];
        let sides = f.split.map(|sp| (sp, halves(area, sp.ratio)));
        for id in shown(f, a) {
            let r = match &sides {
                Some((s, (l, _))) if s.left == id => *l,
                Some((s, (_, r))) if s.right == id => *r,
                _ => area,
            };
            bounds.extend(a.tab(id).and_then(|t| t.ctrl.clone()).map(|c| (c, r)));
        }
        let pw = 620.0f32.min(w - 32.0);
        let entry = rect((w - pw) / 2.0 + 52.0, f.field_y(a) + 14.0, (w + pw) / 2.0 - 56.0, f.field_y(a) + 42.0);
        let find = a.page.is_some().then(|| panel::frame(a, a.futur_bar()).field());
        (bounds, entry, find, a.edit, a.search, k)
    }) else {
        return post(Action::Layout);
    };
    let (bounds, entry, find, edit, search, k) = r;
    let px = |v: f32| (v * k).round() as i32;
    unsafe {
        for (c, r) in bounds {
            let b = RECT { left: px(r.left), top: px(r.top), right: px(r.right), bottom: px(r.bottom) };
            let mut old = RECT::default();
            if c.Bounds(&mut old).is_err() || old != b {
                let _ = c.SetBounds(b);
            }
        }
        // Les champs de Windows gardent clavier, presse-papiers et saisie asiatique ; nous dessinons leur texte.
        for (e, r) in [(edit, Some(entry)), (search, find)] {
            let show = if r.is_some() { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            let r = r.unwrap_or_default();
            let (w, h) = (px(r.right - r.left), px(r.bottom - r.top));
            let _ = SetWindowPos(e, None, px(r.left), px(r.top), w, h, SWP_NOZORDER | SWP_NOACTIVATE | show);
        }
    }
    with(|a| panel::scroll_by(a, 0.0));
    redraw();
}

pub fn paint(max: bool) {
    greet();
    scene(|f, a| {
        sh(|s| f.refresh(a, s, max));
        if let Some(mut i) = f.intro.take() {
            i.refresh(f, a);
            f.intro = Some(i);
        }
    });
}

/// La page a changé de site : la capsule se montre un instant, pour dire où l'on est.
fn greet() {
    let show = scene(|f, a| {
        let now = a.tabs.get(a.active_index()).filter(|t| t.shows_page()).map(|t| (t.id, config::host(&t.url).to_string()))?;
        if f.told == now || a.fullscreen.is_some() {
            return None;
        }
        f.told = now;
        f.flash = true;
        Some(())
    });
    if show.flatten().is_some() {
        tuck(1600);
        layout(320);
    }
}

/// Range la capsule dans `ms`, sauf si quelque chose la retient encore à ce moment-là.
fn tuck(ms: u32) {
    unsafe {
        SetTimer(Some(cur()), TUCK, ms, None);
    }
}
fn tuck_now() {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let menu = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut g) }.is_ok() && g.flags.contains(GUI_INMENUMODE);
    let wait = scene(|f, a| {
        if menu || !a.popup.is_invalid() || f.pull.is_some() {
            return true;
        }
        f.flash = false;
        f.bar = f.near;
        false
    });
    if wait == Some(true) { tuck(400) } else { layout(320) }
}

/// Un onglet vient d'être choisi.
pub fn activated(new: Option<ICoreWebView2Controller>, page: bool) {
    scene(|f, a| {
        let id = a.active;
        f.open = false;
        f.more = false;
        f.over = false;
        f.space = false;
        f.scroll = 0.0;
        f.point(a, None);
        f.split = f.split.filter(|s| s.left == id || s.right == id);
        if let Some(c) = f.map.get_mut(&id) {
            c.live = page && new.is_some();
        }
    });
    if let Some(c) = new {
        unsafe {
            let _ = c.SetIsVisible(page);
        }
        web::memory(&c, false);
    }
    layout(MS);
}

/// Une fois les mouvements finis : fige les pages cachées, après en avoir gardé l'image.
fn settle() {
    let list = scene(|f, a| {
        for (c, l) in std::mem::take(&mut f.dying) {
            let _ = f.cards.Children().and_then(|x| x.Remove(&c));
            let _ = f.labels.Children().and_then(|x| x.Remove(&l));
        }
        if let Some((v, _)) = f.veil.take_if(|v| v.1.elapsed() > Duration::from_millis(420)) {
            let _ = f.root.Children().and_then(|x| x.Remove(&v));
        }
        if f.coach.is_some_and(|c| c.elapsed() > Duration::from_secs(9)) {
            f.coach = None;
            tuck(300);
        }
        let keep = shown(f, a);
        let mut list = vec![];
        for t in &a.tabs {
            let Some(c) = f.map.get_mut(&t.id) else { continue };
            if c.live && !c.leaving && !keep.contains(&t.id)
                && let Some(x) = &t.ctrl
            {
                c.leaving = true;
                list.push((t.id, x.clone()));
            }
        }
        list
    });
    for (id, c) in list.unwrap_or_default() {
        web::shot(&c, id);
    }
}

/// Image d'une page qu'on vient de quitter.
pub fn shot(id: u32, s: Option<IStream>) {
    let hide = scene(|f, a| {
        let keep = shown(f, a).contains(&id);
        let (st, mut ok) = (f.st.clone(), false);
        let c = f.map.get_mut(&id)?;
        if let Some(b) = s.and_then(|s| st.p.thumb(&s, 560)) {
            let z = unsafe { b.GetSize() };
            c.ratio = z.height / z.width.max(1.0);
            c.shot.clear();
            c.shot.draw(&st, "page".into(), z.width, z.height, 1.0, |q| q.image(&b, rect(0.0, 0.0, z.width, z.height), 1.0));
            if let Some(at) = c.at {
                let _ = c.shot.v.SetSize(v2(at.w, at.w * c.ratio));
            }
            c.tile.clear();
            ok = true;
        }
        c.leaving = false;
        if keep {
            return None;
        }
        c.live = false;
        let _ = ok;
        a.tab(id).and_then(|t| t.ctrl.clone())
    });
    if let Some(Some(c)) = hide {
        unsafe {
            let _ = c.SetIsVisible(false);
        }
    }
}

/// Le moteur d'une page est prêt.
pub fn ready(id: u32, visible: bool) {
    scene(|f, a| {
        f.sync(a);
        if let Some(c) = f.map.get_mut(&id) {
            c.live = visible;
        }
    });
    layout(0);
}

pub fn open_space() {
    panel::hide();
    let changed = scene(|f, a| {
        let was = f.is_space(a);
        f.point(a, None);
        f.space = true;
        f.open = false;
        f.more = false;
        f.over = false;
        !was
    });
    if changed == Some(true) {
        set_text("");
        layout(MS);
        let (w, scroll) = scene(|f, a| {
            let (_, h) = logical(a);
            let c = f.cells.iter().find(|c| c.0 == a.active).map(|c| c.1);
            (h, c.map_or(0.0, |c| (c.bottom + LABEL + 24.0 - h).max(0.0)))
        })
        .unwrap_or_default();
        if scroll > 0.0 && w > 0.0 {
            scene(|f, _| f.scroll = scroll);
            layout(MS);
        }
    }
    tabs::focus(with(|a| a.edit).unwrap_or_default());
    redraw();
}

pub fn open_field() {
    if scene(|f, a| f.is_space(a)) == Some(true) {
        return tabs::focus(with(|a| a.edit).unwrap_or_default());
    }
    scene(|f, _| (f.open, f.coach) = (true, None));
    crate::show_address();
    layout(MS);
    let e = with(|a| a.edit).unwrap_or_default();
    tabs::focus(e);
    unsafe {
        SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
    redraw();
}

/// Déplie la capsule sans prendre le clavier à la page, pendant un Ctrl+Tab.
pub fn raise() {
    scene(|f, a| {
        if !f.is_space(a) {
            f.open = true;
        }
    });
}
/// Quitte la vue d'ensemble pour la page en cours.
pub fn leave_space() {
    if scene(|f, a| !blank(a) && std::mem::take(&mut f.space)) == Some(true) {
        layout(MS);
    }
}
/// La capsule se montre un instant, pour confirmer un geste fait au clavier.
pub fn nod() {
    if scene(|f, _| f.flash = true).is_some() {
        tuck(900);
        layout(200);
    }
}

pub fn close_field() {
    let was = scene(|f, a| {
        let was = f.open || f.more || !a.sugg.is_empty();
        (f.open, f.more) = (false, false);
        f.point(a, None);
        was
    });
    with(|a| {
        a.sugg.clear();
        a.picked = None;
        a.completion = None;
        a.tabs_only = false;
        a.typed.clear();
    });
    if was == Some(true) {
        layout(MS);
    }
}

/// Échap ferme une chose à la fois, et revient toujours à la page.
pub fn escape() {
    let (sugg, more, space, blank) = scene(|f, a| (!a.sugg.is_empty(), f.more, f.space, blank(a))).unwrap_or_default();
    let space = space || blank;
    if space && (sugg || more) {
        set_text("");
        return close_field();
    }
    if blank {
        set_text("");
        return redraw();
    }
    if space {
        scene(|f, _| f.space = false);
        layout(MS);
    }
    post(Action::LeaveAddress);
}

pub fn set_text(s: &str) {
    if let Some(e) = with(|a| a.edit) {
        unsafe {
            let _ = SetWindowTextW(e, &HSTRING::from(s));
        }
    }
}

// ---------------------------------------------------------------- souris

pub fn hit(f: &Futur, a: &App, x: f32, y: f32) -> Hit {
    if f.intro.is_some() {
        let cap = f.zones.iter().find(|z| matches!(z.0, Hit::Min | Hit::Max | Hit::Close) && inside(&z.1, x, y));
        return cap.map_or(if y < BAND - 8.0 { Hit::Caption } else { Hit::Nothing }, |z| z.0);
    }
    if a.fullscreen.is_some() {
        return Hit::Page;
    }
    for (h, r) in &f.zones {
        if inside(r, x, y) && (*h != Hit::Divider || a.sugg.is_empty()) {
            return *h;
        }
    }
    if f.is_space(a) {
        for (id, r) in &f.cells {
            let Some(i) = a.tabs.iter().position(|t| t.id == *id) else { continue };
            if inside(r, x, y) {
                return Hit::Tab(i);
            }
            if inside(&rect(r.left, r.bottom, r.right, r.bottom + LABEL), x, y) {
                if x > r.right - 32.0 {
                    return Hit::TabClose(i);
                }
                let sound = a.tabs[i].sound && x > r.right - 62.0;
                return if sound { Hit::TabSound(i) } else { Hit::Tab(i) };
            }
        }
        return Hit::Caption;
    }
    let top = match a.page.is_some() {
        true => BAND,
        false if f.bar_up(a) => GRAB,
        false => 0.0,
    };
    if y < top {
        return if f.open { Hit::Nothing } else { Hit::Caption };
    }
    match &a.page {
        Some(p) => {
            let g = panel::frame(a, a.futur_bar());
            if inside(&g.field(), x, y) { Hit::Filter } else { g.hit(p, x, y) }
        }
        None if inside(&page_area(a), x, y) => Hit::Page,
        None => Hit::None,
    }
}

/// Place d'un élément de la capsule, pour ancrer un menu ou la fenêtre d'une extension.
pub fn rect_of(h: Hit) -> Option<D2D_RECT_F> {
    scene(|f, a| {
        let w = logical(a).0;
        let any = rect(w / 2.0 - 60.0, 8.0, w / 2.0 + 60.0, BAND - 6.0);
        f.zones.iter().find(|z| z.0 == h).map_or(any, |z| z.1)
    })
}

/// Page sous ce point, avec sa place.
fn page_at(f: &Futur, a: &App, x: i32, y: i32) -> Option<(u32, ICoreWebView2Controller, D2D_RECT_F)> {
    let area = page_area(a);
    let (lx, ly) = (x as f32 / a.scale, y as f32 / a.scale);
    let list = match f.split {
        Some(s) => {
            let (l, r) = halves(area, s.ratio);
            vec![(s.left, l), (s.right, r)]
        }
        None => vec![(a.active, area)],
    };
    let held = f.held;
    let (id, r) = list.into_iter().find(|(id, r)| held.map_or(inside(r, lx, ly), |h| h == *id))?;
    let c = a.tabs.iter().find(|t| t.id == id && t.shows_page())?.ctrl.clone()?;
    Some((id, c, r))
}

/// Transmet la souris à la page, comme si elle avait sa propre fenêtre.
fn forward(kind: u32, wp: WPARAM, x: i32, y: i32) -> bool {
    let Some(Some((c, r, k))) = scene(|f, a| page_at(f, a, x, y).map(|p| (p.1, p.2, a.scale))) else { return false };
    let Ok(c) = c.cast::<ICoreWebView2CompositionController>() else { return false };
    let p = POINT { x: x - (r.left * k).round() as i32, y: y - (r.top * k).round() as i32 };
    let data = match kind {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => (wp.0 >> 16) as i16 as i32 as u32,
        WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => (wp.0 >> 16) as u32 & 0xFFFF,
        _ => 0,
    };
    let keys = if kind == WM_MOUSELEAVE { 0 } else { (wp.0 & 0xFFFF) as i32 };
    unsafe {
        let _ = c.SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND(kind as i32), COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(keys), data, p);
    }
    true
}

/// Page sous la souris, et place de la souris dans cette page.
fn under_mouse(f: &Futur, a: &App) -> Option<(u32, ICoreWebView2Controller, POINT)> {
    if a.hover != Hit::Page {
        return None;
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let _ = ScreenToClient(a.hwnd, &mut p);
    }
    let (id, c, r) = page_at(f, a, p.x, p.y)?;
    let k = a.scale;
    Some((id, c, POINT { x: p.x - (r.left * k).round() as i32, y: p.y - (r.top * k).round() as i32 }))
}

/// Le moteur annonce un nouveau curseur : lui seul compte alors.
pub fn cursor_changed() {
    scene(|f, _| {
        if let Some(g) = &mut f.ghost {
            g.shown = 0;
        }
    });
    cursor();
}

pub fn cursor() -> bool {
    let c = scene(|f, a| {
        let (id, c, _) = under_mouse(f, a)?;
        let mut h = HCURSOR::default();
        unsafe { c.cast::<ICoreWebView2CompositionController>().ok()?.Cursor(&mut h).ok()? };
        if !h.is_invalid() {
            f.ghost = None;
            return Some(Some(h));
        }
        if f.ghost.as_ref().is_none_or(|g| g.page != id) {
            f.ghost = Some(Ghost { page: id, shown: 0, asked: None, moved: Instant::now() });
        }
        Some(f.ghost.as_ref().and_then(|g| system_cursor(g.shown)))
    });
    let Some(Some(h)) = c else { return false };
    unsafe { SetCursor(h) };
    true
}

fn system_cursor(id: u32) -> Option<HCURSOR> {
    if id == 0 { None } else { unsafe { LoadCursorW(None, PCWSTR(id as usize as _)).ok() } }
}

/// Demande à la page le curseur voulu sous la souris.
fn wonder(hwnd: HWND, moved: bool) {
    let ask = scene(|f, a| {
        let (id, c, p) = under_mouse(f, a)?;
        let g = f.ghost.as_mut().filter(|g| g.page == id)?;
        if moved {
            g.moved = Instant::now();
        }
        // Une seule question à la fois, sauf si la page ne répond plus.
        if g.asked.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return None;
        }
        g.asked = Some(Instant::now());
        Some((id, c, p))
    });
    let Some(Some((id, c, p))) = ask else { return };
    let js = include_str!("web/curseur.js").replace("PX", &p.x.to_string()).replace("PY", &p.y.to_string());
    unsafe {
        let Ok(w) = c.CoreWebView2() else { return };
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |_, r| {
            at(hwnd, || answer(hwnd, id, r.trim_matches('"')));
            Ok(())
        }));
        let _ = w.ExecuteScript(&HSTRING::from(js), &done);
    }
}

fn answer(hwnd: HWND, id: u32, name: &str) {
    let next = scene(|f, a| {
        let over = a.hover == Hit::Page;
        let g = f.ghost.as_mut().filter(|g| g.page == id)?;
        g.asked = None;
        let still = g.moved.elapsed();
        g.shown = cursor_id(name, still);
        if !over {
            return None;
        }
        unsafe { SetCursor(system_cursor(g.shown)) };
        // Les lecteurs vidéo cachent la souris après quelques secondes sans mouvement.
        (still < Duration::from_secs(6)).then_some(if still < Duration::from_millis(300) { 60 } else { 400 })
    });
    if let Some(Some(ms)) = next {
        unsafe { SetTimer(Some(hwnd), WONDER, ms, None) };
    }
}

/// Curseur de Windows pour un nom CSS, 0 pour aucun. `?` : cadre d'un autre site, illisible ;
/// la souris s'y montre alors tant qu'elle vient de bouger.
fn cursor_id(name: &str, still: Duration) -> u32 {
    let id = match name {
        "none" => return 0,
        "?" if still > Duration::from_secs(3) => return 0,
        "pointer" => IDC_HAND,
        "text" | "vertical-text" => IDC_IBEAM,
        "wait" => IDC_WAIT,
        "progress" => IDC_APPSTARTING,
        "help" => IDC_HELP,
        "crosshair" | "cell" => IDC_CROSS,
        "move" | "all-scroll" => IDC_SIZEALL,
        "not-allowed" | "no-drop" => IDC_NO,
        "ew-resize" | "e-resize" | "w-resize" | "col-resize" => IDC_SIZEWE,
        "ns-resize" | "n-resize" | "s-resize" | "row-resize" => IDC_SIZENS,
        "nwse-resize" | "nw-resize" | "se-resize" => IDC_SIZENWSE,
        "nesw-resize" | "ne-resize" | "sw-resize" => IDC_SIZENESW,
        _ => IDC_ARROW,
    };
    id.0 as usize as u32
}

/// La souris est-elle sur la page ? Le glisser-déposer en a besoin.
pub fn drop_target(x: i32, y: i32) -> Option<(ICoreWebView2CompositionController3, POINT)> {
    scene(|f, a| {
        if f.is_field(a) {
            return None;
        }
        let (_, c, r) = page_at(f, a, x, y)?;
        let k = a.scale;
        Some((c.cast().ok()?, POINT { x: x - (r.left * k).round() as i32, y: y - (r.top * k).round() as i32 }))
    })
    .flatten()
}

fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    (l.0 >> 16 & 0xFFFF) as i16 as i32
}

fn hover(x: i32, y: i32) -> Hit {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    // Une scène qui bouge sous une souris immobile ne change pas ce que le clavier désigne.
    if let Some(Some(h)) = scene(|f, _| f.mark.filter(|_| f.still == (p.x, p.y))) {
        return h;
    }
    let r = scene(|f, a| {
        f.mark = None;
        let h = hit(f, a, x as f32 / a.scale, y as f32 / a.scale);
        let old = std::mem::replace(&mut a.hover, h);
        if old != h && matches!(h, Hit::Row(_) | Hit::RowDelete(_)) {
            a.page.as_mut().map(|p| p.pick = None);
        }
        // La capsule reste ouverte tant qu'on est dessus ou que son menu est affiché.
        let over = !f.is_field(a)
            && (matches!(h, Hit::Address | Hit::Back | Hit::Forward | Hit::Reload | Hit::Star | Hit::Ext(_) | Hit::Space | Hit::Lock | Hit::Zoom)
                || !a.popup.is_invalid());
        // Tant qu'un bouton est tenu sur la page, monter tout en haut ne doit rien faire apparaître.
        let ly = y as f32 / a.scale;
        let near = over
            || matches!(h, Hit::Min | Hit::Max | Hit::Close)
            || (f.held.is_none() && y > -100 && ly < if f.bar { BAND + 8.0 } else { CALL });
        let (called, left) = (near && !f.bar, f.near && !near);
        f.near = near;
        f.bar |= near;
        let wide = f.over != over || called;
        f.over = over;
        let card = f.is_space(a) && a.hover_card() != match old {
            Hit::Tab(i) | Hit::TabClose(i) | Hit::TabSound(i) => a.tabs.get(i).map(|t| t.id),
            _ => None,
        };
        (h, old != h, wide || card, wide, left)
    });
    let Some((h, changed, moved, wide, left)) = r else { return Hit::None };
    if left {
        tuck(500);
    }
    if moved {
        layout(if wide { 300 } else { 180 });
    } else if changed {
        redraw();
    }
    h
}

fn run_click(h: Hit, new: bool) {
    match h {
        Hit::Address => post(Action::FocusAddress),
        Hit::Space => post(Action::New(None)),
        Hit::Tab(i) => {
            if let Some(Some(id)) = with(|a| a.tabs.get(i).map(|t| t.id)) {
                set_text("");
                close_field();
                post(Action::Activate(id));
                if let Some(Some(e)) = with(|a| a.tabs.iter().find(|t| t.url.is_empty()).map(|t| t.id)) {
                    post(Action::Close(e));
                }
            }
        }
        Hit::More => {
            scene(|f, a| {
                if f.open && !f.is_space(a) {
                    f.open = false;
                } else {
                    f.more = !f.more;
                }
            });
            layout(260);
        }
        Hit::Sugg(i) => post(Action::SuggestPick(i)),
        Hit::Act(i) => {
            if let Some(Some(k)) = scene(|f, a| sh(|s| f.acts(a, s)).get(i).map(|x| x.cmd)) {
                touches::run(k);
            }
        }
        Hit::Top(i) => {
            if let Some(u) = sh(|s| s.top.get(i).cloned()) {
                post(Action::Go(u));
            }
        }
        h => crate::click(h, new),
    }
}

/// Traite un message de la fenêtre ; rien si le comportement commun convient.
pub fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let (x, y) = (lo(lp), hi(lp));
    if scene(|f, _| f.intro.is_some()) == Some(true)
        && let Some(r) = crate::intro::handle(msg, x, y)
    {
        return Some(r);
    }
    let done = Some(LRESULT(0));
    unsafe {
        match msg {
            WM_TIMER if wp.0 == SETTLE => {
                let _ = KillTimer(Some(hwnd), SETTLE);
                settle();
                if scene(|f, _| f.coach.is_some() || f.veil.is_some()) == Some(true) {
                    SetTimer(Some(hwnd), SETTLE, 1000, None);
                }
                redraw();
                done
            }
            WM_TIMER if wp.0 == TUCK => {
                let _ = KillTimer(Some(hwnd), TUCK);
                tuck_now();
                done
            }
            WM_TIMER if wp.0 == WONDER => {
                let _ = KillTimer(Some(hwnd), WONDER);
                wonder(hwnd, false);
                done
            }
            WM_TIMER if wp.0 == BLINK => {
                scene(|f, a| {
                    if f.is_field(a) && f.sel.0 == f.sel.1 {
                        let on = f.caret.Opacity().unwrap_or(0.0) < 0.5 || !a.editing;
                        let _ = f.caret.SetOpacity(if on && a.editing { 1.0 } else { 0.0 });
                    }
                    if a.page.is_some() {
                        let s = selection(a.search);
                        let on = s.0 == s.1 && GetFocus() == a.search && f.find_caret.Opacity().unwrap_or(0.0) < 0.5;
                        let _ = f.find_caret.SetOpacity(if on { 1.0 } else { 0.0 });
                    }
                });
                done
            }
            WM_SETCURSOR if lp.0 & 0xFFFF == HTCLIENT as isize => {
                if cursor() {
                    return Some(LRESULT(1));
                }
                let id = match with(|a| a.hover) {
                    Some(Hit::Entry | Hit::Filter) => IDC_IBEAM,
                    Some(Hit::Divider) => IDC_SIZEWE,
                    _ => return None,
                };
                SetCursor(LoadCursorW(None, id).ok());
                Some(LRESULT(1))
            }
            WM_MOUSEMOVE => {
                if pulling(x, y) || carrying(x, y) || sliding(x) || selecting(x) {
                    return done;
                }
                let old = with(|a| a.hover);
                let h = hover(x, y);
                crate::track(hwnd, TME_LEAVE);
                if h == Hit::Page || scene(|f, _| f.held.is_some()) == Some(true) {
                    forward(msg, wp, x, y);
                    if scene(|f, _| f.ghost.is_some()) == Some(true) {
                        wonder(hwnd, true);
                    }
                } else if old == Some(Hit::Page) {
                    forward(WM_MOUSELEAVE, wp, x, y);
                }
                done
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                // En passant de la page à la bande du haut, Windows annonce aussi un départ.
                forward(WM_MOUSELEAVE, wp, x, y);
                hover(-100, -100);
                done
            }
            WM_NCMOUSEMOVE => {
                let mut p = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut p);
                hover(p.x, p.y);
                crate::track(hwnd, TME_LEAVE | TME_NONCLIENT);
                Some(DefWindowProcW(hwnd, msg, wp, lp))
            }
            WM_NCLBUTTONDOWN if wp.0 == HTCAPTION as usize => {
                close_field();
                None
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let h = hover(x, y);
                with(|a| a.pressed = h);
                match h {
                    Hit::Page => press(hwnd, msg, wp, x, y),
                    Hit::Address => {
                        scene(|f, a| f.pull = Some(Pull { from: (x, y), moving: false, other: if f.split.is_some() { None } else { previous(a) }, zone: Zone::Peek }));
                        SetCapture(hwnd);
                    }
                    Hit::Entry => {
                        if msg == WM_LBUTTONDBLCLK || GetFocus() != with(|a| a.edit).unwrap_or_default() {
                            tabs::focus(with(|a| a.edit).unwrap_or_default());
                        } else if let Some((e, at)) = char_at(x) {
                            SendMessageW(e, EM_SETSEL, Some(WPARAM(at as usize)), Some(LPARAM(at as isize)));
                            scene(|f, _| f.selecting = true);
                            SetCapture(hwnd);
                        }
                        redraw();
                    }
                    Hit::Filter => {
                        if scene(|f, _| f.open) == Some(true) {
                            close_field();
                            crate::show_address();
                        }
                        let e = with(|a| a.search).unwrap_or_default();
                        let _ = SetFocus(Some(e));
                        if msg == WM_LBUTTONDBLCLK {
                            SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        } else if let Some((e, at)) = char_at(x) {
                            SendMessageW(e, EM_SETSEL, Some(WPARAM(at as usize)), Some(LPARAM(at as isize)));
                            scene(|f, _| f.selecting = true);
                            SetCapture(hwnd);
                        }
                        with(|a| a.pressed = Hit::None);
                        redraw();
                    }
                    Hit::Tab(i) => {
                        scene(|f, a| {
                            f.carry = a.tabs.get(i).map(|t| Carry { id: t.id, from: (x, y), moving: false });
                        });
                        SetCapture(hwnd);
                    }
                    Hit::Divider => {
                        scene(|f, _| f.slide = Some((x, false)));
                        SetCapture(hwnd);
                    }
                    Hit::Row(_) | Hit::RowDelete(_) | Hit::ClearAll | Hit::None | Hit::Nothing => {
                        if scene(|f, _| f.open) == Some(true) && h != Hit::Nothing {
                            close_field();
                            // Sans cela, les lettres iraient encore dans la barre refermée.
                            post(Action::LeaveAddress);
                            with(|a| a.pressed = Hit::None);
                        }
                    }
                    _ => {}
                }
                done
            }
            WM_LBUTTONUP => {
                if scene(|f, _| f.held.is_some()) == Some(true) {
                    forward(msg, wp, x, y);
                    scene(|f, _| f.held = None);
                    let _ = ReleaseCapture();
                    return done;
                }
                let moved = drop_all(x, y);
                let _ = ReleaseCapture();
                let pressed = with(|a| std::mem::replace(&mut a.pressed, Hit::None));
                let h = hover(x, y);
                if !moved && pressed == Some(h) {
                    run_click(h, wp.0 & 8 != 0);
                }
                done
            }
            WM_CAPTURECHANGED => {
                scene(|f, _| {
                    (f.carry, f.slide, f.selecting, f.held) = (None, None, false, None);
                    f.pull.take()
                })
                .flatten()
                .filter(|p| p.moving)
                .inspect(|_| layout(MS));
                done
            }
            WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN => {
                if msg == WM_MBUTTONDOWN {
                    MIDDLE.set(Some(Instant::now()));
                }
                if hover(x, y) == Hit::Page && !forwarded_close() {
                    forward(msg, wp, x, y);
                }
                done
            }
            WM_MBUTTONUP | WM_RBUTTONUP if with(|a| a.hover) == Some(Hit::Page) => {
                forward(msg, wp, x, y);
                done
            }
            WM_MBUTTONUP => {
                match with(|a| a.hover) {
                    Some(Hit::Tab(i) | Hit::TabClose(i) | Hit::TabSound(i)) => crate::click(Hit::TabClose(i), false),
                    Some(h @ (Hit::Row(_) | Hit::Top(_))) => crate::click(h, true),
                    _ => {}
                }
                done
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut p);
                let space = scene(|f, a| f.is_space(a)) == Some(true);
                if space && msg == WM_MOUSEWHEEL {
                    let d = (wp.0 >> 16) as i16 as f32 / 120.0;
                    let move_ = scene(|f, _| {
                        let to = (f.scroll - d * 110.0).clamp(0.0, f.tall);
                        std::mem::replace(&mut f.scroll, to) != to
                    });
                    if move_ == Some(true) {
                        layout(220);
                    }
                    return done;
                }
                if hover(p.x, p.y) == Hit::Page {
                    forward(msg, wp, p.x, p.y);
                    return done;
                }
                None
            }
            _ => None,
        }
    }
}

/// Un clic à côté du champ déplié le referme, sans toucher à la page.
fn forwarded_close() -> bool {
    let open = scene(|f, _| f.open) == Some(true);
    if open {
        close_field();
        post(Action::LeaveAddress);
    }
    open
}

fn press(hwnd: HWND, msg: u32, wp: WPARAM, x: i32, y: i32) {
    if forwarded_close() {
        with(|a| a.pressed = Hit::None);
        return;
    }
    // Windows ne signale pas les doubles clics à cette fenêtre : on les reconnaît ici.
    let wait = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
    let now = scene(|f, a| {
        let (id, c, _) = page_at(f, a, x, y)?;
        let twice = f.down.is_some_and(|(t, n, p)| n == 1 && t.elapsed() < wait && (p.0 - x).abs() < 5 && (p.1 - y).abs() < 5);
        f.down = Some((Instant::now(), if twice { 2 } else { 1 }, (x, y)));
        f.held = Some(id);
        // Cliquer l'autre page d'une paire en fait la page active.
        let swap = id != a.active;
        Some((id, c, twice, swap))
    });
    let Some(Some((id, c, twice, swap))) = now else { return };
    if swap {
        with(|a| {
            a.active = id;
            if let Some(t) = a.current() {
                t.last_used = Instant::now();
                t.seen = Some(t.last_used);
            }
        });
        crate::hint(id);
        crate::set_caption();
        layout(0);
        scene(|f, _| f.held = Some(id));
    }
    unsafe {
        SetCapture(hwnd);
        if !GetFocus().is_invalid() || swap {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    forward(if twice { WM_LBUTTONDBLCLK } else { msg }, wp, x, y);
}

fn char_at(x: i32) -> Option<(HWND, u32)> {
    scene(|f, a| {
        if a.page.is_some() && unsafe { GetFocus() } == a.search {
            let at = x as f32 / a.scale - panel::frame(a, a.futur_bar()).field().left - 38.0;
            return (a.search, f.st.p.char_at(&crate::text_of(a.search), &f.st.p.text, at));
        }
        let w = logical(a).0;
        let pw = 620.0f32.min(w - 32.0);
        let at = x as f32 / a.scale - (w - pw) / 2.0 - 52.0 + f.view;
        (a.edit, f.st.p.char_at(&crate::text_of(a.edit), &f.st.p.field, at))
    })
}
fn selecting(x: i32) -> bool {
    if scene(|f, _| f.selecting) != Some(true) {
        return false;
    }
    if let Some((e, at)) = char_at(x) {
        unsafe {
            let sel = selection(e);
            let from = if sel.0 < at { sel.0 } else { sel.1 };
            SendMessageW(e, EM_SETSEL, Some(WPARAM(from as usize)), Some(LPARAM(at as isize)));
        }
        redraw();
    }
    true
}

// ---------------------------------------------------------------- gestes

/// Tirer la capsule : la page suit la main et la précédente apparaît derrière.
fn pulling(x: i32, y: i32) -> bool {
    let wake = scene(|f, a| {
        let st = f.st.clone();
        let (w, h) = logical(a);
        let k = a.scale;
        let active = a.active;
        let split = f.split.is_some();
        let Some(p) = &mut f.pull else { return None };
        let (dx, dy) = ((x - p.from.0) as f32, (y - p.from.1) as f32);
        let mut wake = None;
        if !p.moving {
            if dy < 7.0 * k && dx.abs() < 14.0 * k {
                return Some(None);
            }
            p.moving = true;
            f.coach = None;
            wake = p.other;
        }
        let dy = dy.max(0.0);
        let zone = if dx.abs() > 130.0 * k && p.other.is_some() && dy < h * k * 0.62 {
            Zone::Side(dx > 0.0)
        } else if dy > h * k * 0.48 || (p.other.is_none() && dy > 90.0 * k) {
            Zone::Space
        } else {
            Zone::Peek
        };
        let changed = std::mem::replace(&mut p.zone, zone) != zone || wake.is_some();
        let other = p.other;
        let r = 12.0 * k;
        let area = page_area(a);
        let px = |r: D2D_RECT_F| rect(r.left * k, r.top * k, r.right * k, r.bottom * k);
        let (l, rr) = halves(area, 0.5);
        let ms = if changed { 260 } else { 0 };
        // La page tenue passe devant, l'autre juste derrière.
        if let (Some(all), true) = (f.cards.Children().ok(), wake.is_some()) {
            for id in [other.unwrap_or(0), active] {
                if let Some(c) = f.map.get(&id) {
                    let _ = all.Remove(&c.v);
                    let _ = all.InsertAtTop(&c.v);
                }
            }
        }
        let share = (dy / (h * k * 0.48)).clamp(0.0, 1.0);
        let full = whole(px(area), r);
        match zone {
            Zone::Side(right) => {
                if changed {
                    let (mine, its) = if right { (rr, l) } else { (l, rr) };
                    f.map.get_mut(&active).map(|c| c.put(&st, whole(px(mine), r), ms));
                    other.and_then(|o| f.map.get_mut(&o)).map(|c| c.put(&st, whole(px(its), r), ms));
                }
            }
            _ => {
                let small = if zone == Zone::Space { 0.55 } else { 1.0 };
                let ease = if changed && zone == Zone::Space { 300 } else { 0 };
                let ease = if changed && f.map.get(&active).and_then(|c| c.at).is_some_and(|s| s.k < 1.0 || s.w < full.w) { 260 } else { ease };
                // Une paire de pages reste en place : seule la capsule descend, vers la vue d'ensemble.
                if !split
                    && let Some(c) = f.map.get_mut(&active)
                    && (ease > 0 || c.at.is_some_and(|s| s.k == small && s.w == full.w))
                {
                    let s = Spot { x: full.x + dx * 0.25 + full.w * (1.0 - small) / 2.0, y: full.y + dy * if small < 1.0 { 0.45 } else { 1.0 }, k: small, ..full };
                    c.put(&st, s, ease);
                }
                if let Some(c) = other.and_then(|o| f.map.get_mut(&o)) {
                    let d = 0.93 + 0.07 * share;
                    let s = Spot { x: full.x + full.w * (1.0 - d) / 2.0, y: full.y + 10.0 * k * (1.0 - share), k: d, a: 0.45 + 0.55 * share, ..full };
                    c.put(&st, s, if changed && wake.is_none() { 260 } else { 0 });
                }
            }
        }
        if let Some(c) = other.and_then(|o| f.map.get_mut(&o)) {
            let size = v2(full.w, full.h);
            let _ = (c.v.SetSize(size), c.web.SetSize(size), c.shot.v.SetSize(v2(full.w, full.w * c.ratio)));
            let _ = c.face.SetColor(rgb(a.palette.field, 1.0));
        }
        let (vx, vy) = (((w - BOX) / 2.0).round() + dx * 0.25 / k, 8.0 + dy / k);
        st.place(&f.pill.v, vx, vy.min(h - 60.0), 0, Ease::Out);
        if changed {
            let (pw, ph) = sh(|s| f.pill_size(a, s, w));
            f.pill.at = [0.0; 4];
            let bx = ((BOX - pw) / 2.0).round();
            for (i, g) in f.pill.geo.iter().enumerate() {
                let d = [0.0, 0.75, 1.0, 0.0][i];
                st.shape(g, [bx + d, d, pw - 2.0 * d, ph - 2.0 * d], ph / 2.0 - d, 240, Ease::Soft);
            }
            st.fade(&f.tools.v, 0.0, 80);
            st.fade(&f.idle.v, 1.0, 120);
            redraw();
        }
        if let Some(o) = wake
            && let Some(c) = f.map.get_mut(&o)
        {
            c.live = a.tab(o).is_some_and(|t| t.ctrl.is_some());
        }
        Some(wake.and_then(|o| a.tab(o).and_then(|t| t.ctrl.clone())))
    });
    match wake {
        Some(Some(c)) => {
            if let Some(c) = c {
                // Une page ouverte en arrière-plan n'a encore jamais reçu sa taille.
                let area = with(|a| (page_area(a), a.scale)).map(|(r, k)| [r.left, r.top, r.right, r.bottom].map(|v| (v * k).round() as i32));
                unsafe {
                    if let Some([left, top, right, bottom]) = area {
                        let _ = c.SetBounds(RECT { left, top, right, bottom });
                    }
                    let _ = c.SetIsVisible(true);
                }
            }
            true
        }
        _ => false,
    }
}

/// Fin d'un geste ; faux si la souris n'a pas bougé, c'est alors un simple clic.
fn drop_all(x: i32, y: i32) -> bool {
    let (pull, carry, slide) = scene(|f, _| {
        f.selecting = false;
        (f.pull.take(), f.carry.take(), f.slide.take())
    })
    .unwrap_or_default();
    if let Some(p) = pull.filter(|p| p.moving) {
        scene(|f, a| {
            // Les places ont été changées à la main : tout doit être remis.
            for id in [Some(a.active), p.other].into_iter().flatten() {
                if let Some(c) = f.map.get_mut(&id) {
                    c.at = Some(Spot { r: -1.0, ..c.at.unwrap_or_default() });
                }
            }
            f.over = false;
            f.pill.at = [0.0; 4];
            if let (Zone::Side(right), Some(o)) = (p.zone, p.other) {
                let (left, right) = if right { (o, a.active) } else { (a.active, o) };
                f.split = Some(Split { left, right, ratio: 0.5 });
            }
        });
        match (p.zone, p.other) {
            (Zone::Space, _) => open_space(),
            (Zone::Side(_), Some(o)) => {
                layout(MS);
                wake(o);
            }
            _ => layout(360),
        }
        return true;
    }
    if let Some((_, moved)) = slide {
        if !moved {
            // Un simple clic sur la poignée rend toute la place à la page active.
            scene(|f, _| f.split = None);
        }
        layout(MS);
        dirty();
        return true;
    }
    if let Some(c) = carry.filter(|c| c.moving) {
        let _ = (x, y);
        scene(|f, _| f.map.get_mut(&c.id).map(|c| c.at = Some(Spot { r: -1.0, ..c.at.unwrap_or_default() })));
        dirty();
        layout(MS);
        return true;
    }
    false
}

/// Charge la page rangée à côté, si elle dormait encore.
fn wake(id: u32) {
    let load = with(|a| {
        let t = a.tab(id)?;
        t.sleeping = false;
        if t.shows_page() && t.ctrl.is_none() && !t.creating && t.pending.is_none() {
            t.pending = Some(t.url.clone());
            t.loading = true;
            return Some(true);
        }
        Some(false)
    });
    if load == Some(Some(true)) {
        tabs::ensure_engine(id);
    }
}

/// Une page rangée à côté de l'autre ne doit pas s'endormir.
pub fn held(f: Option<&Futur>, id: u32) -> bool {
    f.and_then(|f| f.split).is_some_and(|s| s.left == id || s.right == id)
}

fn sliding(x: i32) -> bool {
    let r = scene(|f, a| {
        let (from, moved) = f.slide?;
        if !moved && (x - from).abs() < 5 {
            return Some(false);
        }
        f.slide = Some((from, true));
        let area = page_area(a);
        let ratio = (x as f32 / a.scale - area.left) / (area.right - area.left).max(1.0);
        if let Some(s) = &mut f.split {
            s.ratio = ratio.clamp(0.2, 0.8);
        }
        Some(true)
    })
    .flatten();
    if r == Some(true) {
        layout(0);
    }
    r.is_some()
}

/// Déplacer une carte : les autres lui font de la place.
fn carrying(x: i32, y: i32) -> bool {
    let r = scene(|f, a| {
        let st = f.st.clone();
        let c = f.carry.as_mut()?;
        let (dx, dy) = ((x - c.from.0) as f32, (y - c.from.1) as f32);
        if !c.moving && dx.abs().max(dy.abs()) < 8.0 * a.scale {
            return Some(false);
        }
        let first = !std::mem::replace(&mut c.moving, true);
        let id = c.id;
        let (lx, ly) = (x as f32 / a.scale, y as f32 / a.scale);
        let over = f.cells.iter().find(|c| inside(&c.1, lx, ly)).map(|c| c.0).filter(|o| *o != id);
        let mut moved = false;
        if let (Some(from), Some(to)) =
            (a.tabs.iter().position(|t| t.id == id), over.and_then(|o| a.tabs.iter().position(|t| t.id == o)))
            && a.tabs[from].pinned == a.tabs[to].pinned
        {
            let t = a.tabs.remove(from);
            a.tabs.insert(to, t);
            moved = true;
        }
        if let Some(card) = f.map.get_mut(&id) {
            if first {
                let _ = f.cards.Children().map(|all| (all.Remove(&card.v), all.InsertAtTop(&card.v)));
                st.fade(&card.label.v, 0.0, 100);
            }
            let (cw, k) = (card.at.map_or(0.0, |s| s.w * s.k), card.at.map_or(1.0, |s| s.k));
            st.grow(&card.v, k, 0, Ease::Out);
            st.place(&card.v, x as f32 - cw / 2.0, y as f32 - cw * 0.3, 0, Ease::Out);
        }
        Some(moved)
    })
    .flatten();
    if r == Some(true) {
        layout(260);
    }
    r.is_some()
}

/// Démarre le clignotement du curseur, arrêté dès que le champ n'a plus le clavier.
pub fn blink(on: bool) {
    unsafe {
        if on {
            SetTimer(Some(cur()), BLINK, GetCaretBlinkTime().clamp(200, 1000), None);
        } else {
            let _ = KillTimer(Some(cur()), BLINK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curseur_voulu_par_la_page() {
        let (now, late) = (Duration::ZERO, Duration::from_secs(4));
        assert_eq!(cursor_id("none", now), 0);
        assert_eq!(cursor_id("auto", late), 32512);
        assert_eq!(cursor_id("pointer", now), 32649);
        assert_eq!((cursor_id("?", now), cursor_id("?", late)), (32512, 0));
    }

    #[test]
    fn parcours_au_clavier() {
        let at = |c: usize, r: usize| rect(c as f32 * 100.0, r as f32 * 80.0, c as f32 * 100.0 + 90.0, r as f32 * 80.0 + 70.0);
        // Trois cartes, puis deux.
        let l = [at(0, 0), at(1, 0), at(2, 0), at(0, 1), at(1, 1)];
        let go = |i, d| neighbour(&l, i, 1, d);
        assert_eq!((go(None, Dir::Next), go(None, Dir::Back)), (Some(1), Some(0)));
        assert_eq!((go(Some(4), Dir::Next), go(Some(0), Dir::Next), go(Some(1), Dir::Back)), (Some(0), None, None));
        assert_eq!((go(Some(1), Dir::Down), go(Some(2), Dir::Down), go(Some(4), Dir::Down)), (Some(4), Some(4), Some(4)));
        assert_eq!((go(Some(3), Dir::Up), go(Some(2), Dir::Up)), (Some(0), None));
        assert_eq!((go(Some(0), Dir::Left), go(Some(4), Dir::Right)), (Some(0), Some(4)));
        assert_eq!(neighbour(&[], None, 0, Dir::Next), None);
    }

    #[test]
    fn grille_des_pages() {
        let (one, _) = cells(1, 1440.0, 900.0, 100.0, 0.6);
        assert!(one[0].left > 400.0 && one[0].bottom < 900.0);
        let (many, over) = cells(60, 1440.0, 900.0, 100.0, 0.6);
        assert_eq!(many.iter().filter(|r| r.top == many[0].top).count(), 5);
        assert!(over > 0.0);
        for (w, n) in [(480.0, 7), (1040.0, 4), (2560.0, 12)] {
            let (c, _) = cells(n, w, 900.0, 100.0, 0.7);
            assert!(c.iter().all(|r| r.left >= 0.0 && r.right <= w && r.top >= 100.0), "{w} {n}");
            assert!(c.windows(2).all(|p| p[0].right <= p[1].left || p[0].bottom < p[1].top));
        }
    }

    #[test]
    fn moities() {
        let (l, r) = halves(rect(0.0, 0.0, 1000.0, 500.0), 0.3);
        assert_eq!((l.right, r.left, r.right), (298.0, 302.0, 1000.0));
    }
}
