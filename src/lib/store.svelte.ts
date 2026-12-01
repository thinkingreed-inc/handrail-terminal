// 画面の状態と操作

import { getVersion } from '@tauri-apps/api/app';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { openUrl } from '@tauri-apps/plugin-opener';
import { relaunch } from '@tauri-apps/plugin-process';
import { check as checkUpdate } from '@tauri-apps/plugin-updater';
import {
  type AuthStatus,
  api,
  Channel,
  errorMessage,
  type LintFinding,
  type Procedure,
  type PtyEvent,
  type QueueStatus,
  type Segment,
  type Settings,
  type ShellInfo,
  type SshEntry,
  type Step,
  type Target,
} from './api';
import {
  compareVersions,
  expandVariables,
  formatResult,
  matchPending,
  type PendingRun,
  parseDeepLink,
  sameCommand,
  secretValues,
  seriousFindings,
  unresolvedVariables,
} from './procedure';
import { resolveTerminalTheme, type TerminalThemeDef } from './terminalThemes';

export const RELEASES_URL = 'https://github.com/thinkingreed-inc/handrail-terminal/releases/latest';
export const isMac = navigator.userAgent.includes('Mac');

export type Term = {
  key: number;
  ptyId: number | null;
  logId: string;
  title: string;
  kind: string;
  target: string;
  integration: boolean;
  exited: boolean;
  /** 記録の対象から外す */
  excluded: boolean;
  /** 本体の作業セッション（アプリ側の ID）。記録中だけ */
  clientSessionId: string | null;
  /** 「▶実行」で送って、まだ出力が区切られていないもの */
  pending: PendingRun[];
  /** 画面（xterm.js）へ書く。TerminalView が設定する */
  write: ((data: string) => void) | null;
  focus: (() => void) | null;
  /** 開くまでに届いた出力 */
  buffer: string[];
};

export type ExecRecord = {
  key: string;
  termKey: number;
  clientSessionId: string;
  stepId: string | null;
  command: string | null;
  output: string;
  truncated: boolean;
  exitCode: number | null;
  startedAt: string;
  endedAt: string;
  source: 'BUTTON' | 'TYPED';
  logOffset: number;
};

export type Toast = { id: number; text: string; kind: 'info' | 'error' | 'success' };

export type DialogButton = { label: string; value: string; kind?: 'primary' | 'danger' };
export type DialogState = {
  title: string;
  body: string;
  detail?: string;
  buttons: DialogButton[];
  resolve: (v: string | null) => void;
};

export type CompleteDialog = {
  step: Step;
  clientSessionId: string;
  records: ExecRecord[];
  result: string;
  mode: 'append' | 'replace';
  irregular: boolean;
  irregularNote: string;
  executedCommand: string;
  complete: boolean;
};

const nowIso = () => new Date().toISOString();
const uuid = () => crypto.randomUUID();
const os = () => (isMac ? 'macos' : navigator.userAgent.includes('Windows') ? 'windows' : 'linux');

class Store {
  settings = $state<Settings | null>(null);
  auth = $state<AuthStatus | null>(null);
  shells = $state<ShellInfo[]>([]);
  sshHosts = $state<SshEntry[]>([]);
  sshLoading = $state(false);

  terms = $state<Term[]>([]);
  activeKey = $state<number | null>(null);
  private nextKey = 1;

  procedure = $state<Procedure | null>(null);
  procedureLoading = $state(false);
  /** ステップの送り先の端末（stepId → term key）。この PC だけで覚える */
  stepTargets = $state<Record<string, number>>({});
  records = $state<ExecRecord[]>([]);

  recording = $state<'off' | 'on' | 'paused'>('off');
  recordingStartedAt = $state<number | null>(null);

  queue = $state<QueueStatus>({ pending: 0, failed: 0, blocked: null, message: null });
  toasts = $state<Toast[]>([]);
  private toastId = 1;
  dialog = $state<DialogState | null>(null);
  complete = $state<CompleteDialog | null>(null);

  /** OS がダーク表示か（端末の配色を「OS に合わせる」にしているときに使う） */
  systemDark = $state(false);
  /** 設定画面で選んでいる途中の配色（保存前の見た目の確認用） */
  previewTheme = $state<string | null>(null);

