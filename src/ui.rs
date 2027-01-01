//! Mise en page et dessin de la barre, en Direct2D logiciel (aucun périphérique 3D chargé).
use crate::{
    lang::{T, t},
    panel::{Frame, Row},
    state::{App, FAVORITES, HISTORY, Shared, Tab},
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
const ICON: &str = "Segoe Fluent Icons";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    None,
    Caption,
    Tab(usize),
    TabClose(usize),
    Plus,
    Back,
    Forward,
    Reload,
    Address,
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
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: u32,
    pub raised: u32,
    pub field: u32,
    pub hover: u32,
    pub text: u32,
    pub dim: u32,
}
pub const DARK: Palette =
    Palette { base: 0x17191B, raised: 0x282B2E, field: 0x1E2123, hover: 0x2F3336, text: 0xECEEEF, dim: 0x9BA2A6 };
pub const LIGHT: Palette =
    Palette { base: 0xE3E7E6, raised: 0xFBFCFC, field: 0xF0F3F2, hover: 0xD3D9D7, text: 0x1A1E1D, dim: 0x59625F };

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
    pub exts: usize,
    /// Hauteur de toute la barre, favoris compris.
    pub bar: f32,
    pub favs: Vec<D2D_RECT_F>,
    /// Bouton des favoris qui ne tiennent pas dans la largeur.
    pub more: Option<D2D_RECT_F>,
}
impl Layout {
    pub fn new(w: f32, tabs: usize, exts: usize, fav_widths: &[f32]) -> Self {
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
        let room = w - 8.0 - 36.0 - 40.0 - 3.0 * CAP_W;
        Self { w, tabs, exts, bar, favs, more, tab_w: (room / tabs.max(1) as f32).clamp(28.0, 224.0) }
    }
    pub fn tab(&self, i: usize) -> D2D_RECT_F {
        let x = 8.0 + i as f32 * self.tab_w;
        rect(x, 6.0, x + self.tab_w - 2.0, TABS_H - 2.0)
    }
    pub fn tab_close(&self, i: usize) -> D2D_RECT_F {
        let t = self.tab(i);
        rect(t.right - 28.0, t.top + 6.0, t.right - 6.0, t.bottom - 6.0)
    }
    pub fn plus(&self) -> D2D_RECT_F {
        let x = 10.0 + self.tabs as f32 * self.tab_w;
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
        self.tab_w >= 90.0 || (i == active && self.tab_w >= 56.0)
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

pub struct Painter {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    wic: IWICImagingFactory,
    text: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    small: IDWriteTextFormat,
    symbol: IDWriteTextFormat,
    title: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    dw: IDWriteFactory,
}

pub fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a }
}

