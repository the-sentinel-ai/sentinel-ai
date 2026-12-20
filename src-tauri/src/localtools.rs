use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Native Rust security & workspace tools — zero external MCP dependencies.
/// Every tool returns clear, self-correcting error messages so the model can
/// immediately fix invalid arguments without hallucinating.

#[cfg(windows)]
#[allow(unused_imports)]
use std::os::windows::process::CommandExt;

static ENV_INVENTORY: OnceLock<String> = OnceLock::new();

/// Detect host OS shell and installed security CLI tools once per run.
pub fn environment_summary() -> &'static str {
    ENV_INVENTORY.get_or_init(|| {
        let os = if cfg!(windows) {
            "Windows (shell: cmd /C — use Windows cmd syntax, NOT bash `for x in ...` loops; use `python` or built-in tools like `dir_probe` / `http_request` instead)"
        } else if cfg!(target_os = "macos") {
            "macOS (shell: POSIX sh -c)"
        } else {
            "Linux (shell: POSIX sh -c)"
        };

        let candidates = ["curl", "python", "python3", "nmap", "openssl", "git", "ffuf", "nuclei", "sqlmap", "strings", "dig"];
        let mut found = Vec::new();
        for tool in candidates {
            let ok = if cfg!(windows) {
                let mut c = std::process::Command::new("where");
                c.arg(tool);
                #[cfg(windows)]
                c.creation_flags(0x08000000);
                c.output().map(|o| o.status.success()).unwrap_or(false)
            } else {
                std::process::Command::new("which")
                    .arg(tool)
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            };
            if ok {
                found.push(tool);
            }
        }
        let cli_list = if found.is_empty() {
            "none detected".to_string()
        } else {
            found.join(", ")
        };
        format!("HOST OS: {os}\nINSTALLED CLI TOOLS: {cli_list}")
    })
}

pub fn tool_defs() -> Vec<crate::llm::ToolDef> {
    use crate::llm::{ToolDef, ToolFunctionDef};
    let td = |name: &str, desc: &str, params: Value| ToolDef {
        kind: "function".into(),
        function: ToolFunctionDef {
            name: name.into(),
            description: desc.into(),
            parameters: Some(params),
        },
    };
    let shell_desc = if cfg!(windows) {
        "Run a shell command using Windows `cmd /C` inside the workspace. Returns stdout, stderr, and exit_code. Do NOT use bash syntax (`for x in ...`, `grep`, `cat`); prefer built-in tools (`http_request`, `dir_probe`, `js_analyze`, `port_scan`, `dns_lookup`, `read_file`) or Python scripts."
    } else {
        "Run a shell command using POSIX `sh -c` inside the workspace. Returns stdout, stderr, and exit_code. Prefer built-in tools (`http_request`, `dir_probe`, `js_analyze`, `port_scan`, `dns_lookup`, `read_file`) when applicable."
    };

    vec![
        td(
            "http_request",
            "Send an HTTP(S) request (GET, POST, PUT, PATCH, DELETE, OPTIONS, HEAD) with optional headers and body. For HTML pages, automatically extracts security headers audit, forms/inputs, script URLs, links, and comments. Large raw bodies are saved to workspace.",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Full URL starting with http:// or https://" },
                    "method": { "type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "HEAD"], "default": "GET" },
                    "headers": { "type": "object", "description": "Optional key-value HTTP headers (e.g. Authorization, Cookie, Content-Type)" },
                    "body": { "type": "string", "description": "Optional raw request body string (e.g. JSON or form data)" },
                    "follow_redirects": { "type": "boolean", "default": true },
                    "extract_html": { "type": "boolean", "default": true }
                },
                "required": ["url"]
            }),
        ),
        td(
            "dir_probe",
            "Fast concurrent path/file discovery on a base URL with automatic soft-404 calibration. Checks sensitive paths (.env, .git/HEAD, robots.txt, sitemap.xml, swagger/openapi, graphql, admin panels, backups) or a custom path list.",
            json!({
                "type": "object",
                "properties": {
                    "base_url": { "type": "string", "description": "Base URL, e.g. https://example.com" },
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "Optional custom relative paths to probe; omit to use the built-in high-signal security wordlist." },
                    "concurrency": { "type": "integer", "default": 6, "maximum": 12 }
                },
                "required": ["base_url"]
            }),
        ),
        td(
            "js_analyze",
            "Extract API routes (/api/..., /v1/...), GraphQL endpoints, full URLs, S3/cloud buckets, sourceMap links, and potential hardcoded keys/tokens from a remote JS/HTML URL or a local workspace file.",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Remote JS or HTML URL to fetch and analyze" },
                    "path": { "type": "string", "description": "Or relative workspace file path to analyze locally" }
                }
            }),
        ),
        td(
            "dns_lookup",
            "Resolve DNS records (A, AAAA, CNAME, MX, TXT, NS) for a domain name.",
            json!({
                "type": "object",
                "properties": {
                    "domain": { "type": "string", "description": "Domain name without scheme (e.g. example.com)" }
                },
                "required": ["domain"]
            }),
        ),
        td(
            "port_scan",
            "Fast concurrent TCP port scanner with lightweight banner grabbing. Works without nmap installed.",
            json!({
                "type": "object",
                "properties": {
                    "host": { "type": "string", "description": "Hostname or IP address (no http:// prefix)" },
                    "ports": { "type": "array", "items": { "type": "integer" }, "description": "Optional port list (max 100); omit to scan top 25 common security ports." },
                    "timeout_ms": { "type": "integer", "default": 1500, "maximum": 5000 }
                },
                "required": ["host"]
            }),
        ),
        td(
            "run_command",
            shell_desc,
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout_secs": { "type": "integer", "default": 120, "maximum": 600 }
                },
                "required": ["command"]
            }),
        ),
        td(
            "web_search",
            "Web search (DuckDuckGo) for OSINT, CVE lookups, and documentation.",
            json!({
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"]
            }),
        ),
        td(
            "save_file",
            "Save a file inside this workspace (scripts, reports, payloads). Relative path only.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }),
        ),
        td(
            "read_file",
            "Read lines from a file in this workspace (including saved outputs, scripts, and reports).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path inside workspace" },
                    "start_line": { "type": "integer", "default": 1 },
                    "line_count": { "type": "integer", "default": 120, "maximum": 400 }
                },
                "required": ["path"]
            }),
        ),
        td(
            "list_files",
            "List files and subdirectories in this workspace.",
            json!({
                "type": "object",
                "properties": { "subpath": { "type": "string" } }
            }),
        ),
        td(
            "inspect_binary",
            "Pure-Rust static inspector for binaries and packages (ELF, PE/EXE/DLL, Mach-O, APK/ZIP, DEX, WASM, SQLite). Detects format via magic bytes, computes FNV-64/size, and extracts printable strings, embedded URLs, IPs, API paths, and potential secrets — no external tools required.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Workspace-relative path or absolute file path to inspect (read-only)" },
                    "min_string_len": { "type": "integer", "default": 6, "maximum": 32 },
                    "max_strings": { "type": "integer", "default": 80, "maximum": 200 }
                },
                "required": ["path"]
            }),
        ),
    ]
}