  /** いまの端末の配色 */
  get terminalTheme(): TerminalThemeDef {
    return resolveTerminalTheme(this.previewTheme ?? this.settings?.terminalTheme, this.systemDark);
  }

  view = $state<'main' | 'logs' | 'settings'>('main');
  pickerOpen = $state(false);
  loginInProgress = $state(false);
  clientTooOld = $state<string | null>(null);
  appVersion = $state('');
  /** 端末を閉じたら入れるアップデート */
  deferredUpdate = $state<string | null>(null);

  // ---------------- 起動 ----------------

  async init() {
    this.appVersion = await getVersion();
    this.settings = await api.getSettings();
    this.shells = await api.listShells();
    this.queue = await api.queueStatus();
    await this.refreshAuth();

    await listen<QueueStatus>('queue-status', (e) => (this.queue = e.payload));
    await listen<{ kind: string; message: string }>('queue-error', (e) => this.toast(`本体へ送れなかったものがあります: ${e.payload.message}`, 'error'));
    await listen<{ kind: string; clientSessionId: string; response: unknown }>('queue-job-done', (e) => this.onJobDone(e.payload));
    await listen('auth-changed', () => void this.refreshAuth());
    await listen<string[]>('deep-link', (e) => void this.handleDeepLinks(e.payload));
    await listen<{ recovered: number; removed: number }>('logs-maintenance', (e) => {
      if (e.payload.recovered > 0) this.toast(`前回異常終了した端末のログ ${e.payload.recovered} 件を復旧しました`);
    });

    await getCurrentWindow().onCloseRequested(async (ev) => {
      if (this.recording === 'off' && this.terms.every((t) => t.exited)) return;
      ev.preventDefault();
      const msg =
        this.recording !== 'off'
          ? '記録中です。記録を終了してアプリを閉じますか？（開いている端末は終了します）'
          : '開いている端末は終了します。アプリを閉じますか？';
      const v = await this.ask('終了の確認', msg, [
        { label: 'キャンセル', value: 'cancel' },
        { label: '閉じる', value: 'close', kind: 'danger' },
      ]);
      if (v !== 'close') return;
      if (this.recording !== 'off') await this.stopRecording();
      await getCurrentWindow().destroy();
    });

    void this.loadSshHosts();
    void this.handleDeepLinks(await api.takeLaunchUrls());
    void this.checkLogUsage();
    if (this.settings.autoUpdate) void this.checkForUpdate(false);
  }

  async refreshAuth() {
    try {
      this.auth = await api.authStatus();
    } catch (e) {
      this.toast(errorMessage(e), 'error');
    }
    if (this.auth?.loggedIn) void this.checkClientVersion();
  }

  private async checkClientVersion() {
    try {
      const v = await api.clientVersion();
      this.clientTooOld = compareVersions(this.appVersion, v.minClientVersion) < 0 ? v.minClientVersion : null;
    } catch {
      // 届かないときは判断しない
    }
  }

  private async checkLogUsage() {
    try {
      const u = await api.logsUsage();
      if (u.warnBytes > 0 && u.totalBytes > u.warnBytes) {
        this.toast('ログの合計サイズが上限の目安を超えています。不要なログをログ一覧から削除してください', 'error');
      }
    } catch {
      // 表示だけなので無視
    }
  }

  async loadSshHosts() {
    this.sshLoading = true;
    try {
      this.sshHosts = await api.listSshHosts();
    } finally {
      this.sshLoading = false;
    }
  }

  // ---------------- 通知・確認 ----------------

  toast(text: string, kind: Toast['kind'] = 'info') {
    const id = this.toastId++;
    this.toasts.push({ id, text, kind });
    setTimeout(() => (this.toasts = this.toasts.filter((t) => t.id !== id)), kind === 'error' ? 9000 : 4500);
  }

  ask(title: string, body: string, buttons: DialogButton[], detail?: string): Promise<string | null> {
    return new Promise((resolve) => {
      this.dialog = {
        title,
        body,
        detail,
        buttons,
        resolve: (v) => {
          this.dialog = null;
          resolve(v);
        },
      };
    });
  }

  // ---------------- 端末 ----------------

  get activeTerm(): Term | null {
    return this.terms.find((t) => t.key === this.activeKey) ?? null;
  }

