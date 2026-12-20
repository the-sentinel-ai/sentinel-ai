// proxy.rs — Transparent rotating proxy layer (strict fail-closed when configured).
//
// Design:
// - The LLM is unaware of proxy configuration (no proxy param in tool schemas).
// - Injection occurs transparently between this module and localtools.
// - Circuit breaker pauses outbound traffic on consecutive target/network failures.
//
// Configuration (config.json):
//   "proxy_api_key": "<Webshare API token or download URL>"
//   "proxy_manual":  "host:port:user:pass" (newline/comma separated)
//   "proxy_enabled": true | false

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

// ───────────────────────────── Circuit breaker ─────────────────────────────

#[derive(Debug)]
pub struct CircuitBreaker {
    /// consecutive failed HTTP attempts (timeout / connection refused)
    pub consecutive_failures: AtomicUsize,
    /// When the breaker opened; None = closed
    pub open_until: Mutex<Option<DateTime<Utc>>>,
    /// Threshold of consecutive failures before opening
    pub failure_threshold: usize,
    /// How long the breaker stays open
    pub cooldown_secs: i64,
}

impl CircuitBreaker {
    pub fn new() -> Self {
        Self {
            consecutive_failures: AtomicUsize::new(0),
            open_until: Mutex::new(None),
            failure_threshold: 3,
            cooldown_secs: 300, // 5 dk
        }
    }

    /// Err = currently open (caller must skip the request).
    pub async fn check(&self) -> Result<(), String> {
        let guard = self.open_until.lock().await;
        if let Some(until) = *guard {
            if Utc::now() < until {
                let left = (until - Utc::now()).num_seconds().max(0);
                return Err(format!(
                    "circuit breaker open: target protection triggered, retrying single probe in {left}s"
                ));
            }
        }
        Ok(())
    }

