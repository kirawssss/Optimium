//! Pages natives (historique, favoris) et liste de suggestions sous la barre d'adresse.
use crate::lang::{T, t};
use crate::{
    settings::{self, Opt, Widget},
    state::*,
    store,
    ui::*,
};
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Dwm::*, Gdi::*},
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::*,
};

pub enum Row {
    Day(String),
    Item { url: String, title: String, time: String },
    Opt { opt: Opt, label: String, value: Widget },
    /// Rappel d'un raccourci clavier.
    Key { label: String, keys: String },
}
impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Day(_) => 46.0,
            Row::Item { .. } => 40.0,
            Row::Opt { .. } => 44.0,
            Row::Key { .. } => 34.0,
        }
    }
    /// On peut agir dessus.
    fn active(&self) -> bool {
        matches!(self, Row::Item { .. } | Row::Opt { .. })
    }
}

thread_local! {
    /// Largeur du bouton « Effacer l'historique », selon la langue.
    pub static CLEAR: std::cell::Cell<f32> = const { std::cell::Cell::new(136.0) };
}

pub struct Page {
    pub history: bool,
    pub settings: bool,
    pub query: String,
    pub rows: Vec<Row>,
    /// Position de chaque ligne, puis hauteur totale.
    ys: Vec<f32>,
    pub scroll: f32,
    /// Ligne choisie au clavier.
    pub pick: Option<usize>,
}

impl Page {
    pub fn top_of(&self, i: usize) -> f32 {
        self.ys[i]
    }

    pub fn new(s: &Shared, url: &str, query: &str, scroll: f32) -> Self {
        let (history, settings) = (url == HISTORY, url == SETTINGS);
        let w = store::words(query);
        let (mut rows, now) = (vec![], store::now());
        if settings {
            rows = settings::rows(s, &w);
        } else if history {
            let mut last = String::new();
            for e in s.history.items.iter().rev().filter(|e| w.is_empty() || store::matches(&w, &e.url, &e.title)) {
                let d = store::day(e.last, now);
                if d != last {
                    rows.push(Row::Day(d.clone()));
                    last = d;
                }
                rows.push(Row::Item { url: e.url.clone(), title: e.title.clone(), time: store::clock(e.last) });
            }
        } else {
            let list = s.favs.iter().filter(|f| w.is_empty() || store::matches(&w, &f.url, &f.title));
            rows.extend(list.map(|f| Row::Item { url: f.url.clone(), title: f.title.clone(), time: String::new() }));
        }
        let mut ys = vec![0.0];
        for r in &rows {
            ys.push(ys[ys.len() - 1] + r.height());
        }
        Self { history, settings, query: query.into(), rows, ys, scroll, pick: None }
    }
}

/// Place des éléments de la page dans la fenêtre, en pixels logiques.
#[derive(Clone, Copy)]
pub struct Frame {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}
impl Frame {
    pub fn new(w: f32, h: f32, bar: f32) -> Self {
        let c = (w - 48.0).clamp(200.0, 760.0);
        Self { left: ((w - c) / 2.0).round(), right: ((w + c) / 2.0).round(), top: bar + 124.0, bottom: h }
    }
    pub fn title(&self) -> D2D_RECT_F {
        rect(self.left, self.top - 104.0, self.right, self.top - 68.0)
    }
    pub fn field(&self) -> D2D_RECT_F {
        rect(self.left, self.top - 56.0, self.right, self.top - 20.0)
    }
    pub fn clear(&self) -> D2D_RECT_F {
        rect(self.right - CLEAR.get(), self.top - 102.0, self.right, self.top - 70.0)
    }
    pub fn row(&self, p: &Page, i: usize) -> D2D_RECT_F {
        let y = self.top - p.scroll;
        rect(self.left, y + p.ys[i], self.right, y + p.ys[i + 1])
    }
    pub fn cross(&self, r: &D2D_RECT_F) -> D2D_RECT_F {
        rect(self.right - 36.0, r.top + 6.0, self.right - 8.0, r.bottom - 6.0)
    }
    pub fn max_scroll(&self, p: &Page) -> f32 {
        (p.ys[p.rows.len()] + 24.0 - (self.bottom - self.top)).max(0.0)
    }
    pub fn visible(&self, p: &Page) -> std::ops::Range<usize> {
        let a = p.ys.partition_point(|y| *y <= p.scroll).saturating_sub(1);
        let b = p.ys.partition_point(|y| *y < p.scroll + self.bottom - self.top);
        a.min(p.rows.len())..b.min(p.rows.len())
    }
    pub fn hit(&self, p: &Page, x: f32, y: f32) -> Hit {
        if p.history && inside(&self.clear(), x, y) {
            return Hit::ClearAll;
        }
        if y < self.top || x < self.left || x >= self.right {
            return Hit::None;
        }
        for i in self.visible(p) {
            let r = self.row(p, i);
            if p.rows[i].active() && inside(&r, x, y) {
                let cross = !p.settings && inside(&self.cross(&r), x, y);
                return if cross { Hit::RowDelete(i) } else { Hit::Row(i) };
            }
        }
        Hit::None
    }
}

