//! Page de réglages, import des favoris et inscription comme navigateur par défaut.
use crate::{
    config,
    lang::{self, T, t},
    panel::{self, Row},
    state::*,
    store,
    tabs::ensure_engine,
    web,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        System::Registry::*,
        UI::{Controls::Dialogs::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Opt {
    Interface,
    Theme,
    Accent,
    Language,
    Restore,
    Update,
    Top,
    Default,
    Import,
    Extensions,
    File,
    Engine,
    Google,
    SavePasswords,
    Fill,
    Block,
    Clear,
    Sleep,
}

pub enum Widget {
    Toggle(bool),
    Text(String),
    Color(u32),
    Action,
}

const ENGINES: [(&str, &str); 7] = [
    ("Brave Search", "https://search.brave.com/search?q=%s"),
    ("Google", "https://www.google.com/search?q=%s"),
    ("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("Bing", "https://www.bing.com/search?q=%s"),
    ("Qwant", "https://www.qwant.com/?q=%s"),
    ("Ecosia", "https://www.ecosia.org/search?q=%s"),
    ("Startpage", "https://www.startpage.com/do/search?q=%s"),
];
const MINUTES: [u32; 6] = [0, 1, 5, 15, 30, 60];

fn theme_name(v: &str) -> &'static str {
    t(match config::dark(v) {
        None => T::Auto,
        Some(true) => T::Dark,
        Some(false) => T::Light,
    })
}
fn minutes(m: f64) -> String {
    if m <= 0.0 { t(T::Never).into() } else { format!("{m} min") }
}

pub fn rows(s: &Shared, words: &[String]) -> Vec<Row> {
    use Widget::*;
    let c = &s.config;
    let engine = ENGINES.iter().find(|e| e.1 == c.search).map_or(config::host(&c.search), |e| e.0);
    let file = config::file(&s.data);
    let file = file.file_name().and_then(|f| f.to_str()).unwrap_or("settings.json");
    let language = if lang::known(&c.language) { lang::name(lang::code()) } else { t(T::Auto).into() };
    let all: [(T, Vec<(Opt, &str, Widget)>); 4] = [
        (
            T::General,
            vec![
                (Opt::Google, t(T::Google), Action),
                (Opt::Default, t(T::Default), Action),
                (Opt::Import, t(T::Import), Action),
                (Opt::Engine, t(T::Engine), Text(engine.into())),
                (Opt::Restore, t(T::Restore), Toggle(c.restore)),
                (Opt::Sleep, t(T::SleepTabs), Text(minutes(c.sleep_minutes))),
                (Opt::Update, t(T::AutoUpdate), Toggle(c.updates)),
                (Opt::Extensions, t(T::ExtFolder), Action),
                (Opt::File, file, Action),
            ],
        ),
        (
            T::Autofill,
            vec![
                (Opt::SavePasswords, t(T::SavePasswords), Toggle(c.passwords)),
                (Opt::Fill, t(T::FillForms), Toggle(c.fill)),
            ],
        ),
        (T::Privacy, vec![(Opt::Block, t(T::Block), Toggle(c.blocker)), (Opt::Clear, t(T::ClearData), Action)]),
        (
            T::Appearance,
            vec![
                (Opt::Interface, t(T::Interface), Text(t(if c.futur == Some(true) { T::Future } else { T::Classic }).into())),
                (Opt::Theme, t(T::Theme), Text(theme_name(&c.theme).into())),
                (Opt::Accent, t(T::Accent), Color(c.accent)),
                (Opt::Language, t(T::Language), Text(language)),
                (Opt::Top, t(T::TopSites), Toggle(c.top)),
            ],
        ),
    ];
    let mut rows = vec![];
    for (title, list) in all {
        let list: Vec<_> =
            list.into_iter().filter(|o| words.is_empty() || store::matches(words, t(title), o.1)).collect();
        if !list.is_empty() {
            rows.push(Row::Day(t(title).into()));
            rows.extend(list.into_iter().map(|(opt, label, value)| Row::Opt { opt, label: label.into(), value }));
        }
    }
    rows
}

/// Change un réglage sur disque et en mémoire, sans toucher aux autres lignes du fichier.
fn set(key: &str, v: Value) {
    sh(|s| {
        if config::set(&s.data, key, v) {
            s.config = config::load(&s.data);
        }
    });
}

pub fn click(opt: Opt) {
    let c = sh(|s| s.config.clone());
    match opt {
        Opt::Restore => set("restore_tabs", json!(!c.restore)),
        Opt::Update => set("auto_update", json!(!c.updates)),
        Opt::Top => set("top_sites", json!(!c.top)),
        Opt::SavePasswords => set("save_passwords", json!(!c.passwords)),
        Opt::Fill => set("autofill", json!(!c.fill)),
        Opt::Block => set("ad_blocker", json!(!c.blocker)),
        Opt::Interface => {
            let now = c.futur == Some(true);
            let Some(i) = crate::pick(&[T::Classic, T::Future].map(|x| t(x).to_string()), Some(now as usize)) else { return };
            if (i == 1) != now {
                post(Action::Mode(i == 1));
            }
            return;
        }
        Opt::Theme => {
            let list = ["auto", "light", "dark"];
            let now = match config::dark(&c.theme) {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            };
            let Some(i) = crate::pick(&list.map(|x| theme_name(x).to_string()), Some(now)) else { return };
            set("theme", json!(list[i]));
        }
        Opt::Engine => {
            let now = ENGINES.iter().position(|e| e.1 == c.search);
            let Some(i) = crate::pick(&ENGINES.map(|e| e.0.to_string()), now) else { return };
            set("search", json!(ENGINES[i].1));
        }
        Opt::Sleep => {
            let now = MINUTES.iter().position(|m| *m as f64 == c.sleep_minutes);
            let Some(i) = crate::pick(&MINUTES.map(|m| minutes(m as f64)), now) else { return };
            set("sleep_minutes", json!(MINUTES[i]));
        }
        Opt::Language => {
            let codes = lang::codes();
            let now = codes.iter().position(|x| lang::known(&c.language) && *x == lang::code()).map_or(0, |i| i + 1);
            let mut names = vec![t(T::Auto).to_string()];
            names.extend(codes.iter().map(|c| lang::name(c)));
            let Some(i) = crate::pick(&names, Some(now)) else { return };
            set("language", json!(if i == 0 { "auto" } else { codes[i - 1] }));
            lang::init(&sh(|s| s.config.language.clone()));
        }
        Opt::Accent => {
            let Some(c) = color(c.accent) else { return };
            set("accent", json!(format!("#{c:06X}")));
        }
        Opt::Google => return post(Action::New(Some("https://accounts.google.com/".into()))),
        Opt::Extensions => return crate::open_path(sh(|s| s.data.join("extensions"))),
        Opt::File => return crate::open_path(sh(|s| config::file(&s.data))),
        Opt::Default => return make_default(),
        Opt::Import => return import(),
        Opt::Clear => return clear_data(),
    }
    if opt == Opt::Block {
        crate::apply_blocker();
    }
    crate::apply_config();
}

fn color(now: u32) -> Option<u32> {
    let swap = |c: u32| (c & 255) << 16 | c & 0xFF00 | c >> 16 & 255;
    let mut custom = [0x3FC6A0, 0x4F8CFF, 0xFF7A59, 0xE5588C, 0x9B6BFF, 0xF2B632].map(|c| COLORREF(swap(c))).to_vec();
    custom.resize(16, COLORREF(0xFFFFFF));
    let mut c = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: cur(),
        rgbResult: COLORREF(swap(now)),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT | CC_ANYCOLOR,
        ..Default::default()
    };
    unsafe { ChooseColorW(&mut c) }.as_bool().then(|| swap(c.rgbResult.0))
}

// ---------------------------------------------------------------- données de navigation

pub fn clear_data() {
    let labels = [T::History, T::Cookies, T::Cache, T::SavedPasswords, T::Everything];
    let Some(i) = crate::pick(&labels.map(|l| t(l).to_string()), None) else { return };
    if i == 0 {
        return panel::clear_history();
    }
    let text = HSTRING::from(format!("{} – {}\n\n{}", t(T::ClearData), t(labels[i]), t(T::NoUndo)));
    let ok = unsafe { MessageBoxW(Some(cur()), &text, w!("Optimium"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) };
    if ok != IDOK {
        return;
    }
    let kinds = match i {
        1 => COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
        2 => COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
        3 => COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE,
        _ => COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE,
    };
    if i == 4 {
        sh(|s| {
            s.history.clear();
            s.closed.clear();
            s.zooms.clear();
            store::save_zooms(&s.data.join("zoom.json"), &s.zooms);
        });
    }
    match normal_web() {
        Some(w) => web::clear(&w, kinds),
        // Le moteur ne tourne pas encore : il fera le ménage dès qu'il sera prêt.
        None => {
            sh(|s| s.to_clear = Some(kinds));
            let tab = normal_windows().first().and_then(|h| at(*h, || with(|a| a.active)).map(|id| (*h, id)));
            if let Some((h, id)) = tab {
                at(h, || ensure_engine(id));
            }
        }
    }
}

// ---------------------------------------------------------------- import des favoris

fn browsers() -> Vec<(String, PathBuf)> {
    let (local, roaming) = (std::env::var("LOCALAPPDATA"), std::env::var("APPDATA"));
    let list = [
        ("Brave", &local, r"BraveSoftware\Brave-Browser\User Data"),
        ("Chrome", &local, r"Google\Chrome\User Data"),
        ("Edge", &local, r"Microsoft\Edge\User Data"),
        ("Vivaldi", &local, r"Vivaldi\User Data"),
        ("Opera", &roaming, r"Opera Software\Opera Stable"),
        ("Opera GX", &roaming, r"Opera Software\Opera GX Stable"),
    ];
    let mut found = vec![];
    for (name, base, dir) in list {
        let Ok(base) = base else { continue };
        let root = Path::new(base).join(dir);
        let mut dirs: Vec<PathBuf> = vec![root.clone()];
        dirs.extend(std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()));
        let mut files: Vec<PathBuf> = dirs.into_iter().map(|d| d.join("Bookmarks")).filter(|f| f.is_file()).collect();
        files.sort();
        for (i, f) in files.into_iter().enumerate() {
            found.push((if i == 0 { name.into() } else { format!("{name} {}", i + 1) }, f));
        }
    }
    found
}

/// Tous les favoris d'un fichier `Bookmarks` de Chromium, dossiers compris, dans l'ordre d'affichage.
fn bookmarks(text: &str) -> Vec<(String, String)> {
    fn walk(v: &Value, out: &mut Vec<(String, String)>) {
        if let Some(u) = v["url"].as_str().filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            let name = v["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(u);
            out.push((u.into(), name.into()));
        }
        v["children"].as_array().into_iter().flatten().for_each(|c| walk(c, out));
    }
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let mut out = vec![];
    for k in ["bookmark_bar", "other", "synced"] {
        walk(&v["roots"][k], &mut out);
    }
    out
}

fn import() {
    let list = browsers();
    let names: Vec<String> = list.iter().map(|b| b.0.clone()).collect();
    let text = if names.is_empty() {
        t(T::NoResults).to_string()
    } else {
        let Some(i) = crate::pick(&names, None) else { return };
        let found = bookmarks(&std::fs::read_to_string(&list[i].1).unwrap_or_default());
        let n = sh(|s| {
            let before = s.favs.len();
            for (url, title) in found {
                if !s.favs.iter().any(|f| f.url == url) {
                    s.favs.push(store::Fav { url, title, width: 0.0 });
                }
            }
            s.favs_changed();
            s.favs.len() - before
        });
        everywhere(crate::layout);
        format!("{} {n}", t(T::Imported))
    };
    unsafe {
        MessageBoxW(Some(cur()), &HSTRING::from(text), w!("Optimium"), MB_ICONINFORMATION);
    }
}

// ---------------------------------------------------------------- navigateur par défaut

const CAPS: &str = r"Software\Clients\StartMenuInternet\Optimium\Capabilities";
const COMMAND: &str = r"Software\Classes\OptimiumHTML\shell\open\command";

fn write(key: &str, name: &str, v: &str) {
    let v: Vec<u16> = v.encode_utf16().chain([0]).collect();
    unsafe {
        let n = (v.len() * 2) as u32;
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(v.as_ptr() as _), n,
        );
    }
}