  termByKey(key: number | undefined | null): Term | null {
    return this.terms.find((t) => t.key === key) ?? null;
  }

  async openTerminal(target: Target) {
    const key = this.nextKey++;
    const term: Term = {
      key,
      ptyId: null,
      logId: '',
      title: '起動中…',
      kind: '',
      target: '',
      integration: false,
      exited: false,
      excluded: false,
      clientSessionId: null,
      pending: [],
      write: null,
      focus: null,
      buffer: [],
    };
    this.terms.push(term);
    this.activeKey = key;
    const t = () => this.termByKey(key);
    const ch = new Channel<PtyEvent>();
    ch.onmessage = (ev) => {
      const cur = t();
      if (!cur) return;
      switch (ev.type) {
        case 'data':
          if (cur.write) cur.write(ev.data);
          else cur.buffer.push(ev.data);
          break;
        case 'exit':
          cur.exited = true;
          cur.write?.(`\r\n\x1b[90m[終了しました${ev.code !== null ? `（終了コード ${ev.code}）` : ''}]\x1b[0m\r\n`);
          void this.onTermExit(cur);
          break;
        case 'segment':
          this.onSegment(cur, ev.segment);
          break;
        case 'integration':
          cur.integration = true;
          break;
      }
    };
    try {
      const r = await api.ptySpawn(target, 120, 32, ch);
      const cur = t();
      if (!cur) return;
      Object.assign(cur, { ptyId: r.id, logId: r.logId, title: r.title, kind: r.kind, target: r.target });
      if (this.recording !== 'off') await this.attachSession(cur);
    } catch (e) {
      this.terms = this.terms.filter((x) => x.key !== key);
      if (this.activeKey === key) this.activeKey = this.terms.at(-1)?.key ?? null;
      this.toast(`端末を開けません: ${errorMessage(e)}`, 'error');
    }
  }

  async closeTerminal(key: number) {
    const term = this.termByKey(key);
    if (!term) return;
    if (!term.exited && term.ptyId !== null) {
      const v = await this.ask('端末を閉じる', `「${term.title}」を終了します。よろしいですか？`, [
        { label: 'キャンセル', value: 'cancel' },
        { label: '閉じる', value: 'close', kind: 'danger' },
      ]);
      if (v !== 'close') return;
      await api.ptyKill(term.ptyId);
    }
    this.terms = this.terms.filter((t) => t.key !== key);
    if (this.activeKey === key) this.activeKey = this.terms.at(-1)?.key ?? null;
    void this.maybeInstallDeferredUpdate();
  }

  private async onTermExit(term: Term) {
    if (term.clientSessionId) {
      const cs = term.clientSessionId;
      term.clientSessionId = null;
      await this.pushJob({ type: 'closeSession', clientSessionId: cs, endedAt: nowIso() });
      if (this.settings?.uploadFullLog) await this.pushJob({ type: 'uploadLog', clientSessionId: cs, logId: term.logId });
    }
    void this.maybeInstallDeferredUpdate();
  }

  // ---------------- 手順 ----------------

  async openProcedure(id: string) {
    if (this.recording !== 'off' && this.procedure && this.procedure.id !== id) {
      this.toast('記録中は別の手順を開けません。記録を終了してから開いてください', 'error');
      return;
    }
    this.procedureLoading = true;
    try {
      const p = await api.getProcedure(id);
      if (this.procedure?.id !== p.id) {
        this.records = [];
        this.stepTargets = {};
      }
      this.procedure = p;
      await api.setMaskContext(secretValues(p.variables));
      this.pickerOpen = false;
    } catch (e) {
      this.toast(`手順を開けません: ${errorMessage(e)}`, 'error');
    } finally {
      this.procedureLoading = false;
    }
  }

  async reloadProcedure() {
    if (this.procedure) await this.openProcedure(this.procedure.id);
  }

  closeProcedure() {
    if (this.recording !== 'off') {
      this.toast('記録中は手順を閉じられません', 'error');
      return;
    }
    this.procedure = null;
    this.records = [];
    void api.setMaskContext([]);
  }

  expanded(step: Step): string {
    return expandVariables(step.command, this.procedure?.variables, this.procedure?.executionDate);
  }

  stepRecords(stepId: string): ExecRecord[] {
    return this.records.filter((r) => r.stepId === stepId);
  }

