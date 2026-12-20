//! Optional local Discord IPC. Only static tool names cross this boundary.
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use discord_rich_presence::{DiscordIpc, DiscordIpcClient, activity};

use crate::{OmniMCTools, Page};

pub fn valid_id(id: &str) -> bool {
    (15..=20).contains(&id.len())
        && !id.starts_with('0')
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u64>().is_ok()
}

pub struct Presence {
    id: String,
    last: &'static str,
    send: mpsc::Sender<&'static str>,
}

impl OmniMCTools {
    pub(crate) fn sync_presence(&mut self) {
        let id = &self.settings.discord_application_id;
        if id.is_empty() || !valid_id(id) {
            self.presence = None;
            return;
        }
        let name = match self.screen {
            Page::Tool(app) => app.name(),
            Page::Session(i) => self.sessions.get(i).map_or("Workspace", |s| s.app.name()),
            Page::Doc(_) => "NBT Editor",
            Page::Console => "Console saves",
            Page::Library => "World library",
            Page::Extensions | Page::ExtTool(_) => "Extensions",
            Page::Home | Page::Settings => "Home",
        };
        if let Some(worker) = &mut self.presence
            && worker.id == *id
            && (worker.last == name || worker.send.send(name).is_ok())
        {
            worker.last = name;
            return;
        }
        let (send, changes) = mpsc::channel();
        let client_id = id.clone();
        self.presence = std::thread::Builder::new()
            .name("omt-presence".into())
            .spawn(move || publish(&client_id, name, changes))
            .ok()
            .map(|_| Presence {
                id: id.clone(),
                last: name,
                send,
            });
    }
}

fn publish(id: &str, mut tool: &'static str, changes: mpsc::Receiver<&'static str>) {
    let mut client = DiscordIpcClient::new(id);
    let mut connected = false;
    let mut next = std::time::Instant::now();
    loop {
        match changes.recv_timeout(next.saturating_duration_since(std::time::Instant::now())) {
            Ok(name) => {
                tool = name;
                next = std::time::Instant::now() + Duration::from_millis(1500);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !connected {
            connected = client.connect().is_ok();
        }
        let activity = activity::Activity::new().details("OmniMCTools").state(tool);
        if connected && client.set_activity(activity).is_err() {
            let _ = client.close();
            connected = false;
        }
        next = std::time::Instant::now() + Duration::from_secs(60);
    }
    if connected {
        let _ = client.clear_activity();
        let _ = client.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_off_and_rejects_malformed_ids() {
        assert!(!valid_id(&crate::Settings::default().discord_application_id));
        assert!(valid_id("123456789012345678"));
        for invalid in ["0", "000000000000000000", "123456789012345678a", "99999999999999999999"] {
            assert!(!valid_id(invalid));
        }
    }
}
