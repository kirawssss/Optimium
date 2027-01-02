//! Tout ce qui parle au moteur WebView2.
use crate::{
    blocker, ext, mark, shortcut,
    state::{Action, MIDDLE, cur, post, post_to, window_of},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::*,
        System::Com::{IStream, STREAM_SEEK_SET, StructuredStorage::CreateStreamOnHGlobal},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::IsWindow},
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

pub fn string(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) if !p.is_null() => take_pwstr(p),
        _ => String::new(),
    }
}

/// Lit tout le flux puis le remet au début.
pub fn read_all(s: &IStream) -> Vec<u8> {
    let (mut all, mut buf) = (vec![], [0u8; 4096]);
    loop {
        let mut n = 0u32;
        let r = unsafe { s.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n)) };
        if r.is_err() || n == 0 || all.len() > 1 << 20 {
            break;
        }
        all.extend_from_slice(&buf[..n as usize]);
    }
    unsafe {
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
    }
    all
}

/// `language` : langue choisie dans les réglages, ou vide pour suivre Windows.
pub fn start(data: &Path, language: &str) {
    let opts = CoreWebView2EnvironmentOptions::default();
    unsafe {
        opts.set_are_browser_extensions_enabled(true);
        // Le moteur nomme le chinois autrement.
        let language = match language {
            "zh-Hans" => "zh-CN",
            "zh-Hant" => "zh-TW",
            l => l,
        };
        if !language.is_empty() {
            opts.set_language(language.into());
        }
        let opts: ICoreWebView2EnvironmentOptions = opts.into();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|r, env| {
            match (r, env) {
                (Ok(()), Some(e)) => post(Action::EnvReady(e)),
                (r, _) => post(Action::Fatal(format!("{r:?}"))),
            }
            Ok(())
        }));
        let dir = HSTRING::from(data.join("profil").as_path());
        if let Err(e) = CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &dir, &opts, &done) {
            post(Action::Fatal(e.to_string()));
        }
    }
}

pub fn navigate(w: &ICoreWebView2, url: &str) -> bool {
    unsafe { w.Navigate(&HSTRING::from(url)).is_ok() }
}

/// `futur` : la page est confiée au compositeur au lieu d'avoir sa propre fenêtre.
pub fn create(env: &ICoreWebView2Environment, id: u32, private: bool, futur: bool) {
    if futur {
        return create_visual(env, id, private);
    }
    let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, c| {
        match (r, c) {
            (Ok(()), Some(c)) => {
                if let Err(e) = unsafe { listen(&c, id) } {
                    post(Action::Fatal(e.to_string()));
                }
                post(Action::Ready(id, c));
            }
            (r, _) => post(Action::Fatal(format!("{r:?}"))),
        }
        Ok(())
    }));
    unsafe {
        // Si le mode privé échoue, on le dit : ne jamais ouvrir la page en mode normal à la place.
        let r = if private {
            env.cast::<ICoreWebView2Environment10>().and_then(|e| {
                let o = e.CreateCoreWebView2ControllerOptions()?;
                o.SetIsInPrivateModeEnabled(true)?;
                e.CreateCoreWebView2ControllerWithOptions(cur(), &o, &done)
            })
        } else {
            env.CreateCoreWebView2Controller(cur(), &done)
        };
        if let Err(e) = r {
            post(Action::Fatal(e.to_string()));
        }
    }
}

