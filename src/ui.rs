//! Mise en page et dessin de la barre, en Direct2D logiciel (aucun périphérique 3D chargé).
use crate::{
    lang::{T, t},
    panel::{Frame, Row},
    settings::Widget,
    state::{App, FAVORITES, HISTORY, SETTINGS, Shared, Tab},
    store,
};
use windows::Win32::{
    Foundation::*,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::HDC,
        Imaging::*,
    },
    System::Com::*,
};
use windows::core::*;

pub const TABS_H: f32 = 42.0;
pub const BAR_H: f32 = 84.0;
const FAVS_H: f32 = 34.0;
const CAP_W: f32 = 46.0;
/// Largeur d'un onglet épinglé, réduit à son icône.
const PIN_W: f32 = 44.0;
const TOP_W: f32 = 92.0;
const TILE: f32 = 148.0;
const ICON: &str = "Segoe Fluent Icons";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    Caption,
    Tab(usize),
    TabClose(usize),
    TabSound(usize),
    Plus,
    Back,
    Forward,
    Reload,
    Address,
    /// Cadenas devant l'adresse.
    Lock,
    Zoom,
    /// Site fréquent d'un nouvel onglet.
    Top(usize),
    Ext(usize),
    Menu,
    Star,
    Fav(usize),
    FavMore,
    Row(usize),
    RowDelete(usize),
    ClearAll,
    Min,
    Max,
    Close,
    // Mode futur.
    /// La page web elle-même.
    Page,
    Entry,
    /// Recherche d'une page native, en mode futur.
    Filter,
    More,
    Sugg(usize),
    Act(usize),
    Space,
    Divider,
    /// Surface sans effet, qui n'est pas non plus une prise pour déplacer la fenêtre.
    Nothing,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: u32,
    pub raised: u32,
    pub field: u32,
    pub hover: u32,
    pub text: u32,
    pub dim: u32,
    pub dark: bool,
}
pub const DARK: Palette =
    Palette { base: 0x17191B, raised: 0x282B2E, field: 0x1E2123, hover: 0x2F3336, text: 0xECEEEF, dim: 0x9BA2A6, dark: true };
pub const LIGHT: Palette =
    Palette { base: 0xE3E7E6, raised: 0xFBFCFC, field: 0xF0F3F2, hover: 0xD3D9D7, text: 0x1A1E1D, dim: 0x59625F, dark: false };
/// Navigation privée : toujours sombre et violette, pour ne jamais la confondre avec une fenêtre normale.
pub const PRIVATE: Palette =
    Palette { base: 0x191527, raised: 0x2B2440, field: 0x1F1A30, hover: 0x3A3156, text: 0xF0ECFA, dim: 0xAAA0C6, dark: true };
pub const FUTURE_DARK: Palette =
    Palette { base: 0x0A0C12, raised: 0x141823, field: 0x1A1F2B, hover: 0x3A4254, text: 0xF2F5FA, dim: 0x98A2B5, dark: true };
pub const FUTURE_LIGHT: Palette =
    Palette { base: 0xE6ECF4, raised: 0xF7F9FC, field: 0xFFFFFF, hover: 0xD5DEEA, text: 0x131823, dim: 0x5B6679, dark: false };
pub const PRIVATE_ACCENT: u32 = 0xB59CFF;

