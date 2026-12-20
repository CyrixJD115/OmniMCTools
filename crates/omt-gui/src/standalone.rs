//! Standalone NBT documents and a separate read-only byte viewer for
//! undecodable files. A preview has no tag tree, save sink or extensions.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Font, Length, Task};
use omt_nbt::document::DocumentError;

use crate::editor::EditorTab;
use crate::style::{self, Btn};
use crate::{Message, OmniMCTools, Page};

const PAGE_BYTES: u64 = 512;

impl OmniMCTools {
    /// Both file picker and command line use this route. An editable
    /// document and a separate workspace must never own the same file.
    pub(crate) fn open_document(&mut self, path: PathBuf) {
        let canonical = crate::tabs::canonical(&path);
        if let Some(i) = self
            .docs
            .iter()
            .position(|doc| crate::tabs::canonical(doc.path()) == canonical)
        {
            self.screen = Page::Doc(i);
            self.status = format!("Already open · {}", path.display());
            return;
        }
        match StandaloneTab::open(&path) {
            Ok(mut tab) => {
                if let Some(editor) = tab.editor_mut() {
                    if let Some(i) = self.mutable_owner(&canonical) {
                        self.screen = Page::Session(i);
                        self.status = format!(
                            "Save and close {} before editing this file separately.",
                            self.sessions[i].title
                        );
                        return;
                    }
                    if self
                        .opening_write
                        .as_ref()
                        .is_some_and(|root| canonical.starts_with(root))
                    {
                        self.status =
                            "This file belongs to a world that is opening for editing.".into();
                        return;
                    }
                    editor.set_extensions(self.ext.clone());
                    self.status = format!("Opened {}", path.display());
                } else {
                    self.status = format!("Read-only hex preview · {}", path.display());
                }
                self.docs.push(tab);
                self.screen = Page::Doc(self.docs.len() - 1);
            }
            Err(e) => self.status = format!("Open failed · {e}"),
        }
    }
}

pub enum StandaloneTab {
    Nbt(Box<EditorTab>),
    Hex(HexPreview),
}

impl StandaloneTab {
    pub fn open(path: &Path) -> Result<Self, String> {
        let reason = match EditorTab::open(path) {
            Ok(tab) => return Ok(Self::Nbt(Box::new(tab))),
            Err(DocumentError::Parse { source, .. }) => source.to_string(),
            Err(DocumentError::UnknownFormat { .. }) => "Unrecognized NBT container".into(),
            Err(DocumentError::TooLarge { limit, .. }) => {
                format!("File exceeds the {} MiB NBT limit", limit / (1024 * 1024))
            }
            Err(e) => return Err(e.to_string()),
        };
        HexPreview::open(path, reason).map(Self::Hex)
    }

    pub fn title(&self) -> &String {
        match self {
            Self::Nbt(tab) => &tab.title,
            Self::Hex(preview) => &preview.title,
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Nbt(tab) => &tab.doc.path,
            Self::Hex(preview) => &preview.path,
        }
    }

    pub fn is_dirty(&self) -> bool {
        matches!(self, Self::Nbt(tab) if tab.is_dirty())
    }

    /// Only real documents can receive asynchronous editor replies.
    pub fn editor_uid(&self) -> Option<u64> {
        match self {
            Self::Nbt(tab) => Some(tab.uid),
            Self::Hex(_) => None,
        }
    }

    /// The same gate is used for extensions, shortcuts and editor messages.
    pub fn editor_mut(&mut self) -> Option<&mut EditorTab> {
        match self {
            Self::Nbt(tab) => Some(tab),
            Self::Hex(_) => None,
        }
    }
}

