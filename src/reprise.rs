//! Reprise depuis un autre navigateur : favoris, historique, extensions et réglages lus dans son profil,
//! mots de passe lus dans le fichier CSV que l'utilisateur a exporté lui-même.
//! Le profil d'origine n'est jamais modifié, et ses mots de passe et cookies chiffrés ne sont pas ouverts.
use crate::{
    config::host,
    store::{Entry, History},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    ffi::{CString, c_char, c_int, c_void},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::*, Security::Cryptography::*};

// ---------------------------------------------------------------- SQLite, fourni par Windows

#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(name: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, n: c_int, s: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
    fn sqlite3_step(s: *mut c_void) -> c_int;
    fn sqlite3_finalize(s: *mut c_void) -> c_int;
    fn sqlite3_column_blob(s: *mut c_void, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(s: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_column_int64(s: *mut c_void, i: c_int) -> i64;
    fn sqlite3_bind_text(s: *mut c_void, i: c_int, t: *const u8, n: c_int, free: isize) -> c_int;
    fn sqlite3_bind_blob(s: *mut c_void, i: c_int, t: *const u8, n: c_int, free: isize) -> c_int;
    fn sqlite3_bind_int64(s: *mut c_void, i: c_int, v: i64) -> c_int;
}
const ROW: c_int = 100;
const DONE: c_int = 101;
/// SQLite recopie la valeur aussitôt.
const COPY: isize = -1;

enum Arg<'a> {
    Text(&'a str),
    Blob(&'a [u8]),
    Int(i64),
}
struct Db(*mut c_void);
impl Db {
    fn open(path: &Path, write: bool) -> Option<Self> {
        let mut uri = String::from("file:///");
        for b in path.to_str()?.replace('\\', "/").bytes() {
            match b {
                b'%' | b'?' | b'#' => uri.push_str(&format!("%{b:02X}")),
                // `uri` reçoit les octets UTF-8 un par un, sous leur forme codée.
                0x80.. => uri.push_str(&format!("%{b:02X}")),
                b => uri.push(b as char),
            }
        }
        // L'autre navigateur peut être ouvert : on lit le fichier tel quel, sans poser de verrou.
        if !write {
            uri.push_str("?immutable=1");
        }
        let (name, mut db) = (CString::new(uri).ok()?, null_mut());
        let flags = if write { 2 } else { 1 } | 0x40;
        let ok = unsafe { sqlite3_open_v2(name.as_ptr(), &mut db, flags, null()) } == 0;
        let db = Self(db);
        ok.then_some(db)
    }
    /// Exécute une requête et donne chaque ligne à `f`. Vrai si elle est allée au bout.
    fn run(&self, sql: &str, args: &[Arg], mut f: impl FnMut(&Line)) -> bool {
        let Ok(sql) = CString::new(sql) else { return false };
        let mut s = null_mut();
        unsafe {
            if sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut s, null_mut()) != 0 {
                return false;
            }
            for (i, a) in args.iter().enumerate() {
                let i = i as c_int + 1;
                match a {
                    Arg::Text(t) => sqlite3_bind_text(s, i, t.as_ptr(), t.len() as c_int, COPY),
                    Arg::Blob(b) => sqlite3_bind_blob(s, i, b.as_ptr(), b.len() as c_int, COPY),
                    Arg::Int(v) => sqlite3_bind_int64(s, i, *v),
                };
            }
            let end = loop {
                match sqlite3_step(s) {
                    ROW => f(&Line(s)),
                    end => break end,
                }
            };
            sqlite3_finalize(s);
            end == DONE
        }
    }
}
impl Drop for Db {
    fn drop(&mut self) {
        unsafe { sqlite3_close(self.0) };
    }
}
struct Line(*mut c_void);
impl Line {
    fn int(&self, i: c_int) -> i64 {
        unsafe { sqlite3_column_int64(self.0, i) }
    }
    fn text(&self, i: c_int) -> String {
        unsafe {
            let p = sqlite3_column_blob(self.0, i);
            let n = sqlite3_column_bytes(self.0, i) as usize;
            if p.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned() }
        }
    }
}

// ---------------------------------------------------------------- profils des autres navigateurs

/// Nom affiché et dossier de chaque profil trouvé.
pub fn browsers() -> Vec<(String, PathBuf)> {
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
        dirs.retain(|d| d.join("Preferences").is_file() && (d.join("Bookmarks").is_file() || d.join("History").is_file()));
        dirs.sort();
        for (i, d) in dirs.into_iter().enumerate() {
            found.push((if i == 0 { name.into() } else { format!("{name} {}", i + 1) }, d));
        }
    }
    found
}