// ───────────────────────────── run_command ─────────────────────────────

pub async fn run_command(args: &Value, workspace: &Path) -> Result<String, String> {
    let command = args.get("command").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if command.is_empty() {
        return Err("Parameter 'command' is empty. Provide a shell command string to execute.".into());
    }
    let timeout = args.get("timeout_secs").and_then(|v| v.as_u64()).unwrap_or(120).min(600);

    // Strict fail-closed proxy injection: if user configured proxies, route shell HTTP tools through proxy.
    let env_proxy = crate::proxy::env_proxy_url().await?;

    #[cfg(windows)]
    let mut cmd = {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", &command]);
        c.creation_flags(0x08000000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", &command]);
        c
    };

    cmd.current_dir(workspace)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    if let Some(ref p) = env_proxy {
        cmd.env("HTTP_PROXY", p)
            .env("HTTPS_PROXY", p)
            .env("http_proxy", p)
            .env("https_proxy", p);
    }

    let child = cmd.spawn().map_err(|e| format!("Failed to spawn command: {e}"))?;
    let out = match tokio::time::timeout(std::time::Duration::from_secs(timeout), child.wait_with_output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(format!("Command wait failed: {e}")),
        Err(_) => {
            return Ok(json!({
                "command": command,
                "exit_code": -1,
                "stdout": "",
                "stderr": "",
                "timed_out": true,
                "note": format!("Command timed out after {timeout}s and was terminated. Break it into smaller steps or increase timeout_secs."),
            }).to_string());
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let exit_code = out.status.code().unwrap_or(-1);

    let mut note = String::new();
    if cfg!(windows) && exit_code != 0 && (stderr.contains("is not recognized") || command.starts_with("for ") && command.contains(" in ")) {
        note = "Hint: Host is Windows cmd.exe (not bash). Avoid bash loops/utilities; use built-in tools (`http_request`, `dir_probe`, `js_analyze`, `port_scan`, `read_file`) or Python.".into();
    }

    Ok(json!({
        "command": command,
        "exit_code": exit_code,
        "stdout": truncate(&stdout, 36_000),
        "stderr": truncate(&stderr, 18_000),
        "timed_out": false,
        "note": note,
    }).to_string())
}

// ───────────────────────────── http_request ─────────────────────────────

pub async fn http_request(args: &Value, workspace: &Path) -> Result<String, String> {
    let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!(
            "Invalid URL '{url}': must start with http:// or https://. Example: http_request(url='https://example.com')"
        ));
    }

    let method_str = args
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .trim()
        .to_uppercase();
    let method = reqwest::Method::from_bytes(method_str.as_bytes()).map_err(|_| {
        format!("Invalid HTTP method '{method_str}'. Allowed: GET, POST, PUT, PATCH, DELETE, OPTIONS, HEAD.")
    })?;

    let follow_redirects = args.get("follow_redirects").and_then(|v| v.as_bool()).unwrap_or(true);
    let extract_html = args.get("extract_html").and_then(|v| v.as_bool()).unwrap_or(true);

    // Circuit breaker check
    let probe = crate::proxy::allow_probe().await;
    if let Err(breaker_msg) = crate::proxy::precheck().await {
        if !probe {
            return Ok(json!({
                "url": url,
                "status": 0,
                "note": format!("Skipped by circuit breaker: {breaker_msg}"),
                "body": "",
                "body_bytes": 0,
            }).to_string());
        }
    }

    let client = crate::proxy::http_client_with_redirects(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
        40,
        follow_redirects,
    )
    .await?;

    let mut req = client.request(method.clone(), url);

    if let Some(hdrs) = args.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in hdrs {
            if let Some(val) = v.as_str() {
                req = req.header(k.as_str(), val);
            }
        }
    }
    if let Some(body) = args.get("body").and_then(|v| v.as_str()) {
        req = req.body(body.to_string());
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("HTTP request to '{url}' failed: {e}"))?;

    let final_url = resp.url().to_string();
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let headers: Vec<String> = resp
        .headers()
        .iter()
        .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap_or("?")))
        .collect();

    let body = resp.text().await.map_err(|e| format!("Failed reading response body: {e}"))?;
    let body_bytes = body.len();

    let mut out = json!({
        "url": final_url,
        "method": method_str,
        "status": status,
        "content_type": ctype,
        "headers": headers,
        "body_bytes": body_bytes,
    });

    if extract_html && (ctype.to_lowercase().contains("html") || body.trim_start().starts_with('<')) {
        let summary = summarize_html(&body, &headers);
        out["html_analysis"] = summary;
        if body_bytes > 24_000 {
            let fname = format!("http-body-{}.html", chrono::Utc::now().timestamp_millis() % 100_000);
            let _ = std::fs::write(workspace.join(&fname), &body);
            out["saved_raw_file"] = json!(fname);
            out["body"] = json!(truncate(&body, 6_000));
        } else {
            out["body"] = json!(truncate(&body, 18_000));
        }
    } else {
        out["body"] = json!(truncate(&body, 32_000));
    }

    Ok(out.to_string())
}

