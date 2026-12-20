use super::*;
use omt_nbt::{ByteOrder, Nbt};

fn tab(text: &str) -> EditorTab {
    let nbt = Nbt { name: String::new(), tag: from_snbt(text).unwrap() };
    EditorTab::from_nbt("test".into(), nbt, ByteOrder::Big, Sink::File)
}

#[test]
fn search_reveals_first_match_once_and_updates_after_edits() {
    let mut t = tab("{data:{animal:'cow',mob:'cow'}}");
    t.update(EditorMsg::ToggleExpand(String::new()));
    t.update(EditorMsg::SearchInput("cow".into()));
    assert_eq!(t.search_hit_count(), 2);
    assert_eq!(t.selected_row().unwrap().label, "animal");
    t.update(EditorMsg::SearchNext);
    assert_eq!(t.selected_row().unwrap().label, "mob");
    t.update(EditorMsg::ValueInput("'pig'".into()));
    t.update(EditorMsg::CommitValue);
    assert_eq!(t.search_hit_count(), 1);
    t.update(EditorMsg::Undo);
    assert_eq!(t.search_hit_count(), 2);
    assert_eq!(from_snbt(&t.value_input).unwrap(), Tag::String("cow".into()));
    t.update(EditorMsg::SearchInput("unmatched".into()));
    assert_eq!(t.search_hit_count(), 0);
}

#[test]
fn edit_root_compound_and_branch_after_save() {
    let mut t = tab("{}");
    t.update(EditorMsg::Select(String::new()));
    t.update(EditorMsg::AddNameInput("foo".into()));
    t.update(EditorMsg::CommitAddChild);
    assert_eq!(t.doc.root().get("foo"), Some(&Tag::Byte(0)));
    t.mark_saved("saved".into());
    t.update(EditorMsg::Undo);
    t.update(EditorMsg::AddNameInput("bar".into()));
    t.update(EditorMsg::CommitAddChild);
    assert!(t.is_dirty(), "same-length undo branch still needs saving");
    t.update(EditorMsg::Select(".bar".into()));
    assert_eq!(t.name_input, "bar");
    t.update(EditorMsg::ValueInput("1b".into()));
    t.update(EditorMsg::CommitValue);
    t.mark_saved("saved".into());
    t.update(EditorMsg::ValueInput("2b".into()));
    t.update(EditorMsg::CommitValue);
    assert!(t.is_dirty());
    t.update(EditorMsg::Undo);
    assert!(!t.is_dirty());
    assert_eq!(t.value_input, "1b");
}

#[test]
fn list_move_one_step_and_reverse() {
    let mut t = tab("[1,2,3,4]");
    t.update(EditorMsg::Select("[0]".into()));
    t.update(EditorMsg::MoveDown);
    assert_eq!(*t.doc.root(), from_snbt("[2,1,3,4]").unwrap());
    t.update(EditorMsg::Undo);
    assert_eq!(*t.doc.root(), from_snbt("[1,2,3,4]").unwrap());
}

#[test]
fn big_array_preview_and_late_search_result() {
    let mut t = tab("{}");
    let mut values = vec![Tag::Int(1); MAX_ROWS * 3];
    values.push(Tag::Int(123456));
    *t.doc.root_mut() = Tag::Compound(vec![
        ("bytes".into(), Tag::ByteArray(vec![0; 100_000])),
        ("list".into(), Tag::List(values)),
    ]);
    t.update(EditorMsg::SearchInput("123456".into()));
    assert_eq!(t.search_hit_count(), 1);
    assert_eq!(t.rows[1].value_snbt.as_deref(), Some("[100000 elements]"));
    assert_eq!(t.selected_row().unwrap().value_snbt.as_deref(), Some("123456"));
    assert_eq!(t.rows.len(), MAX_ROWS);
}
