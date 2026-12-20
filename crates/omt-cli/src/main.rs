//! `omt` — the OmniMCTools command line.

mod chunk;
mod chunks;
mod convert_cmd;
mod extensions_cmd;
mod edit_cmd;
mod inspect;
mod ldb;
mod nbt_cmd;
mod prune_cmd;
mod registry_cmd;
mod render_cmd;
mod roadmap_cmd;
mod verify_cmd;

use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "omt",
    version,
    about = "OmniMCTools — Minecraft world tool suite (Java + Bedrock, latest stable)",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Detect a world and print a summary (edition, version, metadata).
    Inspect(inspect::Args),
    /// Parse an NBT file and dump it (tree, SNBT, JSON, or hex).
    Nbt(nbt_cmd::Args),
    /// List chunk columns in a world dimension.
    Chunks(chunks::Args),
    /// Dump one decoded chunk column.
    Chunk(chunk::Args),
    /// Raw LevelDB browser for Bedrock worlds.
    Ldb(ldb::Args),
    /// Browse the bundled catalog or export installable Lua extensions.
    Extensions(extensions_cmd::Args),
    /// Analyze a selection, build shapes or transfer structures (experimental).
    Edit(edit_cmd::Args),
    /// Convert item stacks, chunks, or entire worlds between editions.
    Convert(convert_cmd::Args),
    /// Inspect the embedded semantic registry table (`stats`).
    Registry(registry_cmd::Args),
    /// World Pruner: delete chunks by box/circle/polygon/split/time layers.
    Prune(prune_cmd::Args),
    /// Render a top-down map PNG (Chunk Locator view; slicer, biome tint).
    Render(render_cmd::Args),
    /// Decode everything in a world and report failures (run after edits).
    Verify(verify_cmd::Args),
    /// Show the project roadmap: what's done, in progress, and planned.
    Roadmap(roadmap_cmd::Args),
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Inspect(args) => inspect::run(&args),
        Command::Nbt(args) => nbt_cmd::run(&args),
        Command::Chunks(args) => chunks::run(&args),
        Command::Chunk(args) => chunk::run(&args),
        Command::Ldb(args) => ldb::run(&args),
        Command::Extensions(args) => extensions_cmd::run(&args),
        Command::Edit(args) => edit_cmd::run(&args),
        Command::Convert(args) => convert_cmd::run(&args),
        Command::Registry(args) => registry_cmd::run(args),
        Command::Prune(args) => prune_cmd::run(&args),
        Command::Render(args) => render_cmd::run(&args),
        Command::Verify(args) => verify_cmd::run(&args),
        Command::Roadmap(args) => roadmap_cmd::run(&args),
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        let mut source: Option<&dyn std::error::Error> = std::error::Error::source(err.as_ref());
        while let Some(s) = source {
            eprintln!("  caused by: {s}");
            source = s.source();
        }
        std::process::exit(1);
    }
}

/// Keeps archive extraction alive for just as long as a CLI command needs
/// it. Folder reads stay in place. The guard also cleans up on errors.
struct WorldInput<'a> {
    original: &'a std::path::Path,
    extracted: Option<omt_world::Workspace>,
}

impl<'a> WorldInput<'a> {
    fn open(path: &'a std::path::Path) -> Result<Self, omt_world::WorkspaceError> {
        use omt_world::workspace;
        let extracted = (path.is_file() && workspace::is_archive(path))
            .then(|| omt_world::Workspace::open(path, &workspace::default_base()))
            .transpose()?;
        Ok(Self { original: path, extracted })
    }

    fn root(&self) -> &std::path::Path {
        self.extracted.as_ref().map_or(self.original, |ws| ws.root())
    }
}
