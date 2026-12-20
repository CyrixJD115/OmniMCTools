//! Exercise M4 with actual Anvil / LevelDB storage in both directions.
use std::path::{Path, PathBuf};

use omt_convert::level::{self, JavaSettings};
use omt_convert::world::{WorldOptions, convert_world};
use omt_nbt::{BedrockLevelDat, ByteOrder, Nbt, Tag, snbt::from_snbt};
use omt_world::{Edition, WorldStore};

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("omt-m4-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn convert(src: &Path, dst: &Path, edition: Edition) -> usize {
    let report = convert_world(src, dst, edition, &WorldOptions::default(), &|_| {}).unwrap();
    eprintln!(
        "{edition:?}: {:?}, {} losses",
        report.dims,
        report.losses.losses.len()
    );
    assert!(
        report.dims.iter().all(|d| d.failed == 0),
        "{:?}",
        report.dims
    );
    assert!(report.total_converted() > 0);
    report.total_converted()
}

#[test]
#[ignore = "local Java 26.3 fixture, set OMT_JAVA_FIXTURE"]
fn real_java_to_bedrock_and_back() {
    let src = std::env::var_os("OMT_JAVA_FIXTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../world_ref/java-26.3")
        });
    let scratch = Scratch::new("java26");
    let be = scratch.0.join("bedrock");
    let java = scratch.0.join("java");
    let start = level::try_read_java_settings(&src).unwrap();
    let count = convert(&src, &be, Edition::Bedrock);
    assert_eq!(count, convert(&be, &java, Edition::Java));
    let world = omt_java::JavaWorld::open(&java).unwrap();
    let end = level::try_read_java_settings(&java).unwrap();
    assert_eq!(start.seed, end.seed);
    assert_eq!(start.name, end.name);
    assert_eq!(start.spawn, end.spawn);
    assert_eq!(start.time, end.time);
    assert_eq!(start.day_time, end.day_time);
    for key in [
        "minecraft:advance_time",
        "minecraft:spawn_mobs",
        "minecraft:fire_spread_radius_around_player",
    ] {
        let value = |s: &JavaSettings| {
            s.rules
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        assert!(value(&start).is_some());
        assert_eq!(value(&start), value(&end));
    }
    let (x, _, z) = start.spawn.unwrap();
    let chunk = world
        .read_chunk(0, x.div_euclid(16), z.div_euclid(16))
        .unwrap()
        .unwrap();
    assert!(!chunk.slices.is_empty());
}