/// Extract high-signal security metadata from HTML so the model gets signal without 50KB noise.
pub fn summarize_html(html: &str, headers: &[String]) -> Value {
    let lower_hdrs: Vec<String> = headers.iter().map(|h| h.to_lowercase()).collect();
    let required_sec = [
        "content-security-policy",
        "strict-transport-security",
        "x-frame-options",
        "x-content-type-options",
        "referrer-policy",
    ];
    let missing_headers: Vec<&str> = required_sec
        .iter()
        .copied()
        .filter(|h| !lower_hdrs.iter().any(|lh| lh.starts_with(&format!("{h}:"))))
        .collect();

    let re_title = regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap();
    let title = re_title
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| strip_tags(m.as_str()))
        .unwrap_or_default();

    let re_script = regex::Regex::new(r#"(?i)<script[^>]+src=["']([^"']+)["']"#).unwrap();
    let scripts: Vec<String> = re_script
        .captures_iter(html)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(40)
        .collect();

    let re_form = regex::Regex::new(r#"(?i)<form[^>]*>"#).unwrap();
    let forms: Vec<String> = re_form
        .find_iter(html)
        .map(|m| m.as_str().chars().take(200).collect())
        .take(20)
        .collect();

    let re_input = regex::Regex::new(r#"(?i)<input[^>]+name=["']([^"']+)["'][^>]*>"#).unwrap();
    let inputs: Vec<String> = re_input
        .captures_iter(html)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(40)
        .collect();

    let re_comment = regex::Regex::new(r"(?s)<!--(.*?)-->").unwrap();
    let comments: Vec<String> = re_comment
        .captures_iter(html)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|s| !s.is_empty() && s.len() > 3)
        .map(|s| s.chars().take(180).collect())
        .take(15)
        .collect();

    json!({
        "title": title,
        "missing_security_headers": missing_headers,
        "scripts": scripts,
        "forms": forms,
        "input_names": inputs,
        "html_comments": comments,
    })
}

// ───────────────────────────── dir_probe ─────────────────────────────

const DEFAULT_PROBE_PATHS: &[&str] = &[
    "robots.txt",
    "sitemap.xml",
    ".well-known/security.txt",
    ".env",
    ".git/HEAD",
    ".git/config",
    ".htaccess",
    "config.json",
    "config.php",
    "phpinfo.php",
    "info.php",
    "swagger.json",
    "openapi.json",
    "api-docs",
    "v2/api-docs",
    "graphql",
    "api/",
    "api/v1/",
    "admin",
    "admin/",
    "login",
    "wp-login.php",
    "wp-json/wp/v2/users",
    "server-status",
    "actuator/health",
    "actuator/env",
    "metrics",
    "debug",
    "backup.zip",
    "backup.sql",
    "db.sql",
    "dump.sql",
    "package.json",
    "composer.json",
    "crossdomain.xml",
];

pub async fn dir_probe(args: &Value) -> Result<String, String> {
    let base = args.get("base_url").and_then(|v| v.as_str()).unwrap_or("").trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err(format!(
            "Invalid 'base_url' ('{base}'): must start with http:// or https://. Example: dir_probe(base_url='https://example.com')"
        ));
    }

    let paths: Vec<String> = match args.get("paths").and_then(|v| v.as_array()) {
        Some(arr) if !arr.is_empty() => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().trim_start_matches('/').to_string()))
            .filter(|s| !s.is_empty())
            .take(80)
            .collect(),
        _ => DEFAULT_PROBE_PATHS.iter().map(|s| s.to_string()).collect(),
    };

    let concurrency = args.get("concurrency").and_then(|v| v.as_u64()).unwrap_or(6).clamp(1, 12) as usize;

    // 1) Baseline soft-404 calibration with a guaranteed-missing random path
    let client = crate::proxy::http_client_with_redirects("Mozilla/5.0 Sentinel-AI/1.0", 12, false).await?;
    let bogus_url = format!("{base}/sentinel-nonexistent-9f8e7d6c5b4a");
    let (baseline_status, baseline_len) = match client.get(&bogus_url).send().await {
        Ok(r) => {
            let st = r.status().as_u16();
            let len = r.text().await.map(|t| t.len()).unwrap_or(0);
            (st, len)
        }
        Err(_) => (404, 0),
    };

    use futures_util::stream::{self, StreamExt};
    let hits: Vec<Value> = stream::iter(paths.into_iter().map(|p| {
        let full = format!("{base}/{p}");
        async move {
            let cli = match crate::proxy::http_client_with_redirects("Mozilla/5.0 Sentinel-AI/1.0", 12, false).await {
                Ok(c) => c,
                Err(_) => return None,
            };
            let resp = cli.get(&full).send().await.ok()?;
            let status = resp.status().as_u16();
            let location = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let ctype = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let body = resp.text().await.unwrap_or_default();
            let len = body.len();

            // Filter out 404s and soft-404 wildcard responses matching baseline length (±5%).
            if status == 404 {
                return None;
            }
            if status == baseline_status && baseline_len > 0 {
                let diff = len.abs_diff(baseline_len);
                if diff * 20 <= baseline_len {
                    return None;
                }
            }
            Some(json!({
                "path": format!("/{p}"),
                "status": status,
                "bytes": len,
                "content_type": ctype,
                "location": location,
                "snippet": body.chars().take(160).collect::<String>().replace('\n', " "),
            }))
        }
    }))
    .buffer_unordered(concurrency)
    .filter_map(|x| async move { x })
    .collect()
    .await;

    Ok(json!({
        "base_url": base,
        "baseline_not_found": { "status": baseline_status, "bytes": baseline_len },
        "hits_count": hits.len(),
        "hits": hits,
    })
    .to_string())
}

