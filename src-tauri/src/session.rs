use crate::config;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Session store: sessions.json — a single human-readable registry.
/// Each entry: { id, title, title_is_auto, target, created_at, updated_at,
///               approval_mode, directive }
///
/// Behavior:
/// - "New chat" reuses an empty draft session instead of duplicating rows.
/// - Most recently updated session sorts first.

pub fn sessions_file() -> PathBuf {
    config::data_dir().join("sessions.json")
}

#[derive(Clone, Debug, Default)]
/// Data carrier for the UI; some fields are read by future UI panels.
#[allow(dead_code)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub title_is_auto: bool,
    pub target: String,
    pub directive: String,
    pub approval_mode: String,
    pub created_at: i64,
    pub updated_at: i64,
}

fn load() -> Vec<Value> {
    std::fs::read_to_string(sessions_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn save(rows: &[Value]) -> Result<(), String> {
    let v = Value::Array(rows.to_vec());
    serde_json::to_string_pretty(&v)
        .map_err(|e| e.to_string())
        .and_then(|s| std::fs::write(sessions_file(), s).map_err(|e| e.to_string()))
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// List sessions sorted by most recent activity.
pub fn list_sessions() -> Vec<Value> {
    let mut rows = load();
    rows.sort_by(|a, b| {
        b["updated_at"].as_i64().unwrap_or(0).cmp(&a["updated_at"].as_i64().unwrap_or(0))
    });
    rows
}

/// Get one session's metadata.
pub fn get_session(id: &str) -> Option<SessionMeta> {
    load().into_iter().find(|r| r["id"].as_str() == Some(id)).map(|r| SessionMeta {
        id: r["id"].as_str().unwrap_or("").into(),
        title: r["title"].as_str().unwrap_or("").into(),
        title_is_auto: r["title_is_auto"].as_bool().unwrap_or(true),
        target: r["target"].as_str().unwrap_or("").into(),
        directive: r["directive"].as_str().unwrap_or("").into(),
        approval_mode: r["approval_mode"].as_str().unwrap_or("auto").into(),
        created_at: r["created_at"].as_i64().unwrap_or(0),
        updated_at: r["updated_at"].as_i64().unwrap_or(0),
    })
}

/// Create a session (or reuse an existing empty draft).
pub fn create_session(target: &str, directive: &str, approval_mode: &str) -> Result<SessionMeta, String> {
    let mut rows = load();

    // Draft reuse: an empty session (no records, no target) is reused.
    let empty_draft = rows.iter().position(|r| {
        r["target"].as_str().unwrap_or("").is_empty()
            && transcript_line_count(r["id"].as_str().unwrap_or("")) == 0
    });

    let id = match empty_draft {
        Some(idx) => {
            rows[idx]["target"] = json!(target);
            if !directive.is_empty() {
                rows[idx]["directive"] = json!(directive);
            }
            rows[idx]["approval_mode"] = json!(approval_mode);
            rows[idx]["updated_at"] = json!(now());
            rows[idx]["id"].as_str().unwrap_or("").to_string()
        }
        None => {
            let id = uuid_v4();
            rows.push(json!({
                "id": id,
                "title": auto_title(target),
                "title_is_auto": true,
                "target": target,
                "directive": directive,
                "approval_mode": approval_mode,
                "created_at": now(),
                "updated_at": now(),
            }));
            id
        }
    };

    save(&rows)?;
    get_session(&id).ok_or_else(|| "session vanished".into())
}

/// Update fields of a session inside the store.
pub fn touch<F: FnOnce(&mut Value)>(id: &str, f: F) -> Result<(), String> {
    let mut rows = load();
    let row = rows
        .iter_mut()
        .find(|r| r["id"].as_str() == Some(id))
        .ok_or_else(|| format!("session {id} not found"))?;
    f(row);
    row["updated_at"] = json!(now());
    save(&rows)
}

/// Delete a session and its data directory.
pub fn delete_session(id: &str) -> Result<(), String> {
    let rows: Vec<Value> = load().into_iter().filter(|r| r["id"].as_str() != Some(id)).collect();
    save(&rows)?;
    let _ = std::fs::remove_dir_all(config::session_dir(id));
    Ok(())
}

/// Derive a clean workspace/memory scope name from any free-form user prompt.
/// - URL/domain → hostname (e.g. "example.com")
/// - IPv4 address → IP string (e.g. "10.10.10.5")
/// - Otherwise → "general"
pub fn extract_scope_from_prompt(prompt: &str) -> String {
    if let Ok(re_url) = regex::Regex::new(r"https?://([a-zA-Z0-9.-]+\.[a-zA-Z]{2,}|(?:\d{1,3}\.){3}\d{1,3})") {
        if let Some(cap) = re_url.captures(prompt) {
            if let Some(host) = cap.get(1) {
                return host.as_str().to_lowercase();
            }
        }
    }
    if let Ok(re_dom) = regex::Regex::new(r"\b([a-zA-Z0-9-]+\.(?:com|net|org|io|tr|gov|edu|ai|dev|app|co|xyz|info|biz|me|uk|de|fr)(?:\.[a-zA-Z]{2})?)\b") {
        if let Some(cap) = re_dom.captures(prompt) {
            if let Some(dom) = cap.get(1) {
                return dom.as_str().to_lowercase();
            }
        }
    }
    if let Ok(re_ip) = regex::Regex::new(r"\b((?:\d{1,3}\.){3}\d{1,3})\b") {
        if let Some(cap) = re_ip.captures(prompt) {
            if let Some(ip) = cap.get(1) {
                return ip.as_str().to_string();
            }
        }
    }
    "general".to_string()
}

/// Auto-title: derive a readable title from a prompt or target (first 46 chars).
pub fn auto_title(text: &str) -> String {
    let clean = text
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .replace('\n', " ");
    let compact: String = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = compact.chars().take(46).collect();
    if short.is_empty() {
        "New Session".to_string()
    } else if compact.chars().count() > 46 {
        format!("{short}…")
    } else {
        short
    }
}

pub fn set_title(id: &str, title: &str, is_auto: bool) -> Result<(), String> {
    touch(id, |r| {
        r["title"] = json!(title);
        r["title_is_auto"] = json!(is_auto);
    })
}

pub fn transcript_line_count(session_id: &str) -> usize {
    let p = config::session_dir(session_id).join("transcript.jsonl");
    std::fs::read_to_string(p).map(|c| c.lines().count()).unwrap_or(0)
}

fn uuid_v4() -> String {
    // RFC4122-ish v4 from OS randomness — no external crate needed.
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() ^ std::process::id() as u128;
    let rnd = |seed: &mut u128| {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (*seed >> 33) as u32
    };
    let a = rnd(&mut seed);
    let b = rnd(&mut seed);
    let c = rnd(&mut seed);
    let d = rnd(&mut seed);
    let e = rnd(&mut seed);
    format!("{a:08x}-{b:04x}-4{c:03x}-9{d:03x}-{e:08x}{d:04x}")
}
