//! Bloqueur intégré : télécharge les listes de filtres et les convertit en une extension interne
//! faite de règles déclaratives. Le moteur les applique seul, sans passer par Optimium.
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::{Win32::System::Com::Urlmon::URLDownloadToFileW, core::HSTRING};

pub const FOLDER: &str = "@bloqueur";
/// À augmenter quand la conversion change, pour régénérer l'extension chez l'utilisateur.
const REVISION: u32 = 2;
const MAX_AGE: Duration = Duration::from_secs(4 * 86400);
const LISTS: [(&str, &str); 3] = [
    ("easylist", "https://easylist.to/easylist/easylist.txt"),
    ("easyprivacy", "https://easylist.to/easylist/easyprivacy.txt"),
    ("liste_fr", "https://easylist-downloads.adblockplus.org/liste_fr.txt"),
];
const BUCKETS: u32 = 256;

// ---------------------------------------------------------------- mise à jour

/// Dossier de l'extension générée la plus récente, s'il y en a une.
pub fn current(data: &Path) -> Option<PathBuf> {
    let root = data.join("bloqueur");
    let v = std::fs::read_to_string(root.join("actuel.txt")).ok()?;
    let dir = root.join(v.trim());
    (!v.trim().is_empty() && dir.join("manifest.json").exists()).then_some(dir)
}

/// À lancer sur un fil séparé. Renvoie vrai si une nouvelle version a été générée.
pub fn update(data: &Path) -> bool {
    let root = data.join("bloqueur");
    let cur = current(data);
    let good = cur.as_ref().and_then(|d| d.file_name()?.to_str()?.strip_prefix(&format!("r{REVISION}-")).map(|_| ()));
    let fresh = |p: &Path| {
        let t = p.metadata().and_then(|m| m.modified()).ok();
        t.is_some_and(|t| SystemTime::now().duration_since(t).is_ok_and(|a| a < MAX_AGE))
    };
    let _ = std::fs::create_dir_all(&root);
    let mut changed = good.is_none();
    for (name, url) in LISTS {
        let file = root.join(format!("{name}.txt"));
        if !fresh(&file) && download(url, &file) {
            changed = true;
        }
    }
    // Toutes les listes sont exigées : mieux vaut garder l'ancienne version qu'un filtrage partiel.
    let texts: Vec<String> =
        LISTS.iter().filter_map(|(n, _)| std::fs::read_to_string(root.join(format!("{n}.txt"))).ok()).collect();
    if !changed || texts.len() != LISTS.len() {
        return false;
    }
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = format!("r{REVISION}-{stamp}");
    if write(&root.join(&name), &convert(&texts), stamp).is_err() {
        return false;
    }
    let ok = std::fs::write(root.join("actuel.txt"), &name).is_ok();
    // On garde la version précédente : le moteur l'utilise jusqu'au remplacement.
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let old = n.starts_with('r') && n.contains('-') && n != name && cur.as_deref() != Some(&e.path());
        if old && e.path().join("manifest.json").exists() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    ok
}

fn download(url: &str, to: &Path) -> bool {
    let tmp = to.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let got = unsafe { URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(tmp.as_path()), 0, None) };
    // Une page d'erreur ou un fichier tronqué ne doit jamais remplacer une bonne liste.
    let valid = got.is_ok()
        && std::fs::read_to_string(&tmp).is_ok_and(|t| t.starts_with("[Adblock") && t.lines().count() > 1000);
    // Le fichier peut venir du cache avec une vieille date : on le réécrit pour dater la vérification.
    valid && std::fs::read(&tmp).and_then(|b| std::fs::write(to, b)).is_ok() && std::fs::remove_file(&tmp).is_ok()
}

// ---------------------------------------------------------------- conversion

#[derive(Default)]
pub struct Converted {
    pub rules: Vec<Value>,
    pub generic: Vec<String>,
    /// Sites où le masquage générique casserait la page.
    pub no_generic: BTreeSet<String>,
    pub sites: BTreeMap<String, BTreeSet<String>>,
}