fn create_visual(env: &ICoreWebView2Environment, id: u32, private: bool) {
    let done = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(move |r, c| {
        let ready = r.and_then(|_| {
            let v = c.ok_or(windows::core::Error::from(E_FAIL))?;
            let c: ICoreWebView2Controller = v.cast()?;
            unsafe {
                listen(&c, id)?;
                let mut t = 0i64;
                v.add_CursorChanged(
                    &CursorChangedEventHandler::create(Box::new(move |_, _| {
                        if let Some(h) = window_of(id) {
                            crate::state::at(h, crate::futur::cursor_changed);
                        }
                        Ok(())
                    })),
                    &mut t,
                )?;
            }
            Ok(c)
        });
        post(match ready {
            Ok(c) => Action::Ready(id, c),
            Err(e) => Action::Fatal(e.to_string()),
        });
        Ok(())
    }));
    unsafe {
        let r = if private {
            env.cast::<ICoreWebView2Environment10>().and_then(|e| {
                let o = e.CreateCoreWebView2ControllerOptions()?;
                o.SetIsInPrivateModeEnabled(true)?;
                e.CreateCoreWebView2CompositionControllerWithOptions(cur(), &o, &done)
            })
        } else {
            env.cast::<ICoreWebView2Environment3>().and_then(|e| e.CreateCoreWebView2CompositionController(cur(), &done))
        };
        if let Err(e) = r {
            post(Action::Fatal(e.to_string()));
        }
    }
}

/// Photographie la page pour sa carte ; la réponse arrive même en cas d'échec.
pub fn shot(c: &ICoreWebView2Controller, id: u32) {
    let taken = unsafe {
        CreateStreamOnHGlobal(HGLOBAL::default(), true).and_then(|s| {
            let out = s.clone();
            let done = CapturePreviewCompletedHandler::create(Box::new(move |r| {
                let _ = out.Seek(0, STREAM_SEEK_SET, None);
                post(Action::Shot(id, r.is_ok().then_some(out)));
                Ok(())
            }));
            c.CoreWebView2()?.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, &s, &done)
        })
    };
    if taken.is_err() {
        post(Action::Shot(id, None));
    }
}

fn keys(c: &ICoreWebView2Controller, id: u32) -> Result<()> {
    let mut t = 0i64;
    unsafe {
        c.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let (mut kind, mut vk) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0u32);
                a.KeyEventKind(&mut kind)?;
                a.VirtualKey(&mut vk)?;
                let down = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                if down && let Some(x) = shortcut(vk) {
                    a.SetHandled(true)?;
                    // F8 gardé enfoncé ne doit pas faire clignoter les étiquettes.
                    let mut s = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    a.PhysicalKeyStatus(&mut s)?;
                    if matches!(x, Action::Links) && s.WasKeyDown.as_bool() {
                        return Ok(());
                    }
                    post_to(window_of(id).unwrap_or_default(), x);
                }
                Ok(())
            })),
            &mut t,
        )
    }
}

fn new_windows(w: &ICoreWebView2, id: u32) -> Result<()> {
    let mut t = 0i64;
    unsafe {
        w.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    // Gardé par Optimium : la page ouverte reste liée à celle qui l'ouvre (connexions OAuth).
                    a.SetHandled(true)?;
                    let d = a.GetDeferral()?;
                    // Le moteur ne dit pas comment le lien a été ouvert : on regarde Ctrl et la molette.
                    let (ctrl, shift) =
                        (GetAsyncKeyState(VK_CONTROL.0 as i32) < 0, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0);
                    let middle = MIDDLE.take().is_some_and(|t| t.elapsed() < Duration::from_secs(1));
                    post(Action::Popup(id, a, d, (ctrl || middle) && !shift));
                }
                Ok(())
            })),
            &mut t,
        )
    }
}

