use serde_json::Value;

/// Tool permission layer. Modes:
/// - "auto":   everything runs without asking (default)
/// - "active": shell & active network probing tools require approval; passive/read/note tools auto-run
/// - "all":    every tool requires approval
pub fn needs_approval(mode: &str, tool_name: &str) -> bool {
    match mode {
        "all" => true,
        // Keep "mcp" as a backward-compatible alias for "active" from older configs.
        "active" | "mcp" => is_active_tool(tool_name),
        _ => false,
    }
}

fn is_active_tool(name: &str) -> bool {
    matches!(name, "run_command" | "dir_probe" | "port_scan" | "http_request" | "fetch_webpage")
}

/// High-impact tools flagged with a visual badge on tool-call cards.
pub fn is_aggressive(name: &str) -> bool {
    matches!(name, "run_command" | "dir_probe" | "port_scan")
}

/// Ensure a JSON argument value exists; on parse failure return `{}` — the
/// caller surfaces the tool's own actionable error (fail-open to the model, never crash).
pub fn parse_args(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| serde_json::json!({}))
}
