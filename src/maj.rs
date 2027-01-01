//! Mises à jour : la dernière version publiée sur GitHub est téléchargée et contrôlée en arrière-plan, puis
//! proposée. Rien n'est remplacé sans accord : `install` n'est appelé qu'après un clic, à la fermeture.
use serde_json::Value;
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command, sync::Mutex, thread::sleep, time::Duration};
use windows::{
    Win32::{
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        System::Com::Urlmon::URLDownloadToFileW,
    },
    core::HSTRING,
};

const LATEST: &str = match option_env!("OPTIMIUM_TEST_MAJ") {
    Some(u) => u,
    None => "https://api.github.com/repos/kirawssss/Optimium/releases/latest",
};
const ASSET: &str = "Optimium.exe";
/// Argument auquel une version saine répond par `ALIVE`, sans rien ouvrir.
pub const CHECK: &str = "--controle";
pub const ALIVE: i32 = 119;
/// Argument donné à la nouvelle version quand on redémarre pour l'installer.
pub const RESUME: &str = "--reprise";

/// Les copies de travail, lancées avec d'autres données, ne se remplacent jamais.
pub fn allowed() -> bool {
    option_env!("OPTIMIUM_TEST_MAJ").is_some() || std::env::var_os("OPTIMIUM_DONNEES").is_none()
}

/// Version téléchargée et contrôlée, prête à être installée.
pub struct Offer {
    pub version: String,
    pub notes: String,
    hash: String,
}
pub static READY: Mutex<Option<Offer>> = Mutex::new(None);

/// Vérifie peu après le lancement puis toutes les six heures ; revient quand une version est prête.
pub fn watch(exe: &Path, data: &Path) {
    sleep(Duration::from_secs(if option_env!("OPTIMIUM_TEST_MAJ").is_some() { 3 } else { 20 }));
    let _ = fs::remove_file(exe.with_extension("ancien.exe"));
    while prepare(exe, data).is_none() {
        sleep(Duration::from_secs(6 * 3600));
    }
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok());
    let r = [n.next()??, n.next()??, n.next().unwrap_or(Some(0))?];
    n.next().is_none().then_some(r)
}

/// Adresse, taille et description d'une version plus récente que `current`.
fn newer(text: &str, current: &str) -> Option<(String, u64, Offer)> {
    let v: Value = serde_json::from_str(text).ok()?;
    if numbers(v["tag_name"].as_str()?)? <= numbers(current)? {
        return None;
    }
    let a = v["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?;
    let hash = a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
    let version = v["tag_name"].as_str()?.trim_start_matches(['v', 'V']).to_string();
    let offer = Offer { version, notes: plain(v["body"].as_str().unwrap_or_default()), hash };
    Some((a["browser_download_url"].as_str()?.into(), a["size"].as_u64()?, offer))
}

fn sha256(b: &[u8]) -> String {
    let mut h = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut h) };
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn fetch(url: &str, data: &Path) -> Option<Vec<u8>> {
    let tmp = data.join("maj.tmp");
    let r = unsafe { URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(tmp.as_path()), 0, None) };
    let b = fs::read(&tmp).ok().filter(|_| r.is_ok());
    let _ = fs::remove_file(&tmp);
    b
}

/// Notes de version sans leur mise en forme, en quelques lignes.
fn plain(notes: &str) -> String {
    let lines = notes.lines().map(|l| {
        let l = l.trim().replace(['*', '`', '#'], "");
        l.strip_prefix("- ").map_or(l.trim().to_string(), |l| format!("• {}", l.trim()))
    });
    lines.filter(|l| !l.is_empty()).take(6).collect::<Vec<_>>().join("\n")
}

/// Télécharge et contrôle la dernière version, sans rien installer.
fn prepare(exe: &Path, data: &Path) -> Option<()> {
    // L'adresse change à chaque fois pour ne pas relire une vieille réponse gardée en cache.
    let text = fetch(&format!("{LATEST}?t={}", crate::store::now()), data)?;
    let (url, size, offer) = newer(&String::from_utf8(text).ok()?, env!("CARGO_PKG_VERSION"))?;
    let new = exe.with_extension("nouveau.exe");
    let good = |b: &Vec<u8>| b.len() as u64 == size && sha256(b) == offer.hash;
    // Déjà téléchargée mais remise à plus tard : inutile de recommencer.
    if !fs::read(&new).is_ok_and(|b| good(&b)) {
        let bytes = fetch(&url, data).filter(good)?;
        fs::write(&new, bytes).ok()?;
    }
    if !starts(&new) {
        let _ = fs::remove_file(&new);
        return None;
    }
    *READY.lock().ok()? = Some(offer);
    Some(())
}

