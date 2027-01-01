//! Tout ce qui parle au moteur WebView2.
use crate::{
    blocker, ext, mark, shortcut,
    state::{Action, cur, post, post_to, window_of},
};
use std::path::{Path, PathBuf};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{Foundation::*, System::Com::{IStream, STREAM_SEEK_SET}, UI::WindowsAndMessaging::IsWindow},
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result},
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

pub fn start(data: &Path) {
    let opts = CoreWebView2EnvironmentOptions::default();
    unsafe {
        opts.set_are_browser_extensions_enabled(true);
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

pub fn create(env: &ICoreWebView2Environment, id: u32) {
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
        if let Err(e) = env.CreateCoreWebView2Controller(cur(), &done) {
            post(Action::Fatal(e.to_string()));
        }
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
                    post(Action::Popup(id, a, d));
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

pub fn clear_history(w: &ICoreWebView2) {
    unsafe {
        if let Ok(p) = w.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()?.cast::<ICoreWebView2Profile2>()) {
            let done = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
            let _ = p.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY, &done);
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
