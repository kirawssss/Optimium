//! État d'Optimium. Chaque fenêtre a son `App` ; ce qui est commun à toutes vit dans `Shared`.
//! `cur()` désigne la fenêtre en cours de traitement, et `with` donne accès à son état.
use crate::lang::{T, t};
use crate::{config, ext, panel::Page, store, ui::*};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::Instant,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct2D::ID2D1Bitmap, Gdi::InvalidateRect},
    System::Com::IStream,
    UI::WindowsAndMessaging::*,
};

pub const WM_ACTION: u32 = WM_APP + 1;
pub const HISTORY: &str = "optimium:historique";
pub const FAVORITES: &str = "optimium:favoris";
pub const SETTINGS: &str = "optimium:settings";

pub enum Action {
    New(Option<String>),
    NewWindow,
    Private,
    /// Le booléen demande d'ouvrir à l'arrière-plan, comme un clic molette.
    Popup(u32, ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral, bool),
    Close(u32),
    CloseActive,
    CloseWindow,
    Activate(u32),
    /// Montre un onglet où qu'il soit, et sa fenêtre avec lui.
    Show(u32),
    Pin(u32),
    Mute(u32),
    /// L'onglet joue du son, et son coupé ou non.
    Audio(u32, bool, bool),
    Zoom(u32, f64),
    ZoomReset,
    Crashed(u32),
    EngineLost,
    Downloads,
    Find,
    Print,
    ToggleFullscreen,
    ClearData,
    Step(i32),
    /// Ctrl+Tab : onglet suivant dans l'ordre des dernières visites, validé en relâchant Ctrl.
    Turn(i32),
    /// Étiquettes sur les liens de la page.
    Links,
    /// La page d'un onglet est prête à recevoir les étiquettes.
    Hint(u32),
    CopyUrl,
    Undo,
    Nth(usize),
    Reopen,
    Go(String),
    /// Comme `Go`, dans un nouvel onglet.
    GoNew(String),
    /// Suggestion choisie au moment d'Entrée ; le booléen demande un nouvel onglet.
    Take(Box<store::Suggestion>, bool),
    Open(String),
    /// Onglet à sortir dans une nouvelle fenêtre, avec le point saisi dans l'onglet.
    Detach(u32, f32),
    /// Onglet à ranger dans une autre fenêtre, à la position donnée.
    Attach(u32, isize, usize),
    Back,
    Forward,
    Reload,
    FocusAddress,
    LeaveAddress,
    Typing,
    Filter,
    SuggestMove(i32),
    SuggestPick(usize),
    SuggestHide,
    /// Retire de l'historique la suggestion choisie.
    SuggestForget,
    /// Montre les pages ouvertes, de la plus récente à la plus ancienne.
    Recent,
    /// Dans une page native : avance de n lignes, ouvre ou supprime la ligne choisie.
    RowMove(i32),
    RowOpen(bool),
    RowForget,
    Do(crate::touches::Cmd),
    /// Montre les raccourcis dès que les réglages sont ouverts ; le nombre limite l'attente.
    ShowKeys(u8),
    /// F6 : de la page à la barre, et retour.
    Swap,
    /// Décale l'onglet actif.
    Shift(i32),
    ToggleFav,
    ToggleBar,
    EnvReady(ICoreWebView2Environment),
    Fatal(String),
    Ready(u32, ICoreWebView2Controller),
    Url(u32, String),
    Title(u32, String),
    Loading(u32),
    Done(u32, bool),
    History(u32),
    Icon(u32, Option<IStream>),
    Fullscreen(u32, bool),
    Slept(u32),
    ExtReady(ext::Manifest, String),
    Ext(usize),
    PopupReady(ICoreWebView2Controller, String),
    PopupSize(f64, f64),
    /// Ferme la fenêtre d'extension indiquée, si c'est encore elle qui est ouverte.
    PopupClose(isize),
    Menu,
    /// Passe toutes les fenêtres en mode futur, ou en mode classique.
    Mode(bool),
    Esc,
    /// Image d'une page qu'on vient de quitter.
    Shot(u32, Option<IStream>),
    Layout,
    Quit,
    Restart,
    /// Mots de passe repris au démarrage : leur nombre et le fichier lu.
    Passwords(usize, PathBuf),
}

