//! Historique, favoris et session, dans de simples fichiers texte de `donnees`.
use crate::lang::{self, T};
use windows::{
    Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS},
    core::{HSTRING, PCWSTR},
};
use crate::config::host;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows::Win32::{Foundation::SYSTEMTIME, System::Time::*};

const MAX_ENTRIES: usize = 20_000;

pub fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Écrit à côté puis remplace : une coupure ne laisse jamais un fichier à moitié écrit.
fn replace(path: &Path, text: &str) -> bool {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

/// Minuscules sans accents, pour chercher « ete » et trouver « Été ».
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}
fn fold_into(s: &str, out: &mut String) {
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
            continue;
        }
        out.extend(c.to_lowercase().map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        }));
    }
}

pub fn bare_host(url: &str) -> &str {
    let h = host(url);
    h.strip_prefix("www.").unwrap_or(h)
}

// ---------------------------------------------------------------- historique

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last: u64,
}

/// Une entrée par adresse, de la plus ancienne visite à la plus récente.
/// Le fichier s'allonge ligne par ligne ; les doublons sont nettoyés au chargement.
#[derive(Default)]
pub struct History {
    path: PathBuf,
    pub items: Vec<Entry>,
}

impl History {
    pub fn load(path: PathBuf) -> Self {
        let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        let mut lines = 0;
        let mut items = vec![];
        for l in text.lines().rev() {
            lines += 1;
            let mut p = l.splitn(4, '\t');
            let (Some(Ok(last)), Some(Ok(visits)), Some(url)) =
                (p.next().map(str::parse), p.next().map(str::parse), p.next())
            else {
                continue;
            };
            if items.len() < MAX_ENTRIES && seen.insert(url) {
                items.push(Entry { url: url.into(), title: p.next().unwrap_or("").into(), visits, last });
            }
        }
        items.reverse();
        items.sort_by_key(|e| e.last);
        let h = Self { path, items };
        if lines > h.items.len() + h.items.len() / 2 + 200 {
            h.rewrite();
        }
        h
    }

    fn line(e: &Entry) -> String {
        format!("{}\t{}\t{}\t{}\n", e.last, e.visits, e.url, e.title)
    }

    fn rewrite(&self) {
        replace(&self.path, &self.items.iter().map(Self::line).collect::<String>());
    }

    pub fn allowed(url: &str) -> bool {
        let web = url.starts_with("http://") || url.starts_with("https://");
        // Une adresse qui contient un mot de passe ne doit pas être écrite sur le disque.
        let secret = url.split('/').nth(2).is_some_and(|a| a.contains('@'));
        web && !secret && url.len() <= 2000 && !url.contains(['\t', '\n', '\r'])
    }
    pub fn tidy(title: &str) -> String {
        title.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect()
    }
    /// Après un ajout en nombre : les plus récentes restent, dans l'ordre.
    pub fn sort_and_save(&mut self) {
        self.items.sort_by_key(|e| e.last);
        let extra = self.items.len().saturating_sub(MAX_ENTRIES);
        self.items.drain(..extra);
        self.rewrite();
    }

    /// `new` : vraie visite ; sinon, simple mise à jour du titre.
    pub fn visit(&mut self, url: &str, title: &str, new: bool) {
        if !Self::allowed(url) {
            return;
        }
        let title = Self::tidy(title);
        let old = self.items.iter().rposition(|e| e.url == url).map(|i| self.items.remove(i));
        if old.as_ref().is_some_and(|o| !new && o.title == title) {
            self.items.extend(old);
            return;
        }
        let (visits, before) = old.map_or((0, String::new()), |o| (o.visits, o.title));
        let e = Entry {
            url: url.into(),
            title: if title.is_empty() { before } else { title },
            visits: visits + (new || visits == 0) as u32,
            last: now(),
        };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = f.write_all(Self::line(&e).as_bytes());
        }
        self.items.push(e);
    }

    pub fn remove(&mut self, url: &str) {
        self.items.retain(|e| e.url != url);
        self.rewrite();
    }

    /// Remet une page supprimée, sauf si elle a été revisitée entre-temps.
    pub fn put_back(&mut self, e: Entry) {
        if !self.items.iter().any(|x| x.url == e.url) {
            self.items.push(e);
            self.sort_and_save();
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        let _ = std::fs::remove_file(&self.path);
    }
}

