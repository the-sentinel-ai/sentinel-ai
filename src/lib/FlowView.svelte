<script lang="ts">
  import {
    ArrowDown,
    Brain,
    Check,
    ChevronRight,
    Copy,
    Cpu,
    ExternalLink,
    FileCode2,
    FileText,
    Folder,
    Globe,
    Loader2,
    Radar,
    Search,
    ShieldAlert,
    Sparkles,
    Terminal,
    Wrench,
    X,
    Zap,
  } from '@lucide/svelte';
  import SentinelLogo from './SentinelLogo.svelte';
  import type { PendingApproval, TimelineItem } from './types';

  let {
    items,
    running,
    stopping = false,
    workingLabel = 'Thinking',
    pendingApproval = null,
    onApprove,
    onPreset,
    onOpenFile,
  }: {
    items: TimelineItem[];
    running: boolean;
    stopping?: boolean;
    workingLabel?: string;
    pendingApproval?: PendingApproval | null;
    onApprove?: (requestId: string, approved: boolean) => void;
    onPreset?: (directive: string) => void;
    onOpenFile?: (path: string) => void;
  } = $props();

  const presets = [
    {
      kind: 'web' as const,
      title: 'Web & API Surface Recon',
      desc: 'Map endpoints, security headers, JS bundles, and client-side exposure.',
      prompt: 'Perform comprehensive web and API reconnaissance on https://example.com: identify the tech stack, security headers, JS endpoints, and potential misconfigurations.',
    },
    {
      kind: 'net' as const,
      title: 'Network & Port Analysis',
      desc: 'Inspect open ports, service banners, DNS records, and host exposure.',
      prompt: 'Analyze open ports, service banners, DNS records, and configuration risks for: ',
    },
    {
      kind: 'bin' as const,
      title: 'Binary & APK Static Analysis',
      desc: 'Inspect ELF/PE/Mach-O/APK files for strings, URLs, routes, and secrets.',
      prompt: 'Perform static binary/package analysis (format, strings, embedded URLs, endpoints, secrets) on: ',
    },
    {
      kind: 'osint' as const,
      title: 'Code Audit & OSINT',
      desc: 'Review a local codebase for vulnerabilities or run targeted OSINT.',
      prompt: 'Run a security audit / OSINT investigation and summarize verified findings for: ',
    },
  ];

  let expandedTools = $state<Record<string, boolean>>({});
  let expandedThinking = $state<Record<string, boolean>>({});
  let copiedId = $state<string | null>(null);
  let flowEl = $state<HTMLElement | null>(null);
  let stickToBottom = $state(true);
  let dotCount = $state(1);
  let nowTick = $state(Date.now());

  $effect(() => {
    if (!running) return;
    const t1 = setInterval(() => {
      dotCount = (dotCount + 1) % 4;
    }, 420);
    const t2 = setInterval(() => {
      nowTick = Date.now();
    }, 1000);
    return () => {
      clearInterval(t1);
      clearInterval(t2);
    };
  });

  function hasActiveSelection(): boolean {
    const sel = window.getSelection();
    return Boolean(sel && sel.toString().length > 0);
  }

  function handleScroll() {
    if (!flowEl) return;
    const gap = flowEl.scrollHeight - flowEl.scrollTop - flowEl.clientHeight;
    stickToBottom = gap < 90;
  }

  function scrollToBottom() {
    if (!flowEl) return;
    stickToBottom = true;
    flowEl.scrollTo({ top: flowEl.scrollHeight, behavior: 'smooth' });
  }

  $effect(() => {
    const _len = items.length;
    const last = items[_len - 1];
    const _tail =
      last && (last.type === 'assistant' || last.type === 'thinking') ? last.text.length : 0;
    const _ap = pendingApproval?.request_id;
    void _len;
    void _tail;
    void _ap;
    // Never yank the scroll position while the user is selecting text to copy.
    if (flowEl && stickToBottom && !hasActiveSelection()) {
      flowEl.scrollTop = flowEl.scrollHeight;
    }
  });

  function toggleTool(id: string) {
    expandedTools = { ...expandedTools, [id]: !expandedTools[id] };
  }

  function toggleThinking(id: string, currentlyOpen: boolean) {
    expandedThinking = { ...expandedThinking, [id]: !currentlyOpen };
  }

  function isThinkingOpen(item: Extract<TimelineItem, { type: 'thinking' }>): boolean {
    if (item.id in expandedThinking) return expandedThinking[item.id];
    // Open while actively streaming; auto-collapses when finished (Claude Code / Cursor style).
    return item.streaming;
  }

  async function copyText(id: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copiedId = id;
      setTimeout(() => {
        if (copiedId === id) copiedId = null;
      }, 1500);
    } catch {}
  }

  function prettyJson(raw: string): string {
    try {
      return JSON.stringify(JSON.parse(raw), null, 2);
    } catch {
      return raw;
    }
  }

  function formatToolResult(name: string, raw: string): string {
    if (!raw) return '(empty output)';
    try {
      const obj = JSON.parse(raw);
      if (name === 'run_command' && obj && typeof obj === 'object') {
        const parts: string[] = [];
        if (typeof obj.exit_code === 'number')
          parts.push(`exit_code: ${obj.exit_code}${obj.timed_out ? ' (TIMEOUT)' : ''}`);
        if (obj.stdout) parts.push(`── stdout ──\n${obj.stdout}`);
        if (obj.stderr) parts.push(`── stderr ──\n${obj.stderr}`);
        if (obj.note) parts.push(`── note ──\n${obj.note}`);
        return parts.join('\n\n') || raw;
      }
      if ((name === 'http_request' || name === 'fetch_webpage') && obj && typeof obj === 'object') {
        const parts: string[] = [];
        parts.push(`${obj.method || 'GET'} HTTP ${obj.status ?? '?'} · ${obj.content_type || 'unknown'} · ${obj.body_bytes ?? 0}B`);
        if (obj.note) parts.push(obj.note);
        if (obj.html_analysis) parts.push(`── html security summary ──\n${JSON.stringify(obj.html_analysis, null, 2)}`);
        if (Array.isArray(obj.headers) && obj.headers.length > 0) {
          parts.push(`── headers ──\n${obj.headers.slice(0, 15).join('\n')}`);
        }
        if (obj.body) parts.push(`── body ──\n${obj.body}`);
        return parts.join('\n\n');
      }
      return JSON.stringify(obj, null, 2);
    } catch {
      return raw;
    }
  }

  type ToolKind = 'terminal' | 'web' | 'search' | 'memory' | 'file' | 'folder' | 'schema' | 'transcript' | 'mcp';

  function toolMeta(name: string, argsRaw: string): { kind: ToolKind; label: string; preview: string; fileRef?: string } {
    let args: Record<string, unknown> = {};
    try {
      const p = JSON.parse(argsRaw);
      if (p && typeof p === 'object') args = p;
    } catch {}

    const str = (k: string) => (typeof args[k] === 'string' ? (args[k] as string) : '');
    const clip = (s: string, n = 88) => (s.length > n ? s.slice(0, n) + '…' : s);

    if (name === 'run_command') return { kind: 'terminal', label: 'Run command', preview: clip(str('command') || argsRaw) };
    if (name === 'http_request' || name === 'fetch_webpage') {
      const m = str('method').toUpperCase();
      return { kind: 'web', label: m && m !== 'GET' ? `HTTP ${m}` : 'HTTP request', preview: clip(str('url')) };
    }
    if (name === 'dir_probe') return { kind: 'search', label: 'Dir probe', preview: clip(str('base_url')) };
    if (name === 'js_analyze') return { kind: 'transcript', label: 'JS analyze', preview: clip(str('url') || str('path')) };
    if (name === 'dns_lookup') return { kind: 'web', label: 'DNS lookup', preview: clip(str('domain')) };
    if (name === 'port_scan') return { kind: 'mcp', label: 'Port scan', preview: clip(str('host')) };
    if (name === 'inspect_binary') return { kind: 'transcript', label: 'Inspect binary', preview: clip(str('path')) };
    if (name === 'report_finding') return { kind: 'schema', label: 'Report finding', preview: clip(str('title')) };
    if (name === 'web_search') return { kind: 'search', label: 'Web search', preview: clip(str('query')) };
    if (name === 'memory_write' || name === 'memory_overwrite') {
      const f = str('file');
      return {
        kind: 'memory',
        label: 'Save note',
        preview: clip(f),
        fileRef: f && !f.startsWith('global/') ? `notes/${f.replace(/^target\//, '')}` : undefined,
      };
    }
    if (name === 'memory_read') return { kind: 'memory', label: 'Read note', preview: clip(str('file')) };
    if (name === 'memory_search') return { kind: 'memory', label: 'Search notes', preview: clip(str('pattern')) };
    if (name === 'memory_list') return { kind: 'memory', label: 'List notes', preview: '' };
    if (name === 'save_file') {
      const p = str('path');
      return { kind: 'file', label: 'Save file', preview: clip(p), fileRef: p || undefined };
    }
    if (name === 'read_file') return { kind: 'file', label: 'Read file', preview: clip(str('path')) };
    if (name === 'list_files') return { kind: 'folder', label: 'List files', preview: clip(str('subpath') || '.') };
    if (name.startsWith('transcript_')) return { kind: 'transcript', label: name, preview: clip(str('pattern')) };

    const firstVal =
      str('url') || str('target') || str('path') || str('query') || str('name') || str('selector') || '';
    return {
      kind: 'mcp',
      label: name,
      preview: firstVal ? clip(firstVal) : clip(argsRaw === '{}' ? '' : argsRaw, 70),
    };
  }

  function formatDuration(ms?: number, startedAt?: number, isRunning?: boolean): string {
    if (isRunning && startedAt) {
      const s = Math.max(0, Math.floor((nowTick - startedAt) / 1000));
      return `${s}s`;
    }
    if (ms === undefined) return '';
    if (ms < 1000) return `${ms}ms`;
    return `${(ms / 1000).toFixed(1)}s`;
  }

  function escapeHtml(s: string): string {
    return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function renderMarkdown(raw: string): string {
    const blocks: string[] = [];
    const withPlaceholders = raw.replace(/```([a-zA-Z0-9_-]*)\n([\s\S]*?)```/g, (_m, lang, code) => {
      const idx = blocks.length;
      const langTag = lang ? `<span class="code-lang">${escapeHtml(lang)}</span>` : '';
      blocks.push(`<pre class="md-pre">${langTag}<code>${escapeHtml(code.trimEnd())}</code></pre>`);
      return `\u0000BLOCK_${idx}\u0000`;
    });

    let html = escapeHtml(withPlaceholders);
    html = html.replace(/`([^`\n]+)`/g, '<code class="md-code">$1</code>');
    html = html.replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
    html = html.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>');
    html = html.replace(/^### (.+)$/gm, '<h4 class="md-h">$1</h4>');
    html = html.replace(/^## (.+)$/gm, '<h3 class="md-h">$1</h3>');
    html = html.replace(/^# (.+)$/gm, '<h2 class="md-h">$1</h2>');
    html = html.replace(/^&gt; (.+)$/gm, '<div class="md-quote">$1</div>');
    html = html.replace(/^(\d+)\. (.+)$/gm, '<div class="md-li"><span class="md-num">$1.</span><span>$2</span></div>');
    html = html.replace(/^[•\-*] (.+)$/gm, '<div class="md-li"><span class="md-bullet">•</span><span>$1</span></div>');
    html = html.replace(/^---$/gm, '<hr class="md-hr"/>');
    html = html.replace(/\n\n+/g, '<div class="md-gap"></div>');
    html = html.replace(/\n/g, '<br/>');

    html = html.replace(/\u0000BLOCK_(\d+)\u0000/g, (_m, idx) => blocks[Number(idx)] ?? '');
    return html;
  }

  /**
   * Split text into stable paragraph blocks outside fenced code blocks so that
   * while an assistant message is streaming, completed paragraphs stay frozen in
   * the DOM and text selection/copying is never disrupted.
   */
  function splitStableBlocks(raw: string): string[] {
    const out: string[] = [];
    let cur = '';
    let inFence = false;
    const lines = raw.split('\n');
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (line.trimStart().startsWith('```')) {
        inFence = !inFence;
      }
      if (!inFence && line.trim() === '' && cur.trim() !== '') {
        out.push(cur);
        cur = '';
      } else {
        cur = cur ? `${cur}\n${line}` : line;
      }
    }
    if (cur) out.push(cur);
    return out;
  }
