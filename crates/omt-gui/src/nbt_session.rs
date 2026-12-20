//! NBT Editor world session: UMT's editor with its side tabs (World
//! Settings · Chunk Locator · LevelDB Search), a world tree of files and
//! players, and multi-document NBT tabs whose saves go back into the
//! workspace (region chunks, LevelDB keys, files) — the original world is
//! only replaced on the session's Save.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Element, Length, Task};
use omt_nbt::{ByteOrder, Nbt, NbtDocument, Tag};

use crate::editor::{EditorMsg, EditorTab, Sink};
use crate::ldb_view::{LdbMsg, LdbView};
use crate::locator::{LocMsg, Locator, OpenWhat};
use crate::session::{Store, WorldSession};
use crate::style::{self, Btn};
use crate::world_settings::{WorldSettings, WsMsg, write_workspace_file};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    WorldSettings,
    Locator,
    LevelDb,
    Doc(usize),
}

#[derive(Debug, Clone)]
enum Entry {
    File(PathBuf),
    Key(Vec<u8>),
}

#[derive(Debug, Clone)]
pub enum NbtMsg {
    Page(Page),
    OpenEntry(usize),
    CloseDoc(usize),
    Doc(usize, EditorMsg),
    DocReply(u64, EditorMsg),
    Ws(WsMsg),
    Loc(LocMsg),
    Ldb(LdbMsg),
}

pub struct NbtSession {
    page: Page,
    docs: Vec<EditorTab>,
    /// Shared extension manager, handed to every opened document.
    ext: Option<std::sync::Arc<omt_script::Manager>>,
    entries: Vec<(String, Entry)>,
    ws: WorldSettings,
    loc: Locator,
    ldb: LdbView,
    pub status: String,
}

/// Offline player-name resolution (UMT resolves via the Mojang API; OMT
/// stays offline and reads the launcher's `usercache.json` when present).
fn usercache(origin: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for dir in origin.ancestors().take(4) {
        let Ok(text) = std::fs::read_to_string(dir.join("usercache.json")) else { continue };
        if let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&text) {
            for it in items {
                if let (Some(n), Some(u)) = (it["name"].as_str(), it["uuid"].as_str()) {
                    out.entry(u.to_lowercase()).or_insert_with(|| n.to_string());
                }
            }
        }
    }
    out
}

fn list_dat(dir: &Path, prefix: &str, out: &mut Vec<(String, Entry)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "dat")).collect();
    v.sort();
    for p in v {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        out.push((format!("{prefix}{name}"), Entry::File(p)));
    }
}

/// A chunk group and a raw LevelDB tab can refer to the same actor.
/// Keep one editable copy even when the routes to it differ.
fn overlaps(a: &Sink, b: &Sink) -> bool {
    match (a, b) {
        (Sink::BedrockActors(keys), Sink::BedrockKey(key) | Sink::BedrockSequence(key))
        | (Sink::BedrockKey(key) | Sink::BedrockSequence(key), Sink::BedrockActors(keys)) => keys.contains(key),
        (Sink::BedrockActors(left), Sink::BedrockActors(right)) => {
            let occupied: HashSet<_> = left.iter().collect();
            right.iter().any(|k| occupied.contains(k))
        }
        (Sink::BedrockKey(a), Sink::BedrockSequence(b)) | (Sink::BedrockSequence(a), Sink::BedrockKey(b)) => a == b,
        _ => a == b,
    }
}

