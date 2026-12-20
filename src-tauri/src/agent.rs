use crate::memory;
use crate::llm::{
    assemble_content, assemble_reasoning, assemble_tool_calls, ChatMessage, LlmClient,
    Request, StreamDelta, ToolDef, ToolFunctionDef,
};
use crate::permissions;
use crate::session;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;
use tauri::Emitter;

/// Agent loop: orchestrates model ↔ tools ↔ memory. Fully autonomous —
/// the model decides every action; we only enforce architecture & safety rails.
///
/// Key engineering properties:
/// - immutable system prefix / volatile suffix (prompt-cache friendly)
/// - atomic tool turns: assistant tool_calls + their tool results are never split
/// - run directive from the user steers behavior cleanly
/// - tool results with budgeted truncation + artifact offload to workspace
/// - two-pass compaction: deterministic extraction (no LLM) + model summary
/// - injected user chat handled between tool executions (live steering)

pub const MAX_STEPS: usize = 300;
pub const COMPACT_THRESHOLD_TOKENS: u64 = 200_000;
/// Tool result budget delivered to the model (chars). Larger outputs are
/// offloaded to the target workspace and referenced by file.
pub const TOOL_RESULT_BUDGET: usize = 24_000;
/// Budget for tool results in the *message history* (model sees trimmed version).
pub const HISTORY_TRIM: usize = 12_000;

#[derive(Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentEvent {
    Step { step: usize },
    StreamReset,
    ReasoningDelta { text: String },
    ReasoningDone { text: String, duration_ms: u64 },
    TextDelta { text: String },
    Thinking { text: String },
    ToolCall { call_id: String, name: String, args: String, aggressive: bool },
    ToolResult { call_id: String, name: String, result: String, ok: bool, duration_ms: u64 },
    FindingAdded { finding: Value },
    ApprovalRequest { request_id: String, name: String, args: String },
    UserMessageReceived { text: String },
    Error { message: String },
    Status { message: String },
    Done { reason: String },
    Compaction { message: String },
    Usage { total_tokens: u64 },
}

pub struct AgentState {
    pub running: Mutex<bool>,
    pub stop_requested: Mutex<bool>,
    /// Active cancellation broadcaster for the current run — immediately aborts
    /// in-flight LLM SSE streams, retries, and tool calls.
    pub cancel_tx: Mutex<Option<tokio::sync::watch::Sender<bool>>>,
    pub session_id: Mutex<String>,
    pub messages: Mutex<Vec<ChatMessage>>,
    pub total_tokens: Mutex<u64>,
    pub target: Mutex<String>,
    pub directive: Mutex<String>,
    pub approval_mode: Mutex<String>,
    /// pending approval: (request_id, name, args, tx) — resolved by submit_approval
    pub pending: Mutex<Option<(String, String, String, tokio::sync::oneshot::Sender<bool>)>>,
    /// user chat injection channel (live steering)
    pub inbox: Mutex<Vec<String>>,
    /// Fallback event queue for frontend polling
    pub event_queue: std::sync::Mutex<Vec<Value>>,
    /// Monotonic event sequence id for frontend deduplication across listen + poll
    pub event_seq: std::sync::atomic::AtomicU64,
}