unsafe fn listen(c: &ICoreWebView2Controller, id: u32) -> Result<()> {
    let mut t = 0i64;
    unsafe {
        keys(c, id)?;
        let w = c.CoreWebView2()?;
        new_windows(&w, id)?;
        c.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |c, _| {
                if let Some(c) = c {
                    post(Action::Zoom(id, zoom(&c)));
                }
                Ok(())
            })),
            &mut t,
        )?;
        w.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                a.ProcessFailedKind(&mut k)?;
                mark(&format!("processus arrêté : {}", k.0));
                match k {
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => post(Action::EngineLost),
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => post(Action::Crashed(id)),
                    // Les autres processus sont relancés par le moteur lui-même.
                    _ => {}
                }
                Ok(())
            })),
            &mut t,
        )?;
        let w8: ICoreWebView2_8 = w.cast()?;
        w8.add_IsDocumentPlayingAudioChanged(
            &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |w, _| sound(w, id))),
            &mut t,
        )?;
        w8.add_IsMutedChanged(&IsMutedChangedEventHandler::create(Box::new(move |w, _| sound(w, id))), &mut t)?;
        w.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    post(Action::Url(id, string(|p| w.Source(p))));
                }
                Ok(())
            })),
            &mut t,
        )?;
        w.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    post(Action::Title(id, string(|p| w.DocumentTitle(p))));
                }
                Ok(())
            })),
            &mut t,
        )?;
        w.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, _| {
                post(Action::Loading(id));
                Ok(())
            })),
            &mut t,
        )?;
        w.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
            &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                post(Action::Hint(id));
                Ok(())
            })),
            &mut t,
        )?;
        w.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |w, a| {
                let mut ok = BOOL(0);
                if let Some(a) = a {
                    a.IsSuccess(&mut ok)?;
                }
                // Deux pages de même titre ne déclenchent pas DocumentTitleChanged : on relit ici.
                if let Some(w) = w {
                    post(Action::Title(id, string(|p| w.DocumentTitle(p))));
                }
                post(Action::Done(id, ok.as_bool()));
                Ok(())
            })),
            &mut t,
        )?;
        w.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                post(Action::History(id));
                Ok(())
            })),
            &mut t,
        )?;
        w.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |w, _| {
                let mut on = BOOL(0);
                if let Some(w) = w {
                    w.ContainsFullScreenElement(&mut on)?;
                }
                post(Action::Fullscreen(id, on.as_bool()));
                Ok(())
            })),
            &mut t,
        )?;
        w.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                post(Action::Close(id));
                Ok(())
            })),
            &mut t,
        )?;
        let w15: ICoreWebView2_15 = w.cast()?;
        w15.add_FaviconChanged(
            &FaviconChangedEventHandler::create(Box::new(move |w, _| {
                let Some(w) = w.and_then(|w| w.cast::<ICoreWebView2_15>().ok()) else { return Ok(()) };
                w.GetFavicon(
                    COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                    &GetFaviconCompletedHandler::create(Box::new(move |_, s| {
                        post(Action::Icon(id, s));
                        Ok(())
                    })),
                )
            })),
            &mut t,
        )?;
    }
    Ok(())
}

fn sound(w: Option<ICoreWebView2>, id: u32) -> Result<()> {
    if let Some(w) = w {
        let w: ICoreWebView2_8 = w.cast()?;
        let (mut on, mut muted) = (BOOL(0), BOOL(0));
        unsafe {
            w.IsDocumentPlayingAudio(&mut on)?;
            w.IsMuted(&mut muted)?;
        }
        post(Action::Audio(id, on.as_bool(), muted.as_bool()));
    }
    Ok(())
}

pub fn mute(w: &ICoreWebView2, on: bool) {
    unsafe {
        let _ = w.cast::<ICoreWebView2_8>().and_then(|w| w.SetIsMuted(on));
    }
}

pub fn zoom(c: &ICoreWebView2Controller) -> f64 {
    let mut z = 1.0;
    unsafe {
        let _ = c.ZoomFactor(&mut z);
    }
    z
}

/// Réglages des mots de passe et des formulaires ; rien n'est retenu en navigation privée.
pub fn settings(w: &ICoreWebView2, passwords: bool, fill: bool) {
    unsafe {
        if let Ok(s) = w.Settings().and_then(|s| s.cast::<ICoreWebView2Settings4>()) {
            let _ = s.SetIsPasswordAutosaveEnabled(passwords);
            let _ = s.SetIsGeneralAutofillEnabled(fill);
        }
    }
}

/// Le bloqueur étant une extension, la navigation privée s'appuie sur la protection du moteur.
pub fn strict(w: &ICoreWebView2, on: bool) {
    unsafe {
        let _ = w.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()?.cast::<ICoreWebView2Profile3>()).and_then(|p| {
            p.SetPreferredTrackingPreventionLevel(if on {
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
            } else {
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE
            })
        });
    }
}