fn is_domain(s: &str) -> bool {
    s.contains('.')
        && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-' || c == b'_')
        && !s.starts_with('.')
        && !s.ends_with('.')
}

pub fn convert(texts: &[String]) -> Converted {
    let mut out = Converted::default();
    // Domaines purs regroupés par (action, condition) : des dizaines de milliers tiennent en une règle.
    let mut groups: BTreeMap<String, (Value, BTreeSet<String>)> = BTreeMap::new();
    let mut single: BTreeMap<String, Value> = BTreeMap::new();
    let mut generic = BTreeSet::new();
    let mut unhide: Vec<(String, String)> = vec![];
    let lines = || texts.iter().flat_map(|t| t.lines()).map(str::trim);
    let bad: BTreeSet<&str> = lines().filter_map(|l| l.strip_suffix(",badfilter").or(l.strip_suffix("$badfilter"))).collect();

    for l in lines() {
        if l.is_empty() || l.starts_with('!') || l.starts_with('[') || bad.contains(l) {
            continue;
        }
        if let Some((sites, sel, hide)) = cosmetic(l) {
            let Some(sel) = sel.filter(|s| selector_ok(s)) else { continue };
            if sites.is_empty() {
                if hide {
                    generic.insert(sel.to_string());
                } else {
                    generic.remove(sel);
                }
                continue;
            }
            let (no, yes): (Vec<&str>, Vec<&str>) = sites.split(',').map(str::trim).partition(|s| s.starts_with('~'));
            if hide && yes.is_empty() {
                // « partout sauf ici » : masquage générique, désactivé sur les sites exclus.
                generic.insert(sel.to_string());
                out.no_generic.extend(no.iter().map(|s| s[1..].to_string()).filter(|s| is_domain(s)));
            }
            for s in yes {
                if hide {
                    out.sites.entry(s.to_string()).or_default().insert(sel.to_string());
                } else {
                    unhide.push((s.to_string(), sel.to_string()));
                }
            }
            continue;
        }
        let Some(net) = network(l) else { continue };
        if net.no_generic {
            if let Some(d) = net.domain {
                out.no_generic.insert(d);
            }
            continue;
        }
        let key = net.rule.to_string();
        match net.domain {
            Some(d) => {
                groups.entry(key).or_insert_with(|| (net.rule, BTreeSet::new())).1.insert(d);
            }
            None => {
                single.insert(key, net.rule);
            }
        }
    }
    for (site, sel) in unhide {
        if let Some(s) = out.sites.get_mut(&site) {
            s.remove(&sel);
        }
        if generic.contains(&sel) && is_domain(&site) {
            out.no_generic.insert(site);
        }
    }
    out.sites.retain(|_, s| !s.is_empty());
    out.generic = generic.into_iter().collect();

    for (_, (mut r, set)) in groups {
        // Un sous-domaine est déjà couvert par son domaine parent.
        let covered = |d: &str| d.match_indices('.').any(|(i, _)| set.contains(&d[i + 1..]));
        let list: Vec<&String> = set.iter().filter(|d| !covered(d)).collect();
        r["condition"]["requestDomains"] = json!(list);
        out.rules.push(r);
    }
    out.rules.extend(single.into_values());
    for (i, r) in out.rules.iter_mut().enumerate() {
        r["id"] = json!(i + 1);
    }
    out
}

/// Découpe un filtre de masquage : (sites, sélecteur, masquer ?). Sélecteur absent si non pris en charge.
fn cosmetic(l: &str) -> Option<(&str, Option<&str>, bool)> {
    let (i, _) = l.match_indices('#').find(|&(i, _)| {
        let r = &l[i + 1..];
        ["#", "@#", "?#", "$#", "%#", "@?#", "@$#", "@%#"].iter().any(|m| r.starts_with(m))
            && !l[..i].contains(['/', '|', '$', '^', '='])
    })?;
    let (sites, r) = (&l[..i], &l[i + 1..]);
    if let Some(s) = r.strip_prefix('#') {
        let plain = !s.starts_with("+js") && !s.starts_with('^');
        return Some((sites, plain.then_some(s), true));
    }
    match r.strip_prefix("@#") {
        Some(s) => Some((sites, Some(s), false)),
        None => Some((sites, None, true)),
    }
}