// ───────────────────────────── js_analyze ─────────────────────────────

pub async fn js_analyze(args: &Value, workspace: &Path) -> Result<String, String> {
    let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();

    if url.is_empty() && path.is_empty() {
        return Err("Provide either 'url' (remote JS/HTML URL) or 'path' (relative workspace file). Example: js_analyze(url='https://example.com/app.js')".into());
    }

    let content = if !url.is_empty() {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(format!("Invalid 'url' ('{url}'): must start with http:// or https://."));
        }
        let client = crate::proxy::http_client("Mozilla/5.0 Sentinel-AI/1.0", 30).await?;
        let resp = client.get(url).send().await.map_err(|e| format!("Failed fetching '{url}': {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {} fetching '{url}'", resp.status().as_u16()));
        }
        resp.text().await.map_err(|e| e.to_string())?
    } else {
        let p = safe_workspace_path(workspace, path)?;
        std::fs::read_to_string(&p)
            .map_err(|e| format!("Cannot read workspace file '{path}': {e}. Call list_files() to see available files."))?
    };

    Ok(analyze_js_source(&content, if !url.is_empty() { url } else { path }).to_string())
}

pub fn analyze_js_source(src: &str, source_label: &str) -> Value {
    let re_api = regex::Regex::new(r#"["'`]((?:/api/|/v[0-9]+/|/graphql|/auth/|/admin/|/internal/)[a-zA-Z0-9_./:{}-]{0,120})["'`]"#).unwrap();
    let api_routes: Vec<String> = re_api
        .captures_iter(src)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(80)
        .collect();

    let re_url = regex::Regex::new(r#"https?://[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}(?:/[a-zA-Z0-9_./?=&%+-]{0,120})?"#).unwrap();
    let urls: Vec<String> = re_url
        .find_iter(src)
        .map(|m| m.as_str().to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(60)
        .collect();

    let re_smap = regex::Regex::new(r"sourceMappingURL=([^\s*]+)").unwrap();
    let sourcemaps: Vec<String> = re_smap
        .captures_iter(src)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let secret_patterns = [
        ("aws_access_key", r"AKIA[0-9A-Z]{16}"),
        ("google_api_key", r"AIza[0-9A-Za-z\-_]{35}"),
        ("jwt_token", r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"),
        ("private_key", r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
        ("generic_secret", r#"(?i)(?:api[_-]?key|secret[_-]?key|access[_-]?token|client[_-]?secret)["']?\s*[:=]\s*["']([A-Za-z0-9_\-/.]{12,80})["']"#),
    ];
    let mut secrets = Vec::new();
    for (kind, pat) in secret_patterns {
        if let Ok(re) = regex::Regex::new(pat) {
            for m in re.find_iter(src).take(10) {
                let s = m.as_str();
                let preview = if s.len() > 24 {
                    format!("{}…{}", &s[..12], &s[s.len() - 6..])
                } else {
                    s.to_string()
                };
                secrets.push(json!({ "type": kind, "match": preview }));
            }
        }
    }

    json!({
        "source": source_label,
        "bytes": src.len(),
        "api_routes": api_routes,
        "urls": urls,
        "sourcemaps": sourcemaps,
        "potential_secrets": secrets,
    })
}

// ───────────────────────────── dns_lookup ─────────────────────────────

pub async fn dns_lookup(args: &Value) -> Result<String, String> {
    let raw = args.get("domain").and_then(|v| v.as_str()).unwrap_or("").trim();
    let domain = raw
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim();

    if domain.is_empty() || !domain.contains('.') {
        return Err(format!(
            "Invalid 'domain' ('{raw}'). Pass a bare domain name such as 'example.com'."
        ));
    }

    let client = crate::proxy::http_client("Sentinel-AI/1.0", 15).await?;
    let mut records = serde_json::Map::new();

    for rtype in ["A", "AAAA", "CNAME", "MX", "TXT", "NS"] {
        let url = format!("https://cloudflare-dns.com/dns-query?name={domain}&type={rtype}");
        if let Ok(resp) = client.get(&url).header("Accept", "application/dns-json").send().await {
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(ans) = v.get("Answer").and_then(|a| a.as_array()) {
                    let vals: Vec<String> = ans
                        .iter()
                        .filter_map(|a| a.get("data").and_then(|d| d.as_str()).map(String::from))
                        .collect();
                    if !vals.is_empty() {
                        records.insert(rtype.into(), json!(vals));
                    }
                }
            }
        }
    }

    Ok(json!({ "domain": domain, "records": records }).to_string())
}

// ───────────────────────────── port_scan ─────────────────────────────

const TOP_PORTS: &[u16] = &[
    21, 22, 23, 25, 53, 80, 110, 143, 443, 445, 587, 993, 995, 1433, 3306, 3389, 5432, 5900, 6379,
    8000, 8080, 8443, 8888, 9200, 27017,
];

pub async fn port_scan(args: &Value) -> Result<String, String> {
    let raw = args.get("host").and_then(|v| v.as_str()).unwrap_or("").trim();
    let host = raw
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();

    if host.is_empty() {
        return Err("Missing 'host'. Pass a hostname or IP address without http:// (e.g. 'example.com' or '10.0.0.1').".into());
    }

    // Strict fail-closed note: raw TCP sockets cannot traverse HTTP proxies, so refuse if proxy is configured.
    if crate::proxy::manager().is_configured() {
        return Err(
            "Proxy is configured: raw TCP port_scan would bypass your HTTP proxy and expose your direct IP. Refusing direct scan. Disable proxy in Settings if you explicitly want direct TCP scans."
                .into(),
        );
    }

    let ports: Vec<u16> = match args.get("ports").and_then(|v| v.as_array()) {
        Some(arr) if !arr.is_empty() => arr
            .iter()
            .filter_map(|v| v.as_u64().and_then(|n| u16::try_from(n).ok()))
            .filter(|&p| p > 0)
            .take(100)
            .collect(),
        _ => TOP_PORTS.to_vec(),
    };

    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(1500).clamp(300, 5000);
    let dur = std::time::Duration::from_millis(timeout_ms);

    use futures_util::stream::{self, StreamExt};
    use tokio::io::AsyncReadExt;

    let open: Vec<Value> = stream::iter(ports.into_iter().map(|port| {
        let h = host.clone();
        async move {
            let addr = format!("{h}:{port}");
            let mut stream = tokio::time::timeout(dur, tokio::net::TcpStream::connect(&addr))
                .await
                .ok()?
                .ok()?;
            let mut buf = [0u8; 256];
            let banner = match tokio::time::timeout(std::time::Duration::from_millis(450), stream.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => String::from_utf8_lossy(&buf[..n]).trim().replace('\r', "").replace('\n', " "),
                _ => String::new(),
            };
            Some(json!({ "port": port, "state": "open", "banner": banner }))
        }
    }))
    .buffer_unordered(20)
    .filter_map(|x| async move { x })
    .collect()
    .await;

    Ok(json!({ "host": host, "open_count": open.len(), "open_ports": open }).to_string())
}

// ───────────────────────────── web_search ─────────────────────────────

pub async fn web_search(args: &Value) -> Result<String, String> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
    if query.is_empty() {
        return Err("Parameter 'query' is empty. Provide search keywords.".into());
    }
    let client = crate::proxy::http_client("Mozilla/5.0 (Windows NT 10.0; Win64; x64)", 30).await?;
    let body = client
        .post("https://html.duckduckgo.com/html/")
        .form(&[("q", query)])
        .send()
        .await
        .map_err(|e| format!("Web search failed: {e}"))?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let re = regex::Regex::new(r#"class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
    let mut results = Vec::new();
    for cap in re.captures_iter(&body) {
        let raw_url = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let title = strip_tags(cap.get(2).map(|m| m.as_str()).unwrap_or(""));
        let url = decode_ddg_url(raw_url);
        if url.is_empty() {
            continue;
        }
        results.push(format!("- {title}\n  {url}"));
        if results.len() >= 8 {
            break;
        }
    }
    if results.is_empty() {
        Ok(format!("(no results for: {query})"))
    } else {
        Ok(results.join("\n"))
    }
}

fn decode_ddg_url(raw: &str) -> String {
    let start = match raw.find("uddg=") {
        Some(i) => i + 5,
        None => return strip_tags(raw),
    };
    let enc: String = raw[start..].split('&').next().unwrap_or("").to_string();
    percent_decode(&enc)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_tags(s: &str) -> String {
    let re = regex::Regex::new(r"<[^>]*>").unwrap();
    let plain = re.replace_all(s, "").to_string();
    html_entities(&plain).trim().to_string()
}

fn html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

// ───────────────────────────── workspace files ─────────────────────────────

fn safe_workspace_path(workspace: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.trim().trim_start_matches(['/', '\\']);
    if rel.contains("..") {
        return Err("Path traversal ('..') is not allowed. Use a relative path inside the workspace.".into());
    }
    Ok(workspace.join(rel))
}

pub fn save_file(args: &Value, workspace: &Path) -> Result<String, String> {
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
    if path.is_empty() {
        return Err("Parameter 'path' is empty. Example: save_file(path='report.md', content='...')".into());
    }
    let p = safe_workspace_path(workspace, path)?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, args.get("content").and_then(|v| v.as_str()).unwrap_or(""))
        .map_err(|e| e.to_string())?;
    Ok(format!("saved: {path}"))
}

pub fn read_file(args: &Value, workspace: &Path) -> Result<String, String> {
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
    if path.is_empty() {
        return Err("Parameter 'path' is empty. Call list_files() first to see available workspace files.".into());
    }
    let p = safe_workspace_path(workspace, path)?;
    let content = std::fs::read_to_string(&p)
        .map_err(|e| format!("File '{path}' could not be read ({e}). Call list_files() to see available files."))?;

    let start = args.get("start_line").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as usize;
    let count = args.get("line_count").and_then(|v| v.as_u64()).unwrap_or(120).clamp(1, 400) as usize;
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let slice: Vec<String> = lines
        .into_iter()
        .enumerate()
        .skip(start - 1)
        .take(count)
        .map(|(i, l)| format!("{}: {}", i + 1, l))
        .collect();

    Ok(format!(
        "File: {path} (showing lines {start}..{} of {total})\n\n{}",
        (start - 1 + slice.len()).min(total),
        slice.join("\n")
    ))
}

pub fn list_files(args: &Value, workspace: &Path) -> Result<String, String> {
    let sub = args.get("subpath").and_then(|v| v.as_str()).unwrap_or("");
    let root = safe_workspace_path(workspace, sub)?;
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let md = e.metadata().ok();
            let (kind, size) = match &md {
                Some(m) if m.is_dir() => ("dir".to_string(), 0),
                Some(m) => ("file".to_string(), m.len()),
                None => ("?".to_string(), 0),
            };
            out.push(json!({"name": e.file_name().to_string_lossy(), "type": kind, "bytes": size}));
        }
    }
    if out.is_empty() {
        Ok(format!("(workspace empty: {})", root.display()))
    } else {
        Ok(serde_json::to_string_pretty(&out).unwrap_or_default())
    }
}

// ───────────────────────────── inspect_binary ─────────────────────────────

pub fn inspect_binary(args: &Value, workspace: &Path) -> Result<String, String> {
    let raw_path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
    if raw_path.is_empty() {
        return Err("Parameter 'path' is empty. Pass a workspace-relative path or an absolute file path (e.g. 'app.apk' or 'C:\\path\\to\\binary.exe').".into());
    }

    let p = {
        let candidate = PathBuf::from(raw_path);
        if candidate.is_absolute() {
            candidate
        } else {
            workspace.join(raw_path.trim_start_matches(['/', '\\']))
        }
    };

    let md = std::fs::metadata(&p)
        .map_err(|e| format!("Cannot access file '{}': {e}. Verify the path exists.", p.display()))?;
    if !md.is_file() {
        return Err(format!("'{}' is not a regular file.", p.display()));
    }

    let total_bytes = md.len();
    let read_cap = (total_bytes as usize).min(16 * 1024 * 1024); // cap at 16 MB for fast analysis
    let mut data = vec![0u8; read_cap];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(&p).map_err(|e| format!("Failed opening file: {e}"))?;
        let n = f.read(&mut data).map_err(|e| format!("Failed reading file: {e}"))?;
        data.truncate(n);
    }

    let min_len = args.get("min_string_len").and_then(|v| v.as_u64()).unwrap_or(6).clamp(4, 32) as usize;
    let max_strings = args.get("max_strings").and_then(|v| v.as_u64()).unwrap_or(80).clamp(10, 200) as usize;

    Ok(analyze_binary_bytes(&data, total_bytes, &p.display().to_string(), min_len, max_strings).to_string())
}

pub fn analyze_binary_bytes(
    data: &[u8],
    total_bytes: u64,
    label: &str,
    min_len: usize,
    max_strings: usize,
) -> Value {
    let format = detect_magic(data);

    // Extract printable ASCII strings
    let mut all_strings = Vec::new();
    let mut cur = Vec::new();
    for &b in data {
        if (0x20..=0x7e).contains(&b) {
            cur.push(b);
        } else {
            if cur.len() >= min_len {
                if let Ok(s) = std::str::from_utf8(&cur) {
                    all_strings.push(s.to_string());
                }
            }
            cur.clear();
        }
    }
    if cur.len() >= min_len {
        if let Ok(s) = std::str::from_utf8(&cur) {
            all_strings.push(s.to_string());
        }
    }

    let re_url = regex::Regex::new(r"https?://[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}(?:/[^\s'\x22<>]{0,120})?").unwrap();
    let re_ip = regex::Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").unwrap();
    let re_route = regex::Regex::new(r"(?:/api/|/v[0-9]+/|/graphql|/admin/|/auth/)[a-zA-Z0-9_./:-]{0,100}").unwrap();
    let re_interesting = regex::Regex::new(r"(?i)(?:password|passwd|secret|token|apikey|api_key|bearer|private|key|jwt|admin|debug|sqlite|http|android\.permission)").unwrap();

    let mut urls = BTreeSet::new();
    let mut ips = BTreeSet::new();
    let mut routes = BTreeSet::new();
    let mut interesting = BTreeSet::new();

    for s in &all_strings {
        for m in re_url.find_iter(s) {
            if urls.len() < 40 {
                urls.insert(m.as_str().to_string());
            }
        }
        for m in re_ip.find_iter(s) {
            if ips.len() < 30 {
                ips.insert(m.as_str().to_string());
            }
        }
        for m in re_route.find_iter(s) {
            if routes.len() < 40 {
                routes.insert(m.as_str().to_string());
            }
        }
        if interesting.len() < max_strings && re_interesting.is_match(s) {
            interesting.insert(s.chars().take(160).collect::<String>());
        }
    }

    // If ZIP/APK, scan local file headers (PK\x03\x04) for embedded entry names
    let mut archive_entries = Vec::new();
    if format.starts_with("ZIP") || format.starts_with("APK") {
        let mut i = 0;
        while i + 30 < data.len() && archive_entries.len() < 80 {
            if &data[i..i + 4] == b"PK\x03\x04" {
                let name_len = u16::from_le_bytes([data[i + 26], data[i + 27]]) as usize;
                let start = i + 30;
                if name_len > 0 && name_len < 256 && start + name_len <= data.len() {
                    if let Ok(name) = std::str::from_utf8(&data[start..start + name_len]) {
                        archive_entries.push(name.to_string());
                    }
                }
                i = start + name_len;
            } else {
                i += 1;
            }
        }
    }

    // FNV-1a 64-bit fingerprint
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }

    json!({
        "file": label,
        "format": format,
        "total_bytes": total_bytes,
        "inspected_bytes": data.len(),
        "fnv64": format!("{hash:016x}"),
        "total_strings": all_strings.len(),
        "urls": urls.into_iter().collect::<Vec<_>>(),
        "ips": ips.into_iter().collect::<Vec<_>>(),
        "api_routes": routes.into_iter().collect::<Vec<_>>(),
        "interesting_strings": interesting.into_iter().collect::<Vec<_>>(),
        "archive_entries": archive_entries,
    })
}

fn detect_magic(data: &[u8]) -> &'static str {
    if data.len() >= 4 {
        match &data[..4] {
            b"\x7fELF" => return "ELF binary (Linux/Android native)",
            b"PK\x03\x04" => {
                if data.windows(19).any(|w| w == b"AndroidManifest.xml") {
                    return "APK (Android Package / ZIP)";
                }
                return "ZIP / JAR / Archive";
            }
            b"dex\n" => return "Android DEX bytecode",
            b"\x00asm" => return "WebAssembly (WASM) module",
            b"%PDF" => return "PDF document",
            [0xFE, 0xED, 0xFA, 0xCE] | [0xCE, 0xFA, 0xED, 0xFE] => return "Mach-O 32-bit binary",
            [0xFE, 0xED, 0xFA, 0xCF] | [0xCF, 0xFA, 0xED, 0xFE] => return "Mach-O 64-bit binary",
            [0xCA, 0xFE, 0xBA, 0xBE] => return "Mach-O Universal / Java Class",
            _ => {}
        }
    }
    if data.len() >= 2 && &data[..2] == b"MZ" {
        return "PE binary (Windows EXE/DLL)";
    }
    if data.len() >= 16 && &data[..16] == b"SQLite format 3\0" {
        return "SQLite 3 database";
    }
    "Unknown / Raw binary or text"
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let head: String = s.chars().take(n).collect();
        format!("{head}\n…[TRUNCATED {} bytes total]", s.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_analyzer_extracts_routes_sourcemaps_and_secrets() {
        let sample = r#"
            const API = "/api/v1/users/profile";
            const GQL = "/graphql";
            const KEY = "AKIAIOSFODNN7EXAMPLE";
            //# sourceMappingURL=app.bundle.js.map
        "#;
        let res = analyze_js_source(sample, "app.js");
        let routes = res["api_routes"].as_array().unwrap();
        assert!(routes.iter().any(|r| r.as_str() == Some("/api/v1/users/profile")));
        assert!(routes.iter().any(|r| r.as_str() == Some("/graphql")));
        assert_eq!(res["sourcemaps"][0].as_str(), Some("app.bundle.js.map"));
        assert!(!res["potential_secrets"].as_array().unwrap().is_empty());
    }

    #[test]
    fn html_summary_flags_missing_security_headers_and_scripts() {
        let html = r#"<html><head><title>Login</title><script src="/static/app.js"></script></head><body><!-- TODO: remove debug --><form action="/login"><input name="csrf_token"/></form></body></html>"#;
        let hdrs = vec!["content-type: text/html".to_string()];
        let s = summarize_html(html, &hdrs);
        assert_eq!(s["title"].as_str(), Some("Login"));
        assert_eq!(s["scripts"][0].as_str(), Some("/static/app.js"));
        assert_eq!(s["input_names"][0].as_str(), Some("csrf_token"));
        assert!(s["missing_security_headers"].as_array().unwrap().len() >= 4);
    }

    #[test]
    fn read_file_blocks_traversal_and_gives_actionable_error() {
        let tmp = std::env::temp_dir().join("sentinel_test_ws");
        let _ = std::fs::create_dir_all(&tmp);
        let err = read_file(&json!({ "path": "../secret.txt" }), &tmp);
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("Path traversal"));

        let missing = read_file(&json!({ "path": "nope.txt" }), &tmp);
        assert!(missing.is_err());
        assert!(missing.unwrap_err().contains("list_files()"));
    }

    #[test]
    fn inspect_binary_detects_elf_and_extracts_urls_and_secrets() {
        let mut fake_elf = b"\x7fELF\x02\x01\x01\x00".to_vec();
        fake_elf.extend_from_slice(b"\x00https://internal.corp.local/api/v1/auth\x00admin_password=supersecret\x00");
        let res = analyze_binary_bytes(&fake_elf, fake_elf.len() as u64, "sample.elf", 6, 50);
        assert!(res["format"].as_str().unwrap().starts_with("ELF"));
        assert_eq!(res["urls"][0].as_str(), Some("https://internal.corp.local/api/v1/auth"));
        assert!(!res["interesting_strings"].as_array().unwrap().is_empty());
    }
}
