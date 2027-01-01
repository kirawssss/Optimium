//! Lecture des extensions Chrome décompressées, rangées dans `donnees/extensions/<dossier>`.
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub dir: PathBuf,
    pub folder: String,
    pub name: String,
    pub version: String,
    pub popup: Option<String>,
    pub options: Option<String>,
    pub icon: Option<PathBuf>,
}

fn json(p: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}

/// Remplace `__MSG_cle__` par sa traduction, comme le fait Chrome.
fn localized(dir: &Path, m: &Value, text: &str) -> String {
    let Some(key) = text.strip_prefix("__MSG_").and_then(|t| t.strip_suffix("__")) else {
        return text.into();
    };
    for lang in ["fr", m["default_locale"].as_str().unwrap_or("en")] {
        if let Some(Value::Object(o)) = json(&dir.join("_locales").join(lang).join("messages.json"))
            && let Some(s) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v["message"].as_str())
        {
            return s.into();
        }
    }
    text.into()
}

pub fn read(dir: &Path) -> Option<Manifest> {
    let m = json(&dir.join("manifest.json"))?;
    let action = ["action", "browser_action", "page_action"].iter().map(|k| &m[*k]).find(|v| v.is_object());
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    // Icône la plus proche de 32 px par le haut, pour rester nette sur écran dense.
    let pick = |v: &Value| -> Option<String> {
        if let Some(s) = text(v) {
            return Some(s);
        }
        let mut all: Vec<(u32, String)> =
            v.as_object()?.iter().filter_map(|(k, v)| Some((k.parse().ok()?, text(v)?))).collect();
        all.sort();
        all.iter().find(|x| x.0 >= 32).or(all.last()).map(|x| x.1.clone())
    };
    let icon = pick(&m["icons"]).or_else(|| action.and_then(|a| pick(&a["default_icon"])));
    Some(Manifest {
        dir: dir.into(),
        folder: dir.file_name()?.to_string_lossy().into(),
        name: localized(dir, &m, m["name"].as_str()?),
        version: m["version"].as_str().unwrap_or("").into(),
        popup: action.and_then(|a| text(&a["default_popup"])),
        options: text(&m["options_ui"]["page"]).or_else(|| text(&m["options_page"])),
        icon: icon.map(|i| dir.join(i.trim_start_matches('/'))),
    })
}

pub fn scan(root: &Path) -> Vec<Manifest> {
    let mut v: Vec<_> =
        std::fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| read(&e.path())).collect();
    v.sort_by(|a, b| a.folder.cmp(&b.folder));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifeste() {
        let d = std::env::temp_dir().join(format!("optimium-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("_locales/en")).unwrap();
        std::fs::write(
            d.join("manifest.json"),
            r#"{"name":"__MSG_Nom__","version":"1.2","default_locale":"en",
                "icons":{"16":"a.png","48":"/b.png","128":"c.png"},
                "action":{"default_popup":"p.html"},"options_page":"o.html"}"#,
        )
        .unwrap();
        std::fs::write(d.join("_locales/en/messages.json"), r#"{"nom":{"message":"Essai"}}"#).unwrap();
        let m = read(&d).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!((m.name.as_str(), m.popup.as_deref(), m.options.as_deref()), ("Essai", Some("p.html"), Some("o.html")));
        assert_eq!(m.icon, Some(d.join("b.png")));
    }
}