impl NbtSession {
    pub fn new(sess: &WorldSession, nether_default: i32, ext: std::sync::Arc<omt_script::Manager>) -> Self {
        let root = sess.root();
        let bedrock = sess.edition() == omt_world::Edition::Bedrock;
        let mut entries = vec![("📄 level.dat".to_string(), Entry::File(root.join("level.dat")))];
        match &sess.store {
            Some(Store::Java(w)) => {
                let names = usercache(&sess.origin());
                let pdir = w.players_dir();
                for uuid in w.list_players().unwrap_or_default() {
                    let label = match names.get(&uuid.to_lowercase()) {
                        Some(n) => format!("👤 {n}"),
                        None => format!("👤 {uuid}"),
                    };
                    entries.push((label, Entry::File(pdir.join(format!("{uuid}.dat")))));
                }
                list_dat(&root.join("data/minecraft"), "🗄 data/", &mut entries);
                list_dat(&root.join("data"), "🗄 data/", &mut entries);
                for dim in ["overworld", "the_nether", "the_end"] {
                    list_dat(&root.join(format!("dimensions/minecraft/{dim}/data/minecraft")), &format!("🗄 {dim}/"), &mut entries);
                }
            }
            Some(Store::Bedrock(w)) => {
                let keys = w.key_index().unwrap_or_default();
                let mut named: Vec<(String, Vec<u8>)> = keys
                    .into_iter()
                    .filter_map(|(k, _)| match omt_bedrock::keys::decode_key(&k) {
                        omt_bedrock::keys::DbKey::LocalPlayer => Some(("👤 Local Player".to_string(), k)),
                        omt_bedrock::keys::DbKey::Player { .. } => Some((format!("👤 {}", String::from_utf8_lossy(&k)), k)),
                        omt_bedrock::keys::DbKey::Other if k.iter().all(|b| b.is_ascii_graphic()) => {
                            let s = String::from_utf8_lossy(&k).into_owned();
                            let icon = if s.starts_with("player") { "👤" } else if s.starts_with("map_") { "🗺" } else { "🗄" };
                            Some((format!("{icon} {s}"), k))
                        }
                        _ => None,
                    })
                    .collect();
                named.sort_by(|a, b| a.0.cmp(&b.0));
                entries.extend(named.into_iter().map(|(l, k)| (l, Entry::Key(k))));
            }
            None => {}
        }
        Self {
            page: Page::WorldSettings,
            docs: Vec::new(),
            ext: Some(ext),
            entries,
            ws: WorldSettings::load(&root, bedrock),
            loc: Locator::new(nether_default),
            ldb: LdbView::default(),
            status: String::new(),
        }
    }

    pub fn dirty_docs(&self) -> usize {
        self.docs.iter().filter(|d| d.is_dirty()).count() + usize::from(self.ws.dirty())
    }

    /// The open documents (extension actions reach their tabs).
    pub(crate) fn docs_mut(&mut self) -> &mut Vec<EditorTab> {
        &mut self.docs
    }

    fn push_doc(&mut self, mut tab: EditorTab) {
        // There must be only one editable copy of a given file or key.
        if let Some(i) = self.docs.iter().position(|doc| overlaps(&doc.sink, &tab.sink)) {
            if self.docs[i].sink != tab.sink {
                self.status = format!("Close {} first. It edits one or more of the same entities.", self.docs[i].title);
            }
            self.page = Page::Doc(i);
            return;
        }
        if let Some(mgr) = self.ext.clone() {
            tab.set_extensions(mgr);
        }
        self.docs.push(tab);
        self.page = Page::Doc(self.docs.len() - 1);
    }

    fn open_key(&mut self, store: &Store, key: &[u8], title: String) {
        let Store::Bedrock(w) = store else { return };
        let Ok(Some(v)) = w.raw_get(key) else {
            self.status = "key not found".into();
            return;
        };
        use omt_bedrock::keys::{DbKey, decode_key};
        match decode_key(key) {
            DbKey::Digp { .. } => {
                self.status = "Actor index. Open the chunk’s entities in Chunk Locator.".into();
                return;
            }
            DbKey::Actor { .. } if actor_record(&v).is_none() => {
                self.status = "Incomplete actor. Use the LevelDB hex view to inspect it.".into();
                return;
            }
            _ => {}
        }
        match decode_le(&v) {
            Some((nbt, single, hints, entry_hints)) => {
                let sink = if single { Sink::BedrockKey(key.to_vec()) } else { Sink::BedrockSequence(key.to_vec()) };
                let mut tab = EditorTab::from_nbt(title, nbt, ByteOrder::Little, sink);
                if !single {
                    tab.entry_hints = entry_hints;
                } else {
                    tab.doc.list_hints = hints;
                }
                self.push_doc(tab);
            }
            None => self.status = "this value is not NBT — see the hex view in LevelDB Search".into(),
        }
    }