impl Painter {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let rt = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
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
            Ok(Self {
                text,
                icon: fmt(ICON, 14.0, 400, true)?,
                small: fmt(ICON, 9.5, 400, true)?,
                symbol: fmt("Segoe UI Variable Display", 58.0, 600, false)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                title: fmt("Segoe UI Variable Display", 26.0, 600, false)?,
                strong: fmt("Segoe UI Variable Text", 13.0, 600, false)?,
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
            let f = d.GetFrame(0)?;
            let c = self.wic.CreateFormatConverter()?;
            c.Initialize(
                &f,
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

    fn ink(&self, c: u32, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c, a)) };
        &self.brush
    }
    fn fill(&self, r: D2D_RECT_F, radius: f32, c: u32) {
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
            self.rt.FillRoundedRectangle(&rr, self.ink(c, 1.0));
        }
    }
    fn write(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: u32, a: f32) {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.rt.DrawText(&t, f, &r, self.ink(c, a), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL)
        }
    }
    fn image(&self, b: &ID2D1Bitmap, r: D2D_RECT_F, a: f32) {
        unsafe { self.rt.DrawBitmap(b, Some(&r), a, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
    }

    pub fn width(&self, s: &str) -> f32 {
        let t: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if let Ok(l) = self.dw.CreateTextLayout(&t, &self.text, 4000.0, 40.0) {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.widthIncludingTrailingWhitespace.ceil()
    }

    pub fn paint(&self, app: &App, sh: &Shared, hdc: HDC, client: RECT, maximized: bool) -> Result<()> {
        let s = app.scale;
        let p = app.palette;
        let accent = sh.config.accent;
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
            let x = 7.0 + i as f32 * l.tab_w;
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
        self.write(glyph, &self.icon, rect(f.left + 4.0, f.top, f.left + 34.0, f.bottom), p.dim, 1.0);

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

        for (i, e) in sh.exts.iter().enumerate() {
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
            self.tile(w, h, accent, &p);
        }
        unsafe { self.rt.EndDraw(None, None) }
    }

    /// Icône d'un site, ou un globe si elle n'est pas connue.
    fn site(&self, sh: &Shared, url: &str, x: f32, y: f32, dim: u32) {
        match sh.icons.get(crate::config::host(url)) {
            Some(b) => self.image(b, rect(x, y, x + 16.0, y + 16.0), 1.0),
            None => self.write("\u{E774}", &self.icon, rect(x - 4.0, y - 4.0, x + 20.0, y + 20.0), dim, 1.0),
        }
    }

    fn page(&self, app: &App, sh: &Shared, w: f32, h: f32, bar: f32) {
        let (Some(pg), p) = (&app.page, app.palette) else { return };
        let f = Frame::new(w, h, bar);
        self.write(if pg.history { t(T::History) } else { t(T::Favorites) }, &self.title, f.title(), p.text, 1.0);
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
            };
            let over = app.hover == Hit::Row(i) || app.hover == Hit::RowDelete(i);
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
            if app.picked == Some(i) {
                self.fill(rect(4.0, y, w - 4.0, y + row), 7.0, p.hover);
            }
            self.site(sh, &g.url, 12.0, y + (row - 16.0) / 2.0, p.dim);
            let mid = 38.0 + (w - 76.0) * 0.58;
            let t = if g.title.is_empty() { &g.url } else { &g.title };
            self.write(t, &self.text, rect(38.0, y, mid - 12.0, y + row), p.text, 1.0);
            let u = g.url.split_once("://").map_or(g.url.as_str(), |x| x.1);
            let u = u.strip_prefix("www.").unwrap_or(u);
            self.write(u.strip_suffix('/').unwrap_or(u), &self.text, rect(mid, y, w - 40.0, y + row), p.dim, 1.0);
            if g.fav {
                self.write("\u{E735}", &self.small, rect(w - 36.0, y, w - 12.0, y + row), sh.config.accent, 1.0);
            }
        }
        unsafe { self.rt.EndDraw(None, None) }
    }

    fn tab(&self, app: &App, l: &Layout, i: usize, t: &Tab, active: bool, accent: u32) {
        let p = app.palette;
        let mut r = l.tab(i);
        if let Some(d) = app.drag.as_ref().filter(|d| d.moving && d.id == t.id) {
            let x = (d.x - d.grab).clamp(0.0, (l.w - l.tab_w).max(0.0));
            r = rect(x, r.top, x + r.right - r.left, r.bottom);
        }
        let over = app.hover == Hit::Tab(i) || app.hover == Hit::TabClose(i);
        if active {
            self.fill(rect(r.left, r.top, r.right, r.bottom + 2.0), 9.0, p.raised);
            unsafe {
                self.rt.FillRectangle(&rect(r.left, r.bottom - 8.0, r.right, TABS_H), self.ink(p.raised, 1.0));
            }
        } else if over {
            self.fill(r, 9.0, p.hover);
        }
        let alpha = if t.sleeping { 0.5 } else { 1.0 };
        let narrow = l.tab_w < 56.0;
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
                _ => "\u{E774}",
            };
            self.write(g, &self.icon, wide, p.dim, alpha);
        }
        if narrow {
            return;
        }
        let close = l.has_close(i, app.active_index());
        let end = if close { r.right - 30.0 } else { r.right - 6.0 };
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

    /// Page d'un nouvel onglet : la case « Op » du tableau périodique.
    fn tile(&self, w: f32, h: f32, accent: u32, p: &Palette) {
        let (x, y) = ((w / 2.0 - 74.0).round(), ((BAR_H + h) / 2.0 - 96.0).round().max(BAR_H + 12.0));
        unsafe {
            self.rt.DrawRectangle(&rect(x, y, x + 148.0, y + 148.0), self.ink(accent, 1.0), 2.0, None);
        }
        self.write("119", &self.text, rect(x + 13.0, y + 8.0, x + 80.0, y + 30.0), p.dim, 1.0);
        self.write("Op", &self.symbol, rect(x + 11.0, y + 32.0, x + 146.0, y + 106.0), p.text, 1.0);
        self.write("Optimium", &self.text, rect(x + 13.0, y + 114.0, x + 140.0, y + 138.0), p.dim, 1.0);
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clics() {
        let l = Layout::new(1200.0, 3, 2, &[100.0, 120.0]);
        let mid = |r: D2D_RECT_F| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        for h in [
            Hit::Tab(0), Hit::Tab(2), Hit::TabClose(1), Hit::Plus, Hit::Back, Hit::Forward, Hit::Reload,
            Hit::Address, Hit::Star, Hit::Fav(0), Hit::Fav(1), Hit::Ext(0), Hit::Ext(1), Hit::Menu, Hit::Min, Hit::Max, Hit::Close,
        ] {
            let (x, y) = mid(l.rect_of(h));
            assert_eq!(l.hit(x, y, 0), h);
        }
        assert_eq!(l.hit(900.0, 20.0, 0), Hit::Caption);
        assert_eq!(l.hit(10.0, l.bar + 1.0, 0), Hit::None);
    }

    #[test]
    fn onglet_etroit_sans_croix() {
        let l = Layout::new(900.0, 20, 0, &[500.0, 500.0]);
        assert!(l.favs.len() == 1 && l.more.is_some());
        let c = l.tab_close(3);
        assert!(!matches!(l.hit(c.left + 2.0, c.top + 2.0, 3), Hit::TabClose(_)));
    }
}
