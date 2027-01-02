#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Optimium : fenêtres, événements et actions.
//!
//! Tout tourne sur un seul fil. Les rappels de WebView2 ne modifient jamais l'état directement :
//! ils déposent une `Action` dans une file, traitée par la boucle de messages.
mod blocker;
mod bandeau;
mod config;
mod drop;
mod ext;
mod futur;
mod icone;
mod intro;
mod lang;
mod maj;
mod panel;
mod reprise;
mod settings;
mod stage;
mod state;
mod store;
mod tabs;
mod touches;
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
use touches::Cmd;
use ui::{Hit, Painter, Palette};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, DataExchange::*, LibraryLoader::*, Memory::*, Ole::OleInitialize, Registry::*, Threading::{GetCurrentProcess, TerminateProcess}},
        UI::{Accessibility::*, Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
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
    /// La seconde case est celle des fenêtres privées.
    static FIELD: Cell<[(HBRUSH, u32, u32); 2]> = const { Cell::new([(HBRUSH(std::ptr::null_mut()), 0, 0); 2]) };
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
    config::dark(&c.theme).unwrap_or_else(system_dark)
}

fn apply_theme(hwnd: HWND, dark: bool, private: bool, futur: bool) -> Palette {
    let p = match (private, futur, dark) {
        (true, ..) => ui::PRIVATE,
        (_, true, true) => ui::FUTURE_DARK,
        (_, true, false) => ui::FUTURE_LIGHT,
        (_, _, true) => ui::DARK,
        _ => ui::LIGHT,
    };
    let bgr = |c: u32| ((c & 255) << 16) | (c & 0xFF00) | (c >> 16);
    unsafe {
        let mut fields = FIELD.get();
        let new = (CreateSolidBrush(COLORREF(bgr(p.field))), bgr(p.text), bgr(p.field));
        let old = std::mem::replace(&mut fields[private as usize], new);
        FIELD.set(fields);
        if !old.0.is_invalid() {
            let _ = DeleteObject(old.0.into());
        }
        let on = BOOL::from(p.dark);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        if futur {
            // La page va jusqu'au bord : ni contour de Windows autour, ni angles droits.
            let (none, round) = (DWMWA_COLOR_NONE, DWMWCP_ROUND);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        }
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
    if futur::on() {
        if unsafe { !IsIconic(cur()).as_bool() } {
            futur::layout(420);
        }
        return;
    }
    let Some((edit, search, field, find, scale, full, bar, rc, page, right)) = with(|a| {
        let l = a.layout();
        let find = a.page.is_some().then(|| panel::frame(a, l.bar).field());
        let cur = a.tabs.get(a.active_index());
        let page = cur.filter(|t| t.shows_page()).and_then(|t| t.ctrl.clone());
        let right = if cur.and_then(Tab::zoomed).is_some() { 94.0 } else { 42.0 };
        (a.edit, a.search, l.field(), find, a.scale, a.fullscreen.is_some(), l.bar, client(a.hwnd), page, right)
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
        place(edit, field, right, !full);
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
    let private = with(|a| a.private) == Some(true);
    let name = if private { format!("Optimium ({})", t(T::Private)) } else { "Optimium".into() };
    unsafe {
        let _ = SetWindowTextW(cur(), &HSTRING::from(format!("{s} – {name}")));
    }
}

pub fn set_fullscreen(on: bool) {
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
            // Windows prend un plein écran pour un jeu et bloque la barre des tâches. Masquée
            // automatiquement, elle ne gêne pas : on la laisse venir quand la souris touche le bord.
            let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
            if SHAppBarMessage(ABM_GETSTATE, &mut bar) as u32 & ABS_AUTOHIDE != 0 {
                let _ = SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as _)));
            }
            SetWindowLongPtrW(h, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW.0) as isize);
            let _ = SetWindowPos(h, Some(HWND_TOP), m.left, m.top, m.right - m.left, m.bottom - m.top, flags);
        } else if let Some(wp) = with(|a| a.fullscreen.take()).flatten() {
            let _ = RemovePropW(h, w!("NonRudeHWND"));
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
    let anchor = futur::rect_of(Hit::Ext(i)).unwrap_or(anchor);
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
    let anchor = with(|a| a.popup_ext).and_then(|i| futur::rect_of(Hit::Ext(i))).unwrap_or(anchor);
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

pub fn open_path(p: PathBuf) {
    unsafe {
        ShellExecuteW(Some(cur()), w!("open"), &HSTRING::from(p.as_path()), None, None, SW_SHOWNORMAL);
    }
}

// ---------------------------------------------------------------- menus

/// Affiche un menu sous le point donné et renvoie le choix ; une ligne vide fait un séparateur.
fn choose(items: &[(usize, String)], x: i32, y: i32, flags: TRACK_POPUP_MENU_FLAGS) -> usize {
    let mut pt = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(cur(), &mut pt);
    }
    choose_at(items, None, pt, flags)
}

/// Choix dans une liste, sous la souris ; `now` est la ligne cochée.
pub fn pick(list: &[String], now: Option<usize>) -> Option<usize> {
    let items: Vec<_> = list.iter().enumerate().map(|(i, t)| (i + 1, t.clone())).collect();
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        if let Some((x, y)) = panel::pick_point() {
            pt = POINT { x, y };
            let _ = ClientToScreen(cur(), &mut pt);
        }
    }
    choose_at(&items, now.map(|n| n + 1), pt, TPM_LEFTALIGN).checked_sub(1)
}

fn choose_at(items: &[(usize, String)], now: Option<usize>, pt: POINT, flags: TRACK_POPUP_MENU_FLAGS) -> usize {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, t) in items {
            // Dans un menu, « & » soulignerait la lettre suivante.
            let t = HSTRING::from(t.replace('&', "&&"));
            let kind = if *id == 0 { MF_SEPARATOR } else if now == Some(*id) { MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, kind, *id, &t);
        }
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
    let page = with(|a| a.current().is_some_and(|t| t.shows_page() && t.ctrl.is_some())) == Some(true);
    let bar = if bar { T::HideBar } else { T::ShowBar };
    let item = |i: usize, k: T, shift: bool, key: char| (i, format!("{}\t{}", t(k), keys(shift, key)));
    let line = || (0, String::new());
    let mut items = vec![
        item(1, T::NewTab, false, 'T'),
        item(2, T::NewWindow, false, 'N'),
        item(11, T::PrivateWindow, true, 'N'),
        item(3, T::Reopen, true, 'T'),
        line(),
        item(5, T::Favorites, true, 'O'),
        item(4, T::History, false, 'H'),
        item(12, T::Downloads, false, 'J'),
        item(6, bar, true, 'B'),
        line(),
        (7, t(T::ExtFolder).into()),
        item(8, T::Settings, false, ','),
        line(),
        (9, t(T::Quit).into()),
    ];
    if page {
        let at = items.len() - 5;
        items.splice(at..at, [item(13, T::Find, false, 'F'), item(14, T::Print, false, 'P'), line()]);
    }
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
        8 => post(Action::Open(SETTINGS.into())),
        9 => post(Action::Quit),
        10 => post(Action::Restart),
        11 => post(Action::Private),
        12 => post(Action::Downloads),
        13 => post(Action::Find),
        14 => post(Action::Print),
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
    if with(|a| a.page.as_ref().is_some_and(|p| !p.history && !p.settings)) == Some(true) {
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
    let Some(Some((id, n, pinned, muted, web))) = with(|a| {
        let t = a.tabs.get(i)?;
        Some((t.id, a.tabs.len(), t.pinned, t.muted, t.ctrl.is_some()))
    }) else {
        return;
    };
    let mut items = vec![(3, t(if pinned { T::Unpin } else { T::Pin }).to_string())];
    if web {
        items.push((4, t(if muted { T::Unmute } else { T::Mute }).to_string()));
    }
    if n > 1 {
        items.push((1, t(T::ToWindow).to_string()));
    }
    items.push((2, format!("{}\t{}", t(T::Close), keys(false, 'W'))));
    match choose(&items, x, y, TPM_LEFTALIGN) {
        1 => post(Action::Detach(id, 0.0)),
        2 => post(Action::Close(id)),
        3 => post(Action::Pin(id)),
        4 => post(Action::Mute(id)),
        _ => {}
    }
}

