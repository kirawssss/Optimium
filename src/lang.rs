//! Textes de l'interface, dans la langue de Windows ; l'anglais sert quand une langue manque.
//! `res/languages.txt` contient un bloc par langue, avec les textes dans l'ordre de `T`.
use std::sync::atomic::{AtomicPtr, Ordering};
use windows::{
    Win32::Globalization::{
        GetLocaleInfoEx, GetUserPreferredUILanguages, LOCALE_SNATIVEDISPLAYNAME, LOCALE_SNATIVELANGUAGENAME,
        MUI_LANGUAGE_NAME,
    },
    core::{HSTRING, PWSTR},
};

const ALL: &str = include_str!("../res/languages.txt");

#[derive(Clone, Copy, PartialEq)]
pub enum T {
    NewTab,
    NewWindow,
    Reopen,
    History,
    Favorites,
    ShowBar,
    HideBar,
    ExtFolder,
    Settings,
    Quit,
    Update,
    OpenNewTab,
    MoveLeft,
    MoveRight,
    Remove,
    ToWindow,
    Close,
    EngineFailed,
    Address,
    Filter,
    ClearHistory,
    NoResults,
    HistoryEmpty,
    FavoritesEmpty,
    ClearAsk,
    ClearNote,
    Today,
    Yesterday,
    NoSite,
    Blocked,
    BlockerOff,
    Rules,
    Keys,
    PrivateWindow,
    Private,
    PrivateNote,
    Downloads,
    Find,
    Print,
    Mute,
    Unmute,
    Pin,
    Unpin,
    SwitchTab,
    ResetPermissions,
    SiteData,
    Appearance,
    Theme,
    Auto,
    Light,
    Dark,
    Accent,
    Language,
    General,
    Restore,
    AutoUpdate,
    Default,
    Engine,
    Autofill,
    SavePasswords,
    FillForms,
    Privacy,
    Block,
    ClearData,
    Cookies,
    Cache,
    SavedPasswords,
    Everything,
    SleepTabs,
    Never,
    Import,
    Google,
    NoUndo,
    TopSites,
    Imported,
    Interface,
    Classic,
    Future,
    Choose,
    ClassicNote,
    FutureNote,
    ChooseNote,
    SideBySide,
    AllPages,
    ReleaseBack,
    CapsuleHint,
    Install,
    Later,
    ImportPasswords,
    Extensions,
    PasswordsHow,
    PasswordsAdded,
    DeleteFile,
    PasswordsFailed,
    Shortcuts,
    AddFavorite,
    PickSuggestion,
    RemoveSuggestion,
    RecentTabs,
    OpenLink,
    SearchTabs,
    CopyAddress,
    UndoDelete,
    IconColor,
    ChooseColor,
    OriginalIcon,
}

type Table = (&'static str, Vec<&'static str>);
/// Une langue remplacée reste en mémoire : ses textes peuvent encore être affichés.
static CURRENT: AtomicPtr<Table> = AtomicPtr::new(std::ptr::null_mut());

fn current() -> &'static Table {
    let p = CURRENT.load(Ordering::Acquire);
    if p.is_null() {
        use_table(load("en"));
        return current();
    }
    unsafe { &*p }
}

fn use_table(t: Table) {
    CURRENT.store(Box::leak(Box::new(t)), Ordering::Release);
}

pub fn t(k: T) -> &'static str {
    current().1[k as usize]
}

/// Code de la langue affichée, pour les dates et le choix des polices.
pub fn code() -> &'static str {
    current().0
}

/// « Ctrl+Maj+T » dans la langue affichée.
pub fn keys(shift: bool, key: char) -> String {
    let (ctrl, maj) = t(T::Keys).split_once(' ').unwrap_or(("Ctrl", "Shift"));
    if shift { format!("{ctrl}+{maj}+{key}") } else { format!("{ctrl}+{key}") }
}