    /// Half-open probe: allow exactly one request after cooldown.
    pub async fn try_half_open(&self) -> bool {
        let mut guard = self.open_until.lock().await;
        if let Some(until) = *guard {
            if Utc::now() >= until {
                *guard = None; // allow one probe; re-opened on failure
                self.consecutive_failures.store(0, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    pub async fn record_success(&self) {
        self.consecutive_failures.store(0, Ordering::SeqCst);
        *self.open_until.lock().await = None;
    }

    pub async fn record_failure(&self) {
        let n = self.consecutive_failures.fetch_add(1, Ordering::SeqCst) + 1;
        if n >= self.failure_threshold {
            let until = Utc::now() + chrono::Duration::seconds(self.cooldown_secs);
            *self.open_until.lock().await = Some(until);
            eprintln!("[proxy] circuit breaker opened — {}s cooldown ({} consecutive failures)", self.cooldown_secs, n);
        }
    }
}

// ───────────────────────────── Global state ─────────────────────────────

/// Shared across the whole app (tools are called from the agent loop).
pub struct ProxyManager {
    pub breaker: Arc<CircuitBreaker>,
    /// rotating proxy list entries "host:port:user:pass"
    pool: Mutex<Vec<String>>,
    /// round-robin cursor
    cursor: AtomicUsize,
    /// min interval between target requests (rate limit, ms)
    rate_limit_ms: u64,
    last_request: Mutex<std::time::Instant>,
    /// whether a pool was successfully loaded
    active: AtomicUsize, // 0 = off, 1 = on
    /// true when user enabled proxy AND provided proxy_manual or proxy_api_key.
    /// When true, outbound requests MUST fail closed rather than leaking direct IP.
    configured: AtomicBool,
}

static MANAGER: std::sync::OnceLock<Arc<ProxyManager>> = std::sync::OnceLock::new();

pub fn manager() -> Arc<ProxyManager> {
    MANAGER.get_or_init(|| {
        Arc::new(ProxyManager {
            breaker: Arc::new(CircuitBreaker::new()),
            pool: Mutex::new(Vec::new()),
            cursor: AtomicUsize::new(0),
            rate_limit_ms: 350,
            last_request: Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(10)),
            active: AtomicUsize::new(0),
            configured: AtomicBool::new(false),
        })
    }).clone()
}

impl ProxyManager {
    /// Load or reload config from config.json: webshare API key → fetch proxy list,
    /// or manual `proxy_manual` entries. Safe to call at startup or after settings save.
    pub async fn init(&self) {
        let cfg = crate::config::read_config();
        let enabled = cfg.get("proxy_enabled").and_then(|v| v.as_bool()).unwrap_or(false);
        let manual_raw = cfg.get("proxy_manual").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let api_key_raw = cfg.get("proxy_api_key").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

        let user_configured = enabled && (!manual_raw.is_empty() || !api_key_raw.is_empty());
        self.configured.store(user_configured, Ordering::SeqCst);

        if !user_configured {
            self.pool.lock().await.clear();
            self.active.store(0, Ordering::SeqCst);
            return;
        }

        let mut pool: Vec<String> = Vec::new();

        // 1) Manual entries win (comma/newline/semicolon separated host:port:user:pass or host:port)
        if !manual_raw.is_empty() {
            for entry in manual_raw.split(|c| c == ',' || c == '\n' || c == ';') {
                let e = entry.trim();
                if !e.is_empty() && !e.starts_with('#') {
                    pool.push(e.to_string());
                }
            }
        }

        // 2) Webshare API (only if manual empty)
        if pool.is_empty() && !api_key_raw.is_empty() {
            if let Ok(list) = fetch_webshare_proxies(&api_key_raw).await {
                pool = list;
            }
        }

        if pool.is_empty() {
            self.pool.lock().await.clear();
            self.active.store(0, Ordering::SeqCst);
            return;
        }

        *self.pool.lock().await = pool;
        self.active.store(1, Ordering::SeqCst);
    }

    pub fn is_configured(&self) -> bool {
        self.configured.load(Ordering::SeqCst)
    }

    /// Return the next proxy URL formatted as `http://[user:pass@]host:port`.
    /// Strict fail-closed: if proxy is configured by the user but pool is empty
    /// or entry is invalid, returns Err instead of leaking a direct connection.
    pub async fn next_proxy_url(&self) -> Result<Option<String>, String> {
        if !self.is_configured() {
            return Ok(None);
        }
        let Some(entry) = self.next().await else {
            return Err(
                "Proxy is configured, but no valid proxies are loaded in the pool. Refusing direct connection to protect your IP. Check Settings → Proxy Pool."
                    .into(),
            );
        };
        parse_proxy_entry(&entry).map(Some)
    }

    /// Round-robin next proxy (or None → direct connection).
    pub async fn next(&self) -> Option<String> {
        if self.active.load(Ordering::SeqCst) == 0 {
            return None;
        }
        let pool = self.pool.lock().await;
        if pool.is_empty() {
            return None;
        }
        let i = self.cursor.fetch_add(1, Ordering::SeqCst) % pool.len();
        Some(pool[i].clone())
    }

    /// Enforce rate limit: sleep until the next slot.
    pub async fn rate_wait(&self) {
        loop {
            let mut last = self.last_request.lock().await;
            let elapsed = last.elapsed();
            let wait = std::time::Duration::from_millis(self.rate_limit_ms);
            if elapsed >= wait {
                *last = std::time::Instant::now();
                return;
            }
            let sleep = wait - elapsed;
            drop(last);
            tokio::time::sleep(sleep).await;
        }
    }

    pub async fn pool_len(&self) -> usize {
        self.pool.lock().await.len()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst) == 1
    }
}

/// Webshare proxy list → "host:port:user:pass" lines.
/// Accepts either a full "Download Proxy List" URL (plain-text response,
/// token embedded in path) or a bare API token (JSON API + Authorization header).
async fn fetch_webshare_proxies(api_key_or_url: &str) -> Result<Vec<String>, String> {
    let is_download_url = api_key_or_url.starts_with("http");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build().map_err(|e| e.to_string())?;

    let resp = if is_download_url {
        // Download endpoint: token is in the URL, response is plain text lines.
        client.get(api_key_or_url)
            .send().await.map_err(|e| format!("webshare http: {e}"))?
    } else {
        // JSON API: token via Authorization header.
        client.get("https://proxy.webshare.io/api/v2/proxy/list/")
            .query(&[("mode", "direct"), ("page_size", "25")])
            .header("Authorization", format!("Token {api_key_or_url}"))
            .send().await.map_err(|e| format!("webshare http: {e}"))?
    };

    if !resp.status().is_success() {
        return Err(format!("webshare API status: {}", resp.status()));
    }

    if is_download_url {
        // Parse plain-text "host:port:user:pass" lines (formats: -/username/direct/-).
        let body = resp.text().await.map_err(|e| format!("webshare text: {e}"))?;
        let mut out = Vec::new();
        for line in body.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.splitn(4, ':').collect();
            let ok = parts.len() == 4
                && !parts[0].is_empty()
                && parts[1].parse::<u16>().is_ok();
            if ok {
                out.push(line.to_string());
            }
        }
        if out.is_empty() {
            return Err("Webshare proxy list is empty (check subscription/token).".into());
        }
        return Ok(out);
    }

    let v: Value = resp.json().await.map_err(|e| format!("webshare json: {e}"))?;
    let mut out = Vec::new();
    if let Some(results) = v.get("results").and_then(|r| r.as_array()) {
        for p in results {
            let host = p.get("proxy_address").and_then(|x| x.as_str()).unwrap_or("");
            let port = p.get("port").and_then(|x| x.as_u64()).unwrap_or(0);
            let user = p.get("username").and_then(|x| x.as_str()).unwrap_or("");
            let pass = p.get("password").and_then(|x| x.as_str()).unwrap_or("");
            if !host.is_empty() && port > 0 {
                out.push(format!("{host}:{port}:{user}:{pass}"));
            }
        }
    }
    if out.is_empty() {
        return Err("webshare listesi boş (abonelik aktif mi?)".into());
    }
    Ok(out)
}

// ───────────────────────────── Enjeksiyon yardımcıları ─────────────────────────────

/// Parse "host:port:user:pass" or "host:port" or "http://..." into a valid proxy URL.
pub fn parse_proxy_entry(proxy_str: &str) -> Result<String, String> {
    let trimmed = proxy_str.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("socks5://") {
        return Ok(trimmed.to_string());
    }
    let parts: Vec<&str> = trimmed.splitn(4, ':').collect();
    match parts.len() {
        4 if !parts[0].is_empty() && parts[1].parse::<u16>().is_ok() => {
            if parts[2].is_empty() {
                Ok(format!("http://{}:{}", parts[0], parts[1]))
            } else {
                Ok(format!("http://{}:{}@{}:{}", parts[2], parts[3], parts[0], parts[1]))
            }
        }
        2 if !parts[0].is_empty() && parts[1].parse::<u16>().is_ok() => {
            Ok(format!("http://{}:{}", parts[0], parts[1]))
        }
        _ => Err(format!(
            "Invalid proxy entry '{trimmed}'. Expected format: host:port:user:pass or host:port"
        )),
    }
}

/// Build a reqwest Client with the next proxy attached.
/// STRICT FAIL-CLOSED: if proxy is configured, refuses to build a direct client.
pub async fn http_client(user_agent: &str, timeout_secs: u64) -> Result<reqwest::Client, String> {
    http_client_with_redirects(user_agent, timeout_secs, true).await
}

pub async fn http_client_with_redirects(
    user_agent: &str,
    timeout_secs: u64,
    follow_redirects: bool,
) -> Result<reqwest::Client, String> {
    let m = manager();
    m.rate_wait().await;

    let mut b = reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .danger_accept_invalid_certs(true);

    if !follow_redirects {
        b = b.redirect(reqwest::redirect::Policy::none());
    }

    if let Some(proxy_url) = m.next_proxy_url().await? {
        let pr = reqwest::Proxy::all(&proxy_url)
            .map_err(|e| format!("Invalid proxy URL (refusing direct connection): {e}"))?;
        b = b.proxy(pr);
    }
    b.build().map_err(|e| format!("HTTP client build failed: {e}"))
}

/// Return proxy URL for injecting into shell tools (`HTTP_PROXY`/`HTTPS_PROXY`),
/// enforcing strict fail-closed if proxy is configured.
pub async fn env_proxy_url() -> Result<Option<String>, String> {
    manager().next_proxy_url().await
}

/// Breaker check for one outbound request. Err → skip (caller returns note to model).
pub async fn precheck() -> Result<(), String> {
    let m = manager();
    m.breaker.check().await
}

pub async fn record_success() {
    manager().breaker.record_success().await;
}

pub async fn record_failure() {
    manager().breaker.record_failure().await;
}

/// Only for half-open probes: returns true if a probe slot is available.
pub async fn allow_probe() -> bool {
    manager().breaker.try_half_open().await
}

pub async fn stats() -> Value {
    let m = manager();
    let breaker_open = m.breaker.check().await.is_err();
    json!({
        "proxy_active": m.is_active(),
        "proxy_count": m.pool_len().await,
        "breaker_open": breaker_open,
    })
}

/// Feedback hooks — called after each tool call to feed the circuit breaker.
/// Parses the tool result JSON for HTTP failure signatures.
pub async fn post_run_command_feedback(res: &Result<String, String>) {
    match res {
        Err(_) => record_failure().await,
        Ok(s) => {
            // parse tool result JSON for network failure signatures
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                let timed_out = v.get("timed_out").and_then(|t| t.as_bool()).unwrap_or(false);
                let stdout = v.get("stdout").and_then(|o| o.as_str()).unwrap_or("");
                // curl exit_code 7 = connection refused/timeout
                let curl_fail = stdout.contains("exit_code\": 7")
                    || stdout.contains("STATUS: 000")
                    || (stdout.contains("HTTP:") && stdout.contains("HTTP:000"));
                if timed_out || curl_fail {
                    record_failure().await;
                } else if stdout.contains("STATUS: 200")
                    || stdout.contains("HTTP:200")
                    || stdout.contains("200 OK")
                {
                    record_success().await;
                }
            }
        }
    }
}