  get unassigned(): ExecRecord[] {
    return this.records.filter((r) => r.stepId === null);
  }

  findings(stepId: string): LintFinding[] {
    return this.procedure?.lint.filter((f) => f.stepId === stepId) ?? [];
  }

  /** ステップのコマンドの送り先 */
  targetTermFor(stepId: string): Term | null {
    const bound = this.termByKey(this.stepTargets[stepId]);
    if (bound && !bound.exited) return bound;
    const a = this.activeTerm;
    return a && !a.exited ? a : null;
  }

  /** 「▶実行」「⎘貼付のみ」 */
  async runStep(step: Step, enter: boolean) {
    const term = this.targetTermFor(step.id);
    if (!term || term.ptyId === null) {
      this.toast('送り先の端末がありません。端末を開いてください', 'error');
      return;
    }
    const cmd = this.expanded(step);
    const missing = unresolvedVariables(cmd);
    if (missing.length > 0) {
      this.toast(`未定義の変数があるため送れません: ${missing.join(', ')}`, 'error');
      return;
    }
    if (enter) {
      const reasons: string[] = [];
      if (this.settings?.confirmDangerous) {
        for (const f of seriousFindings(this.procedure?.lint ?? [], step.id)) reasons.push(`⚠ ${f.title}`);
      }
      if (cmd.includes('\n')) reasons.push('複数行のコマンドです');
      const host = this.procedure?.variables?.HOST;
      if (host !== undefined && term.kind === 'ssh' && !this.hostMatches(term, String(host))) {
        reasons.push(`送り先（${term.target}）が手順の HOST（${host}）と一致しません`);
      }
      if (reasons.length > 0) {
        const v = await this.ask(
          '実行の確認',
          `送り先: ${term.title}\n\n${reasons.join('\n')}`,
          [
            { label: 'キャンセル', value: 'cancel' },
            { label: '実行する', value: 'run', kind: 'danger' },
          ],
          cmd,
        );
        if (v !== 'run') return;
      }
    }
    try {
      const r = await api.ptySend(term.ptyId, cmd, enter, { type: 'step-start', stepId: step.id, order: step.order, enter });
      term.pending.push({ stepId: step.id, command: cmd, t: r.t });
      term.focus?.();
    } catch (e) {
      this.toast(errorMessage(e), 'error');
    }
  }

  private hostMatches(term: Term, host: string): boolean {
    if (term.target === host) return true;
    const entry = this.sshHosts.find((h) => h.alias === term.target);
    return entry?.hostName === host || (entry?.user ? `${entry.user}@${entry.hostName}` === host : false);
  }

  /** 区切られた出力 */
  private onSegment(term: Term, seg: Segment, fallbackStepId: string | null = null) {
    // 切り出した区間の続き（claude などの長いコマンド）は、前の部分と同じステップにする
    const prev = seg.continued ? [...this.records].reverse().find((r) => r.termKey === term.key && r.command === seg.command) : undefined;
    const pend = prev ? null : matchPending(term.pending, seg);
    if (pend) term.pending.shift();
    if (this.recording !== 'on' || !term.clientSessionId || term.excluded) return;
    const stepId = prev ? prev.stepId : (pend?.stepId ?? fallbackStepId);
    const started = this.recordingStartedAt ?? Date.now();
    // ログ時刻（端末の起動からの秒数）は実時刻と直接は結べないので、届いた時刻を基準にする
    const endedAt = new Date();
    const startedAt = new Date(endedAt.getTime() - Math.max(0, (seg.endedAt - seg.startedAt) * 1000));
    const rec: ExecRecord = {
      key: uuid(),
      termKey: term.key,
      clientSessionId: term.clientSessionId,
      stepId,
      command: seg.command ?? pend?.command ?? null,
      output: seg.output,
      truncated: seg.truncated,
      exitCode: seg.exitCode,
      startedAt: (startedAt.getTime() < started ? new Date(started) : startedAt).toISOString(),
      endedAt: endedAt.toISOString(),
      source: prev ? prev.source : pend ? 'BUTTON' : 'TYPED',
      logOffset: seg.startedAt,
    };
    this.records.push(rec);
    void this.pushJob({
      type: 'records',
      clientSessionId: rec.clientSessionId,
      records: [
        {
          idempotencyKey: rec.key,
          stepId: rec.stepId,
          command: rec.command ?? '',
          output: rec.output,
          outputTruncated: rec.truncated,
          exitCode: rec.exitCode,
          startedAt: rec.startedAt,
          endedAt: rec.endedAt,
          source: rec.source,
          logOffset: rec.logOffset,
        },
      ],
    });
  }