fn tables() -> impl Iterator<Item = Table> {
    ALL.split("\n[").filter_map(|b| {
        let (code, rest) = b.trim_start_matches('[').split_once(']')?;
        Some((code, rest.lines().map(str::trim).filter(|l| !l.is_empty()).collect()))
    })
}

fn load(code: &str) -> Table {
    let mut all = tables();
    let first = all.next().unwrap_or_default();
    if first.0 == code { first } else { all.find(|t| t.0 == code).unwrap_or(first) }
}

/// Langue disponible la plus proche d'un code Windows comme `fr-CA` ou `zh-TW`.
fn closest(wanted: &str) -> Option<&'static str> {
    let w = wanted.to_lowercase();
    let mut parts = w.split(['-', '_']);
    let base = parts.next()?;
    let has = |x: &[&str]| w.split(['-', '_']).skip(1).any(|p| x.contains(&p));
    let code = match base {
        "zh" if has(&["hant", "tw", "hk", "mo"]) && !has(&["hans"]) => "zh-hant",
        "zh" => "zh-hans",
        "pt" if has(&["pt", "ao", "mz"]) => "pt-pt",
        "pt" => "pt-br",
        "no" | "nn" => "nb",
        "iw" => "he",
        b => b,
    };
    tables().map(|t| t.0).find(|c| c.eq_ignore_ascii_case(code))
}

fn windows_languages() -> Vec<String> {
    let (mut n, mut len, mut b) = (0, 512u32, [0u16; 512]);
    let ok = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut n, Some(PWSTR(b.as_mut_ptr())), &mut len) };
    if ok.is_err() {
        return vec![];
    }
    b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn known(choice: &str) -> bool {
    closest(choice).is_some()
}
pub fn codes() -> Vec<&'static str> {
    tables().map(|t| t.0).collect()
}
/// Nom d'une langue dans cette langue : « Deutsch », « 日本語 ».
pub fn name(code: &str) -> String {
    let mut b = [0u16; 128];
    let kind = if code.contains('-') { LOCALE_SNATIVEDISPLAYNAME } else { LOCALE_SNATIVELANGUAGENAME };
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(code), kind, Some(&mut b)) };
    let s = String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]);
    let mut c = s.chars();
    c.next().map_or(code.into(), |f| f.to_uppercase().chain(c).collect())
}

/// `choice` est le réglage `language` : un code, ou `auto` pour suivre Windows.
pub fn init(choice: &str) {
    let code = closest(choice).or_else(|| windows_languages().iter().find_map(|l| closest(l))).unwrap_or("en");
    if CURRENT.load(Ordering::Acquire).is_null() || current().0 != code {
        use_table(load(code));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn langues_completes() {
        let n = T::OriginalIcon as usize + 1;
        let all: Vec<Table> = tables().collect();
        assert_eq!(all.len(), 31);
        assert_eq!(all[0].0, "en");
        for (code, lines) in &all {
            assert_eq!(lines.len(), n, "{code}");
            assert_eq!(lines[T::Keys as usize].split(' ').count(), 2, "{code}");
            assert!(lines[T::Quit as usize].contains("Optimium"), "{code}");
            assert!(lines[T::ClearAsk as usize].contains("Optimium"), "{code}");
            assert!(lines[T::Rules as usize].ends_with(':'), "{code}");
        }
    }

    #[test]
    fn choix_de_la_langue() {
        for (w, c) in [
            ("fr-CA", "fr"), ("en-GB", "en"), ("zh-TW", "zh-Hant"), ("zh-CN", "zh-Hans"), ("zh-Hant-HK", "zh-Hant"),
            ("pt-BR", "pt-BR"), ("pt-PT", "pt-PT"), ("nn-NO", "nb"), ("DE", "de"),
        ] {
            assert_eq!(closest(w), Some(c), "{w}");
        }
        assert_eq!((closest("auto"), closest(""), closest("xx-YY")), (None, None, None));
    }
}
