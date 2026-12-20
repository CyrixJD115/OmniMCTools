//! Message handlers split out of `main.rs` (file-size budget): saving
//! sessions, the Extensions and Settings pages, hotkeys.

use std::path::PathBuf;

use iced::Task;

use crate::extensions::{self, ExtMsg};
use crate::session::blocking;
use crate::settings_view::{self, SettingsMsg};
use crate::{Message, OmniMCTools, Page, mapdata, slot, style};

impl OmniMCTools {
    pub(crate) fn save_session(&mut self, i: usize, dest: Option<PathBuf>) -> Task<Message> {
        if self.sessions.get(i).is_some_and(crate::SessionTab::working) {
            self.status = "Wait for the current task to finish before saving.".into();
            return Task::none();
        }
        // A session Save (including Save As) must include every changed
        // NBT document. Abort before suspending tools or touching the
        // destination if a draft cannot be serialized into the workspace.
        if let Some(crate::SessionTab { sess: Some(sess), ui: crate::Ui::Nbt(ui), .. }) = self.sessions.get_mut(i)
            && let Err(e) = ui.flush_edits(sess)
        {
            self.status = format!("World save stopped. {e}");
            self.screen = Page::Session(i);
            return Task::none();
        }
        // Extension tools on this world let go of its store first.
        if let Some(origin) = self.sessions.get(i).and_then(|t| t.sess.as_ref()).map(|s| s.origin()) {
            self.suspend_tools(&origin);
        }
        let Some(tab) = self.sessions.get_mut(i) else { return Task::none() };
        let Some(mut sess) = tab.sess.take() else { return Task::none() };
        let uid = tab.uid;
        tab.busy = Some(if dest.is_some() { "Exporting…".into() } else { "Saving…".into() });
        tab.confirm_close = false;
        Task::perform(
            blocking(move || {
                let res = match &dest {
                    Some(d) => sess.save_as(d).map(|()| format!("exported a copy to {}", d.display())),
                    None => sess.save().map(|b| format!("saved — previous version kept at {}", b.display())),
                };
                (slot(sess), res)
            }),
            move |(s, r)| Message::SessionReply(uid, Box::new(Message::SessionSaved(i, s, r))),
        )
    }

    /// Extensions-page message handling. Mutations bump the manager
    /// revision, so every open editor tab re-runs its extension pass on the
    /// next rebuild.
    pub(crate) fn on_ext(&mut self, m: ExtMsg) -> Task<Message> {
        match &m {
            ExtMsg::Back => {
                self.screen = Page::Home;
                return Task::none();
            }
            ExtMsg::PickZip => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Install an extension")
                            .add_filter("OMT extension", &["zip"])
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    |p| Message::Ext(ExtMsg::ZipPicked(p)),
                );
            }
            ExtMsg::ZipPicked(None) => return Task::none(),
            ExtMsg::PickPlugin => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new().set_title("Install a native plugin").add_filter("Dynamic library", &["so", "dll", "dylib"]).pick_file().await.map(|h| h.path().to_path_buf())
                    },
                    |p| Message::Ext(ExtMsg::PluginPicked(p)),
                );
            }
            ExtMsg::PluginPicked(None) => return Task::none(),
            _ => {}
        }
        let (status, _changed) = extensions::handle(&self.ext, &m);
        if !status.is_empty() {
            self.ext_status = status;
        }
        Task::none()
    }

    /// A map toolbar change: update + save the settings (and the Settings
    /// page draft) and publish the map config to every open map.
    pub(crate) fn apply_map_ui(&mut self, u: mapdata::MapUiMsg) {
        self.settings.apply_map_ui(u);
        self.settings_draft.apply_map_ui(u);
        mapdata::set_config(self.settings.map_config());
        if let Err(e) = self.settings.save() {
            self.status = format!("could not save settings: {e}");
        }
    }

    pub(crate) fn on_settings(&mut self, m: SettingsMsg) -> Task<Message> {
        match m {
            SettingsMsg::Back => self.screen = Page::Home,
            SettingsMsg::Save => {
                self.settings_draft.sync_live_preferences(&self.settings);
                if let Err(e) = self.settings_draft.save() {
                    self.status = format!("could not save settings: {e}");
                    return Task::none();
                }
                let frame = if self.settings.frameless != self.settings_draft.frameless {
                    iced::window::latest().and_then(iced::window::toggle_decorations)
                } else {
                    Task::none()
                };
                self.settings = self.settings_draft.clone();
                style::set_theme(self.settings.theme);
                mapdata::set_config(self.settings.map_config());
                self.ext.set_master(self.settings.extensions);
                self.status = "settings saved".into();
                return Task::batch([frame, self.rescan(), self.check_recovery()]);
            }
            SettingsMsg::PickWorkingDir => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Working directory").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    |p| Message::Settings(SettingsMsg::WorkingDirPicked(p)),
                );
            }
            SettingsMsg::AddFolder => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Add a worlds folder").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    |p| Message::Settings(SettingsMsg::FolderPicked(p)),
                );
            }
            SettingsMsg::ClearMapCache => {
                let cache = omt_render::TileCache::new(mapdata::cache_dir(), 0);
                let (bytes, files) = cache.usage();
                self.status = match cache.clear() {
                    Ok(()) => format!("map cache cleared ({files} tiles, {:.1} MB)", bytes as f64 / (1024.0 * 1024.0)),
                    Err(e) => format!("could not clear the map cache: {e}"),
                };
            }
            other => {
                settings_view::apply(&mut self.settings_draft, &other);
                if let SettingsMsg::Reset = other {
                    self.settings_draft.sync_live_preferences(&self.settings);
                    self.status = "Save settings to apply the defaults, including the Deepslate theme.".into();
                }
                // The extensions master switch applies immediately (the
                // extensions page carries the same switch).
                if let SettingsMsg::Extensions(v) = other {
                    self.settings.extensions = v;
                    self.ext.set_master(v);
                    self.save_settings();
                }
            }
        }
        Task::none()
    }
}

