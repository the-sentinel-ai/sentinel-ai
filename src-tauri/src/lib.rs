mod agent;
mod config;
mod findings;
mod llm;
mod localtools;
mod memory;
mod permissions;
mod proxy;
mod session;

use agent::AgentState;
use std::sync::Arc;

#[tauri::command]
async fn start_agent(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AgentState>>,
    target: Option<String>,
    session_id: Option<String>,
    directive: Option<String>,
    approval_mode: Option<String>,
) -> Result<String, String> {
    let mut running = state.running.lock().await;
    if *running {
        return Err("Agent is already running.".into());
    }
    let directive = directive.unwrap_or_default().trim().to_string();
    let explicit_target = target.unwrap_or_default().trim().to_string();
    if directive.is_empty() && explicit_target.is_empty() {
        return Err("Please enter a message or task.".into());
    }

    let api_key = llm::resolve_api_key();
    if api_key.is_empty() {
        return Err("API key is not configured. Open Settings to add your key.".into());
    }

    // Derive workspace/memory scope automatically from the user's message.
    let scope = if !explicit_target.is_empty() {
        explicit_target
    } else {
        session::extract_scope_from_prompt(&directive)
    };
    let title_source = if !directive.is_empty() { &directive } else { &scope };

    *running = true;
    *state.stop_requested.lock().await = false;
    drop(running);

    let approval_mode = approval_mode.unwrap_or_else(|| "auto".into());

    let canonical_id = match session::create_session(&scope, &directive, &approval_mode) {
        Ok(meta) => meta.id,
        Err(_) => session_id.unwrap_or_else(|| format!("sess_{}", chrono::Utc::now().timestamp_millis())),
    };
    let _ = session::set_title(&canonical_id, &session::auto_title(title_source), true);

    *state.session_id.lock().await = canonical_id.clone();
    *state.target.lock().await = scope.clone();
    *state.directive.lock().await = directive.clone();
    *state.approval_mode.lock().await = approval_mode.clone();
    *state.messages.lock().await = Vec::new();
    *state.total_tokens.lock().await = 0;
    *state.inbox.lock().await = Vec::new();
    if let Ok(mut q) = state.event_queue.lock() {
        q.clear();
    }

    memory::append_transcript(
        &canonical_id,
        &serde_json::json!({ "role": "user", "content": if !directive.is_empty() { directive } else { scope } }),
    );

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    *state.cancel_tx.lock().await = Some(cancel_tx);

    let client = llm::LlmClient::new(api_key);
    let st = Arc::clone(&*state);
    tauri::async_runtime::spawn(async move {
        agent::run_agent(app, st, client, cancel_rx).await;
    });
    Ok(canonical_id)
}

#[tauri::command]
async fn stop_agent(state: tauri::State<'_, Arc<AgentState>>) -> Result<(), String> {
    *state.stop_requested.lock().await = true;
    // Broadcast immediate cancellation to abort in-flight HTTP SSE streams,
    // retries, shell commands, and MCP tool calls so zero extra tokens are burned.
    if let Some(tx) = state.cancel_tx.lock().await.as_ref() {
        let _ = tx.send(true);
    }
    // If an approval is pending, reject it so the loop unblocks immediately.
    if let Some((_, _, _, tx)) = state.pending.lock().await.take() {
        let _ = tx.send(false);
    }
    Ok(())
}

