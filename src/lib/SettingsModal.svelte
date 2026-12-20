<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { Eye, EyeOff, Globe, KeyRound, Shield, X } from '@lucide/svelte';
  import SentinelLogo from './SentinelLogo.svelte';
  import type { AppSettings } from './types';

  let {
    open,
    settings,
    onClose,
    onSaved,
  }: {
    open: boolean;
    settings: AppSettings;
    onClose: () => void;
    onSaved: (updated: AppSettings) => void;
  } = $props();

  let apiKey = $state('');
  let apiUrl = $state('');
  let model = $state('');
  let reasoningEffort = $state('medium');
  let approvalMode = $state('auto');
  let proxyEnabled = $state(false);
  let proxyApiKey = $state('');
  let proxyManual = $state('');
  let showKey = $state(false);
  let saving = $state(false);
  let feedback = $state('');

  const manualProxyPlaceholder = [
    '203.0.113.10:8080:username1:password1',
    '198.51.100.20:8080:username2:password2',
    '192.0.2.30:8080:username3:password3',
  ].join('\n');

  $effect(() => {
    if (open) {
      apiKey = settings.api_key || '';
      apiUrl = settings.api_url || 'https://api.routeway.ai/v1/chat/completions';
      model = settings.model || 'glm-5.3-flash-uncensored';
      reasoningEffort = settings.reasoning_effort || 'medium';
      approvalMode = settings.approval_mode === 'mcp' ? 'active' : settings.approval_mode || 'auto';
      proxyEnabled = !!settings.proxy_enabled;
      proxyApiKey = settings.proxy_api_key || '';
      proxyManual = settings.proxy_manual || '';
      feedback = '';
    }
  });

  async function save() {
    saving = true;
    feedback = '';
    try {
      const updated = await invoke<AppSettings>('save_settings', {
        settings: {
          api_key: apiKey,
          api_url: apiUrl,
          model,
          reasoning_effort: reasoningEffort,
          approval_mode: approvalMode,
          proxy_enabled: proxyEnabled,
          proxy_api_key: proxyApiKey,
          proxy_manual: proxyManual,
        },
      });
      onSaved(updated);
      feedback = 'Settings saved.';
      setTimeout(() => onClose(), 420);
    } catch (e) {
      feedback = `Error: ${e}`;
    } finally {
      saving = false;
    }
  }

  function handleBackdrop(e: MouseEvent) {
    if (e.target === e.currentTarget) onClose();
  }
</script>

