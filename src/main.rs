#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Optimium : fenêtres, événements et actions.
//!
//! Tout tourne sur un seul fil. Les rappels de WebView2 ne modifient jamais l'état directement :
//! ils déposent une `Action` dans une file, traitée par la boucle de messages.
mod blocker;
mod config;
mod ext;
mod lang;
mod maj;
mod panel;
mod state;
mod store;
mod tabs;
mod ui;
mod web;

use lang::{T, keys, t};
use state::*;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};
use tabs::*;
use ui::{Hit, Painter, Palette};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, DataExchange::*, LibraryLoader::*, Registry::*},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

const TIMER_SLEEP: usize = 1;
/// Envoyé par le fil de mise à jour quand de nouvelles règles de blocage sont prêtes.
const WM_BLOCKER: u32 = WM_APP + 2;
/// Une nouvelle version d'Optimium est en place.
const WM_UPDATED: u32 = WM_APP + 3;
/// Marque les adresses transmises par un second lancement.
const OPEN_URLS: usize = 0x4F70;

thread_local! {
    /// Couleurs des champs de saisie, à part car Windows les demande à tout moment.
    static FIELD: Cell<(HBRUSH, u32, u32)> = const { Cell::new((HBRUSH(std::ptr::null_mut()), 0, 0)) };
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Journal de mesure, actif seulement si `OPTIMIUM_MESURE` désigne un fichier.
pub fn mark(what: &str) {
    use std::io::Write;
    if let (Some(p), Some(t)) = (std::env::var_os("OPTIMIUM_MESURE"), STARTED.get())
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{:.1} ms  {what}", t.elapsed().as_secs_f64() * 1000.0);
    }
}

pub fn client(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
    }
    r
}

pub fn text_of(h: HWND) -> String {
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, &mut b) as usize;
        String::from_utf16_lossy(&b[..n])
    }
}

// ---------------------------------------------------------------- thème

fn system_dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        );
    }
    v == 0
}

fn is_dark(c: &config::Config) -> bool {
    match c.theme.as_str() {
        "sombre" => true,
        "clair" => false,
        _ => system_dark(),
    }
}

fn apply_theme(hwnd: HWND, dark: bool) -> Palette {
    let p = if dark { ui::DARK } else { ui::LIGHT };
    let bgr = |c: u32| ((c & 255) << 16) | (c & 0xFF00) | (c >> 16);
    unsafe {
        let old = FIELD.replace((CreateSolidBrush(COLORREF(bgr(p.field))), bgr(p.text), bgr(p.field)));
        if !old.0.is_invalid() {
            let _ = DeleteObject(old.0.into());
        }
        let on = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        // Menus contextuels sombres : fonction sans nom de uxtheme, ignorée si absente.
        if let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            && let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8))
        {
            let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            f(if dark { 2 } else { 3 });
        }
    }
    p
}

// ---------------------------------------------------------------- mise en page

pub fn layout() {
    let Some((edit, search, field, find, scale, full, bar, rc, page)) = with(|a| {
        let l = a.layout();
        let find = a.page.is_some().then(|| panel::frame(a, l.bar).field());
        let cur = a.tabs.get(a.active_index());
        let page = cur.filter(|t| t.shows_page()).and_then(|t| t.ctrl.clone());
        (a.edit, a.search, l.field(), find, a.scale, a.fullscreen.is_some(), l.bar, client(a.hwnd), page)
    }) else {
        return post(Action::Layout);
    };
    unsafe {
        if IsIconic(cur()).as_bool() {
            return;
        }
        let px = |v: f32| (v * scale).round() as i32;
        let place = |e: HWND, r: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F, right: f32, show: bool| {
            let h = px(19.0);
            let y = px((r.top + r.bottom) / 2.0) - h / 2;
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            let _ = SetWindowPos(e, None, px(r.left + 38.0), y, px(r.right - r.left - 38.0 - right).max(0), h, flags);
        };
        place(edit, field, 42.0, !full);
        place(search, find.unwrap_or_default(), 12.0, find.is_some() && !full);
        if let Some(c) = page {
            let top = if full { 0 } else { px(bar).min(rc.bottom) };
            let _ = c.SetBounds(RECT { top, ..rc });
        }
    }
    with(|a| panel::scroll_by(a, 0.0));
    redraw();
}

fn set_font(edit: HWND, scale: f32) {
    unsafe {
        let f = CreateFontW(
            -(14.0 * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"),
        );
        let old = HFONT(SendMessageW(edit, WM_GETFONT, None, None).0 as _);
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
        if !old.is_invalid() {
            let _ = DeleteObject(old.into());
        }
    }
}

pub fn show_address() {
    let shown = |t: &mut Tab| if is_native(&t.url) { String::new() } else { t.url.clone() };
    if let Some((e, url)) = with(|a| (a.edit, a.current().map(shown).unwrap_or_default())) {
        unsafe {
            let _ = SetWindowTextW(e, &HSTRING::from(url));
        }
    }
}

pub fn set_caption() {
    let s = with(|a| a.current().map(|t| t.label().to_string())).flatten().unwrap_or_default();
    unsafe {
        let _ = SetWindowTextW(cur(), &HSTRING::from(format!("{s} – Optimium")));
    }
}

fn set_fullscreen(on: bool) {
    let h = cur();
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let flags = SWP_FRAMECHANGED | SWP_NOOWNERZORDER;
        if on {
            let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut wp);
            if with(|a| a.fullscreen.replace(wp).is_some()) != Some(false) {
                return;
            }
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            SetWindowLongPtrW(h, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW.0) as isize);
            let _ = SetWindowPos(h, Some(HWND_TOP), m.left, m.top, m.right - m.left, m.bottom - m.top, flags);
        } else if let Some(wp) = with(|a| a.fullscreen.take()).flatten() {
            SetWindowLongPtrW(h, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW.0) as isize);
            let _ = SetWindowPlacement(h, &wp);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        }
    }
    layout();
}

// ---------------------------------------------------------------- fenêtre d'extension

/// Textes de la fenêtre du bloqueur, transmis dans son adresse.
fn popup_texts() -> String {
    let all = [T::NoSite, T::Blocked, T::BlockerOff, T::Rules].map(t).join("\n");
    all.bytes().map(|b| format!("%{b:02X}")).collect()
}

