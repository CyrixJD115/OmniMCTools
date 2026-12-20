//! `omt-gui` — OmniMCTools desktop application (Iced 0.14).
//!
//! Frame: top bar + collapsible side rail + page + status bar (`shell`).
//! Pages: Home dashboard, the Worlds library (filters, search syntax),
//! tool landing pages (Map Viewer, NBT Editor, Converter, Pruner), open
//! world sessions and NBT file tabs, Settings, Extensions. Editors work on
//! a workspace copy (Save / Save As / Close); the Map Viewer opens worlds
//! in place, read-only. This module owns state and routes messages.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod addons_view;
mod appearance;
mod assets;
mod console_view;
mod converter;
mod dictionary;
mod diagnostic;
mod editor;
mod editor_actions;
mod editor_view;
mod ext_tools;
mod ext_ui;
mod extensions;
mod filter;
mod frame;
mod handlers;
mod home;
mod ldb_view;
mod library;
mod locator;
mod mapconfig;
mod mapdata;
mod maplook;
mod maprail;
mod maptile;
mod mapview;
mod mojang;
mod mapview_overlay;
mod panelui;
mod chunkread;
mod nbt_session;
mod pruner;
mod presence;
mod rows;
mod session;
mod settings;
mod settings_view;
mod shell;
mod sources;
mod standalone;
mod style;
mod tabs;
mod textures;
mod viewer;
mod viewer_ext;
mod viewer_highlight;
mod viewer_info;
mod viewer_iso;
mod viewer_isotiles;
mod viewer_inspect;
mod viewer_presets;
mod viewer_rules;
mod viewer_3d;
mod viewer_3d_ctl;
mod viewer_3d_input;
mod viewer_blocks;
mod viewer_export;
mod viewer_tex;
mod viewer_types;
mod viewer_view;
mod viewer_web;
mod world_edit;
mod world_edit_3d;
mod world_edit_view;
mod world_settings;
mod worlds;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Element, Length, Subscription, Task};
use omt_script::Manager;

use converter::{ConvMsg, ConverterState};
use editor::EditorMsg;
use standalone::{HexMsg, StandaloneTab};
use extensions::ExtMsg;
use library::{LibMsg, Library};
use nbt_session::{NbtMsg, NbtSession};
use pruner::{PrunerMsg, PrunerState};
use session::{App, WorldSession, blocking};
use settings::Settings;
use settings_view::SettingsMsg;

use viewer::{ViewerMsg, ViewerState};

fn main() -> iced::Result {
    let settings = Settings::load();
    let decorations = !settings.frameless;
    iced::application(move || OmniMCTools::new(settings.clone()), OmniMCTools::step, OmniMCTools::view)
        .title(OmniMCTools::title)
        .theme(|_s: &OmniMCTools| style::omnitheme())
        .scale_factor(OmniMCTools::display_scale)
        .subscription(OmniMCTools::subscription)
        .window(iced::window::Settings { size: iced::Size::new(1440.0, 900.0), min_size: Some(iced::Size::new(960.0, 600.0)), icon: app_icon(), decorations, exit_on_close_request: false, ..Default::default() })
        .run()
}

fn app_icon() -> Option<iced::window::Icon> {
    let img = omt_art::app_icon(64);
    iced::window::icon::from_rgba(img.rgba, img.w, img.h).ok()
}

/// Session payload carried through messages (sessions are not `Clone`).
type Slot<T> = Arc<Mutex<Option<T>>>;

fn slot<T>(v: T) -> Slot<T> {
    Arc::new(Mutex::new(Some(v)))
}

fn take<T>(s: &Slot<T>) -> Option<T> {
    s.lock().ok().and_then(|mut g| g.take())
}

/// Every navigable page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Console,
    Home,
    Library,
    Tool(App),
    Settings,
    Extensions,
    Doc(usize),
    Session(usize),
    /// An extension tool tab (by tool uid).
    ExtTool(u64),
}

