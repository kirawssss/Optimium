//! Couleur de l'icône : l'aile est reteinte par calcul à partir de l'icône de l'exécutable, reflets compris.
//! Le résultat est gardé à côté des réglages, pour les fenêtres et pour les raccourcis qui lancent Optimium.
use crate::state::*;
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        System::{Com::{StructuredStorage::CreateStreamOnHGlobal, *}, LibraryLoader::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// Vert d'origine de l'aile.
pub const ORIGINAL: u32 = 0x1ADBAA;

/// Remplace le vert de chaque point (BGRA) : part de vert, part de reflet blanc, et le fond qui reste.
fn tint(px: &mut [u8], color: u32) {
    let base = [170.0f32, 219.0, 26.0];
    let to = [color & 255, color >> 8 & 255, color >> 16 & 255].map(|c| c as f32);
    for p in px.chunks_exact_mut(4) {
        let (g, r) = (p[1] as f32, p[2] as f32);
        // Le fond bleu nuit a un peu plus de vert que de rouge : ce n'est pas l'aile.
        let s = ((g - r - 6.0) / (base[1] - base[2] - 6.0)).max(0.0);
        let w = (r - base[2] * s).max(0.0);
        for i in 0..3 {
            let rest = (p[i] as f32 - base[i] * s - w) * (1.0 - s.min(1.0));
            p[i] = (to[i] * s + w + rest).clamp(0.0, 255.0) as u8;
        }
    }
}

fn resource(kind: PCWSTR, id: u16) -> Option<&'static [u8]> {
    unsafe {
        let r = FindResourceW(None, PCWSTR(id as usize as _), kind);
        if r.is_invalid() {
            return None;
        }
        let p = LockResource(LoadResource(None, r).ok()?) as *const u8;
        (!p.is_null()).then(|| std::slice::from_raw_parts(p, SizeofResource(None, r) as usize))
    }
}