    fn open_chunk(&mut self, store: &Store, what: OpenWhat, dim: u8, x: i32, z: i32) {
        match (store, what) {
            (Store::Java(w), OpenWhat::Chunk | OpenWhat::Entities | OpenWhat::BlockEntities) => {
                let kind = if what == OpenWhat::Entities { "entities" } else { "region" };
                let Some(dir) = w.dimension_subdir(dim, kind) else { return };
                let region = dir.join(format!("r.{}.{}.mca", x.div_euclid(32), z.div_euclid(32)));
                let loaded = omt_java::RegionFile::open(&region).ok().and_then(|r| {
                    let raw = r.read_raw_from_file(x, z).ok()?;
                    let (nbt, used, hints) = omt_nbt::read_prefix_with_hints(&raw, ByteOrder::Big).ok()?;
                    (used == raw.len()).then_some((nbt, hints))
                });
                match loaded {
                    Some((nbt, hints)) => {
                        let title = format!("{} {x}:{z}", if kind == "entities" { "Entities" } else { "Chunk" });
                        let mut tab = EditorTab::from_nbt(title, nbt, ByteOrder::Big, Sink::JavaChunk { region, x, z });
                        tab.doc.list_hints = hints;
                        self.push_doc(tab);
                    }
                    None => self.status = format!("no {kind} data for chunk {x}:{z}"),
                }
            }
            (Store::Bedrock(w), OpenWhat::Entities) => {
                let ids = match w.raw_get(&omt_bedrock::keys::digp_key(x, z, dim)) {
                    Ok(ids) => ids.unwrap_or_default(),
                    Err(e) => {
                        self.status = format!("Cannot read the entity index. {e}");
                        return;
                    }
                };
                if !ids.len().is_multiple_of(8) {
                    self.status = format!("Incomplete entity index in chunk {x}:{z}");
                    return;
                }
                let mut keys = Vec::new();
                let mut entries = Vec::new();
                let mut actor_hints = Vec::new();
                let mut seen = HashSet::new();
                for id in ids.as_chunks::<8>().0 {
                    if !seen.insert(id) {
                        self.status = format!("Duplicate actor in the entity index for chunk {x}:{z}");
                        return;
                    }
                    let k = omt_bedrock::keys::actor_key(*id);
                    if let Ok(Some(v)) = w.raw_get(&k)
                        && let Some((n, hints)) = actor_record(&v)
                    {
                        keys.push(k);
                        entries.push(n.tag);
                        actor_hints.push(hints);
                    }
                }
                if entries.len() != ids.len() / 8 {
                    self.status = format!("{} missing or invalid actors in chunk {x}:{z}", ids.len() / 8 - entries.len());
                } else if entries.is_empty() {
                    self.status = format!("no entities in chunk {x}:{z}");
                }
                if entries.is_empty() {
                    return;
                }
                let nbt = Nbt { name: String::new(), tag: Tag::Compound(vec![("entries".into(), Tag::List(entries))]) };
                let mut tab = EditorTab::from_nbt(format!("Entities {x}:{z}"), nbt, ByteOrder::Little, Sink::BedrockActors(keys));
                tab.entry_hints = actor_hints;
                self.push_doc(tab);
            }
            (Store::Bedrock(_), _) => {
                let key = omt_bedrock::keys::chunk_record(x, z, dim, omt_bedrock::keys::tag::BLOCK_ENTITIES);
                self.open_key(store, &key, format!("Block Entities {x}:{z}"));
            }
        }
    }