fn command() -> String {
    format!("\"{}\" \"%1\"", std::env::current_exe().unwrap_or_default().display())
}

fn register() {
    let icon = format!("{},0", std::env::current_exe().unwrap_or_default().display());
    write(r"Software\Classes\OptimiumHTML", "", "Optimium");
    write(r"Software\Classes\OptimiumHTML\DefaultIcon", "", &icon);
    write(COMMAND, "", &command());
    write(r"Software\Clients\StartMenuInternet\Optimium", "", "Optimium");
    write(CAPS, "ApplicationName", "Optimium");
    write(CAPS, "ApplicationDescription", "Optimium");
    write(CAPS, "ApplicationIcon", &icon);
    for k in ["http", "https"] {
        write(&format!(r"{CAPS}\URLAssociations"), k, "OptimiumHTML");
    }
    for k in [".htm", ".html", ".pdf", ".svg"] {
        write(&format!(r"{CAPS}\FileAssociations"), k, "OptimiumHTML");
    }
    write(r"Software\RegisteredApplications", "Optimium", CAPS);
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Si l'exécutable a changé de dossier, les liens ouverts par Windows doivent suivre.
pub fn keep_registered() {
    let (mut b, mut n) = ([0u16; 1024], 2048u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, &HSTRING::from(COMMAND), PCWSTR::null(), RRF_RT_REG_SZ, None,
            Some(b.as_mut_ptr() as _), Some(&mut n),
        )
    };
    let old = String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1).min(1024)]);
    if r.is_ok() && old != command() {
        register();
    }
}

/// Windows laisse le dernier mot à l'utilisateur : on ouvre la page où choisir Optimium.
fn make_default() {
    register();
    unsafe {
        let page = w!("ms-settings:defaultapps?registeredAppUser=Optimium");
        ShellExecuteW(Some(cur()), w!("open"), page, None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favoris_chromium() {
        let j = r#"{"roots":{"bookmark_bar":{"children":[{"name":"A","url":"https://a.fr/"},
            {"name":"Dossier","children":[{"name":"","url":"http://b.fr/"},{"name":"x","url":"javascript:alert(1)"}]}]},
            "other":{"children":[{"name":"C","url":"https://c.fr/"}]},"trash":{"children":[{"url":"https://non.fr"}]}}}"#;
        let u: Vec<_> = bookmarks(j).into_iter().collect();
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(u, [p("https://a.fr/", "A"), p("http://b.fr/", "http://b.fr/"), p("https://c.fr/", "C")]);
        assert!(bookmarks("cassé").is_empty());
    }
}