impl Action {
    /// Un onglet peut changer de fenêtre : ses actions le suivent.
    fn tab(&self) -> Option<u32> {
        use Action::*;
        match self {
            Popup(i, ..) | Close(i) | Activate(i) | Show(i) | Pin(i) | Mute(i) | Audio(i, ..) | Zoom(i, _) | Crashed(i) | Detach(i, _) | Attach(i, ..) | Ready(i, _) | Url(i, _)
            | Title(i, _) | Loading(i) | Done(i, _) | History(i) | Icon(i, _) | Fullscreen(i, _) | Slept(i) | Shot(i, _) => Some(*i),
            _ => None,
        }
    }
}

pub struct Tab {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub icon: Option<ID2D1Bitmap>,
    pub ctrl: Option<ICoreWebView2Controller>,
    pub creating: bool,
    pub pending: Option<String>,
    pub opener: Option<(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>,
    pub loading: bool,
    /// La dernière page a bien chargé : elle peut entrer dans l'historique.
    pub good: bool,
    pub recorded: String,
    pub back: bool,
    pub forward: bool,
    pub sleeping: bool,
    pub last_used: Instant,
    /// Dernière fois que l'onglet a été regardé ; rien s'il attend encore à l'arrière-plan.
    pub seen: Option<Instant>,
    /// Sa page porte les étiquettes de liens.
    pub hinted: bool,
    pub zoom: f64,
    pub pinned: bool,
    pub sound: bool,
    pub muted: bool,
    pub crashed: Option<Instant>,
}

impl Tab {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            url: String::new(),
            title: String::new(),
            icon: None,
            ctrl: None,
            creating: false,
            pending: None,
            opener: None,
            loading: false,
            good: false,
            recorded: String::new(),
            back: false,
            forward: false,
            sleeping: false,
            last_used: Instant::now(),
            seen: None,
            hinted: false,
            zoom: 1.0,
            pinned: false,
            sound: false,
            muted: false,
            crashed: None,
        }
    }
    /// Faux pour un nouvel onglet, l'historique et les favoris, dessinés sans moteur web.
    pub fn shows_page(&self) -> bool {
        !self.url.is_empty() && !is_native(&self.url)
    }
    pub fn label(&self) -> &str {
        match self.url.as_str() {
            "" => t(T::NewTab),
            HISTORY => t(T::History),
            FAVORITES => t(T::Favorites),
            SETTINGS => t(T::Settings),
            _ if !self.title.is_empty() => &self.title,
            u => u,
        }
    }
    /// Zoom à signaler, s'il n'est pas de 100 %.
    pub fn zoomed(&self) -> Option<f64> {
        (self.shows_page() && (self.zoom - 1.0).abs() > 0.004).then_some(self.zoom)
    }
    pub fn web(&self) -> Option<ICoreWebView2> {
        unsafe { self.ctrl.as_ref()?.CoreWebView2().ok() }
    }
}

pub fn is_native(url: &str) -> bool {
    url == HISTORY || url == FAVORITES || url == SETTINGS
}

pub struct Ext {
    pub id: String,
    pub man: ext::Manifest,
    pub icon: Option<ID2D1Bitmap>,
}

pub struct Shared {
    pub env: Option<ICoreWebView2Environment>,
    pub painter: Painter,
    pub config: config::Config,
    pub data: PathBuf,
    pub exts: Vec<Ext>,
    pub exts_started: bool,
    pub closed: Vec<String>,
    pub next_id: u32,
    pub history: store::History,
    pub favs: Vec<store::Fav>,
    pub show_bar: bool,
    /// Icônes des sites, par hôte, pour les favoris et les onglets restaurés.
    pub icons: HashMap<String, ID2D1Bitmap>,
    pub dirty: bool,
    pub quitting: bool,
    /// Une nouvelle version est en place, il reste à redémarrer.
    pub updated: bool,
    pub zooms: store::Zooms,
    /// Sites fréquents proposés sur un nouvel onglet.
    pub top: Vec<String>,
    /// État de l'historique quand `top` a été calculé.
    pub top_key: (usize, u64),
    /// Données à effacer dès que le moteur tourne.
    pub to_clear: Option<COREWEBVIEW2_BROWSING_DATA_KINDS>,
    pub lost: Vec<Instant>,
    pub restart: bool,
    /// Lignes supprimées des listes, pour Ctrl+Z.
    pub undo: Vec<Gone>,
}

