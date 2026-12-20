use serde_json::json;
use std::path::PathBuf;

/// Sentinel data directory:
/// - Windows: %APPDATA%\sentinel-ai
/// - macOS:   ~/Library/Application Support/sentinel-ai
/// - Linux:   $XDG_DATA_HOME/sentinel-ai or ~/.local/share/sentinel-ai
pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));

    #[cfg(target_os = "macos")]
    let base = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join("Library").join("Application Support"))
        .unwrap_or_else(|_| PathBuf::from("."));

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(|_| PathBuf::from("."));

    let d = base.join("sentinel-ai");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Global (cross-target) persistent memory: %APPDATA%\sentinel-ai\memory
pub fn global_memory_dir() -> PathBuf {
    let d = data_dir().join("memory");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Target-scoped memory: %APPDATA%\sentinel-ai\targets\<domain>\memory
/// Every finding the model saves for a target lives isolated under it.
pub fn target_dir(target: &str) -> PathBuf {
    let d = data_dir().join("targets").join(sanitize_dirname(target));
    let _ = std::fs::create_dir_all(d.join("memory"));
    let _ = std::fs::create_dir_all(d.join("workspace"));
    d
}

pub fn target_memory_dir(target: &str) -> PathBuf {
    target_dir(target).join("memory")
}

/// Model-generated artifacts (scripts, payloads, reports) land here —
/// never scattered across the user's computer.
pub fn target_workspace_dir(target: &str) -> PathBuf {
    target_dir(target).join("workspace")
}

/// Session transcripts: %APPDATA%\sentinel-ai\sessions\<id>\
pub fn session_dir(session_id: &str) -> PathBuf {
    let d = data_dir().join("sessions").join(sanitize_dirname(session_id));
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

fn sanitize_dirname(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    let short: String = cleaned.chars().take(64).collect();
    if short.is_empty() { "general".into() } else { short }
}

/// Read a config value (config.json is the single source of truth).
pub fn read_config() -> serde_json::Value {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|t| {
            // BOM-tolerant parse (some editors/tools prepend UTF-8 BOM).
            let clean = t.strip_prefix('\u{feff}').unwrap_or(&t);
            serde_json::from_str(clean).ok()
        })
        .unwrap_or_else(|| json!({}))
}

pub fn write_config(v: &serde_json::Value) -> Result<(), String> {
    serde_json::to_string_pretty(v)
        .map_err(|e| e.to_string())
        .and_then(|s| std::fs::write(config_path(), s).map_err(|e| e.to_string()))
}

/// Initialize config.json if not present (no secrets stored in source).
pub fn ensure_config() {
    let p = config_path();
    if !p.exists() {
        let _ = std::fs::write(
            &p,
            serde_json::to_string_pretty(&json!({
                "api_key": "",
                "api_url": crate::llm::DEFAULT_API_URL,
                "model": crate::llm::DEFAULT_MODEL,
                "reasoning_effort": crate::llm::DEFAULT_REASONING_EFFORT,
                "approval_mode": "auto",
                "proxy_enabled": false,
                "proxy_api_key": "",
                "proxy_manual": ""
            }))
            .unwrap_or_else(|_| "{}".into()),
        );
    }
}
