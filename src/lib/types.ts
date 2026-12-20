export type AgentEvt =
  | { kind: 'step'; step: number; seq?: number }
  | { kind: 'stream_reset'; seq?: number }
  | { kind: 'reasoning_delta'; text: string; seq?: number }
  | { kind: 'reasoning_done'; text: string; duration_ms?: number; seq?: number }
  | { kind: 'text_delta'; text: string; seq?: number }
  | { kind: 'thinking'; text: string; seq?: number }
  | { kind: 'tool_call'; call_id?: string; name: string; args: string; aggressive?: boolean; seq?: number }
  | { kind: 'tool_result'; call_id?: string; name: string; result: string; ok: boolean; duration_ms?: number; seq?: number }
  | { kind: 'finding_added'; finding: Finding; seq?: number }
  | { kind: 'approval_request'; request_id: string; name: string; args: string; seq?: number }
  | { kind: 'user_message_received'; text: string; seq?: number }
  | { kind: 'error'; message: string; seq?: number }
  | { kind: 'status'; message: string; seq?: number }
  | { kind: 'done'; reason: string; seq?: number }
  | { kind: 'compaction'; message: string; seq?: number }
  | { kind: 'usage'; total_tokens: number; seq?: number };

export interface Finding {
  id: string;
  title: string;
  severity: 'critical' | 'high' | 'medium' | 'low' | 'info' | string;
  status: string;
  endpoint: string;
  evidence: string;
  poc: string;
  remediation: string;
  created_at: number;
}

export type TimelineItem =
  | { id: string; type: 'user'; text: string }
  | {
      id: string;
      type: 'thinking';
      text: string;
      streaming: boolean;
      startedAt: number;
      durationMs?: number;
    }
  | { id: string; type: 'assistant'; text: string; streaming: boolean }
  | {
      id: string;
      type: 'tool';
      callId: string;
      name: string;
      args: string;
      aggressive?: boolean;
      status: 'running' | 'ok' | 'error';
      result?: string;
      durationMs?: number;
      startedAt: number;
    }
  | { id: string; type: 'status'; message: string; level: 'info' | 'warn' | 'error' | 'done' };

export interface PendingApproval {
  request_id: string;
  name: string;
  args: string;
}

export interface SessionRow {
  id: string;
  title: string;
  title_is_auto: boolean;
  target: string;
  directive: string;
  approval_mode: string;
  created_at: number;
  updated_at: number;
}

export interface WorkspaceFile {
  path: string;
  name: string;
  bytes: number;
  group: 'workspace' | 'notes';
}

export interface AppSettings {
  has_api_key: boolean;
  api_key: string;
  api_url: string;
  model: string;
  reasoning_effort: string;
  approval_mode: string;
  proxy_enabled: boolean;
  proxy_api_key: string;
  proxy_manual: string;
  proxy_active: boolean;
  proxy_count: number;
  breaker_open: boolean;
}