pub enum Gone {
    Fav(usize, store::Fav),
    Entry(store::Entry),
}
impl Shared {
    /// Retire une page de l'historique en gardant de quoi la remettre.
    pub fn forget(&mut self, url: &str) {
        if let Some(e) = self.history.items.iter().find(|e| e.url == url).cloned() {
            self.keep(Gone::Entry(e));
            self.history.remove(url);
        }
    }
    pub fn keep(&mut self, g: Gone) {
        if self.undo.len() >= 30 {
            self.undo.remove(0);
        }
        self.undo.push(g);
    }
    pub fn layout(&self, a: &App) -> Layout {
        let w = crate::client(a.hwnd).right as f32 / a.scale;
        let favs: Vec<f32> = if self.show_bar { self.favs.iter().map(|f| f.width).collect() } else { vec![] };
        // Les extensions ne suivent pas en navigation privée.
        let mut l = Layout::new(w, a.tabs.len(), a.pins(), if a.private { 0 } else { self.exts.len() }, &favs);
        if a.futur {
            l.bar = a.futur_bar();
        }
        l
    }
    /// Nombre de sites fréquents à montrer.
    pub fn tops(&self) -> usize {
        if self.config.top { self.top.len().min(8) } else { 0 }
    }
    pub fn refresh_top(&mut self) {
        let key = (self.history.items.len(), self.history.items.last().map_or(0, |e| e.last));
        if self.top_key != key {
            self.top_key = key;
            let hidden = &self.config.hidden;
            let all = store::top_sites(&self.history, 10 + hidden.len());
            self.top = all.into_iter().filter(|u| !hidden.iter().any(|h| h == store::bare_host(u))).take(10).collect();
        }
    }
    pub fn favs_changed(&mut self) {
        for f in self.favs.iter_mut().filter(|f| f.width == 0.0) {
            f.width = self.painter.width(&f.title).min(150.0) + 40.0;
        }
        store::save_favs(&self.data.join("favoris.json"), &self.favs);
    }
}

pub struct Drag {
    pub id: u32,
    /// Distance entre le bord gauche de l'onglet et la souris.
    pub grab: f32,
    pub x: f32,
    pub start: (i32, i32),
    pub moving: bool,
}

pub struct App {
    pub hwnd: HWND,
    pub edit: HWND,
    pub search: HWND,
    pub popup: HWND,
    pub popup_ctrl: Option<ICoreWebView2Controller>,
    pub popup_closed: Instant,
    pub popup_ext: usize,
    pub palette: Palette,
    pub private: bool,
    /// Dernier onglet ouvert à l'arrière-plan : le suivant se range après lui.
    pub last_opened: u32,
    pub scale: f32,
    pub tabs: Vec<Tab>,
    pub active: u32,
    pub hover: Hit,
    pub pressed: Hit,
    pub editing: bool,
    pub fullscreen: Option<WINDOWPLACEMENT>,
    pub page: Option<Page>,
    pub list: HWND,
    pub sugg: Vec<store::Suggestion>,
    pub picked: Option<usize>,
    pub typed: String,
    /// Ligne survolée par la souris dans la liste classique ; elle n'est pas choisie pour autant.
    pub over: Option<usize>,
    /// La barre ne cherche que parmi les onglets ouverts.
    pub tabs_only: bool,
    pub hold: Option<crate::tabs::Hold>,
    /// F8 : les liens gardent leurs étiquettes, de page en page, jusqu'au prochain F8.
    pub hints: bool,
    pub completion: Option<(String, String)>,
    pub drag: Option<Drag>,
    /// La fenêtre est déplacée par son unique onglet : elle peut être déposée dans une autre.
    pub tab_move: bool,
    pub drop_at: Option<usize>,
    pub futur: bool,
    /// Scène du mode futur ; absente pendant qu'on s'en sert.
    pub fut: Option<Box<crate::futur::Futur>>,
}
impl App {
    pub fn pins(&self) -> usize {
        self.tabs.iter().take_while(|t| t.pinned).count()
    }
    pub fn active_index(&self) -> usize {
        self.tabs.iter().position(|t| t.id == self.active).unwrap_or(0)
    }
    pub fn tab(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn current(&mut self) -> Option<&mut Tab> {
        let id = self.active;
        self.tab(id)
    }
    /// Suggestion mise en valeur : celle qu'on a choisie, sinon celle que la saisie complète déjà.
    pub fn lit(&self) -> Option<usize> {
        self.picked.or_else(|| {
            if self.tabs_only {
                return (!self.sugg.is_empty()).then_some(0);
            }
            let c = self.completion.as_ref()?;
            self.sugg.iter().position(|g| g.cmd.is_none() && g.url == c.1)
        })
    }
    /// Ne pas appeler depuis `sh` : utiliser alors `Shared::layout`.
    pub fn layout(&self) -> Layout {
        sh(|s| s.layout(self))
    }
}

type Windows = Vec<(isize, Rc<RefCell<App>>)>;
thread_local! {
    static APPS: RefCell<Windows> = const { RefCell::new(vec![]) };
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<(isize, Action)>> = const { RefCell::new(VecDeque::new()) };
    static CUR: Cell<isize> = const { Cell::new(0) };
    /// Fenêtre invisible qui reçoit la file d'actions, quelle que soit la fenêtre concernée.
    pub static HUB: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    /// Dernier appui de la molette dans une page.
    pub static MIDDLE: Cell<Option<Instant>> = const { Cell::new(None) };
    pub static LAST: Cell<isize> = const { Cell::new(0) };
}

pub fn cur() -> HWND {
    HWND(CUR.get() as _)
}

/// Exécute `f` au nom de la fenêtre `h`.
pub fn at<R>(h: HWND, f: impl FnOnce() -> R) -> R {
    let old = CUR.replace(h.0 as isize);
    let r = f();
    CUR.set(old);
    r
}

pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let a = APPS.with(|l| l.borrow().iter().find(|x| x.0 == CUR.get()).map(|x| x.1.clone()))?;
    let mut a = a.try_borrow_mut().ok()?;
    Some(f(&mut a))
}