  /** 実行記録の割り当てを変える（未割当 → ステップ、ステップ → 手順外） */
  async assign(rec: ExecRecord, stepId: string | null) {
    const r = this.records.find((x) => x.key === rec.key);
    if (!r || r.stepId === stepId) return;
    r.stepId = stepId;
    const term = this.termByKey(r.termKey);
    if (term?.ptyId != null && !term.exited) {
      void api.ptyMark(term.ptyId, { type: 'assign', record: r.key, stepId }).catch(() => {});
    }
    await this.pushJob({ type: 'assignRecord', clientSessionId: r.clientSessionId, idempotencyKey: r.key, stepId });
  }

  /** 「✔完了」「⚠手順外」: 確認画面を開く */
  async openComplete(step: Step, irregular: boolean) {
    if (this.recording === 'off') {
      this.toast('本体に記録するには、先に「記録開始」を押してください', 'error');
      return;
    }
    // 開いている区間（手動の区間や、claude など実行中のコマンド）は、ここまでの内容で切り出して
    // このステップの出力にする
    const term = this.targetTermFor(step.id);
    if (term?.ptyId != null && !term.exited) {
      const seg = await api.ptyCut(term.ptyId).catch(() => null);
      if (seg) this.onSegment(term, seg, step.id);
    }
    const records = this.stepRecords(step.id);
    const clientSessionId = records.at(-1)?.clientSessionId ?? term?.clientSessionId ?? this.terms.find((t) => t.clientSessionId)?.clientSessionId ?? null;
    if (!clientSessionId) {
      this.toast('記録中の端末がありません', 'error');
      return;
    }
    const expected = this.expanded(step);
    const differing = records.find((r) => r.command && !sameCommand(r.command, expected));
    this.complete = {
      step,
      clientSessionId,
      records,
      result: formatResult(records),
      mode: step.result ? 'append' : 'replace',
      irregular: irregular || differing !== undefined,
      irregularNote: differing ? '手順と異なるコマンドを実行しました' : '',
      executedCommand: differing?.command ?? (irregular ? (records.at(-1)?.command ?? '') : ''),
      complete: true,
    };
  }

  async submitComplete() {
    const c = this.complete;
    if (!c) return;
    const body: Record<string, unknown> = {};
    if (c.complete) body.isCompleted = true;
    if (c.result.trim()) {
      body.result = c.result;
      body.resultMode = c.mode;
    }
    if (c.irregular) {
      body.irregular = {
        isIrregular: true,
        irregularNote: c.irregularNote,
        executedCommand: c.executedCommand,
        executedCommandLanguage: c.step.language || 'shell',
      };
    }
    await this.pushJob({ type: 'stepUpdate', clientSessionId: c.clientSessionId, stepId: c.step.id, body });
    const s = this.procedure?.steps.find((x) => x.id === c.step.id);
    if (s) {
      if (c.complete) s.isCompleted = true;
      if (c.irregular) s.isIrregular = true;
    }
    this.complete = null;
    this.toast(this.queue.blocked ? '完了を記録しました（本体には接続できしだい送ります）' : '完了を記録しました', 'success');
  }

  // ---------------- 記録 ----------------

  private async attachSession(term: Term) {
    if (!this.procedure || term.excluded || term.exited || term.ptyId === null) return;
    const cs = uuid();
    term.clientSessionId = cs;
    await this.pushJob({
      type: 'createSession',
      clientSessionId: cs,
      procedureId: this.procedure.id,
      kind: term.kind,
      target: term.target,
      os: os(),
      startedAt: nowIso(),
    });
    await api.logsMarkRecorded(term.logId, this.procedure.id, this.procedure.title, cs).catch(() => {});
    await api.ptyMark(term.ptyId, { type: 'record-start', procedureId: this.procedure.id, clientSessionId: cs }).catch(() => {});
  }