fn json(p: &Path) -> Value {
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default()
}

/// Tous les favoris d'un fichier `Bookmarks` de Chromium, dossiers compris, dans l'ordre d'affichage.
fn bookmarks(v: &Value) -> Vec<(String, String)> {
    fn walk(v: &Value, out: &mut Vec<(String, String)>) {
        if let Some(u) = v["url"].as_str().filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            let name = v["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(u);
            out.push((u.into(), name.into()));
        }
        v["children"].as_array().into_iter().flatten().for_each(|c| walk(c, out));
    }
    let mut out = vec![];
    for k in ["bookmark_bar", "other", "synced"] {
        walk(&v["roots"][k], &mut out);
    }
    out
}

/// Secondes entre 1601, origine des dates de Chromium, et 1970.
const EPOCH: i64 = 11_644_473_600;

fn history(file: &Path) -> Vec<Entry> {
    let mut all = vec![];
    if let Some(db) = Db::open(file, false) {
        db.run("SELECT url, title, visit_count, last_visit_time FROM urls WHERE hidden = 0", &[], |l| {
            all.push(Entry {
                url: l.text(0),
                title: l.text(1),
                visits: l.int(2).clamp(1, 1 << 20) as u32,
                last: (l.int(3) / 1_000_000 - EPOCH).max(0) as u64,
            });
        });
    }
    all
}

/// Dossiers des extensions actives venues d'une boutique ; ni thèmes, ni applications, ni modules internes.
fn extensions(profile: &Path, prefs: &[Value; 2]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = vec![];
    for (id, e) in prefs.iter().filter_map(|p| p["extensions"]["settings"].as_object()).flatten() {
        let off = match &e["disable_reasons"] {
            Value::Array(a) => !a.is_empty(),
            v => v.as_i64().unwrap_or(0) != 0,
        };
        let named = id.len() == 32 && id.bytes().all(|b| b.is_ascii_lowercase());
        if !named || off || e["state"].as_i64() == Some(0) || e["location"].as_i64() != Some(1) || out.iter().any(|x| x.0 == *id) {
            continue;
        }
        let newest = std::fs::read_dir(profile.join("Extensions").join(id)).into_iter().flatten().flatten().map(|d| d.path())
            .filter(|d| {
                let m = json(&d.join("manifest.json"));
                m["name"].is_string() && m["theme"].is_null() && m["app"].is_null()
            })
            .max_by_key(|d| version(d));
        out.extend(newest.map(|d| (id.clone(), d)));
    }
    out
}
fn version(dir: &Path) -> Vec<u32> {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.split(['.', '_']).map(|n| n.parse().unwrap_or(0)).collect()
}