/// Écarte ce qui n'est pas du CSS standard ou pourrait déborder sur les règles suivantes.
fn selector_ok(s: &str) -> bool {
    const EXTENDED: [&str; 10] = [
        ":-abp-", ":has-text", ":matches-", ":xpath", ":upward", ":remove", ":style(", ":min-text", ":contains(", ":others(",
    ];
    if s.is_empty() || s.contains(['{', '}', '\\', '<']) || s.contains("/*") || EXTENDED.iter().any(|e| s.contains(e)) {
        return false;
    }
    let (mut stack, mut quote) = (vec![], None);
    for c in s.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => stack.push(c),
            (None, ')') if stack.pop() != Some('(') => return false,
            (None, ']') if stack.pop() != Some('[') => return false,
            _ => {}
        }
    }
    stack.is_empty() && quote.is_none()
}

struct Net {
    rule: Value,
    /// Présent si le motif est un simple domaine, donc regroupable.
    domain: Option<String>,
    no_generic: bool,
}

/// Convertit un filtre réseau. Une option inconnue écarte le filtre : on ne bloque jamais au hasard.
fn network(line: &str) -> Option<Net> {
    let (allow, l) = line.strip_prefix("@@").map_or((false, line), |l| (true, l));
    let (pattern, opts) = match l.rfind('$') {
        Some(i) if !l[i + 1..].contains(['/', '^', '|']) || l[i + 1..].contains("domain=") => (&l[..i], &l[i + 1..]),
        _ => (l, ""),
    };
    if pattern.len() > 1 && pattern.starts_with('/') && pattern.ends_with('/') || !pattern.is_ascii() {
        return None;
    }
    let (mut c, mut types, mut not_types) = (Map::new(), BTreeSet::new(), BTreeSet::new());
    let (mut important, mut document, mut no_generic, mut popup) = (false, false, false, false);
    for o in opts.split(',').filter(|o| !o.is_empty()) {
        let (no, name) = o.strip_prefix('~').map_or((false, o), |o| (true, o));
        let (name, value) = name.split_once('=').unwrap_or((name, ""));
        let kind = match name {
            "script" | "image" | "stylesheet" | "object" | "xmlhttprequest" | "websocket" | "media" | "font" | "ping"
            | "other" => Some(name),
            "css" => Some("stylesheet"),
            "xhr" => Some("xmlhttprequest"),
            "beacon" => Some("ping"),
            "subdocument" | "frame" => Some("sub_frame"),
            _ => None,
        };
        if let Some(k) = kind {
            if no { not_types.insert(k) } else { types.insert(k) };
            continue;
        }
        match name {
            "third-party" | "3p" => drop(c.insert("domainType".into(), json!(if no { "firstParty" } else { "thirdParty" }))),
            "first-party" | "1p" => drop(c.insert("domainType".into(), json!(if no { "thirdParty" } else { "firstParty" }))),
            "important" => important = true,
            "match-case" => drop(c.insert("isUrlFilterCaseSensitive".into(), json!(true))),
            "document" | "doc" => document = !no,
            "popup" => popup = !no,
            "generichide" | "ghide" | "elemhide" | "ehide" if allow => no_generic = true,
            "domain" | "from" => {
                let (mut yes, mut not) = (vec![], vec![]);
                for d in value.split('|') {
                    match d.strip_prefix('~') {
                        Some(d) => not.push(d),
                        None => yes.push(d),
                    }
                }
                let wanted = !yes.is_empty();
                yes.retain(|d| is_domain(d));
                not.retain(|d| is_domain(d));
                if wanted && yes.is_empty() {
                    return None;
                }
                if !yes.is_empty() {
                    c.insert("initiatorDomains".into(), json!(yes));
                }
                if !not.is_empty() {
                    c.insert("excludedInitiatorDomains".into(), json!(not));
                }
            }
            "denyallow" => {
                let d: Vec<&str> = value.split('|').collect();
                if !d.iter().all(|d| is_domain(d)) {
                    return None;
                }
                c.insert("excludedRequestDomains".into(), json!(d));
            }
            _ => return None,
        }
    }
    let domain = pattern
        .strip_prefix("||")
        .and_then(|p| p.strip_suffix('^'))
        .filter(|d| is_domain(d) && !c.contains_key("excludedRequestDomains"))
        .map(str::to_string);
    if no_generic {
        return Some(Net { rule: Value::Null, domain, no_generic });
    }
    // Les filtres réservés aux fenêtres surgissantes n'ont pas d'équivalent déclaratif.
    if popup && types.is_empty() {
        return None;
    }
    if allow && document {
        c.insert("resourceTypes".into(), json!(["main_frame", "sub_frame"]));
    } else if !types.is_empty() {
        c.insert("resourceTypes".into(), json!(types));
    } else if !not_types.is_empty() {
        not_types.insert("main_frame");
        c.insert("excludedResourceTypes".into(), json!(not_types));
    }
    if domain.is_none() {
        let p = pattern.trim_start_matches('*').trim_end_matches('*');
        if p.is_empty() {
            if !allow && !c.contains_key("initiatorDomains") {
                return None;
            }
        } else if p.starts_with("||*") || p == "|" || p == "||" {
            return None;
        } else {
            let sensitive = c.contains_key("isUrlFilterCaseSensitive");
            c.insert("urlFilter".into(), json!(if sensitive { p.to_string() } else { p.to_lowercase() }));
        }
    }
    let (action, priority) = match (allow, document, important) {
        (true, true, _) => ("allowAllRequests", 4),
        (true, _, _) => ("allow", 2),
        (_, _, true) => ("block", 3),
        _ => ("block", 1),
    };
    Some(Net { rule: json!({"priority": priority, "action": {"type": action}, "condition": c}), domain, no_generic })
}