pub struct HexPreview {
    path: PathBuf,
    title: String,
    reason: String,
    size: u64,
    offset: u64,
    input: String,
    dump: String,
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum HexMsg {
    Offset(String),
    Jump,
    Previous,
    Next,
    Copy,
}

impl HexPreview {
    fn open(path: &Path, reason: String) -> Result<Self, String> {
        let mut preview = Self {
            path: path.to_path_buf(),
            title: format!(
                "Hex · {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            reason,
            size: 0,
            offset: 0,
            input: String::new(),
            dump: String::new(),
            error: None,
        };
        preview.read_page(0)?;
        Ok(preview)
    }

    // Read a single page directly from disk. The preview exposes the
    // original stored bytes, including headers and compressed payloads.
    fn read_page(&mut self, offset: u64) -> Result<(), String> {
        let io = |e| format!("Could not read {} ({e})", self.path.display());
        let mut file = File::open(&self.path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        if offset >= size && offset != 0 {
            return Err(format!("Offset is outside the file ({size} bytes)"));
        }
        let mut bytes = vec![0; (size - offset).min(PAGE_BYTES) as usize];
        file.seek(SeekFrom::Start(offset)).map_err(io)?;
        file.read_exact(&mut bytes).map_err(io)?;
        self.size = size;
        self.offset = offset;
        self.input = format!("0x{offset:08x}");
        self.dump = omt_nbt::tree::hexdump_at(&bytes, offset);
        Ok(())
    }

    fn jump_offset(&self) -> Result<u64, String> {
        let s = self.input.trim();
        let number = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            Some(n) => u64::from_str_radix(n, 16),
            None => s.parse(),
        };
        number.map_err(|_| "Enter a decimal or hexadecimal byte offset such as 512 or 0x200".into())
    }

    pub fn update(&mut self, msg: HexMsg) -> Task<Message> {
        self.error = None;
        let target = match msg {
            HexMsg::Offset(t) => {
                if t.len() <= 20 {
                    self.input = t;
                } else {
                    self.error = Some("Byte offset is too long".into());
                }
                return Task::none();
            }
            HexMsg::Jump => self.jump_offset(),
            HexMsg::Previous => Ok(self.offset.saturating_sub(PAGE_BYTES)),
            HexMsg::Next => Ok(self.offset.saturating_add(PAGE_BYTES)),
            HexMsg::Copy if !self.dump.is_empty() => {
                return iced::clipboard::write(self.dump.clone());
            }
            HexMsg::Copy => return Task::none(),
        };
        self.error = target.and_then(|n| self.read_page(n)).err();
        Task::none()
    }

    pub fn view(&self, index: usize) -> Element<'_, Message> {
        let send = move |m| Message::Hex(index, m);
        let control = |label: &'static str, m, enabled: bool| {
            button(text(label).size(12))
                .style(style::button_style(Btn::Standard))
                .padding([6, 10])
                .on_press_maybe(enabled.then(|| send(m)))
        };
        let end = self.size.min(self.offset.saturating_add(PAGE_BYTES));
        let range = if self.size == 0 {
            "Empty file".to_string()
        } else {
            format!("Bytes {}–{} of {}", self.offset + 1, end, self.size)
        };
        let header = row![
            text("Hex preview").size(18).color(style::fg()),
            container(text("Read only").size(12).color(style::warn()))
                .style(style::badge(style::warn()))
                .padding([4, 9]),
            space::horizontal(),
            text(range).size(13).color(style::muted()),
        ]
        .align_y(Alignment::Center)
        .spacing(12);
        let toolbar = row![
            control("Previous", HexMsg::Previous, self.offset > 0),
            control("Next", HexMsg::Next, end < self.size),
            text("Offset").size(12).color(style::muted()),
            text_input("0x00000000", &self.input)
                .id(crate::editor_view::search_id())
                .style(style::input())
                .size(13)
                .width(158)
                .on_input(move |t| send(HexMsg::Offset(t)))
                .on_submit(send(HexMsg::Jump)),
            control("Go", HexMsg::Jump, !self.input.is_empty() && self.size > 0),
            space::horizontal(),
            control("Copy page", HexMsg::Copy, !self.dump.is_empty()),
        ]
        .align_y(Alignment::Center)
        .spacing(8);
        let mut top = column![
            header,
            text(format!("NBT unavailable · {}", self.reason))
                .size(13)
                .color(style::warn()),
            toolbar,
        ]
        .spacing(10);
        if let Some(error) = &self.error {
            top = top.push(text(error).size(12).color(style::danger()));
        }
        let content = if self.dump.is_empty() {
            "No bytes to display"
        } else {
            self.dump.as_str()
        };
        let body = scrollable(text(content).size(13).font(Font::MONOSPACE))
            .direction(scrollable::Direction::Both {
                vertical: Default::default(),
                horizontal: Default::default(),
            })
            .width(Length::Fill)
            .height(Length::Fill);
        column![
            container(top)
                .style(style::card())
                .padding(12)
                .width(Length::Fill),
            container(body)
                .style(style::card_flat())
                .padding(12)
                .width(Length::Fill)
                .height(Length::Fill),
            text("Raw file bytes   ·   Absolute offset in hex   ·   16 bytes per row   ·   ASCII")
                .size(12)
                .color(style::muted()),
        ]
        .spacing(10)
        .padding(12)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn pages_keep_file_offsets_and_reject_invalid_jumps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrupt.dat");
        let mut bytes = vec![0xff; PAGE_BYTES as usize];
        bytes.extend_from_slice(b"HELLO");
        fs::write(&path, &bytes).unwrap();
        let mut tab = StandaloneTab::open(&path).unwrap();
        assert!(tab.editor_mut().is_none());
        assert!(tab.editor_uid().is_none());
        assert!(!tab.is_dirty());
        let StandaloneTab::Hex(mut preview) = tab else {
            panic!()
        };
        assert_eq!(preview.size, PAGE_BYTES + 5);
        assert!(preview.dump.starts_with("00000000  ff ff"));
        assert!(preview.dump.ends_with("00000200\n"));
        assert!(!preview.dump.contains("HELLO"));
        let _ = preview.update(HexMsg::Next);
        assert!(preview.dump.starts_with("00000200  48 45 4c 4c 4f"));
        assert!(preview.dump.contains("|HELLO|"));
        assert!(preview.dump.ends_with("00000205\n"));
        let _ = preview.update(HexMsg::Previous);
        for offset in ["512", "0X200"] {
            let _ = preview.update(HexMsg::Offset(offset.into()));
            let _ = preview.update(HexMsg::Jump);
            assert_eq!(preview.offset, 512);
        }
        for invalid in ["18446744073709551615", "517", "0x", "-1"] {
            let _ = preview.update(HexMsg::Offset(invalid.into()));
            let _ = preview.update(HexMsg::Jump);
            assert!(preview.error.is_some());
            assert_eq!(preview.offset, 512);
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn oversized_file_only_exposes_a_single_page() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let limit = omt_nbt::container::DOCUMENT_LIMIT as u64;
        file.as_file().set_len(limit + 1).unwrap();
        let StandaloneTab::Hex(mut preview) = StandaloneTab::open(file.path()).unwrap() else {
            panic!()
        };
        assert_eq!(preview.size, limit + 1);
        assert!(preview.reason.contains("MiB"));
        assert_eq!(preview.dump.lines().count(), PAGE_BYTES as usize / 16 + 1);
        let _ = preview.update(HexMsg::Offset(limit.to_string()));
        let _ = preview.update(HexMsg::Jump);
        assert_eq!(preview.dump.lines().count(), 2);
        assert_eq!(preview.offset, limit);
    }

