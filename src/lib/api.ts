// Rust 側のコマンドの呼び出しと型

import { Channel, invoke } from '@tauri-apps/api/core';

export { Channel };

export type ShellInfo = {
  id: string;
  name: string;
  integration: 'powerShell' | 'posix' | 'wsl' | 'none';
  distro: string | null;
};

export type SshEntry = {
  source: string;
  sourceLabel: string;
  alias: string;
  hostName: string | null;
  user: string | null;
  port: string | null;
  proxyJump: string | null;
};

export type Target = { type: 'shell'; shellId: string | null } | { type: 'ssh'; source: string; host: string };

export type Segment = {
  command: string | null;
  output: string;
  truncated: boolean;
  exitCode: number | null;
  startedAt: number;
  endedAt: number;
  source: 'integration' | 'manual';
  /** コマンドの実行中に切り出した（claude など、まだ終わっていない） */
  partial: boolean;
  /** 前に切り出した区間の続き */
  continued: boolean;
};

export type PtyEvent =
  | { type: 'data'; data: string }
  | { type: 'exit'; code: number | null }
  | { type: 'segment'; segment: Segment }
  | { type: 'integration' };

export type SpawnResult = {
  id: number;
  logId: string;
  title: string;
  kind: string;
  target: string;
  integration: boolean;
};

export type Settings = {
  serverUrl: string;
  logDir: string | null;
  retentionDays: number;
  diskWarnGb: number;
  integrationLocal: boolean;
  promptRegex: string;
  idleSeconds: number;
  confirmDangerous: boolean;
  maskPatterns: string[];
  uploadFullLog: boolean;
  autoUpdate: boolean;
  lastUpdateCheck: string | null;
  fontSize: number;
  /** 端末の配色（terminalThemes.ts の id。auto は OS に合わせる） */
  terminalTheme: string;
  pinnedHosts: string[];
  defaultShell: string | null;
};

export type LogEntry = {
  id: string;
  path: string;
  kind: string;
  target: string;
  startedAt: number;
  endedAt: number | null;
  sizeBytes: number;
  procedureId: string | null;
  procedureTitle: string | null;
  recorded: boolean;
  uploaded: boolean;
  abnormal: boolean;
  note: string | null;
  status: 'open' | 'closed';
  clientSessions: string[];
};

export type AuthStatus = {
  configured: boolean;
  origin: string;
  loggedIn: boolean;
  user: { username: string; name: string | null } | null;
  device: { id: string; name: string; scopes: string[] } | null;
  refreshTokenExpiresAt: string | null;
};

export type ApiError =
  | { kind: 'notConfigured' }
  | { kind: 'notLoggedIn'; reason: string | null }
  | { kind: 'network'; message: string }
  | { kind: 'http'; status: number; code: string | null; message: string };

export type ProcedureSummary = {
  id: string;
  title: string;
  status: 'REVIEWED' | 'IN_PROGRESS';
  executionDate: string | null;
  authorName: string | null;
  updatedAt: string;
};

export type Step = {
  id: string;
  order: number;
  title: string | null;
  description: string;
  command: string;
  language: string;
  isDisabled: boolean;
  isCompleted: boolean;
  isIrregular: boolean;
  result: string | null;
  executedBy: string | null;
  executedAt: string | null;
  rollbackDescription: string | null;
  rollbackCommand: string | null;
  rollbackLanguage: string | null;
};

export type LintFinding = {
  ruleId: string;
  severity: 'CRITICAL' | 'HIGH' | 'MEDIUM' | 'LOW' | 'INFO';
  category: string;
  stepId: string | null;
  stepOrder: number | null;
  title: string;
  detail: string;
  suggestion: string;
};

export type Procedure = {
  id: string;
  title: string;
  status: string;
  executionDate: string | null;
  variables: Record<string, string | number | boolean> | null;
  steps: Step[];
  lint: LintFinding[];
};

export type QueueStatus = {
  pending: number;
  failed: number;
  blocked: string | null;
  message: string | null;
};

export type Job =
  | { type: 'createSession'; clientSessionId: string; procedureId: string; kind: string; target: string; os: string; startedAt: string }
  | { type: 'closeSession'; clientSessionId: string; endedAt: string }
  | { type: 'records'; clientSessionId: string; records: unknown[] }
  | { type: 'assignRecord'; clientSessionId: string; idempotencyKey: string; stepId: string | null }
  | { type: 'stepUpdate'; clientSessionId: string; stepId: string; body: unknown }
  | { type: 'uploadLog'; clientSessionId: string; logId: string };

