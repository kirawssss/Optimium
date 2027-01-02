//! Réglages lus dans `data/settings.json`, et interprétation de la barre d'adresse.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub theme: String,
    pub accent: u32,
    /// Couleur de l'aile de l'icône ; rien pour celle d'origine.
    pub icon: Option<u32>,
    pub search: String,
    pub sleep_minutes: f64,
    pub never_sleep: Vec<String>,
    pub blocker: bool,
    /// Retrouver les onglets de la dernière fois au lancement.
    pub restore: bool,
    pub updates: bool,
    pub language: String,
    pub passwords: bool,
    pub fill: bool,
    /// Sites fréquents sur les nouveaux onglets.
    pub top: bool,
    /// Ctrl+Tab suit l'ordre des dernières visites plutôt que celui des onglets.
    pub recent_tabs: bool,
    /// Sites que l'utilisateur a retirés des sites fréquents.
    pub hidden: Vec<String>,
    /// Interface choisie ; rien tant que la question n'a pas été posée.
    pub futur: Option<bool>,
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("OPTIMIUM_DONNEES") {
        return d.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    // Les premières versions rangeaient tout dans `donnees`.
    let old = dir.join("donnees");
    if old.is_dir() { old } else { dir.join("data") }
}

pub fn file(dir: &Path) -> PathBuf {
    let old = dir.join("reglages.json");
    if old.is_file() { old } else { dir.join("settings.json") }
}

/// Thème choisi, ou rien pour suivre Windows.
pub fn dark(theme: &str) -> Option<bool> {
    match theme {
        "dark" | "sombre" => Some(true),
        "light" | "clair" => Some(false),
        _ => None,
    }
}

const OLD_NAMES: [(&str, &str); 6] = [
    ("search", "recherche"),
    ("ad_blocker", "bloqueur"),
    ("restore_tabs", "restaurer_onglets"),
    ("auto_update", "mises_a_jour"),
    ("sleep_minutes", "veille_minutes"),
    ("never_sleep", "jamais_en_veille"),
];

/// Modifie un réglage en gardant le reste du fichier. Un fichier illisible n'est jamais écrasé.
pub fn set(dir: &Path, key: &str, v: Value) -> bool {
    let path = file(dir);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| "{}".into());
    let Ok(Value::Object(mut all)) = serde_json::from_str(text.trim_start_matches('\u{feff}')) else { return false };
    if let Some(old) = OLD_NAMES.iter().find(|n| n.0 == key) {
        all.remove(old.1);
    }
    all.insert(key.into(), v);
    let text = serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default();
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_ok()
}

pub fn load(dir: &Path) -> Config {
    let file = file(dir);
    let text = std::fs::read_to_string(&file).ok();
    if text.is_none() {
        let d = json!({
            "theme": "auto",
            "accent": "#3FC6A0",
            "language": "auto",
            "search": "https://search.brave.com/search?q=%s",
            "ad_blocker": true,
            "restore_tabs": true,
            "auto_update": true,
            "save_passwords": true,
            "autofill": true,
            "top_sites": true,
            "recent_tabs": true,
            "sleep_minutes": 5,
            "never_sleep": ["web.whatsapp.com", "discord.com"]
        });
        let _ = std::fs::write(&file, serde_json::to_string_pretty(&d).unwrap_or_default());
    }
    parse(text.as_deref().unwrap_or("{}"))
}