    /// Write a document's pending save into the workspace store.
    fn write_pending(&mut self, store: &Store, i: usize) -> bool {
        let Some(tab) = self.docs.get(i) else { return false };
        if !tab.pending_save {
            return false;
        }
        let result: Result<(), String> = (|| {
            match (&tab.sink, store) {
                (Sink::WorkspaceFile(p), _) => {
                    if self.ws.changes(p) {
                        return Err("this file also has edits in World Settings. Revert one copy before saving.".into());
                    }
                    let bytes = tab.sink_bytes()?;
                    write_workspace_file(p, &bytes)
                }
                (Sink::JavaChunk { region, x, z }, _) => {
                    // This sink is created only from an existing chunk. Never
                    // reconstruct an unreadable region as an empty world.
                    let bytes = tab.sink_bytes()?;
                    let old = std::fs::read(region).map_err(|e| e.to_string())?;
                    let r = omt_java::RegionFile::from_bytes(region, &old).map_err(|e| e.to_string())?;
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
                    let mut patches = omt_java::region::RegionPatches::default();
                    patches.insert(*x, *z, &bytes).map_err(|e| e.to_string())?;
                    let image = r.with_patches(&old, patches, now).map_err(|e| e.to_string())?;
                    write_workspace_file(region, &image)
                }
                (Sink::BedrockKey(k) | Sink::BedrockSequence(k), Store::Bedrock(w)) => {
                    if matches!(omt_bedrock::keys::decode_key(k), omt_bedrock::keys::DbKey::Actor { .. }) {
                        let raw = w.raw_get(k).map_err(|e| e.to_string())?.ok_or("an entity is missing")?;
                        validate_actor(&raw, tab.doc.root())?;
                    }
                    let bytes = tab.sink_bytes()?;
                    w.raw_put_many(&[(k.clone(), bytes)]).map_err(|e| e.to_string())
                }
                (Sink::BedrockActors(keys), Store::Bedrock(w)) => {
                    let entries = tab.sequence_entries()?;
                    if entries.len() != keys.len() {
                        return Err("add/remove of whole entities is not supported here — edit their fields".into());
                    }
                    let mut kvs = Vec::new();
                    for (index, (k, e)) in keys.iter().zip(entries).enumerate() {
                        let raw = w.raw_get(k).map_err(|e| e.to_string())?.ok_or("an entity is missing")?;
                        validate_actor(&raw, e)?;
                        kvs.push((k.clone(), tab.entry_bytes(index, e)?));
                    }
                    w.raw_put_many(&kvs).map_err(|e| e.to_string())
                }
                _ => Err("this document cannot be saved into this world".into()),
            }
        })();
        let tab = &mut self.docs[i];
        match result {
            Ok(()) => {
                if let Sink::WorkspaceFile(path) = &tab.sink {
                    self.ws.replace_file(path, &tab.doc);
                }
                tab.mark_saved("saved into the workspace — Save the world to keep it".into());
                true
            }
            Err(e) => {
                tab.pending_save = false;
                tab.status = format!("save FAILED: {e}");
                false
            }
        }
    }

    /// Flush every committed tab edit into the workspace before Save or
    /// Save As. The origin stays intact if any document fails.
    pub(crate) fn flush_edits(&mut self, sess: &mut WorldSession) -> Result<(), String> {
        let store = sess.store.as_ref().ok_or("The workspace is closed.")?;
        for i in 0..self.docs.len() {
            if self.docs[i].is_dirty() {
                self.docs[i].pending_save = true;
                if !self.write_pending(store, i) {
                    self.page = Page::Doc(i);
                    return Err(format!("{} · {}", self.docs[i].title, self.docs[i].status));
                }
                sess.modified = true;
            }
        }
        if self.ws.dirty() {
            self.apply_form(sess);
            if self.ws.dirty() {
                self.page = Page::WorldSettings;
                return Err(self.ws.status.clone());
            }
        }
        Ok(())
    }

    fn apply_form(&mut self, sess: &mut WorldSession) {
        // Detect conflict before writing. A clean raw tab of a changed file
        // is closed so it cannot later overwrite these updates with stale NBT.
        let mut stale = Vec::new();
        for (i, doc) in self.docs.iter().enumerate() {
            if let Sink::WorkspaceFile(path) = &doc.sink && self.ws.changes(path) {
                if doc.is_dirty() {
                    self.ws.status = format!("{} also has raw edits. Revert one copy before applying.", doc.title);
                    return;
                }
                stale.push(i);
            }
        }
        if self.ws.update(WsMsg::Apply) {
            sess.modified = true;
            for i in stale.into_iter().rev() {
                self.docs.remove(i);
            }
            if matches!(self.page, Page::Doc(_)) {
                self.page = Page::WorldSettings;
            }
        }
    }

