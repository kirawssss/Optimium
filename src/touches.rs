//! Commandes d'Optimium et leurs raccourcis : la capsule, la barre d'adresse et les réglages lisent la même liste.
use crate::{
    futur,
    lang::{T, keys, t},
    panel::{self, Row},
    state::*,
    store::{self, Suggestion},
};
use windows::{
    Win32::UI::{Input::KeyboardAndMouse::GetKeyNameTextW, WindowsAndMessaging::SetWindowTextW},
    core::w,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Update,
    Space,
    Find,
    Links,
    Tabs,
    Print,
    Side,
    Mute,
    Favorites,
    History,
    Downloads,
    Private,
    Window,
    Reopen,
    Extensions,
    Clear,
    Shortcuts,
    Settings,
    Quit,
}

pub struct Item {
    pub cmd: Cmd,
    pub glyph: &'static str,
    pub name: T,
    pub keys: String,
}

/// Commandes utiles en ce moment dans cette fenêtre.
pub fn all(a: &App, s: &Shared) -> Vec<Item> {
    let tab = a.tabs.get(a.active_index());
    let page = tab.is_some_and(|t| t.shows_page() && t.ctrl.is_some());
    let mut v = vec![];
    let mut add = |on: bool, cmd, glyph, name, keys| {
        if on {
            v.push(Item { cmd, glyph, name, keys });
        }
    };
    add(s.updated, Cmd::Update, "\u{E777}", T::Update, String::new());
    add(a.futur, Cmd::Space, "\u{F0E2}", T::AllPages, keys(false, 'T'));
    add(page, Cmd::Find, "\u{E721}", T::Find, keys(false, 'F'));
    add(page, Cmd::Links, "\u{E71B}", T::OpenLink, "F8".into());
    add(true, Cmd::Tabs, "\u{E8A7}", T::SearchTabs, keys(true, 'A'));
    add(page, Cmd::Print, "\u{E749}", T::Print, keys(false, 'P'));
    add(a.futur && page && futur::previous(a).is_some(), Cmd::Side, "\u{F57E}", T::SideBySide, keys(true, 'D'));
    let muted = tab.is_some_and(|t| t.muted);
    add(page, Cmd::Mute, if muted { "\u{E767}" } else { "\u{E74F}" }, if muted { T::Unmute } else { T::Mute }, keys(false, 'M'));
    add(true, Cmd::Favorites, "\u{E734}", T::Favorites, keys(true, 'O'));
    add(true, Cmd::History, "\u{E81C}", T::History, keys(false, 'H'));
    add(true, Cmd::Downloads, "\u{E896}", T::Downloads, keys(false, 'J'));
    add(true, Cmd::Private, "\u{E727}", T::PrivateWindow, keys(true, 'N'));
    add(true, Cmd::Window, "\u{E78B}", T::NewWindow, keys(false, 'N'));
    add(true, Cmd::Reopen, "\u{E7A7}", T::Reopen, keys(true, 'T'));
    add(true, Cmd::Extensions, "\u{EA86}", T::ExtFolder, String::new());
    add(true, Cmd::Clear, "\u{E74D}", T::ClearData, combo(true, &name(0x53)));
    add(true, Cmd::Shortcuts, "\u{E765}", T::Shortcuts, "F1".into());
    add(true, Cmd::Settings, "\u{E713}", T::Settings, keys(false, ','));
    add(true, Cmd::Quit, "\u{E7E8}", T::Quit, String::new());
    v
}

/// Exécute une commande choisie dans la barre ou la capsule, après l'avoir refermée.
pub fn run(c: Cmd) {
    post(Action::LeaveAddress);
    post(Action::Do(c));
}

pub fn act(c: Cmd) {
    post(match c {
        Cmd::Update => Action::Restart,
        Cmd::Space => Action::New(None),
        Cmd::Find => Action::Find,
        Cmd::Print => Action::Print,
        Cmd::Links => Action::Links,
        Cmd::Tabs => Action::Recent,
        Cmd::Side => return futur::side(),
        Cmd::Mute => match with(|a| a.current().filter(|t| t.shows_page()).map(|t| t.id)).flatten() {
            Some(id) => Action::Mute(id),
            None => return,
        },
        Cmd::Favorites => Action::Open(FAVORITES.into()),
        Cmd::History => Action::Open(HISTORY.into()),
        Cmd::Downloads => Action::Downloads,
        Cmd::Private => Action::Private,
        Cmd::Window => Action::NewWindow,
        Cmd::Reopen => Action::Reopen,
        Cmd::Extensions => return crate::open_path(sh(|s| s.data.join("extensions"))),
        Cmd::Clear => Action::ClearData,
        Cmd::Shortcuts => {
            post(Action::Open(SETTINGS.into()));
            Action::ShowKeys(6)
        }
        Cmd::Settings => Action::Open(SETTINGS.into()),
        Cmd::Quit => Action::Quit,
    });
}

/// Le texte saisi désigne-t-il ce nom ? Chaque mot doit commencer un des siens.
fn named(words: &[String], name: &str) -> bool {
    let name = store::fold(name);
    words.iter().all(|w| {
        name.split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(w.as_str())) || !w.is_ascii() && name.contains(w.as_str())
    })
}