pub fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}
pub fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Toutes les mesures sont en pixels logiques (96 ppp).
pub struct Layout {
    pub w: f32,
    pub tab_w: f32,
    pub tabs: usize,
    pub pins: usize,
    pub exts: usize,
    /// Hauteur de toute la barre, favoris compris.
    pub bar: f32,
    pub favs: Vec<D2D_RECT_F>,
    /// Bouton des favoris qui ne tiennent pas dans la largeur.
    pub more: Option<D2D_RECT_F>,
}
impl Layout {
    pub fn new(w: f32, tabs: usize, pins: usize, exts: usize, fav_widths: &[f32]) -> Self {
        let (mut favs, mut more, mut x) = (vec![], None, 8.0);
        for f in fav_widths {
            if x + f > w - 44.0 {
                more = Some(rect(w - 42.0, BAR_H, w - 8.0, BAR_H + 28.0));
                break;
            }
            favs.push(rect(x, BAR_H, x + f, BAR_H + 28.0));
            x += f + 2.0;
        }
        let bar = BAR_H + if fav_widths.is_empty() { 0.0 } else { FAVS_H };
        let room = w - 8.0 - 36.0 - 40.0 - 3.0 * CAP_W - pins as f32 * PIN_W;
        let tab_w = (room / (tabs - pins).max(1) as f32).clamp(28.0, 224.0);
        Self { w, tabs, pins, exts, bar, favs, more, tab_w }
    }
    pub fn tab(&self, i: usize) -> D2D_RECT_F {
        let x = self.tab_x(i);
        rect(x, 6.0, self.tab_x(i + 1) - 2.0, TABS_H - 2.0)
    }
    /// Bord gauche de l'onglet `i`, ou fin de la barre pour `i` égal au nombre d'onglets.
    pub fn tab_x(&self, i: usize) -> f32 {
        let pins = i.min(self.pins);
        8.0 + pins as f32 * PIN_W + (i - pins) as f32 * self.tab_w
    }
    /// Position d'un onglet dont le bord gauche est en `x`.
    pub fn index_at(&self, x: f32, pinned: bool) -> usize {
        if pinned {
            ((x - 8.0) / PIN_W).round().max(0.0) as usize
        } else {
            self.pins + ((x - self.tab_x(self.pins)) / self.tab_w).round().max(0.0) as usize
        }
    }
    pub fn tab_sound(&self, i: usize, active: usize) -> D2D_RECT_F {
        let t = self.tab(i);
        let right = if self.has_close(i, active) { t.right - 28.0 } else { t.right - 6.0 };
        rect(right - 22.0, t.top + 6.0, right, t.bottom - 6.0)
    }
    /// Le haut-parleur n'est un bouton que si l'onglet garde de la place pour être choisi.
    pub fn has_sound(&self, i: usize) -> bool {
        i >= self.pins && self.tab_w >= 110.0
    }
    pub fn tab_close(&self, i: usize) -> D2D_RECT_F {
        let t = self.tab(i);
        rect(t.right - 28.0, t.top + 6.0, t.right - 6.0, t.bottom - 6.0)
    }
    pub fn plus(&self) -> D2D_RECT_F {
        let x = 2.0 + self.tab_x(self.tabs);
        rect(x, 7.0, x + 32.0, 39.0)
    }
    fn tool(x: f32) -> D2D_RECT_F {
        rect(x, 46.0, x + 34.0, 80.0)
    }
    pub fn ext(&self, i: usize) -> D2D_RECT_F {
        Self::tool(self.w - 44.0 - 36.0 * (self.exts - i) as f32)
    }
    pub fn field(&self) -> D2D_RECT_F {
        rect(122.0, 46.0, (self.w - 52.0 - 36.0 * self.exts as f32).max(180.0), 80.0)
    }
    fn cap(&self, n: f32) -> D2D_RECT_F {
        rect(self.w - CAP_W * n, 0.0, self.w - CAP_W * (n - 1.0), 34.0)
    }
    pub fn rect_of(&self, h: Hit) -> D2D_RECT_F {
        match h {
            Hit::Tab(i) => self.tab(i),
            Hit::TabClose(i) => self.tab_close(i),
            Hit::Plus => self.plus(),
            Hit::Back => Self::tool(8.0),
            Hit::Forward => Self::tool(44.0),
            Hit::Reload => Self::tool(80.0),
            Hit::Address => self.field(),
            Hit::Ext(i) => self.ext(i),
            Hit::Menu => Self::tool(self.w - 42.0),
            Hit::Star => {
                let f = self.field();
                rect(f.right - 34.0, f.top + 2.0, f.right - 2.0, f.bottom - 2.0)
            }
            Hit::Lock => {
                let f = self.field();
                rect(f.left + 3.0, f.top + 3.0, f.left + 35.0, f.bottom - 3.0)
            }
            Hit::Zoom => {
                let f = self.field();
                rect(f.right - 90.0, f.top + 5.0, f.right - 38.0, f.bottom - 5.0)
            }
            Hit::Fav(i) => self.favs[i],
            Hit::FavMore => self.more.unwrap_or_default(),
            Hit::Min => self.cap(3.0),
            Hit::Max => self.cap(2.0),
            Hit::Close => self.cap(1.0),
            _ => rect(0.0, 0.0, 0.0, 0.0),
        }
    }
    /// La croix n'existe que si l'onglet est assez large pour ne pas être fermé par erreur.
    pub fn has_close(&self, i: usize, active: usize) -> bool {
        i >= self.pins && (self.tab_w >= 90.0 || (i == active && self.tab_w >= 56.0))
    }
    pub fn hit(&self, x: f32, y: f32, active: usize) -> Hit {
        if !(0.0..self.bar).contains(&y) {
            return Hit::None;
        }
        for h in [Hit::Close, Hit::Max, Hit::Min] {
            if inside(&self.rect_of(h), x, y) {
                return h;
            }
        }
        for i in 0..self.tabs {
            let mut t = self.tab(i);
            t.bottom = TABS_H;
            t.right += 2.0;
            if inside(&t, x, y) {
                let close = self.has_close(i, active) && inside(&self.tab_close(i), x, y);
                return if close { Hit::TabClose(i) } else { Hit::Tab(i) };
            }
        }
        for h in [Hit::Plus, Hit::Back, Hit::Forward, Hit::Reload, Hit::Star, Hit::Address, Hit::Menu, Hit::FavMore] {
            if inside(&self.rect_of(h), x, y) {
                return h;
            }
        }
        for i in 0..self.exts {
            if inside(&self.ext(i), x, y) {
                return Hit::Ext(i);
            }
        }
        if let Some(i) = self.favs.iter().position(|r| inside(r, x, y)) {
            return Hit::Fav(i);
        }
        Hit::Caption
    }
}

/// Haut de la grande tuile d'un nouvel onglet, et nombre de sites fréquents qui tiennent dessous.
pub fn blank(w: f32, h: f32, bar: f32, sites: usize) -> (f32, usize) {
    let n = sites.min(((w - 32.0) / TOP_W).max(0.0) as usize);
    let n = if h - bar < TILE + 180.0 { 0 } else { n };
    let total = TILE + if n > 0 { 136.0 } else { 44.0 };
    (((bar + h - total) / 2.0).round().max(bar + 12.0), n)
}
pub fn top_rect(i: usize, w: f32, blank: (f32, usize)) -> D2D_RECT_F {
    let x = ((w - blank.1 as f32 * TOP_W) / 2.0 + i as f32 * TOP_W).round();
    let y = blank.0 + TILE + 44.0;
    rect(x, y, x + TOP_W, y + 92.0)
}

