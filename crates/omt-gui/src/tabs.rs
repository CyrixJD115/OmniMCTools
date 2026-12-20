//! World, file and extension tabs. A sliding range keeps the selected tab
//! on screen even with a large workspace or a narrow window.
use std::path::{Path, PathBuf};

use iced::widget::{button, container, mouse_area, responsive, row, text, tooltip};
use iced::{Alignment, Element, Length};
use omt_art::{Glyph, Icon};

use crate::ext_tools::ExtToolMsg;
use crate::style::{self, Btn};
use crate::session::{App, WorldSession};
use crate::{Message, OmniMCTools, Page, assets};

fn visible_range(count: usize, active: usize, width: f32) -> std::ops::Range<usize> {
    let capacity = (((width - 86.0) / 164.0).floor() as usize).max(1).min(count);
    let start = active.saturating_sub(capacity / 2).min(count - capacity);
    start..start + capacity
}

fn neighbor(pages: &[Page], current: Page, reverse: bool) -> Option<Page> {
    let i = pages.iter().position(|p| *p == current);
    if reverse {
        i.and_then(|i| i.checked_sub(1)).and_then(|n| pages.get(n)).or_else(|| pages.last()).copied()
    } else {
        i.and_then(|i| pages.get(i + 1)).or_else(|| pages.first()).copied()
    }
}

pub(crate) fn close(page: Page) -> Option<Message> {
    match page {
        Page::Session(i) => Some(Message::CloseSession(i)),
        Page::Doc(i) => Some(Message::CloseDoc(i)),
        Page::ExtTool(id) => Some(Message::ExtTool(ExtToolMsg::Close(id))),
        _ => None,
    }
}

pub(crate) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_owned())
}

pub(crate) struct WorldPaths {
    origin: PathBuf,
    workspace: PathBuf,
}

impl WorldPaths {
    pub(crate) fn new(sess: &WorldSession) -> Self {
        Self { origin: canonical(&sess.origin()), workspace: canonical(&sess.root()) }
    }

    fn overlaps(&self, path: &Path) -> bool {
        [&self.origin, &self.workspace].iter().any(|root| path.starts_with(root) || root.starts_with(path))
    }
}

fn writes_world(app: App) -> bool {
    matches!(app, App::NbtEditor | App::WorldEditor | App::Pruner)
}

impl OmniMCTools {
    pub(crate) fn mutable_owner(&self, path: &Path) -> Option<usize> {
        let path = canonical(path);
        self.sessions.iter().position(|tab| writes_world(tab.app) && tab.paths.overlaps(&path))
    }

    /// A second editable snapshot can overwrite the first one's changes,
    /// even if the first snapshot was clean when the second was opened.
    pub(crate) fn reserve_world(&mut self, app: App, path: &Path) -> bool {
        let path = canonical(path);
        if let Some(i) = self.sessions.iter().position(|s| s.app == app && s.paths.origin == path) {
            self.screen = Page::Session(i);
            return false;
        }
        if writes_world(app) {
            if let Some(i) = self.mutable_owner(&path) {
                self.screen = Page::Session(i);
                self.status = format!("This world is already editable in {}. Save and close it before opening {}.", self.sessions[i].app.name(), app.name());
                return false;
            }
            if let Some(i) = self.docs.iter().position(|d| d.editor_uid().is_some() && canonical(d.path()).starts_with(&path)) {
                self.screen = Page::Doc(i);
                self.status = format!("Save and close {} before editing this world.", self.docs[i].title());
                return false;
            }
            self.opening_write = Some(path);
        }
        true
    }

    fn pages(&self) -> Vec<Page> {
        (0..self.sessions.len()).map(Page::Session)
            .chain((0..self.docs.len()).map(Page::Doc))
            .chain(self.hub.open.iter().map(|t| Page::ExtTool(t.uid)))
            .collect()
    }

    pub(crate) fn next_tab(&self, reverse: bool) -> Option<Page> {
        neighbor(&self.pages(), self.screen, reverse)
    }

    /// Once a tab has been removed, its old slot points at the tab to
    /// its right or, at the end, back to the last remaining tab.
    pub(crate) fn after_close(&self, position: usize, fallback: Page) -> Page {
        let pages = self.pages();
        pages.get(position).or_else(|| pages.last()).copied().unwrap_or(fallback)
    }

