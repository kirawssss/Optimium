//! Réglages lus dans `data/settings.json`, et interprétation de la barre d'adresse.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub theme: String,
    pub accent: u32,
    pub search: String,
    pub sleep_minutes: f64,
    pub never_sleep: Vec<String>,
    pub blocker: bool,
    /// Retrouver les onglets de la dernière fois au lancement.
    pub restore: bool,
    pub updates: bool,
    pub language: String,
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
        language: s("language", "auto"),
        theme: s("theme", "auto"),
        accent: u32::from_str_radix(s("accent", "").trim_start_matches('#'), 16).unwrap_or(0x3FC6A0) & 0xFFFFFF,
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

/// Transforme ce que l'utilisateur tape en adresse, ou en recherche.
pub fn to_url(input: &str, search: &str) -> String {
    let t = input.trim();
    let low = t.to_lowercase();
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
    let mut q = String::new();
    for c in t.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            q.push(c as char)
        } else {
            q.push_str(&format!("%{c:02X}"))
        }
    }
    search.replace("%s", &q)
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = "https://s/?q=%s";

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