/** エラーを画面に出す文字列にする */
export function errorMessage(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e && typeof e === 'object') {
    const a = e as Partial<ApiError> & { message?: string };
    switch (a.kind) {
      case 'notConfigured':
        return '本体の URL が設定されていません（設定から入力してください）';
      case 'notLoggedIn':
        return a.reason === 'token_reused'
          ? '安全のため、この端末の承認は取り消されました。もう一度承認してください'
          : 'この端末は本体に承認されていません（設定から承認してください）';
      case 'network':
        return `本体に接続できません: ${a.message}`;
      case 'http':
        return a.message ?? '本体がエラーを返しました';
    }
    if (a.message) return a.message;
  }
  return String(e);
}

export const api = {
  getSettings: () => invoke<Settings>('get_settings'),
  setSettings: (settings: Settings) => invoke<Settings>('set_settings', { settings }),
  listShells: () => invoke<ShellInfo[]>('list_shells'),
  listSshHosts: () => invoke<SshEntry[]>('list_ssh_hosts'),

  ptySpawn: (target: Target, cols: number, rows: number, onEvent: Channel<PtyEvent>) =>
    invoke<SpawnResult>('pty_spawn', { req: { target, cols, rows }, onEvent }),
  ptyWrite: (id: number, data: string) => invoke<void>('pty_write', { id, data }),
  ptySend: (id: number, text: string, enter: boolean, marker: unknown) =>
    invoke<{ integration: boolean; t: number }>('pty_send', { id, text, enter, marker }),
  ptyMark: (id: number, marker: unknown) => invoke<void>('pty_mark', { id, marker }),
  ptyCut: (id: number) => invoke<Segment | null>('pty_cut', { id }),
  ptyResize: (id: number, cols: number, rows: number) => invoke<void>('pty_resize', { id, cols, rows }),
  ptyKill: (id: number) => invoke<void>('pty_kill', { id }),
  ptyCount: () => invoke<number>('pty_count'),

  logsList: () => invoke<LogEntry[]>('logs_list'),
  logsRead: (id: string) => invoke<string>('logs_read', { id }),
  logsDelete: (ids: string[]) => invoke<number>('logs_delete', { ids }),
  logsSearch: (query: string) => invoke<string[]>('logs_search', { query }),
  logsSetNote: (id: string, note: string) => invoke<void>('logs_set_note', { id, note }),
  logsMarkRecorded: (id: string, procedureId: string, procedureTitle: string, clientSessionId: string) =>
    invoke<void>('logs_mark_recorded', { id, procedureId, procedureTitle, clientSessionId }),
  logsUsage: () => invoke<{ totalBytes: number; warnBytes: number; dir: string }>('logs_usage'),
  logsPath: (id: string) => invoke<string>('logs_path', { id }),

  authStatus: () => invoke<AuthStatus>('auth_status'),
  authLogin: () => invoke<AuthStatus>('auth_login'),
  authCancel: () => invoke<void>('auth_cancel'),
  authLogout: () => invoke<void>('auth_logout'),
  clientVersion: () => invoke<{ apiVersion: number; minClientVersion: string }>('exec_client_version'),
  listProcedures: (q?: string) => invoke<{ procedures: ProcedureSummary[] }>('exec_list_procedures', { q: q ?? null }),
  getProcedure: (id: string) => invoke<Procedure>('exec_get_procedure', { id }),

  queuePush: (job: Job) => invoke<void>('queue_push', { job }),
  queueStatus: () => invoke<QueueStatus>('queue_status'),
  queueRetryFailed: () => invoke<number>('queue_retry_failed'),
  queueDiscardFailed: () => invoke<number>('queue_discard_failed'),
  setMaskContext: (secretValues: string[]) => invoke<void>('set_mask_context', { secretValues }),

  setRecordingIndicator: (on: boolean) => invoke<void>('set_recording_indicator', { on }),
  isInstalled: () => invoke<boolean>('is_installed'),
  prepareForUpdate: () => invoke<void>('prepare_for_update'),
  takeLaunchUrls: () => invoke<string[]>('take_launch_urls'),
};
