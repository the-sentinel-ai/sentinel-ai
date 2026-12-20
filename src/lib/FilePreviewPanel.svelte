<script lang="ts">
  import { Check, Copy, FileText, FolderOpen, X } from '@lucide/svelte';

  let {
    filePath,
    content,
    loading = false,
    onClose,
    onOpenFolder,
  }: {
    filePath: string;
    content: string;
    loading?: boolean;
    onClose: () => void;
    onOpenFolder: () => void;
  } = $props();

  let copied = $state(false);

  async function copyAll() {
    if (!content) return;
    try {
      await navigator.clipboard.writeText(content);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {}
  }

  let fileName = $derived(filePath.split('/').pop() || filePath);
</script>

<div class="preview">
  <div class="preview-head">
    <div class="file-id" title={filePath}>
      <FileText size={14} />
      <span class="fname">{fileName}</span>
    </div>
    <div class="head-acts">
      <button class="act" onclick={copyAll} title="Copy contents" disabled={!content}>
        {#if copied}<Check size={13} />{:else}<Copy size={13} />{/if}
      </button>
      <button class="act" onclick={onOpenFolder} title="Reveal in folder">
        <FolderOpen size={13} />
      </button>
      <button class="act" onclick={onClose} title="Close preview">
        <X size={14} />
      </button>
    </div>
  </div>

  <div class="path-bar">{filePath}</div>

  <div class="preview-body">
    {#if loading}
      <div class="state-msg">Loading file…</div>
    {:else if !content}
      <div class="state-msg">(empty file)</div>
    {:else}
      <pre class="code">{content}</pre>
    {/if}
  </div>
</div>

<style>
  .preview {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
    background: var(--panel);
  }
  .preview-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--border);
  }
  .file-id {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    color: var(--fg);
    font-size: 12.5px;
    font-weight: 600;
  }
  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .head-acts {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }
  .act {
    background: none;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--muted);
    width: 26px;
    height: 26px;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
  }
  .act:hover:not(:disabled) {
    color: var(--fg);
    border-color: rgba(255, 255, 255, 0.2);
  }
  .act:disabled { opacity: 0.35; cursor: not-allowed; }

  .path-bar {
    padding: 6px 12px;
    font-size: 11px;
    font-family: 'Cascadia Code', Consolas, monospace;
    color: var(--muted);
    background: rgba(0, 0, 0, 0.2);
    border-bottom: 1px solid var(--border);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .preview-body {
    flex: 1;
    overflow: auto;
    background: #0b0c10;
  }
  .state-msg {
    padding: 18px 14px;
    font-size: 12px;
    color: var(--muted);
  }
  .code {
    margin: 0;
    padding: 14px;
    font-family: 'Cascadia Code', Consolas, monospace;
    font-size: 11.5px;
    line-height: 1.55;
    color: #d4d4d8;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }
</style>
