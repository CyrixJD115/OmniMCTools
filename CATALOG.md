# OmniMCTools extensions and plugins

Open **Extensions** to enable an example or create a tool from the template. Run
`omt extensions --json` for the catalog built into your copy of OMT.
`omt extensions --export packages` creates a new folder of installable Lua ZIPs.
These commands work offline. Use **Install from .zip** on another installation
to import one. Inspect the source before enabling any extension. Both Lua tools
and native plugins run with your account's privileges.

| Tool | Purpose | Source |
| --- | --- | --- |
| Chest Explorer | Browse containers and player inventories, or open a selected NBT tag as a chest. | [Lua](crates/omt-extensions/assets/chest-explorer) |
| Tick Clock | Show tick values as Minecraft days and times in the NBT tree. | [Lua](crates/omt-script/assets/ticks-time) |
| Native sample | Build a native tool for your own OS and CPU with `cargo build --release -p omt-native-sample`, then use **Install plugin** with its DLL, dylib or shared object. | [Rust](examples/native-sample) |

## Author a tool

- [Tool tabs, actions and world operations](crates/omt-extensions/EXTENSIONS.md)
- [NBT row annotations](crates/omt-script/EXTENSIONS.md)
- [Native plugin API and build instructions](crates/omt-plugin/PLUGINS.md)

For a block histogram, use `w:block_counts(dim, x0, y0, z0, x1, y1, z1)`
in Lua or `host.block_counts(dim, [x0,y0,z0], [x1,y1,z1])` in Rust.
The result counts namespaced block IDs and excludes air and missing terrain.