    #[test]
    fn empty_file_has_no_bytes_and_missing_files_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.dat");
        assert!(StandaloneTab::open(&path).is_err());
        assert!(StandaloneTab::open(dir.path()).is_err());
        fs::write(&path, []).unwrap();
        let StandaloneTab::Hex(preview) = StandaloneTab::open(&path).unwrap() else {
            panic!()
        };
        assert!(preview.dump.is_empty());
        assert_eq!(preview.size, 0);
    }

    #[test]
    fn shortcut_and_extension_messages_cannot_write_a_preview() {
        use crate::editor::EditorMsg;
        let dir = tempfile::tempdir().unwrap();
        let mut app = OmniMCTools::initial_state(Default::default(), dir.path().join("extensions"));
        let path = dir.path().join("corrupt.dat");
        let bytes = [0xff, 0x80, 0x03, 0x00];
        fs::write(&path, bytes).unwrap();
        let _ = app.update(Message::FilePicked(Some(path.clone())));
        let _ = app.update(Message::FilePicked(Some(dir.path().join("./corrupt.dat"))));
        assert_eq!(app.docs.len(), 1);
        assert_eq!(app.screen, Page::Doc(0));
        assert!(app.docs[0].editor_mut().is_none());
        for message in [
            Message::HotkeySave,
            Message::HotkeyUndo,
            Message::HotkeyRedo,
            Message::Doc(0, EditorMsg::Save),
            Message::Doc(0, EditorMsg::RunAction("test/action".into())),
            Message::Doc(0, EditorMsg::PasteFromClipboard("{value:1}".into())),
            Message::DocReply(0, EditorMsg::Save),
        ] {
            let _ = app.update(message);
        }
        assert!(!app.docs[0].is_dirty());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!dir.path().join("corrupt.dat.omt_backup").exists());
        let _ = app.update(Message::CloseTab);
        assert!(app.docs.is_empty());
    }

    #[test]
    fn normal_documents_are_editable_and_respect_pending_world_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = OmniMCTools::initial_state(Default::default(), dir.path().join("extensions"));
        let path = dir.path().join("level.dat");
        fs::write(&path, [10, 0, 0, 0]).unwrap();
        app.opening_write = Some(crate::tabs::canonical(dir.path()));
        app.open_document(path.clone());
        assert!(app.docs.is_empty());
        app.opening_write = None;
        app.open_document(path.clone());
        app.open_document(path);
        assert_eq!(app.docs.len(), 1);
        assert!(app.docs[0].editor_mut().unwrap().ext.is_some());
        assert!(!app.reserve_world(crate::App::WorldEditor, dir.path()));
        assert_eq!(app.screen, Page::Doc(0));
    }
}
