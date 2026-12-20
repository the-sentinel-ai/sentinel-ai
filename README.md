<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="static/sentinel-logo.svg" />
    <source media="(prefers-color-scheme: light)" srcset="static/sentinel-logo-dark.svg" />
    <img src="static/sentinel-logo.svg" alt="SENTINEL" height="48" />
  </picture>
</p>

<p align="center">
  <strong>Autonomous Desktop Security &amp; Reconnaissance Agent</strong><br/>
  Native Rust · Tauri v2 · Svelte 5 · Zero external tool dependencies
</p>

<p align="center">
  <a href="https://github.com/the-sentinel-ai/sentinel-ai/actions/workflows/ci.yml">
    <img src="https://github.com/the-sentinel-ai/sentinel-ai/actions/workflows/ci.yml/badge.svg" alt="CI" />
  </a>
  <a href="https://github.com/the-sentinel-ai/sentinel-ai/releases/latest">
    <img src="https://img.shields.io/github/v/release/the-sentinel-ai/sentinel-ai?label=release&color=6366f1" alt="Release" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-MIT-22c55e" alt="MIT License" />
  </a>
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri%20v2-orange" alt="Rust + Tauri v2" />
</p>

<p align="center">
  <a href="https://github.com/the-sentinel-ai/sentinel-ai/releases/latest">
    <strong>⬇ Download Latest Release (Windows · macOS · Linux)</strong>
  </a>
</p>

<p align="center">
  <img src="docs/preview.png" alt="Sentinel AI Desktop Preview" width="100%" />
</p>

---

## Why Sentinel?

Most AI security scripts are fragile Python wrappers around external CLI tools that burn tokens, hallucinate findings, and leak your direct IP when a proxy fails. **Sentinel** is a native desktop security workstation built from the ground up in Rust:

| Capability | Typical Chat / CLI Wrappers | **Sentinel AI** |
| :--- | :--- | :--- |
| **External Dependencies** | Requires Python, nmap, MCP servers | **Zero** — pure native Rust tools out of the box |
| **Tool Execution** | Serial, slow, fragile bash loops | **Parallel (`join_all`)** + OS-aware + Loop Guard |
| **Proxy Protection** | Silent fallback to your real IP | **Strict Fail-Closed** rotating proxy + circuit breaker |
| **Findings & Reports** | Buried in long chat logs | **Evidence-Gated Findings Board** + 1-click Markdown Report |
| **Stop / Cancellation** | Keeps burning tokens in background | **Instant TCP/SSE abort** + child process termination |
| **Session Persistence** | Loses tool outputs after restart | **Lossless `context.json`** + exact 1:1 timeline restore |

---

## Architecture

```mermaid
flowchart LR
    U[User Chat & Slash Commands] --> UI[Svelte 5 + Tauri v2 UI]
    UI <-->|Live SSE Deltas & Events| AG[Rust Autonomous Agent Loop]
    AG <-->|OpenAI-Compatible SSE| LLM[Any LLM Endpoint]
    AG -->|Parallel Execution| NT[Native Rust Security Toolkit]
    NT -->|Strict Fail-Closed| PX[Proxy Pool + Rate Limit + Circuit Breaker]
    AG --> ST[Lossless context.json · transcript.jsonl · findings.json]
```

---

## Native Rust Security Toolkit

Every tool runs natively in Rust (async Tokio), respects instant cancellation, and returns self-correcting error messages:

- **`http_request`** — Full HTTP(S) client (`GET/POST/PUT/PATCH/DELETE/OPTIONS/HEAD`), custom headers/body, and automatic HTML security header, form, script, and comment extraction.
- **`dir_probe`** — Concurrent path & sensitive-file discovery with automatic random-path **soft-404 calibration**.
- **`js_analyze`** — Extracts API routes (`/api/...`, `/v1/...`, `/graphql`), URLs, sourcemaps, and potential hardcoded keys/tokens.
- **`dns_lookup` & `port_scan`** — Native async DNS (`A/AAAA/CNAME/MX/TXT/NS`) and concurrent TCP port + banner grabbing.
- **`inspect_binary`** — Pure-Rust static inspector for ELF, PE/EXE/DLL, Mach-O, APK/ZIP, Android DEX, WASM, and SQLite (magic bytes, strings, URLs, IPs, routes, archive entries).
- **`report_finding`** — Evidence-gated vulnerability tracking (`Critical / High / Medium / Low / Info`) with PoC & remediation, exporting to clean Markdown reports.
- **`run_command`, `web_search`, `save_file`, `read_file`, `list_files`, `memory_*`, `transcript_*`** — Sandboxed workspace, OS-aware shell runner, and lossless transcript search.

---

## Getting Started

### Option 1: Download Prebuilt Binary
Grab the installer for Windows (`.exe`/`.msi`), macOS (`.dmg`), or Linux (`.AppImage`/`.deb`) from [GitHub Releases](https://github.com/the-sentinel-ai/sentinel-ai/releases/latest).

### Option 2: Build from Source
**Prerequisites:** [Node.js](https://nodejs.org/) (v18+) and [Rust](https://www.rust-lang.org/tools/install) (stable toolchain).

```bash
git clone https://github.com/the-sentinel-ai/sentinel-ai.git
cd sentinel-ai
npm install
npm run tauri dev
```

Build a production installer:
```bash
npm run tauri build
```

Run tests & type checks:
```bash
cargo test --manifest-path src-tauri/Cargo.toml
npm run check
```

---

## Configuration

Press `Ctrl+,` (or click the gear icon in the bottom-left) to configure:

- **API Key:** Stored locally in your OS app-data `config.json`, or via env vars (`SENTINEL_API_KEY`, `ROUTEWAY_API_KEY`, `OPENROUTER_API_KEY`, or `OPENAI_API_KEY`).
- **Endpoint URL & Model:** Works with any OpenAI-compatible Chat Completions API.
  - Recommended model: [`glm-5.3-flash-uncensored`](https://routeway.ai/models/glm-5.3-flash-uncensored)
- **Thinking Effort:** `Low`, `Medium` (default), or `High`.
- **Approval Policy:** `Autonomous`, `Ask on active / shell`, or `Ask on every tool`.
- **Rotating Proxy Pool (Optional):** Webshare token/download URL or multi-line `host:port:user:pass` list (strict fail-closed).

### Shortcuts & Slash Commands
- `Ctrl+K` — New task
- `Ctrl+,` — Open Settings
- `/new`, `/export`, `/folder`, `/settings` — Quick commands in chat

---

## Roadmap

- [ ] Scope Guard (allowlist domain/CIDR enforcement)
- [ ] Interactive HTTP Request/Response Inspector & `Copy as cURL`
- [ ] HTML / PDF & SARIF security report exports
- [ ] Custom security playbooks (OWASP API Top 10, Recon, Code Audit)
- [ ] Multi-provider presets (OpenRouter, Groq, DeepSeek, local Ollama)

---

## Responsible Use Disclaimer

Sentinel is built strictly for **authorized security testing, defensive auditing, and educational research**. Only test systems for which you have explicit written permission.

## License

[MIT](LICENSE)