// ---------------------------------------------------------------- suggestions

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    pub fav: bool,
    /// Page déjà ouverte : on propose d'aller à son onglet.
    pub tab: Option<u32>,
    /// Commande d'Optimium et son symbole ; `url` contient alors son raccourci.
    pub cmd: Option<(crate::touches::Cmd, &'static str)>,
}
impl Suggestion {
    /// Ce que la barre affiche quand on s'arrête dessus.
    pub fn shown(&self) -> &str {
        if self.cmd.is_some() || crate::state::is_native(&self.url) { &self.title } else { &self.url }
    }
}

pub fn matches(words: &[String], url: &str, title: &str) -> bool {
    let t = fold(&format!("{url} {title}"));
    words.iter().all(|w| t.contains(w.as_str()))
}

/// Comme `matches`, à une faute de frappe près par mot : lettre en trop, oubliée, changée ou inversée.
pub fn nearly(words: &[String], text: &str) -> bool {
    let t = fold(text);
    let list: Vec<Vec<char>> = t.split(|c: char| !c.is_alphanumeric()).map(|w| w.chars().collect()).collect();
    words.iter().all(|w| {
        let w: Vec<char> = w.chars().collect();
        t.contains(&w.iter().collect::<String>()) || w.len() > 3 && list.iter().any(|x| slip(&w, x))
    })
}
/// Le mot tapé est le début de l'autre, à une faute près.
fn slip(w: &[char], x: &[char]) -> bool {
    let i = w.iter().zip(x).take_while(|(a, b)| a == b).count();
    let (w, x) = (&w[i..], &x[i..]);
    let swap = w.len() > 1 && x.len() > 1 && w[0] == x[1] && w[1] == x[0] && x[2..].starts_with(&w[2..]);
    w.is_empty() || swap || x.starts_with(&w[1..]) || !x.is_empty() && (x[1..].starts_with(&w[1..]) || x[1..].starts_with(w))
}

pub fn words(q: &str) -> Vec<String> {
    fold(q).split_whitespace().map(str::to_string).collect()
}

/// Cherche à chaque lettre tapée dans tout l'historique : rien n'est copié avant de connaître les meilleurs.
pub fn suggest(q: &str, h: &History, favs: &[Fav], max: usize) -> Vec<Suggestion> {
    let w = words(q);
    if w.is_empty() {
        return vec![];
    }
    let t = now();
    let mut buf = String::new();
    let mut score = |url: &str, title: &str, visits: u32, last: u64, fav: bool| {
        buf.clear();
        fold_into(url, &mut buf);
        buf.push(' ');
        let at = buf.len();
        fold_into(title, &mut buf);
        if !w.iter().all(|w| buf.contains(w.as_str())) {
            return None;
        }
        let days = t.saturating_sub(last) as f64 / 86400.0;
        let mut s = (1.0 + visits as f64).ln() / (1.0 + days / 14.0) + if fav { 1.5 } else { 0.0 };
        if bare_host(url).starts_with(&w[0]) {
            s += 6.0;
            // À site égal, l'accueil passe avant une page profonde.
            if url.splitn(4, '/').nth(3).is_none_or(str::is_empty) {
                s += 2.0;
            }
        } else if buf[at..].split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(&w[0])) {
            s += 2.0;
        }
        Some(s)
    };
    let mut best: Vec<(f64, &str, &str, bool)> = vec![];
    let mut keep = |s: f64, url, title, fav| {
        let at = best.partition_point(|b| b.0 >= s);
        if at < max {
            best.truncate(max - 1);
            best.insert(at, (s, url, title, fav));
        }
    };
    let mut known: std::collections::HashMap<&str, (u32, u64)> = favs.iter().map(|f| (f.url.as_str(), (0, 0))).collect();
    for e in h.items.iter().rev() {
        if let Some(k) = known.get_mut(e.url.as_str()) {
            *k = (e.visits, e.last);
        } else if let Some(s) = score(&e.url, &e.title, e.visits, e.last, false) {
            keep(s, &e.url, &e.title, false);
        }
    }
    for f in favs {
        let (visits, last) = known[f.url.as_str()];
        if let Some(s) = score(&f.url, &f.title, visits, last, true) {
            keep(s, &f.url, &f.title, true);
        }
    }
    best.into_iter().map(|(_, url, title, fav)| Suggestion { url: url.into(), title: title.into(), fav, ..Default::default() }).collect()
}