pub fn find(w: &ICoreWebView2) -> Result<()> {
    unsafe {
        let w28: ICoreWebView2_28 = w.cast()?;
        let env: ICoreWebView2Environment15 = w.cast::<ICoreWebView2_2>()?.Environment()?.cast()?;
        let o = env.CreateFindOptions()?;
        w28.Find()?.Start(&o, &FindStartCompletedHandler::create(Box::new(|_| Ok(()))))
    }
}

/// Étiquettes à taper sur les liens visibles. Le script n'existe dans la page que pendant ce mode.
pub fn links(w: &ICoreWebView2, on: bool) {
    let js = HSTRING::from(if on { include_str!("web/liens.js") } else { "window.__op_liens?.off()" });
    unsafe {
        let _ = w.ExecuteScript(&js, &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))));
    }
}

pub fn print(w: &ICoreWebView2) {
    unsafe {
        let _ = w.cast::<ICoreWebView2_16>().and_then(|w| w.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER));
    }
}

pub fn downloads(w: &ICoreWebView2) {
    unsafe {
        let _ = w.cast::<ICoreWebView2_9>().and_then(|w| w.OpenDefaultDownloadDialog());
    }
}

// ---------------------------------------------------------------- données d'un site

fn origin(url: &str) -> String {
    url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/")
}

/// Remet caméra, position, notifications et le reste à « demander » pour ce site.
pub fn reset_permissions(w: &ICoreWebView2, url: &str) -> Result<()> {
    unsafe {
        let p: ICoreWebView2Profile4 = w.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
        let (site, page, p2) = (origin(url), w.clone(), p.clone());
        p.GetNonDefaultPermissionSettings(&GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(
            move |_, list| {
                let Some(l) = list else { return Ok(()) };
                let mut n = 0;
                l.Count(&mut n)?;
                for i in 0..n {
                    let s = l.GetValueAtIndex(i)?;
                    if origin(&string(|p| s.PermissionOrigin(p))) == site {
                        let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
                        s.PermissionKind(&mut k)?;
                        let done = SetPermissionStateCompletedHandler::create(Box::new(|_| Ok(())));
                        p2.SetPermissionState(
                            k, &HSTRING::from(site.as_str()), COREWEBVIEW2_PERMISSION_STATE_DEFAULT, &done,
                        )?;
                    }
                }
                page.Reload()
            },
        )))
    }
}

/// Efface cookies, stockage et cache de ce site seulement, puis recharge la page.
pub fn clear_site(w: &ICoreWebView2, url: &str) -> Result<()> {
    let page = w.clone();
    let args = serde_json::json!({ "origin": origin(url), "storageTypes": "all" }).to_string();
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, _| unsafe { page.Reload() }));
    unsafe { w.CallDevToolsProtocolMethod(w!("Storage.clearDataForOrigin"), &HSTRING::from(args), &done) }
}

pub fn history(w: &ICoreWebView2) -> (bool, bool) {
    let (mut b, mut f) = (BOOL(0), BOOL(0));
    unsafe {
        let _ = w.CanGoBack(&mut b);
        let _ = w.CanGoForward(&mut f);
    }
    (b.as_bool(), f.as_bool())
}

pub fn scheme(w: &ICoreWebView2, dark: bool) {
    unsafe {
        if let Ok(p) = w.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            let _ = p.SetPreferredColorScheme(if dark {
                COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
            } else {
                COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
            });
        }
    }
}

pub fn clear(w: &ICoreWebView2, kinds: COREWEBVIEW2_BROWSING_DATA_KINDS) {
    unsafe {
        if let Ok(p) = w.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()?.cast::<ICoreWebView2Profile2>()) {
            let done = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
            let _ = p.ClearBrowsingData(kinds, &done);
        }
    }
}

// ---------------------------------------------------------------- veille

pub fn memory(c: &ICoreWebView2Controller, low: bool) {
    unsafe {
        if let Ok(w) = c.CoreWebView2().and_then(|w| w.cast::<ICoreWebView2_19>()) {
            let _ = w.SetMemoryUsageTargetLevel(if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            });
        }
    }
}