fn write_source(path: &Path) {
    let settings = JavaSettings {
        name: Some("Archive".into()),
        day_time: Some(1234),
        time: Some(9000),
        seed: Some(-37),
        rules: vec![
            ("minecraft:advance_time".into(), Tag::Byte(0)),
            (
                "minecraft:fire_spread_radius_around_player".into(),
                Tag::Int(0),
            ),
            ("minecraft:respawn_radius".into(), Tag::Int(42)),
        ],
        ..Default::default()
    };
    let bedrock =
        BedrockLevelDat::parse(&level::bedrock_level_dat(&settings, None).unwrap()).unwrap();
    let t = &bedrock.nbt.tag;
    assert_eq!(t.get("dodaylightcycle"), Some(&Tag::Byte(0)));
    assert_eq!(t.get("dofiretick"), Some(&Tag::Byte(0)));
    assert_eq!(t.get("spawnradius"), Some(&Tag::Int(42)));
    level::write_java_level(path, t, 5023, None).unwrap();

    let mut chunk = from_snbt(r#"{
        DataVersion:5023, xPos:0, zPos:0, Status:"minecraft:full",
        sections:[{Y:0b, biomes:{palette:["minecraft:plains"]}, block_states:{palette:[
            {"":"minecraft:air"},
            {id:"minecraft:chest",properties:{facing:"north",type:"left",waterlogged:"false"}},
            {id:"minecraft:chest",properties:{facing:"north",type:"right",waterlogged:"true"}},
            {id:"minecraft:oak_sign",properties:{rotation:"0",waterlogged:"false"}},
            {id:"minecraft:chest",properties:{facing:"north",type:"single",waterlogged:"false"}}
        ]}}],
        block_entities:[
            {id:"minecraft:chest", x:0, y:0, z:0, Items:[{
                Slot:23b, id:"minecraft:enchanted_book", count:1, components:{
                    "minecraft:custom_name":{text:"The Atlas"},
                    "minecraft:lore":["Chapter I", "航海"],
                    "minecraft:stored_enchantments":{"minecraft:mending":1, "minecraft:efficiency":4}
                }
            }]},
            {id:"minecraft:chest", x:1, y:0, z:0, Items:[]},
            {id:"minecraft:sign", x:2, y:0, z:0, is_waxed:1b,
                front_text:{messages:["Welcome", "", "旅行者", "Home"],color:"blue",has_glowing_text:1b},
                back_text:{messages:["", "End", "", ""],color:"green",has_glowing_text:0b}},
            {id:"minecraft:chest", x:3, y:0, z:0, Items:[]}
        ]
    }"#).unwrap();
    let mut data = vec![0i64; 256];
    data[0] = 0x4321;
    let Tag::List(sections) = chunk.get_mut("sections").unwrap() else {
        unreachable!()
    };
    sections[0]
        .get_mut("block_states")
        .unwrap()
        .insert("data", Tag::LongArray(data));
    let raw = omt_nbt::write(
        &Nbt {
            name: String::new(),
            tag: chunk,
        },
        ByteOrder::Big,
    )
    .unwrap();
    let mut region = omt_java::RegionWriter::new();
    region.put(0, 0, raw, 0);
    let dir = omt_java::store::writer_dimension_dir(path, 0, "region");
    std::fs::create_dir_all(&dir).unwrap();
    region.finish_image().write_to(&dir, 0, 0).unwrap();
}

fn first_item(chest: &Tag) -> &Tag {
    &chest.get("Items").unwrap().as_list().unwrap()[0]
}

fn check_bedrock(path: &Path) {
    let world = omt_bedrock::BedrockWorld::open_read_only(path).unwrap();
    let chunk = world.read_chunk_full(0, 0, 0).unwrap().unwrap();
    let raw = world
        .raw_get(&omt_bedrock::keys::subchunk_key(0, 0, 0, 0))
        .unwrap()
        .unwrap();
    let sub = omt_bedrock::subchunk::Subchunk::parse(&raw, Some(0)).unwrap();
    assert_eq!(sub.storages.len(), 2);
    assert!(
        sub.storages[0]
            .raw_entries
            .as_ref()
            .unwrap()
            .iter()
            .all(|tag| tag.get("version").is_some())
    );
    let overlay = &sub.storages[1];
    let index = overlay.indices.as_ref().unwrap()[256] as usize;
    assert_eq!(overlay.palette[index].name, "minecraft:water");
    let tiles = &chunk.block_entities;
    assert_eq!(tiles.len(), 4);
    assert_eq!(tiles[0].get("pairx"), Some(&Tag::Int(1)));
    assert_eq!(tiles[1].get("pairx"), Some(&Tag::Int(0)));
    assert_eq!(tiles[1].get("pairlead"), Some(&Tag::Byte(1)));
    assert_eq!(tiles[3].get("pairx"), None);
    let book = first_item(&tiles[0]);
    assert_eq!(book.get("Slot"), Some(&Tag::Byte(23)));
    let tag = book.get("tag").unwrap();
    assert_eq!(
        tag.get("display")
            .unwrap()
            .get("Name")
            .and_then(Tag::as_str),
        Some("The Atlas")
    );
    let enchantments = tag.get("ench").unwrap().as_list().unwrap();
    assert_eq!(enchantments.len(), 2);
    assert!(
        enchantments
            .iter()
            .any(|e| e.get("id") == Some(&Tag::Short(15)) && e.get("lvl") == Some(&Tag::Short(4)))
    );
    assert!(
        enchantments
            .iter()
            .any(|e| e.get("id") == Some(&Tag::Short(26)))
    );
    let front = tiles[2].get("FrontText").unwrap();
    assert_eq!(
        front.get("Text").and_then(Tag::as_str),
        Some("Welcome\n\n旅行者\nHome")
    );
    assert_eq!(front.get("IgnoreLighting"), Some(&Tag::Byte(1)));
    assert_eq!(tiles[2].get("IsWaxed"), Some(&Tag::Byte(1)));
}

