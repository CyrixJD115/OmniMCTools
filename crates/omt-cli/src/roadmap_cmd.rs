//! `omt roadmap` — the dev-facing status board: what is done, what is in
//! progress, and what is planned.
//!
//! The data is the committed `roadmap.json` embedded at build time (the
//! binary cannot read the repo at runtime). It mirrors PLAN.md — keep the
//! two in step when a milestone lands.

use clap::Parser;

/// The roadmap, committed beside the crate and embedded into the binary.
const ROADMAP: &str = include_str!("../roadmap.json");

#[derive(Debug, Parser)]
pub struct Args {
    /// Show only completed items.
    #[arg(long, conflicts_with = "next")]
    pub done: bool,
    /// Show only what is still open (in progress + planned + experimental).
    #[arg(long)]
    pub next: bool,
    /// Print the matching sections as JSON (for tooling).
    #[arg(long)]
    pub json: bool,
}

/// One status value, with how it renders.
struct Status {
    glyph: &'static str,
    label: &'static str,
    /// Whether this status counts as "still open" for the `--next` filter.
    open: bool,
}

fn status_of(key: &str) -> Status {
    match key {
        "done" => Status {
            glyph: "✓",
            label: "done",
            open: false,
        },
        "wip" => Status {
            glyph: "◐",
            label: "wip ",
            open: true,
        },
        "next" => Status {
            glyph: "·",
            label: "next",
            open: true,
        },
        "alpha" => Status {
            glyph: "α",
            label: "alpha",
            open: true,
        },
        "dropped" => Status {
            glyph: "✗",
            label: "drop",
            open: false,
        },
        _ => Status {
            glyph: "?",
            label: "?   ",
            open: true,
        },
    }
}

fn matches(item: &serde_json::Value, args: &Args) -> bool {
    let key = item["status"].as_str().unwrap_or("");
    (!args.done || key == "done") && (!args.next || status_of(key).open)
}

fn filtered(mut doc: serde_json::Value, args: &Args) -> serde_json::Value {
    if (args.done || args.next)
        && let Some(sections) = doc["sections"].as_array_mut()
    {
        sections.retain_mut(|section| {
            let Some(items) = section["items"].as_array_mut() else {
                return false;
            };
            items.retain(|item| matches(item, args));
            !items.is_empty()
        });
    }
    doc
}

pub fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let doc: serde_json::Value = serde_json::from_str(ROADMAP)?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&filtered(doc, args))?);
        return Ok(());
    }

    let updated = doc["updated"].as_str().unwrap_or("?");
    let empty = Vec::new();
    let sections = doc["sections"].as_array().unwrap_or(&empty);

    // Tally the whole roadmap (before filtering), so the header is stable.
    let (mut done, mut open) = (0usize, 0usize);
    for sec in sections {
        for item in sec["items"].as_array().unwrap_or(&empty) {
            let st = status_of(item["status"].as_str().unwrap_or(""));
            if st.label.trim() == "drop" {
                continue;
            }
            if st.open {
                open += 1;
            } else {
                done += 1;
            }
        }
    }

    println!("OmniMCTools roadmap — updated {updated}");
    println!("{done} done · {open} open    (see PLAN.md for the full spec)");
    if args.done {
        println!("filter: completed only");
    } else if args.next {
        println!("filter: still open (wip + planned + experimental)");
    }

    for sec in sections {
        let name = sec["name"].as_str().unwrap_or("");
        let items: Vec<&serde_json::Value> = sec["items"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter(|item| matches(item, args))
            .collect();
        if items.is_empty() {
            continue;
        }
        println!("\n{name}");
        for item in items {
            let st = status_of(item["status"].as_str().unwrap_or(""));
            let title = item["title"].as_str().unwrap_or("?");
            println!("  {} {}  {title}", st.glyph, st.label);
            if let Some(note) = item["note"].as_str()
                && !note.is_empty()
            {
                println!("            — {note}");
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_filters_follow_text_filters_and_hide_empty_sections() {
        for done in [false, true] {
            let args = Args {
                done,
                next: !done,
                json: true,
            };
            let doc = filtered(serde_json::from_str(ROADMAP).unwrap(), &args);
            let sections = doc["sections"].as_array().unwrap();
            assert!(!sections.is_empty());
            for section in sections {
                let items = section["items"].as_array().unwrap();
                assert!(!items.is_empty());
                for item in items {
                    let status = item["status"].as_str().unwrap();
                    assert_eq!(status == "done", done);
                    assert!(matches!(status, "done" | "wip" | "next" | "alpha"));
                }
            }
        }
    }
}