/// Gèle un onglet caché. L'état de la page est conservé ; un onglet qui joue du son est épargné.
pub fn suspend(c: &ICoreWebView2Controller, id: u32) {
    unsafe {
        let Ok(w) = c.CoreWebView2() else { return };
        let mut audio = BOOL(0);
        if let Ok(w8) = w.cast::<ICoreWebView2_8>() {
            let _ = w8.IsDocumentPlayingAudio(&mut audio);
        }
        if audio.as_bool() {
            return;
        }
        let c = c.clone();
        if let Ok(w3) = w.cast::<ICoreWebView2_3>() {
            let _ = w3.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(move |r, ok| {
                if r.is_ok() && ok {
                    memory(&c, true);
                    post(Action::Slept(id));
                }
                Ok(())
            })));
        }
    }
}

// ---------------------------------------------------------------- extensions

/// Synchronise le profil avec le dossier : ajoute les nouvelles, met à jour, retire les absentes.
/// `installees.json` associe chaque dossier à l'identifiant donné par le moteur.
pub fn load_extensions(w: &ICoreWebView2, data: &Path, block: bool) {
    let mut found = ext::scan(&data.join("extensions"));
    let built_in = if block { blocker::current(data).and_then(|d| ext::read(&d)) } else { None };
    let keep_blocker = built_in.is_some();
    if let Some(mut m) = built_in {
        m.folder = blocker::FOLDER.into();
        found.insert(0, m);
    }
    let index = data.join("installees.json");
    let known: serde_json::Map<String, serde_json::Value> =
        std::fs::read_to_string(&index).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if found.is_empty() && known.is_empty() {
        return;
    }
    let Ok(profile) = (unsafe { w.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()?.cast::<ICoreWebView2Profile7>()) })
    else {
        return;
    };
    let p = profile.clone();
    let done = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| unsafe {
        let mut present = vec![];
        if let Some(l) = list {
            let mut n = 0;
            l.Count(&mut n)?;
            for i in 0..n {
                let e = l.GetValueAtIndex(i)?;
                present.push((string(|p| e.Id(p)), e));
            }
        }
        let mut keep = serde_json::Map::new();
        for m in found {
            let old = &known.get(&m.folder).cloned().unwrap_or_default();
            let id = old["id"].as_str().unwrap_or("").to_string();
            if old["version"] == m.version.as_str() && present.iter().any(|x| x.0 == id) {
                keep.insert(m.folder.clone(), old.clone());
                post(Action::ExtReady(m, id));
            } else {
                add(&p, m, index.clone());
            }
        }
        for (folder, v) in &known {
            if !keep.contains_key(folder)
                && !p_exists(&index, folder)
                && !(folder == blocker::FOLDER && keep_blocker)
                && let Some((_, e)) = present.iter().find(|x| v["id"] == x.0.as_str())
            {
                e.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(()))))?;
            }
        }
        write_index(&index, keep);
        Ok(())
    }));
    unsafe {
        let _ = profile.GetBrowserExtensions(&done);
    }
}

fn p_exists(index: &Path, folder: &str) -> bool {
    index.with_file_name("extensions").join(folder).join("manifest.json").exists()
}

fn write_index(index: &Path, m: serde_json::Map<String, serde_json::Value>) {
    let _ = std::fs::write(index, serde_json::Value::Object(m).to_string());
}

fn add(p: &ICoreWebView2Profile7, m: ext::Manifest, index: PathBuf) {
    let dir = HSTRING::from(m.dir.as_path());
    let done = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, e| {
        match (r, e) {
            (Ok(()), Some(e)) => {
                let id = string(|p| unsafe { e.Id(p) });
                let mut all: serde_json::Map<_, _> =
                    std::fs::read_to_string(&index).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
                all.insert(m.folder.clone(), serde_json::json!({ "id": id, "version": m.version }));
                write_index(&index, all);
                post(Action::ExtReady(m, id));
            }
            (r, _) => mark(&format!("extension refusée : {} {r:?}", m.name)),
        }
        Ok(())
    }));
    unsafe {
        let _ = p.AddBrowserExtension(&dir, &done);
    }
}