#[test]
fn named_enchanted_book_double_chest_and_two_sided_sign() {
    let scratch = Scratch::new("chest");
    let src = scratch.0.join("source");
    let be = scratch.0.join("bedrock");
    let java = scratch.0.join("java");
    let back = scratch.0.join("back");
    write_source(&src);
    assert_eq!(convert(&src, &be, Edition::Bedrock), 1);
    check_bedrock(&be);
    assert_eq!(convert(&be, &java, Edition::Java), 1);
    let world = omt_java::JavaWorld::open(&java).unwrap();
    let chunk = world.read_chunk(0, 0, 0).unwrap().unwrap();
    assert_eq!(
        chunk.block_at(1, 0, 0).unwrap().get("waterlogged"),
        Some("true")
    );
    assert_eq!(
        chunk.block_at(0, 0, 0).unwrap().get("waterlogged"),
        Some("false")
    );
    for (x, side) in [(0, "left"), (1, "right"), (3, "single")] {
        assert_eq!(chunk.block_at(x, 0, 0).unwrap().get("type"), Some(side));
    }
    let tiles = &chunk.block_entities;
    let book = first_item(&tiles[0]);
    assert_eq!(book.get("Slot"), Some(&Tag::Byte(23)));
    let c = book.get("components").unwrap();
    assert_eq!(
        c.get("minecraft:custom_name").and_then(Tag::as_str),
        Some("The Atlas")
    );
    assert_eq!(
        c.get("minecraft:lore").unwrap().as_list().unwrap()[1].as_str(),
        Some("航海")
    );
    let e = c.get("minecraft:stored_enchantments").unwrap();
    assert_eq!(e.get("minecraft:mending"), Some(&Tag::Int(1)));
    assert_eq!(e.get("minecraft:efficiency"), Some(&Tag::Int(4)));
    let back_text = tiles[2].get("back_text").unwrap();
    let lines = back_text.get("messages").unwrap().as_list().unwrap();
    assert_eq!(lines[1].as_str(), Some("End"));
    assert_eq!(back_text.get("color").and_then(Tag::as_str), Some("green"));
    assert_eq!(convert(&java, &back, Edition::Bedrock), 1);
    check_bedrock(&back);
}

#[test]
fn bad_existing_entity_region_does_not_replace_terrain() {
    let scratch = Scratch::new("merge");
    write_source(&scratch.0);
    let region =
        |kind| omt_java::store::writer_dimension_dir(&scratch.0, 0, kind).join("r.0.0.mca");
    let terrain = region("region");
    let before = std::fs::read(&terrain).unwrap();
    let actors = region("entities");
    std::fs::create_dir_all(actors.parent().unwrap()).unwrap();
    for corrupt in [vec![0; 4], {
        let mut bytes = vec![0; 8192];
        bytes[..4].copy_from_slice(&[0, 0, 2, 1]);
        bytes
    }] {
        std::fs::write(&actors, &corrupt).unwrap();
        let mut out = omt_convert::pipeline::JavaDimensionOutcome {
            data_version: 5023,
            writes: vec![omt_convert::JavaChunkWrite {
                x: 0,
                z: 0,
                chunk_nbt: vec![0],
                entities: vec![],
                report: Default::default(),
            }],
            ..Default::default()
        };
        assert!(omt_convert::apply_java_conversions(&scratch.0, 0, &mut out, None).is_err());
        assert_eq!(std::fs::read(&actors).unwrap(), corrupt);
        assert_eq!(std::fs::read(&terrain).unwrap(), before);
    }
}