fn parse(text: &str) -> Config {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    // Chaque réglage est aussi reconnu sous son ancien nom français.
    let get = |k: &str, old: &str| if v[k].is_null() { &v[old] } else { &v[k] };
    let s = |k: &str, d: &str| v[k].as_str().unwrap_or(d).to_string();
    let search = get("search", "recherche").as_str().unwrap_or("").to_string();
    Config {
        passwords: v["save_passwords"].as_bool().unwrap_or(true),
        fill: v["autofill"].as_bool().unwrap_or(true),
        top: v["top_sites"].as_bool().unwrap_or(true),
        recent_tabs: v["recent_tabs"].as_bool().unwrap_or(true),
        hidden: v["hidden_sites"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        futur: match v["interface"].as_str() {
            Some("future" | "futur") => Some(true),
            Some("classic" | "classique") => Some(false),
            _ => None,
        },
        language: s("language", "auto"),
        theme: s("theme", "auto"),
        accent: u32::from_str_radix(s("accent", "").trim_start_matches('#'), 16).unwrap_or(0x3FC6A0) & 0xFFFFFF,
        icon: v["icon_color"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).map(|c| c & 0xFFFFFF),
        search: if search.contains("%s") { search } else { "https://search.brave.com/search?q=%s".into() },
        sleep_minutes: get("sleep_minutes", "veille_minutes").as_f64().unwrap_or(5.0),
        restore: get("restore_tabs", "restaurer_onglets").as_bool().unwrap_or(true),
        updates: get("auto_update", "mises_a_jour").as_bool().unwrap_or(true),
        blocker: get("ad_blocker", "bloqueur").as_bool().unwrap_or(true),
        never_sleep: get("never_sleep", "jamais_en_veille")
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect())
            .unwrap_or_default(),
    }
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |x| x.1);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let h = auth.rsplit('@').next().unwrap_or("");
    if h.starts_with('[') { h } else { h.split(':').next().unwrap_or("") }
}

/// `site` lui-même ou un de ses sous-domaines.
pub fn host_matches(url: &str, site: &str) -> bool {
    let h = host(url).to_lowercase();
    h == site || h.strip_suffix(site).is_some_and(|p| p.ends_with('.'))
}

/// « !yt chats » cherche directement sur un site ; un raccourci inconnu part au moteur de recherche.
const BANGS: [(&str, &str); 10] = [
    ("!g", "https://www.google.com/search?q=%s"),
    ("!gi", "https://www.google.com/search?udm=2&q=%s"),
    ("!m", "https://www.google.com/maps/search/%s"),
    ("!b", "https://www.bing.com/search?q=%s"),
    ("!br", "https://search.brave.com/search?q=%s"),
    ("!ddg", "https://duckduckgo.com/?q=%s"),
    ("!yt", "https://www.youtube.com/results?search_query=%s"),
    ("!gh", "https://github.com/search?q=%s"),
    ("!r", "https://www.reddit.com/search/?q=%s"),
    ("!w", "https://%l.wikipedia.org/w/index.php?search=%s"),
];

/// « yt » puis Tab commence une recherche sur ce site. Une seule lettre reste un début de mot.
pub fn site_key(text: &str) -> Option<String> {
    let k = format!("!{}", text.trim().trim_start_matches('!').to_lowercase());
    (k.len() > 2 && BANGS.iter().any(|b| b.0 == k)).then_some(k + " ")
}

/// Un simple nom devient son adresse en .com.
pub fn dot_com(name: &str) -> Option<String> {
    let n = name.trim();
    let plain = !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '-');
    plain.then(|| format!("https://www.{}.com/", n.to_lowercase()))
}

/// Transforme ce que l'utilisateur tape en adresse, ou en recherche.
pub fn to_url(input: &str, search: &str) -> String {
    let t = input.trim();
    if let Some((k, rest)) = t.split_once(' ').filter(|x| x.0.starts_with('!') && !x.1.trim().is_empty())
        && let Some(b) = BANGS.iter().find(|b| b.0.eq_ignore_ascii_case(k))
    {
        let lang = crate::lang::code().split('-').next().unwrap_or("en");
        return b.1.replace("%l", if lang == "nb" { "no" } else { lang }).replace("%s", &encode(rest.trim()));
    }
    let low = t.to_lowercase();
    if crate::state::is_native(&low) {
        return low;
    }
    if ["http://", "https://", "file://", "chrome-extension://", "edge://", "about:", "view-source:", "data:"]
        .iter()
        .any(|p| low.starts_with(p))
    {
        return t.into();
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return format!("file:///{}", t.replace('\\', "/").replace('%', "%25").replace('#', "%23").replace(' ', "%20"));
    }
    if !t.contains(char::is_whitespace) {
        let h = low.split(['/', '?', '#']).next().unwrap_or("");
        let (name, port_ok) = match h.rsplit_once(':') {
            Some((n, p)) => (n, !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())),
            None => (h, true),
        };
        if port_ok {
            let ip = name.parse::<std::net::Ipv4Addr>().is_ok();
            if name == "localhost" || ip {
                return format!("http://{t}");
            }
            let labels: Vec<&str> = name.split('.').collect();
            let tld = labels.last().unwrap_or(&"");
            if labels.len() > 1
                && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
                && tld.chars().count() >= 2
                && (tld.chars().all(char::is_alphabetic) || tld.starts_with("xn--"))
            {
                return format!("https://{t}");
            }
        }
    }
    search.replace("%s", &encode(t))
}