</script>

{#if items.length === 0 && !running}
  <div class="empty">
    <div class="empty-glow"></div>
    <div class="empty-logo">
      <SentinelLogo height={30} />
    </div>
    <div class="empty-sub">Autonomous Security Agent</div>
    <p>
      Describe any target, binary, codebase, network, or security question directly in chat.
      Sentinel plans, executes tools, and saves artifacts automatically.
    </p>

    <div class="preset-grid">
      {#each presets as p}
        <button class="preset-card" onclick={() => onPreset?.(p.prompt)}>
          <div class="preset-top">
            <span class="preset-icon">
              {#if p.kind === 'web'}<Globe size={15} />
              {:else if p.kind === 'net'}<Radar size={15} />
              {:else if p.kind === 'bin'}<Cpu size={15} />
              {:else}<FileCode2 size={15} />
              {/if}
            </span>
            <span class="preset-title">{p.title}</span>
          </div>
          <div class="preset-desc">{p.desc}</div>
        </button>
      {/each}
    </div>
  </div>
{:else}
  <div class="flow-wrap">
    <div class="flow" bind:this={flowEl} onscroll={handleScroll}>
      <div class="flow-inner">
        {#each items as item (item.id)}
          {#if item.type === 'user'}
            <div class="msg-user">
              <div class="msg-user-bubble">{item.text}</div>
            </div>

          {:else if item.type === 'thinking'}
            {@const open = isThinkingOpen(item)}
            {@const dur = formatDuration(item.durationMs, item.startedAt, item.streaming)}
            <div class="think-block" class:open={open} class:live={item.streaming}>
              <button class="think-head" onclick={() => toggleThinking(item.id, open)}>
                <span class="think-ic">
                  {#if item.streaming}
                    <Loader2 size={13} class="spin-ic" />
                  {:else}
                    <Sparkles size={13} />
                  {/if}
                </span>
                <span class="think-label">
                  {item.streaming ? `Thinking (${dur})` : `Thought for ${dur || '<1s'}`}
                </span>
                <span class="chev" class:rot={open}><ChevronRight size={13} /></span>
              </button>
              {#if open}
                <div class="think-body">{item.text}</div>
              {/if}
            </div>

          {:else if item.type === 'assistant'}
            {@const blocks = splitStableBlocks(item.text)}
            <div class="msg-assistant">
              <div class="md-body">
                {#each blocks as block, idx (idx)}
                  <div class="md-block">
                    {@html renderMarkdown(block)}
                    {#if item.streaming && idx === blocks.length - 1}<span class="caret"></span>{/if}
                  </div>
                {/each}
              </div>
              {#if item.text.trim()}
                <div class="msg-actions">
                  <button class="act-btn" onclick={() => copyText(item.id, item.text)}>
                    {#if copiedId === item.id}
                      <Check size={12} /> <span>Copied</span>
                    {:else}
                      <Copy size={12} /> <span>Copy</span>
                    {/if}
                  </button>
                </div>
              {/if}
            </div>

          {:else if item.type === 'tool'}
            {@const meta = toolMeta(item.name, item.args)}
            {@const isOpen = !!expandedTools[item.id]}
            <div
              class="tool-row"
              class:open={isOpen}
              class:error={item.status === 'error'}
              class:running={item.status === 'running'}
            >
              <div class="tool-bar">
                <button class="tool-head" onclick={() => toggleTool(item.id)}>
                  <span class="tool-status">
                    {#if item.status === 'running'}
                      <Loader2 size={13} class="spin-ic" />
                    {:else if item.status === 'ok'}
                      <Check size={13} class="st-ok" />
                    {:else}
                      <X size={13} class="st-err" />
                    {/if}
                  </span>
                  <span class="tool-icon">
                    {#if meta.kind === 'terminal'}<Terminal size={13} />
                    {:else if meta.kind === 'web'}<Globe size={13} />
                    {:else if meta.kind === 'search'}<Search size={13} />
                    {:else if meta.kind === 'memory'}<Brain size={13} />
                    {:else if meta.kind === 'file'}<FileText size={13} />
                    {:else if meta.kind === 'folder'}<Folder size={13} />
                    {:else if meta.kind === 'schema'}<Wrench size={13} />
                    {:else if meta.kind === 'transcript'}<FileCode2 size={13} />
                    {:else}<Zap size={13} />
                    {/if}
                  </span>
                  <span class="tool-name">{meta.label}</span>
                  {#if item.aggressive}
                    <span class="pill warn">AGGRESSIVE</span>
                  {/if}
                  {#if meta.preview}
                    <span class="tool-preview">{meta.preview}</span>
                  {/if}
                  <span class="tool-right">
                    <span class="tool-dur">{formatDuration(item.durationMs, item.startedAt, item.status === 'running')}</span>
                    <span class="chev" class:rot={isOpen}><ChevronRight size={13} /></span>
                  </span>
                </button>
                {#if meta.fileRef && item.status === 'ok'}
                  <button
                    class="open-file-btn"
                    title="Preview file"
                    onclick={() => onOpenFile?.(meta.fileRef!)}
                  >
                    <ExternalLink size={12} />
                  </button>
                {/if}
              </div>
              {#if isOpen}
                <div class="tool-detail">
                  {#if item.args && item.args !== '{}'}
                    <div class="detail-sec">
                      <div class="detail-head">
                        <span class="detail-lbl">Arguments</span>
                      </div>
                      <pre class="detail-pre args">{prettyJson(item.args)}</pre>
                    </div>
                  {/if}
                  {#if item.result !== undefined}
                    <div class="detail-sec">
                      <div class="detail-head">
                        <span class="detail-lbl">Output</span>
                        <button class="copy-mini" onclick={() => copyText(item.id + '_out', item.result || '')}>
                          {#if copiedId === item.id + '_out'}<Check size={11} />{:else}<Copy size={11} />{/if}
                          <span>{copiedId === item.id + '_out' ? 'Copied' : 'Copy'}</span>
                        </button>
                      </div>
                      <pre class="detail-pre">{formatToolResult(item.name, item.result)}</pre>
                    </div>
                  {:else if item.status === 'running'}
                    <div class="detail-sec">
                      <span class="detail-lbl">Running…</span>
                    </div>
                  {/if}
                </div>
              {/if}
            </div>

          {:else if item.type === 'status'}
            <div
              class="status-pill"
              class:err={item.level === 'error'}
              class:warn={item.level === 'warn'}
              class:done={item.level === 'done'}
            >
              <span class="status-dot"></span>
              <span>{item.message}</span>
            </div>
          {/if}
        {/each}

        {#if pendingApproval}
          <div class="approval-card">
            <div class="ap-head">
              <ShieldAlert size={15} />
              <span>Approval Required:</span>
              <code>{pendingApproval.name}</code>
            </div>
            <pre class="ap-args">{prettyJson(pendingApproval.args)}</pre>
            <div class="ap-actions">
              <button class="ap-btn approve" onclick={() => onApprove?.(pendingApproval!.request_id, true)}>
                <Check size={14} /> Approve
              </button>
              <button class="ap-btn reject" onclick={() => onApprove?.(pendingApproval!.request_id, false)}>
                <X size={14} /> Reject
              </button>
            </div>
          </div>
        {/if}

        {#if running}
          <div class="working-bar">
            <span class="working-pulse"></span>
            <span class="working-text">{stopping ? 'Stopping' : workingLabel}</span>
            <span class="working-dots">{'.'.repeat(dotCount)}</span>
          </div>
        {/if}
      </div>
    </div>

    {#if !stickToBottom}
      <button class="scroll-btn" onclick={scrollToBottom} title="Scroll to bottom">
        <ArrowDown size={13} />
        <span>Jump to latest</span>
      </button>
    {/if}
  </div>
{/if}

<style>
  .empty {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 32px 24px;
    text-align: center;
    color: var(--muted);
    overflow-y: auto;
  }
  .empty-glow {
    position: absolute;
    width: 440px;
    height: 220px;
    background: radial-gradient(circle, rgba(99, 102, 241, 0.14), transparent 70%);
    pointer-events: none;
    top: 16%;
  }
  .empty-logo {
    position: relative;
    color: #f4f6fa;
    margin-bottom: 10px;
  }
  .empty-sub {
    position: relative;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: #a5b4fc;
    margin-bottom: 14px;
  }
  .empty p {
    position: relative;
    font-size: 13.5px;
    line-height: 1.65;
    max-width: 520px;
    margin: 0 0 26px;
  }
  .preset-grid {
    position: relative;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
    width: 100%;
    max-width: 680px;
  }
  .preset-card {
    text-align: left;
    padding: 13px 15px;
    border-radius: 12px;
    background: var(--panel);
    border: 1px solid var(--border);
    cursor: pointer;
    transition: border-color 0.15s, background 0.15s, transform 0.12s;
  }
  .preset-card:hover {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    background: var(--panel2);
    transform: translateY(-1px);
  }
  .preset-top { display: flex; align-items: center; gap: 8px; margin-bottom: 5px; }
  .preset-icon { color: #a5b4fc; display: inline-flex; align-items: center; justify-content: center; }
  .preset-title { font-size: 13px; font-weight: 600; color: var(--fg); }
  .preset-desc { font-size: 11.5px; color: var(--muted); line-height: 1.45; }

  .flow-wrap { position: relative; flex: 1; display: flex; flex-direction: column; min-height: 0; }
  .flow { flex: 1; overflow-y: auto; padding: 20px 24px 32px; min-height: 0; }
  .flow-inner { max-width: 820px; margin: 0 auto; display: flex; flex-direction: column; gap: 10px; }
  .scroll-btn {
    position: absolute;
    bottom: 14px;
    left: 50%;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 14px;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: rgba(21, 23, 28, 0.92);
    backdrop-filter: blur(8px);
    color: var(--fg);
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
  }
  .scroll-btn:hover { border-color: var(--accent); }

  /* User Prompt Card */
  .msg-user { padding: 6px 0 4px; }
  .msg-user-bubble {
    background: var(--user-bg);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 13px 18px;
    color: var(--fg);
    font-size: 13.5px;
    font-weight: 500;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }

  /* Collapsible Thinking Block (Claude Code / Cursor style) */
  .think-block {
    border-left: 2px solid rgba(167, 139, 250, 0.35);
    padding-left: 10px;
    margin: 2px 0;
  }
  .think-block.live { border-left-color: var(--purple); }
  .think-head {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: none;
    border: none;
    color: var(--muted);
    font-size: 12px;
    font-weight: 500;
    padding: 3px 0;
    cursor: pointer;
  }
  .think-head:hover { color: var(--fg); }
  .think-ic { display: inline-flex; color: var(--purple); }
  .think-ic :global(.spin-ic) { animation: spin 0.9s linear infinite; }
  .think-body {
    margin-top: 6px;
    padding: 8px 12px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.025);
    border: 1px solid var(--border);
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.6;
    white-space: pre-wrap;
    word-break: break-word;
    max-height: 260px;
    overflow-y: auto;
    user-select: text;
  }

  /* Assistant prose */
  .msg-assistant { padding: 4px 4px 2px; color: var(--fg); user-select: text; }
  .md-block + .md-block { margin-top: 8px; }
  .msg-actions { display: flex; gap: 6px; margin-top: 6px; opacity: 0; transition: opacity 0.15s; }
  .msg-assistant:hover .msg-actions { opacity: 1; }
  .act-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: none;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--muted);
    font-size: 11px;
    padding: 3px 8px;
    cursor: pointer;
  }
  .act-btn:hover { color: var(--fg); border-color: var(--accent); }

  .md-body { font-size: 13.5px; line-height: 1.7; word-break: break-word; user-select: text; }
  .md-body :global(.md-h) { margin: 12px 0 6px; font-weight: 600; color: #fff; }
  .md-body :global(h2.md-h) { font-size: 16px; }
  .md-body :global(h3.md-h) { font-size: 14.5px; }
  .md-body :global(h4.md-h) { font-size: 13.5px; }
  .md-body :global(.md-gap) { height: 8px; }
  .md-body :global(.md-hr) { border: none; border-top: 1px solid var(--border); margin: 12px 0; }
  .md-body :global(.md-quote) {
    border-left: 3px solid var(--accent);
    padding: 4px 12px;
    margin: 6px 0;
    color: var(--muted);
    background: rgba(255, 255, 255, 0.02);
    border-radius: 0 6px 6px 0;
  }
  .md-body :global(.md-li) { display: flex; gap: 8px; margin: 2px 0; padding-left: 4px; }
  .md-body :global(.md-bullet),
  .md-body :global(.md-num) { color: var(--accent); font-weight: 600; }
  .md-body :global(.md-code) {
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 12px;
    padding: 1px 6px;
    border-radius: 5px;
    background: rgba(255, 255, 255, 0.07);
    color: #c4b5fd;
  }
  .md-body :global(.md-pre) {
    position: relative;
    margin: 8px 0;
    padding: 12px 14px;
    border-radius: 9px;
    background: #0b0c10;
    border: 1px solid var(--border);
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 12px;
    line-height: 1.5;
    overflow-x: auto;
    color: #d4d4d8;
    user-select: text;
  }
  .md-body :global(.code-lang) {
    position: absolute;
    top: 6px;
    right: 10px;
    font-size: 10px;
    color: var(--muted);
    text-transform: uppercase;
  }
  .caret {
    display: inline-block;
    width: 7px;
    height: 14px;
    background: var(--accent);
    vertical-align: -2px;
    margin-left: 2px;
    animation: blink 0.9s infinite;
  }
  @keyframes blink { 0%, 50% { opacity: 1; } 51%, 100% { opacity: 0; } }

  /* Single-line collapsible Tool Row */
  .tool-row {
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
    overflow: hidden;
    transition: border-color 0.15s;
  }
  .tool-row:hover { border-color: rgba(255, 255, 255, 0.14); }
  .tool-row.running { border-color: color-mix(in srgb, var(--accent) 45%, transparent); }
  .tool-row.error { border-color: color-mix(in srgb, var(--red) 45%, transparent); }
  .tool-bar { display: flex; align-items: center; }
  .tool-head {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    background: none;
    border: none;
    color: var(--fg);
    font-size: 12.5px;
    cursor: pointer;
    text-align: left;
  }
  .open-file-btn {
    background: none;
    border: none;
    border-left: 1px solid var(--border);
    color: var(--muted);
    padding: 8px 10px;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }
  .open-file-btn:hover { color: #a5b4fc; background: rgba(255, 255, 255, 0.03); }

  .tool-status { width: 16px; display: flex; align-items: center; justify-content: center; flex-shrink: 0; }
  .tool-status :global(.spin-ic) { color: var(--accent); animation: spin 0.9s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .tool-status :global(.st-ok) { color: var(--green); }
  .tool-status :global(.st-err) { color: var(--red); }
  .tool-icon { color: var(--muted); display: inline-flex; align-items: center; flex-shrink: 0; }
  .tool-name { font-weight: 600; color: var(--fg); flex-shrink: 0; }
  .tool-preview {
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 11.5px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
    min-width: 0;
  }
  .tool-right { display: flex; align-items: center; gap: 6px; margin-left: auto; flex-shrink: 0; }
  .tool-dur { font-size: 11px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .chev { color: var(--muted); display: inline-flex; transition: transform 0.15s; }
  .chev.rot { transform: rotate(90deg); }
  .pill.warn {
    font-size: 9px;
    font-weight: 700;
    padding: 2px 6px;
    border-radius: 4px;
    background: color-mix(in srgb, var(--warn) 18%, transparent);
    color: var(--warn);
    flex-shrink: 0;
  }

  .tool-detail {
    border-top: 1px solid var(--border);
    background: #0c0d11;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .detail-head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 4px; }
  .detail-lbl { font-size: 10px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }
  .copy-mini {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: none;
    border: 1px solid var(--border);
    border-radius: 5px;
    color: var(--muted);
    font-size: 10.5px;
    padding: 2px 7px;
    cursor: pointer;
  }
  .copy-mini:hover { color: var(--fg); border-color: var(--accent); }
  .detail-pre {
    margin: 0;
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 11.5px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    max-height: 300px;
    overflow-y: auto;
    color: #d4d4d8;
    user-select: text;
  }
  .detail-pre.args { color: #93c5fd; max-height: 160px; }

  /* Compact status pill */
  .status-pill {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--muted);
    padding: 4px 2px;
    user-select: text;
  }
  .status-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--muted); flex-shrink: 0; }
  .status-pill.done { color: var(--green); }
  .status-pill.done .status-dot { background: var(--green); }
  .status-pill.warn { color: var(--warn); }
  .status-pill.warn .status-dot { background: var(--warn); }
  .status-pill.err {
    color: #fca5a5;
    background: color-mix(in srgb, var(--red) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--red) 30%, transparent);
    padding: 8px 12px;
    border-radius: 8px;
  }
  .status-pill.err .status-dot { background: var(--red); }

  /* Inline Approval Card */
  .approval-card {
    border: 1px solid color-mix(in srgb, var(--warn) 50%, transparent);
    background: color-mix(in srgb, var(--warn) 8%, var(--panel));
    border-radius: 10px;
    overflow: hidden;
  }
  .ap-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px;
    font-size: 13px;
    font-weight: 600;
    color: var(--warn);
    border-bottom: 1px solid var(--border);
  }
  .ap-head code { color: var(--fg); font-family: 'Cascadia Code', Consolas, monospace; }
  .ap-args {
    margin: 0;
    padding: 10px 14px;
    font-size: 11.5px;
    font-family: 'Cascadia Code', Consolas, monospace;
    max-height: 200px;
    overflow: auto;
    color: #93c5fd;
    white-space: pre-wrap;
    user-select: text;
  }
  .ap-actions { display: flex; gap: 8px; padding: 10px 14px; border-top: 1px solid var(--border); }
  .ap-btn {
    flex: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 8px 12px;
    border-radius: 8px;
    border: none;
    cursor: pointer;
    font-weight: 600;
    font-size: 12.5px;
  }
  .ap-btn.approve { background: var(--green); color: #05130a; }
  .ap-btn.reject {
    background: color-mix(in srgb, var(--red) 16%, transparent);
    color: #fca5a5;
    border: 1px solid color-mix(in srgb, var(--red) 35%, transparent);
  }

  /* Working Indicator */
  .working-bar { display: inline-flex; align-items: center; gap: 8px; padding: 6px 2px; font-size: 12.5px; color: var(--muted); }
  .working-pulse {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: wpulse 1.3s ease-in-out infinite;
  }
  @keyframes wpulse { 0%, 100% { opacity: 1; transform: scale(1); } 50% { opacity: 0.35; transform: scale(0.8); } }
  .working-dots { display: inline-block; width: 18px; text-align: left; font-weight: 600; letter-spacing: 1px; }
</style>