/// Unified user chat command:
/// - If the agent is currently running → injects the message live into its inbox
///   between tool executions.
/// - If the agent is idle → appends the message to the active conversation history
///   and resumes the agent loop seamlessly.
#[tauri::command]
async fn send_user_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<AgentState>>,
    text: String,
    target: Option<String>,
    approval_mode: Option<String>,
) -> Result<String, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Message is empty.".into());
    }

    let is_running = *state.running.lock().await;
    if is_running {
        state.inbox.lock().await.push(text);
        return Ok("injected".into());
    }

    let api_key = llm::resolve_api_key();
    if api_key.is_empty() {
        return Err("API key is not configured. Open Settings to add your key.".into());
    }

    // Idle: continue existing conversation (or derive scope automatically).
    let active_target = {
        let cur = state.target.lock().await.clone();
        if !cur.is_empty() && cur != "general" {
            cur
        } else {
            let explicit = target.unwrap_or_default().trim().to_string();
            if !explicit.is_empty() {
                explicit
            } else {
                session::extract_scope_from_prompt(&text)
            }
        }
    };

    let mut running = state.running.lock().await;
    if *running {
        drop(running);
        state.inbox.lock().await.push(text);
        return Ok("injected".into());
    }
    *running = true;
    *state.stop_requested.lock().await = false;
    drop(running);

    if let Some(m) = approval_mode {
        if matches!(m.as_str(), "auto" | "mcp" | "all") {
            *state.approval_mode.lock().await = m;
        }
    }
    *state.target.lock().await = active_target.clone();
    *state.directive.lock().await = text.clone();

    let mut sid = state.session_id.lock().await.clone();
    if sid.is_empty() {
        let mode = state.approval_mode.lock().await.clone();
        sid = session::create_session(&active_target, &text, &mode)
            .map(|m| m.id)
            .unwrap_or_else(|_| format!("sess_{}", chrono::Utc::now().timestamp_millis()));
        let _ = session::set_title(&sid, &session::auto_title(&active_target), true);
        *state.session_id.lock().await = sid.clone();
    }

    // Append follow-up user message if conversation already exists.
    {
        let mut msgs = state.messages.lock().await;
        if !msgs.is_empty() {
            msgs.push(llm::ChatMessage::user(text.clone()));
        }
    }
    memory::append_transcript(&sid, &serde_json::json!({ "role": "user", "content": text }));
    agent::emit_state(&state, &app, &agent::AgentEvent::UserMessageReceived { text });

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    *state.cancel_tx.lock().await = Some(cancel_tx);

    let client = llm::LlmClient::new(api_key);
    let st = Arc::clone(&*state);
    tauri::async_runtime::spawn(async move {
        agent::run_agent(app, st, client, cancel_rx).await;
    });
    Ok(sid)
}

#[tauri::command]
async fn submit_approval(
    state: tauri::State<'_, Arc<AgentState>>,
    request_id: String,
    approved: bool,
) -> Result<(), String> {
    let mut guard = state.pending.lock().await;
    if let Some((id, _, _, tx)) = guard.take() {
        if id == request_id {
            let _ = tx.send(approved);
            return Ok(());
        }
        // Mismatch: put it back (shouldn't happen with single pending slot).
        *guard = Some((id, String::new(), String::new(), tx));
    }
    Err("Bekleyen onay bulunamadı.".into())
}

#[tauri::command]
async fn set_approval_mode(
    state: tauri::State<'_, Arc<AgentState>>,
    mode: String,
) -> Result<(), String> {
    if !matches!(mode.as_str(), "auto" | "active" | "mcp" | "all") {
        return Err("Invalid mode (auto|active|all).".into());
    }
    *state.approval_mode.lock().await = mode.clone();
    if let Some(mut cfg) = config::read_config().as_object().cloned() {
        cfg.insert("approval_mode".into(), serde_json::json!(mode));
        let _ = config::write_config(&serde_json::Value::Object(cfg));
    }
    Ok(())
}

#[tauri::command]
async fn list_sessions() -> Result<Vec<serde_json::Value>, String> {
    Ok(session::list_sessions())
}

/// Frontend polling fallback: drain queued AgentEvents beyond `cursor`.
#[tauri::command]
async fn poll_events(
    cursor: usize,
    state: tauri::State<'_, Arc<AgentState>>,
) -> Result<serde_json::Value, String> {
    let q = state.event_queue.lock().map_err(|e| e.to_string())?;
    let events: Vec<serde_json::Value> = q.iter().skip(cursor).cloned().collect();
    Ok(serde_json::json!({ "cursor": q.len(), "events": events }))
}

#[tauri::command]
async fn clear_events(state: tauri::State<'_, Arc<AgentState>>) -> Result<(), String> {
    if let Ok(mut q) = state.event_queue.lock() {
        q.clear();
    }
    *state.messages.lock().await = Vec::new();
    *state.session_id.lock().await = String::new();
    *state.target.lock().await = String::new();
    *state.directive.lock().await = String::new();
    *state.total_tokens.lock().await = 0;
    Ok(())
}

#[tauri::command]
async fn delete_session_cmd(session_id: String) -> Result<(), String> {
    session::delete_session(&session_id)
}