fn top_menu(i: usize, x: i32, y: i32) {
    let Some(url) = sh(|s| s.top.get(i).cloned()) else { return };
    match choose(&[(1, t(T::OpenNewTab).into()), (2, t(T::Remove).into())], x, y, TPM_LEFTALIGN) {
        1 => post(Action::New(Some(url))),
        2 => {
            sh(|s| {
                let mut hidden = s.config.hidden.clone();
                hidden.push(store::bare_host(&url).into());
                if config::set(&s.data, "hidden_sites", serde_json::json!(hidden)) {
                    s.config.hidden = hidden;
                }
                s.top_key = (0, 0);
                s.refresh_top();
            });
            everywhere(redraw);
        }
        _ => {}
    }
}

/// Menu du cadenas : ce que ce site a le droit de faire et ce qu'il a enregistré.
fn site_menu() {
    let Some(Some((w, url))) = with(|a| a.current().filter(|t| t.shows_page()).and_then(|t| Some((t.web()?, t.url.clone()))))
    else {
        return;
    };
    if !url.starts_with("http") {
        return;
    }
    let futur = futur::rect_of(Hit::Lock);
    let (x, y) = with(|a| {
        let r = futur.unwrap_or_else(|| a.layout().rect_of(Hit::Lock));
        ((r.left * a.scale) as i32, (r.bottom * a.scale) as i32 + 6)
    })
    .unwrap_or_default();
    let r = match choose(&[(1, t(T::ResetPermissions).into()), (2, t(T::SiteData).into())], x, y, TPM_LEFTALIGN) {
        1 => web::reset_permissions(&w, &url),
        2 if confirm(&format!("{}\n{}", t(T::SiteData), config::host(&url))) => web::clear_site(&w, &url),
        _ => Ok(()),
    };
    if let Err(e) = r {
        mark(&format!("données du site : {e}"));
    }
}

/// Charge les extensions qu'on vient d'ajouter, tout de suite si une page est ouverte.
pub fn reload_extensions() {
    let page = normal_windows().into_iter().find_map(|h| at(h, || with(|a| a.tabs.iter().find_map(|t| t.ctrl.clone())).flatten()));
    let (data, block) = sh(|s| (s.data.clone(), s.config.blocker));
    match page.and_then(|c| unsafe { c.CoreWebView2() }.ok()) {
        Some(w) => web::load_extensions(&w, &data, block),
        None => sh(|s| s.exts_started = false),
    }
}

pub fn confirm(what: &str) -> bool {
    let text = HSTRING::from(format!("{what}\n\n{}", t(T::NoUndo)));
    let kind = MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2;
    unsafe { MessageBoxW(Some(cur()), &text, w!("Optimium"), kind) == IDOK }
}

// ---------------------------------------------------------------- réglages appliqués sans redémarrer

fn apply_palette() {
    let (dark, private) = (sh(|s| is_dark(&s.config)), with(|a| a.private) == Some(true));
    let p = apply_theme(cur(), dark, private, futur::on());
    let Some((w, e, f)) = with(|a| {
        a.palette = p;
        (a.tabs.iter().find_map(Tab::web), a.edit, a.search)
    }) else {
        return;
    };
    w.inspect(|w| web::scheme(w, dark));
    redraw();
    unsafe {
        let _ = InvalidateRect(Some(e), None, true);
        let _ = InvalidateRect(Some(f), None, true);
    }
}

fn set_cues() {
    let Some((e, f)) = with(|a| (a.edit, a.search)) else { return };
    for (e, cue) in [(e, T::Address), (f, T::Filter)] {
        let cue = HSTRING::from(t(cue));
        unsafe {
            SendMessageW(e, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as _)));
        }
    }
}

pub fn apply_config() {
    sh(|s| panel::CLEAR.set(s.painter.width(t(T::ClearHistory)) + 32.0));
    let (passwords, fill) = sh(|s| (s.config.passwords, s.config.fill));
    everywhere(|| {
        apply_palette();
        set_cues();
        let webs: Vec<ICoreWebView2> = with(|a| match a.private {
            true => vec![],
            false => a.tabs.iter().filter_map(Tab::web).collect(),
        })
        .unwrap_or_default();
        webs.iter().for_each(|w| web::settings(w, passwords, fill));
        if with(|a| a.page.is_some()) == Some(true) {
            panel::refresh(true);
        }
        set_caption();
        layout();
    });
}

/// Ajoute ou retire le bloqueur tout de suite, sans relancer le navigateur.
pub fn apply_blocker() {
    let (on, data) = sh(|s| (s.config.blocker, s.data.clone()));
    if !on {
        sh(|s| s.exts.retain(|e| e.man.folder != blocker::FOLDER));
    }
    if on {
        fetch_rules(data.clone());
    }
    if let Some(w) = normal_web() {
        web::load_extensions(&w, &data, on);
    }
}

fn fetch_rules(data: PathBuf) {
    let hub = HUB.get().0 as isize;
    std::thread::spawn(move || {
        if blocker::update(&data) {
            unsafe {
                let _ = PostMessageW(Some(HWND(hub as _)), WM_BLOCKER, WPARAM(0), LPARAM(0));
            }
        }
    });
}

fn engine_language() -> &'static str {
    if sh(|s| lang::known(&s.config.language)) { lang::code() } else { "" }
}