fn copy(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        // Signature de la boutique : le moteur refuse ce dossier dans une extension décompressée.
        if top && e.file_name() == "_metadata" {
            continue;
        }
        if e.file_type()?.is_dir() {
            copy(&e.path(), &to.join(e.file_name()), false)?;
        } else {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Copie les extensions qui manquent ; une copie interrompue ne laisse rien de bancal.
pub fn take_extensions(list: &[(String, PathBuf)], root: &Path) -> usize {
    let there: Vec<Value> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|d| json(&d.path().join("manifest.json"))).collect();
    let mut n = 0;
    for (id, dir) in list {
        let key = &json(&dir.join("manifest.json"))["key"];
        let to = root.join(id);
        if to.exists() || (key.is_string() && there.iter().any(|m| m["key"] == *key)) {
            continue;
        }
        let tmp = root.with_file_name("reprise.tmp");
        let _ = std::fs::remove_dir_all(&tmp);
        if copy(dir, &tmp, true).is_ok() && std::fs::rename(&tmp, &to).is_ok() {
            n += 1;
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    n
}

/// Adresse de recherche du moteur choisi, avec `%s`, si elle peut se traduire.
fn engine(url: &str) -> Option<String> {
    if url.starts_with("{google:baseURL}") {
        return Some("https://www.google.com/search?q=%s".into());
    }
    if let Some(e) = crate::settings::ENGINES.iter().find(|e| host(e.1) == host(url)) {
        return Some(e.1.into());
    }
    // Une adresse qui contient déjà un `%` se confondrait avec le repère `%s`.
    let u = url.replace("{searchTerms}", "%s").replace("{inputEncoding}", "UTF-8");
    (u.starts_with("https://") && !url.contains('%') && u.matches("%s").count() == 1 && !u.contains('{')).then_some(u)
}

#[derive(Default)]
pub struct Found {
    pub favs: Vec<(String, String)>,
    pub history: Vec<Entry>,
    pub extensions: Vec<(String, PathBuf)>,
    pub zooms: HashMap<String, f64>,
    /// Réglages qui ont un équivalent ici.
    pub settings: Vec<(&'static str, Value)>,
    pub bar: Option<bool>,
}

pub fn read(profile: &Path) -> Found {
    let prefs = ["Secure Preferences", "Preferences"].map(|f| json(&profile.join(f)));
    let pick = |path: &str| prefs.iter().filter_map(|p| p.pointer(path)).find(|v| !v.is_null());
    let mut f = Found {
        favs: bookmarks(&json(&profile.join("Bookmarks"))),
        history: history(&profile.join("History")),
        extensions: extensions(profile, &prefs),
        bar: pick("/bookmark_bar/show_on_all_tabs").and_then(Value::as_bool),
        ..Default::default()
    };
    if let Some(u) = pick("/default_search_provider_data/template_url_data/url").and_then(Value::as_str).and_then(engine) {
        f.settings.push(("search", u.into()));
    }
    match pick("/session/restore_on_startup").and_then(Value::as_i64) {
        Some(1) => f.settings.push(("restore_tabs", true.into())),
        Some(4 | 5) => f.settings.push(("restore_tabs", false.into())),
        _ => {}
    }
    match pick("/browser/theme/color_scheme").and_then(Value::as_i64) {
        Some(1) => f.settings.push(("theme", "light".into())),
        Some(2) => f.settings.push(("theme", "dark".into())),
        _ => {}
    }
    if let Some(on) = pick("/credentials_enable_service").and_then(Value::as_bool) {
        f.settings.push(("save_passwords", on.into()));
    }
    if let Some(on) = pick("/autofill/profile_enabled").and_then(Value::as_bool) {
        f.settings.push(("autofill", on.into()));
    }
    let zooms = pick("/partition/per_host_zoom_levels").and_then(Value::as_object);
    for (site, z) in zooms.into_iter().flat_map(|p| p.values()).filter_map(Value::as_object).flatten() {
        if let Some(level) = z["zoom_level"].as_f64().or(z.as_f64()) {
            // Un cran de Chromium multiplie la taille par 1,2.
            f.zooms.insert(site.clone(), 1.2f64.powf(level).clamp(0.25, 5.0));
        }
    }
    f
}

impl History {
    /// Ajoute des visites faites ailleurs, sans compter deux fois celles déjà reprises.
    pub fn merge(&mut self, more: Vec<Entry>) -> usize {
        let mut at: HashMap<String, usize> = self.items.iter().enumerate().map(|(i, e)| (e.url.clone(), i)).collect();
        let before = self.items.len();
        for mut e in more {
            if !Self::allowed(&e.url) {
                continue;
            }
            e.title = Self::tidy(&e.title);
            match at.get(&e.url) {
                Some(&i) => {
                    let o = &mut self.items[i];
                    (o.visits, o.last) = (o.visits.max(e.visits), o.last.max(e.last));
                    if o.title.is_empty() {
                        o.title = e.title;
                    }
                }
                None => {
                    at.insert(e.url.clone(), self.items.len());
                    self.items.push(e);
                }
            }
        }
        let new: Vec<u64> = self.items[before..].iter().map(|e| e.last).collect();
        self.sort_and_save();
        // Les plus anciennes ont pu être écartées : seules celles qui restent comptent.
        let oldest = self.items.first().map_or(0, |e| e.last);
        new.iter().filter(|l| **l >= oldest).count()
    }
}

// ---------------------------------------------------------------- mots de passe

#[derive(Debug, PartialEq)]
struct Login {
    url: String,
    realm: String,
    user: String,
    pass: String,
}

/// Lignes d'un fichier CSV, guillemets et retours à la ligne compris.
fn csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                it.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted && it.peek() == Some(&'\n') => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Identifiants d'un export de Brave, Chrome, Edge, Opera, Vivaldi ou Firefox.
fn logins(text: &str) -> Vec<Login> {
    let mut rows = csv(text).into_iter();
    let head: Vec<String> = rows.next().unwrap_or_default().iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |n: &str| head.iter().position(|h| h == n);
    let (Some(u), Some(n), Some(p)) = (col("url"), col("username"), col("password")) else { return vec![] };
    rows.filter_map(|r| {
        let url = r.get(u)?.trim();
        let (scheme, rest) = url.split_once("://").filter(|x| x.0 == "http" || x.0 == "https")?;
        let site = rest.split(['/', '?', '#']).next().filter(|s| !s.is_empty() && !s.contains('@'))?.to_lowercase();
        let pass = r.get(p).filter(|p| !p.is_empty())?.clone();
        let path = rest.split(['?', '#']).next().and_then(|x| x.split_once('/')).map_or("", |x| x.1);
        let realm = format!("{scheme}://{site}/");
        Some(Login { url: format!("{realm}{path}"), realm, user: r.get(n)?.clone(), pass })
    })
    .collect()
}

/// Clé avec laquelle le moteur d'Optimium chiffre ses propres mots de passe, protégée par le compte Windows.
fn key(profile: &Path) -> Option<Vec<u8>> {
    let state = json(&profile.join("Local State"));
    let sealed = base64(state["os_crypt"]["encrypted_key"].as_str()?)?;
    let sealed = sealed.strip_prefix(b"DPAPI")?;
    let from = CRYPT_INTEGER_BLOB { cbData: sealed.len() as u32, pbData: sealed.as_ptr() as _ };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&from, None, None, None, None, 0, &mut to).ok()?;
        let k = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData as _)));
        (k.len() == 32).then_some(k)
    }
}
fn base64(t: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in t.bytes().filter(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        (bits, n) = (bits << 6 | v as u32, n + 6);
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// AES-256-GCM, dans la forme qu'attend Chromium : `v10`, nombre unique, texte chiffré, sceau.
fn seal(key: &[u8], text: &[u8]) -> Option<Vec<u8>> {
    let (mut nonce, mut tag, mut out, mut n) = ([0u8; 12], [0u8; 16], vec![0u8; text.len()], 0);
    unsafe {
        BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok().ok()?;
        let mut k = BCRYPT_KEY_HANDLE::default();
        BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut k, None, key, 0).ok().ok()?;
        let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: 1,
            pbNonce: nonce.as_mut_ptr(),
            cbNonce: 12,
            pbTag: tag.as_mut_ptr(),
            cbTag: 16,
            ..Default::default()
        };
        let r = BCryptEncrypt(k, Some(text), Some(&info as *const _ as _), None, Some(&mut out), &mut n, BCRYPT_FLAGS(0));
        let _ = BCryptDestroyKey(k);
        r.ok().ok()?;
    }
    Some([b"v10".as_slice(), &nonce, &out, &tag].concat())
}