pub async fn post_fetch_feedback(res: &Result<String, String>) {
    match res {
        Err(e) => {
            // reqwest errors: connection refused / timeout / proxy dead
            let e = e.to_string();
            if e.contains("connection") || e.contains("timed out") || e.contains("deadline") {
                record_failure().await;
            }
        }
        Ok(s) => {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                match v.get("status").and_then(|x| x.as_u64()) {
                    Some(0) => record_failure().await,
                    Some(200..=399) => record_success().await,
                    Some(429) => record_failure().await, // rate limited
                    _ => {} // 4xx/5xx are real server responses, not connection failures
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_entries_correctly() {
        assert_eq!(
            parse_proxy_entry("1.2.3.4:8080:alice:secret").unwrap(),
            "http://alice:secret@1.2.3.4:8080"
        );
        assert_eq!(
            parse_proxy_entry("1.2.3.4:8080").unwrap(),
            "http://1.2.3.4:8080"
        );
        assert!(parse_proxy_entry("not-a-proxy").is_err());
    }

    #[tokio::test]
    async fn strict_fail_closed_when_proxy_configured_but_pool_empty() {
        let m = ProxyManager {
            breaker: Arc::new(CircuitBreaker::new()),
            pool: Mutex::new(Vec::new()),
            cursor: AtomicUsize::new(0),
            rate_limit_ms: 0,
            last_request: Mutex::new(std::time::Instant::now()),
            active: AtomicUsize::new(0),
            configured: AtomicBool::new(true),
        };
        let res = m.next_proxy_url().await;
        assert!(res.is_err(), "must refuse direct connection when proxy is configured");
    }

    #[tokio::test]
    async fn allows_direct_when_proxy_not_configured() {
        let m = ProxyManager {
            breaker: Arc::new(CircuitBreaker::new()),
            pool: Mutex::new(Vec::new()),
            cursor: AtomicUsize::new(0),
            rate_limit_ms: 0,
            last_request: Mutex::new(std::time::Instant::now()),
            active: AtomicUsize::new(0),
            configured: AtomicBool::new(false),
        };
        let res = m.next_proxy_url().await.unwrap();
        assert!(res.is_none(), "direct connection allowed when no proxy configured");
    }
}