pub fn frame(a: &App, bar: f32) -> Frame {
    let c = crate::client(a.hwnd);
    Frame::new(c.right as f32 / a.scale, c.bottom as f32 / a.scale, bar)
}

/// Reconstruit la page affichée, par exemple après une suppression ou un changement de filtre.
pub fn refresh(keep_scroll: bool) {
    with(|a| {
        let url = a.current().map(|t| t.url.clone()).unwrap_or_default();
        a.page = is_native(&url).then(|| {
            let q = crate::text_of(a.search);
            let (scroll, pick) = a.page.as_ref().filter(|_| keep_scroll).map_or((0.0, None), |p| (p.scroll, p.pick));
            let mut p = sh(|s| Page::new(s, &url, &q, scroll));
            // Après une suppression, la ligne suivante prend la place ; à défaut, la précédente.
            p.pick = pick.and_then(|i| {
                let on = |i: &usize| p.rows[*i].active();
                (i..p.rows.len()).find(on).or_else(|| (0..i.min(p.rows.len())).rev().find(on))
            });
            p
        });
        scroll_by(a, 0.0);
    });
    redraw();
}

pub fn scroll_by(a: &mut App, dy: f32) {
    let f = frame(a, a.layout().bar);
    if let Some(p) = &mut a.page {
        p.scroll = (p.scroll + dy).clamp(0.0, f.max_scroll(p));
    }
}

/// Avance de `d` lignes au clavier ; remonter au-delà de la première rend la main à la recherche.
pub fn move_row(d: i32) {
    with(|a| {
        let f = frame(a, a.layout().bar);
        let Some(p) = &mut a.page else { return };
        let list: Vec<usize> = (0..p.rows.len()).filter(|i| p.rows[*i].active()).collect();
        let at = p.pick.and_then(|i| list.iter().position(|x| *x == i)).map_or(-1, |i| i as i32);
        if list.is_empty() {
            return;
        }
        let to = (at + d).min(list.len() as i32 - 1);
        p.pick = (to >= 0).then(|| list[to as usize]);
        let Some(i) = p.pick else { return p.scroll = 0.0 };
        // Le titre du groupe reste visible au-dessus de sa première ligne.
        let top = if i > 0 && matches!(p.rows[i - 1], Row::Day(_)) { p.ys[i - 1] } else { p.ys[i] };
        let view = f.bottom - f.top;
        p.scroll = p.scroll.max(p.ys[i + 1] + 16.0 - view).min(top).clamp(0.0, f.max_scroll(p));
        a.hover = Hit::None;
    });
    redraw();
}

/// Ligne choisie ; quand on a filtré sans choisir, la première.
pub fn picked_row() -> Option<usize> {
    with(|a| {
        let p = a.page.as_ref()?;
        p.pick.or_else(|| if p.query.trim().is_empty() { None } else { p.rows.iter().position(Row::active) })
    })
    .flatten()
}