pub(crate) fn handle_hotkey(event: iced::Event, status: iced::event::Status, _window: iced::window::Id) -> Option<Message> {
    use iced::keyboard::{Key, Modifiers};
    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, repeat, .. }) = event else {
        return None;
    };
    if status == iced::event::Status::Captured {
        return None;
    }
    let command = modifiers.command() || modifiers.control();
    if modifiers.control() && key == Key::Named(iced::keyboard::key::Named::Tab) {
        return Some(Message::CycleTab(modifiers.shift()));
    }
    let ctrl = command && !modifiers.shift();
    let ctrl_shift = command && modifiers.shift();
    let char_key = |c: &str| key == Key::Character(c.into());
    if ctrl && !repeat && (char_key("w") || char_key("W")) {
        return Some(Message::CloseTab);
    }
    if ctrl && (char_key("z") || char_key("Z")) {
        return Some(Message::HotkeyUndo);
    }
    if (ctrl_shift && (char_key("z") || char_key("Z"))) || (ctrl && (char_key("y") || char_key("Y"))) {
        return Some(Message::HotkeyRedo);
    }
    if ctrl && !repeat && (char_key("s") || char_key("S")) {
        return Some(Message::HotkeySave);
    }
    if ctrl && (char_key("f") || char_key("F")) {
        return Some(Message::FocusSearch);
    }
    // Map Viewer navigation keys (act only when a viewer is on screen):
    // arrows pan 16 blocks, Shift+arrows 1, Ctrl+arrows 256; +/− zoom;
    // * resets to 1:1; Ctrl+G cycles the chunk grid.
    use crate::viewer::ViewerKey;
    let zoom_key = |c: &str| key == Key::Character(c.into()) && !modifiers.contains(Modifiers::CTRL);
    if zoom_key("+") || zoom_key("=") {
        return Some(Message::ViewerKey(ViewerKey::ZoomIn));
    }
    if zoom_key("-") {
        return Some(Message::ViewerKey(ViewerKey::ZoomOut));
    }
    if zoom_key("*") {
        return Some(Message::ViewerKey(ViewerKey::ZoomReset));
    }
    if let Key::Named(named) = &key {
        let d = if modifiers.contains(Modifiers::SHIFT) {
            1.0
        } else if ctrl {
            256.0
        } else {
            16.0
        };
        let nav = match named {
            iced::keyboard::key::Named::ArrowLeft => Some(ViewerKey::Pan(-d, 0.0)),
            iced::keyboard::key::Named::ArrowRight => Some(ViewerKey::Pan(d, 0.0)),
            iced::keyboard::key::Named::ArrowUp => Some(ViewerKey::Pan(0.0, -d)),
            iced::keyboard::key::Named::ArrowDown => Some(ViewerKey::Pan(0.0, d)),
            _ => None,
        };
        if let Some(k) = nav {
            return Some(Message::ViewerKey(k));
        }
    }
    if ctrl && (char_key("g") || char_key("G")) {
        return Some(Message::ViewerKey(ViewerKey::CycleChunkGrid));
    }
    None
}