pub struct Painter {
    pub rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    wic: IWICImagingFactory,
    pub text: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub symbol: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub strong: IDWriteTextFormat,
    /// Étiquette centrée sur une ligne, et texte centré sur plusieurs.
    pub label: IDWriteTextFormat,
    pub note: IDWriteTextFormat,
    pub letter: IDWriteTextFormat,
    /// Champ unique du mode futur.
    pub field: IDWriteTextFormat,
    dw: IDWriteFactory,
}

pub fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a }
}

thread_local! {
    static FACTORY: std::cell::Cell<Option<ID2D1Factory>> = const { std::cell::Cell::new(None) };
}

impl Painter {
    /// `alpha` : dessine sur fond transparent, pour les images confiées au compositeur.
    pub fn new(alpha: bool) -> Result<Self> {
        unsafe {
            // Une seule fabrique : les icônes du mode classique servent aussi au mode futur.
            let d2d = match FACTORY.take() {
                Some(f) => f,
                None => D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            };
            FACTORY.set(Some(d2d.clone()));
            let rt = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: if alpha { D2D1_ALPHA_MODE_PREMULTIPLIED } else { D2D1_ALPHA_MODE_IGNORE },
                },
                ..Default::default()
            })?;
            if alpha {
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            }
            let brush = rt.CreateSolidColorBrush(&color(0, 1.0), None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fmt = |family: &str, size: f32, weight: i32, center: bool| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    &HSTRING::from(family),
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &HSTRING::from(crate::lang::code()),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if center {
                    f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                }
                Ok(f)
            };
            let text = fmt("Segoe UI Variable Text", 12.5, 400, false)?;
            let sign = dw.CreateEllipsisTrimmingSign(&text)?;
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            text.SetTrimming(&trim, &sign)?;
            let label = fmt("Segoe UI Variable Text", 12.0, 400, true)?;
            label.SetTrimming(&trim, &sign)?;
            let note = fmt("Segoe UI Variable Text", 13.5, 400, true)?;
            note.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            note.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            Ok(Self {
                text,
                icon: fmt(ICON, 14.0, 400, true)?,
                small: fmt(ICON, 9.5, 400, true)?,
                symbol: fmt("Segoe UI Variable Display", 76.0, 700, false)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                title: fmt("Segoe UI Variable Display", 26.0, 600, false)?,
                strong: fmt("Segoe UI Variable Text", 13.0, 600, false)?,
                letter: fmt("Segoe UI Variable Display", 20.0, 600, true)?,
                field: fmt("Segoe UI Variable Display", 19.0, 400, false)?,
                label,
                note,
                rt,
                brush,
                dw,
            })
        }
    }

    pub fn image_file(&self, path: &std::path::Path) -> Option<ID2D1Bitmap> {
        unsafe {
            let d = self
                .wic
                .CreateDecoderFromFilename(
                    &HSTRING::from(path),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )
                .ok()?;
            self.bitmap(d).ok()
        }
    }
    pub fn image_stream(&self, s: &IStream) -> Option<ID2D1Bitmap> {
        unsafe {
            let d = self.wic.CreateDecoderFromStream(s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            self.bitmap(d).ok()
        }
    }
    unsafe fn bitmap(&self, d: IWICBitmapDecoder) -> Result<ID2D1Bitmap> {
        unsafe {
            self.convert(&d.GetFrame(0)?.cast()?)
        }
    }
    unsafe fn convert(&self, f: &IWICBitmapSource) -> Result<ID2D1Bitmap> {
        unsafe {
            let c = self.wic.CreateFormatConverter()?;
            c.Initialize(
                f,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            self.rt.CreateBitmapFromWicBitmap(&c, Some(&props))
        }
    }

    pub fn ink(&self, c: u32, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c, a)) };
        &self.brush
    }
    pub fn fill(&self, r: D2D_RECT_F, radius: f32, c: u32) {
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
            self.rt.FillRoundedRectangle(&rr, self.ink(c, 1.0));
        }
    }
    pub fn write(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: u32, a: f32) {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.rt.DrawText(&t, f, &r, self.ink(c, a), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL)
        }
    }
    pub fn image(&self, b: &ID2D1Bitmap, r: D2D_RECT_F, a: f32) {
        unsafe { self.rt.DrawBitmap(b, Some(&r), a, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
    }

    pub fn width(&self, s: &str) -> f32 {
        self.measure(s, &self.text)
    }
    pub fn measure(&self, s: &str, f: &IDWriteTextFormat) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Some(l) = self.lay(s, f, 40.0) {
            let _ = unsafe { l.GetMetrics(&mut m) };
        }
        m.widthIncludingTrailingWhitespace.ceil()
    }
    fn lay(&self, s: &str, f: &IDWriteTextFormat, h: f32) -> Option<IDWriteTextLayout> {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&t, f, 9000.0, h) }.ok()
    }
    /// Abscisse d'un caractère dans une ligne de saisie.
    pub fn caret_x(&self, s: &str, f: &IDWriteTextFormat, at: u32) -> f32 {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        if let Some(l) = self.lay(s, f, 40.0) {
            let _ = unsafe { l.HitTestTextPosition(at, false, &mut x, &mut y, &mut m) };
        }
        x
    }
    pub fn char_at(&self, s: &str, f: &IDWriteTextFormat, x: f32) -> u32 {
        let (mut after, mut in_, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        if let Some(l) = self.lay(s, f, 40.0) {
            let _ = unsafe { l.HitTestPoint(x, 20.0, &mut after, &mut in_, &mut m) };
        }
        m.textPosition + if after.as_bool() { m.length } else { 0 }
    }
    /// Ligne de saisie : texte décalé de `view`, sélection comprise. Le champ de Windows garde le clavier.
    #[allow(clippy::too_many_arguments)]
    pub fn entry(&self, s: &str, cue: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, view: f32, sel: (u32, u32), p: Palette, accent: u32) {
        unsafe { self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        let wide = rect(r.left - view, r.top, r.left - view + 9000.0, r.bottom);
        if s.is_empty() {
            self.write(cue, f, r, p.dim, 1.0);
        } else {
            if sel.0 != sel.1 {
                let (a, b) = (self.caret_x(s, f, sel.0), self.caret_x(s, f, sel.1));
                let (mid, x) = ((r.top + r.bottom) / 2.0, r.left - view);
                let b = D2D1_ROUNDED_RECT { rect: rect(x + a.min(b), mid - 14.0, x + a.max(b), mid + 14.0), radiusX: 5.0, radiusY: 5.0 };
                unsafe { self.rt.FillRoundedRectangle(&b, self.ink(accent, 0.38)) };
            }
            self.write(s, f, wide, p.text, 1.0);
        }
        unsafe { self.rt.PopAxisAlignedClip() };
    }
    fn paragraph_layout(&self, s: &str, w: f32) -> Option<IDWriteTextLayout> {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.dw.CreateTextLayout(&t, &self.note, w, 1000.0).ok()?;
            l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING).ok()?;
            Some(l)
        }
    }
    pub fn paragraph_height(&self, s: &str, w: f32) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Some(l) = self.paragraph_layout(s, w) {
            let _ = unsafe { l.GetMetrics(&mut m) };
        }
        m.height.ceil()
    }
    /// Texte sur plusieurs lignes, coupé au bas du cadre.
    pub fn paragraph(&self, s: &str, r: D2D_RECT_F, c: u32) {
        let Some(l) = self.paragraph_layout(s, r.right - r.left) else { return };
        unsafe {
            self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
            self.rt.DrawTextLayout(windows_numerics::Vector2 { X: r.left, Y: r.top }, &l, self.ink(c, 1.0), D2D1_DRAW_TEXT_OPTIONS_NONE);
            self.rt.PopAxisAlignedClip();
        }
    }
    /// Image réduite d'une page, prête à servir de carte.
    pub fn thumb(&self, s: &IStream, max: u32) -> Option<ID2D1Bitmap> {
        unsafe {
            let d = self.wic.CreateDecoderFromStream(s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            let f = d.GetFrame(0).ok()?;
            let (mut w, mut h) = (0, 0);
            f.GetSize(&mut w, &mut h).ok()?;
            let to = max.min(w).max(1);
            let k = self.wic.CreateBitmapScaler().ok()?;
            k.Initialize(&f, to, (h * to / w.max(1)).max(1), WICBitmapInterpolationModeFant).ok()?;
            self.convert(&k.cast().ok()?).ok()
        }
    }
    /// Dessine dans une image en mémoire, sur fond transparent.
    pub fn offscreen(&self, dc: HDC, w: i32, h: i32, scale: f32, f: impl FnOnce(&Self)) -> Result<()> {
        unsafe {
            self.rt.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.rt.SetDpi(96.0 * scale, 96.0 * scale);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(0, 0.0)));
            f(self);
            self.rt.EndDraw(None, None)
        }
    }

    pub fn paint(&self, app: &App, sh: &Shared, hdc: HDC, client: RECT, maximized: bool) -> Result<()> {
        let s = app.scale;
        let p = app.palette;
        let accent = if app.private { PRIVATE_ACCENT } else { sh.config.accent };
        let (w, h) = (client.right as f32 / s, client.bottom as f32 / s);
        let active = app.active_index();
        let blank = app.tabs.get(active).is_none_or(|t| !t.shows_page());
        let l = sh.layout(app);
        let mut area = client;
        if !blank {
            area.bottom = area.bottom.min((l.bar * s).round() as i32);
        }
        if area.right <= 0 || area.bottom <= 0 {
            return Ok(());
        }
        unsafe {
            self.rt.BindDC(hdc, &area)?;
            self.rt.SetDpi(96.0 * s, 96.0 * s);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.base, 1.0)));
            self.rt.FillRectangle(&rect(0.0, TABS_H, w, h), self.ink(p.raised, 1.0));
        }
        // L'onglet actif, peut-être en cours de glissement, passe au-dessus des autres.
        for (i, t) in app.tabs.iter().enumerate().filter(|x| x.0 != active) {
            self.tab(app, &l, i, t, false, accent);
        }
        if let Some(t) = app.tabs.get(active) {
            self.tab(app, &l, active, t, true, accent);
        }
        if let Some(i) = app.drop_at {
            let x = l.tab_x(i) - 1.0;
            self.fill(rect(x - 1.5, 6.0, x + 1.5, TABS_H - 2.0), 1.5, accent);
        }

        let on = |h: Hit| app.hover == h;
        let button = |hit: Hit, glyph: &str, enabled: bool| {
            let r = l.rect_of(hit);
            if on(hit) && enabled {
                self.fill(r, 8.0, p.hover);
            }
            self.write(glyph, &self.icon, r, p.text, if enabled { 1.0 } else { 0.3 });
        };
        let cur = app.tabs.get(active);
        button(Hit::Plus, "\u{E710}", true);
        button(Hit::Back, "\u{E72B}", cur.is_some_and(|t| t.back));
        button(Hit::Forward, "\u{E72A}", cur.is_some_and(|t| t.forward));
        button(Hit::Reload, if cur.is_some_and(|t| t.loading) { "\u{E711}" } else { "\u{E72C}" }, !blank);
        button(Hit::Menu, "\u{E712}", true);
        if sh.updated {
            let r = l.rect_of(Hit::Menu);
            self.fill(rect(r.right - 11.0, r.top + 5.0, r.right - 4.0, r.top + 12.0), 3.5, accent);
        }

        let f = l.field();
        self.fill(f, 10.0, p.field);
        if app.editing {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect(f.left + 0.75, f.top + 0.75, f.right - 0.75, f.bottom - 0.75),
                radiusX: 9.5,
                radiusY: 9.5,
            };
            unsafe { self.rt.DrawRoundedRectangle(&rr, self.ink(accent, 1.0), 1.5, None) };
        }
        let secure = cur.is_some_and(|t| t.url.starts_with("https://")) && !app.editing;
        let insecure = cur.is_some_and(|t| t.url.starts_with("http://")) && !app.editing;
        let glyph = if secure { "\u{E72E}" } else if insecure { "\u{E7BA}" } else { "\u{E721}" };
        if on(Hit::Lock) {
            self.fill(l.rect_of(Hit::Lock), 7.0, p.hover);
        }
        self.write(glyph, &self.icon, rect(f.left + 4.0, f.top, f.left + 34.0, f.bottom), p.dim, 1.0);
        if let Some(z) = cur.and_then(Tab::zoomed) {
            let r = l.rect_of(Hit::Zoom);
            self.fill(r, 7.0, if on(Hit::Zoom) { p.hover } else { p.raised });
            self.write(&format!("{} %", (z * 100.0).round()), &self.label, r, p.text, 1.0);
        }

        let fav = cur.is_some_and(|t| t.shows_page() && sh.favs.iter().any(|f| f.url == t.url));
        if cur.is_some_and(|t| t.shows_page()) {
            let r = l.rect_of(Hit::Star);
            if on(Hit::Star) {
                self.fill(r, 8.0, p.hover);
            }
            let (g, c) = if fav { ("\u{E735}", accent) } else { ("\u{E734}", p.dim) };
            self.write(g, &self.icon, r, c, 1.0);
        }
        for (i, r) in l.favs.iter().enumerate() {
            if on(Hit::Fav(i)) {
                self.fill(*r, 7.0, p.hover);
            }
            self.site(sh, &sh.favs[i].url, r.left + 9.0, r.top + 6.0, p.dim);
            let t = rect(r.left + 31.0, r.top, r.right - 6.0, r.bottom);
            self.write(&sh.favs[i].title, &self.text, t, p.text, 1.0);
        }
        if let Some(r) = l.more {
            if on(Hit::FavMore) {
                self.fill(r, 7.0, p.hover);
            }
            self.write("\u{E712}", &self.icon, r, p.text, 1.0);
        }

        for (i, e) in sh.exts.iter().enumerate().take(l.exts) {
            let r = l.ext(i);
            if on(Hit::Ext(i)) {
                self.fill(r, 8.0, p.hover);
            }
            let c = rect(r.left + 8.0, r.top + 8.0, r.right - 8.0, r.bottom - 8.0);
            match &e.icon {
                Some(b) => self.image(b, c, 1.0),
                None if e.man.folder == crate::blocker::FOLDER => self.write("\u{EA18}", &self.icon, r, p.text, 1.0),
                None => self.write("\u{EA86}", &self.icon, r, p.text, 1.0),
            }
        }

        for (hit, glyph) in
            [(Hit::Min, "\u{E921}"), (Hit::Max, if maximized { "\u{E923}" } else { "\u{E922}" }), (Hit::Close, "\u{E8BB}")]
        {
            let r = l.rect_of(hit);
            let red = hit == Hit::Close && on(hit);
            if on(hit) {
                unsafe { self.rt.FillRectangle(&r, self.ink(if red { 0xC42B1C } else { p.hover }, 1.0)) };
            }
            self.write(glyph, &self.small, r, if red { 0xFFFFFF } else { p.text }, 1.0);
        }

        if app.page.is_some() {
            self.page(app, sh, w, h, l.bar);
        } else if blank && cur.is_none_or(|t| !t.loading) {
            self.blank(app, sh, w, h, l.bar, accent);
        }
        unsafe { self.rt.EndDraw(None, None) }
    }

    /// Icône d'un site, ou un globe si elle n'est pas connue.
    pub fn site(&self, sh: &Shared, url: &str, x: f32, y: f32, dim: u32) {
        match sh.icons.get(crate::config::host(url)) {
            Some(b) => self.image(b, rect(x, y, x + 16.0, y + 16.0), 1.0),
            None => self.write("\u{E774}", &self.icon, rect(x - 4.0, y - 4.0, x + 20.0, y + 20.0), dim, 1.0),
        }
    }

    pub fn page(&self, app: &App, sh: &Shared, w: f32, h: f32, bar: f32) {
        let (Some(pg), p) = (&app.page, app.palette) else { return };
        let f = Frame::new(w, h, bar);
        let title = if pg.settings { T::Settings } else if pg.history { T::History } else { T::Favorites };
        self.write(t(title), &self.title, f.title(), p.text, 1.0);
        self.fill(f.field(), 10.0, p.field);
        let q = f.field();
        self.write("\u{E721}", &self.icon, rect(q.left + 4.0, q.top, q.left + 34.0, q.bottom), p.dim, 1.0);
        if pg.history && !sh.history.items.is_empty() {
            let r = f.clear();
            self.fill(r, 8.0, if app.hover == Hit::ClearAll { p.hover } else { p.field });
            self.write(t(T::ClearHistory), &self.text, rect(r.left + 16.0, r.top, r.right, r.bottom), p.text, 1.0);
        }
        if pg.rows.is_empty() {
            let s = match (pg.query.trim().is_empty(), pg.history) {
                (false, _) => t(T::NoResults),
                _ if pg.settings => "",
                (_, true) => t(T::HistoryEmpty),
                _ => t(T::FavoritesEmpty),
            };
            self.write(s, &self.text, rect(f.left, f.top, f.right, f.top + 40.0), p.dim, 1.0);
            return;
        }
        unsafe { self.rt.PushAxisAlignedClip(&rect(0.0, f.top, w, h), D2D1_ANTIALIAS_MODE_ALIASED) };
        // « 6:52 PM » demande plus de place que « 18:52 ».
        let long = pg.rows.iter().any(|r| matches!(r, Row::Item { time, .. } if time.len() > 5));
        let column = if long { 72.0 } else { 48.0 };
        for i in f.visible(pg) {
            let r = f.row(pg, i);
            let (url, title, time) = match &pg.rows[i] {
                Row::Day(d) => {
                    self.write(d, &self.strong, rect(r.left + 12.0, r.top + 10.0, r.right, r.bottom), p.text, 1.0);
                    continue;
                }
                Row::Item { url, title, time } => (url, title, time),
                Row::Key { label, keys } => {
                    let k = self.width(keys) + 4.0;
                    self.write(label, &self.text, rect(r.left + 12.0, r.top, r.right - k - 26.0, r.bottom), p.text, 1.0);
                    self.write(keys, &self.text, rect(r.right - 14.0 - k, r.top, r.right, r.bottom), p.dim, 1.0);
                    continue;
                }
                Row::Opt { label, value, .. } => {
                    self.option(&r, label, value, app.hover == Hit::Row(i) || pg.pick == Some(i), p, if app.private { PRIVATE_ACCENT } else { sh.config.accent });
                    continue;
                }
            };
            let over = app.hover == Hit::Row(i) || app.hover == Hit::RowDelete(i) || pg.pick == Some(i);
            if over {
                self.fill(r, 8.0, p.hover);
            }
            let mut x = r.left + 12.0;
            if !time.is_empty() {
                self.write(time, &self.text, rect(x, r.top, x + column - 4.0, r.bottom), p.dim, 1.0);
                x += column;
            }
            self.site(sh, url, x, r.top + 12.0, p.dim);
            let end = r.right - 44.0;
            let mid = x + 26.0 + (end - x - 26.0) * 0.68;
            let t = if title.is_empty() { url } else { title };
            self.write(t, &self.text, rect(x + 26.0, r.top, mid - 12.0, r.bottom), p.text, 1.0);
            self.write(store::bare_host(url), &self.text, rect(mid, r.top, end, r.bottom), p.dim, 1.0);
            if over {
                let c = if app.hover == Hit::RowDelete(i) { p.text } else { p.dim };
                self.write("\u{E8BB}", &self.small, f.cross(&r), c, 1.0);
            }
        }
        unsafe { self.rt.PopAxisAlignedClip() };
        let max = f.max_scroll(pg);
        if max > 0.0 {
            let view = h - f.top - 8.0;
            let len = (view * view / (view + max)).max(32.0);
            let y = f.top + (view - len) * pg.scroll / max;
            self.fill(rect(w - 8.0, y, w - 4.0, y + len), 2.0, p.dim);
        }
    }

    /// Ligne de réglage : libellé à gauche ; interrupteur, valeur ou couleur à droite.
    fn option(&self, r: &D2D_RECT_F, label: &str, value: &Widget, over: bool, p: Palette, accent: u32) {
        if over {
            self.fill(*r, 8.0, p.hover);
        }
        let (mid, right) = ((r.top + r.bottom) / 2.0, r.right - 14.0);
        let mut end = right - 24.0;
        match value {
            Widget::Toggle(on) => {
                let b = rect(right - 38.0, mid - 10.0, right, mid + 10.0);
                self.fill(b, 10.0, if *on { accent } else { p.dim });
                let x = if *on { b.right - 17.0 } else { b.left + 3.0 };
                self.fill(rect(x, mid - 7.0, x + 14.0, mid + 7.0), 7.0, if *on { ink_on(accent) } else { p.raised });
                end = b.left;
            }
            Widget::Text(v) => {
                let w = (self.width(v) + 4.0).min((r.right - r.left) * 0.5);
                self.write(v, &self.text, rect(right - 22.0 - w, r.top, right - 22.0, r.bottom), p.dim, 1.0);
                self.write("\u{E70D}", &self.small, rect(right - 16.0, r.top, right, r.bottom), p.dim, 1.0);
                end = right - 22.0 - w;
            }
            Widget::Color(c) => {
                self.fill(rect(right - 38.0, mid - 10.0, right, mid + 10.0), 10.0, *c);
                end = right - 38.0;
            }
            Widget::Action => {
                self.write("\u{E76C}", &self.small, rect(right - 16.0, r.top, right, r.bottom), p.dim, 1.0)
            }
        }
        self.write(label, &self.text, rect(r.left + 12.0, r.top, end - 12.0, r.bottom), p.text, 1.0);
    }

    pub fn paint_list(&self, app: &App, sh: &Shared, hdc: HDC, rc: RECT, row: f32) -> Result<()> {
        let (s, p, w) = (app.scale, app.palette, rc.right as f32 / app.scale);
        unsafe {
            self.rt.BindDC(hdc, &rc)?;
            self.rt.SetDpi(96.0 * s, 96.0 * s);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(p.field, 1.0)));
        }
        for (i, g) in app.sugg.iter().enumerate() {
            let y = 4.0 + i as f32 * row;
            if app.lit() == Some(i) || app.over == Some(i) {
                self.fill(rect(4.0, y, w - 4.0, y + row), 7.0, p.hover);
            }
            if let Some((_, glyph)) = g.cmd {
                let accent = if app.private { PRIVATE_ACCENT } else { sh.config.accent };
                self.write(glyph, &self.icon, rect(8.0, y, 32.0, y + row), accent, 1.0);
                let k = if g.url.is_empty() { 0.0 } else { self.width(&g.url) + 8.0 };
                self.write(&g.title, &self.text, rect(38.0, y, w - k - 24.0, y + row), p.text, 1.0);
                self.write(&g.url, &self.text, rect(w - k - 12.0, y, w - 8.0, y + row), p.dim, 1.0);
                continue;
            }
            self.site(sh, &g.url, 12.0, y + (row - 16.0) / 2.0, p.dim);
            let mid = 38.0 + (w - 76.0) * 0.58;
            let t = if g.title.is_empty() { &g.url } else { &g.title };
            self.write(t, &self.text, rect(38.0, y, mid - 12.0, y + row), p.text, 1.0);
            let u = g.url.split_once("://").map_or(g.url.as_str(), |x| x.1);
            let u = u.strip_prefix("www.").unwrap_or(u);
            let (u, c) = if g.tab.is_some() { (crate::lang::t(T::SwitchTab), p.text) } else { (u.strip_suffix('/').unwrap_or(u), p.dim) };
            let x = if g.tab.is_some() { mid + 20.0 } else { mid };
            if g.tab.is_some() {
                self.write("\u{E8A7}", &self.small, rect(mid - 2.0, y, mid + 14.0, y + row), p.text, 1.0);
            }
            self.write(u, &self.text, rect(x, y, w - 40.0, y + row), c, 1.0);
            if g.fav {
                self.write("\u{E735}", &self.small, rect(w - 36.0, y, w - 12.0, y + row), if app.private { PRIVATE_ACCENT } else { sh.config.accent }, 1.0);
            }
        }
        unsafe { self.rt.EndDraw(None, None) }
    }

    fn tab(&self, app: &App, l: &Layout, i: usize, t: &Tab, active: bool, accent: u32) {
        let p = app.palette;
        let mut r = l.tab(i);
        if let Some(d) = app.drag.as_ref().filter(|d| d.moving && d.id == t.id) {
            let x = (d.x - d.grab).clamp(0.0, (l.w - (r.right - r.left)).max(0.0));
            r = rect(x, r.top, x + r.right - r.left, r.bottom);
        }
        let over = matches!(app.hover, Hit::Tab(n) | Hit::TabClose(n) | Hit::TabSound(n) if n == i);
        if active {
            self.fill(rect(r.left, r.top, r.right, r.bottom + 2.0), 9.0, p.raised);
            unsafe {
                self.rt.FillRectangle(&rect(r.left, r.bottom - 8.0, r.right, TABS_H), self.ink(p.raised, 1.0));
            }
        } else if over {
            self.fill(r, 9.0, p.hover);
        }
        let alpha = if t.sleeping { 0.5 } else { 1.0 };
        let narrow = t.pinned || l.tab_w < 56.0;
        let ix = if narrow { (r.left + r.right) / 2.0 - 8.0 } else { r.left + 10.0 };
        let ir = rect(ix, 15.0, ix + 16.0, 31.0);
        let wide = rect(ix - 4.0, 11.0, ix + 20.0, 35.0);
        if t.loading {
            self.write("\u{E895}", &self.icon, wide, accent, 1.0);
        } else if let Some(b) = &t.icon {
            self.image(b, ir, alpha);
        } else {
            let g = match t.url.as_str() {
                "" => "\u{E710}",
                HISTORY => "\u{E81C}",
                FAVORITES => "\u{E734}",
                SETTINGS => "\u{E713}",
                _ => "\u{E774}",
            };
            self.write(g, &self.icon, wide, p.dim, alpha);
        }
        let speaker = if t.muted { "\u{E74F}" } else { "\u{E767}" };
        let button = t.sound && l.has_sound(i);
        if t.sound && !button {
            // Pas la place d'un bouton : une pastille sur l'icône, et le menu de l'onglet pour couper.
            let b = rect(ix + 7.0, 9.0, ix + 23.0, 25.0);
            self.fill(b, 8.0, if active { p.raised } else { p.base });
            self.write(speaker, &self.small, b, accent, 1.0);
        }
        if narrow {
            return;
        }
        let close = l.has_close(i, app.active_index());
        let mut end = if close { r.right - 30.0 } else { r.right - 6.0 };
        if button {
            let s = l.tab_sound(i, app.active_index());
            let s = rect(s.left + r.left - l.tab(i).left, s.top, s.right + r.left - l.tab(i).left, s.bottom);
            if app.hover == Hit::TabSound(i) {
                self.fill(s, 6.0, if active { p.hover } else { p.base });
            }
            self.write(speaker, &self.icon, s, if t.muted { p.dim } else { accent }, 1.0);
            end = s.left - 4.0;
        }
        let c = if active || over { p.text } else { p.dim };
        self.write(t.label(), &self.text, rect(r.left + 34.0, r.top, end.max(r.left + 34.0), r.bottom), c, alpha);
        if close && (active || over) {
            let c = rect(r.right - 28.0, r.top + 6.0, r.right - 6.0, r.bottom - 6.0);
            if app.hover == Hit::TabClose(i) {
                self.fill(c, 6.0, if active { p.hover } else { p.base });
            }
            self.write("\u{E8BB}", &self.small, c, p.text, 1.0);
        }
    }

    /// Nouvel onglet : la tuile « Op » et les sites fréquents, ou ce que fait la navigation privée.
    fn blank(&self, app: &App, sh: &Shared, w: f32, h: f32, bar: f32, accent: u32) {
        let p = app.palette;
        let place = blank(w, h, bar, if app.private { 0 } else { sh.tops() });
        let (x, y) = ((w / 2.0 - TILE / 2.0).round(), place.0);
        let ink = ink_on(accent);
        self.fill(rect(x, y, x + TILE, y + TILE), 35.0, accent);
        self.write("119", &self.title, rect(x + 20.0, y + 12.0, x + 100.0, y + 46.0), ink, 1.0);
        self.write("Op", &self.symbol, rect(x + 18.0, y + 48.0, x + 146.0, y + 130.0), ink, 1.0);
        if app.private {
            let (c, y) = ((w - 48.0).min(460.0) / 2.0, y + TILE + 20.0);
            self.write(t(T::Private), &self.letter, rect(w / 2.0 - c, y, w / 2.0 + c, y + 30.0), p.text, 1.0);
            self.write(t(T::PrivateNote), &self.note, rect(w / 2.0 - c, y + 36.0, w / 2.0 + c, y + 120.0), p.dim, 1.0);
        }
        for (i, url) in sh.top.iter().enumerate().take(place.1) {
            let r = top_rect(i, w, place);
            let (c, name) = ((r.left + r.right) / 2.0, store::bare_host(url));
            let b = rect(c - 24.0, r.top + 6.0, c + 24.0, r.top + 54.0);
            self.fill(b, 14.0, if app.hover == Hit::Top(i) { p.hover } else { p.field });
            match sh.icons.get(crate::config::host(url)) {
                Some(icon) => self.image(icon, rect(c - 12.0, b.top + 12.0, c + 12.0, b.top + 36.0), 1.0),
                None => {
                    let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                    self.write(&first, &self.letter, b, p.text, 1.0);
                }
            }
            self.write(name, &self.label, rect(r.left + 4.0, b.bottom + 6.0, r.right - 4.0, r.bottom), p.dim, 1.0);
        }
    }
}