fn encode(t: &str) -> String {
    let mut q = String::new();
    for c in t.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            q.push(c as char)
        } else {
            q.push_str(&format!("%{c:02X}"))
        }
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = "https://s/?q=%s";

    #[test]
    fn nom_en_point_com() {
        assert_eq!(dot_com(" Wikipedia "), Some("https://www.wikipedia.com/".into()));
        assert_eq!((site_key("YT"), site_key("w"), site_key("youtube")), (Some("!yt ".into()), None, None));
        assert_eq!((dot_com("a b"), dot_com("a.fr"), dot_com("")), (None, None, None));
    }

    #[test]
    fn reglage_modifie() {
        let d = std::env::temp_dir().join(format!("optimium-regl-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        std::fs::write(d.join("reglages.json"), r##"{"bloqueur":true,"accent":"#112233","inconnu":[1]}"##).unwrap();
        assert!(set(&d, "ad_blocker", json!(false)));
        let c = load(&d);
        assert!(!c.blocker && c.accent == 0x112233);
        assert!(std::fs::read_to_string(d.join("reglages.json")).unwrap().contains("inconnu"));
        std::fs::write(d.join("reglages.json"), "{oups").unwrap();
        assert!(!set(&d, "ad_blocker", json!(true)));
        assert_eq!(std::fs::read_to_string(d.join("reglages.json")).unwrap(), "{oups");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn anciens_reglages() {
        let old = parse(r#"{"bloqueur":false,"veille_minutes":9,"jamais_en_veille":["A.fr"],"mises_a_jour":false}"#);
        let new = parse(r#"{"ad_blocker":false,"sleep_minutes":9,"never_sleep":["a.fr"],"auto_update":false}"#);
        for c in [old, new] {
            assert!(!c.blocker && !c.updates && c.restore && c.sleep_minutes == 9.0 && c.never_sleep == ["a.fr"]);
        }
    }

    #[test]
    fn adresses() {
        for (i, o) in [
            ("example.com", "https://example.com"),
            ("  Example.com/a?b=c ", "https://Example.com/a?b=c"),
            ("localhost:3000/x", "http://localhost:3000/x"),
            ("192.168.1.1", "http://192.168.1.1"),
            ("http://a", "http://a"),
            ("optimium:settings", "optimium:settings"),
            ("café.fr", "https://café.fr"),
            (r"C:\mes docs\a#1.pdf", "file:///C:/mes%20docs/a%231.pdf"),
        ] {
            assert_eq!(to_url(i, S), o);
        }
    }

    #[test]
    fn recherches() {
        for (i, o) in [
            ("bonjour", "https://s/?q=bonjour"),
            ("été & hiver", "https://s/?q=%C3%A9t%C3%A9%20%26%20hiver"),
            ("3.14", "https://s/?q=3.14"),
            ("c'est quoi example.com", "https://s/?q=c%27est%20quoi%20example.com"),
            ("note:faire", "https://s/?q=note%3Afaire"),
            ("fin.", "https://s/?q=fin."),
            ("!yt petits chats", "https://www.youtube.com/results?search_query=petits%20chats"),
            ("!w été", "https://en.wikipedia.org/w/index.php?search=%C3%A9t%C3%A9"),
            ("!yt", "https://s/?q=%21yt"),
            ("!autre chose", "https://s/?q=%21autre%20chose"),
        ] {
            assert_eq!(to_url(i, S), o);
        }
    }

    #[test]
    fn hotes() {
        assert!(host_matches("https://ptb.discord.com/app", "discord.com"));
        assert!(!host_matches("https://notdiscord.com", "discord.com"));
        assert_eq!(host("https://u:p@a.fr:80/x"), "a.fr");
    }

    #[test]
    fn reglages_abimes() {
        let c = parse("{oups");
        assert_eq!((c.accent, c.sleep_minutes), (0x3FC6A0, 5.0));
        assert!(c.search.contains("%s"));
    }
}