fn open_ext(i: usize) {
    let target = with(|a| {
        // Un clic sur l'icône d'une fenêtre ouverte la ferme, sans la rouvrir aussitôt.
        if a.popup_ext == i && a.popup_closed.elapsed() < Duration::from_millis(250) {
            return None;
        }
        a.popup_ext = i;
        let (tab_url, tab) = a.current().map(|t| (t.url.clone(), t.id)).unwrap_or_default();
        sh(|s| {
            let e = s.exts.get(i)?;
            let page = e.man.popup.as_ref().or(e.man.options.as_ref())?;
            let mut url = format!("chrome-extension://{}/{}", e.id, page.trim_start_matches('/'));
            if e.man.folder == blocker::FOLDER {
                url.push_str(&format!("?accent={:06x}&lang={}&t={}", s.config.accent, lang::code(), popup_texts()));
            }
            Some((url, e.man.popup.is_some(), s.env.clone()?, s.layout(a).ext(i), a.scale, tab_url, tab))
        })
    });
    let Some(Some((url, popup, env, anchor, scale, tab_url, tab))) = target else { return };
    if !popup {
        return post(Action::New(Some(url)));
    }
    close_popup();
    unsafe {
        let mut pt = POINT { x: (anchor.right * scale) as i32, y: (anchor.bottom * scale) as i32 + 4 };
        let _ = ClientToScreen(cur(), &mut pt);
        let Ok(h) = CreateWindowExW(
            WS_EX_TOOLWINDOW, w!("OptimiumPopup"), w!("Extension"), WS_POPUP | WS_CLIPCHILDREN, pt.x, pt.y, 1, 1,
            Some(cur()), None, None, None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        with(|a| a.popup = h);
        web::create_popup(&env, h, url, tab_url, tab);
    }
}

fn size_popup(w: f64, h: f64) {
    let Some((win, Some(ctrl), anchor, s)) =
        with(|a| (a.popup, a.popup_ctrl.clone(), a.layout().ext(a.popup_ext), a.scale))
    else {
        return;
    };
    unsafe {
        // Mêmes bornes que Chrome : 800 × 600 au plus.
        let px = |v: f64, max: f64| (v.clamp(25.0, max) * s as f64).ceil() as i32;
        let (w, h) = (px(w, 800.0), px(h, 600.0));
        let mut pt = POINT { x: (anchor.right * s) as i32 - w, y: (anchor.bottom * s) as i32 + 4 };
        let _ = ClientToScreen(cur(), &mut pt);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(cur(), MONITOR_DEFAULTTONEAREST), &mut mi);
        pt.x = pt.x.max(mi.rcWork.left + 8);
        let first = !IsWindowVisible(win).as_bool();
        let _ = ctrl.SetBounds(RECT { left: 0, top: 0, right: w, bottom: h });
        let _ = SetWindowPos(win, None, pt.x, pt.y, w, h, SWP_NOZORDER | SWP_SHOWWINDOW | SWP_NOACTIVATE);
        if first && GetForegroundWindow() == cur() {
            let _ = SetForegroundWindow(win);
            let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
}

fn close_popup() {
    let old = with(|a| {
        let h = std::mem::take(&mut a.popup);
        if !h.is_invalid() {
            a.popup_closed = Instant::now();
        }
        (h, a.popup_ctrl.take())
    });
    if let Some((h, c)) = old {
        unsafe {
            if let Some(c) = c {
                let _ = c.Close();
            }
            if !h.is_invalid() {
                let _ = DestroyWindow(h);
            }
        }
    }
}

fn open_path(p: PathBuf) {
    unsafe {
        ShellExecuteW(Some(cur()), w!("open"), &HSTRING::from(p.as_path()), None, None, SW_SHOWNORMAL);
    }
}

// ---------------------------------------------------------------- menus

/// Affiche un menu sous le point donné et renvoie le choix ; une ligne vide fait un séparateur.
fn choose(items: &[(usize, String)], x: i32, y: i32, flags: TRACK_POPUP_MENU_FLAGS) -> usize {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, t) in items {
            // Dans un menu, « & » soulignerait la lettre suivante.
            let t = HSTRING::from(t.replace('&', "&&"));
            let _ = AppendMenuW(m, if *id == 0 { MF_SEPARATOR } else { MF_STRING }, *id, &t);
        }
        let mut pt = POINT { x, y };
        let _ = ClientToScreen(cur(), &mut pt);
        let c = TrackPopupMenu(m, TPM_RETURNCMD | flags, pt.x, pt.y, None, cur(), None);
        let _ = DestroyMenu(m);
        c.0 as usize
    }
}

fn below(h: Hit) -> (i32, i32) {
    with(|a| {
        let r = a.layout().rect_of(h);
        ((r.right * a.scale) as i32, (r.bottom * a.scale) as i32 + 4)
    })
    .unwrap_or_default()
}

fn menu() {
    let (x, y) = below(Hit::Menu);
    let (bar, data, updated) = sh(|s| (s.show_bar, s.data.clone(), s.updated));
    let bar = if bar { T::HideBar } else { T::ShowBar };
    let item = |i: usize, k: T, shift: bool, key: char| (i, format!("{}\t{}", t(k), keys(shift, key)));
    let line = || (0, String::new());
    let mut items = vec![
        item(1, T::NewTab, false, 'T'),
        item(2, T::NewWindow, false, 'N'),
        item(3, T::Reopen, true, 'T'),
        line(),
        item(4, T::History, false, 'H'),
        item(5, T::Favorites, true, 'O'),
        item(6, bar, true, 'B'),
        line(),
        (7, t(T::ExtFolder).into()),
        (8, t(T::Settings).into()),
        line(),
        (9, t(T::Quit).into()),
    ];
    if updated {
        items.splice(0..0, [(10, t(T::Update).into()), line()]);
    }
    match choose(&items, x, y, TPM_RIGHTALIGN) {
        1 => post(Action::New(None)),
        2 => post(Action::NewWindow),
        3 => post(Action::Reopen),
        4 => post(Action::Open(HISTORY.into())),
        5 => post(Action::Open(FAVORITES.into())),
        6 => post(Action::ToggleBar),
        7 => open_path(data.join("extensions")),
        8 => open_path(config::file(&data)),
        9 => post(Action::Quit),
        10 => post(Action::Restart),
        _ => {}
    }
}