#[derive(Debug, Clone)]
pub enum Message {
    Window(frame::WindowMsg),
    CycleTab(bool),
    CloseTab,
    Nav(Page),
    ToggleRail,
    SetTheme(style::ThemeKind),
    GlobalSearch(String),
    Lib(LibMsg),
    LibraryLauncher(sources::Launcher),
    Tex(appearance::TexMsg),
    Rescan,
    Scanned(Vec<worlds::WorldEntry>),
    OpenWorld(App, PathBuf),
    BrowseFolder(App),
    BrowseArchive(App),
    Picked(App, Option<PathBuf>),
    SessionOpened(App, PathBuf, Result<Slot<WorldSession>, String>),
    OpenSettings,
    ConsoleReady(Result<Slot<console_view::Preview>, String>),
    CopyConsole,
    CopyCatalog,
    Recoveries(Result<Vec<PathBuf>, String>),
    Ext(ExtMsg),
    ExtTool(ext_tools::ExtToolMsg),
    Settings(SettingsMsg),
    // Standalone NBT files
    PickFile,
    FilePicked(Option<PathBuf>),
    CloseDoc(usize),
    Doc(usize, EditorMsg),
    Hex(usize, HexMsg),
    DocReply(u64, EditorMsg),
    SessionReply(u64, Box<Message>),
    // World sessions
    Nbt(usize, NbtMsg),
    Prune(usize, PrunerMsg),
    Conv(usize, ConvMsg),
    View(usize, ViewerMsg),
    Edit(usize, world_edit::EditMsg),
    SaveSession(usize),
    SaveAsSession(usize),
    SaveAsPicked(usize, Option<PathBuf>),
    SessionSaved(usize, Slot<WorldSession>, Result<String, String>),
    CloseSession(usize),
    // Hotkeys
    FocusSearch,
    HotkeyUndo,
    HotkeyRedo,
    HotkeySave,
    /// Map Viewer keyboard navigation (arrows pan, +/− zoom, * reset, Ctrl+G).
    ViewerKey(crate::viewer::ViewerKey),
}

enum Ui {
    Nbt(Box<NbtSession>),
    Pruner(Box<PrunerState>),
    Converter(Box<ConverterState>),
    Viewer(Box<ViewerState>),
    Editor(Box<world_edit::EditorState>),
}

struct SessionTab {
    uid: u64,
    /// Retain both paths while the background saver owns the session.
    paths: tabs::WorldPaths,
    /// `None` while a background save holds the session.
    sess: Option<WorldSession>,
    ui: Ui,
    title: String,
    app: App,
    busy: Option<String>,
    confirm_close: bool,
}

struct OmniMCTools {
    presence: Option<presence::Presence>,
    settings: Settings,
    settings_draft: Settings,
    recoveries: Vec<PathBuf>,
    console: Option<console_view::Preview>,
    /// App-wide Lua extension host state (see `omt-script`).
    ext: Arc<Manager>,
    /// Extension tools: discovered + open tabs.
    hub: ext_tools::ExtHub,
    ext_status: String,
    worlds: Vec<worlds::WorldEntry>,
    library: Library,
    scanning: bool,
    opening: bool,
    opening_write: Option<PathBuf>,
    docs: Vec<StandaloneTab>,
    sessions: Vec<SessionTab>,
    screen: Page,
    status: String,
    tex: appearance::TexState,
}

impl OmniMCTools {
    fn initial_state(settings: Settings, ext_root: PathBuf) -> Self {
        let app = Self {
            presence: None,
            settings_draft: settings.clone(),
            recoveries: Vec::new(),
            console: None,
            ext: Arc::new(Manager::open(ext_root)),
            hub: Default::default(),
            ext_status: String::new(),
            settings,
            worlds: Vec::new(),
            library: Library::default(),
            scanning: false,
            opening: false,
            opening_write: None,
            docs: Vec::new(),
            sessions: Vec::new(),
            screen: Page::Home,
            status: "Ready".into(),
            tex: appearance::TexState::default(),
        };
        app.ext.set_master(app.settings.extensions);
        app
    }

