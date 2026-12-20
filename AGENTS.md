# AGENTS.md — guidance for agents working on OmniMCTools (OMT)

Read this before changing anything. The authoritative spec and progress
ledger live in `PLAN.md` at the repository root (next to this file).
This file covers the rules that are easy to violate when moving fast.

## What this project is

Free, open-source, **clean-room** Rust reimplementation of Universal
Minecraft Tool (UMT) for **latest-stable** Java & Bedrock Editions (Windows +
Android sources). Library + CLI (`omt`) + Iced GUI. Repository:
<https://github.com/CyrixJD115/OmniMCTools> (GPL-3.0-or-later).

## Hard rules (never violate)

1. **Clean-room.** UMT is a behavioral reference only. Formats, observable
   behavior, and REA findings may be documented and cited; decompiled UMT
   code is never transcribed, ported, or paraphrased into OMT source.
   Reverse-engineering evidence (decompiles, dumps) lives in `../RE/` and
   must **never** be committed or shipped with the product.
2. **No placeholders.** Every function does the real thing or returns a
   typed error. `todo!()`, fake constants pretending to be data, and
   "would-be implemented with registry" stubs that *silently* drop data are
   forbidden. Data that doesn't exist yet (e.g. block-state mappings before
   `client.jar` is pinned) is handled through the loss ledger
   (`omt-convert::loss`) so nothing is dropped silently.
3. **Never claim unverified acceptance.** A milestone is DONE only after the
   PLAN.md acceptance criteria are verified (tests run, fixtures round-trip,
   output opens). Mark partial work as partial in the PLAN.md ledger.
4. **Fixtures and personal data never enter git.** `world_ref/`, test
   worlds, player data: ignored (see `.gitignore`); fixture-gated tests
   `#[ignore]` and read paths from env (`OMT_BEDROCK_FIXTURE`) or fall back
   to `../../world_ref/`.
5. **Iced for the GUI.** `iced` 0.14 mandatory; egui is forbidden by project
   decision. API pitfalls are recorded in the agent memory note
   (`iced-0.14-api-notes`), not relearned per session.
6. **No unsafe.** Workspace forbids `unsafe_code`; edition 2024; keep
   `cargo build/test --workspace` at zero warnings.

## File size budget

- **Hard rule (user, 2026-11-17): every source file stays under 1000 lines.**
  No exceptions. Split before crossing it (extract a module, or move
  `#[cfg(test)]` bodies into a sibling `*_tests.rs` via `#[path]`).
- Preferred target: under 700 lines per file.
- Doc comments count; generated files and fixtures don't.

## Layout

```
crates/omt-nbt        NBT codec, SNBT, edit engine (M0/M2)
crates/omt-world      edition-neutral domain: Chunk/Slice/BlockState, stores
crates/omt-versions   version registry (RON pins)
crates/omt-java       Anvil regions, Java world store (M1)
crates/omt-bedrock    LevelDB keys, subchunk/data3D codecs (M1)
crates/omt-convert    Java <-> Bedrock conversion + loss ledger (M3/M4)
crates/omt-cli        the `omt` binary
crates/omt-render     map rendering: LOD tiles, styles (post-process), markers, voxel 3D
crates/omt-prune      pruner engine
crates/omt-script     Lua core: extension packages, tag API, NBT-editor style runs
crates/omt-extensions extension platform: tool tabs + declarative UI, NBT actions, omt.* world/NBT/item APIs
crates/omt-plugin-abi wire protocol for native plugins (serde types + C ABI)
crates/omt-plugin    native-plugin author SDK (Plugin builder, ui, Host, export_plugin!)
crates/omt-nativehost loads native-plugin dylibs, runs them as a ToolBackend
examples/native-sample example native plugin (cdylib)
crates/omt-art        procedural art (textures, icons, pixel font, landscapes)
crates/omt-texpack    Bedrock resource packs (installed game .brarchive / opt-in download)
crates/omt-edit       world editing (selections, fill/replace/paste, undo, structures, biomes, entities)
crates/omt-gpu        wgpu off-screen 3D terrain (instanced columns)
crates/omt-gui        Iced app (shell, library, Map Viewer, editors)
tools/asset-gen       export omt-art images as PNG
tools/registry-gen    (M3) registry generation from pinned client.jar
```

`omt-world` is the shared floor — no crate may depend on a sibling above it
except `omt-convert` (which composes java/bedrock codecs) and the binaries.

## Working agreements

- **Read PLAN.md §0 first.** It records as-built state, verified format
  facts (which **override** older public docs), and open risks. When you
  establish a new format fact empirically (probe against `world_ref/`),
  add it there with the probe that proved it — `crates/omt-bedrock/examples/`
  keeps the probes.
- **Testing bar:** unit tests next to code + byte-faithful round trips for
  codecs + at least one end-to-end path per milestone. Java 26.3 and Bedrock fixtures live outside git. Use
  `OMT_JAVA_FIXTURE` and `OMT_BEDROCK_FIXTURE` for the gated tests. Record
  the specific fixture and probe before generalizing a format observation.
- **Errors are values.** Malformed input is a typed error, never a panic;
  `expect()` only for genuinely impossible states.
- **Commits:** small and conventional (`feat:`, `fix:`, `docs:`, `chore:`).
  Never commit `target/`, fixtures, or RE evidence.
- **Host quirks:** `python3` is a shell shim here — use `/usr/bin/python3`;
  filter unrelated shell noise with `grep -vE "zcode|electron|appimage"`;
  shell cwd resets between commands — use absolute paths.

## Milestone discipline

Work milestone-by-milestone per PLAN.md §4/§9. When a milestone's criteria
are met: run the full workspace build+tests, stamp the ledger entry with the
date and "As built" notes (including deviations), and update §7/§8 statuses.
Keep the embedded `crates/omt-cli/roadmap.json` in sync. The registry is
generated and Java 26.3 has fixture coverage. M4 conversion fidelity and M8
native platform acceptance still have open items in the ledger.