fn fav_menu(i: usize, x: i32, y: i32) {
    let Some((url, n)) = sh(|s| Some((s.favs.get(i)?.url.clone(), s.favs.len()))) else { return };
    let mut items = vec![(1, t(T::OpenNewTab)), (0, "")];
    if i > 0 {
        items.push((2, t(T::MoveLeft)));
    }
    if i + 1 < n {
        items.push((3, t(T::MoveRight)));
    }
    items.push((4, t(T::Remove)));
    let items: Vec<_> = items.into_iter().map(|(i, t)| (i, t.to_string())).collect();
    let c = choose(&items, x, y, TPM_LEFTALIGN);
    if c == 1 {
        return post(Action::New(Some(url)));
    }
    sh(|s| {
        match c {
            2 if i < s.favs.len() => s.favs.swap(i, i - 1),
            3 if i + 1 < s.favs.len() => s.favs.swap(i, i + 1),
            4 => s.favs.retain(|f| f.url != url),
            _ => return,
        }
        s.favs_changed();
    });
    everywhere(favs_shown);
}

fn favs_shown() {
    if with(|a| a.page.as_ref().is_some_and(|p| !p.history)) == Some(true) {
        panel::refresh(true);
    }
    layout();
}

fn more_favs() {
    let (x, y) = below(Hit::FavMore);
    let first = with(|a| a.layout().favs.len()).unwrap_or(0);
    let list: Vec<(String, String)> =
        sh(|s| s.favs.iter().skip(first).map(|f| (f.url.clone(), f.title.chars().take(60).collect())).collect());
    let items: Vec<_> = list.iter().enumerate().map(|(i, f)| (i + 1, f.1.clone())).collect();
    if let Some((url, _)) = choose(&items, x, y, TPM_RIGHTALIGN).checked_sub(1).and_then(|i| list.get(i)) {
        post(Action::Go(url.clone()));
    }
}

fn tab_menu(i: usize, x: i32, y: i32) {
    let Some(Some((id, n))) = with(|a| Some((a.tabs.get(i)?.id, a.tabs.len()))) else { return };
    let mut items = vec![];
    if n > 1 {
        items.push((1, t(T::ToWindow).to_string()));
    }
    items.push((2, format!("{}\t{}", t(T::Close), keys(false, 'W'))));
    match choose(&items, x, y, TPM_LEFTALIGN) {
        1 => post(Action::Detach(id, 0.0)),
        2 => post(Action::Close(id)),
        _ => {}
    }
}

// ---------------------------------------------------------------- actions

