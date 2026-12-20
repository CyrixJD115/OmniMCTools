//! On-demand Java profile lookup. Only the selected UUID leaves this device.
//! The cache is distinct from the user's editable aliases.
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
const TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Serialize, Deserialize, Debug)]
struct Profile {
    id: String,
    name: String,
}

pub fn uuid(s: &str) -> Option<String> {
    if s.len() != 32 && s.len() != 36 {
        return None;
    }
    for (i, b) in s.bytes().enumerate() {
        if s.len() == 36 && matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return None;
            }
        } else if !b.is_ascii_hexdigit() {
            return None;
        }
    }
    Some(s.replace('-', "").to_ascii_lowercase())
}

fn profile(data: &[u8], id: &str) -> Result<Profile, String> {
    let p: Profile = serde_json::from_slice(data).map_err(|_| "No matching Java profile")?;
    if uuid(&p.id).as_deref() != Some(id)
        || !(1..=16).contains(&p.name.len())
        || !p
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Invalid profile response".into());
    }
    Ok(p)
}

fn reserve(now: Instant, next: &mut Option<Instant>) -> Result<(), String> {
    if next.is_some_and(|t| t > now) {
        return Err("Please wait before looking up another name".into());
    }
    *next = Some(now + Duration::from_secs(1));
    Ok(())
}

pub fn lookup(player: &str) -> Result<String, String> {
    let id = uuid(player).ok_or("Invalid Java UUID")?;
    let dir = crate::settings::config_dir().join("profiles");
    let path = dir.join(format!("{id}.json"));
    if let Ok(m) = path.metadata()
        && m.len() <= 1024
        && m.modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < TTL)
        && let Ok(data) = std::fs::read(&path)
        && let Ok(p) = profile(&data, &id)
    {
        return Ok(p.name);
    }
    reserve(
        Instant::now(),
        &mut *NEXT.lock().map_err(|_| "Profile service busy")?,
    )?;
    let url = format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}");
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(8))
        .build();
    let response = match agent.get(&url).set("User-Agent", "OmniMCTools").call() {
        Ok(r) if r.status() == 200 => r,
        Err(ureq::Error::Status(429, _)) => {
            if let Ok(mut next) = NEXT.lock() {
                *next = Some(Instant::now() + Duration::from_secs(60));
            }
            return Err("Mojang rate limit reached. Try again in a minute.".into());
        }
        Ok(_) | Err(ureq::Error::Status(404, _)) => return Err("No matching Java profile".into()),
        Err(_) => return Err("Could not reach Mojang. You can still assign a local name.".into()),
    };
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 65536 {
        return Err("Unexpectedly large player profile".into());
    }
    let p = profile(&bytes, &id)?;
    // Persist only the UUID and name. A read-only settings folder still
    // allows an explicit lookup to succeed.
    if std::fs::create_dir_all(&dir).is_ok()
        && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&dir)
        && serde_json::to_writer(&mut tmp, &p).is_ok()
        && tmp.flush().is_ok()
    {
        let _ = tmp.persist(path);
    }
    Ok(p.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_identity_and_request_spacing() {
        let id = uuid("aaaaaaaa-bbbb-4ccc-9ddd-EEEEEEEEEEEE").unwrap();
        assert_eq!(id, "aaaaaaaabbbb4ccc9dddeeeeeeeeeeee");
        assert!(uuid("../foo").is_none());
        let json = format!(r#"{{"id":"{id}","name":"Test_123","properties":[]}}"#);
        assert_eq!(profile(json.as_bytes(), &id).unwrap().name, "Test_123");
        assert!(profile(json.as_bytes(), "other").is_err());
        let now = Instant::now();
        let mut next = None;
        assert!(reserve(now, &mut next).is_ok());
        assert!(reserve(now, &mut next).is_err());
        assert!(reserve(now + Duration::from_secs(1), &mut next).is_ok());
    }
}
