//! The app frame: gradient top bar (wordmark, breadcrumb, global search,
//! open buttons, theme switcher, settings), collapsible side rail
//! (Browse / Tools / Open worlds & files / System) and the status bar.

use iced::widget::{button, column, container, pick_list, row, scrollable, space, text, text_input, tooltip};
use iced::{Alignment, Element, Length};
use omt_art::{Glyph, Icon};

use crate::assets;

use crate::session::App;
use crate::style::{self, Btn, ThemeKind};
use crate::{Message, OmniMCTools, Page, SessionTab, Ui};

fn tip<'a>(content: impl Into<Element<'a, Message>>, label: String, show: bool) -> Element<'a, Message> {
    if show {
        tooltip(content, container(text(label).size(12)).padding([4, 8]).style(style::card()), tooltip::Position::Right).into()
    } else {
        content.into()
    }
}

impl OmniMCTools {
    pub(crate) fn top_bar(&self) -> Element<'_, Message> {
        iced::widget::responsive(move |size| self.top_bar_at(size.width)).height(44).into()
    }

    fn top_bar_at(&self, width: f32) -> Element<'_, Message> {
        let crumb = match self.screen {
            Page::Console => "Console save".into(),
            Page::Home => "Home".to_string(),
            Page::Library => "Worlds".into(),
            Page::Tool(a) => a.name().into(),
            Page::Settings => "Settings".into(),
            Page::Extensions => "Extensions".into(),
            Page::ExtTool(uid) => self.hub.tool(uid).map_or_else(|| "Tool".into(), |t| format!("Extensions › {}", t.title)),
            Page::Doc(i) => self.docs.get(i).map(|d| format!("Files › {}", d.title())).unwrap_or_default(),
            Page::Session(i) => self.sessions.get(i).map(|s| format!("{} › {}", s.app.name(), s.title)).unwrap_or_default(),
        };
        let custom = self.settings.frameless;
        let available = width - if custom { 110.0 } else { 0.0 };
        let compact = available < 900.0;
        let small = available < 720.0;
        let search = text_input("Search worlds…", &self.library.query)
            .id(iced::widget::Id::new("global-search"))
            .on_input(Message::GlobalSearch)
            .on_submit(Message::Nav(Page::Library))
            .padding([7, 12])
            .size(13)
            .width(Length::Fill)
            .style(style::input());
        let open_label = if compact { "Open…" } else { "Open world…" };
        let mut bar = row![
            button(assets::glyph(Glyph::Menu, style::muted(), 24.0)).padding(4).on_press(Message::ToggleRail).style(style::button_style(Btn::Ghost)),
            button(assets::wordmark(if compact { 16.0 } else { 20.0 })).padding([4, 6]).on_press(Message::Nav(Page::Home)).style(style::button_style(Btn::Ghost)),
            crate::frame::title(crumb, custom),
        ].spacing(8).align_y(Alignment::Center);
        if available >= 540.0 {
            bar = bar.push(container(search).width(Length::FillPortion(3)).max_width(340));
        }
        let mut folder = row![assets::icon(Icon::Folder, 24.0)].spacing(6).align_y(Alignment::Center);
        if !small {
            folder = folder.push(text(open_label).size(12));
        }
        bar = bar.push(button(folder).padding([3, 10]).on_press(Message::BrowseFolder(App::MapViewer)).style(style::button_style(Btn::Standard)));
        if !small {
            bar = bar.push(pick_list(ThemeKind::ALL, Some(self.settings.theme), Message::SetTheme).text_size(12).padding([7, 10]).width(160));
        }
        bar = bar.push(button(assets::icon(Icon::Settings, 24.0)).padding(4).on_press(Message::OpenSettings).style(style::button_style(Btn::Ghost)));
        if custom {
            bar = bar.push(crate::frame::controls());
        }
        container(bar).padding([6, 10]).width(Length::Fill).style(style::topbar()).into()
    }

    fn nav_item<'a>(&self, icon: Icon, label: String, page: Page, badge: Option<String>) -> Element<'a, Message> {
        let active = self.screen == page;
        let collapsed = self.settings.rail_collapsed;
        let mut content = row![assets::icon(icon, 24.0)].spacing(10).align_y(Alignment::Center);
        if !collapsed {
            content = content.push(text(label.clone()).size(13).width(Length::Fill));
            if let Some(b) = badge {
                content = content.push(text(b).size(11).color(style::hint()));
            }
        }
        let accent = container(space::horizontal().width(3)).height(20).style(move |_| container::Style {
            background: active.then(|| iced::Background::Color(style::accent())),
            border: iced::border::rounded(2),
            ..Default::default()
        });
        let b = button(content).width(Length::Fill).padding([7, 10]).on_press(Message::Nav(page)).style(style::button_style(if active { Btn::NavActive } else { Btn::Nav }));
        tip(row![accent, b].spacing(4).align_y(Alignment::Center), label, collapsed)
    }

    /// A sidebar entry for an extension tool (opens / focuses its tab).
    fn ext_nav_item<'a>(&self, d: &omt_extensions::tool::ToolDecl) -> Element<'a, Message> {
        let open = self.hub.open.iter().find(|t| t.decl.key() == d.key()).map(|t| t.uid);
        let active = open.is_some_and(|u| self.screen == Page::ExtTool(u));
        let collapsed = self.settings.rail_collapsed;
        let g = crate::ext_ui::glyph_named(&d.icon).unwrap_or(omt_art::Glyph::Cube);
        let mut content = row![assets::glyph(g, style::accent(), 24.0)].spacing(10).align_y(Alignment::Center);
        if !collapsed {
            content = content.push(text(d.name.clone()).size(13).width(Length::Fill));
            if open.is_some() && !active {
                content = content.push(text("open").size(11).color(style::hint()));
            }
        }
        let b = button(content).width(Length::Fill).padding([7, 10]).on_press(Message::ExtTool(crate::ext_tools::ExtToolMsg::Open(d.key()))).style(style::button_style(if active { Btn::NavActive } else { Btn::Nav }));
        tip(row![space::horizontal().width(3), b].spacing(4).align_y(Alignment::Center), d.name.clone(), collapsed)
    }

    fn rail_heading<'a>(&self, title: &'a str) -> Element<'a, Message> {
        if self.settings.rail_collapsed {
            iced::widget::rule::horizontal(1).into()
        } else {
            container(text(title).size(10).font(style::BOLD).color(style::hint())).padding([8, 12]).into()
        }
    }

    pub(crate) fn rail(&self) -> Element<'_, Message> {
        let collapsed = self.settings.rail_collapsed;
        let mut col = column![
            self.rail_heading("BROWSE"),
            self.nav_item(Icon::Home, "Home".into(), Page::Home, None),
            self.nav_item(Icon::Worlds, "Worlds".into(), Page::Library, Some(self.worlds.len().to_string())),
            self.rail_heading("TOOLS"),
        ]
        .spacing(2);
        for app in App::ALL {
            let open = self.sessions.iter().filter(|s| s.app == app).count();
            let badge = if open > 0 { Some(format!("{open} open")) } else { app.alpha().then(|| "alpha".to_string()) };
            col = col.push(self.nav_item(app.icon(), app.name().into(), Page::Tool(app), badge));
        }
        // Extension tools (EXTENSION_TYPE.TOOL), one tab each.
        let tools: Vec<&omt_extensions::tool::ToolDecl> = self.hub.decls.iter().filter(|d| d.kind == omt_extensions::tool::ToolKind::Tool).collect();
        if !tools.is_empty() {
            col = col.push(self.rail_heading("EXTENSIONS"));
            for d in tools {
                col = col.push(self.ext_nav_item(d));
            }
        }
        if !self.sessions.is_empty() || !self.docs.is_empty() {
            col = col.push(self.rail_heading("OPEN"));
            for (i, s) in self.sessions.iter().enumerate() {
                let dirty = s.dirty();
                col = col.push(self.open_item(s.app.icon(), &s.title, dirty, Page::Session(i), Message::CloseSession(i), collapsed));
            }
            for (i, d) in self.docs.iter().enumerate() {
                col = col.push(self.open_item(Icon::NbtEditor, d.title(), d.is_dirty(), Page::Doc(i), Message::CloseDoc(i), collapsed));
            }
        }
        let bottom = column![
            self.nav_item(Icon::Extensions, "Extensions".into(), Page::Extensions, None),
            self.nav_item(Icon::Settings, "Settings".into(), Page::Settings, None),
        ]
        .spacing(2);
        let body = column![scrollable(col).height(Length::Fill), bottom].spacing(6).padding([8, 6]);
        container(body).width(if collapsed { 68 } else { 232 }).height(Length::Fill).style(style::rail()).into()
    }

    fn open_item<'a>(&self, icon: Icon, title: &str, dirty: bool, page: Page, close: Message, collapsed: bool) -> Element<'a, Message> {
        let active = self.screen == page;
        let dot = if dirty { " ●" } else { "" };
        let mut content = row![assets::icon(icon, 24.0)].spacing(8).align_y(Alignment::Center);
        if !collapsed {
            content = content.push(text(format!("{title}{dot}")).size(12).width(Length::Fill));
        }
        let b = button(content).width(Length::Fill).padding([6, 10]).on_press(Message::Nav(page)).style(style::button_style(if active { Btn::NavActive } else { Btn::Nav }));
        if collapsed {
            return tip(b, title.to_string(), true);
        }
        row![b, button(assets::glyph(Glyph::Close, style::hint(), 10.0)).padding(6).on_press(close).style(style::button_style(Btn::Ghost))].align_y(Alignment::Center).into()
    }

    pub(crate) fn session_view<'a>(&'a self, i: usize, tab: &'a SessionTab) -> Element<'a, Message> {
        let Some(sess) = tab.sess.as_ref() else {
            return container(text(tab.busy.clone().unwrap_or_default()).color(style::warn())).center(Length::Fill).into();
        };
        let state: Element<'a, Message> = if sess.in_place {
            container(text("READ-ONLY").size(10).font(style::BOLD)).padding([2, 8]).style(style::badge(style::info())).into()
        } else if tab.dirty() {
            container(text("UNSAVED CHANGES").size(10).font(style::BOLD)).padding([2, 8]).style(style::badge(style::warn())).into()
        } else {
            text("Saved").size(12).color(style::muted()).into()
        };
        let editable = !sess.in_place && tab.app != App::Converter && !tab.working();
        let mut bar = row![
            assets::icon(tab.app.icon(), 22.0),
            column![
                {
                    let title = text(format!("{} · {}", tab.title, tab.app.name())).size(15)
                        .wrapping(text::Wrapping::None).font(style::BOLD);
                    let mut r = row![container(title).width(Length::Fill).clip(true)].spacing(8).align_y(Alignment::Center);
                    if tab.app.alpha() {
                        r = r.push(style::alpha_badge());
                    }
                    r
                },
                container(text(format!("{} · {} · {}", sess.edition().name(), style::version_label(&sess.summary), sess.origin().display()))
                    .size(11).color(style::muted()).wrapping(text::Wrapping::None)).width(Length::Fill).clip(true),
            ]
            .spacing(2).width(Length::Fill),
            state,
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if !sess.in_place && tab.app != App::Converter {
            bar = bar.push(button(text("Save").size(13)).on_press_maybe(editable.then_some(Message::SaveSession(i))).style(style::button_style(Btn::Confirm)));
            bar = bar.push(button(text("Save As…").size(13)).on_press_maybe(editable.then_some(Message::SaveAsSession(i))).style(style::button_style(Btn::Standard)));
        }
        // In-place sessions (the Map Viewer) reach the other tools through
        // the viewer's own compact "Tools" menu, not this header.
        bar = bar.push(button(text(if tab.confirm_close && tab.dirty() { "Discard and close" } else { "Close" }).size(13)).on_press_maybe((!tab.working()).then_some(Message::CloseSession(i))).style(style::button_style(Btn::Danger)));
        let header = container(bar).padding([8, 12]).style(style::panel());
        let body: Element<'a, Message> = match &tab.ui {
            Ui::Nbt(ui) => ui.view(sess, self.settings.friendly_names).map(move |m| Message::Nbt(i, m)),
            Ui::Pruner(ui) => ui.view(sess).map(move |m| Message::Prune(i, m)),
            Ui::Converter(ui) => ui.view(sess).map(move |m| Message::Conv(i, m)),
            Ui::Viewer(ui) => {
                // The extension tools panel is built by the app (it owns the tools).
                let tools = (ui.prefs.panel() == Some(crate::viewer::PanelTab::Tools)).then(|| self.map_tools_panel(&ui.origin).map(|m| crate::viewer::ViewerMsg::Host(Box::new(m))));
                ui.view(&self.settings.bookmarks, sess.summary.spawn, tools).map(move |m| Message::View(i, m))
            }
            Ui::Editor(ui) => ui.view().map(move |m| Message::Edit(i, m)),
        };
        let status = match &tab.ui {
            Ui::Pruner(p) => p.status_line(),
            Ui::Nbt(n) => n.status.clone(),
            Ui::Viewer(v) => v.status_line(),
            Ui::Editor(e) => e.status_line(),
            Ui::Converter(_) => String::new(),
        };
        let mut col = column![header, container(body).height(Length::Fill)];
        if !status.is_empty() {
            col = col.push(container(text(status).size(12).color(style::muted())).padding([4, 12]));
        }
        col.into()
    }

    pub(crate) fn status_bar(&self) -> Element<'_, Message> {
        let key = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        let shortcuts = match self.screen {
            Page::Doc(i) if self.docs.get(i).is_some_and(|d| d.editor_uid().is_some()) =>
                format!("{key}+Z undo · {key}+S save · {key}+F find"),
            Page::Doc(_) => format!("{key}+F byte offset"),
            Page::Session(i) => match self.sessions.get(i).map(|t| &t.ui) {
                Some(Ui::Editor(_)) => format!("{key}+Z undo · {key}+Y redo · {key}+S save"),
                Some(Ui::Nbt(ui)) if ui.active_doc().is_some() => format!("{key}+F find · {key}+S save tab"),
                Some(Ui::Viewer(_)) => "Arrows pan · +/− zoom · Ctrl+G grid".to_owned(),
                _ => format!("{key}+S save"),
            },
            Page::Settings => format!("{key}+S save settings"),
            _ => format!("{key}+F search"),
        };
        let shortcuts = if self.sessions.len() + self.docs.len() + self.hub.open.len() > 1 {
            format!("Ctrl+Tab switch · {key}+W close")
        } else {
            shortcuts
        };
        let status = container(text(&self.status).size(12).color(style::muted()).wrapping(text::Wrapping::None))
            .width(Length::Fill).clip(true);
        let full = container(text(&self.status).size(12)).padding(8).max_width(540).style(style::card());
        container(row![
            tooltip(status, full, tooltip::Position::Top).delay(std::time::Duration::from_millis(450)),
            text(shortcuts).size(11).color(style::hint()),
        ].spacing(16).align_y(Alignment::Center))
        .padding([5, 12])
        .style(style::topbar())
        .into()
    }
}