    pub fn update(&mut self, sess: &mut WorldSession, msg: NbtMsg) -> Task<NbtMsg> {
        let store = sess.store.clone();
        match msg {
            NbtMsg::Page(p) => {
                self.page = p;
                if p == Page::Locator && !self.loc.is_loaded() {
                    return self.loc.load(store).map(NbtMsg::Loc);
                }
                if p == Page::LevelDb && !self.ldb.is_loaded() {
                    return self.ldb.load(store).map(NbtMsg::Ldb);
                }
            }
            NbtMsg::OpenEntry(i) => {
                let Some((label, entry)) = self.entries.get(i).cloned() else { return Task::none() };
                match entry {
                    Entry::File(p) => match NbtDocument::load(&p) {
                        Ok(doc) => {
                            let title = label.split_once(' ').map(|x| x.1.to_string()).unwrap_or(label);
                            self.push_doc(EditorTab::with_doc(doc, title, Sink::WorkspaceFile(p)));
                        }
                        Err(e) => self.status = format!("open failed: {e}"),
                    },
                    Entry::Key(k) => {
                        if let Some(s) = &store {
                            self.open_key(s, &k, label.split_once(' ').map(|x| x.1.to_string()).unwrap_or(label));
                        }
                    }
                }
            }
            NbtMsg::CloseDoc(i) => {
                if i < self.docs.len() {
                    if self.docs[i].is_dirty() && !self.docs[i].status.starts_with("unsaved") {
                        self.docs[i].status = "unsaved changes — press ✕ again to discard them".into();
                        return Task::none();
                    }
                    self.docs.remove(i);
                    self.page = if self.docs.is_empty() { Page::WorldSettings } else { Page::Doc(i.min(self.docs.len() - 1)) };
                }
            }
            NbtMsg::DocReply(uid, m) => {
                if let Some(i) = self.docs.iter().position(|d| d.uid == uid) {
                    return self.update(sess, NbtMsg::Doc(i, m));
                }
            }
            NbtMsg::Doc(i, m) => {
                if let Some(tab) = self.docs.get_mut(i) {
                    let uid = tab.uid;
                    let tasks = tab.update(m);
                    if tab.pending_save
                        && let Some(s) = &store
                        && self.write_pending(s, i)
                    {
                        sess.modified = true;
                    }
                    return Task::batch(tasks.into_iter().map(move |t| t.map(move |m| NbtMsg::DocReply(uid, m))));
                }
            }
            NbtMsg::Ws(WsMsg::Apply) => self.apply_form(sess),
            NbtMsg::Ws(m) => {
                if self.ws.update(m) {
                    sess.modified = true;
                }
            }
            NbtMsg::Loc(m) => {
                let (task, open) = self.loc.update(m, store.clone());
                if let (Some((what, dim, x, z)), Some(s)) = (open, &store) {
                    self.open_chunk(s, what, dim, x, z);
                }
                return task.map(NbtMsg::Loc);
            }
            NbtMsg::Ldb(m) => {
                let (task, open) = self.ldb.update(m, store.clone());
                if let (Some(k), Some(s)) = (open, &store) {
                    self.open_key(s, &k, crate::ldb_view::describe(&k));
                }
                return task.map(NbtMsg::Ldb);
            }
        }
        Task::none()
    }

    /// Route a global hotkey to the active document.
    pub fn active_doc(&self) -> Option<usize> {
        match self.page {
            Page::Doc(i) if i < self.docs.len() => Some(i),
            _ => None,
        }
    }

    pub fn view<'a>(&'a self, sess: &'a WorldSession, friendly: bool) -> Element<'a, NbtMsg> {
        let bedrock = sess.edition() == omt_world::Edition::Bedrock;
        let nav = |label: &'static str, p: Page| {
            button(text(label).size(13))
                .on_press(NbtMsg::Page(p))
                .width(Length::Fill)
                .style(style::button_style(if self.page == p { Btn::Primary } else { Btn::Ghost }))
        };
        let mut side = column![nav("⚙  World Settings", Page::WorldSettings), nav("🗺  Chunk Locator", Page::Locator)].spacing(2);
        if bedrock {
            side = side.push(nav("🔎  LevelDB Search", Page::LevelDb));
        }
        if !self.docs.is_empty() {
            side = side.push(text("Open documents").size(12).color(style::muted()));
            for (i, d) in self.docs.iter().enumerate() {
                let dot = if d.is_dirty() { " ●" } else { "" };
                side = side.push(
                    row![
                        button(text(format!("{}{dot}", d.title)).size(12))
                            .on_press(NbtMsg::Page(Page::Doc(i)))
                            .width(Length::Fill)
                            .style(style::button_style(if self.page == Page::Doc(i) { Btn::Primary } else { Btn::Ghost })),
                        button(text("✕").size(10)).on_press(NbtMsg::CloseDoc(i)).style(style::button_style(Btn::Ghost)),
                    ]
                    .align_y(iced::Alignment::Center),
                );
            }
        }
        let files = self.entries.iter().enumerate().fold(column![].spacing(1), |c, (i, (label, _))| {
            c.push(button(text(label.clone()).size(12)).on_press(NbtMsg::OpenEntry(i)).width(Length::Fill).style(style::button_style(Btn::Ghost)))
        });
        let sidebar = column![
            side,
            iced::widget::rule::horizontal(1.0),
            text(format!("World files ({})", self.entries.len())).size(12).color(style::muted()),
            scrollable(files).height(Length::Fill),
            text(self.status.clone()).size(11).color(style::warn()),
        ]
        .spacing(6)
        .padding(8)
        .width(250);
        let main: Element<'a, NbtMsg> = match self.page {
            Page::WorldSettings => self.ws.view().map(NbtMsg::Ws),
            Page::Locator => self.loc.view(bedrock).map(NbtMsg::Loc),
            Page::LevelDb => self.ldb.view().map(NbtMsg::Ldb),
            Page::Doc(i) => match self.docs.get(i) {
                Some(tab) => container(crate::editor_view::view(tab, friendly, std::rc::Rc::new(move |m| NbtMsg::Doc(i, m)))).padding(8).into(),
                None => space::vertical().into(),
            },
        };
        row![container(sidebar).height(Length::Fill).style(style::panel()), container(main).width(Length::Fill).height(Length::Fill)].into()
    }
}