/// Complète « you » en « youtube.com » : renvoie (texte affiché, adresse à ouvrir).
pub fn complete(typed: &str, list: &[Suggestion]) -> Option<(String, String)> {
    if typed.is_empty() || typed.contains(['/', ' ', ':']) {
        return None;
    }
    let low = typed.to_lowercase();
    let s = list.iter().find(|s| bare_host(&s.url).starts_with(&low))?;
    let h = bare_host(&s.url);
    let scheme = s.url.split("://").next()?;
    let origin = format!("{scheme}://{}/", s.url.split('/').nth(2)?);
    Some((format!("{typed}{}", &h[low.len()..]), origin))
}

// ---------------------------------------------------------------- favoris

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fav {
    pub url: String,
    pub title: String,
    /// Largeur du texte dans la barre, calculée une seule fois.
    pub width: f32,
}

pub fn load_favs(path: &Path) -> Vec<Fav> {
    let v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let url = f["url"].as_str()?.to_string();
            Some(Fav { title: f["titre"].as_str().unwrap_or(&url).into(), url, width: 0.0 })
        })
        .collect()
}

pub fn save_favs(path: &Path, favs: &[Fav]) {
    let v: Vec<Value> = favs.iter().map(|f| json!({"titre": f.title, "url": f.url})).collect();
    replace(path, &serde_json::to_string_pretty(&v).unwrap_or_default());
}

// ---------------------------------------------------------------- session

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WinState {
    pub tabs: Vec<(String, String)>,
    pub active: usize,
    /// Gauche, haut, droite, bas, en coordonnées d'écran.
    pub place: [i32; 4],
    pub maximized: bool,
    /// Nombre d'onglets épinglés, toujours les premiers.
    pub pins: usize,
}

pub fn load_session(path: &Path) -> (Vec<WinState>, bool) {
    let v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let wins = v["fenetres"].as_array().into_iter().flatten().map(|w| {
        let p: Vec<i32> = w["place"].as_array().into_iter().flatten().filter_map(|n| n.as_i64().map(|n| n as i32)).collect();
        let tabs = w["onglets"].as_array().into_iter().flatten();
        WinState {
            tabs: tabs
                .filter_map(|t| Some((t["url"].as_str()?.to_string(), t["titre"].as_str().unwrap_or("").to_string())))
                .collect(),
            active: w["actif"].as_u64().unwrap_or(0) as usize,
            place: p.try_into().unwrap_or_default(),
            maximized: w["agrandie"].as_bool().unwrap_or(false),
            pins: w["epingles"].as_u64().unwrap_or(0) as usize,
        }
    });
    (wins.collect(), v["barre_favoris"].as_bool().unwrap_or(true))
}

pub fn save_session(path: &Path, wins: &[WinState], bar: bool) -> bool {
    let w: Vec<Value> = wins
        .iter()
        .map(|w| {
            let t: Vec<Value> = w.tabs.iter().map(|(u, t)| json!({"url": u, "titre": t})).collect();
            json!({"onglets": t, "actif": w.active, "place": w.place, "agrandie": w.maximized, "epingles": w.pins})
        })
        .collect();
    replace(path, &json!({"fenetres": w, "barre_favoris": bar}).to_string())
}

