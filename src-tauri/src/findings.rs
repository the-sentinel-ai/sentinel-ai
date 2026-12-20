use crate::config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub title: String,
    pub severity: String, // critical | high | medium | low | info
    pub status: String,   // verified | suspected
    pub endpoint: String,
    pub evidence: String,
    pub poc: String,
    pub remediation: String,
    pub created_at: i64,
}

pub fn findings_path(session_id: &str) -> PathBuf {
    config::session_dir(session_id).join("findings.json")
}

pub fn load_findings(session_id: &str) -> Vec<Finding> {
    if session_id.is_empty() {
        return Vec::new();
    }
    std::fs::read_to_string(findings_path(session_id))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Finding>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_findings(session_id: &str, items: &[Finding]) -> Result<(), String> {
    if session_id.is_empty() {
        return Err("Session ID is empty.".into());
    }
    let path = findings_path(session_id);
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, raw).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Validate and record a structured security finding from the model.
/// Enforces evidence + valid severity so hallucinated or vague findings are rejected
/// with actionable guidance.
pub fn record_finding(session_id: &str, args: &Value) -> Result<Finding, String> {
    let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
    if title.is_empty() {
        return Err("Missing required parameter 'title'. Provide a concise vulnerability title (e.g. 'Exposed .env configuration file').".into());
    }

    let severity = args
        .get("severity")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if !matches!(severity.as_str(), "critical" | "high" | "medium" | "low" | "info") {
        return Err(format!(
            "Invalid 'severity' ('{severity}'). Must be one of: critical, high, medium, low, info."
        ));
    }

    let evidence = args.get("evidence").and_then(|v| v.as_str()).unwrap_or("").trim();
    if evidence.len() < 8 {
        return Err("Missing or too-short 'evidence'. You MUST include concrete raw proof (HTTP status/headers/body snippet or command output) — never report unverified claims.".into());
    }

    let endpoint = args.get("endpoint").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let poc = args.get("poc").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let remediation = args.get("remediation").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let status = match args.get("status").and_then(|v| v.as_str()).unwrap_or("verified").trim().to_lowercase().as_str() {
        "suspected" => "suspected".to_string(),
        _ => "verified".to_string(),
    };

    let mut list = load_findings(session_id);
    let finding = Finding {
        id: format!("f_{:x}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0) & 0xFFFF_FFFF),
        title: title.to_string(),
        severity,
        status,
        endpoint,
        evidence: evidence.to_string(),
        poc,
        remediation,
        created_at: chrono::Utc::now().timestamp(),
    };
    list.push(finding.clone());
    save_findings(session_id, &list)?;
    Ok(finding)
}

/// Generate a clean Markdown Pentest / Bug Bounty Report from session findings.
pub fn render_markdown_report(title: &str, scope: &str, findings: &[Finding]) -> String {
    let sev_rank = |s: &str| match s {
        "critical" => 0,
        "high" => 1,
        "medium" => 2,
        "low" => 3,
        _ => 4,
    };
    let mut sorted = findings.to_vec();
    sorted.sort_by_key(|f| sev_rank(&f.severity));

    let count = |sev: &str| sorted.iter().filter(|f| f.severity == sev).count();
    let mut out = format!(
        "# Security Assessment Report\n\n\
         - **Session:** {title}\n\
         - **Scope:** {scope}\n\
         - **Generated:** {}\n\
         - **Total Findings:** {} (Critical: {}, High: {}, Medium: {}, Low: {}, Info: {})\n\n\
         ## Summary Table\n\n\
         | # | Severity | Status | Title | Endpoint |\n\
         |---|----------|--------|-------|----------|\n",
        chrono::Utc::now().format("%Y-%m-%d %H:%M UTC"),
        sorted.len(),
        count("critical"),
        count("high"),
        count("medium"),
        count("low"),
        count("info"),
    );

    for (i, f) in sorted.iter().enumerate() {
        out.push_str(&format!(
            "| {} | **{}** | {} | {} | `{}` |\n",
            i + 1,
            f.severity.to_uppercase(),
            f.status,
            f.title.replace('|', "\\|"),
            f.endpoint.replace('|', "\\|")
        ));
    }

    out.push_str("\n---\n\n## Detailed Findings\n");
    for (i, f) in sorted.iter().enumerate() {
        out.push_str(&format!(
            "\n### {}. [{}] {}\n\n\
             - **Severity:** {}\n\
             - **Status:** {}\n\
             - **Endpoint / Target:** `{}`\n\n\
             #### Evidence\n```\n{}\n```\n",
            i + 1,
            f.severity.to_uppercase(),
            f.title,
            f.severity.to_uppercase(),
            f.status,
            f.endpoint,
            f.evidence
        ));
        if !f.poc.is_empty() {
            out.push_str(&format!("\n#### Proof of Concept (Reproduction)\n```\n{}\n```\n", f.poc));
        }
        if !f.remediation.is_empty() {
            out.push_str(&format!("\n#### Remediation\n{}\n", f.remediation));
        }
    }
    out
}

pub fn finding_to_value(f: &Finding) -> Value {
    json!({
        "id": f.id,
        "title": f.title,
        "severity": f.severity,
        "status": f.status,
        "endpoint": f.endpoint,
        "evidence": f.evidence,
        "poc": f.poc,
        "remediation": f.remediation,
        "created_at": f.created_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_severity_and_missing_evidence() {
        let err1 = record_finding("test_sess_invalid", &json!({ "title": "XSS", "severity": "extreme", "evidence": "alert(1) reflected" }));
        assert!(err1.is_err());
        assert!(err1.unwrap_err().contains("critical, high, medium, low, info"));

        let err2 = record_finding("test_sess_invalid", &json!({ "title": "XSS", "severity": "high", "evidence": "short" }));
        assert!(err2.is_err());
        assert!(err2.unwrap_err().contains("evidence"));
    }

    #[test]
    fn renders_sorted_markdown_report() {
        let items = vec![
            Finding {
                id: "1".into(),
                title: "Missing HSTS".into(),
                severity: "low".into(),
                status: "verified".into(),
                endpoint: "https://example.com".into(),
                evidence: "Strict-Transport-Security header absent".into(),
                poc: "curl -I https://example.com".into(),
                remediation: "Add HSTS header.".into(),
                created_at: 0,
            },
            Finding {
                id: "2".into(),
                title: "Exposed .env".into(),
                severity: "critical".into(),
                status: "verified".into(),
                endpoint: "https://example.com/.env".into(),
                evidence: "HTTP 200 DB_PASSWORD=secret".into(),
                poc: "curl https://example.com/.env".into(),
                remediation: "Block dotfile access in nginx.".into(),
                created_at: 0,
            },
        ];
        let md = render_markdown_report("Test", "example.com", &items);
        let crit_pos = md.find("Exposed .env").unwrap();
        let low_pos = md.find("Missing HSTS").unwrap();
        assert!(crit_pos < low_pos, "critical finding must sort before low");
    }
}