#[tauri::command]
async fn rename_session(session_id: String, title: String) -> Result<(), String> {
    session::set_title(&session_id, &title, false)
}

#[tauri::command]
async fn read_transcript(session_id: String) -> Result<String, String> {
    let p = memory::transcript_path(&session_id);
    std::fs::read_to_string(&p).map_err(|e| e.to_string())
}

/// Load a saved session into backend AgentState with 100% lossless context
/// (exact messages, atomic tool_calls/tool_results, and token count).
#[tauri::command]
async fn load_session(
    state: tauri::State<'_, Arc<AgentState>>,
    session_id: String,
) -> Result<serde_json::Value, String> {
    if *state.running.lock().await {
        return Err("Cannot switch sessions while the agent is running.".into());
    }
    let meta = session::get_session(&session_id)
        .ok_or_else(|| "Session not found.".to_string())?;
    let (rebuilt, total_tokens, scope) =
        agent::load_or_rebuild_context(&meta.id, &meta.target, &meta.directive);
    *state.session_id.lock().await = meta.id.clone();
    *state.target.lock().await = scope.clone();
    *state.directive.lock().await = meta.directive.clone();
    *state.approval_mode.lock().await = meta.approval_mode.clone();
    *state.messages.lock().await = rebuilt;
    *state.total_tokens.lock().await = total_tokens;
    *state.inbox.lock().await = Vec::new();
    if let Ok(mut q) = state.event_queue.lock() {
        q.clear();
    }
    Ok(serde_json::json!({
        "id": meta.id,
        "target": scope,
        "directive": meta.directive,
        "approval_mode": meta.approval_mode,
        "total_tokens": total_tokens,
    }))
}

/// Recursively list workspace files + target notes in one unified list for the sidebar Files view.
#[tauri::command]
async fn list_workspace_files(target: Option<String>) -> Result<Vec<serde_json::Value>, String> {
    let scope = target.unwrap_or_default();
    let scope = if scope.trim().is_empty() { "general" } else { scope.trim() };
    let mut out = Vec::new();

    fn walk(base: &std::path::Path, dir: &std::path::Path, depth: usize, out: &mut Vec<serde_json::Value>) {
        if depth > 3 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                walk(base, &path, depth + 1, out);
            } else if md.is_file() {
                let rel = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(serde_json::json!({
                    "path": rel,
                    "name": e.file_name().to_string_lossy(),
                    "bytes": md.len(),
                    "group": "workspace",
                }));
            }
        }
    }

    let ws_dir = config::target_workspace_dir(scope);
    walk(&ws_dir, &ws_dir, 0, &mut out);

    // Include target notes (saved via memory_write) under a clean "notes/" prefix.
    let mem_dir = config::target_memory_dir(scope);
    if let Ok(rd) = std::fs::read_dir(&mem_dir) {
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if let Ok(md) = e.metadata() {
                if md.is_file() {
                    let name = e.file_name().to_string_lossy().to_string();
                    out.push(serde_json::json!({
                        "path": format!("notes/{name}"),
                        "name": name,
                        "bytes": md.len(),
                        "group": "notes",
                    }));
                }
            }
        }
    }

    Ok(out)
}

