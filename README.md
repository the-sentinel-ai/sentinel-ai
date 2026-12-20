<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="static/sentinel-logo.svg" />
    <source media="(prefers-color-scheme: light)" srcset="static/sentinel-logo-dark.svg" />
    <img src="static/sentinel-logo.svg" alt="SENTINEL" height="44" />
  </picture>
</p>

<p align="center">
  <strong>Autonomous Desktop Security &amp; Reconnaissance Agent</strong><br/>
  Built with Rust, Tauri v2, and Svelte 5 — zero external tool dependencies.
</p>

---

## Key Features

- **Chat-First Autonomous Workflow:** Describe any target, codebase, network, binary/APK, or security question directly in chat. Sentinel plans, executes independent tools in parallel, and adapts to errors automatically.
- **Native Rust Security Toolkit (Zero External Dependencies):**
  - `http_request` — Full HTTP(S) client with custom methods, headers, body, and automatic HTML security header/form/script extraction.
  - `dir_probe` — Concurrent path & sensitive-file discovery with automatic soft-404 calibration.
  - `js_analyze` — Extracts API routes, GraphQL endpoints, sourcemaps, and potential hardcoded secrets.
  - `dns_lookup` & `port_scan` — Native async DNS resolution and TCP port + banner scanning.
  - `inspect_binary` — Pure-Rust static inspector for ELF, PE/EXE/DLL, Mach-O, APK/ZIP, DEX, WASM, and SQLite.
  - `run_command`, `web_search`, `save_file`, `read_file`, `list_files`, `memory_*`, and `transcript_*`.
- **Evidence-Gated Findings & Pentest Reports:** Verified vulnerabilities recorded via `report_finding` appear live in the **Findings** panel and export as a structured Markdown report in one click.
- **Real-Time Reasoning & Lossless Context:** Collapsible `Thought for Xs` blocks, instant **Stop** cancellation (closes in-flight HTTP streams with zero wasted tokens), and atomic `context.json` persistence so sessions resume identically across restarts.
- **Strict Fail-Closed Proxy Pool:** Optional rotating proxy layer with rate limiting and circuit breaker; refuses direct connections whenever proxies are configured.

---

## Getting Started

### Prerequisites
- [Node.js](https://nodejs.org/) (v18+)
- [Rust](https://www.rust-lang.org/tools/install) (stable toolchain)

### Development
```bash
npm install
npm run tauri dev
```

### Production Build
```bash
npm run tauri build
```

### Tests
```bash
cargo test --manifest-path src-tauri/Cargo.toml
npm run check
```

---

## Configuration

Press `Ctrl+,` (or click the gear icon in the bottom-left) to configure:

- **API Key:** Stored locally in your OS application data directory (`config.json`), or provided via environment variables (`SENTINEL_API_KEY`, `ROUTEWAY_API_KEY`, `OPENROUTER_API_KEY`, or `OPENAI_API_KEY`).
- **Endpoint URL & Model:** Works with any OpenAI-compatible Chat Completions endpoint.
  - Recommended model: [`glm-5.3-flash-uncensored`](https://routeway.ai/models/glm-5.3-flash-uncensored)
- **Thinking Effort:** `Low`, `Medium` (default), or `High`.
- **Approval Policy:** `Autonomous`, `Ask on active / shell`, or `Ask on every tool`.
- **Rotating Proxy Pool (Optional):** Webshare token/download URL or manual `host:port:user:pass` list (strict fail-closed).

### Shortcuts & Slash Commands
- `Ctrl+K` — New task
- `Ctrl+,` — Open Settings
- `/new`, `/export`, `/folder`, `/settings` — Quick chat commands

---

## Responsible Use Disclaimer

Sentinel is built strictly for **authorized security testing, defensive auditing, and educational research**. Only test systems for which you have explicit written permission.

## License

[MIT](LICENSE)
