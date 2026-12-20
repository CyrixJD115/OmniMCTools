//! Bedrock prune safety with a temporary synthetic LevelDB.
use std::collections::HashSet;
use omt_bedrock::{BedrockWorld, keys};
use omt_nbt::{BedrockLevelDat, Nbt, Tag};

fn setup() -> (tempfile::TempDir, BedrockWorld) {
    let dir = tempfile::tempdir().unwrap();
    let level = BedrockLevelDat {
        storage_version: 10,
        nbt: Nbt { name: String::new(), tag: Tag::compound() },
    };
    std::fs::write(dir.path().join("level.dat"), level.serialize().unwrap()).unwrap();
    let world = BedrockWorld::open_writable(dir.path()).unwrap();
    (dir, world)
}

#[test]
fn shared_actor_survives_pruning_its_other_dimension() {
    let (_dir, world) = setup();
    let shared = [3; 8];
    let unique = [4; 8];
    let missing = [5; 8];
    let selected = keys::digp_key(-2, 3, 0);
    let retained = keys::digp_key(-2, 3, 1);
    world.raw_put_many(&[
        (selected.clone(), [shared, unique, unique, missing].concat()),
        (retained.clone(), shared.to_vec()),
        (keys::actor_key(shared), b"keep".to_vec()),
        (keys::actor_key(unique), b"remove".to_vec()),
    ]).unwrap();
    let report = world.delete_columns(0, &HashSet::from([(-2, 3)])).unwrap();
    assert_eq!((report.columns, report.actors, report.records), (1, 1, 1));
    assert_eq!(world.raw_get(&retained).unwrap(), Some(shared.to_vec()));
    assert_eq!(world.raw_get(&selected).unwrap(), None);
    assert_eq!(world.raw_get(&keys::actor_key(shared)).unwrap(), Some(b"keep".to_vec()));
    assert_eq!(world.raw_get(&keys::actor_key(unique)).unwrap(), None);
}

#[test]
fn truncated_digest_aborts_before_any_deletions() {
    let (_dir, world) = setup();
    let selected = keys::digp_key(0, 0, 0);
    let retained = keys::digp_key(1, 0, 0);
    let actor = keys::actor_key([1; 8]);
    for broken in [&selected, &retained] {
        world.raw_put_many(&[
            (keys::version_key(0, 0, 0), vec![42]),
            (actor.clone(), b"entity".to_vec()),
            (selected.clone(), vec![1; 8]),
            (broken.clone(), vec![1; 9]),
        ]).unwrap();
        let before = world.iter_raw().unwrap();
        let result = world.delete_columns(0, &HashSet::from([(0, 0)]));
        assert!(result.unwrap_err().to_string().contains("incomplete actor index"));
        assert_eq!(world.iter_raw().unwrap(), before);
    }
}
