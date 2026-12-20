//! Optional client-side window frame. Native and custom title bars share
//! the same close checks. The OS handles the actual move and resize.
use iced::mouse::Interaction;
use iced::widget::{button, column, container, mouse_area, row, space, text, tooltip};
use iced::window::{self, Direction};
use iced::{Alignment, Element, Length, Task};
use omt_art::Glyph;

use crate::style::{self, Btn};
use crate::{Message, OmniMCTools, Page, SessionTab, Ui, assets};

#[derive(Debug, Clone, Copy)]
pub enum WindowMsg {
    Move,
    Resize(Direction),
    Menu,
    Minimize,
    Maximize,
    Close,
}

impl SessionTab {
    pub(crate) fn dirty(&self) -> bool {
        self.sess.as_ref().is_some_and(|s| s.modified)
            || matches!(&self.ui, Ui::Nbt(ui) if ui.dirty_docs() > 0)
            || matches!(&self.ui, Ui::Converter(ui) if ui.unsaved())
    }

    pub(crate) fn working(&self) -> bool {
        self.busy.is_some() || match &self.ui {
            Ui::Editor(ui) => ui.busy.is_some(),
            Ui::Pruner(ui) => ui.busy,
            Ui::Converter(ui) => ui.busy(),
            _ => false,
        }
    }
}

impl OmniMCTools {
    pub(crate) fn handle_window(&mut self, msg: WindowMsg) -> Task<Message> {
        if matches!(msg, WindowMsg::Close) {
            if self.opening || self.sessions.iter().any(SessionTab::working) || self.hub.busy() {
                self.status = "A task is running. Wait for it to finish before quitting.".into();
                return Task::none();
            }
            let dirty = self.sessions.iter().position(SessionTab::dirty).map(Page::Session)
                .or_else(|| self.docs.iter().position(|d| d.is_dirty()).map(Page::Doc));
            if let Some(page) = dirty {
                self.screen = page;
                self.status = "Unsaved changes. Save this tab or close it to discard changes before quitting.".into();
                return Task::none();
            }
        }
        window::latest().and_then(move |id| match msg {
            WindowMsg::Move => window::drag(id),
            WindowMsg::Resize(direction) => window::drag_resize(id, direction),
            WindowMsg::Menu => window::show_system_menu(id),
            WindowMsg::Minimize => window::minimize(id, true),
            WindowMsg::Maximize => window::toggle_maximize(id),
            WindowMsg::Close => window::close(id),
        })
    }
}

pub(crate) fn title<'a>(label: String, custom: bool) -> Element<'a, Message> {
    let area = container(text(label).size(13).color(style::muted()).wrapping(text::Wrapping::None))
        .padding([0, 4]).center_y(32).width(Length::FillPortion(2)).clip(true);
    if !custom {
        return area.into();
    }
    mouse_area(area)
        .on_press(Message::Window(WindowMsg::Move))
        .on_double_click(Message::Window(WindowMsg::Maximize))
        .on_right_press(Message::Window(WindowMsg::Menu))
        .interaction(Interaction::Grab).into()
}

pub(crate) fn controls<'a>() -> Element<'a, Message> {
    let control = |icon: Element<'a, Message>, label: &'static str, msg| {
        let action = button(container(icon).center(Length::Fill))
            .on_press(Message::Window(msg)).width(34).height(30).padding(0)
            .style(move |theme, state| {
                let mut s = style::button_style(Btn::Ghost)(theme, state);
                if matches!(msg, WindowMsg::Close) && matches!(state, button::Status::Hovered | button::Status::Pressed) {
                    s.background = Some(style::danger().scale_alpha(0.26).into());
                }
                s
            });
        tooltip(action, container(text(label).size(12)).padding([4,8]).style(style::card()), tooltip::Position::Bottom)
    };
    let line = container(space::horizontal()).width(12).height(2).style(|_| container::Style {
        background: Some(style::fg().into()), ..Default::default()
    });
    let square = container(space::horizontal()).width(12).height(12).style(|_| container::Style {
        border: iced::border::width(2).color(style::fg()), ..Default::default()
    });
    row![
        control(line.into(), "Minimize", WindowMsg::Minimize),
        control(square.into(), "Maximize or restore", WindowMsg::Maximize),
        control(assets::glyph(Glyph::Close, style::fg(), 12.0), "Quit", WindowMsg::Close),
    ].align_y(Alignment::Center).into()
}

fn grip<'a>(dir: Direction, w: Length, h: Length) -> Element<'a, Message> {
    let cursor = match dir {
        Direction::North | Direction::South => Interaction::ResizingVertically,
        Direction::West | Direction::East => Interaction::ResizingHorizontally,
        Direction::SouthEast | Direction::NorthWest => Interaction::ResizingDiagonallyDown,
        Direction::NorthEast | Direction::SouthWest => Interaction::ResizingDiagonallyUp,
    };
    mouse_area(space::horizontal().width(w).height(h))
        .on_press(Message::Window(WindowMsg::Resize(dir))).interaction(cursor).into()
}

pub(crate) fn border<'a>(body: Element<'a, Message>) -> Element<'a, Message> {
    use Direction::*;
    use Length::{Fill, Fixed};
    let horizontal = |a, b, c| row![
        grip(a, Fixed(16.0), Fill), grip(b, Fill, Fill), grip(c, Fixed(16.0), Fill)
    ].height(5);
    let vertical = |a, b, c| column![
        grip(a, Fill, Fixed(11.0)), grip(b, Fill, Fill), grip(c, Fill, Fixed(11.0))
    ].width(5);
    container(column![
        horizontal(NorthWest, North, NorthEast),
        row![vertical(NorthWest, West, SouthWest), body, vertical(NorthEast, East, SouthEast)].height(Fill),
        horizontal(SouthWest, South, SouthEast),
    ]).style(style::rail()).into()
}