/// Mesure le contenu de la fenêtre d'extension pour l'ajuster, comme le fait Chrome.
const MEASURE: &str = r#"(() => {
  if (window !== top) return;
  let last = '';
  const send = () => {
    const b = document.body, d = document.documentElement;
    if (!b) return;
    const keep = d.style.width; d.style.width = 'max-content';
    const s = getComputedStyle(b), r = b.getBoundingClientRect();
    const w = Math.ceil(Math.max(r.width + parseFloat(s.marginLeft) + parseFloat(s.marginRight), 25));
    d.style.width = keep;
    const h = Math.ceil(Math.max(b.getBoundingClientRect().height + parseFloat(s.marginTop) + parseFloat(s.marginBottom), b.scrollHeight));
    const v = w + ',' + h;
    if (v !== last) { last = v; chrome.webview.postMessage(v); }
  };
  addEventListener('load', () => {
    send(); setTimeout(send, 60); setTimeout(send, 250);
    new ResizeObserver(send).observe(document.body);
    new MutationObserver(send).observe(document.body, {childList: true, subtree: true, attributes: true});
  });
})()"#;

/// WebView2 voit chaque onglet comme une fenêtre séparée : sans ce relais, une extension qui demande
/// l'onglet actif reçoit sa propre fenêtre. On lui répond avec l'onglet affiché par Optimium.
const ACTIVE_TAB: &str = r#"(() => {
  const T = globalThis.chrome?.tabs;
  if (!T || location.protocol !== 'chrome-extension:') return;
  const url = __URL__, real = T.query.bind(T);
  const query = async q => {
    const here = q.active || q.currentWindow || q.lastFocusedWindow || q.windowId === chrome.windows?.WINDOW_ID_CURRENT;
    if (!here) return real(q);
    const {active, currentWindow, lastFocusedWindow, highlighted, windowId, ...rest} = q;
    const all = (await real(rest)).filter(t => !t.url?.startsWith(location.origin + location.pathname));
    if (!active && !highlighted) return all;
    const hit = all.find(t => t.url === url || t.pendingUrl === url);
    return hit ? [hit] : [];
  };
  T.query = (q, cb) => { const p = query(q || {}); if (cb) { p.then(cb); return; } return p; };
})();"#;

pub fn create_popup(env: &ICoreWebView2Environment, hwnd: HWND, url: String, tab_url: String, tab: u32) {
    let own = cur();
    let raw = hwnd.0 as isize;
    let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, c| unsafe {
        let Some(c) = c else {
            mark(&format!("fenêtre d'extension : {r:?}"));
            post_to(own, Action::PopupClose(raw));
            return Ok(());
        };
        if !IsWindow(Some(HWND(raw as _))).as_bool() {
            return c.Close();
        }
        let w = c.CoreWebView2()?;
        new_windows(&w, tab)?;
        let mut t = 0i64;
        w.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let s = string(|p| a.TryGetWebMessageAsString(p));
                    if let Some((Ok(w), Ok(h))) = s.split_once(',').map(|(a, b)| (a.parse(), b.parse())) {
                        post_to(own, Action::PopupSize(w, h));
                    }
                }
                Ok(())
            })),
            &mut t,
        )?;
        w.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                post_to(own, Action::PopupClose(raw));
                Ok(())
            })),
            &mut t,
        )?;
        c.SetBounds(RECT { left: 0, top: 0, right: 800, bottom: 600 })?;
        c.SetIsVisible(true)?;
        let url = url.clone();
        w.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(ACTIVE_TAB.replace("__URL__", &serde_json::json!(tab_url).to_string()) + MEASURE),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
                post_to(own, Action::PopupReady(c, url));
                Ok(())
            })),
        )
    }));
    unsafe {
        if env.CreateCoreWebView2Controller(hwnd, &done).is_err() {
            post_to(own, Action::PopupClose(raw));
        }
    }
}