/// Encre sombre ou claire selon la couleur de fond, pour rester lisible.
pub fn ink_on(c: u32) -> u32 {
    let light = 0.3 * (c >> 16 & 255) as f32 + 0.59 * (c >> 8 & 255) as f32 + 0.11 * (c & 255) as f32;
    if light > 120.0 { 0x08201A } else { 0xFFFFFF }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clics() {
        let l = Layout::new(1200.0, 3, 1, 2, &[100.0, 120.0]);
        let mid = |r: D2D_RECT_F| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        for h in [
            Hit::Tab(0), Hit::Tab(2), Hit::TabClose(1), Hit::Plus, Hit::Back, Hit::Forward, Hit::Reload,
            Hit::Address, Hit::Star, Hit::Fav(0), Hit::Fav(1), Hit::Ext(0), Hit::Ext(1), Hit::Menu, Hit::Min, Hit::Max, Hit::Close,
        ] {
            let (x, y) = mid(l.rect_of(h));
            assert_eq!(l.hit(x, y, 0), h);
        }
        assert!(!l.has_close(0, 0) && l.tab(0).right < 60.0);
        for i in 0..3 {
            assert_eq!(l.index_at(l.tab_x(i), i < l.pins), i);
        }
        assert_eq!(l.hit(900.0, 20.0, 0), Hit::Caption);
        assert_eq!(l.hit(10.0, l.bar + 1.0, 0), Hit::None);
    }

    #[test]
    fn onglet_etroit_sans_croix() {
        let l = Layout::new(900.0, 20, 0, 0, &[500.0, 500.0]);
        assert!(l.favs.len() == 1 && l.more.is_some());
        let c = l.tab_close(3);
        assert!(!matches!(l.hit(c.left + 2.0, c.top + 2.0, 3), Hit::TabClose(_)));
    }
}