/// Où ouvrir la liste de choix d'un réglage ouvert au clavier, en pixels de la fenêtre.
pub fn pick_point() -> Option<(i32, i32)> {
    with(|a| {
        let f = frame(a, a.layout().bar);
        let p = a.page.as_ref()?;
        let r = f.row(p, p.pick?);
        Some((((r.right - 220.0) * a.scale) as i32, (r.bottom * a.scale) as i32))
    })
    .flatten()
}

pub fn row_url(i: usize) -> Option<String> {
    with(|a| match a.page.as_ref()?.rows.get(i)? {
        Row::Item { url, .. } => Some(url.clone()),
        _ => None,
    })
    .flatten()
}

pub fn row_opt(i: usize) -> Option<Opt> {
    with(|a| match a.page.as_ref()?.rows.get(i)? {
        Row::Opt { opt, .. } => Some(*opt),
        _ => None,
    })
    .flatten()
}

pub fn delete_row(i: usize) {
    let Some(url) = row_url(i) else { return };
    let history = with(|a| a.page.as_ref().is_some_and(|p| p.history)) == Some(true);
    sh(|s| {
        if history {
            s.forget(&url);
        } else {
            if let Some(i) = s.favs.iter().position(|f| f.url == url) {
                let f = s.favs.remove(i);
                s.keep(Gone::Fav(i, f));
            }
            s.favs_changed();
        }
    });
    refresh(true);
    everywhere(crate::layout);
}

/// Remet la dernière ligne supprimée d'une liste.
pub fn undo() {
    let Some(g) = sh(|s| s.undo.pop()) else { return };
    sh(|s| match g {
        Gone::Entry(e) => {
            s.history.put_back(e);
            s.refresh_top();
        }
        Gone::Fav(i, f) => {
            if !s.favs.iter().any(|x| x.url == f.url) {
                s.favs.insert(i.min(s.favs.len()), f);
                s.favs_changed();
            }
        }
    });
    if with(|a| a.page.is_some()) == Some(true) {
        refresh(true);
    }
    everywhere(crate::layout);
}

pub fn clear_history() {
    let ok = unsafe {
        MessageBoxW(
            Some(cur()),
            &HSTRING::from(format!("{}\n\n{}", t(T::ClearAsk), t(T::ClearNote))),
            w!("Optimium"),
            MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if ok == IDOK {
        sh(|s| {
            s.history.clear();
            s.undo.retain(|g| matches!(g, Gone::Fav(..)));
            s.closed.clear();
        });
        sh(Shared::refresh_top);
        if let Some(w) = normal_web() {
            crate::web::clear(&w, COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY);
        }
        refresh(false);
        everywhere(redraw);
    }
}

// ---------------------------------------------------------------- suggestions

const ROW: f32 = 38.0;

/// Recalcule les suggestions à partir du texte saisi, et complète le nom du site.
pub fn typing() {
    let Some((edit, before)) = with(|a| (a.edit, std::mem::take(&mut a.typed))) else { return };
    let text = crate::text_of(edit);
    let sel = unsafe { SendMessageW(edit, EM_GETSEL, None, None).0 as usize };
    let (start, end) = (sel & 0xFFFF, sel >> 16 & 0xFFFF);
    let len = text.encode_utf16().count();
    if with(|a| a.tabs_only) == Some(true) {
        let w = store::words(&text);
        let mut list = opened(|u, t| store::matches(&w, u, t));
        list.truncate(9);
        with(|a| (a.typed, a.completion, a.picked, a.over, a.sugg) = (text, None, None, None, list));
        return show();
    }
    let mut list = sh(|s| store::suggest(&text, &s.history, &s.favs, 6));
    // Une page déjà ouverte se retrouve au lieu de s'ouvrir une deuxième fois.
    let (me, private) = with(|a| (a.active, a.private)).unwrap_or_default();
    for h in windows() {
        at(h, || {
            with(|a| {
                for t in a.tabs.iter().filter(|t| a.private == private && t.id != me && t.shows_page()) {
                    list.iter_mut().filter(|g| g.url == t.url).for_each(|g| g.tab = Some(t.id));
                }
            })
        });
    }
    // On ne complète pas quand l'utilisateur efface ou corrige au milieu du texte.
    let adding = text.chars().count() > before.chars().count() && start == end && end == len;
    let done = if adding { store::complete(&text, &list) } else { None };
    // Les pages ouvertes et les commandes se glissent juste après la meilleure réponse.
    let w = store::words(&text);
    if !w.is_empty() {
        let mut more = opened(|u, t| store::matches(&w, u, t));
        more.retain(|g| !list.iter().any(|x| x.tab == g.tab));
        more.truncate(2);
        more.extend(with(|a| sh(|s| crate::touches::matching(&text, a, s))).unwrap_or_default());
        let at = list.len().min(1);
        list.splice(at..at, more);
        // « hist » désigne d'abord la commande Historique, sauf si la saisie complète déjà un site.
        let start = store::fold(text.trim());
        if let (None, Some(i)) = (&done, list.iter().position(|g| g.cmd.is_some() && store::fold(&g.title).starts_with(&start))) {
            list[..=i].rotate_right(1);
        }
        list.truncate(7);
    }
    if let Some((full, _)) = &done {
        unsafe {
            let _ = SetWindowTextW(edit, &HSTRING::from(full.as_str()));
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(len)), Some(LPARAM(-1)));
        }
    }
    with(|a| {
        a.typed = text;
        a.completion = done;
        a.picked = None;
        a.over = None;
        a.sugg = list;
    });
    show();
}