pub fn run(action: Action) {
    let active = with(|a| a.active).unwrap_or(0);
    match action {
        Action::New(url) => {
            let id = new_tab(url.is_some());
            activate(id);
            if let Some(u) = url {
                go(id, u);
            }
        }
        Action::NewWindow => open_window(None),
        Action::Popup(_, args, deferral) => {
            let url = web::string(|p| unsafe { args.Uri(p) });
            let id = new_tab(true);
            with(|a| {
                if let Some(t) = a.tab(id) {
                    t.url = if url.is_empty() { "about:blank".into() } else { url };
                    t.loading = true;
                    t.opener = Some((args, deferral));
                }
            });
            activate(id);
            ensure_engine(id);
        }
        Action::Close(id) => close_tab(id),
        Action::CloseActive => close_tab(active),
        Action::Activate(id) => activate(id),
        Action::Step(d) => {
            let id = with(|a| {
                let n = a.tabs.len() as i32;
                a.tabs.get((a.active_index() as i32 + d).rem_euclid(n.max(1)) as usize).map(|t| t.id)
            });
            activate(id.flatten().unwrap_or(active));
        }
        Action::Nth(n) => {
            // Comme dans Chrome, Ctrl+9 va au dernier onglet.
            let id = with(|a| if n == 9 { a.tabs.last() } else { a.tabs.get(n - 1) }.map(|t| t.id)).flatten();
            if let Some(id) = id {
                activate(id);
            }
        }
        Action::Reopen => {
            if let Some(u) = sh(|s| s.closed.pop()) {
                post(Action::New(Some(u)));
            }
        }
        Action::Go(text) => {
            let done = with(|a| a.completion.take()).flatten().filter(|c| c.0 == text);
            panel::hide();
            let url = done.map_or_else(|| sh(|s| config::to_url(&text, &s.config.search)), |c| c.1);
            go(active, url);
        }
        Action::Open(url) => {
            let id = with(|a| a.tabs.iter().find(|t| t.url == url).map(|t| t.id)).flatten();
            match id {
                Some(id) => activate(id),
                None if with(|a| a.current().is_some_and(|t| t.url.is_empty())) == Some(true) => go(active, url),
                None => post(Action::New(Some(url))),
            }
        }
        Action::Detach(id, grab) => detach(id, grab),
        Action::Attach(id, h, i) => attach(id, HWND(h as _), i),
        Action::Back | Action::Forward | Action::Reload => {
            let Some(Some((w, loading))) = with(|a| a.current().and_then(|t| Some((t.web()?, t.loading)))) else {
                return;
            };
            unsafe {
                let _ = match action {
                    Action::Back => w.GoBack(),
                    Action::Forward => w.GoForward(),
                    _ if loading => w.Stop(),
                    _ => w.Reload(),
                };
            }
        }
        Action::FocusAddress => focus(with(|a| a.edit).unwrap_or_default()),
        Action::LeaveAddress => {
            panel::hide();
            show_address();
            let c = with(|a| a.current().filter(|t| t.shows_page()).and_then(|t| t.ctrl.clone())).flatten();
            match c {
                Some(c) => unsafe {
                    let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                },
                None => focus_field(),
            }
        }
        Action::Typing => {
            // Le moteur démarre dès la première lettre : il est prêt quand on valide.
            ensure_engine(active);
            panel::typing();
        }
        Action::Filter => panel::refresh(false),
        Action::SuggestMove(d) => panel::move_pick(d),
        Action::SuggestPick(i) => {
            if let Some(Some(u)) = with(|a| a.sugg.get(i).map(|s| s.url.clone())) {
                panel::hide();
                go(active, u);
            }
        }
        Action::SuggestHide => panel::hide(),
        Action::ToggleFav => {
            let Some(Some((url, title))) =
                with(|a| a.current().filter(|t| t.shows_page()).map(|t| (t.url.clone(), t.label().to_string())))
            else {
                return;
            };
            sh(|s| {
                let n = s.favs.len();
                s.favs.retain(|f| f.url != url);
                if s.favs.len() == n {
                    s.favs.push(store::Fav { url, title, width: 0.0 });
                }
                s.favs_changed();
            });
            everywhere(favs_shown);
        }
        Action::ToggleBar => {
            sh(|s| s.show_bar = !s.show_bar);
            dirty();
            everywhere(layout);
        }
        Action::EnvReady(env) => {
            mark("environnement prêt");
            sh(|s| s.env = Some(env));
            everywhere(|| {
                let list: Option<Vec<u32>> = with(|a| {
                    a.tabs.iter().filter(|t| t.pending.is_some() || t.opener.is_some()).map(|t| t.id).collect()
                });
                list.unwrap_or_default().into_iter().for_each(ensure_engine);
            });
        }
        Action::Fatal(e) => unsafe {
            MessageBoxW(
                Some(cur()),
                &HSTRING::from(format!("{}\n\n{e}", t(T::EngineFailed))),
                w!("Optimium"),
                MB_ICONERROR,
            );
        },
        Action::Ready(id, ctrl) => ready(id, ctrl),
        Action::Url(id, url) => {
            let spa = with(|a| {
                let t = a.tab(id)?;
                // Un moteur préparé d'avance est sur about:blank : l'onglet garde sa page native.
                if !(url == "about:blank" && (!t.shows_page() || t.pending.is_some())) {
                    t.url = url;
                }
                Some(!t.loading)
            });
            // Changement de page sans rechargement : le titre suivra.
            if spa == Some(Some(true)) {
                record(id, false);
            }
            dirty();
            if id == active && with(|a| a.editing) == Some(false) {
                show_address();
            }
            redraw();
        }
        Action::Title(id, s) => {
            with(|a| a.tab(id).filter(|t| t.shows_page()).map(|t| t.title = s));
            record(id, true);
            if id == active {
                set_caption();
            }
            dirty();
            redraw();
        }
        Action::Loading(id) => {
            with(|a| a.tab(id).map(|t| t.loading = t.shows_page()));
            redraw();
        }
        Action::Done(id, ok) => {
            with(|a| {
                a.tab(id).map(|t| {
                    t.loading = false;
                    t.good = ok;
                })
            });
            record(id, true);
            mark("page chargée");
            redraw();
        }
        Action::History(id) => {
            with(|a| {
                if let Some(t) = a.tab(id)
                    && let Some(w) = t.web()
                {
                    (t.back, t.forward) = web::history(&w);
                }
            });
            redraw();
        }
        Action::Icon(id, s) => icon(id, s),
        Action::Fullscreen(id, on) => {
            if id == active {
                set_fullscreen(on);
            }
        }
        Action::Slept(id) => {
            mark("onglet en veille");
            with(|a| {
                let cur = a.active;
                a.tab(id).map(|t| t.sleeping = id != cur)
            });
            redraw();
        }
        Action::ExtReady(man, id) => {
            mark(&format!("extension prête : {} ({id})", man.name));
            sh(|s| {
                let icon = man.icon.as_ref().and_then(|p| s.painter.image_file(p));
                s.exts.retain(|e| e.id != id);
                s.exts.push(Ext { id, man, icon });
                s.exts.sort_by(|a, b| a.man.folder.cmp(&b.man.folder));
            });
            everywhere(layout);
        }
        Action::Ext(i) => open_ext(i),
        Action::PopupReady(c, url) => {
            if with(|a| a.popup_ctrl = Some(c.clone())).is_some()
                && let Ok(w) = unsafe { c.CoreWebView2() }
            {
                web::navigate(&w, &url);
            }
        }
        Action::PopupSize(w, h) => size_popup(w, h),
        Action::PopupClose(h) => {
            if with(|a| a.popup.0 as isize == h) == Some(true) {
                close_popup();
            }
        }
        Action::Menu => menu(),
        Action::Layout => layout(),
        Action::Restart => {
            sh(|s| s.restart = true);
            run(Action::Quit);
        }
        Action::Quit => {
            save_session();
            sh(|s| s.quitting = true);
            for h in windows() {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
}

/// Retient l'icône du site, sur disque aussi, pour les favoris et les onglets restaurés.
fn icon(id: u32, s: Option<IStream>) {
    let Some(Some(url)) = with(|a| a.tab(id).filter(|t| t.shows_page()).map(|t| t.url.clone())) else { return };
    let host = config::host(&url).to_string();
    let bytes = s.as_ref().map(web::read_all).unwrap_or_default();
    let b = sh(|sh| {
        let b = s.and_then(|s| sh.painter.image_stream(&s))?;
        if !host.is_empty() && sh.icons.insert(host.clone(), b.clone()).is_none() {
            let _ = std::fs::write(sh.data.join("icones").join(format!("{host}.png")), &bytes);
        }
        Some(b)
    });
    with(|a| a.tab(id).map(|t| t.icon = b));
    everywhere(redraw);
}

fn ready(id: u32, ctrl: ICoreWebView2Controller) {
    mark("moteur web prêt");
    let (dark, first, data, block) = sh(|s| {
        let first = !std::mem::replace(&mut s.exts_started, true);
        (is_dark(&s.config), first, s.data.clone(), s.config.blocker)
    });
    let known = with(|a| {
        let active = a.active;
        let t = a.tab(id)?;
        t.ctrl = Some(ctrl.clone());
        t.creating = false;
        Some((t.pending.take(), t.opener.take(), id == active && t.shows_page()))
    })
    .flatten();
    unsafe {
        let Ok(w) = ctrl.CoreWebView2() else { return };
        if first {
            web::load_extensions(&w, &data, block);
        }
        let Some((pending, opener, visible)) = known else {
            let _ = ctrl.Close();
            return;
        };
        // L'onglet a pu changer de fenêtre pendant la création de son moteur.
        let _ = ctrl.SetParentWindow(cur());
        web::scheme(&w, dark);
        let _ = ctrl.SetIsVisible(visible);
        if let Some((args, d)) = opener {
            let _ = args.SetNewWindow(&w);
            let _ = args.SetHandled(true);
            let _ = d.Complete();
        } else if let Some(u) = pending
            && !web::navigate(&w, &u)
        {
            post(Action::Done(id, false));
        }
        if visible {
            activate(id);
        }
    }
}

/// Raccourcis communs à la barre native et aux pages web.
pub fn shortcut(vk: u32) -> Option<Action> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let key = char::from_u32(vk).unwrap_or('\0');
    match (ctrl, shift, alt) {
        (true, false, false) => match key {
            'T' => Some(Action::New(None)),
            'N' => Some(Action::NewWindow),
            'H' => Some(Action::Open(HISTORY.into())),
            'D' => Some(Action::ToggleFav),
            'W' => Some(Action::CloseActive),
            'L' | 'K' => Some(Action::FocusAddress),
            'R' => Some(Action::Reload),
            '1'..='9' => Some(Action::Nth(vk as usize - 48)),
            '\t' => Some(Action::Step(1)),
            _ => None,
        },
        (true, true, false) => match key {
            'T' => Some(Action::Reopen),
            'O' => Some(Action::Open(FAVORITES.into())),
            'B' => Some(Action::ToggleBar),
            '\t' => Some(Action::Step(-1)),
            _ => None,
        },
        (false, false, true) => match VIRTUAL_KEY(vk as u16) {
            VK_LEFT => Some(Action::Back),
            VK_RIGHT => Some(Action::Forward),
            VK_D => Some(Action::FocusAddress),
            _ => None,
        },
        (false, false, false) if vk == VK_F5.0 as u32 => Some(Action::Reload),
        (false, false, false) if vk == VK_F6.0 as u32 => Some(Action::FocusAddress),
        _ => None,
    }
}

// ---------------------------------------------------------------- souris

fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}

fn hit_at(x: i32, y: i32) -> Hit {
    with(|a| {
        if a.fullscreen.is_some() {
            return Hit::None;
        }
        let (x, y, l) = (x as f32 / a.scale, y as f32 / a.scale, a.layout());
        match &a.page {
            Some(p) if y >= l.bar => panel::frame(a, l.bar).hit(p, x, y),
            _ => l.hit(x, y, a.active_index()),
        }
    })
    .unwrap_or(Hit::None)
}

fn set_hover(h: Hit) {
    if with(|a| std::mem::replace(&mut a.hover, h) != h) == Some(true) {
        redraw();
    }
}

fn click(h: Hit, new_tab: bool) {
    let id = |i: usize| with(|a| a.tabs.get(i).map(|t| t.id)).flatten().unwrap_or(0);
    let syscmd = |c: u32| unsafe {
        let _ = PostMessageW(Some(cur()), WM_SYSCOMMAND, WPARAM(c as usize), LPARAM(0));
    };
    let open = |u: Option<String>| match u {
        Some(u) if new_tab => post(Action::New(Some(u))),
        Some(u) => post(Action::Go(u)),
        None => {}
    };
    match h {
        Hit::TabClose(i) => post(Action::Close(id(i))),
        Hit::Plus => post(Action::New(None)),
        Hit::Back => post(Action::Back),
        Hit::Forward => post(Action::Forward),
        Hit::Reload => post(Action::Reload),
        Hit::Address => post(Action::FocusAddress),
        Hit::Star => post(Action::ToggleFav),
        Hit::Fav(i) => open(sh(|s| s.favs.get(i).map(|f| f.url.clone()))),
        Hit::FavMore => more_favs(),
        Hit::Row(i) => open(panel::row_url(i)),
        Hit::RowDelete(i) => panel::delete_row(i),
        Hit::ClearAll => panel::clear_history(),
        Hit::Ext(i) => post(Action::Ext(i)),
        Hit::Menu => post(Action::Menu),
        Hit::Min => syscmd(SC_MINIMIZE),
        Hit::Max => syscmd(if unsafe { IsZoomed(cur()) }.as_bool() { SC_RESTORE } else { SC_MAXIMIZE }),
        Hit::Close => syscmd(SC_CLOSE),
        _ => {}
    }
}

fn track(h: HWND, flags: TRACKMOUSEEVENT_FLAGS) {
    unsafe {
        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: flags,
            hwndTrack: h,
            dwHoverTime: 0,
        });
    }
}

