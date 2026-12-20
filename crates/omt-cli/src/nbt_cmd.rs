//! `omt nbt <file>` — parse and dump an NBT file.

use std::path::PathBuf;

use omt_nbt::{ByteOrder, NbtDocument};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// NBT file: Java .dat (gzip/raw, big-endian), Bedrock level.dat, or a
    /// bare payload.
    file: PathBuf,

    /// Force little-endian (Bedrock disk) interpretation.
    #[arg(long, conflicts_with = "be")]
    le: bool,

    /// Force big-endian (Java) interpretation (default).
    #[arg(long)]
    be: bool,

    /// Treat the file as a Bedrock level.dat (8-byte header, LE).
    #[arg(long, conflicts_with_all = ["be","le"])]
    bedrock_header: bool,

    /// Output SNBT instead of the tree view.
    #[arg(long, conflicts_with = "json")]
    snbt: bool,

    /// Output a hex dump of the raw file instead of parsing.
    #[arg(long, conflicts_with_all = ["snbt","json","le","be","bedrock_header"])]
    hex: bool,

    /// Path of the tag to edit (e.g. `Data.GameRules.keepInventory`,
    /// `Inventory[0].Count`). Implies an in-place edit unless --out is given.
    #[arg(long, value_name = "PATH", requires = "value", conflicts_with = "hex")]
    set: Option<String>,

    /// SNBT value to write (e.g. `1b`, `\"new name\"`, `[I; 1, 2]`).
    #[arg(long, value_name = "SNBT", requires = "set", allow_hyphen_values = true)]
    value: Option<String>,

    /// Save to this file instead of editing in place.
    #[arg(long, requires = "set")]
    out: Option<PathBuf>,

    /// Output JSON instead of the tree view (numbers lose NBT width).
    #[arg(long)]
    json: bool,

    /// Pretty (multi-line) SNBT with `--snbt`.
    #[arg(long, requires = "snbt")]
    pretty: bool,
}

pub fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    if args.hex {
        use std::io::Write;
        let mut file = std::fs::File::open(&args.file)?;
        let mut output = std::io::BufWriter::new(std::io::stdout().lock());
        dump_hex(&mut file, &mut output)?;
        output.flush()?;
        return Ok(());
    }
    let bytes = omt_nbt::document::read_file(&args.file)?;
    let doc = if args.bedrock_header {
        NbtDocument::from_level_dat(&args.file, &bytes)?
    } else if args.le || args.be {
        NbtDocument::from_order(
            &args.file,
            &bytes,
            if args.le {
                ByteOrder::Little
            } else {
                ByteOrder::Big
            },
        )?
    } else {
        NbtDocument::from_bytes(&args.file, &bytes)?
    };
    if let (Some(path), Some(value)) = (&args.set, &args.value) {
        return run_set(args, doc, path, value);
    }
    let nbt = doc.nbt;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&nbt.tag)?);
    } else if args.snbt {
        if args.pretty {
            println!("{}", omt_nbt::snbt::to_snbt_pretty(&nbt.tag));
        } else {
            println!("{}", omt_nbt::snbt::to_snbt(&nbt.tag));
        }
    } else {
        print!("{}", omt_nbt::tree::dump(&nbt));
    }
    Ok(())
}

fn run_set(
    args: &Args,
    mut doc: NbtDocument,
    path: &str,
    value: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use omt_nbt::{EditOp, TagPath, UndoStack};
    use std::str::FromStr;

    let tag_path = TagPath::from_str(path).map_err(|e| format!("{e}"))?;
    let new_value =
        omt_nbt::snbt::from_snbt(value).map_err(|e| format!("invalid SNBT value: {e}"))?;

    let mut undo = UndoStack::default();
    undo.edit(doc.root_mut(), |root| {
        EditOp::prepare_set(root, &tag_path, new_value.clone())
    })
    .map_err(|e| format!("edit failed: {e}"))?;

    let target = if let Some(out) = &args.out {
        out.clone()
    } else {
        args.file.clone()
    };
    // Re-point the document's path so save_to/backup target the right file.
    doc.path = target.clone();
    let backup = doc.save_to(&target).map_err(|e| format!("{e}"))?;
    println!(
        "set {} = {} → {}{}",
        path,
        value,
        target.display(),
        match backup {
            Some(b) => format!(" (backup: {})", b.display()),
            None => String::new(),
        }
    );
    Ok(())
}

fn dump_hex(input: &mut impl std::io::Read, output: &mut impl std::io::Write) -> std::io::Result<()> {
    let mut block = [0u8; 16384];
    let mut offset = 0;
    loop {
        let mut used = 0;
        while used < block.len() {
            let n = input.read(&mut block[used..])?;
            if n == 0 { break; }
            used += n;
        }
        if used > 0 {
            let lines = omt_nbt::tree::hexdump_at(&block[..used], offset);
            // Emit the end offset only after the very last block.
            if let Some((rows, _)) = lines.trim_end_matches('\n').rsplit_once('\n') {
                writeln!(output, "{rows}")?;
            }
            offset += used as u64;
        }
        if used < block.len() { break; }
    }
    if offset > 0 { writeln!(output, "{offset:08x}")?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_breaks_preserve_offsets_and_single_footer() {
        for size in [0, 1, 16, 16384, 32771] {
            let data = vec![42; size];
            let mut out = Vec::new();
            dump_hex(&mut data.as_slice(), &mut out).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), omt_nbt::tree::hexdump(&data));
        }
    }
}