// ---------------------------------------------------------------- écriture de l'extension

/// Même calcul que dans `site.js`.
fn bucket(host: &str) -> u32 {
    host.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32) % BUCKETS
}

/// Une règle par sélecteur coûte une vingtaine de Mo par site ouvert. Les sélecteurs simples, toujours
/// valides, partagent donc une règle ; les autres restent seuls, car une erreur annulerait tout le groupe.
fn stylesheet(selectors: &[String]) -> String {
    let simple = |s: &str| {
        let b = s.as_bytes();
        matches!(b[0], b'.' | b'#')
            && b.get(1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
    };
    let (easy, other): (Vec<&str>, Vec<&str>) = selectors.iter().map(String::as_str).partition(|s| simple(s));
    let groups = easy.chunks(1000).map(|c| c.join(","));
    groups.chain(other.iter().map(|s| s.to_string())).map(|s| s + "{display:none!important}\n").collect()
}

fn write(dir: &Path, c: &Converted, stamp: u64) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("sites"))?;
    let put = |n: &str, s: &str| std::fs::write(dir.join(n), s);
    put("generique.css", &stylesheet(&c.generic))?;
    let mut buckets = vec![Map::new(); BUCKETS as usize];
    for (site, sels) in &c.sites {
        buckets[bucket(site) as usize].insert(site.clone(), json!(sels));
    }
    for (i, b) in buckets.into_iter().enumerate() {
        put(&format!("sites/{i}.json"), &Value::Object(b).to_string())?;
    }
    put("regles.json", &json!(c.rules).to_string())?;
    put("exclus.json", &json!(c.no_generic).to_string())?;
    put("sw.js", include_str!("bloqueur/sw.js"))?;
    put("commun.js", include_str!("bloqueur/commun.js"))?;
    put("site.js", include_str!("bloqueur/site.js"))?;
    put("youtube.js", include_str!("bloqueur/youtube.js"))?;
    put("popup.html", include_str!("bloqueur/popup.html"))?;
    put("popup.js", include_str!("bloqueur/popup.js"))?;
    let days = stamp / 86400;
    let manifest = json!({
        "manifest_version": 3,
        "name": "Optimium Ad Blocker",
        "version": format!("{REVISION}.{days}.{}", stamp % 86400 / 2),
        // Clé publique fixe : l'identifiant, donc les sites autorisés, survit aux mises à jour.
        "key": include_str!("bloqueur/cle.txt").trim(),
        "permissions": ["declarativeNetRequest", "declarativeNetRequestFeedback", "scripting", "storage", "tabs"],
        "host_permissions": ["<all_urls>"],
        "background": {"service_worker": "sw.js"},
        "action": {"default_popup": "popup.html"},
        "declarative_net_request": {"rule_resources": [{"id": "listes", "enabled": true, "path": "regles.json"}]},
        "web_accessible_resources": [{"resources": ["sites/*"], "matches": ["<all_urls>"], "use_dynamic_url": true}],
    });
    put("manifest.json", &manifest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(s: &str) -> Converted {
        convert(&[s.to_string()])
    }

    #[test]
    fn domaines_regroupes() {
        let c = conv("||pub.com^\n||a.pub.com^\n||suivi.net^\n||x.org^$third-party");
        assert_eq!(c.rules.len(), 2);
        let all = json!(c.rules).to_string();
        assert!(all.contains(r#""requestDomains":["pub.com","suivi.net"]"#) && all.contains("thirdParty"), "{all}");
    }

    #[test]
    fn options() {
        let r = &conv("/banniere/*$script,~third-party,domain=a.fr|~b.a.fr").rules[0];
        assert_eq!(
            r["condition"],
            json!({"urlFilter": "/banniere/", "resourceTypes": ["script"], "domainType": "firstParty",
                   "initiatorDomains": ["a.fr"], "excludedInitiatorDomains": ["b.a.fr"]})
        );
        let r = &conv("-pub-$~script").rules[0];
        assert_eq!(r["condition"]["excludedResourceTypes"], json!(["main_frame", "script"]));
    }

    #[test]
    fn priorites() {
        let p = |s: &str| conv(s).rules[0]["priority"].as_i64().unwrap();
        assert!(p("/a/b") < p("@@/a/b") && p("@@/a/b") < p("/a/b$important"));
        assert!(p("/a/b$important") < p("@@||a.fr^$document"));
    }

    #[test]
    fn filtres_ecartes() {
        for l in ["/pub[0-9]+/", "||a.com^$popup", "/x$csp=script-src", "/x$inconnu", "*$script", "/x$domain=google.*", "||a.b^$badfilter"] {
            assert!(conv(l).rules.is_empty(), "{l}");
        }
        assert!(conv("||a.com/x$image\n||a.com/x$image,badfilter").rules.is_empty());
    }

    #[test]
    fn masquage() {
        let c = conv("##.pub\n##.ok\na.fr,b.fr##.encart\nb.fr#@#.encart\nc.fr#@#.ok\n@@||d.fr^$generichide\na.fr##+js(x)\n##.casse{}\n##div:has-text(pub)\n~e.fr##.z");
        assert_eq!(c.generic, [".ok", ".pub", ".z"]);
        assert_eq!(c.sites.keys().collect::<Vec<_>>(), ["a.fr"]);
        assert_eq!(c.no_generic.iter().collect::<Vec<_>>(), ["c.fr", "d.fr", "e.fr"]);
    }

    #[test]
    fn selecteurs() {
        assert!(selector_ok(r#"div[id^="ad-("] > a:not(.b)"#));
        assert!(!selector_ok("div[a") && !selector_ok("a)") && !selector_ok("a[b='c]"));
    }

    #[test]
    fn feuille_regroupee() {
        let v = [".a", "#b_c", ".1x", "div[id]"].map(String::from);
        assert_eq!(
            stylesheet(&v),
            ".a,#b_c{display:none!important}\n.1x{display:none!important}\ndiv[id]{display:none!important}\n"
        );
    }

    #[test]
    fn meme_calcul_que_site_js() {
        // Valeurs obtenues avec la fonction de site.js.
        assert_eq!(bucket("a"), ((5381u32.wrapping_mul(33)) ^ 97) % 256);
    }
}
