//! `omt chunks <world>` — enumerate chunk columns.

use std::path::PathBuf;

use omt_world::detect;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// World folder or archive.
    world: PathBuf,

    /// Dimension: 0 overworld (default), 1 nether, 2 end.
    #[arg(long, default_value_t = 0)]
    dim: u8,

    /// Machine-readable JSON output.
    #[arg(long)]
    json: bool,
}

pub fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let input = crate::WorldInput::open(&args.world)?;
    let root = input.root();
    let mut chunks = if omt_world::console::is_3ds(root) || omt_world::console::is_wii_u(root) {
        let mut info = omt_world::console::inspect(root)?;
        for note in &info.notes {
            eprintln!("{note}");
        }
        if info.chunks.is_empty() && !info.notes.is_empty() {
            return Err("no readable chunk index".into());
        }
        info.chunks
            .remove(&args.dim)
            .unwrap_or_default()
            .into_iter()
            .collect::<Vec<_>>()
    } else {
        match detect(root)? {
            omt_world::Detected::BedrockFolder { .. } => {
                omt_bedrock::BedrockWorld::open_read_only(root)?.list_chunks(args.dim)?
            }
            omt_world::Detected::JavaFolder { .. } => {
                let world = omt_java::JavaWorld::open(root)?;
                let chunks = world.list_chunks(args.dim)?;
                if chunks.is_empty() && world.dimension_dir(args.dim).is_none_or(|d| !d.is_dir()) {
                    eprintln!("note: dimension {} has no region files", args.dim);
                }
                chunks
            }
            omt_world::Detected::Archive(_) => return Err("nested archives are unsupported".into()),
        }
    };
    chunks.sort_unstable();
    if args.json {
        let mut out = std::io::BufWriter::new(std::io::stdout().lock());
        use std::io::Write;
        write!(
            out,
            "{{\"world\":{},\"dim\":{},\"count\":{},\"chunks\":",
            serde_json::to_string(&args.world.to_string_lossy())?,
            args.dim,
            chunks.len()
        )?;
        serde_json::to_writer(&mut out, &chunks)?;
        writeln!(out, "}}")?;
        out.flush()?;
    } else {
        println!("{} chunks in dimension {}", chunks.len(), args.dim);
        for (x, z) in chunks {
            println!("{x} {z}");
        }
    }
    Ok(())
}
