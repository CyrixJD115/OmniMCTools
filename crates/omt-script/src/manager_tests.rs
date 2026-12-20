use super::*;

fn tmp_root(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("omt-script-mgr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn write_zip(path: &Path, entries: &[(&str, &str)]) {
    let file = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        z.start_file(*name, opts).unwrap();
        std::io::Write::write_all(&mut z, data.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

#[test]
fn id_slugs() {
    assert_eq!(id_from_name("Tick Clock").unwrap(), "tick-clock");
    assert_eq!(id_from_name("A_B!").unwrap(), "a_b");
    assert!(id_from_name("  ").is_err());
}

#[test]
fn install_toggle_order_remove() {
    let root = tmp_root("full");
    let mgr = Manager::open(&root);
    mgr.install_files(
        "a",
        &[("main.lua".into(), b"return {}".to_vec())],
        Some(Manifest {
            name: "A".into(),
            version: "1".into(),
            author: String::new(),
            description: String::new(),
        }),
    )
    .unwrap();
    mgr.install_files(
        "b",
        &[("main.lua".into(), b"return {}".to_vec())],
        Some(Manifest {
            name: "B".into(),
            version: "1".into(),
            author: String::new(),
            description: String::new(),
        }),
    )
    .unwrap();
    assert_eq!(mgr.enabled_ids(), vec!["a", "b"]);

    mgr.set_enabled("a", false).unwrap();
    assert_eq!(mgr.enabled_ids(), vec!["b"]);
    // Persisted: a fresh Manager sees the same state.
    assert_eq!(Manager::open(&root).enabled_ids(), vec!["b"]);

    mgr.set_enabled("a", true).unwrap();
    mgr.reorder("b", -1).unwrap();
    assert_eq!(mgr.enabled_ids(), vec!["b", "a"]);
    assert_eq!(Manager::open(&root).enabled_ids(), vec!["b", "a"]);

    // Reinstall replaces.
    mgr.install_files("b", &[("main.lua".into(), b"return {1}".to_vec())], None)
        .unwrap_err(); // manifest.json required
    mgr.remove("b").unwrap();
    assert_eq!(mgr.enabled_ids(), vec!["a"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn master_switch_gates_runs_and_bumps_revision() {
    let root = tmp_root("master");
    let mgr = Manager::open(&root);
    mgr.install_files(
        "a",
        &[("main.lua".into(), b"return {}".to_vec())],
        Some(Manifest {
            name: "A".into(),
            version: String::new(),
            author: String::new(),
            description: String::new(),
        }),
    )
    .unwrap();
    assert!(mgr.master());
    let before = mgr.revision();
    mgr.set_master(false);
    assert!(!mgr.master());
    assert_eq!(
        mgr.revision(),
        before + 1,
        "toggle bumps revision so discoverers re-run"
    );
    // The styles pass short-circuits (an empty run, no Lua executed).
    let ctx = crate::Context {
        file_type: 0,
        edition: crate::Edition::Java,
    };
    assert!(
        mgr.run("x.dat", &omt_nbt::Tag::Compound(Default::default()), &ctx)
            .styles
            .is_empty()
    );
    mgr.set_master(true);
    assert!(mgr.master());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn zip_install_variants_and_safety() {
    let root = tmp_root("zip");
    std::fs::create_dir_all(&root).unwrap();
    let mgr = Manager::open(&root);
    let manifest =
        r#"{ "name": "Tick Clock", "version": "1.0", "author": "x", "description": "y" }"#;

    let z1 = root.join("flat.zip");
    write_zip(
        &z1,
        &[("manifest.json", manifest), ("main.lua", "return {}")],
    );
    assert_eq!(mgr.install_zip(&z1).unwrap(), "tick-clock");

    let z2 = root.join("nested.zip");
    write_zip(
        &z2,
        &[
            ("pkg/manifest.json", manifest),
            ("pkg/main.lua", "return {}"),
            ("pkg/lib/util.lua", "return 1"),
        ],
    );
    assert_eq!(mgr.install_zip(&z2).unwrap(), "tick-clock");
    assert!(mgr.root().join("tick-clock/lib/util.lua").is_file());

    let z3 = root.join("evil.zip");
    write_zip(
        &z3,
        &[
            ("manifest.json", manifest),
            ("main.lua", "return {}"),
            ("../evil.lua", "x"),
        ],
    );
    assert!(mgr.install_zip(&z3).is_err());
    assert!(!root.parent().unwrap().join("evil.lua").exists());

    let z4 = root.join("notext.zip");
    write_zip(
        &z4,
        &[
            ("a/b/manifest.json", manifest),
            ("a/b/main.lua", "return {}"),
        ],
    );
    assert!(mgr.install_zip(&z4).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn example_installs() {
    let root = tmp_root("example");
    let mgr = Manager::open(&root);
    mgr.install_files("ticks-time", &example_files(), None)
        .unwrap();
    assert_eq!(mgr.enabled_ids(), vec!["ticks-time"]);
    let rec = &mgr.records()[0];
    assert_eq!(rec.manifest.name, "Tick Clock");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn read_budget_is_enforced_while_streaming() {
    let mut left = 3;
    let mut input = std::io::Cursor::new([0_u8; 2048]);
    assert!(read_entry("large", 4, &mut left, &mut input).is_err());
    assert_eq!(input.position(), 0);
    assert!(read_entry("lying", 3, &mut left, &mut input).is_err());
    assert_eq!(input.position(), 4);
    assert!(read_entry("short", 3, &mut left, &b"zz"[..]).is_err());
    assert_eq!(read_entry("ok", 3, &mut left, &b"123"[..]).unwrap(), b"123");
    assert_eq!(left, 0);
    assert!(read_entry("next", 1, &mut left, &b"x"[..]).is_err());
    assert!(read_entry("huge", u64::MAX, &mut left, std::io::empty()).is_err());
}

#[test]
fn zip_paths_follow_portable_rules_and_block_native_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let package = tmp.path().join("pack.zip");
    let manifest = r#"{"name":"Tool"}"#;
    for path in [
        "x:y",
        "a/../b",
        "/abs",
        "dir//mod.lua",
        "./mod.lua",
        "dir/.",
        "a./b",
        "a /b",
        "COM1.txt",
        "lpt²",
        "NUL.lua",
        "a/Nul .ext",
        "aux",
        "dir/conout$",
        "x\\y",
        "a?b",
        "a*b",
        "a>b",
        "a|b",
        "a<",
        "a\"",
        "main.lua.",
        "MAIN.LUA",
        "manifest.JSON",
        "main.lua/sub",
        "lib.dll",
        "lib.dYLiB",
        "sub/n.so",
        "lib.so.1",
    ] {
        write_zip(
            &package,
            &[
                ("manifest.json", manifest),
                ("main.lua", "return {}"),
                (path, "bad"),
            ],
        );
        assert!(mgr.install_zip(&package).is_err(), "accepted {path:?}");
        assert!(!tmp.path().join("tool").exists());
    }
    for prefix in ["../", "./", "nul/", "C:/"] {
        write_zip(
            &package,
            &[
                (&format!("{prefix}manifest.json"), manifest),
                (&format!("{prefix}main.lua"), "return {}"),
            ],
        );
        assert!(mgr.install_zip(&package).is_err(), "accepted {prefix:?}");
    }
    for id in ["nul", "con", "prn", "com9", "aux", "lpt1"] {
        assert!(!valid_id(id));
    }
    assert!(mgr.records().is_empty());
}

#[test]
fn failed_update_keeps_disabled_package_and_original_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let pack = tmp.path().join("pack.zip");
    let manifest = r#"{"name":"Tool", "myCustomField":true}"#;
    write_zip(
        &pack,
        &[
            ("manifest.json", manifest),
            ("main.lua", "return {}"),
            ("old/asset", "data"),
        ],
    );
    mgr.install_zip(&pack).unwrap();
    mgr.set_enabled("tool", false).unwrap();
    let before = mgr.revision();
    let main = tmp.path().join("tool/main.lua");
    let previous = tmp.path().join("tool/old/asset");
    write_zip(
        &pack,
        &[("manifest.json", manifest), ("main.lua", "return {{{")],
    );
    assert!(mgr.install_zip(&pack).is_err());
    let mut bad = example_files();
    bad.push(("shared.lua".into(), vec![]));
    bad.push(("shared.lua/data".into(), vec![]));
    assert!(mgr.install_files("tool", &bad, None).is_err());
    bad.pop();
    bad.push(("Shared.Lua".into(), vec![]));
    assert!(mgr.install_files("tool", &bad, None).is_err());
    bad.pop();
    bad.push(("shared.lua".into(), vec![]));
    assert!(mgr.install_files("tool", &bad, None).is_err());
    assert_eq!(fs::read(&main).unwrap(), b"return {}");
    assert_eq!(fs::read(&previous).unwrap(), b"data");
    assert_eq!(mgr.revision(), before);

    // Fail after publication, while persisting the new configuration.
    let cfg = tmp.path().join("extensions.json");
    fs::remove_file(&cfg).unwrap();
    fs::create_dir(&cfg).unwrap();
    write_zip(
        &pack,
        &[("manifest.json", manifest), ("main.lua", "return {2}")],
    );
    assert!(mgr.install_zip(&pack).is_err());
    assert_eq!(fs::read(&main).unwrap(), b"return {}");
    assert_eq!(fs::read(&previous).unwrap(), b"data");
    assert!(!mgr.is_enabled("tool"));
    assert_eq!(mgr.revision(), before);
    assert!(mgr.remove("tool").is_err());
    assert_eq!(fs::read(&main).unwrap(), b"return {}");
    fs::remove_dir(&cfg).unwrap();

    mgr.install_zip(&pack).unwrap();
    assert_eq!(fs::read(&main).unwrap(), b"return {2}");
    assert_eq!(
        fs::read_to_string(tmp.path().join("tool/manifest.json")).unwrap(),
        manifest
    );
    assert!(!previous.exists());
    assert!(!Manager::open(tmp.path()).is_enabled("tool"));
    mgr.remove("tool").unwrap();
    mgr.install_zip(&pack).unwrap();
    assert!(mgr.is_enabled("tool"));
}

#[test]
fn zip_never_overwrites_unrelated_or_native_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let pack = tmp.path().join("pack.zip");
    write_zip(
        &pack,
        &[
            ("manifest.json", r#"{"name":"Tool"}"#),
            ("main.lua", "return {}"),
        ],
    );
    let dest = tmp.path().join("tool");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("save"), "important").unwrap();
    assert!(mgr.install_zip(&pack).is_err());
    fs::write(dest.join("main.lua"), "return {1}").unwrap();
    fs::write(dest.join("lib.so"), "lib").unwrap();
    assert!(mgr.install_zip(&pack).is_err());
    assert_eq!(fs::read(dest.join("save")).unwrap(), b"important");
    assert_eq!(fs::read(dest.join("main.lua")).unwrap(), b"return {1}");
    assert_eq!(fs::read(dest.join("lib.so")).unwrap(), b"lib");
}

#[test]
fn reimport_example_keeps_original_id_and_order() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let pack = tmp.path().join("pack.zip");
    mgr.install_files("ticks-time", &example_files(), None)
        .unwrap();
    mgr.set_enabled("ticks-time", false).unwrap();
    mgr.install_files("another", &example_files(), None)
        .unwrap();
    write_zip(
        &pack,
        &[
            (
                "pkg/manifest.json",
                include_str!("../assets/ticks-time/manifest.json"),
            ),
            (
                "pkg/main.lua",
                include_str!("../assets/ticks-time/main.lua"),
            ),
        ],
    );
    assert_eq!(mgr.install_zip(&pack).unwrap(), "ticks-time");
    assert_eq!(mgr.order(), ["ticks-time", "another"]);
    assert_eq!(mgr.enabled_ids(), ["another"]);
}

#[test]
fn zip_symlinks_and_mixed_roots_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let pack = tmp.path().join("pack.zip");
    let mut z = zip::ZipWriter::new(File::create(&pack).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    z.add_directory("pkg/", opts).unwrap();
    z.start_file("pkg/main.lua", opts).unwrap();
    z.write_all(b"return {}").unwrap();
    z.start_file("pkg/manifest.json", opts).unwrap();
    z.write_all(br#"{"name":"Tool"}"#).unwrap();
    z.add_symlink("pkg/module", "../bad", opts).unwrap();
    z.finish().unwrap();
    assert!(matches!(
        mgr.install_zip(&pack),
        Err(ManagerError::UnsafeEntry(_))
    ));
    write_zip(
        &pack,
        &[
            ("pkg/manifest.json", r#"{"name":"Tool"}"#),
            ("pkg/main.lua", "return {}"),
            ("other", "bad"),
        ],
    );
    assert!(mgr.install_zip(&pack).is_err());
    assert!(!tmp.path().join("tool").exists());
}

#[cfg(unix)]
#[test]
fn package_directory_symlink_is_never_followed_or_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let mgr = Manager::open(tmp.path());
    let dest = tmp.path().join("tool");
    fs::write(other.path().join("main.lua"), "return {1}").unwrap();
    std::os::unix::fs::symlink(other.path(), &dest).unwrap();
    assert!(mgr.install_files("tool", &example_files(), None).is_err());
    assert!(dest.is_symlink());
    assert_eq!(fs::read(dest.join("main.lua")).unwrap(), b"return {1}");
}
