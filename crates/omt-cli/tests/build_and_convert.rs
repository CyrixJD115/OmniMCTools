//! Run the shipped CLI against folders and archives. All writes go to a
//! new private directory. The real worlds are never edited in place.
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

fn invoke(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_omt"))
        .args(args)
        .current_dir(dir)
        .env("OMT_WORKSPACE_DIR", dir.join("sessions"))
        .output()
        .unwrap()
}

fn run(dir: &Path, args: &[&str]) -> String {
    let output = invoke(dir, args);
    assert!(
        output.status.success(),
        "{args:?} failed\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn chunks(dir: &Path, world: &str, dim: &str) -> Value {
    let output = run(dir, &["chunks", world, "--dim", dim, "--json"]);
    let data: Value = serde_json::from_str(&output).unwrap();
    assert!(data["count"].as_u64().unwrap() > 0);
    data["chunks"].clone()
}

#[test]
#[ignore = "requires OMT_BEDROCK_NETHER_FIXTURE with both Nether and End chunks"]
fn populated_dimensions_survive_archive_conversion() {
    let world = std::env::var("OMT_BEDROCK_NETHER_FIXTURE").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for (source, dest, edition) in [
        (world.as_str(), "java.zip", "java"),
        ("java.zip", "return.mcworld", "bedrock"),
    ] {
        let result = run(
            d,
            &[
                "convert", "world", source, dest, "--to", edition, "--dim", "nether", "--dim", "end",
            ],
        );
        assert_eq!(result.matches(", 0 failed").count(), 2);
        run(d, &["verify", dest]);
        for dim in ["1", "2"] {
            assert_eq!(chunks(d, dest, dim), chunks(d, &world, dim));
        }
    }
    assert_eq!(d.join("sessions").read_dir().unwrap().count(), 0);
}

#[test]
#[ignore = "requires OMT_JAVA_FIXTURE with clear sky over the origin and OMT_BEDROCK_FIXTURE"]
fn dome_preview_export_paste_and_return() {
    let java = std::env::var("OMT_JAVA_FIXTURE").unwrap();
    let bedrock = std::env::var("OMT_BEDROCK_FIXTURE").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let edit = |args: &[&str]| -> Value {
        let mut command = vec!["edit", "--json"];
        command.extend_from_slice(args);
        serde_json::from_str(&run(d, &command)).unwrap()
    };
    let start = "--from=-4,190,-4";
    let end = "--to=4,194,4";
    let original = edit(&[&java, start, end]);
    let mut build = vec![
        &java[..],
        start,
        end,
        "--block",
        "glass",
        "--only-air",
        "--shape",
        "dome",
    ];
    let preview = edit(&build);
    assert_eq!(preview["preview"], true);
    assert_eq!(preview["changed"], 105);
    build.extend(["--out", "built"]);
    let saved = edit(&build);
    assert_eq!(saved["changed"], preview["changed"]);
    assert_eq!(edit(&[&java, start, end]), original);
    edit(&["built", start, end, "--export", "dome.nbt"]);
    assert!(
        !invoke(d, &["edit", "built", start, end, "--export", "dome.nbt"])
            .status
            .success()
    );
    let cols = chunks(d, &bedrock, "0");
    let mid = &cols[cols.as_array().unwrap().len() / 2];
    let x = mid[0].as_i64().unwrap() * 16 + 2;
    let z = mid[1].as_i64().unwrap() * 16 + 2;
    let from = format!("--from={x},212,{z}");
    let to = format!("--to={},216,{}", x + 8, z + 8);
    let before = edit(&[&bedrock, &from, &to]);
    let paste = edit(&[
        &bedrock,
        &from,
        "--paste",
        "dome.nbt",
        "--skip-air",
        "--out",
        "pasted",
    ]);
    assert_eq!(paste["changed"], preview["changed"]);
    assert_eq!(edit(&[&bedrock, &from, &to]), before);
    let exported = edit(&["pasted", &from, &to, "--export", "dome.mcstructure"]);
    assert!(
        exported["counts"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(["minecraft:glass", 105]))
    );
    let returned = edit(&[&java, start, "--paste", "dome.mcstructure", "--skip-air"]);
    assert_eq!(returned["changed"], preview["changed"]);
    assert_eq!(d.join("sessions").read_dir().unwrap().count(), 0);
}