/// Le moteur garde son fichier ouvert : le chemin du CSV est noté ici, et lu au prochain démarrage.
const WAITING: &str = "mots-de-passe.txt";

pub fn plan_passwords(data: &Path, file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| !logins(&t).is_empty())
        && std::fs::write(data.join(WAITING), file.to_string_lossy().as_bytes()).is_ok()
}

/// À appeler avant de lancer le moteur. Renvoie le nombre d'identifiants ajoutés et le fichier lu.
pub fn passwords(data: &Path) -> Option<(usize, PathBuf)> {
    let note = data.join(WAITING);
    let file = PathBuf::from(std::fs::read_to_string(&note).ok()?);
    let _ = std::fs::remove_file(&note);
    let n = std::fs::read_to_string(&file).ok().and_then(|t| add_logins(&data.join(r"profil\EBWebView"), &logins(&t)));
    Some((n.unwrap_or(0), file))
}

fn add_logins(profile: &Path, list: &[Login]) -> Option<usize> {
    let key = key(profile)?;
    let db = Db::open(&profile.join(r"Default\Login Data"), true)?;
    unsafe { sqlite3_busy_timeout(db.0, 500) };
    // L'ancien moteur met un instant à rendre le fichier.
    let start = Instant::now();
    while !db.run("BEGIN EXCLUSIVE", &[], |_| {}) {
        if start.elapsed() > Duration::from_secs(8) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let time = (crate::store::now() as i64 + EPOCH) * 1_000_000;
    let mut n = 0;
    for l in list {
        let mut known = false;
        let args = [Arg::Text(&l.realm), Arg::Text(&l.user)];
        let ok = db.run("SELECT 1 FROM logins WHERE signon_realm = ? AND username_value = ? AND blacklisted_by_user = 0", &args, |_| known = true);
        // Un mot de passe déjà enregistré ici n'est jamais remplacé.
        if !ok || known {
            continue;
        }
        let sealed = seal(&key, l.pass.as_bytes())?;
        let added = db.run(
            "INSERT OR IGNORE INTO logins (origin_url, action_url, username_element, username_value, password_element, \
             password_value, submit_element, signon_realm, date_created, blacklisted_by_user, scheme, password_type, times_used, \
             form_data, display_name, icon_url, federation_url, skip_zero_click, generation_upload_status, possible_username_pairs, \
             date_last_used, date_password_modified) \
             VALUES (?, '', '', ?, '', ?, '', ?, ?, 0, 0, 0, 0, x'', '', '', '', 0, 0, x'', 0, ?)",
            &[Arg::Text(&l.url), Arg::Text(&l.user), Arg::Blob(&sealed), Arg::Text(&l.realm), Arg::Int(time), Arg::Int(time)],
            |_| {},
        );
        n += added as usize;
    }
    db.run("COMMIT", &[], |_| {}).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favoris_chromium() {
        let j = r#"{"roots":{"bookmark_bar":{"children":[{"name":"A","url":"https://a.fr/"},
            {"name":"Dossier","children":[{"name":"","url":"http://b.fr/"},{"name":"x","url":"javascript:alert(1)"}]}]},
            "other":{"children":[{"name":"C","url":"https://c.fr/"}]},"trash":{"children":[{"url":"https://non.fr"}]}}}"#;
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        let u = bookmarks(&serde_json::from_str(j).unwrap());
        assert_eq!(u, [p("https://a.fr/", "A"), p("http://b.fr/", "http://b.fr/"), p("https://c.fr/", "C")]);
        assert!(bookmarks(&Value::Null).is_empty());
    }

    #[test]
    fn fichier_de_mots_de_passe() {
        let t = "\u{feff}name,url,username,password,note\r\na,https://A.fr/login?x=1,moi,\"a,\"\"b\"\"\nc\",\r\n\
                 b,android://x@y/,moi,p,\r\nc,http://b.fr:81,,p2,\r\nd,https://c.fr/,moi,,\r\n";
        let l = |u: &str, r: &str, n: &str, p: &str| Login { url: u.into(), realm: r.into(), user: n.into(), pass: p.into() };
        assert_eq!(logins(t), [
            l("https://a.fr/login", "https://a.fr/", "moi", "a,\"b\"\nc"),
            l("http://b.fr:81/", "http://b.fr:81/", "", "p2"),
        ]);
        assert!(logins("").is_empty() && logins("n'importe quoi\n1,2").is_empty());
    }

    #[test]
    fn moteurs_de_recherche() {
        assert_eq!(engine("{google:baseURL}search?q={searchTerms}&{google:RLZ}").as_deref(), Some("https://www.google.com/search?q=%s"));
        assert_eq!(engine("https://duckduckgo.com/?q={searchTerms}&t=brave").as_deref(), Some("https://duckduckgo.com/?q=%s"));
        assert_eq!(engine("https://x.fr/?a={searchTerms}").as_deref(), Some("https://x.fr/?a=%s"));
        for bad in ["https://x.fr/?a={searchTerms}&b={autre}", "http://x.fr/?q={searchTerms}", "https://x.fr/", "https://x.fr/%41?q={searchTerms}"] {
            assert_eq!(engine(bad), None, "{bad}");
        }
    }

    #[test]
    fn chiffrement() {
        let a = seal(&[7; 32], b"secret").unwrap();
        let b = seal(&[7; 32], b"secret").unwrap();
        assert!(a.starts_with(b"v10") && a.len() == 3 + 12 + 6 + 16 && a != b);
        assert_eq!(base64("RFBBUEkB/w==").unwrap(), b"DPAPI\x01\xff");
    }

    #[test]
    fn historique_repris() {
        let d = std::env::temp_dir().join(format!("optimium reprise é% {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("H"), b"").unwrap();
        let db = Db::open(&d.join("H"), true).unwrap();
        assert!(db.run("CREATE TABLE urls(url, title, visit_count, last_visit_time, hidden)", &[], |_| {}));
        for (u, h) in [("https://a.fr/", 0), ("https://b.fr/", 0), ("https://cache.fr/", 1), ("https://x:y@c.fr/", 0), ("chrome://a", 0)] {
            assert!(db.run("INSERT INTO urls VALUES (?, 'Été', 3, ?, ?)", &[Arg::Text(u), Arg::Int((EPOCH + 1000) * 1_000_000), Arg::Int(h)], |_| {}));
        }
        drop(db);
        let mut h = History::load(d.join("h.tsv"));
        h.visit("https://a.fr/", "Ici", true);
        assert_eq!(h.merge(history(&d.join("H"))), 1);
        assert_eq!(h.merge(history(&d.join("H"))), 0);
        let h = History::load(d.join("h.tsv"));
        assert_eq!(h.items[0], Entry { url: "https://b.fr/".into(), title: "Été".into(), visits: 3, last: 1000 });
        assert!(h.items.len() == 2 && h.items[1].title == "Ici" && h.items[1].last > 1000);
        assert!(history(&d.join("absent")).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
