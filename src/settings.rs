//! Page de réglages, reprise d'un autre navigateur et inscription comme navigateur par défaut.
use crate::{icone, 
    config,
    lang::{self, T, t},
    panel::{self, Row},
    reprise,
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
    Icon,
    Language,
    Restore,
    Update,
    Top,
    RecentTabs,
    Default,
    Import,
    ImportPasswords,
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

pub const ENGINES: [(&str, &str); 7] = [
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

/// Lignes qui répondent à la recherche ; une faute de frappe n'est tolérée que si rien ne correspond.
pub fn rows(s: &Shared, words: &[String]) -> Vec<Row> {
    let found = list(s, &|t| store::matches(words, "", t));
    if found.is_empty() { list(s, &|t| store::nearly(words, t)) } else { found }
}

/// Choix proposés par un réglage : chercher « sombre » mène au thème.
fn choices(o: Opt) -> String {
    match o {
        Opt::Engine => ENGINES.map(|e| e.0).join(" "),
        Opt::Theme => ["auto", "dark", "light"].map(theme_name).join(" "),
        Opt::Interface => [T::Classic, T::Future].map(t).join(" "),
        _ => String::new(),
    }
}

fn list(s: &Shared, fits: &dyn Fn(&str) -> bool) -> Vec<Row> {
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
                (Opt::RecentTabs, t(T::RecentTabs), Toggle(c.recent_tabs)),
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
                (Opt::ImportPasswords, t(T::ImportPasswords), Action),
            ],
        ),
        (T::Privacy, vec![(Opt::Block, t(T::Block), Toggle(c.blocker)), (Opt::Clear, t(T::ClearData), Action)]),
        (
            T::Appearance,
            vec![
                (Opt::Interface, t(T::Interface), Text(t(if c.futur == Some(true) { T::Future } else { T::Classic }).into())),
                (Opt::Theme, t(T::Theme), Text(theme_name(&c.theme).into())),
                (Opt::Accent, t(T::Accent), Color(c.accent)),
                (Opt::Icon, t(T::IconColor), Color(c.icon.unwrap_or(icone::ORIGINAL))),
                (Opt::Language, t(T::Language), Text(language)),
                (Opt::Top, t(T::TopSites), Toggle(c.top)),
            ],
        ),
    ];
    let mut rows = vec![];
    for (title, list) in all {
        let list: Vec<_> =
            list.into_iter().filter(|o| fits(&format!("{} {} {}", t(title), o.1, choices(o.0)))).collect();
        if !list.is_empty() {
            rows.push(Row::Day(t(title).into()));
            rows.extend(list.into_iter().map(|(opt, label, value)| Row::Opt { opt, label: label.into(), value }));
        }
    }
    rows.extend(crate::touches::rows(c.futur == Some(true), fits));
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
        Opt::RecentTabs => set("recent_tabs", json!(!c.recent_tabs)),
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
        Opt::Icon => {
            // L'icône d'origine ne se propose que si on l'a quittée.
            let back = c.icon.is_some() && match crate::pick(&[T::ChooseColor, T::OriginalIcon].map(|l| t(l).to_string()), None) {
                Some(i) => i == 1,
                None => return,
            };
            if back {
                set("icon_color", Value::Null);
            } else {
                let Some(c) = color(c.icon.unwrap_or(icone::ORIGINAL)) else { return };
                set("icon_color", json!(format!("#{c:06X}")));
            }
            icone::changed();
        }
        Opt::Google => return post(Action::New(Some("https://accounts.google.com/".into()))),
        Opt::Extensions => return crate::open_path(sh(|s| s.data.join("extensions"))),
        Opt::File => return crate::open_path(sh(|s| config::file(&s.data))),
        Opt::Default => return make_default(),
        Opt::Import => return import(),
        Opt::ImportPasswords => return import_passwords(),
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

// ---------------------------------------------------------------- reprise d'un autre navigateur

fn import() {
    let list = reprise::browsers();
    let names: Vec<String> = list.iter().map(|b| b.0.clone()).collect();
    let say = |text: String| unsafe {
        MessageBoxW(Some(cur()), &HSTRING::from(text), w!("Optimium"), MB_ICONINFORMATION);
    };
    if names.is_empty() {
        return say(t(T::NoResults).into());
    }
    let Some(i) = crate::pick(&names, None) else { return };
    let found = reprise::read(&list[i].1);
    let settings = found.settings.len();
    found.settings.into_iter().for_each(|(k, v)| set(k, v));
    let (data, known) = sh(|s| (s.data.clone(), s.exts.iter().map(|e| e.id.clone()).collect::<Vec<_>>()));
    let wanted: Vec<_> = found.extensions.into_iter().filter(|e| !known.contains(&e.0)).collect();
    let extensions = reprise::take_extensions(&wanted, &data.join("extensions"));
    let (favs, history) = sh(|s| {
        let before = s.favs.len();
        for (url, title) in found.favs {
            if !s.favs.iter().any(|f| f.url == url) {
                s.favs.push(store::Fav { url, title, width: 0.0 });
            }
        }
        s.favs_changed();
        for (site, z) in found.zooms {
            s.zooms.entry(site).or_insert(z);
        }
        store::save_zooms(&s.data.join("zoom.json"), &s.zooms);
        s.show_bar = found.bar.unwrap_or(s.show_bar);
        let history = s.history.merge(found.history);
        s.refresh_top();
        (s.favs.len() - before, history)
    });
    dirty();
    crate::apply_config();
    if extensions > 0 {
        crate::reload_extensions();
    }
    everywhere(crate::layout);
    let lines = [(T::Favorites, favs), (T::History, history), (T::Extensions, extensions), (T::Settings, settings)];
    let lines: Vec<String> = lines.iter().map(|(k, n)| format!("{} : {n}", t(*k))).collect();
    say(format!("{}\n\n{}", t(T::Imported), lines.join("\n")));
}

fn import_passwords() {
    let kind = MB_OKCANCEL | MB_ICONINFORMATION;
    if unsafe { MessageBoxW(Some(cur()), &HSTRING::from(t(T::PasswordsHow)), w!("Optimium"), kind) } != IDOK {
        return;
    }
    let mut name = [0u16; 2048];
    let mut o = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: cur(),
        lpstrFilter: w!("CSV\0*.csv\0"),
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut o) }.as_bool() {
        return;
    }
    let end = name.iter().position(|c| *c == 0).unwrap_or(0);
    let file = PathBuf::from(String::from_utf16_lossy(&name[..end]));
    if reprise::plan_passwords(&sh(|s| s.data.clone()), &file) {
        // Ce redémarrage n'installe pas de mise à jour : elle attend son propre clic.
        crate::maj::forget();
        post(Action::Restart);
    } else {
        passwords_done(0, &file);
    }
}

/// Bilan, puis proposition d'effacer le fichier en clair.
pub fn passwords_done(n: usize, file: &Path) {
    let show = |text: &str, kind| unsafe { MessageBoxW(Some(cur()), &HSTRING::from(text), w!("Optimium"), kind) };
    if n == 0 {
        show(t(T::PasswordsFailed), MB_OK | MB_ICONWARNING);
        return;
    }
    let text = format!("{} {n}\n\n{}\n{}", t(T::PasswordsAdded), file.display(), t(T::DeleteFile));
    if show(&text, MB_YESNO | MB_ICONQUESTION) == IDYES {
        let _ = std::fs::remove_file(file);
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
