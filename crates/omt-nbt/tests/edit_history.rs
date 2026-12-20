use omt_nbt::{Tag, edit::{ChildId, EditOp, TagPath, UndoStack}, snbt::from_snbt};

#[test]
fn move_and_append_preserve_original_slots() {
    let mut root = from_snbt("{a:[1,2,3],b:[4],c:5}").unwrap();
    let a = TagPath::root().push_key("a");
    let b = TagPath::root().push_key("b");
    let start = root.clone();
    let mut edits = UndoStack::default();
    edits.edit(&mut root, |r| EditOp::prepare_move(r, &a, &ChildId::Index(1), &b, "", None)).unwrap();
    assert_eq!(root, from_snbt("{a:[1,3],b:[4,2],c:5}").unwrap());
    edits.edit(&mut root, |r| EditOp::prepare_insert_index(r, &b, None, Tag::Int(8))).unwrap();
    edits.edit(&mut root, |r| EditOp::prepare_remove(r, &TagPath::root(), &ChildId::Key("a".into()))).unwrap();
    let end = root.clone();
    while edits.undo(&mut root).unwrap() {}
    assert_eq!(root, start);
    while edits.redo(&mut root).unwrap() {}
    assert_eq!(root, end);
}

#[test]
fn moved_list_siblings_shift_and_cycles_are_refused() {
    let mut root = from_snbt("[{x:1},{y:2}]").unwrap();
    let start = root.clone();
    let src = TagPath::root();
    let dest = src.clone().push_index(1);
    assert!(EditOp::prepare_move(&root, &src, &ChildId::Index(1), &dest, "bad", None).is_err());
    let op = EditOp::prepare_move(&root, &src, &ChildId::Index(0), &dest, "a", None).unwrap();
    op.apply(&mut root).unwrap();
    assert_eq!(root, from_snbt("[{y:2,a:{x:1}}]").unwrap());
    op.invert().apply(&mut root).unwrap();
    assert_eq!(root, start);
}

#[test]
fn revision_tracks_branches_and_saved_coalescing_boundaries() {
    let mut root = Tag::Int(0);
    let mut undo = UndoStack::default();
    let p = TagPath::root();
    undo.push_set_coalescing(&p, Tag::Int(1), &mut root).unwrap();
    let saved = undo.checkpoint();
    undo.push_set_coalescing(&p, Tag::Int(2), &mut root).unwrap();
    undo.undo(&mut root).unwrap();
    assert_eq!((root.clone(), undo.revision()), (Tag::Int(1), saved));
    undo.undo(&mut root).unwrap();
    undo.push_set_coalescing(&p, Tag::Int(3), &mut root).unwrap();
    assert_ne!(undo.revision(), saved);
}
