use crate::config;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Sentinel memory subsystem (target-scoped + global).
///
/// Layers:
/// - Session transcript (append-only JSONL): every message & tool I/O, verbatim, lossless.
/// - Session summary file: model-authored compaction snapshots.
/// - Target memory: per-target knowledge base (findings, vulns, notes). Isolated per target.
/// - Global memory: cross-target knowledge (techniques, tool notes).
///
/// The model decides what to store (`memory_write`) and how to retrieve
/// (`memory_search` / `memory_read` / `transcript_read` / `transcript_search`).
/// We only provide machinery.

pub fn transcript_path(session_id: &str) -> PathBuf {
    config::session_dir(session_id).join("transcript.jsonl")
}

pub fn summaries_path(session_id: &str) -> PathBuf {
    config::session_dir(session_id).join("summaries.md")
}

pub fn context_path(session_id: &str) -> PathBuf {
    config::session_dir(session_id).join("context.json")
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct SavedContext {
    pub messages: Vec<crate::llm::ChatMessage>,
    pub total_tokens: u64,
    pub scope: String,
}

/// Atomically persist the exact LLM conversation context (system prompt,
/// compaction summary, atomic tool_calls + tool_results, and token usage)
/// so stop/restart/session-switch resumes with 100% lossless context.
pub fn save_context(
    session_id: &str,
    messages: &[crate::llm::ChatMessage],
    total_tokens: u64,
    scope: &str,
) {
    if session_id.is_empty() {
        return;
    }
    let ctx = SavedContext {
        messages: messages.to_vec(),
        total_tokens,
        scope: scope.to_string(),
    };
    let final_path = context_path(session_id);
    let tmp_path = final_path.with_extension("json.tmp");
    if let Ok(json_str) = serde_json::to_string(&ctx) {
        if std::fs::write(&tmp_path, json_str).is_ok() {
            let _ = std::fs::rename(&tmp_path, &final_path);
        }
    }
}

pub fn load_context(session_id: &str) -> Option<SavedContext> {
    let raw = std::fs::read_to_string(context_path(session_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Append one record to the session transcript (never truncated).
pub fn append_transcript(session_id: &str, record: &Value) {
    let p = transcript_path(session_id);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        use std::io::Write;
        let _ = writeln!(f, "{}", record);
    }
}

/// Append a model-authored summary snapshot with timestamp.
pub fn append_summary(session_id: &str, target: &str, text: &str) {
    let p = summaries_path(session_id);
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        use std::io::Write;
        let _ = writeln!(f, "\n## {stamp}\n\n{}\n", text);
    }
    if !target.is_empty() {
        let fname = format!("session-{}.md", session_id);
        let _ = memory_write_scoped(target, &fname, &format!("\n## {stamp} (session {session_id})\n\n{}\n", text));
    }
}

// ---- Scoped memory (global + target) ----

pub enum Scope {
    Global,
    Target,
}

fn dir_for(target: &str, scope: Scope) -> PathBuf {
    match scope {
        Scope::Global => config::global_memory_dir(),
        Scope::Target => config::target_memory_dir(target),
    }
}

fn resolve_file(target: &str, fname: &str) -> Result<(PathBuf, Scope), String> {
    // "global/notes.md" or "target/recon.md" prefix routes explicitly;
    // bare names default to target scope (findings are per-target by design).
    let f = fname.trim_start_matches("./").trim_start_matches('/');
    if let Some(rest) = f.strip_prefix("global/") {
        return Ok((dir_for(target, Scope::Global).join(sanitize_fname(rest)), Scope::Global));
    }
    if let Some(rest) = f.strip_prefix("target/") {
        return Ok((dir_for(target, Scope::Target).join(sanitize_fname(rest)), Scope::Target));
    }
    Ok((dir_for(target, Scope::Target).join(sanitize_fname(f)), Scope::Target))
}

pub fn memory_write_scoped(target: &str, fname: &str, content: &str) -> Result<String, String> {
    let (p, _) = resolve_file(target, fname)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(|e| e.to_string())?;
    use std::io::Write;
    f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(format!("written: {}", p.display()))
}

pub fn memory_overwrite_scoped(target: &str, fname: &str, content: &str) -> Result<String, String> {
    let (p, _) = resolve_file(target, fname)?;
    std::fs::write(&p, content).map_err(|e| e.to_string())?;
    Ok(format!("overwritten: {}", p.display()))
}

/// List both target and global memory files: [{file, bytes, scope}]
pub fn memory_list_scoped(target: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (scope_name, dir) in [("target", config::target_memory_dir(target)), ("global", config::global_memory_dir())] {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if let Ok(md) = e.metadata() {
                    out.push(json!({
                        "file": e.file_name().to_string_lossy(),
                        "bytes": md.len(),
                        "scope": scope_name,
                    }));
                }
            }
        }
    }
    out
}

pub fn memory_read_scoped(target: &str, fname: &str, offset: Option<u64>, length: Option<u64>) -> Result<String, String> {
    let (p, _) = resolve_file(target, fname)?;
    let data = std::fs::read(&p).map_err(|e| e.to_string())?;
    let start = offset.unwrap_or(0).min(data.len() as u64) as usize;
    let end = match length {
        Some(l) => (start + l as usize).min(data.len()),
        None => data.len(),
    };
    Ok(String::from_utf8_lossy(&data[start..end]).into_owned())
}

/// Grep across target + global memory. Returns "scope/file:lineNo: text".
pub fn memory_search_scoped(target: &str, pattern: &str, max_results: usize) -> Result<Vec<String>, String> {
    let re = regex::Regex::new(pattern).map_err(|e| format!("bad regex: {e}"))?;
    let mut out = Vec::new();
    for (scope_name, dir) in [("target", config::target_memory_dir(target)), ("global", config::global_memory_dir())] {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let path = e.path();
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (i, line) in content.lines().enumerate() {
                        if re.is_match(line) {
                            out.push(format!(
                                "{}/{}:{}: {}",
                                scope_name,
                                e.file_name().to_string_lossy(),
                                i + 1,
                                line.chars().take(500).collect::<String>()
                            ));
                            if out.len() >= max_results {
                                return Ok(out);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

// ---- Transcript access for the model ----

/// Read a line range (1-indexed).
pub fn transcript_read(session_id: &str, start_line: u64, count: u64) -> Result<String, String> {
    let p = transcript_path(session_id);
    let content = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let sel: Vec<&str> = content
        .lines()
        .skip(start_line.saturating_sub(1) as usize)
        .take(count as usize)
        .collect();
    Ok(sel.join("\n"))
}

/// Regex search over transcript lines, returns "lineNo: line" matches.
pub fn transcript_search(session_id: &str, pattern: &str, max_results: usize) -> Result<Vec<String>, String> {
    let re = regex::Regex::new(pattern).map_err(|e| format!("bad regex: {e}"))?;
    let content = std::fs::read_to_string(transcript_path(session_id)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if re.is_match(line) {
            out.push(format!("{}: {}", i + 1, line.chars().take(600).collect::<String>()));
            if out.len() >= max_results {
                break;
            }
        }
    }
    Ok(out)
}

pub fn transcript_line_count(session_id: &str) -> u64 {
    std::fs::read_to_string(transcript_path(session_id))
        .map(|c| c.lines().count() as u64)
        .unwrap_or(0)
}

fn sanitize_fname(fname: &str) -> String {
    let cleaned: String = fname
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "untitled.md".to_string()
    } else {
        cleaned
    }
}