/// Met la version prête en place ; en cas d'échec, celle qui tournait reste là.
/// L'exécutable en cours est renommé, ce que Windows permet.
/// La mise à jour prête attendra le prochain lancement.
pub fn forget() {
    if let Ok(mut r) = READY.lock() {
        *r = None;
    }
}

pub fn install(exe: &Path) -> bool {
    let Some(offer) = READY.lock().ok().and_then(|mut r| r.take()) else { return false };
    let (new, old) = (exe.with_extension("nouveau.exe"), exe.with_extension("ancien.exe"));
    if !fs::read(&new).is_ok_and(|b| sha256(&b) == offer.hash) {
        return false;
    }
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).is_ok()
        && (fs::rename(&new, exe).is_ok() || {
            let _ = fs::rename(&old, exe);
            false
        })
}

/// La nouvelle version démarre-t-elle sur ce PC ?
fn starts(exe: &Path) -> bool {
    let Ok(mut c) = Command::new(exe).arg(CHECK).creation_flags(0x0800_0000).spawn() else { return false };
    for _ in 0..100 {
        match c.try_wait() {
            Ok(Some(s)) => return s.code() == Some(ALIVE),
            _ => sleep(Duration::from_millis(100)),
        }
    }
    let _ = c.kill();
    let _ = c.wait();
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, current: &str) -> Option<(String, u64, String, String)> {
        newer(text, current).map(|(u, n, o)| (u, n, o.version, o.hash))
    }

    #[test]
    fn notes_de_version() {
        assert_eq!(plain("## New\r\n\r\n- **Fast** tabs\n- `Ctrl+T`\n"), "New\n• Fast tabs\n• Ctrl+T");
        assert_eq!(plain(&"x\n".repeat(20)).lines().count(), 6);
    }

    #[test]
    fn installation_seulement_si_intacte() {
        let d = std::env::temp_dir().join(format!("optimium-maj-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let exe = d.join("Optimium.exe");
        let offer = |b: &[u8]| Some(Offer { version: "9.0.0".into(), notes: String::new(), hash: sha256(b) });
        fs::write(&exe, "ancienne").unwrap();
        fs::write(exe.with_extension("nouveau.exe"), "abimee").unwrap();
        *READY.lock().unwrap() = offer(b"nouvelle");
        assert!(!install(&exe) && fs::read(&exe).unwrap() == b"ancienne");
        fs::write(exe.with_extension("nouveau.exe"), "nouvelle").unwrap();
        // Sans accord, rien ne bouge.
        assert!(!install(&exe) && fs::read(&exe).unwrap() == b"ancienne");
        *READY.lock().unwrap() = offer(b"nouvelle");
        assert!(install(&exe) && fs::read(&exe).unwrap() == b"nouvelle");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn versions() {
        let j = |tag: &str, digest: &str| {
            format!(
                r#"{{"tag_name":"{tag}","assets":[{{"name":"Optimium.exe","size":3,"digest":{digest},"browser_download_url":"u"}}]}}"#
            )
        };
        let d = r#""sha256:AB""#;
        assert_eq!(found(&j("v0.10.0", d), "0.9.3"), Some(("u".into(), 3, "0.10.0".into(), "ab".into())));
        assert_eq!(found(&j("v1.2", d), "1.2.0"), None);
        assert_eq!(found(&j("v1.1.9", d), "1.2.0"), None);
        assert_eq!(found(&j("v2.0.0-beta", d), "1.2.0"), None);
        // Sans empreinte publiée, rien n'est installé.
        assert_eq!(found(&j("v2.0.0", "null"), "1.2.0"), None);
        assert_eq!(found(r#"{"message":"Not Found"}"#, "1.0.0"), None);
    }

    #[test]
    fn empreinte() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