    pub(crate) fn tab_strip(&self) -> Option<Element<'_, Message>> {
        let pages = self.pages();
        if pages.is_empty() || (pages.len() == 1 && !self.settings.rail_collapsed) {
            return None;
        }
        let current = pages.iter().position(|p| *p == self.screen).unwrap_or(0);
        Some(responsive(move |size| {
            let visible = visible_range(pages.len(), current, size.width);
            let overflow = visible.len() < pages.len();
            let width = ((size.width - if overflow { 86.0 } else { 18.0 }) / visible.len() as f32 - 4.0).min(246.0);
            let arrow = |icon, reverse| {
                button(assets::glyph(icon, style::muted(), 16.0)).padding(6)
                    .style(style::button_style(Btn::Ghost)).on_press(Message::CycleTab(reverse))
            };
            let mut strip = row![].spacing(4).align_y(Alignment::Center);
            if overflow {
                strip = strip.push(arrow(Glyph::ChevronLeft, true));
            }
            for &page in &pages[visible] {
                strip = strip.push(self.workspace_tab(page, width));
            }
            if overflow {
                strip = strip.push(arrow(Glyph::ChevronRight, false));
            }
            container(strip).padding([3,8]).width(Length::Fill).height(36).style(style::rail()).into()
        }).height(36).into())
    }

    fn workspace_tab(&self, page: Page, width: f32) -> Element<'_, Message> {
        let (icon, title, hint, dirty) = match page {
            Page::Session(i) => {
                let tab = &self.sessions[i];
                let hint = tab.sess.as_ref().map(|s| format!("{} · {}", tab.app.name(), s.origin().display()))
                    .unwrap_or_else(|| tab.title.clone());
                (tab.app.icon(), &tab.title, hint, tab.dirty())
            }
            Page::Doc(i) => {
                let doc = &self.docs[i];
                (Icon::NbtEditor, doc.title(), doc.path().display().to_string(), doc.is_dirty())
            }
            Page::ExtTool(id) => {
                let tab = self.hub.tool(id).expect("open tool");
                (Icon::Extensions, &tab.title, tab.decl.key(), false)
            }
            _ => unreachable!("only open tabs in the workspace strip"),
        };
        let close = close(page).expect("open tab");
        let selected = self.screen == page;
        let mut label = row![assets::icon(icon, 18.0),
            container(text(title).wrapping(text::Wrapping::None).size(12)).width(Length::Fill).clip(true),
        ].align_y(Alignment::Center).spacing(7);
        if dirty {
            label = label.push(text("●").color(style::warn()).size(10));
        }
        let action = button(label).padding([5,8]).width(Length::Fill)
            .on_press(Message::Nav(page)).style(style::button_style(Btn::Ghost));
        let dismiss = button(assets::glyph(Glyph::Close, style::muted(), 12.0))
            .padding(7).on_press(close.clone()).style(style::button_style(Btn::Ghost));
        let tab = container(row![action, dismiss].align_y(Alignment::Center))
            .width(width).padding(1).style(move |_| container::Style {
                background: Some(if selected { style::t().surface_hi } else { style::t().surface }.into()),
                border: iced::border::rounded(4).color(if selected { style::accent() } else { style::t().border }).width(1),
                ..Default::default()
            });
        tooltip(mouse_area(tab).on_middle_press(close),
            container(text(hint).size(12)).padding([4,8]).style(style::card()),
            tooltip::Position::Bottom).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_mutable_copy_per_world_and_no_conflicts_for_viewer_or_converter() {
        let paths = WorldPaths { origin: PathBuf::from("world"), workspace: PathBuf::from("scratch/save") };
        assert!(paths.overlaps(Path::new("world/level.dat")));
        assert!(paths.overlaps(Path::new("scratch/save/data/map.dat")));
        assert!(!paths.overlaps(Path::new("world_2/level.dat")));
        assert!(writes_world(App::NbtEditor));
        assert!(writes_world(App::WorldEditor));
        assert!(writes_world(App::Pruner));
        assert!(!writes_world(App::MapViewer));
        assert!(!writes_world(App::Converter));
    }

    #[test]
    fn in_flight_save_keeps_the_editor_reservation() {
        let temp = tempfile::tempdir().unwrap();
        let world = temp.path().join("world");
        std::fs::create_dir_all(world.join("region")).unwrap();
        let nbt = omt_nbt::Nbt {
            name: String::new(),
            tag: omt_nbt::snbt::from_snbt("{Data:{LevelName:'test'}}").unwrap(),
        };
        let bytes = omt_nbt::Container::Gzip.encode(&omt_nbt::write(&nbt, omt_nbt::ByteOrder::Big).unwrap());
        std::fs::write(world.join("level.dat"), bytes).unwrap();
        let session = WorldSession::open(App::NbtEditor, &world, &temp.path().join("copies")).unwrap();
        let mut app = OmniMCTools::initial_state(Default::default(), temp.path().join("extensions"));
        drop(app.add_session(App::NbtEditor, session));
        let mut saving = app.sessions[0].sess.take().unwrap();
        assert!(!app.reserve_world(App::Pruner, &world.join(".")));
        app.open_document(world.join("level.dat"));
        app.open_document(saving.root().join("level.dat"));
        assert!(app.docs.is_empty());
        assert!(app.reserve_world(App::MapViewer, &world));
        assert!(app.reserve_world(App::Converter, &world));
        saving.modified = true;
        app.sessions[0].sess = Some(saving);
        app.screen = Page::Home;
        drop(app.update(Message::Window(crate::frame::WindowMsg::Close)));
        assert_eq!(app.screen, Page::Session(0));
        assert!(app.status.contains("Unsaved"));
        drop(app.update(Message::CloseTab));
        assert!(app.sessions[0].confirm_close);
        drop(app.update(Message::Nav(Page::Library)));
        assert!(!app.sessions[0].confirm_close);
        app.sessions.remove(0).sess.unwrap().close();
    }

    #[test]
    fn active_tab_is_visible_at_every_size() {
        for n in [2, 3, 8, 100] {
            for active in 0..n {
                for w in [260.0, 480.0, 960.0, 1440.0, 2560.0] {
                    let visible = visible_range(n, active, w);
                    assert!(visible.contains(&active) && visible.end <= n);
                }
            }
        }
    }

    #[test]
    fn keyboard_navigation_wraps_and_uses_stable_tool_ids() {
        let pages = [Page::Session(0), Page::Doc(0), Page::ExtTool(35)];
        assert_eq!(neighbor(&pages, Page::Home, false), Some(pages[0]));
        assert_eq!(neighbor(&pages, pages[0], true), Some(pages[2]));
        assert_eq!(neighbor(&pages, pages[2], false), Some(pages[0]));
        assert_eq!(neighbor(&[], Page::Home, true), None);
        assert!(matches!(close(pages[2]), Some(Message::ExtTool(ExtToolMsg::Close(35)))));
    }
}