/// Accès à l'état commun. Jamais imbriqué, et rien ici ne doit relancer la boucle de messages.
pub fn sh<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    SHARED.with(|s| f(s.borrow_mut().as_mut().expect("état commun")))
}
pub fn set_shared(s: Option<Shared>) {
    let old = SHARED.with(|c| std::mem::replace(&mut *c.borrow_mut(), s));
    drop(old);
}
pub fn alive() -> bool {
    SHARED.with(|s| s.try_borrow().map_or(true, |s| s.is_some()))
}

pub fn windows() -> Vec<HWND> {
    APPS.with(|l| l.borrow().iter().map(|x| HWND(x.0 as _)).collect())
}
pub fn add_window(a: App) {
    APPS.with(|l| l.borrow_mut().push((a.hwnd.0 as isize, Rc::new(RefCell::new(a)))));
}
pub fn remove_window(h: HWND) {
    let old = APPS.with(|l| {
        let mut l = l.borrow_mut();
        l.iter().position(|x| x.0 == h.0 as isize).map(|i| l.remove(i))
    });
    drop(old);
}
pub fn normal_windows() -> Vec<HWND> {
    windows().into_iter().filter(|h| at(*h, || with(|a| a.private)) == Some(false)).collect()
}
/// Un moteur du profil normal, s'il y en a un.
pub fn normal_web() -> Option<ICoreWebView2> {
    normal_windows().into_iter().find_map(|h| at(h, || with(|a| a.tabs.iter().find_map(Tab::web))).flatten())
}
pub fn window_of(id: u32) -> Option<HWND> {
    windows().into_iter().find(|h| at(*h, || with(|a| a.tab(id).is_some())) == Some(true))
}

pub fn post(a: Action) {
    post_to(cur(), a);
}
pub fn post_to(h: HWND, a: Action) {
    QUEUE.with(|q| q.borrow_mut().push_back((h.0 as isize, a)));
    unsafe {
        let _ = PostMessageW(Some(HUB.get()), WM_ACTION, WPARAM(0), LPARAM(0));
    }
}
pub fn dispatch() {
    let Some((h, a)) = QUEUE.with(|q| q.borrow_mut().pop_front()) else { return };
    let all = windows();
    let target = a.tab().and_then(window_of).or_else(|| {
        let known = |h: isize| all.iter().copied().find(|w| w.0 as isize == h);
        known(h).or_else(|| known(LAST.get())).or(all.first().copied())
    });
    if let Some(h) = target {
        at(h, || crate::run(a));
    }
}
pub fn clear_queue() {
    let old = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
    drop(old);
}

pub fn redraw() {
    unsafe {
        let _ = InvalidateRect(Some(cur()), None, false);
    }
}
pub fn everywhere(f: impl Fn()) {
    windows().into_iter().for_each(|h| at(h, &f));
}
pub fn dirty() {
    sh(|s| s.dirty = true);
}