{#if open}
  <div class="backdrop" role="presentation" onclick={handleBackdrop}>
    <div class="modal" role="dialog" aria-modal="true" aria-label="Settings">
      <div class="modal-head">
        <div class="head-left">
          <div>
            <div class="head-brand">
              <SentinelLogo height={14} />
              <span class="head-tag">Settings</span>
            </div>
            <p class="sub">API connection, model, approval policy, and optional proxy pool</p>
          </div>
        </div>
        <button class="close-btn" onclick={onClose} aria-label="Close">
          <X size={15} />
        </button>
      </div>

      <div class="modal-body">
        <div class="field">
          <label for="s-key"><KeyRound size={13} /> API Key</label>
          <div class="input-row">
            <input
              id="s-key"
              type={showKey ? 'text' : 'password'}
              bind:value={apiKey}
              placeholder="sk-... (or set SENTINEL_API_KEY env var)"
              spellcheck="false"
            />
            <button
              class="ghost-btn"
              onclick={() => (showKey = !showKey)}
              type="button"
              title={showKey ? 'Hide' : 'Show'}
            >
              {#if showKey}<EyeOff size={14} />{:else}<Eye size={14} />{/if}
            </button>
          </div>
          <span class="hint">Stored locally in your device's <code>config.json</code>.</span>
        </div>

        <div class="grid-2">
          <div class="field">
            <label for="s-model">Model</label>
            <input id="s-model" type="text" bind:value={model} spellcheck="false" />
            <span class="hint">
              Recommended: <a class="hint-link" href="https://routeway.ai/models/glm-5.3-flash-uncensored" target="_blank" rel="noreferrer">https://routeway.ai/models/glm-5.3-flash-uncensored</a>
            </span>
          </div>
          <div class="field">
            <label for="s-effort">Thinking Effort</label>
            <select id="s-effort" bind:value={reasoningEffort}>
              <option value="low">Low (Fast)</option>
              <option value="medium">Medium (Balanced)</option>
              <option value="high">High (Deep)</option>
            </select>
          </div>
        </div>

        <div class="grid-2">
          <div class="field">
            <label for="s-mode"><Shield size={13} /> Default Approval Mode</label>
            <select id="s-mode" bind:value={approvalMode}>
              <option value="auto">Autonomous</option>
              <option value="active">Ask on active / shell</option>
              <option value="all">Ask on every tool</option>
            </select>
          </div>
          <div class="field">
            <label for="s-url"><Globe size={13} /> Endpoint URL</label>
            <input id="s-url" type="text" bind:value={apiUrl} spellcheck="false" />
          </div>
        </div>

        <div class="divider"></div>

        <label class="toggle-row">
          <input type="checkbox" bind:checked={proxyEnabled} />
          <div>
            <div class="toggle-title">Rotating Proxy Pool (Strict Fail-Closed)</div>
            <div class="toggle-sub">
              {#if settings.proxy_active}
                Active — {settings.proxy_count} proxies loaded (direct connections blocked)
              {:else}
                Disabled — using direct connection
              {/if}
            </div>
          </div>
        </label>

        {#if proxyEnabled}
          <div class="field">
            <label for="s-pkey">Webshare API Token or Download URL</label>
            <input
              id="s-pkey"
              type="password"
              bind:value={proxyApiKey}
              placeholder="Optional — Webshare token or list URL"
              spellcheck="false"
            />
          </div>
          <div class="field">
            <label for="s-pman">Manual Proxy List (one host:port:user:pass per line)</label>
            <textarea
              id="s-pman"
              rows="4"
              bind:value={proxyManual}
              placeholder={manualProxyPlaceholder}
              spellcheck="false"
            ></textarea>
          </div>
        {/if}

        {#if feedback}
          <div class="feedback" class:err={feedback.startsWith('Error')}>{feedback}</div>
        {/if}
      </div>

      <div class="modal-foot">
        <button class="btn-sec" onclick={onClose}>Cancel</button>
        <button class="btn-pri" onclick={save} disabled={saving}>
          {saving ? 'Saving…' : 'Save'}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.65);
    backdrop-filter: blur(6px);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 200;
    padding: 20px;
  }
  .modal {
    width: 100%;
    max-width: 540px;
    background: var(--panel);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 16px;
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.6);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    max-height: 88vh;
  }
  .modal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 20px;
    border-bottom: 1px solid var(--border);
  }
  .head-left { display: flex; align-items: center; gap: 12px; }
  .head-brand { display: flex; align-items: center; gap: 10px; color: #f4f6fa; }
  .head-tag {
    font-size: 11px;
    font-weight: 600;
    color: #a5b4fc;
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    padding: 2px 8px;
    border-radius: 6px;
  }
  .sub { margin: 5px 0 0; font-size: 12px; color: var(--muted); }
  .close-btn {
    background: none;
    border: 1px solid var(--border);
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
    width: 30px;
    height: 30px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .close-btn:hover { color: var(--fg); border-color: rgba(255, 255, 255, 0.2); }

  .modal-body {
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    overflow-y: auto;
  }
  .grid-2 { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .field { display: flex; flex-direction: column; gap: 6px; }
  .field label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--fg);
  }
  .field input,
  .field select,
  .field textarea {
    width: 100%;
    padding: 9px 12px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--fg);
    font-size: 13px;
    font-family: inherit;
    outline: none;
  }
  .field textarea {
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 12px;
    resize: vertical;
  }
  .field input:focus,
  .field select:focus,
  .field textarea:focus { border-color: var(--accent); }
  .input-row { display: flex; gap: 8px; }
  .ghost-btn {
    width: 38px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--panel2);
    color: var(--muted);
    cursor: pointer;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .ghost-btn:hover { color: var(--fg); border-color: var(--accent); }
  .hint { font-size: 11px; color: var(--muted); word-break: break-all; }
  .hint code { font-family: 'Cascadia Code', Consolas, monospace; color: #c4b5fd; }
  .hint-link { color: #a5b4fc; text-decoration: none; }
  .hint-link:hover { text-decoration: underline; }
  .divider { height: 1px; background: var(--border); margin: 2px 0; }
  .toggle-row {
    display: flex;
    align-items: center;
    gap: 12px;
    cursor: pointer;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--bg);
    border: 1px solid var(--border);
  }
  .toggle-row input { width: 16px; height: 16px; accent-color: var(--accent); }
  .toggle-title { font-size: 13px; font-weight: 600; color: var(--fg); }
  .toggle-sub { font-size: 11.5px; color: var(--muted); margin-top: 2px; }
  .feedback {
    font-size: 12.5px;
    padding: 8px 12px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--green) 14%, transparent);
    color: var(--green);
  }
  .feedback.err {
    background: color-mix(in srgb, var(--red) 14%, transparent);
    color: #fca5a5;
  }
  .modal-foot {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 14px 20px;
    border-top: 1px solid var(--border);
    background: rgba(0, 0, 0, 0.15);
  }
  .btn-sec {
    padding: 8px 16px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: transparent;
    color: var(--muted);
    font-size: 13px;
    cursor: pointer;
  }
  .btn-sec:hover { color: var(--fg); }
  .btn-pri {
    padding: 8px 20px;
    border-radius: 9px;
    border: none;
    background: var(--accent);
    color: #fff;
    font-weight: 600;
    font-size: 13px;
    cursor: pointer;
  }
  .btn-pri:hover:not(:disabled) { filter: brightness(1.1); }
  .btn-pri:disabled { opacity: 0.5; cursor: wait; }
</style>