  private async detachSession(term: Term) {
    if (!term.clientSessionId) return;
    const cs = term.clientSessionId;
    term.clientSessionId = null;
    if (term.ptyId !== null && !term.exited) await api.ptyMark(term.ptyId, { type: 'record-stop', clientSessionId: cs }).catch(() => {});
    await this.pushJob({ type: 'closeSession', clientSessionId: cs, endedAt: nowIso() });
  }

  async startRecording() {
    if (!this.procedure) {
      this.pickerOpen = true;
      this.toast('記録する手順を選んでください');
      return;
    }
    if (!this.auth?.loggedIn) {
      const v = await this.ask(
        '本体に未承認です',
        'この端末はまだ本体に承認されていません。記録は端末に溜めておき、承認後に送ります。記録を始めますか？',
        [
          { label: 'キャンセル', value: 'cancel' },
          { label: '記録を始める', value: 'start', kind: 'primary' },
        ],
      );
      if (v !== 'start') return;
    }
    if (this.procedure.status === 'REVIEWED') {
      this.toast('手順のステータスを「作業中」に変更します');
    }
    this.recording = 'on';
    this.recordingStartedAt = Date.now();
    for (const t of this.terms) await this.attachSession(t);
    await this.updateIndicator();
  }

  pauseRecording() {
    if (this.recording !== 'on') return;
    this.recording = 'paused';
    void this.updateIndicator();
  }

  resumeRecording() {
    if (this.recording !== 'paused') return;
    this.recording = 'on';
    void this.updateIndicator();
  }

  async stopRecording() {
    // 実行中のコマンド（claude など）の、ここまでの内容を記録してから止める
    if (this.recording === 'on') await this.cutRunning();
    for (const t of this.terms) await this.detachSession(t);
    this.recording = 'off';
    this.recordingStartedAt = null;
    await this.updateIndicator();
    void this.maybeInstallDeferredUpdate();
  }

  /** 記録中の端末で開いている区間を、ここまでの内容で切り出して記録する */
  private async cutRunning() {
    for (const t of this.terms) {
      if (t.ptyId === null || t.exited || !t.clientSessionId || t.excluded) continue;
      const seg = await api.ptyCut(t.ptyId).catch(() => null);
      if (seg) this.onSegment(t, seg);
    }
  }

  async setExcluded(term: Term, excluded: boolean) {
    term.excluded = excluded;
    if (this.recording === 'off') return;
    if (excluded) await this.detachSession(term);
    else await this.attachSession(term);
  }

  private async updateIndicator() {
    const on = this.recording !== 'off';
    await api.setRecordingIndicator(on).catch(() => {});
    const base = 'Handrail-Terminal';
    await getCurrentWindow()
      .setTitle(on ? `● REC  ${this.procedure?.title ?? ''} — ${base}` : base)
      .catch(() => {});
  }

  // ---------------- 送信キュー ----------------

  private async pushJob(job: Parameters<typeof api.queuePush>[0]) {
    try {
      await api.queuePush(job);
      this.queue = await api.queueStatus();
    } catch (e) {
      this.toast(`送信の準備ができませんでした: ${errorMessage(e)}`, 'error');
    }
  }

  private onJobDone(p: { kind: string; clientSessionId: string; response: unknown }) {
    const resp = p.response as { procedureStatus?: string; step?: Step } | null;
    if (p.kind === 'createSession' && resp?.procedureStatus && this.procedure) {
      this.procedure.status = resp.procedureStatus;
    }
    if (p.kind === 'stepUpdate' && resp?.step && this.procedure) {
      const i = this.procedure.steps.findIndex((s) => s.id === resp.step?.id);
      if (i >= 0) this.procedure.steps[i] = resp.step;
    }
  }

  // ---------------- 承認 ----------------

  async login() {
    this.loginInProgress = true;
    try {
      this.auth = await api.authLogin();
      this.toast('この端末を本体に承認しました', 'success');
      void this.checkClientVersion();
    } catch (e) {
      const err = e as { kind?: string; reason?: string };
      if (err.kind === 'notLoggedIn' && err.reason === 'cancelled') return;
      if (err.kind === 'notLoggedIn' && err.reason === 'timeout') this.toast('承認の待ち時間（5 分）を過ぎました。もう一度やり直してください', 'error');
      else this.toast(errorMessage(e), 'error');
    } finally {
      this.loginInProgress = false;
    }
  }

