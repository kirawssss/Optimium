//! Onglets : ouverture, fermeture, veille, déplacement entre fenêtres et session.
use crate::{config, futur, layout, panel, show_address, show_tab, state::*, store, ui::*, web};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub fn new_tab(after_active: bool) -> u32 {
    let id = sh(|s| {
        s.next_id += 1;
        s.next_id
    });
    with(|a| {
        let at = if after_active && !a.tabs.is_empty() {
            let from = a.tabs.iter().position(|t| t.id == a.last_opened).unwrap_or(a.active_index());
            a.last_opened = id;
            (from + 1).max(a.pins())
        } else {
            a.tabs.len()
        };
        a.tabs.insert(at, Tab::new(id));
    });
    id
}

pub fn activate(id: u32) {
    if let Some(h) = with(|a| a.popup).filter(|h| !h.is_invalid()) {
        post(Action::PopupClose(h.0 as isize));
    }
    panel::hide();
    let Some((old, new, page, load)) = with(|a| {
        let prev = a.active;
        let old = if prev == id { None } else { a.tab(prev) };
        let old = old.and_then(|t| {
            t.last_used = Instant::now();
            t.seen = Some(t.last_used);
            t.ctrl.clone()
        });
        a.active = id;
        a.last_opened = 0;
        let t = a.current()?;
        t.last_used = Instant::now();
        t.seen = Some(t.last_used);
        t.sleeping = false;
        // Onglet restauré : sa page n'est chargée qu'au moment où on le regarde.
        let load = t.shows_page() && t.ctrl.is_none() && !t.creating && t.pending.is_none() && t.opener.is_none();
        if load {
            t.pending = Some(t.url.clone());
            t.loading = true;
        }
        Some((old, t.ctrl.clone(), t.shows_page(), load))
    })
    .flatten() else {
        return;
    };
    // Le plein écran n'a de sens que pour une page web : les pages natives y seraient vides.
    if !page && with(|a| a.fullscreen.is_some()) == Some(true) {
        crate::set_fullscreen(false);
    }
    unsafe {
        // Le filtre d'une page native ne doit pas cacher les lignes de la suivante.
        if let Some(e) = with(|a| a.search) {
            let _ = SetWindowTextW(e, windows::core::w!(""));
        }
        panel::refresh(false);
        if futur::on() {
            // La page quittée reste vivante le temps du mouvement : c'est la scène qui la figera.
            futur::activated(new.clone(), page);
        } else {
            layout();
            if let Some(c) = &new {
                // Rendre visible réveille aussi un onglet en veille.
                let _ = c.SetIsVisible(page);
                web::memory(c, false);
            }
            if let Some(c) = old {
                let _ = c.SetIsVisible(false);
            }
        }
        show_address();
        if page {
            if let Some(c) = new {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        } else {
            focus_field();
        }
    }
    if load {
        ensure_engine(id);
    }
    crate::hint(id);
    crate::set_caption();
    dirty();
}

/// Place le curseur dans la recherche d'une page native, sinon dans la barre d'adresse.
pub fn focus_field() {
    let e = with(|a| if a.page.is_some() { a.search } else { a.edit });
    focus(e.unwrap_or_default());
}
pub fn focus(e: HWND) {
    unsafe {
        if !e.is_invalid() && GetForegroundWindow() == cur() {
            let _ = SetFocus(Some(e));
            SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
}

pub fn close_tab(id: u32) {
    let Some((ctrl, next, empty, url, page)) = with(|a| {
        let i = a.tabs.iter().position(|t| t.id == id)?;
        let t = a.tabs.remove(i);
        if let Some((_, d)) = t.opener {
            unsafe {
                let _ = d.Complete();
            }
        }
        let next = (a.active == id).then(|| a.tabs.get(i).or(a.tabs.last()).map(|t| t.id)).flatten();
        let page = !t.url.is_empty();
        let url = if is_native(&t.url) || a.private { String::new() } else { t.url };
        Some((t.ctrl, next, a.tabs.is_empty(), url, page))
    })
    .flatten() else {
        return;
    };
    if !url.is_empty() {
        sh(|s| s.closed.push(url));
    }
    let space = futur::in_space();
    let mark = futur::mark();
    if let Some(n) = next {
        activate(n);
    }
    if space && !empty {
        futur::open_space();
        futur::mark_again(mark);
    }
    unsafe {
        if let Some(c) = ctrl {
            let _ = c.Close();
        }
        if empty && page && futur::on() {
            // Sans page, le mode futur garde sa fenêtre et montre l'accueil.
            activate(new_tab(false));
        } else if empty {
            let _ = PostMessageW(Some(cur()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    dirty();
    layout();
}

/// Crée le moteur web de l'onglet s'il n'existe pas encore.
pub fn ensure_engine(id: u32) {
    let Some(env) = sh(|s| s.env.clone()) else { return };
    let start = with(|a| {
        let t = a.tab(id)?;
        if t.creating || t.ctrl.is_some() {
            return None;
        }
        t.creating = true;
        Some((a.private, a.futur))
    });
    if let Some((private, futur)) = start.flatten() {
        web::create(&env, id, private, futur);
    }
}

pub fn go(id: u32, url: String) {
    if is_native(&url) {
        if with(|a| a.tab(id).is_some_and(|t| t.shows_page())) == Some(true) {
            return post(Action::New(Some(url)));
        }
        with(|a| a.tab(id).map(|t| t.url = url));
        return activate(id);
    }
    let icon = sh(|s| s.icons.get(config::host(&url)).cloned());
    let web = with(|a| {
        let t = a.tab(id)?;
        t.url = url.clone();
        t.title.clear();
        t.icon = icon;
        t.loading = true;
        let w = t.web();
        if w.is_none() {
            t.pending = Some(url.clone());
        }
        w
    })
    .flatten();
    match web {
        Some(w) => {
            if !web::navigate(&w, &url) {
                post(Action::Done(id, false));
            }
        }
        None => ensure_engine(id),
    }
    if with(|a| a.active == id) == Some(true) {
        activate(id);
    }
}

/// Inscrit la page de l'onglet dans l'historique ; une même page n'y compte qu'une visite.
pub fn record(id: u32, with_title: bool) {
    let v = with(|a| {
        if a.private {
            return None;
        }
        let t = a.tab(id).filter(|t| t.good && !t.loading && t.shows_page())?;
        let new = t.recorded != t.url;
        t.recorded = t.url.clone();
        Some((t.url.clone(), if with_title { t.title.clone() } else { String::new() }, new))
    });
    if let Some(Some((url, title, new))) = v {
        sh(|s| s.history.visit(&url, &title, new));
    }
}

/// Ctrl+Tab en cours : l'ordre reste figé tant que Ctrl est tenu.
pub struct Hold {
    from: u32,
    list: Vec<store::Suggestion>,
    at: usize,
    start: Instant,
    shown: bool,
}
pub const TIMER_HOLD: usize = 74;

/// Un appui bref revient à la dernière page vue ; Ctrl tenu, chaque Tab avance d'une page.
pub fn turn(d: i32) {
    if !sh(|s| s.config.recent_tabs) {
        return post(Action::Step(d));
    }
    let fresh = with(|a| a.hold.is_none()) == Some(true);
    if fresh {
        let Some((from, mut list)) = with(|a| {
            let g = |t: &Tab| store::Suggestion { url: t.url.clone(), title: t.label().into(), tab: Some(t.id), ..Default::default() };
            let mut l: Vec<&Tab> = a.tabs.iter().filter(|t| t.id != a.active && !t.url.is_empty()).collect();
            l.sort_by(|x, y| y.seen.cmp(&x.seen));
            (a.active, a.tabs.iter().filter(|t| t.id == a.active).chain(l).map(g).collect::<Vec<_>>())
        }) else {
            return;
        };
        if list.len() < 2 {
            return;
        }
        // La liste montre neuf pages ; au-delà, la recherche d'onglets est plus rapide.
        list.truncate(9);
        with(|a| a.hold = Some(Hold { from, list, at: 0, start: Instant::now(), shown: false }));
        unsafe {
            SetTimer(Some(cur()), TIMER_HOLD, 15, None);
        }
    }
    let shown = with(|a| {
        let h = a.hold.as_mut()?;
        h.at = (h.at as i32 + d).rem_euclid(h.list.len() as i32) as usize;
        let (at, shown) = (h.at, h.shown);
        if shown {
            a.picked = Some(at);
        }
        Some(shown)
    });
    if shown == Some(Some(true)) {
        panel::show();
    }
}

/// Surveille Ctrl pendant un parcours ; la liste n'apparaît que si on prend son temps.
pub fn hold_tick() {
    let held = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 };
    if held {
        let show = with(|a| {
            let full = a.fullscreen.is_some();
            let h = a.hold.as_mut().filter(|h| !h.shown && !full && h.start.elapsed() > Duration::from_millis(160))?;
            h.shown = true;
            (a.sugg, a.picked, a.completion, a.tabs_only) = (h.list.clone(), Some(h.at), None, false);
            a.typed = crate::text_of(a.edit);
            Some(())
        });
        if show.flatten().is_some() {
            futur::raise();
            panel::show();
        }
        return;
    }
    unsafe {
        let _ = KillTimer(Some(cur()), TIMER_HOLD);
    }
    let Some(Some(h)) = with(|a| a.hold.take().filter(|h| h.from == a.active)) else { return };
    if h.shown {
        post(Action::SuggestHide);
        if futur::on() {
            futur::close_field();
        }
    }
    if let Some(id) = h.list[h.at].tab.filter(|id| *id != h.from) {
        // Partir d'un onglet vide ne le laisse pas derrière soi.
        show_tab(id);
    }
}

/// Décale l'onglet actif, sans mélanger les onglets épinglés aux autres.
pub fn shift_tab(d: i32) {
    with(|a| {
        let (i, n) = (a.active_index(), a.tabs.len() as i32);
        let to = i as i32 + d;
        if (0..n).contains(&to) && a.tabs[i].pinned == a.tabs[to as usize].pinned {
            a.tabs.swap(i, to as usize);
        }
    });
    dirty();
    layout();
}

pub fn toggle_pin(id: u32) {
    with(|a| {
        let Some(i) = a.tabs.iter().position(|t| t.id == id) else { return };
        let mut t = a.tabs.remove(i);
        t.pinned = !t.pinned;
        let at = a.pins();
        a.tabs.insert(at, t);
    });
    dirty();
    redraw();
}

pub fn sleep_idle() {
    let (after, never) = sh(|s| (s.config.sleep_minutes, s.config.never_sleep.clone()));
    if after <= 0.0 {
        return;
    }
    let after = Duration::from_secs_f64((after * 60.0).clamp(1.0, 1e7));
    everywhere(|| {
        let list: Option<Vec<_>> = with(|a| {
            let active = a.active;
            a.tabs
                .iter()
                .filter(|t| t.id != active && !futur::held(a.fut.as_deref(), t.id) && !t.sleeping && !t.loading && t.last_used.elapsed() >= after)
                .filter(|t| !never.iter().any(|n| config::host_matches(&t.url, n)))
                .filter_map(|t| Some((t.id, t.ctrl.clone()?)))
                .collect()
        });
        for (id, c) in list.unwrap_or_default() {
            web::suspend(&c, id);
        }
    });
}

// ---------------------------------------------------------------- glisser un onglet

/// Suit la souris : réordonne dans la barre, ou sort l'onglet quand on s'en éloigne.
pub fn drag(x: i32, y: i32) {
    let out = with(|a| {
        let l = a.layout();
        let (fx, fy) = (x as f32 / a.scale, y as f32 / a.scale);
        let (n, tolerance) = (a.tabs.len(), (6.0 * a.scale) as i32);
        let d = a.drag.as_mut()?;
        d.moving |= (x - d.start.0).abs() > tolerance || (y - d.start.1).abs() > tolerance;
        if !d.moving {
            return None;
        }
        d.x = fx;
        let (id, grab) = (d.id, d.grab);
        if n == 1 || !(-24.0..TABS_H + 24.0).contains(&fy) || fx < -24.0 || fx > l.w + 24.0 {
            a.drag = None;
            return Some((id, grab, n == 1));
        }
        let from = a.tabs.iter().position(|t| t.id == id)?;
        let pins = a.pins();
        // Les onglets épinglés restent entre eux, les autres aussi.
        let (lo, hi) = if a.tabs[from].pinned { (0, pins - 1) } else { (pins, n - 1) };
        let to = l.index_at(fx - grab, a.tabs[from].pinned).clamp(lo, hi);
        if from != to {
            let t = a.tabs.remove(from);
            a.tabs.insert(to, t);
        }
        None
    });
    redraw();
    if let Some(Some((id, grab, alone))) = out {
        unsafe {
            let _ = ReleaseCapture();
        }
        if alone { begin_move(cur()) } else { post(Action::Detach(id, grab)) }
    }
}

/// Confie le déplacement à Windows : ancrages sur les bords et changement d'écran compris.
fn begin_move(h: HWND) {
    unsafe {
        if GetKeyState(VK_LBUTTON.0 as i32) >= 0 {
            return;
        }
        at(h, || with(|a| a.tab_move = true));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(h);
        let l = LPARAM((p.y as isize & 0xFFFF) << 16 | p.x as isize & 0xFFFF);
        let _ = PostMessageW(Some(h), WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), l);
    }
}

pub fn detach(id: u32, grab: f32) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let wp = placement(cur());
        let (r, s) = (wp.rcNormalPosition, with(|a| a.scale).unwrap_or(1.0));
        let (x, y) = (p.x - ((16.0 + grab) * s) as i32, p.y - (22.0 * s) as i32);
        let place = [x, y, x + r.right - r.left, y + r.bottom - r.top];
        let private = with(|a| a.private).unwrap_or(false);
        let Some(h) = crate::create_window(Some(place), private, futur::on()) else { return };
        attach(id, h, 0);
        let _ = ShowWindow(h, SW_SHOW);
        begin_move(h);
    }
}

/// Change un onglet de fenêtre. Le moteur web suit : la page n'est ni rechargée ni interrompue.
pub fn attach(id: u32, to: HWND, index: usize) {
    let Some(from) = window_of(id).filter(|f| *f != to) else { return };
    // Une page privée ne rejoint jamais une fenêtre normale, ni l'inverse.
    // Une page du mode futur ne peut pas non plus vivre dans une fenêtre classique.
    let private = |h| at(h, || with(|a| (a.private, a.futur)));
    if private(from) != private(to) {
        return;
    }
    let moved = at(from, || {
        with(|a| {
            let i = a.tabs.iter().position(|t| t.id == id)?;
            let t = a.tabs.remove(i);
            let next = (a.active == id).then(|| a.tabs.get(i).or(a.tabs.last()).map(|t| t.id)).flatten();
            Some((t, next, a.tabs.is_empty()))
        })
        .flatten()
    });
    let Some((mut tab, next, empty)) = moved else { return };
    tab.pinned = false;
    unsafe {
        if let Some(c) = &tab.ctrl {
            let _ = c.SetIsVisible(false);
            let _ = c.SetParentWindow(to);
        }
        at(to, || {
            with(|a| {
                a.drop_at = None;
                let i = index.clamp(a.pins(), a.tabs.len());
                a.tabs.insert(i, tab);
            });
            activate(id);
        });
        if empty {
            let _ = DestroyWindow(from);
            let _ = SetForegroundWindow(to);
        } else {
            at(from, || {
                if let Some(n) = next {
                    activate(n);
                }
                layout();
            });
        }
    }
}

/// Barre d'onglets d'une autre fenêtre sous le point donné, et position d'insertion.
fn strip_at(p: POINT, except: HWND) -> Option<(HWND, usize)> {
    let private = with(|a| a.private);
    windows().into_iter().filter(|h| *h != except && at(*h, || with(|a| a.private)) == private).find_map(|h| unsafe {
        if IsIconic(h).as_bool() {
            return None;
        }
        let mut p = p;
        let _ = ScreenToClient(h, &mut p);
        at(h, || {
            with(|a| {
                let l = a.layout();
                let (x, y) = (p.x as f32 / a.scale, p.y as f32 / a.scale);
                let on = a.fullscreen.is_none() && !a.futur && (0.0..l.w).contains(&x) && (-6.0..TABS_H + 6.0).contains(&y);
                on.then(|| (h, l.index_at(x, false).min(a.tabs.len())))
            })
            .flatten()
        })
    })
}

/// Pendant le déplacement d'une fenêtre par son onglet : montre où il tomberait.
pub fn preview_drop() {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    let me = cur();
    let target = strip_at(p, me);
    for h in windows().into_iter().filter(|h| *h != me) {
        let drop = target.filter(|t| t.0 == h).map(|t| t.1);
        at(h, || {
            if with(|a| std::mem::replace(&mut a.drop_at, drop) != drop) == Some(true) {
                redraw();
            }
        });
    }
}

pub fn finish_move() {
    dirty();
    if with(|a| std::mem::take(&mut a.tab_move)) != Some(true) {
        return;
    }
    let target = windows().into_iter().find_map(|h| Some((h, at(h, || with(|a| a.drop_at.take())).flatten()?)));
    if let (Some((h, i)), Some(Some(id))) = (target, with(|a| a.tabs.first().map(|t| t.id))) {
        post(Action::Attach(id, h.0 as isize, i));
    }
}

// ---------------------------------------------------------------- session

pub fn placement(h: HWND) -> WINDOWPLACEMENT {
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        let _ = GetWindowPlacement(h, &mut wp);
    }
    wp
}

pub fn save_session() {
    let mut wins = vec![];
    // S'il ne reste que des fenêtres privées, la session normale est déjà enregistrée : on n'y touche plus.
    let normal = normal_windows();
    if normal.is_empty() {
        return sh(|s| s.dirty = false);
    }
    for h in normal {
        match window_state(h) {
            Some(w) => wins.push(w),
            // Fenêtre occupée : on réessaiera au prochain passage plutôt que de l'oublier.
            None => return,
        }
    }
    sh(|s| s.dirty = !store::save_session(&s.data.join("session.json"), &wins, s.show_bar));
}

pub fn window_state(h: HWND) -> Option<store::WinState> {
    let wp = placement(h);
    at(h, || {
            with(|a| {
                // En plein écran, c'est la place d'avant qu'il faut retenir.
                let wp = a.fullscreen.unwrap_or(wp);
                let r = wp.rcNormalPosition;
                let keep: Vec<&Tab> = a.tabs.iter().filter(|t| !t.url.is_empty() && t.url != "about:blank").collect();
                store::WinState {
                    active: keep.iter().position(|t| t.id == a.active).unwrap_or(keep.len().saturating_sub(1)),
                    tabs: keep.iter().map(|t| (t.url.clone(), t.title.clone())).collect(),
                    pins: keep.iter().take_while(|t| t.pinned).count(),
                    place: [r.left, r.top, r.right, r.bottom],
                    maximized: wp.showCmd == SW_SHOWMAXIMIZED.0 as u32 || wp.flags.contains(WPF_RESTORETOMAXIMIZED),
                }
            })
    })
}

/// Une place n'est reprise que si un écran la montre encore.
pub fn on_screen(p: [i32; 4]) -> bool {
    let r = RECT { left: p[0], top: p[1], right: p[2], bottom: p[1] + 40 };
    p[2] - p[0] >= 200 && p[3] - p[1] >= 150 && unsafe { !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() }
}

pub fn fill(w: &store::WinState) {
    for (i, (url, title)) in w.tabs.iter().enumerate() {
        let id = new_tab(false);
        let icon = sh(|s| s.icons.get(config::host(url)).cloned());
        with(|a| {
            if let Some(t) = a.tab(id) {
                t.url = url.clone();
                t.title = title.clone();
                t.icon = icon;
                t.sleeping = t.shows_page();
                t.pinned = i < w.pins;
            }
        });
    }
    if let Some(Some(id)) = with(|a| a.tabs.get(w.active).or(a.tabs.last()).map(|t| t.id)) {
        activate(id);
    }
}