/// Sites les plus visités, les visites récentes comptant davantage.
pub fn top_sites(h: &History, max: usize) -> Vec<String> {
    let t = now();
    let mut all: Vec<(String, f64)> = vec![];
    let mut at: std::collections::HashMap<String, usize> = Default::default();
    for e in &h.items {
        let Some((scheme, rest)) = e.url.split_once("://") else { continue };
        let origin = format!("{scheme}://{}/", rest.split(['/', '?', '#']).next().unwrap_or(""));
        let days = t.saturating_sub(e.last) as f64 / 86400.0;
        let score = (e.visits as f64).sqrt() / (1.0 + days / 7.0);
        let i = *at.entry(bare_host(&e.url).to_string()).or_insert_with(|| {
            all.push((origin.clone(), 0.0));
            all.len() - 1
        });
        all[i].1 += score;
        // L'adresse la plus récente du site l'emporte : https plutôt qu'un vieux http.
        all[i].0 = origin;
    }
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.into_iter().take(max).map(|x| x.0).collect()
}

pub type Zooms = std::collections::HashMap<String, f64>;

pub fn load_zooms(path: &Path) -> Zooms {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
pub fn save_zooms(path: &Path, z: &Zooms) {
    replace(path, &json!(z).to_string());
}

// ---------------------------------------------------------------- dates

fn local(secs: u64) -> SYSTEMTIME {
    let t = (secs + 11_644_473_600) * 10_000_000;
    let ft = windows::Win32::Foundation::FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc);
    }
    loc
}

/// Heure au format choisi dans Windows : « 18:52 » ou « 6:52 PM ».
pub fn clock(secs: u64) -> String {
    let (t, mut b) = (local(secs), [0u16; 64]);
    let n = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&t), PCWSTR::null(), Some(&mut b)) };
    String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)])
}

pub fn day(secs: u64, now: u64) -> String {
    let t = local(secs);
    let same = |o: u64| {
        let o = local(o);
        (o.wYear, o.wMonth, o.wDay) == (t.wYear, t.wMonth, t.wDay)
    };
    if same(now) {
        return lang::t(T::Today).into();
    }
    if same(now.saturating_sub(86400)) {
        return lang::t(T::Yesterday).into();
    }
    long_date(&t, lang::code())
}