fn recolor(wic: &IWICImagingFactory, png: &[u8], color: u32) -> Result<Vec<u8>> {
    unsafe {
        let s = wic.CreateStream()?;
        s.InitializeFromMemory(png)?;
        let f = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let c = wic.CreateFormatConverter()?;
        c.Initialize(&f, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        c.GetSize(&mut w, &mut h)?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        c.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        tint(&mut px, color);
        let out = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let e = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        e.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut f = None;
        e.CreateNewFrame(&mut f, std::ptr::null_mut())?;
        let f = f.ok_or(E_FAIL)?;
        f.Initialize(None)?;
        f.SetSize(w, h)?;
        f.SetPixelFormat(&mut GUID_WICPixelFormat32bppBGRA.clone())?;
        f.WritePixels(h, w * 4, &px)?;
        f.Commit()?;
        e.Commit()?;
        let mut st = STATSTG::default();
        out.Stat(&mut st, STATFLAG_NONAME)?;
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let mut v = vec![0u8; st.cbSize as usize];
        out.Read(v.as_mut_ptr() as _, v.len() as u32, None).ok()?;
        Ok(v)
    }
}

/// Fabrique le fichier .ico complet, à toutes les tailles de l'icône d'origine.
fn build(color: u32) -> Option<Vec<u8>> {
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let group = resource(RT_GROUP_ICON, 1)?;
    let list: Vec<(&[u8], Vec<u8>)> = group[6..]
        .chunks_exact(14)
        .map(|e| Some((&e[..8], recolor(&wic, resource(RT_ICON, u16::from_le_bytes([e[12], e[13]]))?, color).ok()?)))
        .collect::<Option<_>>()?;
    let mut out = group[..6].to_vec();
    let mut at = 6 + 16 * list.len();
    for (head, png) in &list {
        out.extend_from_slice(head);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += png.len();
    }
    list.iter().for_each(|(_, png)| out.extend(png));
    Some(out)
}

/// Fichier de l'icône choisie, créé au besoin ; rien pour l'icône d'origine.
/// La couleur est dans le nom : Windows garde en mémoire l'image d'un chemin déjà vu.
fn file(data: &Path, color: Option<u32>) -> Option<PathBuf> {
    let c = color?;
    let f = data.join(format!("icon-{c:06x}.ico"));
    if !f.is_file() {
        std::fs::write(&f, build(c)?).ok()?;
    }
    Some(f)
}

/// Grande et petite icône des fenêtres.
pub fn load(data: &Path, color: Option<u32>) -> [HICON; 2] {
    let f = file(data, color).map(|f| HSTRING::from(f.as_path()));
    [(SM_CXICON, SM_CYICON), (SM_CXSMICON, SM_CYSMICON)].map(|(x, y)| unsafe {
        let (x, y) = (GetSystemMetrics(x), GetSystemMetrics(y));
        let own = f.as_ref().and_then(|f| LoadImageW(None, f, IMAGE_ICON, x, y, LR_LOADFROMFILE).ok());
        let h = own.or_else(|| LoadImageW(GetModuleHandleW(None).ok().map(Into::into), PCWSTR(1 as _), IMAGE_ICON, x, y, LR_SHARED).ok());
        HICON(h.unwrap_or_default().0)
    })
}

/// Montre la nouvelle couleur partout, sans relancer Optimium.
pub fn changed() {
    let (data, color) = sh(|s| (s.data.clone(), s.config.icon));
    let [big, small] = load(&data, color);
    for (i, h) in windows().into_iter().enumerate() {
        unsafe {
            if i == 0 {
                // Les prochaines fenêtres la prennent aussi.
                SetClassLongPtrW(h, GCLP_HICON, big.0 as isize);
                SetClassLongPtrW(h, GCLP_HICONSM, small.0 as isize);
            }
            SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(big.0 as isize)));
            SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small.0 as isize)));
        }
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let now = file(&data, color);
    for id in [FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserPinned] {
        let Ok(p) = (unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) }) else { continue };
        let dir = PathBuf::from(unsafe { p.to_string() }.unwrap_or_default());
        unsafe { CoTaskMemFree(Some(p.0 as _)) };
        for d in [dir.clone(), dir.join("TaskBar"), dir.join("StartMenu")] {
            relink(&d, &exe, now.as_deref());
        }
    }
    // Les couleurs précédentes ne servent plus à personne.
    for f in std::fs::read_dir(&data).into_iter().flatten().flatten() {
        let n = f.file_name().to_string_lossy().into_owned();
        if n.starts_with("icon-") && n.ends_with(".ico") && now.as_ref() != Some(&f.path()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Donne l'icône aux raccourcis d'un dossier qui lancent cet exécutable, et à eux seuls.
fn relink(dir: &Path, exe: &Path, icon: Option<&Path>) -> usize {
    let same = |a: &Path| a.to_string_lossy().to_lowercase() == exe.to_string_lossy().to_lowercase();
    let links = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path());
    links
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .filter(|f| {
            let edit = || -> Result<bool> {
                unsafe {
                    let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                    let p: IPersistFile = l.cast()?;
                    let name = HSTRING::from(f.as_path());
                    p.Load(&name, STGM_READWRITE)?;
                    let mut b = [0u16; 1024];
                    l.GetPath(&mut b, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
                    let n = b.iter().position(|c| *c == 0).unwrap_or(0);
                    if !same(Path::new(&String::from_utf16_lossy(&b[..n]))) {
                        return Ok(false);
                    }
                    l.SetIconLocation(&HSTRING::from(icon.unwrap_or(exe)), 0)?;
                    p.Save(&name, true)?;
                    SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(name.as_ptr() as _), None);
                    Ok(true)
                }
            };
            edit().unwrap_or(false)
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teinte() {
        // BGRA : vert de l'aile, reflet, fond, transparent.
        let start = [170, 219, 26, 255, 255, 255, 255, 255, 49, 8, 2, 255, 0, 0, 0, 0];
        let mut p = start;
        tint(&mut p, 0xFF6B9D);
        assert_eq!(p, [0x9D, 0x6B, 0xFF, 255, 255, 255, 255, 255, 49, 8, 2, 255, 0, 0, 0, 0]);
        let mut p = start;
        tint(&mut p, ORIGINAL);
        assert_eq!(p, start);
    }

    #[test]
    fn raccourcis() {
        let d = std::env::temp_dir().join(format!("optimium-lnk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (mine, other) = (d.join("Optimium.exe"), d.join("autre.exe"));
        let place = |f: &Path| unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(f), STGM_READ).unwrap();
            let (mut b, mut i) = ([0u16; 1024], 0);
            l.GetIconLocation(&mut b, &mut i).unwrap();
            String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap()])
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            for (n, e) in [("a.lnk", &mine), ("b.lnk", &other)] {
                std::fs::write(e, "").unwrap();
                let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                l.SetPath(&HSTRING::from(e.as_path())).unwrap();
                l.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(d.join(n).as_path()), true).unwrap();
            }
        }
        assert_eq!(relink(&d, &mine, Some(&d.join("x.ico"))), 1);
        assert!(place(&d.join("a.lnk")).ends_with("x.ico") && place(&d.join("b.lnk")).is_empty());
        assert_eq!(relink(&d, &mine, None), 1);
        assert!(place(&d.join("a.lnk")).ends_with("Optimium.exe"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