/// Pages ouvertes dans les fenêtres du même genre, sauf celle qu'on regarde, la dernière vue en tête.
fn opened(keep: impl Fn(&str, &str) -> bool) -> Vec<store::Suggestion> {
    let (me, private) = with(|a| (a.active, a.private)).unwrap_or_default();
    let mut v = vec![];
    for h in windows() {
        at(h, || {
            with(|a| {
                for t in a.tabs.iter().filter(|t| a.private == private && t.id != me && !t.url.is_empty() && keep(&t.url, t.label())) {
                    let g = store::Suggestion { url: t.url.clone(), title: t.label().into(), tab: Some(t.id), ..Default::default() };
                    v.push((t.seen, g));
                }
            })
        });
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

/// Sans rien taper : les dernières pages ouvertes, puis les sites fréquents.
/// Recherche parmi les seuls onglets ouverts ; Entrée va au premier, donc à la dernière page vue.
pub fn search_tabs() {
    let Some(edit) = with(|a| {
        a.tabs_only = true;
        a.edit
    }) else {
        return;
    };
    unsafe {
        let _ = SetWindowTextW(edit, w!(""));
    }
    typing();
}

pub fn recent(d: i32) {
    let mut list = opened(|_, _| true);
    list.truncate(6);
    let private = with(|a| a.private) == Some(true);
    sh(|s| {
        let tops = s.top.iter().filter(|_| !private && s.config.top);
        for u in tops {
            if list.len() < 8 && !list.iter().any(|g| g.url == *u) {
                let title = s.history.items.iter().rfind(|e| e.url == *u).map_or(String::new(), |e| e.title.clone());
                list.push(store::Suggestion { url: u.clone(), title, ..Default::default() });
            }
        }
    });
    if list.is_empty() {
        return;
    }
    with(|a| {
        a.typed = crate::text_of(a.edit);
        (a.completion, a.picked, a.sugg) = (None, None, list);
    });
    show();
    move_pick(d);
}

/// Oublie la suggestion choisie et passe à la suivante. Favoris et pages ouvertes restent.
pub fn forget() {
    let url = with(|a| {
        let i = a.picked?;
        let g = a.sugg.get(i).filter(|g| g.cmd.is_none() && !g.fav && g.tab.is_none())?;
        let url = g.url.clone();
        a.sugg.remove(i);
        // `move_pick` avancera d'un cran : on se place juste avant la suivante.
        a.picked = i.min(a.sugg.len().saturating_sub(1)).checked_sub(1);
        Some(url)
    })
    .flatten();
    let Some(url) = url else { return };
    sh(|s| {
        s.forget(&url);
        s.refresh_top();
    });
    show();
    move_pick(1);
}

pub fn show() {
    if crate::futur::on() {
        return crate::futur::layout(220);
    }
    let Some((list, n, f, s, dark)) = with(|a| {
        let f = a.layout().field();
        (a.list, a.sugg.len(), f, a.scale, a.palette.dark)
    }) else {
        return;
    };
    if n == 0 {
        // Aucun onglet ne correspond, mais on cherche toujours parmi eux.
        let only = with(|a| a.tabs_only) == Some(true);
        hide();
        with(|a| a.tabs_only = only);
        return;
    }
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        STILL.set((p.x, p.y));
        let mut h = list;
        if h.is_invalid() {
            let style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let Ok(new) =
                CreateWindowExW(style, w!("OptimiumListe"), None, WS_POPUP, 0, 0, 1, 1, Some(cur()), None, None, None)
            else {
                return;
            };
            h = new;
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
            with(|a| a.list = h);
        }
        let dark = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let px = |v: f32| (v * s).round() as i32;
        let mut p = POINT { x: px(f.left), y: px(f.bottom + 4.0) };
        let _ = ClientToScreen(cur(), &mut p);
        let (w, t) = (px(f.right - f.left), px(n as f32 * ROW + 8.0));
        let _ = SetWindowPos(h, Some(HWND_TOP), p.x, p.y, w, t, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(Some(h), None, false);
    }
}

thread_local! {
    /// Où était la souris quand la liste s'est montrée : sans bouger, elle ne désigne rien.
    static STILL: std::cell::Cell<(i32, i32)> = const { std::cell::Cell::new((0, 0)) };
}

pub fn hide() {
    with(|a| (a.tabs_only, a.over) = (false, None));
    if crate::futur::on() {
        let had = with(|a| {
            (a.picked, a.completion) = (None, None);
            !std::mem::take(&mut a.sugg).is_empty()
        });
        return if had == Some(true) { crate::futur::layout(220) };
    }
    if let Some(h) = with(|a| {
        a.sugg.clear();
        a.picked = None;
        a.completion = None;
        a.list
    })
    .filter(|h| !h.is_invalid())
    {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

pub fn move_pick(d: i32) {
    let r = with(|a| {
        let n = a.sugg.len() as i32;
        if n == 0 {
            return None;
        }
        a.picked = a.lit();
        // Une position de plus que les suggestions : le texte tapé lui-même.
        let i = (a.picked.map_or(-1, |p| p as i32) + 1 + d).rem_euclid(n + 1) - 1;
        a.picked = (i >= 0).then_some(i as usize);
        a.completion = None;
        a.over = None;
        if a.tabs_only {
            // La recherche tapée reste écrite : seul le choix change.
            a.picked = a.picked.or(Some(if d < 0 { n as usize - 1 } else { 0 }));
            return Some((a.edit, None, a.list));
        }
        Some((a.edit, Some(a.picked.map_or(a.typed.clone(), |p| a.sugg[p].shown().to_string())), a.list))
    });
    if let Some(Some((edit, text, list))) = r {
        unsafe {
            if let Some(text) = text {
                let _ = SetWindowTextW(edit, &HSTRING::from(text));
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0x7FFF)), Some(LPARAM(0x7FFF)));
            }
            // Sans liste classique, `InvalidateRect` redessinerait toutes les fenêtres de Windows.
            if !list.is_invalid() {
                let _ = InvalidateRect(Some(list), None, false);
            }
        }
        redraw();
    }
}

pub extern "system" fn listproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let row = || {
        let s = with(|a| a.scale).unwrap_or(1.0);
        ((lp.0 >> 16 & 0xFFFF) as i16 as f32 / s - 4.0) / ROW
    };
    unsafe {
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        at(owner, || match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEMOVE => {
                let i = row().max(0.0) as usize;
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                // Windows annonce aussi un mouvement quand la liste s'ouvre sous une souris immobile.
                if STILL.get() == (p.x, p.y) {
                    return LRESULT(0);
                }
                if with(|a| i < a.sugg.len() && a.over.replace(i) != Some(i)) == Some(true) {
                    let _ = InvalidateRect(Some(h), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                post(Action::SuggestPick(row().max(0.0) as usize));
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let rc = crate::client(h);
                with(|a| sh(|s| s.painter.paint_list(a, s, dc, rc, ROW)));
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        })
    }
}