fn long_date(t: &SYSTEMTIME, code: &str) -> String {
    let mut b = [0u16; 128];
    let n = unsafe {
        GetDateFormatEx(&HSTRING::from(code), DATE_LONGDATE, Some(t), PCWSTR::null(), Some(&mut b), PCWSTR::null())
    };
    let s = String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]);
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("optimium-{}-{n}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn fautes_de_frappe() {
        let n = |q: &str, t: &str| nearly(&words(q), t);
        for q in ["hsit", "histo", "hitsorique", "historrique", "histrique", "hostorique"] {
            assert!(n(q, "Historique"), "{q}");
        }
        assert!(n("coleur icone", "Couleur de l'icône") && !n("zzzz", "Historique") && !n("hxq", "Historique") && !n("gris", "Historique"));
    }

    #[test]
    #[ignore = "mesure"]
    fn vitesse_des_propositions() {
        let items = (0..20_000).map(|i| Entry { url: format!("https://www.site{}.fr/une/page/assez/longue/{i}?q=abc", i % 900), title: format!("Une page visitée numéro {i}, avec un titre ordinaire"), visits: 2, last: now() }).collect();
        let h = History { path: PathBuf::new(), items };
        let favs: Vec<Fav> = (0..100).map(|i| Fav { url: format!("https://www.site{i}.fr/"), title: "Favori".into(), width: 0.0 }).collect();
        for q in ["a", "site", "page longue", "zzz"] {
            let d = std::time::Instant::now();
            for _ in 0..10 {
                std::hint::black_box(suggest(q, &h, &favs, 6));
            }
            println!("{q} : {:.1} ms", d.elapsed().as_secs_f64() * 100.0);
        }
    }

    #[test]
    fn historique_relu() {
        let p = file("h");
        let mut h = History::load(p.clone());
        h.visit("https://a.fr/", "A\tb", true);
        h.visit("https://b.fr/", "", true);
        h.visit("https://b.fr/", "B", false);
        h.visit("https://a.fr/", "A2", true);
        h.visit("about:blank", "x", true);
        h.visit("https://moi:mdp@c.fr/", "x", true);
        let r = History::load(p.clone());
        assert_eq!(r.items, h.items);
        let a = r.items.iter().find(|e| e.url == "https://a.fr/").unwrap();
        assert_eq!((r.items.len(), a.visits, a.title.as_str()), (2, 2, "A2"));
        h.remove("https://a.fr/");
        assert_eq!(History::load(p.clone()).items.len(), 1);
        h.clear();
        assert!(!p.exists());
    }

    #[test]
    fn historique_abime() {
        let p = file("x");
        std::fs::write(&p, b"n'importe quoi\n12\t3\thttps://a.fr/\tOk\n12\t\xff\n").unwrap();
        assert_eq!(History::load(p.clone()).items.len(), 1);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn sites_frequents() {
        let e = |u: &str, v, last| Entry { url: u.into(), title: String::new(), visits: v, last };
        let items = vec![
            e("https://vieux.fr/", 50, now() - 90 * 86400),
            e("http://www.a.fr/x", 4, now()),
            e("https://a.fr/y?z", 4, now()),
            e("https://b.fr/", 2, now()),
        ];
        let h = History { path: PathBuf::new(), items };
        assert_eq!(top_sites(&h, 2), ["https://a.fr/", "https://b.fr/"]);
    }

    #[test]
    fn suggestions() {
        let e = |u: &str, t: &str, v| Entry { url: u.into(), title: t.into(), visits: v, last: now() };
        let h = History {
            path: PathBuf::new(),
            items: vec![
                e("https://www.youtube.com/watch?v=1", "Vidéo d'été", 9),
                e("https://www.youtube.com/", "YouTube", 2),
                e("https://autre.fr/you", "Rien", 30),
            ],
        };
        let favs = [Fav { url: "https://autre.fr/fav".into(), title: "Mon été".into(), width: 0.0 }];
        let s = suggest("you", &h, &favs, 6);
        assert_eq!(s[0].url, "https://www.youtube.com/");
        assert_eq!(complete("You", &s), Some(("Youtube.com".into(), "https://www.youtube.com/".into())));
        assert_eq!(complete("you tube", &s), None);
        assert_eq!(suggest("ete", &h, &favs, 6).len(), 2);
        assert!(suggest("  ", &h, &favs, 6).is_empty());
    }

    #[test]
    fn session_relue() {
        let p = file("s");
        let w = vec![WinState {
            tabs: vec![("https://a.fr/".into(), "A \"b\"".into()), (String::new(), String::new())],
            active: 1,
            place: [-1080, 0, 0, 900],
            maximized: true, pins: 1 }];
        assert!(save_session(&p, &w, false));
        assert_eq!(load_session(&p), (w, false));
        std::fs::write(&p, "{").unwrap();
        assert_eq!(load_session(&p), (vec![], true));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn jours() {
        let n = now();
        assert_eq!((day(n, n), day(n - 86400, n)), ("Today".into(), "Yesterday".into()));
        // 15 mars 2024 à midi UTC : un vendredi partout sauf aux antipodes.
        let t = local(1710504000);
        let fr = long_date(&t, "fr");
        assert!(fr.contains("15 mars 2024"), "{fr}");
        let en = long_date(&t, "en");
        assert!(en.contains("March") && en.contains("2024"), "{en}");
    }
}
