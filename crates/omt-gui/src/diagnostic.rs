//! Local, opt-in timing log. Record event kinds and timings only.
//! No paths, coordinates, file contents, UUIDs or user input.
use std::io::{self, Write};
use std::path::Path;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use crate::Message;

type Entry = (&'static str, Duration);
static WRITER: OnceLock<Option<mpsc::SyncSender<Entry>>> = OnceLock::new();

pub fn event(m: &Message) -> Option<&'static str> {
    Some(match m {
        Message::SessionReply(_, reply) => return event(reply),
        Message::SessionOpened(_, _, Ok(_)) => "world opened",
        Message::SessionOpened(_, _, Err(_)) => "world open failed",
        Message::SessionSaved(_, _, Ok(_)) => "world saved",
        Message::SessionSaved(_, _, Err(_)) => "world save failed",
        Message::ConsoleReady(Ok(_)) => "console index opened",
        Message::ConsoleReady(Err(_)) => "console index failed",
        Message::Scanned(_) => "library scan completed",
        Message::Settings(crate::SettingsMsg::Save) => "settings save requested",
        Message::Recoveries(Ok(_)) => "recovery scan completed",
        Message::Recoveries(Err(_)) => "recovery scan failed",
        Message::SaveSession(_) => "world save requested",
        _ => return None,
    })
}

pub fn record(kind: Option<&'static str>, elapsed: Duration) {
    if kind.is_none() && elapsed < Duration::from_millis(100) {
        return;
    }
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(32);
        std::thread::Builder::new()
            .name("omt-log".into())
            .spawn(move || {
                let dir = crate::settings::config_dir();
                for entry in rx {
                    if let Err(e) = append(&dir, entry) {
                        eprintln!("Local diagnostic log unavailable ({e})");
                        break;
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    if let Some(tx) = writer {
        let _ = tx.try_send((kind.unwrap_or("slow UI update"), elapsed));
    }
}

fn append(dir: &Path, (kind, elapsed): Entry) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join("debug.log");
    if file.is_symlink() {
        return Err(io::Error::other("unexpected symbolic link"));
    }
    if file.metadata().is_ok_and(|meta| meta.len() >= 1024 * 1024) {
        std::fs::rename(&file, dir.join("debug.log.1"))?;
    }
    let mut log = std::fs::OpenOptions::new().append(true).create(true).open(file)?;
    writeln!(
        log,
        "{}  {kind}  UI {} µs",
        chrono::Utc::now().to_rfc3339(),
        elapsed.as_micros()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_log_rotates_and_omits_error_details() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("debug.log"), vec![0; 1024 * 1024]).unwrap();
        let label = event(&Message::ConsoleReady(Err("personal data".into()))).unwrap();
        append(dir.path(), (label, Duration::from_millis(20))).unwrap();
        let line = std::fs::read_to_string(dir.path().join("debug.log")).unwrap();
        assert!(line.contains("console index failed"));
        assert!(!line.contains("personal data"));
        assert!(dir.path().join("debug.log.1").exists());
    }
}