    fn new(settings: Settings) -> (Self, Task<Message>) {
        style::set_theme(settings.theme);
        mapdata::set_config(settings.map_config());
        let ext_root = settings::config_dir().join("extensions");
        let mut app = Self::initial_state(settings, ext_root);
        // `omt-gui [FILE…]` opens each path as a document tab;
        // `omt-gui --app map|nbt|pruner|converter WORLD` opens a world;
        // `omt-gui --page worlds|settings|extensions|map|…` opens a page.
        let mut args = std::env::args_os().skip(1);
        let mut launch = None;
        while let Some(arg) = args.next() {
            if arg == "--app" {
                let kind = match args.next().and_then(|a| a.into_string().ok()).as_deref() {
                    Some("map" | "viewer") => App::MapViewer,
                    Some("edit" | "editor") => App::WorldEditor,
                    Some("nbt") => App::NbtEditor,
                    Some("pruner") => App::Pruner,
                    Some("converter") => App::Converter,
                    other => {
                        app.status = format!("--app expects map, editor, nbt, pruner or converter (got {other:?})");
                        continue;
                    }
                };
                if let Some(world) = args.next() {
                    launch = Some((kind, PathBuf::from(world)));
                }
                continue;
            }
            if arg == "--extensions" {
                app.screen = Page::Extensions;
                continue;
            }
            if arg == "--page" {
                app.screen = match args.next().and_then(|a| a.into_string().ok()).as_deref() {
                    Some("worlds" | "library") => Page::Library,
                    Some("settings") => Page::Settings,
                    Some("extensions") => Page::Extensions,
                    Some("map") => Page::Tool(App::MapViewer),
                    Some("editor") => Page::Tool(App::WorldEditor),
                    Some("nbt") => Page::Tool(App::NbtEditor),
                    Some("converter") => Page::Tool(App::Converter),
                    Some("pruner") => Page::Tool(App::Pruner),
                    _ => Page::Home,
                };
                continue;
            }
            app.open_document(PathBuf::from(arg));
        }
        let scan = Task::batch([app.rescan(), app.check_recovery()]);
        let tex = Task::batch([app.load_textures(), crate::addons_view::debug_import()]);
        let open = match launch {
            Some((kind, world)) => app.open_session(kind, world),
            None => Task::none(),
        };
        (app, Task::batch([scan, tex, open]))
    }

    fn title(&self) -> String {
        let t = match self.screen {
            Page::Doc(i) => self.docs.get(i).map(|d| d.title().clone()),
            Page::Session(i) => self.sessions.get(i).map(|s| format!("{} — {}", s.title, s.app.name())),
            Page::Console => Some("Console save".into()),
            Page::Settings => Some("Settings".into()),
            Page::Extensions => Some("Extensions".into()),
            Page::ExtTool(uid) => self.hub.tool(uid).map(|t| t.title.clone()),
            Page::Library => Some("Worlds".into()),
            Page::Tool(a) => Some(a.name().into()),
            Page::Home => None,
        };
        match t {
            Some(t) => format!("{t} — OmniMCTools"),
            None => "OmniMCTools".into(),
        }
    }

    fn check_recovery(&self) -> Task<Message> {
        let base = self.settings.workspace_base();
        Task::perform(blocking(move || {
            omt_world::workspace::recoverable(&base).map_err(|e| e.to_string())
        }), Message::Recoveries)
    }

    fn rescan(&mut self) -> Task<Message> {
        self.scanning = true;
        let roots = worlds::scan_roots(&self.settings);
        Task::perform(blocking(move || worlds::discover(&roots)), Message::Scanned)
    }

    fn display_scale(&self) -> f32 {
        // Preview draft changes while Settings is visible. Keep Save
        // enabled and revert to the applied scale when navigating away.
        if self.screen == Page::Settings { self.settings_draft.scale_factor } else { self.settings.scale_factor }
    }

    fn save_settings(&mut self) {
        // Keep the Settings page draft in step with changes made elsewhere.
        self.settings_draft.sync_live_preferences(&self.settings);
        if let Err(e) = self.settings.save() {
            self.status = format!("could not save settings: {e}");
        }
    }