fn actor_record(raw: &[u8]) -> Option<(Nbt, omt_nbt::ListHints)> {
    let (nbt, used, hints) = omt_nbt::read_prefix_with_hints(raw, ByteOrder::Little).ok()?;
    (used == raw.len() && nbt.name.is_empty() && matches!(nbt.tag.get("UniqueID"), Some(Tag::Long(_))))
        .then_some((nbt, hints))
}

fn validate_actor(raw: &[u8], edited: &Tag) -> Result<(), String> {
    let (original, _) = actor_record(raw).ok_or("the saved actor record is incomplete")?;
    if original.tag.get("UniqueID") != edited.get("UniqueID") {
        return Err("keep each actor at its original index with the same UniqueID".into());
    }
    Ok(())
}

/// Parse a Bedrock value as one LE root (`true`) or a sequence of roots
/// wrapped as `{entries: [...]}` (`false`).
/// Decode one value into an editor document, capturing empty-list element
/// types (root hints for single roots, per-entry hints for sequences) so
/// saving without edits reproduces the original bytes.
fn decode_le(v: &[u8]) -> Option<(Nbt, bool, omt_nbt::ListHints, Vec<omt_nbt::ListHints>)> {
    let mut entries = Vec::new();
    let mut entry_hints = Vec::new();
    let mut pos = 0;
    if v.is_empty() {
        return None;
    }
    while pos < v.len() {
        let (n, used, hints) = omt_nbt::read_prefix_with_hints(&v[pos..], ByteOrder::Little).ok()?;
        if pos == 0 && used == v.len() {
            return Some((n, true, hints, Vec::new()));
        }
        // A valid prefix is insufficient. Reject bytes the wrapper cannot
        // preserve instead of accepting a partial document and truncating it.
        if used == 0 || !n.name.is_empty() || !matches!(n.tag, Tag::Compound(_)) {
            return None;
        }
        entries.push(n.tag);
        entry_hints.push(hints);
        pos += used;
    }
    Some((Nbt { name: String::new(), tag: Tag::Compound(vec![("entries".into(), Tag::List(entries))]) }, false, Default::default(), entry_hints))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_save_flushes_tabs_and_stops_on_invalid_edits() {
        let temp = tempfile::tempdir().unwrap();
        let origin = temp.path().join("world");
        std::fs::create_dir_all(origin.join("region")).unwrap();
        let nbt = Nbt {
            name: String::new(),
            tag: omt_nbt::snbt::from_snbt("{Data:{LevelName:'original',Time:5L,spawn:{pos:[I;1,2,3]}}}").unwrap(),
        };
        let bytes = omt_nbt::Container::Gzip.encode(&omt_nbt::write(&nbt, ByteOrder::Big).unwrap());
        std::fs::write(origin.join("level.dat"), &bytes).unwrap();
        let mut sess = WorldSession::open(crate::session::App::NbtEditor, &origin, &temp.path().join("workspaces")).unwrap();
        let manager = std::sync::Arc::new(omt_script::Manager::open(temp.path().join("extensions")));
        let mut ui = NbtSession::new(&sess, 100, manager);
        for _ in 0..2 {
            drop(ui.update(&mut sess, NbtMsg::OpenEntry(0)));
        }
        assert_eq!(ui.docs.len(), 1);
        let doc = &mut ui.docs[0];
        doc.update(EditorMsg::Select(".Data.Time".into()));
        doc.update(EditorMsg::ValueInput("125L".into()));
        doc.update(EditorMsg::CommitValue);
        assert_eq!(ui.dirty_docs(), 1);
        ui.flush_edits(&mut sess).unwrap();
        assert!(sess.modified);
        assert_eq!(ui.dirty_docs(), 0);
        assert_eq!(std::fs::read(origin.join("level.dat")).unwrap(), bytes);

        // The form draft cannot silently override pending raw edits.
        ui.ws.update(WsMsg::Edit(0, "changed".into()));
        ui.docs[0].update(EditorMsg::ValueInput("150L".into()));
        ui.docs[0].update(EditorMsg::CommitValue);
        ui.page = Page::WorldSettings;
        assert!(ui.flush_edits(&mut sess).is_err());
        assert_eq!(ui.page, Page::Doc(0));
        assert_eq!(ui.dirty_docs(), 2);
        ui.docs[0].update(EditorMsg::Undo);
        // Invalid coordinate arity must not leak any partially applied fields.
        ui.ws.update(WsMsg::Edit(1, "4 5".into()));
        assert!(ui.flush_edits(&mut sess).is_err());
        assert_eq!(ui.page, Page::WorldSettings);
        ui.ws.update(WsMsg::Edit(1, "4 5 6".into()));
        ui.flush_edits(&mut sess).unwrap();
        assert_eq!(ui.dirty_docs(), 0);
        let backup = sess.save().unwrap();
        assert_eq!(std::fs::read(backup.join("level.dat")).unwrap(), bytes);
        let saved = NbtDocument::load(&origin.join("level.dat")).unwrap();
        let data = saved.root().get("Data").unwrap();
        assert_eq!(data.get("Time"), Some(&Tag::Long(125)));
        assert_eq!(data.get("LevelName"), Some(&Tag::String("changed".into())));
        assert_eq!(data.get("spawn").unwrap().get("pos"), Some(&Tag::IntArray(vec![4, 5, 6])));
        sess.close();
    }

    #[test]
    fn actor_edit_routes_share_the_same_records() {
        let key = omt_bedrock::keys::actor_key([1; 8]);
        let group = Sink::BedrockActors(vec![key.clone(), omt_bedrock::keys::actor_key([2; 8])]);
        let raw = Sink::BedrockKey(key.clone());
        assert!(overlaps(&raw, &group));
        assert!(overlaps(&group, &raw));
        assert!(overlaps(&group, &Sink::BedrockActors(vec![key])));
        assert!(!overlaps(&group, &Sink::BedrockKey(omt_bedrock::keys::actor_key([3; 8]))));
        assert!(decode_le(&[]).is_none());
    }

    #[test]
    fn actor_keys_cannot_be_reassigned_or_truncated() {
        let nbt = Nbt { name: String::new(), tag: omt_nbt::snbt::from_snbt("{UniqueID:15L}").unwrap() };
        let mut bytes = omt_nbt::write(&nbt, ByteOrder::Little).unwrap();
        assert!(validate_actor(&bytes, &nbt.tag).is_ok());
        let other = omt_nbt::snbt::from_snbt("{UniqueID:16L}").unwrap();
        assert!(validate_actor(&bytes, &other).is_err());
        bytes.push(1);
        assert!(validate_actor(&bytes, &nbt.tag).is_err());
    }

    #[test]
    fn bedrock_sequence_preserves_all_roots_and_typed_empty_lists() {
        // Two unnamed compounds, one with an empty list of compounds.
        let bytes = [10, 0, 0, 9, 1, 0, b'a', 10, 0, 0, 0, 0, 0, 10, 0, 0, 0];
        assert!(decode_le(&bytes[..13]).unwrap().1);
        assert!(decode_le(&bytes[..14]).is_none(), "truncated second root");
        let (nbt, single, _, hints) = decode_le(&bytes).unwrap();
        assert!(!single);
        let mut doc = EditorTab::from_nbt("entities".into(), nbt, ByteOrder::Little, Sink::BedrockSequence(vec![]));
        doc.entry_hints = hints;
        assert_eq!(doc.sequence_entries().unwrap().len(), 2);
        assert_eq!(doc.sink_bytes().unwrap(), bytes);
        *doc.doc.root_mut() = Tag::compound();
        assert!(doc.sink_bytes().is_err(), "an invalid wrapper must never empty the record");
    }
}
