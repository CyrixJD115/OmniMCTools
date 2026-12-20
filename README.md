# OmniMCTools (OMT)

A free, open-source Minecraft world tool suite for **Java & Bedrock Edition** (current stable versions, Windows + Android world sources): world library, **map viewer (2D styles, textured, 3D terrain + 3D blocks)**, **world editor (Amulet-style)**, NBT editor, Java⇄Bedrock converter, world pruner, LevelDB browser, and a Lua extension system.

Native Rust. Clean-room implementation inspired by [Universal Minecraft Tool](https://universalminecrafttool.com) (UMT) — **not affiliated with UMT and not a fork**; no UMT code or data is used.

## Status

Pre-release. Check [the roadmap](PLAN.md#9-milestone-order--rough-sizes--roadmap) or run `omt roadmap --next` for open work. Use disposable copies when testing edits or conversions. Keep a separate backup until you have opened the result in the target game.

- **NBT** — big/little-endian codec, SNBT parser + serializer, undo/redo edit engine, format-preserving safe saves with automatic backups
- **World I/O** — Bedrock (LevelDB, byte-exact subchunk/data3D codecs) and Java (Anvil regions including LZ4, level.dat, playerdata). Legacy viewing includes Java Beta McRegion (`.mcr`), Anvil 1.2–1.12 numeric blocks, 1.13–1.17 palettes (incl. pre-1.16 spanning bit-packing) and 1.18+; Bedrock pre-1.0 `LegacyTerrain`, numeric sub-chunks v0–v7, palette v1/v8/v9 and pre-1.18 `Data2D` biomes
- **Converter** — Java ⇄ Bedrock whole worlds and individual chunks, registry-driven block states, secondary water layers, biomes, actors, double chests, signs, item components, game rules, weather and clocks. Review the loss report for unsupported data. Conversions can be lossy even when every chunk succeeds.
- **World containers** — Java ZIPs, Bedrock `.mcworld` and `.mctemplate`, or world folders. Read-only archive views use private temporary copies. Settings lists inactive workspaces left by an interruption. Recovery covers changes already written to the workspace.
- **Desktop** — tabbed workspaces, optional custom window controls, saved preferences and 15 Minecraft-inspired palettes including Creeper, Ender Dragon, Aether, Deep Dark and Cherry Grove. The library supports launcher detection, favorites, custom covers and filters.
- **Map Viewer** — pan, zoom and inspect in 2D, isometric or 3D. Locate regions, jump to players or spawn, filter blocks and biomes, slice terrain and measure distances. Export a PNG, JPEG, WebP or standalone HTML map with incremental tiles. Web exports exclude players by default. Updating an existing OMT web map replaces the old map, including tiles outside the new area.
- **World Editor (experimental)** — fill, replace and clear with box, walls, shell, frame, cylinder, tube, ellipsoid, hollow ellipsoid and dome masks. Analyze a selection, paint biomes, rotate or flip a clipboard, preview structures and undo/redo edits in a workspace. Structure transfer has limits for attached inventories and secondary fluids.
- **Real textures** — read from the Minecraft you already have installed (`.brarchive` packs of BedrockOnLinux / mcpelauncher / Windows); OMT never ships Mojang's assets (an optional in-app download fetches Mojang's official `bedrock-samples` into your cache)
- **Extensions** — browse the [offline catalog](CATALOG.md), enable bundled Lua tools or build a native plugin. Packages run with your user permissions.

### Console save inspection

Open a New Nintendo 3DS world folder containing `level.dat` and `db/cdb` or `db/vdb`. For Wii U, open a folder containing `savegame.wii` or pass the file to the CLI. The read-only view shows available metadata, indexed chunk coordinates and a coverage plot. Terrain decoding, writing and conversion are unavailable. These paths have synthetic tests only. The 3DS reader follows the [index layout](https://github.com/MC3DS-Save-Research/3DS-Chunker/blob/main/mc3ds/minecraft3ds.h) and [save research](https://github.com/MC3DS-Save-Research/MC3DS-Save-Analysis). Wii U support uses the [legacy file index](https://team-lodestone.github.io/Legacy-Docs/Saves/) and [LibLCE format reference](https://github.com/DexrnZacAttack/LibLCE/blob/main/src/save/SaveFile.cpp).

### Optional integrations

The player list can look up a selected Java UUID via the [Mojang session service](https://minecraft.wiki/w/Mojang_API). Lookups are manual, throttled and cached for 24 hours. You can also set names locally. [Discord Rich Presence](https://discord.com/developers/docs/rich-presence/overview) is off by default. Enter your own public application ID under Settings to share the active tool with Discord Desktop. Clear it to turn sharing off. Never enter an account token or application secret.

## Build

Use a current stable Rust toolchain and a C compiler for the vendored Lua runtime. See [desktop packaging](packaging/README.md) for Linux, Windows and macOS builds.

```sh
cargo build --workspace
cargo test --workspace
```

## GUI

```sh
cargo run --release -p omt-gui                      # Home
cargo run --release -p omt-gui -- --page worlds     # world library
cargo run --release -p omt-gui -- --app map <world> # Map Viewer
cargo run --release -p omt-gui -- --app editor <world> # World Editor
```

## CLI examples

```sh
omt roadmap --next --json
omt extensions --export packages
omt inspect world.mcworld --json
omt chunks savegame.wii --dim 1
omt render java.zip --bounds=-8,-8,7,7 --out spawn.png
omt convert world java.zip converted.mcworld --to bedrock --losses 20
omt verify converted.mcworld

# Decode everything in a world and report problems (run after editing)
omt verify <world-folder>

# Convert chunks Java → Bedrock (target must be a disposable copy!)
omt convert chunks --java <java-world> --bedrock <bedrock-copy> [--dim nether] [--dry-run]

# Convert chunks Bedrock → Java (--java is the target, created when missing)
omt convert chunks --to-java --bedrock <bedrock-world> --java <new-or-existing-folder> [--dry-run]

# Convert one item stack (SNBT on stdin/argument; losses go to stderr)
omt convert item-stack --to-bedrock '{id: "minecraft:diamond_sword", count: 1}'
omt convert item-stack --to-java '{Name: "minecraft:apple", Count: 3b}'
```

### Script a build

`omt edit` counts blocks with no operation selected. Give both corners as inclusive
X,Y,Z block coordinates. Use a block ID and an optional shape to preview
a change. Supply `--out` to save a new world. Missing chunks are skipped.
Use `--only-air` to protect existing builds or `--replace stone` to target
a particular block. Use `--block air` to clear blocks.

```sh
omt edit world --from=-8,80,-8 --to=8,88,8 --json
omt edit world --from=-8,80,-8 --to=8,88,8 --shape dome --block glass --only-air
omt edit world --from=-8,80,-8 --to=8,88,8 --shape dome --block glass --only-air --out dome-world
omt edit dome-world --from=-8,80,-8 --to=8,88,8 --export dome.nbt
omt edit another-world --from=32,76,32 --paste dome.nbt --skip-air --out pasted-world
```

## Acknowledgements

Development of OmniMCTools is assisted by [Claude](https://claude.com/claude-code) (Anthropic), used as an AI coding assistant.

Vendored third-party crates (each with its license and an `OMT_PATCH.md` describing the change): `bedrock-leveldb` (MIT / Apache-2.0), `iced_tiny_skia` and `iced_winit` (MIT, © Héctor Ramón, Iced contributors).

UI icons: [Pixelarticons](https://github.com/halfmage/pixelarticons) by Gerrit Halfmann (MIT) — the used SVGs are vendored unmodified in `crates/omt-art/assets/pixelarticons/` with their license.

## License

Licensed under GPL-3.0-or-later — see [LICENSE](LICENSE).