impl AgentState {
    pub fn new() -> Self {
        Self {
            running: Mutex::new(false),
            stop_requested: Mutex::new(false),
            cancel_tx: Mutex::new(None),
            session_id: Mutex::new(String::new()),
            messages: Mutex::new(Vec::new()),
            total_tokens: Mutex::new(0),
            target: Mutex::new(String::new()),
            directive: Mutex::new(String::new()),
            approval_mode: Mutex::new("auto".into()),
            pending: Mutex::new(None),
            inbox: Mutex::new(Vec::new()),
            event_queue: std::sync::Mutex::new(Vec::new()),
            event_seq: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub async fn is_stopped(&self) -> bool {
        *self.stop_requested.lock().await
    }
}

// ─────────────────────────────── system prompt ───────────────────────────────

/// Immutable prefix: identity, memory protocol, approach. Cached by the
/// provider across turns — nothing volatile appears before the suffix.
fn system_prefix() -> String {
    r#"You are Sentinel, an autonomous cybersecurity, reverse-engineering, and reconnaissance agent. Whatever task the user gives you in chat (web security, API auditing, network/port analysis, binary/APK reverse engineering, code review, OSINT, or general security questions), you execute it systematically, accurately, and concisely.

CORE DISCIPLINE:
- Be fully autonomous: plan, run independent discovery tools in parallel in a single turn when possible, evaluate results, read errors carefully, and adapt.
- Never hallucinate vulnerabilities or tool outputs. Only report findings backed by concrete evidence you actually observed.
- If a tool returns an error, read the exact reason and fix your call — never repeat the same failing command blindly.
- Answer direct questions directly without unnecessary tool calls. Respond in the same language the user writes in (default English).

NATIVE TOOLS:
- `http_request`: Full HTTP(S) client (GET/POST/PUT/DELETE/etc., custom headers/body) with automatic HTML security header & form/script extraction.
- `dir_probe`: Fast concurrent path/file discovery with automatic soft-404 calibration.
- `js_analyze`: Extract API routes, URLs, sourcemaps, and potential secrets from JS/HTML URLs or workspace files.
- `dns_lookup` / `port_scan`: Native DNS records and TCP port/banner scanning.
- `run_command`: Host shell execution inside workspace (follow HOST OS syntax in `<environment>`).
- `web_search`: DuckDuckGo OSINT / CVE search.
- `save_file`, `read_file`, `list_files`: Workspace artifact management.
- `inspect_binary`: Pure-Rust static binary/APK/ELF/PE/Mach-O/DEX/SQLite inspector (format, strings, URLs, IPs, routes, archive entries).
- `report_finding`: Record verified vulnerabilities with severity, endpoint, raw evidence, PoC, and remediation (appears live in the user's Findings panel).
- `memory_*`, `transcript_*`, `compact_now`: Persistent notes and context management."#
        .to_string()
}

/// Volatile suffix: scope, OS/CLI inventory, workspace, directive.
fn system_suffix(target: &str, workspace: &str, directive: &str) -> String {
    let scope_line = if target.is_empty() || target == "general" {
        "SCOPE: Dynamic based on user messages".to_string()
    } else {
        format!("DETECTED SCOPE: {target}")
    };
    let env_info = crate::localtools::environment_summary();
    format!(
        r#"
<environment>
{scope_line}
{env_info}
WORKSPACE DIRECTORY (save all generated files here): {workspace}

<RUN_DIRECTIVE>
Current user request: {directive}
Follow the user's intent closely. Ask before performing destructive or irreversible actions beyond the user's request.
</RUN_DIRECTIVE>
</environment>"#
    )
}

// ─────────────────────────────── tool surface ───────────────────────────────

fn td(name: &str, desc: &str, params: Value) -> ToolDef {
    ToolDef {
        kind: "function".into(),
        function: ToolFunctionDef {
            name: name.into(),
            description: desc.into(),
            parameters: Some(params),
        },
    }
}

/// Eager local tools — always present.
fn local_tools() -> Vec<ToolDef> {
    vec![
        td("memory_write", "Append content to persistent memory. Prefix 'global/' for cross-target knowledge, plain name (or 'target/') for this target's findings.", json!({
            "type":"object","properties":{
                "file":{"type":"string","description":"e.g. 'vulns.md' or 'global/techniques.md'"},
                "content":{"type":"string"}
            },"required":["file","content"]})),
        td("memory_overwrite", "Overwrite a memory file completely.", json!({
            "type":"object","properties":{"file":{"type":"string"},"content":{"type":"string"}},"required":["file","content"]})),
        td("memory_list", "List memory files with sizes and scopes.", json!({"type":"object","properties":{}})),
        td("memory_search", "Regex search across target + global memory. Returns scope/file:line: text.", json!({
            "type":"object","properties":{"pattern":{"type":"string"},"max_results":{"type":"integer","default":30}},"required":["pattern"]})),
        td("memory_read", "Read bytes (or all) of a memory file.", json!({
            "type":"object","properties":{"file":{"type":"string"},"offset":{"type":"integer"},"length":{"type":"integer"}},"required":["file"]})),
        td("transcript_stats", "Number of records in this session transcript.", json!({"type":"object","properties":{}})),
        td("transcript_read", "Read a line range from the full session transcript (verbatim tool outputs included).", json!({
            "type":"object","properties":{"start_line":{"type":"integer","default":1},"count":{"type":"integer","default":50}},"required":[]})),
        td("transcript_search", "Regex search over the full session transcript (raw tool outputs included). Returns lineNo: line.", json!({
            "type":"object","properties":{"pattern":{"type":"string"},"max_results":{"type":"integer","default":20}},"required":["pattern"]})),
        td("compact_now", "Compaction: summarize older messages to disk and trim context when heavy.", json!({
            "type":"object","properties":{"instructions":{"type":"string"}},"required":["instructions"]})),
        td("report_finding", "Record a verified security finding in the session Findings board. Requires concrete raw evidence (HTTP response or command output) — never report unverified guesses.", json!({
            "type":"object",
            "properties":{
                "title":{"type":"string","description":"Short vulnerability title"},
                "severity":{"type":"string","enum":["critical","high","medium","low","info"]},
                "status":{"type":"string","enum":["verified","suspected"],"default":"verified"},
                "endpoint":{"type":"string","description":"Affected URL, host:port, or file path"},
                "evidence":{"type":"string","description":"Concrete raw proof observed (HTTP status/headers/body snippet or command output)"},
                "poc":{"type":"string","description":"Reproducible curl command or step-by-step PoC"},
                "remediation":{"type":"string","description":"Concrete fix recommendation"}
            },
            "required":["title","severity","evidence"]
        })),
    ]
}

/// Volatile-suffix update: the user's latest live message becomes the current
/// run directive — rewritten into the system suffix so the model always acts
/// on the freshest instruction, never a stale one.
async fn refresh_directive(state: &AgentState) {
    let target = {
        let t = state.target.lock().await.clone();
        if t.is_empty() { "general".to_string() } else { t }
    };
    let directive = state.directive.lock().await.clone();
    let workspace = crate::config::target_workspace_dir(&target).display().to_string();
    let mut msgs = state.messages.lock().await;
    if let Some(first) = msgs.first_mut() {
        if first.role == "system" {
            if let Some(Value::String(prefix)) = first.content.as_ref() {
                let prefix = prefix.split("\n<environment>").next().unwrap_or(prefix).to_string();
                first.content = Some(Value::String(format!("{prefix}\n{}", system_suffix(&target, &workspace, &directive))));
            }
        }
    }
}

/// Build the full native tool list (no external MCP indirection).
fn build_tools() -> Vec<ToolDef> {
    let mut v = crate::localtools::tool_defs();
    v.extend(local_tools());
    v
}

// ─────────────────────────────── the loop ───────────────────────────────

pub async fn run_agent(
    app: tauri::AppHandle,
    state: Arc<AgentState>,
    client: LlmClient,
    cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let session_id = state.session_id.lock().await.clone();
    let target = state.target.lock().await.clone();

    if *cancel_rx.borrow() || state.is_stopped().await {
        emit_state(&state, &app, &AgentEvent::Done { reason: "user_stopped".into() });
        *state.running.lock().await = false;
        return;
    }

    // System prompt + initial user prompt (built once per session).
    let scope = if target.is_empty() { "general".to_string() } else { target.clone() };
    let workspace = crate::config::target_workspace_dir(&scope).display().to_string();
    let directive = state.directive.lock().await.clone();
    {
        let mut msgs = state.messages.lock().await;
        if msgs.is_empty() {
            msgs.push(ChatMessage::system(format!(
                "{}\n{}",
                system_prefix(),
                system_suffix(&scope, &workspace, &directive)
            )));
            let initial_user = if !directive.trim().is_empty() {
                directive.clone()
            } else if !target.trim().is_empty() && target != "general" {
                format!("Target: {target}\nStart reconnaissance and security analysis.")
            } else {
                "Hello, are you ready?".to_string()
            };
            msgs.push(ChatMessage::user(initial_user));
        }
    }
    persist_context(&state).await;

    let mut step: usize = 0;
    let mut last_fail_sig: Option<String> = None;
    let mut consecutive_same_fail: usize = 0;

    loop {
        if *cancel_rx.borrow() || state.is_stopped().await {
            emit_state(&state, &app, &AgentEvent::Done { reason: "user_stopped".into() });
            break;
        }
        step += 1;
        if step > MAX_STEPS {
            emit_state(&state, &app, &AgentEvent::Done { reason: "max_steps".into() });
            break;
        }

        // Compaction check.
        maybe_compact(&app, &state, &client, cancel_rx.clone()).await;
        trim_history(&state).await;
        if *cancel_rx.borrow() || state.is_stopped().await {
            emit_state(&state, &app, &AgentEvent::Done { reason: "user_stopped".into() });
            break;
        }

        emit_state(&state, &app, &AgentEvent::Step { step });

        let tools = build_tools();
        let req = Request {
            tools,
            messages: state.messages.lock().await.clone(),
        };

        // Model turn with LIVE streaming deltas (content + reasoning) and immediate cancellation.
        let turn_start = std::time::Instant::now();
        let deltas = match call_with_retry(&app, &state, &client, &req, 5, cancel_rx.clone()).await {
            Ok(d) => d,
            Err(crate::llm::ApiError::Cancelled(partial)) => {
                // Save any partial reasoning/content already streamed to screen so
                // nothing ever disappears when switching sessions or restarting!
                let partial_raw = assemble_content(&partial);
                let mut partial_reasoning = assemble_reasoning(&partial);
                let (inline_think, partial_content) = split_think_tags(&partial_raw);
                if partial_reasoning.is_empty() && !inline_think.is_empty() {
                    partial_reasoning = inline_think;
                }
                if !partial_content.is_empty() || !partial_reasoning.is_empty() {
                    let elapsed = turn_start.elapsed().as_millis() as u64;
                    if !partial_content.is_empty() {
                        state.messages.lock().await.push(ChatMessage::assistant(
                            Some(partial_content.clone()),
                            None,
                        ));
                    }
                    memory::append_transcript(&session_id, &json!({
                        "step": step,
                        "role": "assistant",
                        "reasoning": if partial_reasoning.is_empty() { Value::Null } else { Value::String(partial_reasoning) },
                        "reasoning_duration_ms": elapsed,
                        "content": partial_content,
                        "interrupted": true,
                    }));
                    persist_context(&state).await;
                }
                emit_state(&state, &app, &AgentEvent::Done { reason: "user_stopped".into() });
                break;
            }
            Err(e) => {
                emit_state(&state, &app, &AgentEvent::Error { message: format!("API error: {e}") });
                emit_state(&state, &app, &AgentEvent::Done { reason: "api_error".into() });
                break;
            }
        };
        let turn_elapsed_ms = turn_start.elapsed().as_millis() as u64;

        for d in &deltas {
            if let StreamDelta::Usage { total_tokens, .. } = d {
                *state.total_tokens.lock().await = *total_tokens;
                emit_state(&state, &app, &AgentEvent::Usage { total_tokens: *total_tokens });
            }
        }

        let raw_content = assemble_content(&deltas);
        let mut reasoning = assemble_reasoning(&deltas);
        // Also support models that emit <think>...</think> inline inside content.
        let (inline_think, content) = split_think_tags(&raw_content);
        if reasoning.is_empty() && !inline_think.is_empty() {
            reasoning = inline_think;
        }
        let tool_calls = assemble_tool_calls(&deltas);

        if !reasoning.is_empty() {
            emit_state(
                &state,
                &app,
                &AgentEvent::ReasoningDone {
                    text: reasoning.clone(),
                    duration_ms: turn_elapsed_ms,
                },
            );
        }

        // Record assistant turn.
        let assistant_msg = ChatMessage::assistant(
            if content.is_empty() { None } else { Some(content.clone()) },
            if tool_calls.is_empty() { None } else { Some(tool_calls.clone()) },
        );
        state.messages.lock().await.push(assistant_msg.clone());
        memory::append_transcript(&session_id, &json!({
            "step": step,
            "role": "assistant",
            "reasoning": if reasoning.is_empty() { Value::Null } else { Value::String(reasoning) },
            "reasoning_duration_ms": turn_elapsed_ms,
            "content": content,
            "tool_calls": tool_calls,
        }));
        if !content.is_empty() {
            emit_state(&state, &app, &AgentEvent::Thinking { text: content });
        }
        if tool_calls.is_empty() {
            persist_context(&state).await;
        }

        // Recovery: output token limit hit (finish_reason == "length").
        let finish = deltas.iter().find_map(|d| match d {
            StreamDelta::FinishReason(f) => Some(f.clone()),
            _ => None,
        }).unwrap_or_default();

        if finish == "length" {
            emit_state(&state, &app, &AgentEvent::Status {
                message: "Output token limit reached — continuing seamlessly.".into(),
            });
            if tool_calls.is_empty() {
                let nudge = "[SYSTEM: Your previous response was cut off at the output token limit. Continue seamlessly from where you stopped without apologizing or repeating.]".to_string();
                state.messages.lock().await.push(ChatMessage::user(nudge.clone()));
                memory::append_transcript(&session_id, &json!({"role": "user", "content": nudge}));
                persist_context(&state).await;
                continue;
            }
            for tc in &tool_calls {
                push_tool_result(&state, &session_id, &tc.id, &tc.function.name,
                    r#"{"ok":false,"output":"tool call truncated at output token limit; reissue the complete call"}"#.into(), false, 0).await;
            }
            persist_context(&state).await;
            continue;
        }

        // No tool calls → check inbox for injected user chat; else session turn over.
        if tool_calls.is_empty() {
            if !drain_inbox(&app, &state, true).await {
                persist_context(&state).await;
                emit_state(&state, &app, &AgentEvent::Done { reason: "model_finished".into() });
                break;
            }
            persist_context(&state).await;
            continue;
        }

        // Execute tool calls — parallel when in autonomous mode & multiple calls,
        // while preserving exact atomic ordering in state.messages.
        let mode = state.approval_mode.lock().await.clone();
        let can_parallel = mode == "auto" && tool_calls.len() > 1;

        if can_parallel {
            let mut futs = Vec::new();
            for tc in &tool_calls {
                let call_id = tc.id.clone();
                let name = tc.function.name.clone();
                let args_raw = tc.function.arguments.clone();
                let args = permissions::parse_args(&args_raw);
                let aggressive = permissions::is_aggressive(&name);

                emit_state(&state, &app, &AgentEvent::ToolCall {
                    call_id: call_id.clone(),
                    name: name.clone(),
                    args: args_raw.clone(),
                    aggressive,
                });
                memory::append_transcript(&session_id, &json!({
                    "step": step, "role": "tool_request", "call_id": call_id, "name": name, "args": args,
                }));

                let app_c = app.clone();
                let st_c = Arc::clone(&state);
                let mut c_rx = cancel_rx.clone();
                futs.push(async move {
                    let t0 = std::time::Instant::now();
                    let (result, ok) = tokio::select! {
                        biased;
                        _ = crate::llm::wait_cancelled(&mut c_rx) => ("Stopped by user.".to_string(), false),
                        r = execute_tool(&app_c, &st_c, &name, &args) => r,
                    };
                    (call_id, name, args_raw, result, ok, t0.elapsed().as_millis() as u64)
                });
            }

            let outcomes = futures_util::future::join_all(futs).await;
            for (call_id, name, args_raw, mut result, ok, duration_ms) in outcomes {
                if !ok {
                    let sig = format!("{name}:{args_raw}");
                    if last_fail_sig.as_deref() == Some(&sig) {
                        consecutive_same_fail += 1;
                        if consecutive_same_fail >= 2 {
                            result.push_str("\n[SYSTEM LOOP GUARD: This exact tool call failed multiple times. Switch strategy or use a different tool.]");
                        }
                    } else {
                        last_fail_sig = Some(sig);
                        consecutive_same_fail = 1;
                    }
                } else {
                    last_fail_sig = None;
                    consecutive_same_fail = 0;
                }

                let (to_model, offloaded) = fit_result(&result, TOOL_RESULT_BUDGET, &session_id, &name);
                push_tool_result(&state, &session_id, &call_id, &name, to_model, ok, duration_ms).await;
                emit_state(&state, &app, &AgentEvent::ToolResult {
                    call_id,
                    name: name.clone(),
                    result: truncate_ui(&result, 6_000),
                    ok,
                    duration_ms,
                });
                if offloaded {
                    emit_state(&state, &app, &AgentEvent::Status {
                        message: format!("Large output from {name} saved to workspace."),
                    });
                }
            }
            if !*cancel_rx.borrow() && !state.is_stopped().await {
                drain_inbox(&app, &state, false).await;
            }
        } else {
            for tc in tool_calls {
                if *cancel_rx.borrow() || state.is_stopped().await {
                    let cancel = ChatMessage::tool_result(&tc.id, r#"{"ok":false,"output":"cancelled by user"}"#);
                    state.messages.lock().await.push(cancel);
                    memory::append_transcript(&session_id, &json!({"role":"tool_result","name":tc.function.name,"ok":false,"result":"cancelled"}));
                    continue;
                }

                let call_id = tc.id.clone();
                let name = tc.function.name.clone();
                let args_raw = tc.function.arguments.clone();
                let args = permissions::parse_args(&args_raw);
                let aggressive = permissions::is_aggressive(&name);

                // Approval gate.
                if permissions::needs_approval(&mode, &name) {
                    match request_approval(&app, &state, &name, &args_raw, cancel_rx.clone()).await {
                        Ok(true) => {}
                        Ok(false) => {
                            push_tool_result(&state, &session_id, &call_id, &name,
                                r#"{"ok":false,"output":"user rejected this action"}"#.into(), false, 0).await;
                            continue;
                        }
                        Err(e) => {
                            push_tool_result(&state, &session_id, &call_id, &name,
                                format!(r#"{{"ok":false,"output":"approval system error: {e}"}}"#), false, 0).await;
                            continue;
                        }
                    }
                }

                emit_state(&state, &app, &AgentEvent::ToolCall {
                    call_id: call_id.clone(),
                    name: name.clone(),
                    args: args_raw.clone(),
                    aggressive,
                });
                memory::append_transcript(&session_id, &json!({
                    "step": step, "role": "tool_request", "call_id": call_id, "name": name, "args": args,
                }));

                let t0 = std::time::Instant::now();
                let (mut result, ok) = {
                    let mut c_rx = cancel_rx.clone();
                    tokio::select! {
                        biased;
                        _ = crate::llm::wait_cancelled(&mut c_rx) => {
                            ("Stopped by user.".to_string(), false)
                        }
                        r = execute_tool(&app, &state, &name, &args) => r,
                    }
                };
                let duration_ms = t0.elapsed().as_millis() as u64;

                if !ok {
                    let sig = format!("{name}:{args_raw}");
                    if last_fail_sig.as_deref() == Some(&sig) {
                        consecutive_same_fail += 1;
                        if consecutive_same_fail >= 2 {
                            result.push_str("\n[SYSTEM LOOP GUARD: This exact tool call failed multiple times. Switch strategy or use a different tool.]");
                        }
                    } else {
                        last_fail_sig = Some(sig);
                        consecutive_same_fail = 1;
                    }
                } else {
                    last_fail_sig = None;
                    consecutive_same_fail = 0;
                }

                let (to_model, offloaded) = fit_result(&result, TOOL_RESULT_BUDGET, &session_id, &name);
                push_tool_result(&state, &session_id, &call_id, &name, to_model, ok, duration_ms).await;

                emit_state(&state, &app, &AgentEvent::ToolResult {
                    call_id: call_id.clone(),
                    name: name.clone(),
                    result: truncate_ui(&result, 6_000),
                    ok,
                    duration_ms,
                });
                if offloaded {
                    emit_state(&state, &app, &AgentEvent::Status {
                        message: format!("Large output from {name} saved to workspace."),
                    });
                }

                if *cancel_rx.borrow() || state.is_stopped().await {
                    continue;
                }

                drain_inbox(&app, &state, false).await;
            }
        }
        // Persist full atomic turn (assistant tool_calls + all tool_results) to disk.
        persist_context(&state).await;
    }
    persist_context(&state).await;
    *state.running.lock().await = false;
    *state.cancel_tx.lock().await = None;
}

async fn push_tool_result(
    state: &AgentState,
    session_id: &str,
    call_id: &str,
    name: &str,
    result: String,
    ok: bool,
    duration_ms: u64,
) {
    let msg = ChatMessage::tool_result(
        call_id,
        format!("{{\"ok\":{},\"tool\":\"{name}\",\"output\":{}}}", ok, serde_json::to_string(&result).unwrap_or_else(|_| "\"\"".into())),
    );
    state.messages.lock().await.push(msg);
    memory::append_transcript(session_id, &json!({
        "role": "tool_result",
        "call_id": call_id,
        "name": name,
        "ok": ok,
        "duration_ms": duration_ms,
        "result": result,
    }));
}

/// History hygiene: older oversized tool results are trimmed to HISTORY_TRIM
/// so ancient tool dumps don't dominate context; latest turn stays full.
async fn trim_history(state: &AgentState) {
    let mut msgs = state.messages.lock().await;
    let total = msgs.len();
    let mut kept = 0usize;
    for i in (0..total).rev() {
        if msgs[i].role == "tool" {
            kept += 1;
            if kept <= 6 { continue; } // keep the 6 most recent tool results verbatim
            if let Some(Value::String(s)) = msgs[i].content.as_mut() {
                if s.len() > HISTORY_TRIM {
                    let head: String = s.chars().take(HISTORY_TRIM).collect();
                    *s = format!("{head}\n…[TRIMMED in history — full on disk, use transcript_search]");
                }
            }
        }
    }
}

async fn drain_inbox(app: &tauri::AppHandle, state: &Arc<AgentState>, _is_turn_end: bool) -> bool {
    let mut inbox = state.inbox.lock().await;
    if inbox.is_empty() {
        return false;
    }
    let msgs: Vec<String> = inbox.drain(..).collect();
    drop(inbox);
    for text in msgs {
        emit_state(state, app, &AgentEvent::UserMessageReceived { text: text.clone() });
        state.messages.lock().await.push(ChatMessage::user(text.clone()));
        memory::append_transcript(&state.session_id.lock().await.clone(), &json!({"role": "user", "content": text}));
        // The freshest user message always wins: it becomes the run directive.
        *state.directive.lock().await = text;
        refresh_directive(state).await;
    }
    true
}

// ─────────────────────────────── tool execution ───────────────────────────────

async fn execute_tool(app: &tauri::AppHandle, state: &Arc<AgentState>, name: &str, args: &Value) -> (String, bool) {
    let session_id = state.session_id.lock().await.clone();
    let target = state.target.lock().await.clone();

    let res: Result<String, String> = match name {
        "memory_write" => memory::memory_write_scoped(
            &target,
            args.get("file").and_then(|v| v.as_str()).unwrap_or("notes.md"),
            args.get("content").and_then(|v| v.as_str()).unwrap_or(""),
        ),
        "memory_overwrite" => memory::memory_overwrite_scoped(
            &target,
            args.get("file").and_then(|v| v.as_str()).unwrap_or("notes.md"),
            args.get("content").and_then(|v| v.as_str()).unwrap_or(""),
        ),
        "memory_list" => Ok(serde_json::to_string_pretty(&memory::memory_list_scoped(&target)).unwrap_or_default()),
        "memory_search" => {
            let pattern = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
            let max = args.get("max_results").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
            match memory::memory_search_scoped(&target, pattern, max) {
                Ok(v) if v.is_empty() => Ok("(no matches)".into()),
                Ok(v) => Ok(v.join("\n")),
                Err(e) => Err(e),
            }
        }
        "memory_read" => memory::memory_read_scoped(
            &target,
            args.get("file").and_then(|v| v.as_str()).unwrap_or(""),
            args.get("offset").and_then(|v| v.as_u64()),
            args.get("length").and_then(|v| v.as_u64()),
        ),
        "transcript_stats" => Ok(format!(r#"{{"records":{}}}"#, memory::transcript_line_count(&session_id))),
        "transcript_read" => memory::transcript_read(
            &session_id,
            args.get("start_line").and_then(|v| v.as_u64()).unwrap_or(1),
            args.get("count").and_then(|v| v.as_u64()).unwrap_or(50),
        ),
        "transcript_search" => {
            let pattern = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
            let max = args.get("max_results").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            match memory::transcript_search(&session_id, pattern, max) {
                Ok(v) if v.is_empty() => Ok("(no matches)".into()),
                Ok(v) => Ok(v.join("\n")),
                Err(e) => Err(e),
            }
        }
        "compact_now" => Ok("compaction_requested".into()),
        "report_finding" => match crate::findings::record_finding(&session_id, args) {
            Ok(f) => {
                let val = crate::findings::finding_to_value(&f);
                emit_state(state, app, &AgentEvent::FindingAdded { finding: val.clone() });
                Ok(format!("Finding recorded: [{}] {} ({})", f.severity.to_uppercase(), f.title, f.id))
            }
            Err(e) => Err(e),
        },
        "run_command" => {
            let ws = crate::config::target_workspace_dir(&target);
            let res = crate::localtools::run_command(args, &ws).await;
            crate::proxy::post_run_command_feedback(&res).await;
            res
        }
        "http_request" | "fetch_webpage" => {
            let ws = crate::config::target_workspace_dir(&target);
            let res = crate::localtools::http_request(args, &ws).await;
            crate::proxy::post_fetch_feedback(&res).await;
            res
        }
        "dir_probe" => crate::localtools::dir_probe(args).await,
        "js_analyze" => {
            let ws = crate::config::target_workspace_dir(&target);
            crate::localtools::js_analyze(args, &ws).await
        }
        "dns_lookup" => crate::localtools::dns_lookup(args).await,
        "port_scan" => crate::localtools::port_scan(args).await,
        "web_search" => crate::localtools::web_search(args).await,
        "save_file" => {
            let ws = crate::config::target_workspace_dir(&target);
            crate::localtools::save_file(args, &ws)
        }
        "read_file" => {
            let ws = crate::config::target_workspace_dir(&target);
            crate::localtools::read_file(args, &ws)
        }
        "list_files" => {
            let ws = crate::config::target_workspace_dir(&target);
            crate::localtools::list_files(args, &ws)
        }
        "inspect_binary" => {
            let ws = crate::config::target_workspace_dir(&target);
            crate::localtools::inspect_binary(args, &ws)
        }
        other => Err(format!(
            "Unknown tool '{other}'. Available tools: http_request, dir_probe, js_analyze, dns_lookup, port_scan, inspect_binary, run_command, web_search, save_file, read_file, list_files, report_finding, memory_write, memory_read, memory_list, memory_search, transcript_search, compact_now."
        )),
    };

    match res {
        Ok(s) => (s, true),
        Err(e) => (format!("ERROR: {e}"), false),
    }
}

// ─────────────────────────────── approval flow ───────────────────────────────

async fn request_approval(
    app: &tauri::AppHandle,
    state: &Arc<AgentState>,
    name: &str,
    args_raw: &str,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<bool, String> {
    let request_id = format!("apr_{}", uuid_like());
    let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
    *state.pending.lock().await = Some((request_id.clone(), name.to_string(), args_raw.to_string(), tx));
    emit_state(state, app, &AgentEvent::ApprovalRequest {
        request_id: request_id.clone(),
        name: name.to_string(),
        args: args_raw.to_string(),
    });
    // Wait for the user (or cancel, or a 5-minute watchdog that auto-rejects).
    tokio::select! {
        biased;
        _ = crate::llm::wait_cancelled(&mut cancel_rx) => {
            *state.pending.lock().await = None;
            Ok(false)
        }
        res = tokio::time::timeout(std::time::Duration::from_secs(300), rx) => {
            match res {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(_)) => Err("approval channel closed".into()),
                Err(_) => {
                    *state.pending.lock().await = None;
                    Ok(false)
                }
            }
        }
    }
}

// ─────────────────────────────── compaction v2 ───────────────────────────────

/// Two-pass compaction:
/// Pass 1 (deterministic, no LLM): extract user asks, tools used, errors, files saved.
/// Pass 2 (model): summarize with the structured extraction as grounding.
async fn maybe_compact(
    app: &tauri::AppHandle,
    state: &Arc<AgentState>,
    client: &LlmClient,
    cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let total = *state.total_tokens.lock().await;
    let explicit = {
        let msgs = state.messages.lock().await;
        msgs.iter().any(|m| {
            m.role == "tool"
                && m.content
                    .as_ref()
                    .and_then(|c| c.as_str())
                    .map(|s| s.contains("compaction_requested"))
                    .unwrap_or(false)
        })
    };
    if total < COMPACT_THRESHOLD_TOKENS && !explicit {
        return;
    }

    let session_id = state.session_id.lock().await.clone();
    let target = state.target.lock().await.clone();
    emit_state(state, app, &AgentEvent::Compaction {
        message: "Context limit reached — running two-pass compaction…".into(),
    });

    // Pass 1: deterministic extraction.
    let extraction = deterministic_extraction(&session_id);
    memory::append_transcript(&session_id, &json!({"role": "system", "note": "compaction pass1", "extraction_chars": extraction.len()}));

    // Pass 2: model summarizes grounded in the extraction.
    let mut msgs = state.messages.lock().await;
    let summary_req = Request {
        tools: vec![],
        messages: [
            msgs.clone(),
            vec![ChatMessage::user(format!(
                "CONTEXT MANAGEMENT — Write a structured session summary.\n\n\
                 Below is a deterministic extraction of the session (user asks, tools used, errors, files saved). \
                 Ground your summary in this extraction; raw outputs remain accessible via transcript_search. \
                 REQUIRED SECTIONS: 1) Scope & objectives 2) Verified findings with concrete evidence (endpoints, params, tokens) \
                 3) Failed attempts & reasons 4) Pending ideas / next steps 5) Saved files & notes \
                 6) Critical raw values to preserve verbatim. Output ONLY the summary.\n\n\
                 --- DETERMINISTIC EXTRACTION ---\n{extraction}",
                extraction = truncate_str(&extraction, 60_000),
            ))],
        ]
        .concat(),
    };

    match call_with_retry_silent(client, &summary_req, 2, cancel_rx).await {
        Ok(deltas) => {
            let summary = assemble_content(&deltas);
            if !summary.is_empty() {
                memory::append_summary(&session_id, &target, &summary);
                emit_state(state, app, &AgentEvent::Compaction {
                    message: format!("Compaction complete ({} chars) — full history archived on disk.", summary.len()),
                });
                // Atomic rebuild: system + summary + recent atomic tool turns only.
                let sys = msgs.first().cloned().unwrap_or_else(|| {
                    ChatMessage::system(system_prefix())
                });
                let keep: Vec<ChatMessage> = msgs
                    .iter()
                    .rev()
                    .take(10)
                    .cloned()
                    .rev()
                    .collect();
                let keep: Vec<ChatMessage> = keep
                    .into_iter()
                    .skip_while(|m| m.role == "tool")
                    .collect();
                *msgs = vec![
                    sys,
                    ChatMessage::user(format!(
                        "SESSION SUMMARY (earlier context compacted; full history archived on disk via transcript_search/transcript_read):\n\n{summary}"
                    )),
                ];
                msgs.extend(keep);
                for m in msgs.iter_mut() {
                    if m.role == "tool" {
                        if let Some(c) = m.content.as_mut() {
                            if let Value::String(s) = c {
                                if s.contains("compaction_requested") {
                                    *s = "{\"ok\":true,\"output\":\"compaction done\"}".into();
                                }
                            }
                        }
                    }
                }
            }
        }
        Err(crate::llm::ApiError::Cancelled(_)) => {}
        Err(e) => {
            emit_state(state, app, &AgentEvent::Error { message: format!("Compaction failed: {e}") });
        }
    }
    persist_context(state).await;
}

/// Pass 1 of compaction — regex over the transcript, zero LLM involvement.
fn deterministic_extraction(session_id: &str) -> String {
    let content = std::fs::read_to_string(memory::transcript_path(session_id)).unwrap_or_default();
    let mut users = Vec::new();
    let mut tools = std::collections::BTreeSet::new();
    let mut errors = 0usize;
    let mut mem_writes = Vec::new();
    for line in content.lines() {
        let v: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        match v.get("role").and_then(|r| r.as_str()) {
            Some("user") => {
                if let Some(c) = v.get("content").and_then(|c| c.as_str()) {
                    users.push(c.chars().take(300).collect::<String>());
                }
            }
            Some("tool_request") => {
                if let Some(n) = v.get("name").and_then(|n| n.as_str()) {
                    tools.insert(n.to_string());
                    if n == "memory_write" {
                        if let Some(f) = v.pointer("/args/file").and_then(|f| f.as_str()) {
                            mem_writes.push(f.to_string());
                        }
                    }
                }
            }
            Some("tool_result") => {
                if v.get("ok").and_then(|o| o.as_bool()) == Some(false) {
                    errors += 1;
                }
            }
            _ => {}
        }
    }
    format!(
        "USER REQUESTS:\n{}\n\nTOOLS USED: {}\n\nERRORS (failed tool calls): {errors}\n\nMEMORY FILES WRITTEN: {}",
        users.iter().map(|u| format!("- {u}")).collect::<Vec<_>>().join("\n"),
        tools.iter().cloned().collect::<Vec<_>>().join(", "),
        mem_writes.join(", "),
    )
}

// ─────────────────────────────── result fitting ───────────────────────────────

/// Budgeted result: within budget → as-is. Over → offload full output to the
/// target workspace, deliver head + tail + file reference to the model.
fn fit_result(result: &str, budget: usize, session_id: &str, tool: &str) -> (String, bool) {
    if result.len() <= budget {
        return (result.to_string(), false);
    }
    let fname = format!("tool-output-{}-{}.txt", tool, uuid_like());
    let path = crate::config::target_workspace_dir(&state_target(session_id)).join(&fname);
    let _ = std::fs::write(&path, result);
    let head: String = result.chars().take(budget / 2).collect();
    let tail: String = result.chars().rev().take(budget / 4).collect::<Vec<_>>().into_iter().rev().collect();
    (
        format!(
            "{head}\n…[OUTPUT {} bytes; {} bytes offloaded to {} — read it with a tool or ask transcript]…\n{tail}",
            result.len(),
            result.len() - budget,
            path.display()
        ),
        true,
    )
}

fn state_target(session_id: &str) -> String {
    session::get_session(session_id).map(|s| s.target).unwrap_or_default()
}

fn truncate_ui(s: &str, n: usize) -> String {
    truncate_str(s, n)
}

fn truncate_str(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_string()
    } else {
        let head: String = s.chars().take(n).collect();
        format!("{head}…[TRUNCATED {}B total]", s.len())
    }
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{:x}", n % 0xFFFF_FFFF_FFFFu128)
}

async fn call_with_retry(
    app: &tauri::AppHandle,
    state: &Arc<AgentState>,
    client: &LlmClient,
    req: &Request,
    attempts: u32,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<Vec<StreamDelta>, crate::llm::ApiError> {
    let mut last_err = crate::llm::ApiError::Http("unknown".into());
    for i in 0..attempts {
        if *cancel_rx.borrow() {
            return Err(crate::llm::ApiError::Cancelled(Vec::new()));
        }
        if i > 0 {
            emit_state(state, app, &AgentEvent::StreamReset);
            let backoff = (2u64.pow(i)).min(16);
            emit_state(
                state,
                app,
                &AgentEvent::Status {
                    message: format!("Retrying API connection ({}/{attempts}, {backoff}s)…", i + 1),
                },
            );
            let sleep_fut = tokio::time::sleep(std::time::Duration::from_secs(backoff));
            tokio::select! {
                biased;
                _ = crate::llm::wait_cancelled(&mut cancel_rx) => {
                    return Err(crate::llm::ApiError::Cancelled(Vec::new()));
                }
                _ = sleep_fut => {}
            }
        }
        let app_ref = app.clone();
        let state_ref = Arc::clone(state);
        match client
            .stream_cancellable(req, cancel_rx.clone(), i > 0, move |d| match d {
                StreamDelta::Reasoning(text) if !text.is_empty() => {
                    emit_state(&state_ref, &app_ref, &AgentEvent::ReasoningDelta { text: text.clone() });
                }
                StreamDelta::Content(text) if !text.is_empty() => {
                    emit_state(&state_ref, &app_ref, &AgentEvent::TextDelta { text: text.clone() });
                }
                _ => {}
            })
            .await
        {
            Ok(d) => return Ok(d),
            Err(crate::llm::ApiError::Cancelled(partial)) => {
                return Err(crate::llm::ApiError::Cancelled(partial));
            }
            Err(e) => {
                let s = e.to_string();
                last_err = e;
                if s.starts_with("HTTP error: 4") && !s.contains("429") {
                    break;
                }
            }
        }
    }
    Err(last_err)
}

async fn call_with_retry_silent(
    client: &LlmClient,
    req: &Request,
    attempts: u32,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<Vec<StreamDelta>, crate::llm::ApiError> {
    let mut last_err = crate::llm::ApiError::Http("unknown".into());
    for i in 0..attempts {
        if *cancel_rx.borrow() {
            return Err(crate::llm::ApiError::Cancelled(Vec::new()));
        }
        if i > 0 {
            let backoff = (2u64.pow(i)).min(16);
            let sleep_fut = tokio::time::sleep(std::time::Duration::from_secs(backoff));
            tokio::select! {
                biased;
                _ = crate::llm::wait_cancelled(&mut cancel_rx) => {
                    return Err(crate::llm::ApiError::Cancelled(Vec::new()));
                }
                _ = sleep_fut => {}
            }
        }
        match client.stream_cancellable(req, cancel_rx.clone(), i > 0, |_| {}).await {
            Ok(d) => return Ok(d),
            Err(crate::llm::ApiError::Cancelled(partial)) => {
                return Err(crate::llm::ApiError::Cancelled(partial));
            }
            Err(e) => {
                let s = e.to_string();
                last_err = e;
                if s.starts_with("HTTP error: 4") && !s.contains("429") {
                    break;
                }
            }
        }
    }
    Err(last_err)
}

/// Persist the exact active LLM context (messages, token count, scope) to disk.
pub async fn persist_context(state: &AgentState) {
    let sid = state.session_id.lock().await.clone();
    if sid.is_empty() {
        return;
    }
    let msgs = state.messages.lock().await.clone();
    let tokens = *state.total_tokens.lock().await;
    let scope = state.target.lock().await.clone();
    memory::save_context(&sid, &msgs, tokens, &scope);
}

/// Extract optional inline `<think>...</think>` blocks from assistant content.
fn split_think_tags(raw: &str) -> (String, String) {
    if !raw.contains("<think>") {
        return (String::new(), raw.to_string());
    }
    let mut thinks = Vec::new();
    let mut rest = String::new();
    let mut cursor = raw;
    while let Some(start) = cursor.find("<think>") {
        rest.push_str(&cursor[..start]);
        let after = &cursor[start + 7..];
        if let Some(end) = after.find("</think>") {
            let t = after[..end].trim();
            if !t.is_empty() {
                thinks.push(t.to_string());
            }
            cursor = &after[end + 8..];
        } else {
            let t = after.trim();
            if !t.is_empty() {
                thinks.push(t.to_string());
            }
            cursor = "";
            break;
        }
    }
    rest.push_str(cursor);
    (thinks.join("\n\n"), rest.trim().to_string())
}

/// Load exact saved context (lossless tool_calls + tool_results + tokens) if present,
/// or fall back to transcript reconstruction for legacy sessions.
pub fn load_or_rebuild_context(
    session_id: &str,
    target: &str,
    directive: &str,
) -> (Vec<ChatMessage>, u64, String) {
    if let Some(saved) = memory::load_context(session_id) {
        if !saved.messages.is_empty() {
            let scope = if saved.scope.is_empty() { target.to_string() } else { saved.scope };
            return (saved.messages, saved.total_tokens, scope);
        }
    }
    let rebuilt = rebuild_messages_from_transcript(session_id, target, directive);
    (rebuilt, 0, target.to_string())
}

/// Fallback reconstruction from transcript.jsonl for legacy sessions.
pub fn rebuild_messages_from_transcript(session_id: &str, target: &str, directive: &str) -> Vec<ChatMessage> {
    let workspace = crate::config::target_workspace_dir(target).display().to_string();
    let mut msgs = vec![ChatMessage::system(format!(
        "{}\n{}",
        system_prefix(),
        system_suffix(target, &workspace, directive)
    ))];

    let raw = std::fs::read_to_string(memory::transcript_path(session_id)).unwrap_or_default();
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match v.get("role").and_then(|r| r.as_str()) {
            Some("user") => {
                if let Some(c) = v.get("content").and_then(|c| c.as_str()) {
                    if !c.is_empty() && !c.starts_with("[SYSTEM:") {
                        msgs.push(ChatMessage::user(c));
                    }
                } else if let Some(m) = v.get("mission").and_then(|c| c.as_str()) {
                    let dir = v.get("directive").and_then(|c| c.as_str()).unwrap_or("");
                    let txt = if dir.is_empty() {
                        format!("Target: {m}\nStart reconnaissance and security analysis.")
                    } else {
                        format!("Hedef: {m}\nDirektif: {dir}")
                    };
                    msgs.push(ChatMessage::user(txt));
                }
            }
            Some("assistant") => {
                let content = v
                    .get("content")
                    .and_then(|c| c.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if content.is_some() {
                    msgs.push(ChatMessage::assistant(content, None));
                }
            }
            _ => {}
        }
    }
    msgs
}

/// Synchronous dual-channel event delivery:
/// 1) Assigns a monotonic `seq` id for deduplication on the frontend
/// 2) Pushes to `state.event_queue` (for polling fallback)
/// 3) Emits over Tauri's `agent-event` event bus immediately
/// Being synchronous guarantees no event can ever be dropped by a missing `.await`.
pub fn emit_state(state: &Arc<AgentState>, app: &tauri::AppHandle, ev: &AgentEvent) {
    if let Ok(mut v) = serde_json::to_value(ev) {
        let seq = state.event_seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("seq".into(), json!(seq));
        }
        if let Ok(mut q) = state.event_queue.lock() {
            q.push(v.clone());
        }
        let _ = app.emit("agent-event", &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_inline_think_tags_cleanly() {
        let raw = "<think>First check headers\nthen probe endpoints.</think>\nHere are the results.";
        let (think, rest) = split_think_tags(raw);
        assert_eq!(think, "First check headers\nthen probe endpoints.");
        assert_eq!(rest, "Here are the results.");
    }

    #[test]
    fn context_json_round_trip_preserves_tool_turns() {
        let sid = format!("test_ctx_{}", chrono::Utc::now().timestamp_millis());
        let msgs = vec![
            ChatMessage::system("sys"),
            ChatMessage::user("scan example.com"),
            ChatMessage::tool_result("call_1", r#"{"ok":true,"output":"200 OK"}"#),
        ];
        memory::save_context(&sid, &msgs, 12345, "example.com");
        let loaded = memory::load_context(&sid).expect("saved context must load");
        assert_eq!(loaded.total_tokens, 12345);
        assert_eq!(loaded.scope, "example.com");
        assert_eq!(loaded.messages.len(), 3);
        assert_eq!(loaded.messages[2].tool_call_id.as_deref(), Some("call_1"));
        let _ = std::fs::remove_dir_all(crate::config::session_dir(&sid));
    }
}