/// Safely read a workspace file or a `notes/<file>` note for the in-app File Preview drawer.
#[tauri::command]
async fn read_workspace_file(target: Option<String>, path: String) -> Result<String, String> {
    let scope = target.unwrap_or_default();
    let scope = if scope.trim().is_empty() { "general" } else { scope.trim() };
    let clean = path.trim().replace('\\', "/");
    let clean = clean.trim_start_matches('/');
    if clean.is_empty() || clean.contains("..") {
        return Err("Invalid file path.".into());
    }

    let full = if let Some(note_name) = clean.strip_prefix("notes/") {
        config::target_memory_dir(scope).join(note_name)
    } else {
        config::target_workspace_dir(scope).join(clean)
    };

    let bytes = std::fs::read(&full).map_err(|e| format!("Cannot read file: {e}"))?;
    let limit = 250_000usize;
    if bytes.len() > limit {
        let head = String::from_utf8_lossy(&bytes[..limit]);
        Ok(format!("{head}\n\n… [Preview truncated at 250 KB — open in folder to view full file]"))
    } else {
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[tauri::command]
async fn list_findings(session_id: String) -> Result<Vec<serde_json::Value>, String> {
    Ok(findings::load_findings(&session_id)
        .iter()
        .map(findings::finding_to_value)
        .collect())
}

#[tauri::command]
async fn export_findings_report(session_id: String) -> Result<String, String> {
    let meta = session::get_session(&session_id);
    let title = meta.as_ref().map(|m| m.title.as_str()).unwrap_or("Security Assessment");
    let scope = meta.as_ref().map(|m| m.target.as_str()).unwrap_or("general");
    let items = findings::load_findings(&session_id);
    Ok(findings::render_markdown_report(title, scope, &items))
}

/// Return current settings + live runtime status.
#[tauri::command]
async fn get_settings() -> Result<serde_json::Value, String> {
    let cfg = config::read_config();
    let api_key = llm::resolve_api_key();
    let proxy_stats = crate::proxy::stats().await;
    Ok(serde_json::json!({
        "has_api_key": !api_key.is_empty(),
        "api_key": cfg.get("api_key").and_then(|v| v.as_str()).unwrap_or(""),
        "api_url": llm::resolve_api_url(),
        "model": llm::resolve_model(),
        "reasoning_effort": llm::resolve_reasoning_effort(),
        "approval_mode": cfg.get("approval_mode").and_then(|v| v.as_str()).unwrap_or("auto"),
        "proxy_enabled": cfg.get("proxy_enabled").and_then(|v| v.as_bool()).unwrap_or(false),
        "proxy_api_key": cfg.get("proxy_api_key").and_then(|v| v.as_str()).unwrap_or(""),
        "proxy_manual": cfg.get("proxy_manual").and_then(|v| v.as_str()).unwrap_or(""),
        "proxy_active": proxy_stats["proxy_active"],
        "proxy_count": proxy_stats["proxy_count"],
        "breaker_open": proxy_stats["breaker_open"],
    }))
}

#[tauri::command]
async fn save_settings(
    state: tauri::State<'_, Arc<AgentState>>,
    settings: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let mut cfg = config::read_config()
        .as_object()
        .cloned()
        .unwrap_or_default();

    for key in ["api_key", "api_url", "model", "reasoning_effort", "approval_mode", "proxy_api_key", "proxy_manual"] {
        if let Some(val) = settings.get(key).and_then(|v| v.as_str()) {
            cfg.insert(key.into(), serde_json::json!(val.trim()));
        }
    }
    if let Some(b) = settings.get("proxy_enabled").and_then(|v| v.as_bool()) {
        cfg.insert("proxy_enabled".into(), serde_json::json!(b));
    }
    if let Some(m) = cfg.get("approval_mode").and_then(|v| v.as_str()) {
        if matches!(m, "auto" | "active" | "mcp" | "all") {
            *state.approval_mode.lock().await = m.to_string();
        }
    }

    config::write_config(&serde_json::Value::Object(cfg))?;
    crate::proxy::manager().init().await;
    get_settings().await
}

/// Open the target's isolated workspace folder (%APPDATA%\sentinel-ai\targets\<t>\workspace) in Explorer.
#[tauri::command]
async fn open_target_dir(target: Option<String>) -> Result<(), String> {
    let raw = target.unwrap_or_default();
    let t = raw.trim().replace("https://", "").replace("http://", "");
    let t = t.trim_end_matches('/').to_string();
    let scope = if t.is_empty() { "general".to_string() } else { t };
    let dir = config::target_workspace_dir(&scope);
    let _ = std::fs::create_dir_all(&dir);
    open_in_explorer(dir.to_string_lossy().to_string()).await
}

async fn open_in_explorer(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&path)
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    config::ensure_config();
    let agent_state = Arc::new(AgentState::new());
    tauri::async_runtime::spawn(async {
        crate::proxy::manager().init().await;
    });
    tauri::Builder::default()
        .manage(agent_state)
        .invoke_handler(tauri::generate_handler![
            start_agent,
            stop_agent,
            send_user_message,
            submit_approval,
            set_approval_mode,
            list_workspace_files,
            read_workspace_file,
            list_findings,
            export_findings_report,
            list_sessions,
            load_session,
            get_settings,
            save_settings,
            poll_events,
            clear_events,
            delete_session_cmd,
            rename_session,
            read_transcript,
            open_target_dir
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