  async logout() {
    const v = await this.ask(
      '承認の解除',
      'この PC に保存した本体のトークンを消します。本体側の端末一覧からの失効は、本体の画面（プロフィール）で行ってください。',
      [
        { label: 'キャンセル', value: 'cancel' },
        { label: '解除する', value: 'logout', kind: 'danger' },
      ],
    );
    if (v !== 'logout') return;
    await api.authLogout();
    await this.refreshAuth();
  }

  async saveSettings(s: Settings) {
    try {
      const before = this.settings?.serverUrl;
      this.settings = await api.setSettings(s);
      if (before !== this.settings.serverUrl) await this.refreshAuth();
      this.toast('設定を保存しました', 'success');
      return true;
    } catch (e) {
      this.toast(errorMessage(e), 'error');
      return false;
    }
  }

  // ---------------- URL スキーム ----------------

  async handleDeepLinks(urls: string[]) {
    for (const url of urls) {
      const r = parseDeepLink(url, this.auth?.origin ?? '');
      if ('error' in r) {
        this.toast(`リンクを開けません: ${r.error}`, 'error');
        continue;
      }
      if (!this.auth?.loggedIn) {
        this.toast('手順を開くには、先にこの端末を本体に承認してください（設定）', 'error');
        continue;
      }
      await getCurrentWindow().setFocus().catch(() => {});
      await this.openProcedure(r.procedureId);
    }
  }

  // ---------------- アップデート ----------------

  private get busy(): boolean {
    return this.recording !== 'off' || this.terms.some((t) => !t.exited);
  }

  async checkForUpdate(manual: boolean) {
    let update: Awaited<ReturnType<typeof checkUpdate>>;
    try {
      update = await checkUpdate();
    } catch (e) {
      if (manual) this.toast(`アップデートを確認できません: ${errorMessage(e)}`, 'error');
      return;
    }
    if (this.settings) {
      this.settings.lastUpdateCheck = nowIso();
      void api.setSettings($state.snapshot(this.settings)).catch(() => {});
    }
    if (!update) {
      if (manual) this.toast(`最新のバージョン（${this.appVersion}）です`);
      return;
    }
    if (!(await api.isInstalled())) {
      const v = await this.ask('アップデート', `新しいバージョン ${update.version} があります（いまは ${update.currentVersion}）。インストールせずに使う版なので、自動では更新できません。リリースのページを開きますか？`, [
        { label: 'あとで', value: 'later' },
        { label: 'ページを開く', value: 'open', kind: 'primary' },
      ]);
      if (v === 'open') await openUrl(RELEASES_URL);
      return;
    }
    // 作業中の端末が消えると事故になるので、記録中・端末が開いている間は入れない（仕様書 §12.4）
    if (this.busy) {
      const v = await this.ask(
        'アップデート',
        `新しいバージョン ${update.version} があります（いまは ${update.currentVersion}）。\n記録中または開いている端末があるため、今は更新できません。`,
        [
          { label: '次回起動時に', value: 'later' },
          { label: '端末をすべて閉じたら更新', value: 'defer', kind: 'primary' },
        ],
      );
      if (v === 'defer') {
        this.deferredUpdate = update.version;
        this.toast('記録を終了し、すべての端末を閉じると更新します');
      }
      return;
    }
    await this.installUpdate(update);
  }

  private async maybeInstallDeferredUpdate() {
    if (!this.deferredUpdate || this.busy) return;
    this.deferredUpdate = null;
    await this.checkForUpdate(true);
  }

  private async installUpdate(update: NonNullable<Awaited<ReturnType<typeof checkUpdate>>>) {
    const v = await this.ask('アップデート', `バージョン ${update.version} に更新して再起動しますか？`, [
      { label: 'あとで', value: 'later' },
      { label: '更新して再起動', value: 'install', kind: 'primary' },
    ]);
    if (v !== 'install') return;
    this.toast(`バージョン ${update.version} をダウンロードしています…`);
    try {
      await api.prepareForUpdate();
      await update.downloadAndInstall();
      await relaunch();
    } catch (e) {
      this.toast(`更新できませんでした: ${errorMessage(e)}`, 'error');
    }
  }
}

export const store = new Store();