// ---------------------------------------------------------------- procédures de fenêtre

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    at(hwnd, || unsafe { handle(hwnd, msg, wp, lp) })
}

unsafe fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let caption = |w: WPARAM| match w.0 as u32 {
        HTMINBUTTON => Some(Hit::Min),
        HTMAXBUTTON => Some(Hit::Max),
        HTCLOSE => Some(Hit::Close),
        _ => None,
    };
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 != 0 => {
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                p.rgrc[0].top = top;
                if IsZoomed(hwnd).as_bool() {
                    let d = GetDpiForWindow(hwnd);
                    p.rgrc[0].top +=
                        GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d);
                }
                return r;
            }
            WM_NCHITTEST => {
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                if r.0 != HTCLIENT as isize {
                    return r;
                }
                let mut p = POINT { x: lo(lp), y: hi(lp) };
                let _ = ScreenToClient(hwnd, &mut p);
                let full = with(|a| a.fullscreen.is_some()).unwrap_or(false);
                if !full && !IsZoomed(hwnd).as_bool() && p.y < (GetDpiForWindow(hwnd) as i32 * 5) / 96 {
                    return LRESULT(HTTOP as isize);
                }
                return LRESULT(match hit_at(p.x, p.y) {
                    Hit::Caption => HTCAPTION,
                    Hit::Min => HTMINBUTTON,
                    Hit::Max => HTMAXBUTTON,
                    Hit::Close => HTCLOSE,
                    _ => HTCLIENT,
                } as isize);
            }
            WM_NCMOUSEMOVE => {
                set_hover(caption(wp).unwrap_or(Hit::None));
                track(hwnd, TME_LEAVE | TME_NONCLIENT);
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if caption(wp).is_some() => {
                with(|a| a.pressed = caption(wp).unwrap_or(Hit::None));
                return LRESULT(0);
            }
            WM_NCLBUTTONUP if caption(wp).is_some() => {
                let h = caption(wp).unwrap_or(Hit::None);
                if with(|a| std::mem::replace(&mut a.pressed, Hit::None)) == Some(h) {
                    click(h, false);
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                if with(|a| a.drag.is_some()) == Some(true) {
                    drag(lo(lp), hi(lp));
                    if with(|a| a.drag.as_ref().is_none_or(|d| d.moving)) == Some(true) {
                        set_hover(Hit::None);
                    }
                } else {
                    set_hover(hit_at(lo(lp), hi(lp)));
                    track(hwnd, TME_LEAVE);
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                set_hover(Hit::None);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (lo(lp), hi(lp));
                let h = hit_at(x, y);
                let id = with(|a| {
                    a.pressed = h;
                    let Hit::Tab(i) = h else { return None };
                    let (fx, id) = (x as f32 / a.scale, a.tabs.get(i)?.id);
                    let grab = fx - a.layout().tab(i).left;
                    a.drag = Some(Drag { id, grab, x: fx, start: (x, y), moving: false });
                    Some(id)
                });
                // Changer d'onglet dès l'appui, comme les autres navigateurs : ça paraît plus vif.
                if let Some(Some(id)) = id {
                    SetCapture(hwnd);
                    post(Action::Activate(id));
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let dragged = with(|a| a.drag.take().is_some_and(|d| d.moving)) == Some(true);
                let _ = ReleaseCapture();
                let pressed = with(|a| std::mem::replace(&mut a.pressed, Hit::None));
                let h = hit_at(lo(lp), hi(lp));
                if dragged {
                    dirty();
                    redraw();
                } else if pressed == Some(h) {
                    click(h, wp.0 & 8 != 0);
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                if with(|a| a.drag.take().is_some()) == Some(true) {
                    redraw();
                }
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                match hit_at(lo(lp), hi(lp)) {
                    Hit::Tab(i) | Hit::TabClose(i) => click(Hit::TabClose(i), false),
                    h @ (Hit::Fav(_) | Hit::Row(_)) => click(h, true),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let (x, y) = (lo(lp), hi(lp));
                match hit_at(x, y) {
                    Hit::Fav(i) => fav_menu(i, x, y),
                    Hit::Tab(i) | Hit::TabClose(i) => tab_menu(i, x, y),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let d = (wp.0 >> 16) as i16 as f32 / 120.0;
                if with(|a| {
                    panel::scroll_by(a, -d * 120.0);
                    a.page.is_some()
                }) == Some(true)
                {
                    let mut p = POINT { x: lo(lp), y: hi(lp) };
                    let _ = ScreenToClient(hwnd, &mut p);
                    set_hover(hit_at(p.x, p.y));
                    redraw();
                }
                return LRESULT(0);
            }
            WM_COMMAND if lp.0 != 0 => {
                let (code, e) = ((wp.0 >> 16) as u32, HWND(lp.0 as _));
                let address = with(|a| a.edit == e);
                match code {
                    EN_SETFOCUS | EN_KILLFOCUS if address == Some(true) => {
                        with(|a| a.editing = code == EN_SETFOCUS);
                        if code == EN_KILLFOCUS {
                            post(Action::SuggestHide);
                        }
                        redraw();
                    }
                    EN_CHANGE if SendMessageW(e, EM_GETMODIFY, None, None).0 != 0 => {
                        post(if address == Some(true) { Action::Typing } else { Action::Filter });
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                let (b, text, bg) = FIELD.get();
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, COLORREF(text));
                SetBkColor(dc, COLORREF(bg));
                return LRESULT(b.0 as isize);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let (rc, max) = (client(hwnd), IsZoomed(hwnd).as_bool());
                with(|a| {
                    if a.fullscreen.is_none() {
                        let _ = sh(|s| s.painter.paint(a, s, dc, rc, max));
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                post(Action::SuggestHide);
                layout();
                return LRESULT(0);
            }
            WM_MOVE | WM_MOVING => {
                let c = with(|a| a.current().and_then(|t| t.ctrl.clone())).flatten();
                if let Some(c) = c {
                    let _ = c.NotifyParentWindowPositionChanged();
                }
                if msg == WM_MOVING && with(|a| a.tab_move) == Some(true) {
                    preview_drop();
                }
            }
            WM_ENTERSIZEMOVE => post(Action::SuggestHide),
            WM_EXITSIZEMOVE => finish_move(),
            WM_GETMINMAXINFO => {
                let s = GetDpiForWindow(hwnd) as i32;
                let m = &mut *(lp.0 as *mut MINMAXINFO);
                m.ptMinTrackSize = POINT { x: 480 * s / 96, y: 320 * s / 96 };
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let s = (wp.0 & 0xFFFF) as f32 / 96.0;
                if let Some((e, f)) = with(|a| {
                    a.scale = s;
                    (a.edit, a.search)
                }) {
                    set_font(e, s);
                    set_font(f, s);
                }
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return LRESULT(0);
            }
            WM_SETTINGCHANGE if alive() => {
                let dark = is_dark(&sh(|s| s.config.clone()));
                let p = apply_theme(hwnd, dark);
                if let Some((w, e, f)) = with(|a| {
                    a.palette = p;
                    (a.tabs.iter().find_map(Tab::web), a.edit, a.search)
                }) {
                    w.inspect(|w| web::scheme(w, dark));
                    redraw();
                    let _ = InvalidateRect(Some(e), None, true);
                    let _ = InvalidateRect(Some(f), None, true);
                }
            }
            WM_ACTIVATE if wp.0 & 0xFFFF != 0 => LAST.set(hwnd.0 as isize),
            WM_SETFOCUS => post(Action::LeaveAddress),
            WM_QUERYENDSESSION => {
                save_session();
                return LRESULT(1);
            }
            // La dernière fenêtre fermée est celle qu'on retrouvera au prochain lancement.
            WM_CLOSE if windows().len() == 1 => save_session(),
            WM_DESTROY => {
                close_popup();
                let tabs = with(|a| std::mem::take(&mut a.tabs)).unwrap_or_default();
                remove_window(hwnd);
                for t in tabs {
                    if let Some((_, d)) = t.opener {
                        let _ = d.Complete();
                    }
                    if !t.url.is_empty() && !is_native(&t.url) {
                        sh(|s| s.closed.push(t.url));
                    }
                    // Fermer proprement le moteur pour que cookies et stockage soient bien écrits.
                    if let Some(c) = t.ctrl {
                        let _ = c.Close();
                    }
                }
                if windows().is_empty() {
                    PostQuitMessage(0);
                } else if !sh(|s| s.quitting) {
                    dirty();
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

extern "system" fn hubproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ACTION => dispatch(),
            WM_BLOCKER => {
                mark("règles de blocage prêtes");
                // Sans moteur lancé, les règles seront chargées avec lui.
                let w = windows().into_iter().find_map(|h| at(h, || with(|a| a.tabs.iter().find_map(Tab::web))).flatten());
                if let Some(w) = w {
                    web::load_extensions(&w, &sh(|s| s.data.clone()), true);
                }
            }
            WM_UPDATED => {
                mark("mise à jour en place");
                sh(|s| s.updated = true);
                everywhere(redraw);
            }
            WM_TIMER if wp.0 == TIMER_SLEEP => {
                sleep_idle();
                if sh(|s| s.dirty && !s.quitting) {
                    save_session();
                }
            }
            WM_COPYDATA => {
                let c = &*(lp.0 as *const COPYDATASTRUCT);
                if c.dwData != OPEN_URLS {
                    return LRESULT(0);
                }
                let b = if c.cbData == 0 { &[] } else { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
                let text = String::from_utf8_lossy(b);
                let urls: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
                let all = windows();
                let last = all.iter().find(|h| h.0 as isize == LAST.get()).or(all.first()).copied().unwrap_or_default();
                if urls.is_empty() {
                    post_to(last, Action::NewWindow);
                }
                for u in &urls {
                    post_to(last, Action::New(Some(sh(|s| config::to_url(u, &s.config.search)))));
                }
                if !urls.is_empty() {
                    if IsIconic(last).as_bool() {
                        let _ = ShowWindow(last, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(last);
                }
                return LRESULT(1);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

extern "system" fn popupproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_ACTIVATE && wp.0 & 0xFFFF == 0 {
            post_to(GetWindow(hwnd, GW_OWNER).unwrap_or_default(), Action::PopupClose(hwnd.0 as isize));
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Barre d'adresse (`id` 1) et recherche des pages natives (`id` 2).
extern "system" fn editproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, _: usize) -> LRESULT {
    unsafe {
        let parent = GetParent(h).unwrap_or_default();
        at(parent, || {
            let address = id == 1;
            match msg {
                WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
                    VK_RETURN if address => {
                        let t = text_of(h);
                        if !t.trim().is_empty() {
                            SendMessageW(h, EM_SETMODIFY, Some(WPARAM(0)), None);
                            post(Action::Go(t));
                        }
                        return LRESULT(0);
                    }
                    VK_ESCAPE if address => {
                        let open = with(|a| !a.sugg.is_empty()) == Some(true);
                        post(if open { Action::SuggestHide } else { Action::LeaveAddress });
                        return LRESULT(0);
                    }
                    VK_ESCAPE => {
                        let _ = SetWindowTextW(h, w!(""));
                        post(Action::Filter);
                        return LRESULT(0);
                    }
                    k @ (VK_DOWN | VK_UP) if address => {
                        post(Action::SuggestMove(if k == VK_DOWN { 1 } else { -1 }));
                        return LRESULT(0);
                    }
                    k @ (VK_DOWN | VK_UP | VK_NEXT | VK_PRIOR) => {
                        let d = match k {
                            VK_DOWN => 40.0,
                            VK_UP => -40.0,
                            VK_NEXT => 400.0,
                            _ => -400.0,
                        };
                        with(|a| panel::scroll_by(a, d));
                        redraw();
                        return LRESULT(0);
                    }
                    _ => {}
                },
                // Évite le bip de Windows pour Entrée, Échap et Tab.
                WM_CHAR if matches!(wp.0, 13 | 27 | 9) => return LRESULT(0),
                // La molette fait défiler la page, pas le champ.
                WM_MOUSEWHEEL => return SendMessageW(parent, msg, Some(wp), Some(lp)),
                // Le premier clic sélectionne toute l'adresse.
                WM_LBUTTONDOWN if address && GetFocus() != h => {
                    post(Action::FocusAddress);
                    return LRESULT(0);
                }
                _ => {}
            }
            DefSubclassProc(h, msg, wp, lp)
        })
    }
}

// ---------------------------------------------------------------- démarrage

/// Crée une fenêtre vide, encore cachée.
pub fn create_window(place: Option<[i32; 4]>) -> Option<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let dpi = GetDpiForSystem() as i32;
        let (x, y, w, h) = match place {
            Some([l, t, r, b]) => (l, t, r - l, b - t),
            None => (CW_USEDEFAULT, CW_USEDEFAULT, 1280 * dpi / 96, 820 * dpi / 96),
        };
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("Optimium"), w!("Optimium"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h,
            None, None, Some(inst), None,
        )
        .ok()?;
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let palette = apply_theme(hwnd, is_dark(&sh(|s| s.config.clone())));
        let field = |id: usize, cue: T| -> Option<HWND> {
            let e = CreateWindowExW(
                WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10,
                Some(hwnd), None, Some(inst), None,
            )
            .ok()?;
            set_font(e, scale);
            let cue = HSTRING::from(t(cue));
            SendMessageW(e, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as _)));
            let _ = SetWindowSubclass(e, Some(editproc), id, 0);
            Some(e)
        };
        let (edit, search) = (field(1, T::Address)?, field(2, T::Filter)?);
        add_window(App {
            hwnd,
            edit,
            search,
            popup: HWND::default(),
            popup_ctrl: None,
            popup_closed: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now),
            popup_ext: usize::MAX,
            palette,
            scale,
            tabs: vec![],
            active: 0,
            hover: Hit::None,
            pressed: Hit::None,
            editing: false,
            fullscreen: None,
            page: None,
            list: HWND::default(),
            sugg: vec![],
            picked: None,
            typed: String::new(),
            completion: None,
            drag: None,
            tab_move: false,
            drop_at: None,
        });
        // Recalcule le cadre sans barre de titre avant le premier affichage.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        Some(hwnd)
    }
}

/// Ouvre une fenêtre, avec ses onglets retrouvés ou un nouvel onglet.
fn open_window(state: Option<&store::WinState>) {
    let forced: Option<[i32; 4]> = std::env::var("OPTIMIUM_POSITION").ok().and_then(|v| {
        // `x,y,largeur,hauteur`, utile pour les essais.
        let n: Vec<i32> = v.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        <[i32; 4]>::try_from(n).ok().map(|[x, y, w, h]| [x, y, x + w, y + h])
    });
    let beside = || {
        let r = placement(cur()).rcNormalPosition;
        with(|a| a.scale).map(|s| (28.0 * s) as i32).map(|d| [r.left + d, r.top + d, r.right + d, r.bottom + d])
    };
    let saved = state.map(|s| s.place).filter(|p| on_screen(*p));
    let place = match state {
        Some(_) => forced.or(saved),
        None => beside().filter(|p| on_screen(*p)).or(forced),
    };
    let Some(h) = create_window(place) else { return };
    at(h, || unsafe {
        match state {
            Some(s) if !s.tabs.is_empty() => fill(s),
            _ => run(Action::New(None)),
        }
        layout();
        let max = forced.is_none() && state.is_some_and(|s| s.maximized);
        let show = match std::env::var_os("OPTIMIUM_DISCRET") {
            Some(_) => SW_SHOWNOACTIVATE,
            None if max => SW_SHOWMAXIMIZED,
            None => SW_SHOW,
        };
        let _ = ShowWindow(h, show);
        let _ = UpdateWindow(h);
        if state.is_none_or(|s| s.tabs.is_empty()) {
            focus_field();
        }
    });
}

/// Si Optimium tourne déjà avec ces données, lui confie les adresses et renvoie vrai.
fn hand_over(name: &HSTRING, urls: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), None, w!("OptimiumInterne"), name) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let text = urls.join("\n");
        let c = COPYDATASTRUCT { dwData: OPEN_URLS, cbData: text.len() as u32, lpData: text.as_ptr() as _ };
        let mut r = 0usize;
        let l = LPARAM(&c as *const _ as isize);
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), l, SMTO_ABORTIFHUNG, 5000, Some(&mut r));
        r == 1
    }
}

/// Charge les icônes encore utiles et supprime les autres, pour ne pas garder trace de tous les sites vus.
fn load_icons(s: &mut Shared, session: &[store::WinState]) {
    let dir = s.data.join("icones");
    let used: HashSet<&str> = s
        .favs
        .iter()
        .map(|f| f.url.as_str())
        .chain(session.iter().flat_map(|w| w.tabs.iter().map(|t| t.0.as_str())))
        .map(config::host)
        .collect();
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
        match name.strip_suffix(".png") {
            Some(h) if used.contains(h) => drop(s.painter.image_file(&p).map(|b| s.icons.insert(h.into(), b))),
            Some(_) => drop(std::fs::remove_file(p)),
            None => {}
        }
    }
}

fn main() -> Result<()> {
    let (flags, urls): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    if flags.iter().any(|f| f == maj::CHECK) {
        std::process::exit(maj::ALIVE);
    }
    let resume = flags.iter().any(|f| f == maj::RESUME);
    let exe = std::env::current_exe().unwrap_or_default();
    STARTED.set(Some(Instant::now()));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let data = config::data_dir();
        for d in ["extensions", "icones"] {
            let _ = std::fs::create_dir_all(data.join(d));
        }
        let data: PathBuf = std::path::absolute(&data).unwrap_or(data);
        let name = HSTRING::from(data.to_string_lossy().to_lowercase());
        if hand_over(&name, &urls) {
            return Ok(());
        }

        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        for (name, f) in [
            (w!("Optimium"), wndproc as unsafe extern "system" fn(_, _, _, _) -> _),
            (w!("OptimiumPopup"), popupproc as _),
            (w!("OptimiumListe"), panel::listproc as _),
            (w!("OptimiumInterne"), hubproc as _),
        ] {
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(f),
                hInstance: inst,
                hCursor: cursor,
                hIcon: LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default(),
                lpszClassName: name,
                ..Default::default()
            });
        }
        let hub = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("OptimiumInterne"), &name, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None,
            Some(inst), None,
        )?;
        HUB.set(hub);

        let config = config::load(&data);
        lang::init(&config.language);
        let (session, show_bar) = store::load_session(&data.join("session.json"));
        let mut shared = Shared {
            env: None,
            painter: Painter::new()?,
            config,
            exts: vec![],
            exts_started: false,
            closed: vec![],
            next_id: 0,
            history: Default::default(),
            favs: store::load_favs(&data.join("favoris.json")),
            show_bar,
            icons: HashMap::new(),
            dirty: false,
            quitting: false,
            updated: false,
            restart: false,
            data: data.clone(),
        };
        panel::CLEAR.set(shared.painter.width(t(T::ClearHistory)) + 32.0);
        for f in &mut shared.favs {
            f.width = shared.painter.width(&f.title).min(150.0) + 40.0;
        }
        load_icons(&mut shared, &session);
        let (restore, block) = (shared.config.restore || resume, shared.config.blocker);
        let updates = shared.config.updates && maj::allowed();
        set_shared(Some(shared));

        let wins: Vec<_> = session.into_iter().filter(|w| restore && !w.tabs.is_empty()).collect();
        for w in &wins {
            open_window(Some(w));
        }
        if wins.is_empty() && urls.is_empty() {
            open_window(Some(&Default::default()));
        }
        if let Some((first, rest)) = urls.split_first() {
            let url = |u: &String| sh(|s| config::to_url(u, &s.config.search));
            match windows().last() {
                Some(h) => at(*h, || run(Action::New(Some(url(first))))),
                None => {
                    open_window(Some(&store::WinState { tabs: vec![(url(first), String::new())], ..Default::default() }))
                }
            }
            if let Some(h) = windows().last() {
                at(*h, || rest.iter().for_each(|u| run(Action::New(Some(url(u))))));
            }
        }
        mark("fenêtre affichée");
        web::start(&data);
        let h = store::History::load(data.join("historique.tsv"));
        sh(|s| s.history = h);
        everywhere(|| {
            if with(|a| a.page.is_some()) == Some(true) {
                panel::refresh(false);
            }
        });
        mark("historique lu");
        let raw = hub.0 as isize;
        if updates {
            let (exe, data) = (exe.clone(), data.clone());
            std::thread::spawn(move || {
                maj::watch(&exe, &data);
                let _ = PostMessageW(Some(HWND(raw as _)), WM_UPDATED, WPARAM(0), LPARAM(0));
            });
        }
        if block {
            std::thread::spawn(move || {
                if blocker::update(&data) {
                    let _ = PostMessageW(Some(HWND(raw as _)), WM_BLOCKER, WPARAM(0), LPARAM(0));
                }
            });
        }
        SetTimer(Some(hub), TIMER_SLEEP, 5000, None);

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && let Some(a) = shortcut(m.wParam.0 as u32)
            {
                post_to(GetAncestor(m.hwnd, GA_ROOT), a);
                continue;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        clear_queue();
        let _ = DestroyWindow(hub);
        let restart = sh(|s| s.restart);
        set_shared(None);
        if restart {
            let _ = std::process::Command::new(exe).arg(maj::RESUME).spawn();
        }
    }
    Ok(())
}