/// Le moteur s'est arrêté d'un coup : on le relance et chaque onglet reprendra sa page.
fn engine_lost() {
    if sh(|s| s.env.take()).is_none() {
        return;
    }
    let tries = sh(|s| {
        s.lost.retain(|t| t.elapsed() < Duration::from_secs(60));
        s.lost.push(Instant::now());
        s.exts.clear();
        s.exts_started = false;
        s.lost.len()
    });
    close_popup();
    everywhere(|| {
        let old = with(|a| {
            let active = a.active;
            let mut old = vec![];
            for t in &mut a.tabs {
                old.extend(t.ctrl.take());
                t.creating = false;
                (t.loading, t.sound) = (false, false);
                let shown = t.id == active && t.shows_page();
                if shown {
                    (t.loading, t.pending) = (true, Some(t.url.clone()));
                }
                t.sleeping = t.shows_page() && !shown;
            }
            old
        });
        drop(old);
        layout();
    });
    // Un moteur qui tombe sans arrêt ne doit pas être relancé sans fin.
    if tries > 3 {
        return post(Action::Fatal("WebView2".into()));
    }
    web::start(&sh(|s| s.data.clone()), engine_language());
}

// ---------------------------------------------------------------- actions

pub fn run(action: Action) {
    let active = with(|a| a.active).unwrap_or(0);
    match action {
        // En mode futur, une nouvelle page commence par la vue de toutes les autres.
        Action::New(None) if futur::on() && with(|a| a.tabs.is_empty()) == Some(false) => futur::open_space(),
        Action::New(url) => {
            let id = new_tab(url.is_some());
            activate(id);
            if let Some(u) = url {
                go(id, u);
            }
        }
        Action::NewWindow => open_window(None, false),
        Action::Private => open_window(None, true),
        Action::Popup(_, args, deferral, behind) => {
            let url = web::string(|p| unsafe { args.Uri(p) });
            let id = new_tab(true);
            with(|a| {
                if let Some(t) = a.tab(id) {
                    t.url = if url.is_empty() { "about:blank".into() } else { url };
                    t.loading = true;
                    t.opener = Some((args, deferral));
                }
            });
            if behind {
                layout();
            } else {
                activate(id);
            }
            ensure_engine(id);
        }
        Action::Close(id) => close_tab(id),
        Action::CloseActive => close_tab(futur::pointed().unwrap_or(active)),
        Action::CloseWindow => unsafe {
            let _ = PostMessageW(Some(cur()), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        Action::Activate(id) => activate(id),
        Action::Show(id) => {
            unsafe {
                if IsIconic(cur()).as_bool() {
                    let _ = ShowWindow(cur(), SW_RESTORE);
                }
                let _ = SetForegroundWindow(cur());
            }
            activate(id);
        }
        Action::Pin(id) => toggle_pin(id),
        Action::Mute(id) => {
            if let Some(Some((w, muted))) = with(|a| a.tab(id).and_then(|t| Some((t.web()?, t.muted)))) {
                web::mute(&w, !muted);
            }
        }
        Action::Audio(id, sound, muted) => {
            with(|a| a.tab(id).map(|t| (t.sound, t.muted) = (sound, muted)));
            redraw();
        }
        Action::Zoom(id, z) => {
            // À chaque nouvelle page, le moteur revient à 100 % de lui-même : on remet le zoom du site.
            let loading = with(|a| a.tab(id).is_some_and(|t| t.loading)) == Some(true);
            if loading && (z - 1.0).abs() < 0.004 { restore_zoom(id) } else { set_zoom(id, z) }
        }
        Action::ZoomReset => {
            if let Some(Some(c)) = with(|a| a.current().and_then(|t| t.ctrl.clone())) {
                unsafe {
                    let _ = c.SetZoomFactor(1.0);
                }
                set_zoom(active, 1.0);
            }
        }
        Action::Crashed(id) => {
            let w = with(|a| {
                let t = a.tab(id)?;
                (t.loading, t.sound) = (false, false);
                // Une page qui retombe aussitôt reste sur le message d'erreur du moteur.
                let again = t.crashed.replace(Instant::now()).is_some_and(|c| c.elapsed() < Duration::from_secs(30));
                if again { None } else { t.web() }
            });
            if let Some(Some(w)) = w {
                unsafe {
                    let _ = w.Reload();
                }
            }
            redraw();
        }
        Action::EngineLost => engine_lost(),
        Action::Downloads | Action::Find | Action::Print => {
            let cur = with(|a| a.current().filter(|t| t.shows_page()).and_then(|t| Some((t.ctrl.clone()?, t.web()?)))).flatten();
            match (cur, action) {
                (Some((c, w)), what) => {
                    unsafe {
                        let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                    match what {
                        Action::Downloads => web::downloads(&w),
                        Action::Print => web::print(&w),
                        _ => {
                            if let Err(e) = web::find(&w) {
                                mark(&format!("recherche dans la page : {e}"));
                            }
                        }
                    }
                }
                (None, Action::Downloads) => post(Action::Open("edge://downloads/all".into())),
                (None, Action::Find) => focus_field(),
                _ => {}
            }
        }
        Action::ToggleFullscreen => {
            let on = with(|a| a.fullscreen.is_none() && a.current().is_some_and(|t| t.shows_page()));
            set_fullscreen(on == Some(true));
        }
        Action::ClearData => settings::clear_data(),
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
            let private = with(|a| a.private) == Some(true);
            if let Some(u) = sh(|s| if private { None } else { s.closed.pop() }) {
                post(Action::New(Some(u)));
            }
        }
        Action::Go(text) => submit(active, text, false),
        Action::GoNew(text) => submit(active, text, true),
        Action::Take(g, new) => take(active, *g, new),
        Action::Turn(d) => turn(d),
        Action::Links => {
            if with(|a| a.editing) == Some(true) {
                post(Action::LeaveAddress);
            }
            let page = with(|a| a.current().filter(|t| t.shows_page()).and_then(|t| t.ctrl.clone())).flatten().filter(|_| !futur::in_space());
            // Hors d'une page web il n'y a rien à étiqueter : F8 ne peut alors que quitter le mode.
            with(|a| a.hints = page.is_some() && !a.hints);
            if let Some(c) = page {
                unsafe {
                    if !GetFocus().is_invalid() {
                        let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                }
                hint(active);
            }
        }
        Action::Hint(id) => hint(id),
        Action::CopyUrl => {
            let url = with(|a| a.current().filter(|t| t.shows_page()).map(|t| t.url.clone())).flatten();
            if url.is_some_and(|u| copy(&u)) {
                futur::nod();
            }
        }
        Action::Undo => panel::undo(),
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
        Action::FocusAddress if futur::on() => futur::open_field(),
        Action::FocusAddress => focus(with(|a| a.edit).unwrap_or_default()),
        Action::LeaveAddress => {
            panel::hide();
            if futur::on() {
                futur::close_field();
            }
            if futur::in_space() {
                futur::set_text("");
                return focus_field();
            }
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
            futur::unmark();
            panel::typing();
        }
        Action::Filter => panel::refresh(false),
        Action::SuggestMove(d) => panel::move_pick(d),
        Action::SuggestPick(i) => {
            let Some(Some(g)) = with(|a| a.sugg.get(i).cloned()) else { return };
            match (g.cmd, g.tab) {
                (Some((c, _)), _) => touches::run(c),
                (_, Some(tab)) => show_tab(tab),
                _ => {
                    panel::hide();
                    go(target(active), g.url);
                }
            }
        }
        Action::SuggestForget => panel::forget(),
        Action::Recent => {
            if futur::on() {
                futur::open_field();
            } else {
                focus(with(|a| a.edit).unwrap_or_default());
            }
            panel::search_tabs();
        }
        Action::RowMove(d) => panel::move_row(d),
        Action::RowOpen(new) => {
            if let Some(i) = panel::picked_row() {
                click(Hit::Row(i), new);
            }
        }
        Action::RowForget => {
            if let Some(Some(i)) = with(|a| a.page.as_ref().filter(|p| !p.settings)?.pick) {
                panel::delete_row(i);
            }
        }
        Action::Do(c) => touches::act(c),
        Action::ShowKeys(n) => touches::show(n),
        Action::Swap => {
            let editing = with(|a| a.editing) == Some(true);
            if editing {
                futur::leave_space();
            }
            post(if editing { Action::LeaveAddress } else { Action::FocusAddress });
        }
        Action::Shift(d) => shift_tab(d),
        Action::SuggestHide => {
            // Ce qu'on avait tapé revient : l'adresse d'une ligne abandonnée ne doit pas rester dans la barre.
            if let Some(Some((e, text))) = with(|a| a.picked.filter(|_| !a.tabs_only && a.hold.is_none()).map(|_| (a.edit, a.typed.clone()))) {
                unsafe {
                    let _ = SetWindowTextW(e, &HSTRING::from(text));
                    SendMessageW(e, EM_SETSEL, Some(WPARAM(0x7FFF)), Some(LPARAM(0x7FFF)));
                }
            }
            panel::hide();
        }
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
            restore_zoom(id);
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
            restore_zoom(id);
            record(id, true);
            hint(id);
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
        Action::Mode(futur) => set_mode(futur),
        Action::Esc => futur::escape(),
        Action::Shot(id, s) => futur::shot(id, s),
        Action::Layout => layout(),
        Action::Passwords(n, file) => settings::passwords_done(n, &file),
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
    let private = with(|a| a.private) == Some(true);
    let b = sh(|sh| {
        let b = s.and_then(|s| sh.painter.image_stream(&s))?;
        if !private && !host.is_empty() && sh.icons.insert(host.clone(), b.clone()).is_none() {
            let _ = std::fs::write(sh.data.join("icones").join(format!("{host}.png")), &bytes);
        }
        Some(b)
    });
    with(|a| a.tab(id).map(|t| t.icon = b));
    everywhere(redraw);
}

/// Retient le zoom choisi par l'utilisateur pour ce site, sauf en navigation privée.
fn set_zoom(id: u32, z: f64) {
    let host = with(|a| {
        let private = a.private;
        let t = a.tab(id)?;
        let new = (t.zoom - z).abs() > 0.001;
        t.zoom = z;
        (new && !private && t.shows_page()).then(|| config::host(&t.url).to_string())
    });
    if let Some(h) = host.flatten().filter(|h| !h.is_empty()) {
        sh(|s| {
            if (z - 1.0).abs() < 0.004 { s.zooms.remove(&h) } else { s.zooms.insert(h, z) };
            store::save_zooms(&s.data.join("zoom.json"), &s.zooms);
        });
    }
    layout();
}

/// Le zoom choisi pour un site est retrouvé à chaque visite.
fn restore_zoom(id: u32) {
    let Some(Some((c, host))) =
        with(|a| a.tab(id).filter(|t| t.shows_page()).and_then(|t| Some((t.ctrl.clone()?, config::host(&t.url).to_string()))))
    else {
        return;
    };
    let want = sh(|s| s.zooms.get(&host).copied()).unwrap_or(1.0).clamp(0.25, 5.0);
    let private = with(|a| a.private) == Some(true);
    if (web::zoom(&c) - want).abs() > 0.004 && !(private && want == 1.0) {
        with(|a| a.tab(id).map(|t| t.zoom = want));
        unsafe {
            let _ = c.SetZoomFactor(want);
        }
        layout();
    }
}

/// Va à un onglet déjà ouvert ; le nouvel onglet vide d'où vient la demande n'a plus d'utilité.
/// Met un texte dans le presse-papiers.
fn copy(text: &str) -> bool {
    let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(cur())).is_err() {
            return false;
        }
        let ok = EmptyClipboard().and_then(|_| GlobalAlloc(GMEM_MOVEABLE, w.len() * 2)).and_then(|m| {
            std::ptr::copy_nonoverlapping(w.as_ptr(), GlobalLock(m) as *mut u16, w.len());
            let _ = GlobalUnlock(m);
            // 13 : texte Unicode. Windows devient propriétaire du bloc.
            SetClipboardData(13, Some(HANDLE(m.0)))
        });
        let _ = CloseClipboard();
        ok.is_ok()
    }
}

/// Ouvre ce qui est écrit dans la barre : adresse ou recherche.
fn submit(active: u32, text: String, new: bool) {
    let done = with(|a| a.completion.take()).flatten().filter(|c| c.0 == text);
    open_at(active, done.map_or_else(|| sh(|s| config::to_url(&text, &s.config.search)), |c| c.1), new);
}

/// Ouvre une suggestion choisie : commande, page déjà ouverte ou adresse.
fn take(active: u32, g: store::Suggestion, new: bool) {
    match (g.cmd, g.tab) {
        (Some((c, _)), _) => touches::run(c),
        (_, Some(tab)) if !new => show_tab(tab),
        _ => open_at(active, g.url, new),
    }
}

/// Suggestion qu'Entrée doit ouvrir : celle que montre la barre, ou la première en cherchant un onglet.
fn chosen(text: &str) -> Option<store::Suggestion> {
    with(|a| {
        let i = if a.tabs_only { a.lit() } else { a.picked }?;
        a.sugg.get(i).filter(|g| a.tabs_only || g.shown() == text).cloned()
    })
    .flatten()
}

fn open_at(active: u32, url: String, new: bool) {
    panel::hide();
    if new && with(|a| a.current().is_some_and(|t| !t.url.is_empty())) == Some(true) {
        show_address();
        return post(Action::New(Some(url)));
    }
    go(target(active), url);
}

/// Accorde les étiquettes de la page affichée avec le mode F8 de la fenêtre.
pub fn hint(id: u32) {
    let now = with(|a| {
        let on = a.hints;
        if a.active != id {
            return None;
        }
        let t = a.tab(id).filter(|t| t.shows_page())?;
        let was = std::mem::replace(&mut t.hinted, on);
        if on || was { t.web().map(|w| (w, on)) } else { None }
    });
    if let Some(Some((w, on))) = now {
        web::links(&w, on);
    }
}

pub fn show_tab(id: u32) {
    panel::hide();
    let empty = with(|a| (a.tabs.len() > 1).then(|| a.current().filter(|t| t.url.is_empty()).map(|t| t.id)).flatten());
    post(Action::Show(id));
    if let Some(Some(e)) = empty {
        post(Action::Close(e));
    } else {
        show_address();
    }
}

/// Onglet qui doit recevoir l'adresse validée : depuis la vue d'ensemble, c'est une page de plus.
fn target(active: u32) -> u32 {
    if !futur::in_space() || with(|a| a.current().is_some_and(|t| t.url.is_empty())) == Some(true) {
        return active;
    }
    let id = new_tab(true);
    with(|a| a.active = id);
    id
}

/// Change d'interface sans rien perdre : chaque fenêtre est rouverte avec ses pages, à la même place.
fn set_mode(futur: bool) {
    sh(|s| {
        config::set(&s.data, "interface", serde_json::json!(if futur { "future" } else { "classic" }));
        s.config.futur = Some(futur);
    });
    if futur && stage::stage().is_none() {
        sh(|s| s.config.futur = Some(false));
        return;
    }
    // Les fenêtres privées gardent leur interface : les rouvrir leur ferait tout oublier.
    let old: Vec<HWND> = normal_windows().into_iter().filter(|h| at(*h, || with(|a| a.futur)) != Some(futur)).collect();
    for h in old {
        let Some(w) = window_state(h) else { continue };
        let home = w.tabs.is_empty();
        at(h, || open_window(Some(&w), false));
        let gone = at(h, || {
            close_popup();
            with(|a| std::mem::take(&mut a.tabs)).unwrap_or_default()
        });
        for c in gone.into_iter().filter_map(|t| t.ctrl) {
            unsafe {
                let _ = c.Close();
            }
        }
        unsafe {
            let _ = DestroyWindow(h);
        }
        mark(if home { "interface changée, fenêtre vide" } else { "interface changée" });
    }
    dirty();
}

fn ready(id: u32, ctrl: ICoreWebView2Controller) {
    mark("moteur web prêt");
    let private = with(|a| a.private) == Some(true);
    let (dark, first, data, c, wipe) = sh(|s| {
        let first = !private && !std::mem::replace(&mut s.exts_started, true);
        let wipe = if private { None } else { s.to_clear.take() };
        (is_dark(&s.config), first, s.data.clone(), s.config.clone(), wipe)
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
            web::load_extensions(&w, &data, c.blocker);
        }
        if let Some(kinds) = wipe {
            web::clear(&w, kinds);
        }
        web::settings(&w, c.passwords && !private, c.fill && !private);
        web::strict(&w, private && c.blocker);
        let Some((pending, opener, visible)) = known else {
            let _ = ctrl.Close();
            return;
        };
        // L'onglet a pu changer de fenêtre pendant la création de son moteur.
        let _ = ctrl.SetParentWindow(cur());
        web::scheme(&w, dark);
        // L'autre page d'une paire se montre aussi, sans devenir la page active.
        let shown = visible || with(|a| futur::held(a.fut.as_deref(), id)) == Some(true);
        if futur::on() {
            futur::ready(id, shown);
        }
        let _ = ctrl.SetIsVisible(shown);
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
            'J' => Some(Action::Downloads),
            'M' => Some(Action::Do(Cmd::Mute)),
            _ if vk == VK_OEM_COMMA.0 as u32 => Some(Action::Do(Cmd::Settings)),
            '\t' => Some(Action::Turn(1)),
            _ if vk == VK_NEXT.0 as u32 => Some(Action::Step(1)),
            _ if vk == VK_PRIOR.0 as u32 => Some(Action::Step(-1)),
            _ => None,
        },
        (true, true, false) => match key {
            'T' => Some(Action::Reopen),
            'O' => Some(Action::Open(FAVORITES.into())),
            'B' => Some(Action::ToggleBar),
            'N' => Some(Action::Private),
            'W' => Some(Action::CloseWindow),
            'A' => Some(Action::Recent),
            'D' if sh(|s| s.config.futur) == Some(true) => Some(Action::Do(Cmd::Side)),
            'L' => Some(Action::CopyUrl),
            '\t' => Some(Action::Turn(-1)),
            _ if vk == VK_NEXT.0 as u32 => Some(Action::Shift(1)),
            _ if vk == VK_PRIOR.0 as u32 => Some(Action::Shift(-1)),
            _ if vk == VK_DELETE.0 as u32 => Some(Action::ClearData),
            _ => None,
        },
        (false, false, true) => match VIRTUAL_KEY(vk as u16) {
            VK_LEFT => Some(Action::Back),
            VK_RIGHT => Some(Action::Forward),
            VK_D => Some(Action::FocusAddress),
            VK_G => Some(Action::Links),
            _ => None,
        },
        (false, false, false) if vk == VK_F5.0 as u32 => Some(Action::Reload),
        (false, false, false) if vk == VK_F11.0 as u32 => Some(Action::ToggleFullscreen),
        (false, false, false) if vk == VK_F6.0 as u32 => Some(Action::Swap),
        (false, false, false) if vk == VK_F8.0 as u32 => Some(Action::Links),
        (false, false, false) if vk == VK_F1.0 as u32 => Some(Action::Do(Cmd::Shortcuts)),
        _ => None,
    }
}

/// Raccourcis que le moteur gère lui-même quand la page a le clavier, mais pas la barre native.
fn bar_shortcut(vk: u32) -> Option<Action> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
    if !down(VK_CONTROL) || down(VK_SHIFT) || down(VK_MENU) {
        return None;
    }
    match char::from_u32(vk)? {
        'F' => Some(Action::Find),
        'P' => Some(Action::Print),
        '0' => Some(Action::ZoomReset),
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
        if let Some(f) = a.fut.as_deref() {
            return futur::hit(f, a, x as f32 / a.scale, y as f32 / a.scale);
        }
        if a.fullscreen.is_some() {
            return Hit::None;
        }
        let (x, y, l) = (x as f32 / a.scale, y as f32 / a.scale, a.layout());
        match &a.page {
            Some(p) if y >= l.bar => panel::frame(a, l.bar).hit(p, x, y),
            _ if y >= l.bar => {
                let c = client(a.hwnd);
                let (w, h) = (c.right as f32 / a.scale, c.bottom as f32 / a.scale);
                let empty = !a.private && a.tabs.get(a.active_index()).is_some_and(|t| t.url.is_empty() && !t.loading);
                let place = ui::blank(w, h, l.bar, if empty { sh(|s| s.tops()) } else { 0 });
                let top = (0..place.1).find(|i| ui::inside(&ui::top_rect(*i, w, place), x, y));
                top.map_or(Hit::None, Hit::Top)
            }
            _ => {
                let i = a.active_index();
                let tab = a.tabs.get(i);
                let in_ = |h: Hit| ui::inside(&l.rect_of(h), x, y);
                match l.hit(x, y, i) {
                    Hit::Tab(n) if a.tabs[n].sound && l.has_sound(n) && ui::inside(&l.tab_sound(n, i), x, y) => {
                        Hit::TabSound(n)
                    }
                    Hit::Address if tab.is_some_and(Tab::shows_page) && in_(Hit::Lock) => Hit::Lock,
                    Hit::Address if tab.and_then(Tab::zoomed).is_some() && in_(Hit::Zoom) => Hit::Zoom,
                    h => h,
                }
            }
        }
    })
    .unwrap_or(Hit::None)
}

