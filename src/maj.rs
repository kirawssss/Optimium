//! Mises à jour : la dernière version publiée sur GitHub est téléchargée, contrôlée puis mise en place.
//! L'exécutable en cours est renommé, ce que Windows permet : la nouvelle version sert au prochain lancement.
use serde_json::Value;
use std::{fs, os::windows::process::CommandExt, path::Path, process::Command, thread::sleep, time::Duration};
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

/// Vérifie peu après le lancement puis toutes les six heures ; revient quand une version est en place.
pub fn watch(exe: &Path, data: &Path) {
    sleep(Duration::from_secs(if option_env!("OPTIMIUM_TEST_MAJ").is_some() { 3 } else { 20 }));
    let _ = fs::remove_file(exe.with_extension("ancien.exe"));
    while install(exe, data).is_none() {
        sleep(Duration::from_secs(6 * 3600));
    }
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok());
    let r = [n.next()??, n.next()??, n.next().unwrap_or(Some(0))?];
    n.next().is_none().then_some(r)
}

/// Adresse, taille et empreinte d'une version plus récente que `current`.
fn newer(text: &str, current: &str) -> Option<(String, u64, String)> {
    let v: Value = serde_json::from_str(text).ok()?;
    if numbers(v["tag_name"].as_str()?)? <= numbers(current)? {
        return None;
    }
    let a = v["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?;
    let hash = a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
    Some((a["browser_download_url"].as_str()?.into(), a["size"].as_u64()?, hash))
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

fn install(exe: &Path, data: &Path) -> Option<()> {
    // L'adresse change à chaque fois pour ne pas relire une vieille réponse gardée en cache.
    let text = fetch(&format!("{LATEST}?t={}", crate::store::now()), data)?;
    let (url, size, hash) = newer(&String::from_utf8(text).ok()?, env!("CARGO_PKG_VERSION"))?;
    let bytes = fetch(&url, data).filter(|b| b.len() as u64 == size && sha256(b) == hash)?;

    let (new, old) = (exe.with_extension("nouveau.exe"), exe.with_extension("ancien.exe"));
    let done = fs::write(&new, bytes).is_ok() && starts(&new) && {
        let _ = fs::remove_file(&old);
        fs::rename(exe, &old).is_ok()
            && (fs::rename(&new, exe).is_ok() || {
                let _ = fs::rename(&old, exe);
                false
            })
    };
    if !done {
        let _ = fs::remove_file(&new);
    }
    done.then_some(())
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

    #[test]
    fn versions() {
        let j = |tag: &str, digest: &str| {
            format!(
                r#"{{"tag_name":"{tag}","assets":[{{"name":"Optimium.exe","size":3,"digest":{digest},"browser_download_url":"u"}}]}}"#
            )
        };
        let d = r#""sha256:AB""#;
        assert_eq!(newer(&j("v0.10.0", d), "0.9.3"), Some(("u".into(), 3, "ab".into())));
        assert_eq!(newer(&j("v1.2", d), "1.2.0"), None);
        assert_eq!(newer(&j("v1.1.9", d), "1.2.0"), None);
        assert_eq!(newer(&j("v2.0.0-beta", d), "1.2.0"), None);
        // Sans empreinte publiée, rien n'est installé.
        assert_eq!(newer(&j("v2.0.0", "null"), "1.2.0"), None);
        assert_eq!(newer(r#"{"message":"Not Found"}"#, "1.0.0"), None);
    }

    #[test]
    fn empreinte() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