    fn open_session(&mut self, app: App, path: PathBuf) -> Task<Message> {
        if self.opening {
            return Task::none();
        }
        if omt_world::console::is_3ds(&path) || omt_world::console::is_wii_u(&path) {
            self.opening = true;
            self.status = "Reading console save…".into();
            return Task::perform(blocking(move || console_view::Preview::load(&path).map(slot)), Message::ConsoleReady);
        }
        if !self.reserve_world(app, &path) {
            return Task::none();
        }
        self.opening = true;
        self.status = if app.read_only() { format!("opening {} in the {}…", path.display(), app.name()) } else { format!("copying {} into a workspace for the {}…", path.display(), app.name()) };
        let base = self.settings.workspace_base();
        let p2 = path.clone();
        Task::perform(blocking(move || WorldSession::open(app, &p2, &base).map(slot)), move |r| Message::SessionOpened(app, path.clone(), r))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Window(m) => return self.handle_window(m),
            Message::CycleTab(reverse) => {
                if let Some(page) = self.next_tab(reverse) {
                    return self.update(Message::Nav(page));
                }
            }
            Message::CloseTab => {
                if let Some(close) = tabs::close(self.screen) {
                    return self.update(close);
                }
            }
            Message::Nav(p) => {
                if let Page::Session(i) = self.screen && let Some(tab) = self.sessions.get_mut(i) {
                    tab.confirm_close = false;
                }
                if p == Page::Settings {
                    if self.screen != Page::Settings {
                        self.settings_draft = self.settings.clone();
                    }
                    self.screen = p;
                    return self.check_recovery();
                }
                if p == Page::Extensions {
                    self.ext.reload();
                    self.ext_status.clear();
                }
                self.screen = p;
            }
            Message::ToggleRail => {
                self.settings.rail_collapsed = !self.settings.rail_collapsed;
                self.save_settings();
            }
            Message::SetTheme(t) => {
                self.settings.theme = t;
                self.settings_draft.theme = t;
                style::set_theme(t);
                self.save_settings();
            }
            Message::GlobalSearch(q) => {
                self.library.update(LibMsg::Query(q), &mut self.settings);
                self.library.refresh(&self.worlds, &self.settings);
                if !matches!(self.screen, Page::Library | Page::Tool(_)) {
                    self.screen = Page::Library;
                }
            }
            Message::Lib(LibMsg::PickCover(world)) => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new().set_title("Choose a cover image").add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"]).pick_file().await.map(|h| h.path().to_path_buf())
                    },
                    move |p| match p {
                        Some(img) => Message::Lib(LibMsg::SetCover(world.clone(), Some(img))),
                        None => Message::Picked(App::MapViewer, None),
                    },
                );
            }
            Message::Lib(m) => {
                if self.library.update(m, &mut self.settings) {
                    self.save_settings();
                }
                self.library.refresh(&self.worlds, &self.settings);
            }
            Message::LibraryLauncher(l) => {
                self.library.facets = filter::Facets::default();
                self.library.facets.launchers.insert(l);
                self.library.show_filters = true;
                self.library.refresh(&self.worlds, &self.settings);
                self.screen = Page::Library;
            }
            Message::Tex(m) => return self.on_tex(m),
            Message::Rescan => return self.rescan(),
            Message::Scanned(w) => {
                self.scanning = false;
                let launchers = w.iter().map(|e| e.launcher).collect::<std::collections::BTreeSet<_>>().len();
                self.status = format!("{} world(s) found across {launchers} launcher(s)", w.len());
                self.worlds = w;
                self.library.refresh(&self.worlds, &self.settings);
            }
            Message::ConsoleReady(result) => {
                self.opening = false;
                match result {
                    Ok(value) => {
                        self.console = take(&value);
                        self.screen = Page::Console;
                        self.status = "Console save opened read-only".into();
                    }
                    Err(e) => self.status = e,
                }
            }
            Message::CopyCatalog => {
                self.ext_status = "Copied the project catalog link".into();
                return iced::clipboard::write(omt_extensions::builtin::CATALOG_URL.to_owned());
            }
            Message::CopyConsole => {
                if let Some(value) = self.console.as_ref().and_then(|p| p.snbt.clone()) {
                    self.status = "Copied level.dat as SNBT".into();
                    return iced::clipboard::write(value);
                }
            }
            Message::OpenWorld(app, p) => return self.open_session(app, p),
            Message::BrowseFolder(app) => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Open a world folder").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    move |p| Message::Picked(app, p),
                );
            }
            Message::BrowseArchive(app) => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Open a world archive")
                            .add_filter("World archives", &["mcworld", "mctemplate", "zip", "wii"])
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    move |p| Message::Picked(app, p),
                );
            }
            Message::Picked(app, Some(p)) => return self.open_session(app, p),
            Message::Picked(_, None) => {}
            Message::SessionOpened(app, path, res) => {
                self.opening = false;
                self.opening_write = None;
                match res.map(|s| take(&s)) {
                    Ok(Some(sess)) => {
                        self.settings.push_recent(path);
                        self.save_settings();
                        return self.add_session(app, sess);
                    }
                    Ok(None) => {}
                    Err(e) => self.status = format!("could not open the world: {e}"),
                }
            }
            Message::Recoveries(result) => match result {
                Ok(paths) => {
                    self.recoveries = paths;
                    if !self.recoveries.is_empty() {
                        self.status = format!("{} interrupted workspace(s) available in Settings", self.recoveries.len());
                    }
                }
                Err(e) => self.status = format!("Could not check for interrupted workspaces. {e}"),
            },
            Message::OpenSettings => return self.update(Message::Nav(Page::Settings)),
            Message::Ext(m) => return self.on_ext(m),
            Message::ExtTool(m) => return self.on_ext_tool(m),
            Message::Settings(m) => return self.on_settings(m),
            Message::PickFile => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .add_filter("NBT documents", &["dat", "nbt", "dat_old", "mcstructure", "schem", "schematic", "litematic"])
                            .add_filter("All files", &["*"])
                            .set_title("Open an NBT file")
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    Message::FilePicked,
                );
            }
            Message::FilePicked(Some(path)) => self.open_document(path),
            Message::FilePicked(None) => {}
            Message::CloseDoc(i) => {
                if i < self.docs.len() {
                    if let Some(tab) = self.docs[i].editor_mut()
                        && tab.is_dirty() && !tab.status.starts_with("unsaved")
                    {
                        tab.status = "unsaved changes — press ✕ again to discard them".into();
                        self.screen = Page::Doc(i);
                        return Task::none();
                    }
                    self.docs.remove(i);
                    self.screen = match self.screen {
                        Page::Doc(j) if j > i => Page::Doc(j-1),
                        Page::Doc(j) if j == i => self.after_close(self.sessions.len() + i, Page::Home),
                        page => page,
                    };
                }
            }
            // Results can arrive after a tab has closed, moving every later
            // tab one place to the left. Never deliver a reply to its neighbour.
            Message::DocReply(uid, m) => {
                if let Some(i) = self.docs.iter().position(|t| t.editor_uid() == Some(uid)) {
                    return self.update(Message::Doc(i, m));
                }
            }
            Message::SessionReply(uid, mut reply) => {
                let Some(i) = self.sessions.iter().position(|t| t.uid == uid) else {return Task::none()};
                match reply.as_mut() {
                    Message::Nbt(n,_) | Message::Conv(n,_) | Message::Prune(n,_) | Message::View(n,_)
                    | Message::Edit(n,_) | Message::SaveAsPicked(n,_) | Message::SessionSaved(n,_,_) => *n = i,
                    _ => return Task::none(),
                }
                return self.update(*reply);
            }
            Message::Hex(i, m) => {
                if let Some(StandaloneTab::Hex(preview)) = self.docs.get_mut(i) {
                    return preview.update(m);
                }
            }
            Message::Doc(i, m) => {
                if let Some(tab) = self.docs.get_mut(i).and_then(StandaloneTab::editor_mut) {
                    let tasks = tab.update(m);
                    self.status = tab.status.clone();
                    let uid=tab.uid;
                    return Task::batch(tasks.into_iter().map(move |t| t.map(move |m| Message::DocReply(uid, m))));
                }
            }
            Message::Nbt(i, m) => {
                if matches!(m, NbtMsg::Ws(_) | NbtMsg::Doc(_, _)) && let Some(tab) = self.sessions.get_mut(i) {
                    tab.confirm_close = false;
                }
                if let nbt_session::NbtMsg::Loc(locator::LocMsg::MapUi(u)) = &m {
                    self.apply_map_ui(*u);
                }
                if let Some(SessionTab { uid, sess: Some(sess), ui: Ui::Nbt(ui), .. }) = self.sessions.get_mut(i) {
                    let uid = *uid;
                    return ui.update(sess, m).map(move |m| Message::SessionReply(uid, Box::new(Message::Nbt(i, m))));
                }
            }
            Message::Prune(i, m) => {
                if matches!(m, PrunerMsg::Prune | PrunerMsg::Optimize) && let Some(tab) = self.sessions.get_mut(i) {
                    tab.confirm_close = false;
                }
                if let PrunerMsg::MapUi(u) = &m {
                    self.apply_map_ui(*u);
                }
                let look_change = matches!(m, PrunerMsg::Look(_));
                if let Some(SessionTab { uid, sess: Some(sess), ui: Ui::Pruner(ui), .. }) = self.sessions.get_mut(i) {
                    let uid = *uid;
                    let t = ui.update(sess, m, self.settings.confirm_prune).map(move |m| Message::SessionReply(uid, Box::new(Message::Prune(i, m))));
                    if look_change {
                        self.settings.pruner_look = ui.look;
                        self.save_settings();
                    }
                    return t;
                }
            }
            Message::Conv(i, m) => {
                if let Some(tab) = self.sessions.get_mut(i) {
                    tab.confirm_close = false;
                }
                let base = self.settings.workspace_base();
                if let Some(SessionTab { uid, sess: Some(sess), ui: Ui::Converter(ui), .. }) = self.sessions.get_mut(i) {
                    let uid = *uid;
                    return ui.update(sess, base, m).map(move |m| Message::SessionReply(uid, Box::new(Message::Conv(i, m))));
                }
            }
            Message::View(_, viewer::ViewerMsg::Host(m)) => return self.update(*m),
            Message::View(i, m) => {
                // "Open in <tool>" from the viewer's Tools menu becomes a
                // regular world open (before the viewer borrows anything).
                if let ViewerMsg::OpenIn(app) = &m {
                    if let Some(origin) = self.sessions.get(i).and_then(|t| t.sess.as_ref()).map(|s| s.origin()) {
                        return self.update(Message::OpenWorld(*app, origin));
                    }
                    return Task::none();
                }
                if let ViewerMsg::MapUi(u) = &m {
                    self.apply_map_ui(*u);
                }
                let marks_before = self.settings.bookmarks.len();
                let mut task = Task::none();
                let mut prefs = None;
                if let Some(SessionTab { uid, sess: Some(sess), ui: Ui::Viewer(ui), .. }) = self.sessions.get_mut(i) {
                    let uid = *uid;
                    task = ui.update(sess, &mut self.settings.bookmarks, m).map(move |m| Message::SessionReply(uid, Box::new(Message::View(i, m))));
                    prefs = Some(ui.prefs.clone());
                }
                if let Some(p) = prefs
                    && (p != self.settings.viewer || marks_before != self.settings.bookmarks.len())
                {
                    self.settings.viewer = p;
                    self.save_settings();
                }
                return task;
            }
            Message::Edit(i, m) => {
                if matches!(m, world_edit::EditMsg::Done(..) | world_edit::EditMsg::Restored { .. }) && let Some(tab) = self.sessions.get_mut(i) {
                    tab.confirm_close = false;
                }
                if let Some(SessionTab { uid, sess: Some(sess), ui: Ui::Editor(ui), .. }) = self.sessions.get_mut(i) {
                    let uid = *uid;
                    return ui.update(sess, m).map(move |m| Message::SessionReply(uid, Box::new(Message::Edit(i, m))));
                }
            }
            Message::SaveSession(i) => return self.save_session(i, None),
            Message::SaveAsSession(i) => {
                let Some(uid) = self.sessions.get(i).map(|s| s.uid) else {return Task::none()};
                let bedrock = self.sessions.get(i).and_then(|s| s.sess.as_ref()).is_some_and(|s| s.edition() == omt_world::Edition::Bedrock);
                return Task::perform(
                    async move {
                        let d = rfd::AsyncFileDialog::new().set_title("Save a copy of the world");
                        if bedrock { d.add_filter("Bedrock world", &["mcworld"]).save_file().await } else { d.save_file().await }.map(|h| h.path().to_path_buf())
                    },
                    move |p| Message::SessionReply(uid, Box::new(Message::SaveAsPicked(i, p))),
                );
            }
            Message::SaveAsPicked(i, Some(dest)) => return self.save_session(i, Some(dest)),
            Message::SaveAsPicked(_, None) => {}
            Message::SessionSaved(i, s, res) => {
                if let Some(tab) = self.sessions.get_mut(i) {
                    tab.sess = take(&s);
                    tab.busy = None;
                    self.status = match res {
                        Ok(m) => m,
                        Err(e) => format!("save failed: {e}"),
                    };
                }
                if let Some(origin) = self.sessions.get(i).and_then(|t| t.sess.as_ref()).map(|s| s.origin()) {
                    return self.resume_tools(&origin);
                }
            }
            Message::CloseSession(i) => return self.close_session(i),
            Message::FocusSearch => {
                let id = match self.screen {
                    Page::Doc(_) => editor_view::search_id(),
                    Page::Session(i) if matches!(self.sessions.get(i).map(|t| &t.ui), Some(Ui::Nbt(ui)) if ui.active_doc().is_some()) => editor_view::search_id(),
                    Page::Library | Page::Tool(_) => iced::widget::Id::new("world-filters"),
                    _ => iced::widget::Id::new("global-search"),
                };
                return iced::widget::operation::focus(id);
            }
            Message::ViewerKey(k) => {
                // Only the viewer session on screen reacts (uNmINeD-style
                // map navigation: arrows pan, +/− zoom, * resets, Ctrl+G).
                if let Page::Session(i) = self.screen
                    && matches!(self.sessions.get(i).map(|t| &t.ui), Some(Ui::Viewer(_)))
                {
                    return self.update(Message::View(i, crate::viewer::ViewerMsg::Key(k)));
                }
            }
            Message::HotkeyUndo | Message::HotkeyRedo | Message::HotkeySave => {
                let em = match message {
                    Message::HotkeyUndo => EditorMsg::Undo,
                    Message::HotkeyRedo => EditorMsg::Redo,
                    _ => EditorMsg::Save,
                };
                match self.screen {
                    Page::Doc(i) if matches!(self.docs.get(i), Some(StandaloneTab::Nbt(_))) => return self.update(Message::Doc(i, em)),
                    Page::Session(i) => {
                        let Some(tab) = self.sessions.get(i) else { return Task::none() };
                        if let Ui::Nbt(ui) = &tab.ui && let Some(d) = ui.active_doc() {
                            return self.update(Message::Nbt(i, NbtMsg::Doc(d, em)));
                        }
                        let next = match (&tab.ui, em) {
                            (Ui::Editor(_), EditorMsg::Undo) => Message::Edit(i, world_edit::EditMsg::Undo),
                            (Ui::Editor(_), EditorMsg::Redo) => Message::Edit(i, world_edit::EditMsg::Redo),
                            (Ui::Converter(_), EditorMsg::Save) => Message::Conv(i, ConvMsg::PickSave),
                            (Ui::Editor(_) | Ui::Nbt(_) | Ui::Pruner(_), EditorMsg::Save) if tab.dirty() => Message::SaveSession(i),
                            _ => return Task::none(),
                        };
                        return self.update(next);
                    }
                    Page::Settings if matches!(em, EditorMsg::Save) => return self.update(Message::Settings(SettingsMsg::Save)),
                    _ => {}
                }
            }
        }
        Task::none()
    }

    fn close_session(&mut self, i: usize) -> Task<Message> {
        let Some(tab) = self.sessions.get_mut(i) else { return Task::none() };
        let modified = tab.dirty();
        if tab.working() {
            self.status = "wait for the current job to finish".into();
            return Task::none();
        }
        if modified && !tab.confirm_close {
            tab.confirm_close = true;
            self.status = "this world has unsaved changes — press Close again to discard them".into();
            self.screen = Page::Session(i);
            return Task::none();
        }
        let tab = self.sessions.remove(i);
        let in_place = tab.sess.as_ref().is_some_and(|s| s.in_place);
        if let Some(sess) = tab.sess {
            // Deleting a large workspace can take a while.
            std::thread::spawn(move || sess.close());
        }
        // Indices after `i` shifted down.
        self.screen = match self.screen {
            Page::Session(j) if j > i => Page::Session(j - 1),
            Page::Session(j) if j == i => self.after_close(i, Page::Tool(tab.app)),
            other => other,
        };
        self.status = if in_place { "world closed".into() } else { "world closed (workspace copy discarded)".into() };
        Task::none()
    }

    fn add_session(&mut self, app: App, sess: WorldSession) -> Task<Message> {
        let i = self.sessions.len();
        let uid = editor_actions::next_uid();
        let title = sess.title.clone();
        let (ui, task) = match app {
            App::NbtEditor => (Ui::Nbt(Box::new(NbtSession::new(&sess, self.settings.nether_slicer, self.ext.clone()))), Task::none()),
            App::Pruner => {
                let mut p = PrunerState::new(0);
                p.set_look(self.settings.pruner_look);
                let t = p.load(&sess).map(move |m| Message::SessionReply(uid, Box::new(Message::Prune(i, m))));
                (Ui::Pruner(Box::new(p)), t)
            }
            App::Converter => (Ui::Converter(Box::new(ConverterState::new(&sess, self.settings.skip_partial_chunks))), Task::none()),
            App::WorldEditor => {
                let mut e = world_edit::EditorState::new();
                let t = e.load(&sess).map(move |m| Message::SessionReply(uid, Box::new(Message::Edit(i, m))));
                (Ui::Editor(Box::new(e)), t)
            }
            App::MapViewer => {
                let mut v = ViewerState::new(&sess, self.settings.viewer.clone());
                let t = v.load(&sess).map(move |m| Message::SessionReply(uid, Box::new(Message::View(i, m))));
                (Ui::Viewer(Box::new(v)), t)
            }
        };
        let paths = tabs::WorldPaths::new(&sess);
        self.sessions.push(SessionTab { uid, paths, sess: Some(sess), ui, title, app, busy: None, confirm_close: false });
        self.screen = Page::Session(i);
        self.status = if app.read_only() { format!("opened in the {} (read-only)", app.name()) } else { format!("opened in the {} — you are editing a copy; Save writes it back", app.name()) };
        task
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::event::listen_with(handlers::handle_hotkey),
            iced::window::close_requests().map(|_| Message::Window(frame::WindowMsg::Close)),
        ];
        // Live progress of running extension callbacks.
        if self.hub.busy() {
            subs.push(iced::time::every(std::time::Duration::from_millis(150)).map(|_| Message::ExtTool(ext_tools::ExtToolMsg::Tick)));
        }
        if self.tex.download.is_some() {
            subs.push(iced::time::every(std::time::Duration::from_millis(250)).map(|_| Message::Tex(appearance::TexMsg::Tick)));
        }
        // 3D camera movement ticks (keys held / mouse captured).
        for tab in &self.sessions {
            if let Ui::Viewer(ui) = &tab.ui {
                subs.push(ui.subscription().with(tab.uid).map(|(uid, m)| Message::SessionReply(uid, Box::new(Message::View(0, m)))));
            }
        }
        Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, Message> {
        let page = container(self.body()).width(Length::Fill).height(Length::Fill).style(style::page());
        let layout = column![self.top_bar()].extend(self.tab_strip())
            .push(row![self.rail(), page].height(Length::Fill))
            .push(self.status_bar()).width(Length::Fill).into();
        if self.settings.frameless { frame::border(layout) } else { layout }
    }

    fn body(&self) -> Element<'_, Message> {
        match self.screen {
            Page::Console => match self.console.as_ref() {
                Some(p) => p.view(),
                None => text("Console save closed").into(),
            },
            Page::Home => home::view(&self.worlds, &self.settings, self.scanning),
            Page::Library => column![
                row![assets::heading("WORLDS", style::fg(), 3), space::horizontal(), text(format!("{} worlds", self.worlds.len())).size(12).color(style::muted())].align_y(Alignment::Center),
                library::view(&self.library, &self.worlds, &self.settings, None, self.scanning, self.opening),
            ]
            .spacing(16)
            .padding(24)
            .into(),
            Page::Tool(app) => home::tool_page(app, &self.library, &self.worlds, &self.settings, self.scanning, self.opening),
            Page::Settings => settings_view::view(&self.settings_draft, self.settings_draft != self.settings, self.appearance(), &self.recoveries),
            Page::Extensions => extensions::view(&self.ext, self.settings.extensions, &self.ext_status, &self.hub),
            Page::ExtTool(uid) => self.ext_tool_page(uid),
            Page::Doc(i) => match self.docs.get(i) {
                Some(StandaloneTab::Hex(preview)) => preview.view(i),
                Some(StandaloneTab::Nbt(tab)) => container(editor_view::view(tab, self.settings.friendly_names, std::rc::Rc::new(move |m| Message::Doc(i, m)))).padding(8).into(),
                None => space::vertical().into(),
            },
            Page::Session(i) => match self.sessions.get(i) {
                Some(tab) => self.session_view(i, tab),
                None => space::vertical().into(),
            },
        }
    }
}