fn set_hover(h: Hit) {
    // La souris reprend la main sur la ligne choisie au clavier.
    if matches!(h, Hit::Row(_) | Hit::RowDelete(_)) && with(|a| a.hover != h) == Some(true) {
        with(|a| a.page.as_mut().map(|p| p.pick = None));
    }
    if with(|a| std::mem::replace(&mut a.hover, h) != h) == Some(true) {
        redraw();
    }
}

pub fn click(h: Hit, new_tab: bool) {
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
        Hit::Row(i) => match panel::row_opt(i) {
            Some(o) => settings::click(o),
            None => open(panel::row_url(i)),
        },
        Hit::Top(i) => open(sh(|s| s.top.get(i).cloned())),
        Hit::TabSound(i) => post(Action::Mute(id(i))),
        Hit::Lock => site_menu(),
        Hit::Zoom => post(Action::ZoomReset),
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

pub fn track(h: HWND, flags: TRACKMOUSEEVENT_FLAGS) {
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
    if futur::on()
        && let Some(r) = futur::handle(hwnd, msg, wp, lp)
    {
        return r;
    }
    unsafe {
        match msg {
            WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId && futur::on() => {
                // Les lecteurs d'écran voient la page à travers notre fenêtre.
                let p = with(|a| a.current().and_then(|t| t.ctrl.clone())).flatten();
                let p = p.and_then(|c| c.cast::<ICoreWebView2CompositionController2>().ok()?.AutomationProvider().ok());
                if let Some(p) = p.and_then(|p| p.cast::<IRawElementProviderSimple>().ok()) {
                    return UiaReturnRawElementProvider(hwnd, wp, lp, &p);
                }
            }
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
                    h @ (Hit::Fav(_) | Hit::Row(_) | Hit::Top(_)) => click(h, true),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let (x, y) = (lo(lp), hi(lp));
                match hit_at(x, y) {
                    Hit::Fav(i) => fav_menu(i, x, y),
                    Hit::Tab(i) | Hit::TabClose(i) | Hit::TabSound(i) => tab_menu(i, x, y),
                    Hit::Top(i) => top_menu(i, x, y),
                    _ => {}
                }
                return LRESULT(0);
            }
            // Les clics dans la page arrivent au moteur ; Windows nous signale seulement leur début.
            WM_PARENTNOTIFY if wp.0 & 0xFFFF == WM_MBUTTONDOWN as usize => MIDDLE.set(Some(Instant::now())),
            WM_XBUTTONUP => {
                post(if wp.0 >> 16 & 0xFFFF == 1 { Action::Back } else { Action::Forward });
                return LRESULT(1);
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
                        if futur::on() {
                            futur::blink(code == EN_SETFOCUS);
                        }
                        if code == EN_KILLFOCUS {
                            post(Action::SuggestHide);
                        }
                        redraw();
                    }
                    EN_SETFOCUS | EN_KILLFOCUS if futur::on() => {
                        futur::blink(code == EN_SETFOCUS);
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
                let (b, text, bg) = FIELD.get()[GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize & 1];
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, COLORREF(text));
                SetBkColor(dc, COLORREF(bg));
                return LRESULT(b.0 as isize);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let (rc, max) = (client(hwnd), IsZoomed(hwnd).as_bool());
                futur::paint(max);
                with(|a| {
                    if a.fullscreen.is_none() && !a.futur {
                        let _ = sh(|s| s.painter.paint(a, s, dc, rc, max));
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                bandeau::follow(hwnd);
                post(Action::SuggestHide);
                layout();
                return LRESULT(0);
            }
            WM_MOVE | WM_MOVING => {
                bandeau::follow(hwnd);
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
            WM_SETTINGCHANGE if alive() => apply_palette(),
            WM_TIMER if wp.0 == TIMER_HOLD => hold_tick(),
            WM_ACTIVATE if wp.0 & 0xFFFF != 0 => LAST.set(hwnd.0 as isize),
            WM_SETFOCUS => post(Action::LeaveAddress),
            WM_QUERYENDSESSION => {
                save_session();
                return LRESULT(1);
            }
            // La dernière fenêtre fermée est celle qu'on retrouvera au prochain lancement.
            WM_CLOSE if normal_windows() == [hwnd] => save_session(),
            WM_DESTROY => {
                close_popup();
                if futur::on() {
                    drop::refuse(hwnd);
                }
                let (tabs, private) = with(|a| (std::mem::take(&mut a.tabs), a.private)).unwrap_or_default();
                remove_window(hwnd);
                for t in tabs {
                    if let Some((_, d)) = t.opener {
                        let _ = d.Complete();
                    }
                    if !private && !t.url.is_empty() && !is_native(&t.url) {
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
                if let Some(w) = normal_web() {
                    let (data, on) = sh(|s| (s.data.clone(), s.config.blocker));
                    web::load_extensions(&w, &data, on);
                }
            }
            WM_UPDATED => {
                mark("mise à jour prête");
                sh(|s| s.updated = true);
                everywhere(redraw);
                if let Some(h) = normal_windows().first() {
                    bandeau::show(*h);
                }
            }
            WM_TIMER if wp.0 == TIMER_SLEEP => {
                sleep_idle();
                sh(Shared::refresh_top);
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
                // Un lien venu d'ailleurs ne s'ouvre jamais dans une fenêtre privée.
                let all = normal_windows();
                let Some(last) = all.iter().find(|h| h.0 as isize == LAST.get()).or(all.first()).copied() else {
                    let url = |u: &&str| (sh(|s| config::to_url(u, &s.config.search)), String::new());
                    let w = store::WinState { tabs: urls.iter().map(url).collect(), ..Default::default() };
                    open_window(Some(&w), false);
                    return LRESULT(1);
                };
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
            let (ctrl, shift) = (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0);
            let futur = futur::on();
            match msg {
                // Le champ ne sert qu'au clavier : la souris va à la scène, qui dessine le texte.
                WM_NCHITTEST if futur => return LRESULT(HTTRANSPARENT as isize),
                WM_PAINT if futur => {
                    let _ = ValidateRect(Some(h), None);
                    return LRESULT(0);
                }
                WM_KEYDOWN if futur && intro::key(wp.0 as u16) => return LRESULT(0),
                WM_KEYDOWN if futur && address && wp.0 == VK_ESCAPE.0 as usize => {
                    post(Action::Esc);
                    return LRESULT(0);
                }
                _ => {}
            }
            match msg {
                // Alt+Entrée : dans un nouvel onglet.
                WM_SYSKEYDOWN if wp.0 == VK_RETURN.0 as usize => {
                    let t = text_of(h);
                    if !address {
                        post(Action::RowOpen(true));
                    } else if !(futur && futur::enter(true)) {
                        match chosen(&t) {
                            Some(g) => post(Action::Take(Box::new(g), true)),
                            None if !t.trim().is_empty() && with(|a| a.tabs_only) == Some(false) => post(Action::GoNew(t)),
                            None => {}
                        }
                    }
                    return LRESULT(0);
                }
                WM_SYSCHAR if wp.0 == 13 => return LRESULT(0),
                WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
                    VK_RETURN if address => {
                        let t = text_of(h);
                        if futur && futur::enter(ctrl) {
                            return LRESULT(0);
                        }
                        // La suggestion part avec l'action : plus rien ne peut la changer entre-temps.
                        if let (Some(g), false) = (chosen(&t), ctrl) {
                            SendMessageW(h, EM_SETMODIFY, Some(WPARAM(0)), None);
                            post(Action::Take(Box::new(g), false));
                            return LRESULT(0);
                        }
                        if with(|a| a.tabs_only) == Some(true) {
                            return LRESULT(0);
                        }
                        // Ctrl+Entrée complète un simple nom : « wikipedia » devient www.wikipedia.com.
                        let name = with(|a| if a.completion.is_some() { a.typed.clone() } else { t.clone() }).unwrap_or_default();
                        let t = if ctrl { config::dot_com(&name).unwrap_or(t) } else { t };
                        if !t.trim().is_empty() {
                            SendMessageW(h, EM_SETMODIFY, Some(WPARAM(0)), None);
                            post(Action::Go(t));
                        }
                        return LRESULT(0);
                    }
                    VK_RETURN => {
                        post(Action::RowOpen(ctrl));
                        return LRESULT(0);
                    }
                    // « yt » puis Tab : la suite se cherche sur YouTube.
                    VK_TAB if address && !shift && !ctrl
                        && with(|a| a.completion.is_none() && a.picked.is_none() && !a.tabs_only) == Some(true)
                        && let Some(k) = config::site_key(&text_of(h)) =>
                    {
                        let _ = SetWindowTextW(h, &HSTRING::from(k));
                        SendMessageW(h, EM_SETSEL, Some(WPARAM(0x7FFF)), Some(LPARAM(0x7FFF)));
                        SendMessageW(h, EM_SETMODIFY, Some(WPARAM(1)), None);
                        post(Action::Typing);
                        return LRESULT(0);
                    }
                    // Rien à annuler dans le texte : la dernière ligne supprimée revient.
                    VK_Z if ctrl && !shift && !address && SendMessageW(h, EM_CANUNDO, None, None).0 == 0 => {
                        post(Action::Undo);
                        return LRESULT(0);
                    }
                    k @ (VK_TAB | VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT) if address => {
                        let back = k == VK_UP || k == VK_TAB && shift;
                        // Le mode futur a aussi ses commandes et ses pages à parcourir.
                        let dir = match k {
                            VK_LEFT => futur::Dir::Left,
                            VK_RIGHT => futur::Dir::Right,
                            VK_DOWN => futur::Dir::Down,
                            VK_UP => futur::Dir::Up,
                            _ if back => futur::Dir::Back,
                            _ => futur::Dir::Next,
                        };
                        if futur && !ctrl && futur::walk(dir) {
                            return LRESULT(0);
                        }
                        if !matches!(k, VK_LEFT | VK_RIGHT) {
                            let d = if back { -1 } else { 1 };
                            let typed = SendMessageW(h, EM_GETMODIFY, None, None).0 != 0 && !text_of(h).trim().is_empty();
                            if with(|a| a.sugg.is_empty()) == Some(false) {
                                post(Action::SuggestMove(d));
                            } else if !futur && !typed && with(|a| a.tabs_only) == Some(false) {
                                panel::recent(d);
                            }
                            return LRESULT(0);
                        }
                    }
                    VK_DELETE if address && futur && futur::pointed().is_some() => {
                        post(Action::CloseActive);
                        return LRESULT(0);
                    }
                    // En cherchant un onglet, Suppr ferme celui qu'on a choisi.
                    VK_DELETE if address && with(|a| a.tabs_only && a.picked.is_some()) == Some(true) => {
                        if let Some(Some(id)) = with(|a| a.sugg.get(a.picked?)?.tab) {
                            post(Action::Close(id));
                            post(Action::Typing);
                        }
                        return LRESULT(0);
                    }
                    VK_DELETE if address && shift && with(|a| a.picked.is_some()) == Some(true) => {
                        post(Action::SuggestForget);
                        return LRESULT(0);
                    }
                    VK_DELETE if !address && with(|a| a.page.as_ref().is_some_and(|p| p.pick.is_some())) == Some(true) => {
                        post(Action::RowForget);
                        return LRESULT(0);
                    }
                    VK_ESCAPE if address => {
                        let open = with(|a| !a.sugg.is_empty() && !a.tabs_only) == Some(true);
                        post(if open { Action::SuggestHide } else { Action::LeaveAddress });
                        return LRESULT(0);
                    }
                    VK_ESCAPE => {
                        let _ = SetWindowTextW(h, w!(""));
                        post(Action::Filter);
                        return LRESULT(0);
                    }
                    k @ (VK_TAB | VK_DOWN | VK_UP | VK_NEXT | VK_PRIOR) if !address => {
                        post(Action::RowMove(match k {
                            VK_TAB if shift => -1,
                            VK_TAB | VK_DOWN => 1,
                            VK_UP => -1,
                            VK_NEXT => 10,
                            _ => -10,
                        }));
                        return LRESULT(0);
                    }
                    _ => {}
                },
                // Évite le bip de Windows pour Entrée, Échap et Tab.
                WM_CHAR if matches!(wp.0, 10 | 13 | 27 | 9) => return LRESULT(0),
                // La molette fait défiler la page, pas le champ.
                WM_MOUSEWHEEL => return SendMessageW(parent, msg, Some(wp), Some(lp)),
                // Le premier clic sélectionne toute l'adresse.
                WM_LBUTTONDOWN if address && GetFocus() != h => {
                    post(Action::FocusAddress);
                    return LRESULT(0);
                }
                _ => {}
            }
            let r = DefSubclassProc(h, msg, wp, lp);
            if futur && matches!(msg, WM_KEYDOWN | WM_CHAR | WM_SETTEXT | WM_PASTE | WM_CUT | EM_SETSEL | WM_IME_COMPOSITION) {
                redraw();
            }
            r
        })
    }
}

// ---------------------------------------------------------------- démarrage

/// Crée une fenêtre vide, encore cachée.
pub fn create_window(place: Option<[i32; 4]>, private: bool, futur: bool) -> Option<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let dpi = GetDpiForSystem() as i32;
        let (x, y, w, h) = match place {
            Some([l, t, r, b]) => (l, t, r - l, b - t),
            None => (CW_USEDEFAULT, CW_USEDEFAULT, 1280 * dpi / 96, 820 * dpi / 96),
        };
        let hwnd = CreateWindowExW(
            if futur { WS_EX_NOREDIRECTIONBITMAP } else { WINDOW_EX_STYLE(0) }, w!("Optimium"), w!("Optimium"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h,
            None, None, Some(inst), None,
        )
        .ok()?;
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, private as isize);
        let fut = if futur { futur::Futur::new(hwnd, scale).map(Box::new) } else { None };
        if futur && fut.is_none() {
            let _ = DestroyWindow(hwnd);
            return create_window(place, private, false);
        }
        let palette = apply_theme(hwnd, is_dark(&sh(|s| s.config.clone())), private, futur);
        let field = |id: usize| -> Option<HWND> {
            let e = CreateWindowExW(
                WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10,
                Some(hwnd), None, Some(inst), None,
            )
            .ok()?;
            set_font(e, scale);
            let _ = SetWindowSubclass(e, Some(editproc), id, 0);
            Some(e)
        };
        let (edit, search) = (field(1)?, field(2)?);
        add_window(App {
            hwnd,
            edit,
            search,
            popup: HWND::default(),
            popup_ctrl: None,
            popup_closed: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now),
            popup_ext: usize::MAX,
            palette,
            private,
            last_opened: 0,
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
            over: None,
            tabs_only: false,
            hold: None,
            hints: false,
            completion: None,
            drag: None,
            tab_move: false,
            drop_at: None,
            futur,
            fut,
        });
        if futur {
            drop::accept(hwnd);
        }
        at(hwnd, set_cues);
        // Recalcule le cadre sans barre de titre avant le premier affichage.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        Some(hwnd)
    }
}

/// Ouvre une fenêtre, avec ses onglets retrouvés ou un nouvel onglet.
fn open_window(state: Option<&store::WinState>, private: bool) {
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
    let wanted = sh(|s| s.config.futur);
    let futur = wanted != Some(false) && stage::stage().is_some();
    let Some(h) = create_window(place, private, futur) else { return };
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
        if futur && wanted.is_none() && !private {
            intro::ask();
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

/// Charge les icônes des favoris et des onglets retrouvés, et renvoie les sites concernés.
fn load_icons(s: &mut Shared, session: &[store::WinState]) -> HashSet<String> {
    let urls = s.favs.iter().map(|f| &f.url).chain(session.iter().flat_map(|w| w.tabs.iter().map(|t| &t.0)));
    let used: HashSet<String> = urls.map(|u| config::host(u).to_string()).collect();
    used.iter().for_each(|h| load_icon(s, h));
    used
}

fn load_icon(s: &mut Shared, host: &str) {
    if !host.is_empty()
        && let Some(b) = s.painter.image_file(&s.data.join("icones").join(format!("{host}.png")))
    {
        s.icons.insert(host.into(), b);
    }
}

/// Ajoute les icônes des sites fréquents et supprime les autres, pour ne pas garder trace de tous les sites vus.
fn clean_icons(s: &mut Shared, used: &HashSet<String>) {
    let top: HashSet<String> = s.top.iter().map(|u| config::host(u).to_string()).collect();
    top.difference(used).for_each(|h| load_icon(s, h));
    for f in std::fs::read_dir(s.data.join("icones")).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.strip_suffix(".png").is_some_and(|h| !used.contains(h) && !top.contains(h)) {
            let _ = std::fs::remove_file(f.path());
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
        // Comprend l'initialisation de COM, et le glisser-déposer en plus.
        OleInitialize(None)?;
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
        let config = config::load(&data);
        let [big, small] = icone::load(&data, config.icon);
        for (name, f) in [
            (w!("Optimium"), wndproc as unsafe extern "system" fn(_, _, _, _) -> _),
            (w!("OptimiumPopup"), popupproc as _),
            (w!("OptimiumListe"), panel::listproc as _),
            (w!("OptimiumInterne"), hubproc as _),
            (w!("OptimiumBandeau"), bandeau::proc as _),
        ] {
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(f),
                hInstance: inst,
                hCursor: cursor,
                hIcon: big,
                hIconSm: small,
                lpszClassName: name,
                ..Default::default()
            });
        }
        let hub = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("OptimiumInterne"), &name, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None,
            Some(inst), None,
        )?;
        HUB.set(hub);

        lang::init(&config.language);
        let (session, show_bar) = store::load_session(&data.join("session.json"));
        let mut shared = Shared {
            env: None,
            painter: Painter::new(false)?,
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
            zooms: store::load_zooms(&data.join("zoom.json")),
            top: vec![],
            top_key: (0, 0),
            to_clear: None,
            lost: vec![],
            undo: vec![],
            data: data.clone(),
        };
        panel::CLEAR.set(shared.painter.width(t(T::ClearHistory)) + 32.0);
        for f in &mut shared.favs {
            f.width = shared.painter.width(&f.title).min(150.0) + 40.0;
        }
        let used = load_icons(&mut shared, &session);
        let (restore, block) = (shared.config.restore || resume, shared.config.blocker);
        let updates = shared.config.updates && maj::allowed();
        set_shared(Some(shared));

        let wins: Vec<_> = session.into_iter().filter(|w| restore && !w.tabs.is_empty()).collect();
        for w in &wins {
            open_window(Some(w), false);
        }
        if wins.is_empty() && urls.is_empty() {
            open_window(Some(&Default::default()), false);
        }
        if let Some((first, rest)) = urls.split_first() {
            let url = |u: &String| sh(|s| config::to_url(u, &s.config.search));
            match windows().last() {
                Some(h) => at(*h, || run(Action::New(Some(url(first))))),
                None => {
                    open_window(Some(&store::WinState { tabs: vec![(url(first), String::new())], ..Default::default() }), false)
                }
            }
            if let Some(h) = windows().last() {
                at(*h, || rest.iter().for_each(|u| run(Action::New(Some(url(u))))));
            }
        }
        mark("fenêtre affichée");
        // Avant le moteur, qui garde ensuite ce fichier pour lui.
        if let Some((n, file)) = reprise::passwords(&data) {
            post(Action::Passwords(n, file));
        }
        web::start(&data, engine_language());
        let h = store::History::load(data.join("historique.tsv"));
        sh(|s| {
            s.history = h;
            s.refresh_top();
            clean_icons(s, &used);
        });
        everywhere(redraw);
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
            fetch_rules(data);
        }
        if std::env::var_os("OPTIMIUM_DONNEES").is_none() {
            settings::keep_registered();
        }
        SetTimer(Some(hub), TIMER_SLEEP, 5000, None);

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && let Some(a) = shortcut(m.wParam.0 as u32).or_else(|| bar_shortcut(m.wParam.0 as u32))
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
        stage::close();
        if restart {
            if !maj::install(&exe) {
                mark("mise à jour impossible, version actuelle conservée");
            }
            let _ = std::process::Command::new(exe).arg(maj::RESUME).spawn();
        }
        // Tout est écrit et le moteur est fermé. Le nettoyage final de Windows, lui, échoue (ntdll, 0xC000000D) et
        // son rapport d'erreur retenait le processus 5 secondes : on s'arrête net.
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    Ok(())
}