/// Commandes dont le nom correspond à ce qu'on tape : « hist » propose l'historique.
pub fn matching(text: &str, a: &App, s: &Shared) -> Vec<Suggestion> {
    let w = store::words(text);
    let n: usize = w.iter().map(|w| w.chars().count()).sum();
    if n < if w.iter().any(|w| !w.is_ascii()) { 2 } else { 3 } {
        return vec![];
    }
    let list = all(a, s).into_iter().filter(|i| named(&w, t(i.name))).take(2);
    list.map(|i| Suggestion { url: i.keys, title: t(i.name).into(), cmd: Some((i.cmd, i.glyph)), ..Default::default() }).collect()
}

fn combo(shift: bool, key: &str) -> String {
    let k = keys(shift, '\0');
    k.trim_end_matches('\0').to_string() + key
}

/// Nom d'une touche étendue dans la langue du clavier, comme « Suppr ».
fn name(scan: i32) -> String {
    let mut b = [0u16; 32];
    let n = unsafe { GetKeyNameTextW(scan << 16 | 1 << 24, &mut b) }.max(0) as usize;
    let s = String::from_utf16_lossy(&b[..n]);
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_string() + &c.as_str().to_lowercase())
}

/// Aide-mémoire affiché à la fin des réglages.
pub fn rows(futur: bool, fits: &dyn Fn(&str) -> bool) -> Vec<Row> {
    let (_, maj) = t(T::Keys).split_once(' ').unwrap_or(("Ctrl", "Shift"));
    let (del, up, down) = (name(0x53), name(0x49), name(0x51));
    let mut v = vec![
        (T::Address, keys(false, 'L')),
        (T::PickSuggestion, "Tab   \u{2191} \u{2193}".into()),
        (T::RemoveSuggestion, format!("{maj}+{del}")),
        (T::OpenNewTab, "Alt+\u{21B5}".into()),
        (if futur { T::AllPages } else { T::NewTab }, keys(false, 'T')),
        (T::SearchTabs, keys(true, 'A')),
        (T::SwitchTab, format!("{}   {}", combo(false, "Tab"), combo(false, "1\u{2026}9"))),
        (T::Close, keys(false, 'W')),
        (T::Reopen, keys(true, 'T')),
        (T::MoveLeft, combo(true, &up)),
        (T::MoveRight, combo(true, &down)),
        (T::Mute, keys(false, 'M')),
        (T::OpenLink, "F8   Alt+G".into()),
        (T::CopyAddress, keys(true, 'L')),
        (T::Find, keys(false, 'F')),
        (T::Print, keys(false, 'P')),
        (T::AddFavorite, keys(false, 'D')),
        (T::Favorites, keys(true, 'O')),
        (T::ShowBar, keys(true, 'B')),
        (T::History, keys(false, 'H')),
        (T::Downloads, keys(false, 'J')),
        (T::NewWindow, keys(false, 'N')),
        (T::PrivateWindow, keys(true, 'N')),
        (T::UndoDelete, keys(false, 'Z')),
        (T::ClearData, combo(true, &del)),
        (T::Settings, keys(false, ',')),
        (T::Shortcuts, "F1".into()),
    ];
    if futur {
        v.retain(|x| x.0 != T::ShowBar);
        v.insert(5, (T::SideBySide, keys(true, 'D')));
    }
    let title = t(T::Shortcuts);
    v.retain(|x| fits(&format!("{title} {} {}", t(x.0), x.1)));
    let mut rows = vec![];
    if !v.is_empty() {
        rows.push(Row::Day(title.into()));
        rows.extend(v.into_iter().map(|(k, keys)| Row::Key { label: t(k).into(), keys }));
    }
    rows
}

/// Montre l'aide-mémoire dans les réglages ouverts.
pub fn show(tries: u8) {
    if with(|a| a.page.as_ref().is_some_and(|p| p.settings)) != Some(true) {
        // Le nouvel onglet des réglages est encore dans la file.
        if tries > 0 {
            post(Action::ShowKeys(tries - 1));
        }
        return;
    }
    // Un filtre déjà tapé dans les réglages cacherait l'aide-mémoire.
    if let Some(e) = with(|a| a.search) {
        let _ = unsafe { SetWindowTextW(e, w!("")) };
        panel::refresh(true);
    }
    with(|a| {
        let y = a.page.as_ref().and_then(|p| {
            let i = p.rows.iter().position(|r| matches!(r, Row::Day(d) if d == t(T::Shortcuts)))?;
            Some(p.top_of(i))
        });
        if let Some(y) = y {
            panel::scroll_by(a, y - a.page.as_ref().map_or(0.0, |p| p.scroll));
        }
    });
    redraw();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commandes_par_leur_nom() {
        let w = |s: &str| store::words(s);
        assert!(named(&w("hist"), "Historique"));
        assert!(named(&w("fen priv"), "Nouvelle fenêtre privée"));
        assert!(named(&w("réglages"), "Réglages"));
        assert!(!named(&w("istor"), "Historique"));
        assert!(named(&w("记录"), "历史记录"));
    }

    #[test]
    fn aide_memoire() {
        let (c, f) = (rows(false, &|_| true).len(), rows(true, &|_| true).len());
        assert_eq!((c, f), (28, 28));
        assert_eq!(rows(true, &|_| false).len(), 0);
        assert!(name(0x53).chars().count() > 1);
    }
}
