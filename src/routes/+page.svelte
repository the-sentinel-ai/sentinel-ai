<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import {
    AlertTriangle,
    ArrowRight,
    ArrowUp,
    ChevronDown,
    ChevronRight,
    FileCode2,
    FileDown,
    FileText,
    FolderOpen,
    KeyRound,
    PanelLeft,
    Pencil,
    Plus,
    Search,
    Settings,
    ShieldCheck,
    SlidersHorizontal,
    Square,
    Trash2,
    X,
  } from '@lucide/svelte';
  import FlowView from '../lib/FlowView.svelte';
  import FilePreviewPanel from '../lib/FilePreviewPanel.svelte';
  import SentinelLogo from '../lib/SentinelLogo.svelte';
  import SettingsModal from '../lib/SettingsModal.svelte';
  import type {
    AgentEvt,
    AppSettings,
    Finding,
    PendingApproval,
    SessionRow,
    TimelineItem,
    WorkspaceFile,
  } from '../lib/types';

  let scope = $state('general');
  let activeTitle = $state('');
  let composerText = $state('');
  let composerEl = $state<HTMLTextAreaElement | null>(null);
  let approvalMode = $state('auto');
  let reasoningEffort = $state('medium');
  let running = $state(false);
  let stopping = $state(false);
  let items = $state<TimelineItem[]>([]);
  let usageTokens = $state(0);
  let sessionId = $state('');
  let errorMsg = $state('');
  let workingLabel = $state('Starting');

  // Settings & status
  let settingsOpen = $state(false);
  let settings = $state<AppSettings>({
    has_api_key: true,
    api_key: '',
    api_url: 'https://api.routeway.ai/v1/chat/completions',
    model: 'glm-5.3-flash-uncensored',
    reasoning_effort: 'medium',
    approval_mode: 'auto',
    proxy_enabled: false,
    proxy_api_key: '',
    proxy_manual: '',
    proxy_active: false,
    proxy_count: 0,
    breaker_open: false,
  });

  // Sidebar: Chats + Dynamic Findings + Dynamic Files
  let sessions = $state<SessionRow[]>([]);
  let sessionSearch = $state('');
  let renamingId = $state<string | null>(null);
  let renameDraft = $state('');
  let confirmDeleteId = $state<string | null>(null);
  let sidebarOpen = $state(true);

  let findings = $state<Finding[]>([]);
  let findingsCollapsed = $state(false);

  // Dynamic workspace files + right preview drawer
  let workspaceFiles = $state<WorkspaceFile[]>([]);
  let filesCollapsed = $state(false);
  let previewPath = $state<string | null>(null);
  let previewContent = $state('');
  let previewLoading = $state(false);

  // Slash command palette
  const slashCommands = [
    { cmd: '/new', desc: 'Start a new session' },
    { cmd: '/export', desc: 'Copy session transcript as Markdown' },
    { cmd: '/folder', desc: 'Open workspace folder on disk' },
    { cmd: '/settings', desc: 'Open Sentinel settings' },
  ];
  let slashMatches = $derived(
    composerText.startsWith('/') && !composerText.includes(' ')
      ? slashCommands.filter((c) => c.cmd.startsWith(composerText.toLowerCase()))
      : []
  );

  // Approval flow
  let pendingApproval = $state<PendingApproval | null>(null);

  // Deduplication across Tauri event bus + polling fallback
  const seenSeqs = new Set<number>();
  const pendingUserEchoes: string[] = [];
  let pollCursor = 0;
  let itemUid = 0;
  const nextId = () => `it_${++itemUid}`;

  let filteredSessions = $derived(
    sessionSearch.trim()
      ? sessions.filter((s) => {
          const q = sessionSearch.trim().toLowerCase();
          return (s.title || '').toLowerCase().includes(q) || (s.target || '').toLowerCase().includes(q);
        })
      : sessions
  );

  function finalizeStreamingBlocks() {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      if (it.type === 'assistant' && it.streaming) {
        it.streaming = false;
      } else if (it.type === 'thinking' && it.streaming) {
        it.streaming = false;
        if (!it.durationMs) it.durationMs = Date.now() - it.startedAt;
      }
    }
  }

  function feedEvent(ev: AgentEvt) {
    if (typeof ev.seq === 'number') {
      if (seenSeqs.has(ev.seq)) return;
      seenSeqs.add(ev.seq);
    }

    switch (ev.kind) {
      case 'usage':
        usageTokens = ev.total_tokens;
        break;

      case 'step':
        workingLabel = 'Thinking';
        break;

      case 'stream_reset': {
        // Drop partial streaming block from an interrupted HTTP chunk before retry.
        while (items.length > 0) {
          const last = items[items.length - 1];
          if ((last.type === 'assistant' || last.type === 'thinking') && last.streaming) {
            items.pop();
          } else {
            break;
          }
        }
        break;
      }

      case 'finding_added':
        findings = [...findings, ev.finding];
        break;

      case 'reasoning_delta': {
        workingLabel = 'Thinking';
        const last = items[items.length - 1];
        if (last && last.type === 'thinking' && last.streaming) {
          last.text += ev.text;
        } else {
          items.push({
            id: nextId(),
            type: 'thinking',
            text: ev.text,
            streaming: true,
            startedAt: Date.now(),
          });
        }
        break;
      }

      case 'reasoning_done': {
        let updated = false;
        for (let i = items.length - 1; i >= 0; i--) {
          const it = items[i];
          if (it.type === 'thinking' && it.streaming) {
            it.text = ev.text;
            it.streaming = false;
            it.durationMs = ev.duration_ms ?? Date.now() - it.startedAt;
            updated = true;
            break;
          }
        }
        if (!updated && ev.text.trim()) {
          items.push({
            id: nextId(),
            type: 'thinking',
            text: ev.text,
            streaming: false,
            startedAt: Date.now(),
            durationMs: ev.duration_ms,
          });
        }
        break;
      }

      case 'text_delta': {
        workingLabel = 'Writing';
        // Close any active thinking block as soon as visible answer text starts.
        for (let i = items.length - 1; i >= 0; i--) {
          const it = items[i];
          if (it.type === 'thinking' && it.streaming) {
            it.streaming = false;
            it.durationMs = Date.now() - it.startedAt;
            break;
          }
        }
        const last = items[items.length - 1];
        if (last && last.type === 'assistant' && last.streaming) {
          last.text += ev.text;
        } else {
          items.push({ id: nextId(), type: 'assistant', text: ev.text, streaming: true });
        }
        break;
      }

      case 'thinking': {
        const last = items[items.length - 1];
        if (last && last.type === 'assistant' && last.streaming) {
          last.text = ev.text;
          last.streaming = false;
        } else if (ev.text.trim()) {
          items.push({ id: nextId(), type: 'assistant', text: ev.text, streaming: false });
        }
        break;
      }

      case 'tool_call': {
        finalizeStreamingBlocks();
        const callId = ev.call_id || nextId();
        workingLabel = `Running ${ev.name}`;
        items.push({
          id: nextId(),
          type: 'tool',
          callId,
          name: ev.name,
          args: ev.args,
          aggressive: ev.aggressive,
          status: 'running',
          startedAt: Date.now(),
        });
        break;
      }

      case 'tool_result': {
        workingLabel = 'Thinking';
        let matched = false;
        for (let i = items.length - 1; i >= 0; i--) {
          const it = items[i];
          if (
            it.type === 'tool' &&
            it.status === 'running' &&
            ((ev.call_id && it.callId === ev.call_id) || (!ev.call_id && it.name === ev.name))
          ) {
            it.status = ev.ok ? 'ok' : 'error';
            it.result = ev.result;
            it.durationMs = ev.duration_ms;
            matched = true;
            break;
          }
        }
        if (!matched) {
          items.push({
            id: nextId(),
            type: 'tool',
            callId: ev.call_id || nextId(),
            name: ev.name,
            args: '{}',
            status: ev.ok ? 'ok' : 'error',
            result: ev.result,
            durationMs: ev.duration_ms,
            startedAt: Date.now(),
          });
        }
        // Refresh workspace files live whenever tools finish.
        refreshFiles();
    refreshFindings();
        break;
      }

      case 'approval_request':
        finalizeStreamingBlocks();
        workingLabel = 'Waiting for approval';
        pendingApproval = { request_id: ev.request_id, name: ev.name, args: ev.args };
        break;

      case 'user_message_received': {
        const echoIdx = pendingUserEchoes.indexOf(ev.text);
        if (echoIdx !== -1) {
          pendingUserEchoes.splice(echoIdx, 1);
        } else {
          finalizeStreamingBlocks();
          items.push({ id: nextId(), type: 'user', text: ev.text });
        }
        break;
      }

      case 'status':
        items.push({ id: nextId(), type: 'status', message: ev.message, level: 'info' });
        break;

      case 'compaction':
        items.push({ id: nextId(), type: 'status', message: ev.message, level: 'warn' });
        break;

      case 'error':
        finalizeStreamingBlocks();
        items.push({ id: nextId(), type: 'status', message: ev.message, level: 'error' });
        break;

      case 'done': {
        finalizeStreamingBlocks();
        for (const it of items) {
          if (it.type === 'tool' && it.status === 'running') {
            it.status = 'error';
            it.result = it.result ?? 'Stopped by user.';
          }
        }
        running = false;
        stopping = false;
        pendingApproval = null;
        if (ev.reason !== 'model_finished') {
          const label =
            ev.reason === 'user_stopped'
              ? 'Stopped — context saved.'
              : ev.reason === 'max_steps'
                ? 'Step limit reached.'
                : ev.reason === 'api_error'
                  ? 'Stopped due to API error.'
                  : `Finished (${ev.reason})`;
          items.push({
            id: nextId(),
            type: 'status',
            message: label,
            level: ev.reason === 'user_stopped' ? 'warn' : ev.reason === 'api_error' ? 'error' : 'info',
          });
        }
        loadSessions();
        loadSettings();
        refreshFiles();
    refreshFindings();
        break;
      }
    }
  }

  onMount(() => {
    let alive = true;
    loadSessions();
    loadSettings();
    refreshFiles();
    refreshFindings();

    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        newChat();
      } else if ((e.ctrlKey || e.metaKey) && e.key === ',') {
        e.preventDefault();
        settingsOpen = !settingsOpen;
      } else if (e.key === 'Escape') {
        settingsOpen = false;
        renamingId = null;
        confirmDeleteId = null;
      }
    };
    window.addEventListener('keydown', onKey);

    listen<AgentEvt>('agent-event', (e) => {
      if (alive) feedEvent(e.payload);
    });

    const poll = async () => {
      if (!alive) return;
      try {
        const r = await invoke<{ cursor: number; events: AgentEvt[] }>('poll_events', { cursor: pollCursor });
        if (r.cursor < pollCursor) {
          pollCursor = r.cursor;
        } else if (r.events.length > 0) {
          pollCursor = r.cursor;
          for (const ev of r.events) feedEvent(ev);
        }
      } catch {}
      if (alive) setTimeout(poll, 350);
    };
    poll();

    const fileTimer = setInterval(() => {
      if (alive && (running || sessionId)) refreshFiles();
    }, 3000);

    return () => {
      alive = false;
      clearInterval(fileTimer);
      window.removeEventListener('keydown', onKey);
    };
  });

  async function loadSettings() {
    try {
      const s = await invoke<AppSettings>('get_settings');
      settings = s;
      approvalMode = s.approval_mode === 'mcp' ? 'active' : s.approval_mode || 'auto';
      reasoningEffort = s.reasoning_effort || 'medium';
    } catch {}
  }

  async function onEffortChange() {
    try {
      settings = await invoke<AppSettings>('save_settings', {
        settings: { reasoning_effort: reasoningEffort },
      });
    } catch {}
  }

  async function refreshFindings() {
    if (!sessionId) {
      findings = [];
      return;
    }
    try {
      findings = await invoke<Finding[]>('list_findings', { sessionId });
    } catch {}
  }

  function openFindingPreview(f: Finding) {
    previewPath = `finding/${f.severity.toUpperCase()} — ${f.title}`;
    previewLoading = false;
    const parts = [
      `# [${f.severity.toUpperCase()}] ${f.title}`,
      `Status: ${f.status}`,
      f.endpoint ? `Endpoint: ${f.endpoint}` : '',
      '',
      '## Evidence',
      f.evidence,
      f.poc ? `\n## Proof of Concept\n${f.poc}` : '',
      f.remediation ? `\n## Remediation\n${f.remediation}` : '',
    ];
    previewContent = parts.filter(Boolean).join('\n');
  }

  async function exportFindingsReport() {
    if (!sessionId) return;
    try {
      const md = await invoke<string>('export_findings_report', { sessionId });
      await navigator.clipboard.writeText(md);
      items.push({ id: nextId(), type: 'status', message: 'Security report copied to clipboard as Markdown.', level: 'done' });
    } catch (e) {
      errorMsg = String(e);
    }
  }

  async function loadSessions() {
    try {
      sessions = await invoke('list_sessions');
      if (sessionId) {
        const found = sessions.find((s) => s.id === sessionId);
        if (found) {
          activeTitle = found.title || activeTitle;
          if (found.target) scope = found.target;
        }
      }
    } catch {}
  }

  async function refreshFiles() {
    if (!sessionId && items.length === 0) {
      workspaceFiles = [];
      return;
    }
    try {
      workspaceFiles = await invoke<WorkspaceFile[]>('list_workspace_files', { target: scope || 'general' });
    } catch {}
  }

  async function openFilePreview(path: string) {
    previewPath = path;
    previewLoading = true;
    try {
      previewContent = await invoke<string>('read_workspace_file', {
        target: scope || 'general',
        path,
      });
    } catch (e) {
      previewContent = String(e);
    } finally {
      previewLoading = false;
    }
  }

  function newChat() {
    if (running) return;
    items = [];
    seenSeqs.clear();
    pendingUserEchoes.length = 0;
    pollCursor = 0;
    invoke('clear_events').catch(() => {});
    usageTokens = 0;
    sessionId = '';
    scope = 'general';
    activeTitle = '';
    composerText = '';
    errorMsg = '';
    pendingApproval = null;
    confirmDeleteId = null;
    workspaceFiles = [];
    findings = [];
    previewPath = null;
    previewContent = '';
    setTimeout(() => composerEl?.focus(), 0);
  }

  async function openSession(s: SessionRow) {
    if (running || renamingId === s.id) return;
    confirmDeleteId = null;
    sessionId = s.id;
    scope = s.target || 'general';
    activeTitle = s.title || s.target || 'Session';
    errorMsg = '';
    pendingApproval = null;
    previewPath = null;
    previewContent = '';
    seenSeqs.clear();
    pollCursor = 0;
    items = [];

    try {
      const loaded = await invoke<{ total_tokens?: number; target?: string }>('load_session', { sessionId: s.id });
      usageTokens = loaded.total_tokens || 0;
      if (loaded.target) scope = loaded.target;
    } catch {
      usageTokens = 0;
    }

    refreshFiles();
    refreshFindings();

    try {
      const raw = await invoke<string>('read_transcript', { sessionId: s.id });
      const parsed: TimelineItem[] = [];
      for (const line of raw.split('\n')) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        let rec: any;
        try {
          rec = JSON.parse(trimmed);
        } catch {
          continue;
        }
        if (rec.role === 'user') {
          const txt =
            rec.content || (rec.mission ? `${rec.mission}${rec.directive ? `\n${rec.directive}` : ''}` : '');
          if (txt && !txt.startsWith('[SYSTEM:')) {
            parsed.push({ id: nextId(), type: 'user', text: txt });
          }
        } else if (rec.role === 'assistant') {
          if (rec.reasoning && typeof rec.reasoning === 'string' && rec.reasoning.trim()) {
            parsed.push({
              id: nextId(),
              type: 'thinking',
              text: rec.reasoning,
              streaming: false,
              startedAt: Date.now(),
              durationMs: typeof rec.reasoning_duration_ms === 'number' ? rec.reasoning_duration_ms : undefined,
            });
          }
          if (rec.content) {
            parsed.push({ id: nextId(), type: 'assistant', text: rec.content, streaming: false });
          }
        } else if (rec.role === 'tool_request') {
          parsed.push({
            id: nextId(),
            type: 'tool',
            callId: rec.call_id || nextId(),
            name: rec.name || 'tool',
            args: typeof rec.args === 'string' ? rec.args : JSON.stringify(rec.args ?? {}),
            status: 'ok',
            startedAt: Date.now(),
          });
        } else if (rec.role === 'tool_result') {
          // Match by exact call_id first (handles parallel tool calls accurately), fallback to name.
          let matched = false;
          if (rec.call_id) {
            for (let i = parsed.length - 1; i >= 0; i--) {
              const it = parsed[i];
              if (it.type === 'tool' && it.callId === rec.call_id) {
                it.status = rec.ok === false ? 'error' : 'ok';
                it.result = String(rec.result ?? '');
                if (typeof rec.duration_ms === 'number') it.durationMs = rec.duration_ms;
                matched = true;
                break;
              }
            }
          }
          if (!matched) {
            for (let i = 0; i < parsed.length; i++) {
              const it = parsed[i];
              if (it.type === 'tool' && it.result === undefined && it.name === rec.name) {
                it.status = rec.ok === false ? 'error' : 'ok';
                it.result = String(rec.result ?? '');
                if (typeof rec.duration_ms === 'number') it.durationMs = rec.duration_ms;
                break;
              }
            }
          }
        }
      }
      items = parsed;
    } catch {
      items = [{ id: nextId(), type: 'status', message: 'No saved transcript found for this session.', level: 'info' }];
    }
  }

  function startRename(s: SessionRow) {
    renamingId = s.id;
    renameDraft = s.title || s.target || '';
    confirmDeleteId = null;
  }

  async function commitRename(id: string) {
    const title = renameDraft.trim();
    renamingId = null;
    if (!title) return;
    try {
      await invoke('rename_session', { sessionId: id, title });
      if (sessionId === id) activeTitle = title;
      await loadSessions();
    } catch {}
  }

  async function deleteSession(s: SessionRow) {
    confirmDeleteId = null;
    try {
      await invoke('delete_session_cmd', { sessionId: s.id });
    } catch {}
    if (sessionId === s.id) newChat();
    await loadSessions();
  }

  async function executeSlashCommand(cmd: string) {
    composerText = '';
    if (cmd === '/new') {
      newChat();
    } else if (cmd === '/settings') {
      settingsOpen = true;
    } else if (cmd === '/folder') {
      await openTargetDir();
    } else if (cmd === '/export') {
      await exportMarkdown();
    }
  }

  async function handleSend() {
    errorMsg = '';
    const msg = composerText.trim();
    if (!msg) return;

    // Handle slash commands directly
    if (slashCommands.some((c) => c.cmd === msg.toLowerCase())) {
      await executeSlashCommand(msg.toLowerCase());
      return;
    }

    if (!settings.has_api_key) {
      settingsOpen = true;
      errorMsg = 'Please configure your API key in Settings to continue.';
      return;
    }

    // Case 1: Agent is currently running → inject live steering message
    if (running) {
      composerText = '';
      pendingUserEchoes.push(msg);
      finalizeStreamingBlocks();
      items.push({ id: nextId(), type: 'user', text: msg });
      try {
        await invoke('send_user_message', { text: msg, approvalMode });
      } catch (e) {
        errorMsg = String(e);
      }
      return;
    }

    // Case 2: Existing active session → resume from exact saved context
    if (sessionId && items.length > 0) {
      composerText = '';
      pendingUserEchoes.push(msg);
      items.push({ id: nextId(), type: 'user', text: msg });
      running = true;
      stopping = false;
      workingLabel = 'Thinking';
      try {
        await invoke('send_user_message', { text: msg, approvalMode });
        await loadSessions();
      } catch (e) {
        running = false;
        errorMsg = String(e);
      }
      return;
    }

    // Case 3: Start a brand new session directly from chat
    composerText = '';
    seenSeqs.clear();
    pendingUserEchoes.length = 0;
    pollCursor = 0;
    usageTokens = 0;
    running = true;
    stopping = false;
    workingLabel = 'Starting';
    activeTitle = msg.length > 46 ? msg.slice(0, 46) + '…' : msg;
    items = [{ id: nextId(), type: 'user', text: msg }];

    try {
      sessionId = await invoke('start_agent', {
        sessionId: crypto.randomUUID(),
        directive: msg,
        approvalMode,
      });
      await loadSessions();
      await refreshFiles();
    } catch (e) {
      running = false;
      errorMsg = String(e);
    }
  }

  async function stop() {
    if (!running || stopping) return;
    stopping = true;
    workingLabel = 'Stopping';
    try {
      await invoke('stop_agent');
    } catch {}
    setTimeout(() => {
      if (stopping) {
        running = false;
        stopping = false;
      }
    }, 3000);
  }

  async function approve(id: string, ok: boolean) {
    try {
      await invoke('submit_approval', { requestId: id, approved: ok });
    } catch {}
    pendingApproval = null;
  }

  async function onModeChange() {
    try {
      await invoke('set_approval_mode', { mode: approvalMode });
    } catch {}
  }

  function applyPreset(prompt: string) {
    composerText = prompt;
    setTimeout(() => {
      if (composerEl) {
        composerEl.focus();
        composerEl.setSelectionRange(prompt.length, prompt.length);
      }
    }, 0);
  }

  async function exportMarkdown() {
    if (items.length === 0) return;
    const lines: string[] = [
      `# Sentinel AI Session`,
      `- **Title:** ${activeTitle || 'Untitled'}`,
      `- **Model:** ${settings.model}`,
      `- **Exported:** ${new Date().toISOString()}`,
      '',
    ];
    for (const it of items) {
      if (it.type === 'user') lines.push(`## User\n${it.text}\n`);
      else if (it.type === 'assistant') lines.push(`## Sentinel\n${it.text}\n`);
      else if (it.type === 'tool') {
        lines.push(`### Tool: \`${it.name}\` (${it.status})\n\`\`\`json\n${it.args}\n\`\`\`\n`);
        if (it.result) lines.push(`\`\`\`\n${it.result.slice(0, 2000)}\n\`\`\`\n`);
      }
    }
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      items.push({ id: nextId(), type: 'status', message: 'Session exported to clipboard as Markdown.', level: 'done' });
    } catch {}
  }

  function handleComposerKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      if (slashMatches.length === 1 && composerText.startsWith('/')) {
        executeSlashCommand(slashMatches[0].cmd);
        return;
      }
      handleSend();
    }
  }

  function fmtTokens(n: number) {
    return n >= 1000 ? `${(n / 1000).toFixed(1)}K` : String(n);
  }

  function fmtSize(bytes: number) {
    if (bytes < 1024) return `${bytes}B`;
    return `${(bytes / 1024).toFixed(1)}K`;
  }

  function fmtDate(ts: number) {
    if (!ts) return '';
    return new Date(ts * 1000).toLocaleString('en-US', {
      month: 'short',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
  }

  async function openTargetDir() {
    try {
      await invoke('open_target_dir', { target: scope || 'general' });
    } catch (e) {
      errorMsg = String(e);
    }
  }
</script>

<div class="shell">
  <!-- Left Sidebar -->
  {#if sidebarOpen}
    <aside class="sidebar">
      <div class="brand">
        <SentinelLogo height={17} />
        <span class="ver">v0.1</span>
      </div>

      <button class="new-chat" onclick={newChat} disabled={running} title="New Task (Ctrl+K)">
        <Plus size={14} />
        <span>New Task</span>
      </button>

      <div class="search-wrap">
        <Search size={13} class="search-ic" />
        <input
          class="search-input"
          bind:value={sessionSearch}
          placeholder="Search sessions…"
          spellcheck="false"
        />
      </div>

      <div class="side-section chats-section">
        <div class="side-title">Sessions ({filteredSessions.length})</div>
        <div class="sessions">
          {#each filteredSessions as s (s.id)}
            <div class="session" class:active={s.id === sessionId}>
              {#if renamingId === s.id}
                <input
                  class="rename-input"
                  bind:value={renameDraft}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') commitRename(s.id);
                    if (e.key === 'Escape') renamingId = null;
                  }}
                  onblur={() => commitRename(s.id)}
                />
              {:else if confirmDeleteId === s.id}
                <div class="del-confirm">
                  <span>Delete?</span>
                  <button class="dc-yes" onclick={() => deleteSession(s)}>Yes</button>
                  <button class="dc-no" onclick={() => (confirmDeleteId = null)}>Cancel</button>
                </div>
              {:else}
                <button class="sess-main" onclick={() => openSession(s)} disabled={running}>
                  <span class="sess-title">{s.title || s.target || '(untitled)'}</span>
                  <span class="sess-date">{fmtDate(s.updated_at)}</span>
                </button>
                <div class="sess-acts">
                  <button class="sess-btn" title="Rename" onclick={() => startRename(s)} disabled={running}>
                    <Pencil size={12} />
                  </button>
                  <button class="sess-btn del" title="Delete" onclick={() => (confirmDeleteId = s.id)} disabled={running}>
                    <Trash2 size={12} />
                  </button>
                </div>
              {/if}
            </div>
          {:else}
            <div class="side-empty">
              {sessionSearch ? 'No matching sessions' : 'No sessions yet'}
            </div>
          {/each}
        </div>
      </div>

      <!-- Dynamic Findings Section: appears automatically when verified findings exist -->
      {#if findings.length > 0}
        <div class="files-section findings-section">
          <div class="files-head">
            <button class="files-toggle" onclick={() => (findingsCollapsed = !findingsCollapsed)}>
              {#if findingsCollapsed}<ChevronRight size={13} />{:else}<ChevronDown size={13} />{/if}
              <span>Findings</span>
              <span class="files-count warn-cnt">{findings.length}</span>
            </button>
            <button class="files-folder-btn" onclick={exportFindingsReport} title="Copy Pentest Report (Markdown)">
              <FileDown size={13} />
            </button>
          </div>
          {#if !findingsCollapsed}
            <div class="files-list">
              {#each findings as f (f.id)}
                <button class="file-row" onclick={() => openFindingPreview(f)} title={f.endpoint || f.title}>
                  <span class="sev-dot sev-{f.severity}"></span>
                  <span class="file-name">{f.title}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      <!-- Dynamic Files Section: appears automatically when files exist -->
      {#if workspaceFiles.length > 0}
        <div class="files-section">
          <div class="files-head">
            <button class="files-toggle" onclick={() => (filesCollapsed = !filesCollapsed)}>
              {#if filesCollapsed}<ChevronRight size={13} />{:else}<ChevronDown size={13} />{/if}
              <span>Files</span>
              <span class="files-count">{workspaceFiles.length}</span>
            </button>
            <button class="files-folder-btn" onclick={openTargetDir} title="Open folder on disk">
              <FolderOpen size={13} />
            </button>
          </div>
          {#if !filesCollapsed}
            <div class="files-list">
              {#each workspaceFiles as f (f.path)}
                <button
                  class="file-row"
                  class:active={previewPath === f.path}
                  onclick={() => openFilePreview(f.path)}
                  title={f.path}
                >
                  <span class="file-ic">
                    {#if f.group === 'notes'}<FileText size={12} />{:else}<FileCode2 size={12} />{/if}
                  </span>
                  <span class="file-name">{f.name}</span>
                  <span class="file-size">{fmtSize(f.bytes)}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      <div class="side-footer">
        <span class="model-tag" title={settings.model}>{settings.model}</span>
        <button
          class="footer-btn"
          class:warn={!settings.has_api_key}
          title="Settings (Ctrl+,)"
          onclick={() => (settingsOpen = true)}
        >
          <Settings size={14} />
        </button>
      </div>
    </aside>
  {/if}

  <!-- Main Workspace -->
  <main class="main">
    <header class="topbar">
      <button class="icon-btn" onclick={() => (sidebarOpen = !sidebarOpen)} title="Toggle sidebar">
        <PanelLeft size={15} />
      </button>

      <div class="session-head">
        <span class="session-name">{activeTitle || 'New Task'}</span>
      </div>
    </header>

    {#if !settings.has_api_key}
      <button class="setup-banner" onclick={() => (settingsOpen = true)}>
        <span class="setup-left">
          <KeyRound size={14} />
          <span>Configure your API key to get started</span>
        </span>
        <span class="setup-cta">Open Settings <ArrowRight size={13} /></span>
      </button>
    {/if}

    <FlowView
      {items}
      {running}
      {stopping}
      {workingLabel}
      {pendingApproval}
      onApprove={approve}
      onPreset={applyPreset}
      onOpenFile={openFilePreview}
    />

    {#if errorMsg}
      <div class="error-banner">
        <span class="err-left"><AlertTriangle size={14} /> <span>{errorMsg}</span></span>
        <button class="err-close" onclick={() => (errorMsg = '')}><X size={13} /></button>
      </div>
    {/if}

    <!-- Unified Composer with Slash Commands -->
    <footer class="composer-wrap">
      <div class="composer-box">
        {#if slashMatches.length > 0}
          <div class="slash-menu">
            {#each slashMatches as s}
              <button class="slash-item" onclick={() => executeSlashCommand(s.cmd)}>
                <span class="slash-cmd">{s.cmd}</span>
                <span class="slash-desc">{s.desc}</span>
              </button>
            {/each}
          </div>
        {/if}

        <div class="composer">
          <textarea
            bind:this={composerEl}
            class="composer-input"
            rows="2"
            bind:value={composerText}
            onkeydown={handleComposerKeydown}
            placeholder={running
              ? 'Steer Sentinel mid-run (press Enter to inject)…'
              : sessionId && items.length > 0
                ? 'Follow up or type / for commands…'
                : 'Describe your task (web, network, binary/APK, code audit, OSINT…) or type / for commands'}
            spellcheck="false"
          ></textarea>

          <div class="composer-bar">
            <div class="mode-pill">
              <ShieldCheck size={13} />
              <select class="mode-select" bind:value={approvalMode} onchange={onModeChange} title="Approval policy">
                <option value="auto">Autonomous</option>
                <option value="active">Ask on active / shell</option>
                <option value="all">Ask on every tool</option>
              </select>
            </div>

            <div class="mode-pill">
              <SlidersHorizontal size={12} />
              <select class="mode-select" bind:value={reasoningEffort} onchange={onEffortChange} title="Thinking effort">
                <option value="low">Effort: Low</option>
                <option value="medium">Effort: Medium</option>
                <option value="high">Effort: High</option>
              </select>
            </div>

            <div class="spacer"></div>

            {#if usageTokens > 0}
              <span class="tok-quiet" title="Context tokens used">{fmtTokens(usageTokens)} / 200K</span>
            {/if}

            {#if running}
              <button class="btn-stop" onclick={stop} disabled={stopping}>
                <Square size={11} fill="currentColor" />
                <span>{stopping ? 'Stopping…' : 'Stop'}</span>
              </button>
              <button class="btn-send" onclick={handleSend} disabled={!composerText.trim()} title="Send live message">
                <ArrowUp size={15} />
              </button>
            {:else}
              <button class="btn-send" onclick={handleSend} disabled={!composerText.trim()} title="Send (Enter)">
                <ArrowUp size={16} />
              </button>
            {/if}
          </div>
        </div>
      </div>
    </footer>
  </main>

  <!-- Right File Preview Drawer (opens on file click) -->
  {#if previewPath}
    <aside class="right-panel">
      <FilePreviewPanel
        filePath={previewPath}
        content={previewContent}
        loading={previewLoading}
        onClose={() => {
          previewPath = null;
          previewContent = '';
        }}
        onOpenFolder={openTargetDir}
      />
    </aside>
  {/if}
</div>

<SettingsModal
  open={settingsOpen}
  {settings}
  onClose={() => (settingsOpen = false)}
  onSaved={(updated) => {
    settings = updated;
    approvalMode = updated.approval_mode === 'mcp' ? 'active' : updated.approval_mode || approvalMode;
    reasoningEffort = updated.reasoning_effort || reasoningEffort;
  }}
/>

<style>
  :global(:root) {
    --bg: #0e0f13;
    --panel: #15171c;
    --panel2: #1c1f26;
    --user-bg: #1e2028;
    --border: rgba(255, 255, 255, 0.08);
    --fg: #eceef2;
    --muted: #8b92a5;
    --accent: #6366f1;
    --green: #22c55e;
    --red: #ef4444;
    --warn: #f59e0b;
    --purple: #a78bfa;
  }

  :global(*) { box-sizing: border-box; }
  :global(html, body) {
    height: 100%;
    margin: 0;
    background: var(--bg);
    color: var(--fg);
    font-family: 'Segoe UI', system-ui, -apple-system, sans-serif;
    -webkit-font-smoothing: antialiased;
  }
  :global(::-webkit-scrollbar) { width: 6px; height: 6px; }
  :global(::-webkit-scrollbar-track) { background: transparent; }
  :global(::-webkit-scrollbar-thumb) { background: rgba(255, 255, 255, 0.12); border-radius: 3px; }
  :global(::-webkit-scrollbar-thumb:hover) { background: rgba(255, 255, 255, 0.22); }

  .shell { display: flex; height: 100vh; overflow: hidden; }

  /* Sidebar */
  .sidebar {
    width: 252px;
    background: var(--panel);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 16px 16px 14px;
    color: #f4f6fa;
  }
  .ver {
    margin-left: auto;
    font-size: 10px;
    font-weight: 600;
    color: var(--muted);
    background: var(--panel2);
    padding: 2px 6px;
    border-radius: 5px;
  }
  .new-chat {
    margin: 0 12px 10px;
    padding: 8px 10px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    color: var(--fg);
    cursor: pointer;
    font-size: 12.5px;
    font-weight: 600;
    transition: border-color 0.15s, background 0.15s;
  }
  .new-chat:hover:not(:disabled) {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  .new-chat:disabled { opacity: 0.4; cursor: not-allowed; }

  .search-wrap { position: relative; margin: 0 12px 8px; display: flex; align-items: center; }
  .search-wrap :global(.search-ic) { position: absolute; left: 10px; color: var(--muted); pointer-events: none; }
  .search-input {
    width: 100%;
    padding: 6px 10px 6px 30px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--fg);
    font-size: 12px;
    outline: none;
  }
  .search-input:focus { border-color: var(--accent); }
  .search-input::placeholder { color: var(--muted); }

  .chats-section {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .side-title {
    padding: 6px 14px 4px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.12em;
    color: var(--muted);
  }
  .sessions { flex: 1; overflow-y: auto; }
  .side-empty { padding: 12px 14px; font-size: 12px; color: var(--muted); }
  .session { display: flex; align-items: center; border-left: 2px solid transparent; min-height: 42px; }
  .session:hover { background: var(--panel2); }
  .session.active { border-left-color: var(--accent); background: var(--panel2); }
  .sess-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 7px 6px 7px 12px;
    background: none;
    border: none;
    cursor: pointer;
    color: var(--fg);
    text-align: left;
  }
  .sess-title { font-size: 12.5px; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sess-date { font-size: 10px; color: var(--muted); }
  .sess-acts { display: flex; opacity: 0; padding-right: 6px; gap: 2px; }
  .session:hover .sess-acts { opacity: 1; }
  .sess-btn {
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
    width: 24px;
    height: 24px;
    border-radius: 5px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .sess-btn:hover { color: var(--fg); background: rgba(255, 255, 255, 0.06); }
  .sess-btn.del:hover { color: var(--red); }

  .rename-input {
    width: calc(100% - 16px);
    margin: 6px 8px;
    padding: 5px 8px;
    border-radius: 6px;
    border: 1px solid var(--accent);
    background: var(--bg);
    color: var(--fg);
    font-size: 12px;
    outline: none;
  }
  .del-confirm {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    width: 100%;
    font-size: 11.5px;
    color: #fca5a5;
  }
  .dc-yes,
  .dc-no { border: none; border-radius: 5px; padding: 3px 8px; font-size: 11px; cursor: pointer; font-weight: 600; }
  .dc-yes { background: var(--red); color: #fff; margin-left: auto; }
  .dc-no { background: var(--panel2); color: var(--muted); }

  /* Dynamic Files section in sidebar */
  .files-section {
    border-top: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    max-height: 36%;
    background: rgba(0, 0, 0, 0.12);
  }
  .files-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 7px 10px;
  }
  .files-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: none;
    border: none;
    color: var(--muted);
    font-size: 10.5px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.1em;
    cursor: pointer;
    padding: 2px 0;
  }
  .files-toggle:hover { color: var(--fg); }
  .files-count {
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    color: #a5b4fc;
  }
  .files-folder-btn {
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
    width: 24px;
    height: 24px;
    border-radius: 5px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .files-folder-btn:hover { color: var(--fg); background: rgba(255, 255, 255, 0.06); }
  .files-list { overflow-y: auto; padding-bottom: 6px; }
  .file-row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 6px 12px;
    background: none;
    border: none;
    border-left: 2px solid transparent;
    color: var(--fg);
    font-size: 12px;
    cursor: pointer;
    text-align: left;
  }
  .file-row:hover { background: var(--panel2); }
  .file-row.active { border-left-color: var(--accent); background: var(--panel2); }
  .file-ic { color: var(--muted); display: inline-flex; flex-shrink: 0; }
  .file-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; min-width: 0; }
  .file-size { font-size: 10px; color: var(--muted); flex-shrink: 0; font-variant-numeric: tabular-nums; }

  .files-count.warn-cnt {
    background: color-mix(in srgb, var(--warn) 18%, transparent);
    color: var(--warn);
  }
  .sev-dot { width: 7px; height: 7px; border-radius: 50%; flex-shrink: 0; }
  .sev-critical { background: #ef4444; box-shadow: 0 0 6px rgba(239, 68, 68, 0.6); }
  .sev-high { background: #f97316; }
  .sev-medium { background: #eab308; }
  .sev-low { background: #3b82f6; }
  .sev-info { background: #8b92a5; }

  .side-footer {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 10px 8px 12px;
    font-size: 10.5px;
    color: var(--muted);
    border-top: 1px solid var(--border);
  }
  .model-tag { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
  .footer-btn {
    background: none;
    border: 1px solid transparent;
    border-radius: 6px;
    color: var(--muted);
    width: 28px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    flex-shrink: 0;
  }
  .footer-btn:hover { color: var(--fg); background: var(--panel2); }
  .footer-btn.warn {
    color: var(--warn);
    border-color: color-mix(in srgb, var(--warn) 50%, transparent);
    background: color-mix(in srgb, var(--warn) 12%, transparent);
  }

  /* Main — Ultra-minimal topbar */
  .main { flex: 1; display: flex; flex-direction: column; min-width: 0; background: var(--bg); }
  .topbar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--bg);
  }
  .session-head { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
  .session-name {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .icon-btn {
    background: none;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
    width: 30px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .icon-btn:hover { color: var(--fg); background: var(--panel); border-color: var(--border); }

  .spacer { flex: 1; }

  .setup-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 10px 24px 0;
    padding: 10px 16px;
    border-radius: 10px;
    border: 1px solid color-mix(in srgb, var(--warn) 45%, transparent);
    background: color-mix(in srgb, var(--warn) 10%, transparent);
    color: #fde68a;
    font-size: 12.5px;
    cursor: pointer;
    text-align: left;
  }
  .setup-banner:hover { background: color-mix(in srgb, var(--warn) 16%, transparent); }
  .setup-left,
  .setup-cta { display: inline-flex; align-items: center; gap: 7px; }
  .setup-cta { font-weight: 700; }

  .error-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 0 24px 8px;
    padding: 9px 14px;
    border: 1px solid color-mix(in srgb, var(--red) 45%, transparent);
    border-radius: 9px;
    background: color-mix(in srgb, var(--red) 12%, transparent);
    color: #fca5a5;
    font-size: 12.5px;
  }
  .err-left { display: inline-flex; align-items: center; gap: 8px; }
  .err-close { background: none; border: none; color: inherit; cursor: pointer; display: flex; align-items: center; padding: 2px; }

  /* Unified Composer + Slash Menu */
  .composer-wrap { padding: 10px 24px 18px; background: var(--bg); }
  .composer-box { position: relative; max-width: 820px; margin: 0 auto; }
  .slash-menu {
    position: absolute;
    bottom: calc(100% + 8px);
    left: 0;
    right: 0;
    background: var(--panel);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 12px;
    padding: 6px;
    box-shadow: 0 16px 40px rgba(0, 0, 0, 0.55);
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 40;
  }
  .slash-item {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-radius: 8px;
    background: none;
    border: none;
    cursor: pointer;
    text-align: left;
  }
  .slash-item:hover { background: var(--panel2); }
  .slash-cmd {
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 12.5px;
    font-weight: 600;
    color: #a5b4fc;
    min-width: 90px;
  }
  .slash-desc { font-size: 12px; color: var(--muted); }

  .composer {
    border: 1px solid var(--border);
    border-radius: 14px;
    background: var(--panel);
    padding: 10px 12px 8px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    transition: border-color 0.15s;
  }
  .composer:focus-within { border-color: color-mix(in srgb, var(--accent) 60%, transparent); }
  .composer-input {
    width: 100%;
    resize: none;
    border: none;
    background: transparent;
    color: var(--fg);
    font-family: inherit;
    font-size: 13.5px;
    line-height: 1.5;
    outline: none;
    max-height: 160px;
  }
  .composer-input::placeholder { color: var(--muted); }
  .composer-bar { display: flex; align-items: center; gap: 8px; }
  .mode-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 0 8px 0 9px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--muted);
  }
  .mode-select {
    padding: 5px 2px;
    border: none;
    background: transparent;
    color: var(--fg);
    font-size: 12px;
    cursor: pointer;
    outline: none;
  }
  .mode-select option { background: var(--panel); color: var(--fg); }

  .tok-quiet {
    font-size: 11px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    margin-right: 4px;
  }

  .btn-stop {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 13px;
    border: 1px solid color-mix(in srgb, var(--red) 55%, transparent);
    border-radius: 8px;
    background: color-mix(in srgb, var(--red) 14%, transparent);
    color: #fca5a5;
    font-weight: 600;
    font-size: 12px;
    cursor: pointer;
  }
  .btn-stop:hover:not(:disabled) { background: color-mix(in srgb, var(--red) 24%, transparent); }
  .btn-stop:disabled { opacity: 0.6; cursor: wait; }

  .btn-send {
    width: 32px;
    height: 30px;
    border: none;
    border-radius: 8px;
    background: var(--accent);
    color: #fff;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: filter 0.15s, opacity 0.15s;
  }
  .btn-send:hover:not(:disabled) { filter: brightness(1.12); }
  .btn-send:disabled { opacity: 0.35; cursor: not-allowed; }

  /* Right File Preview Drawer */
  .right-panel {
    width: 380px;
    border-left: 1px solid var(--border);
    background: var(--panel);
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
  }
</style>
