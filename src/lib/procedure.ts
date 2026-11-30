// 手順書まわりの純粋な処理（テスト対象）

import type { LintFinding, Procedure, Segment, Step } from './api';

export type VariableValue = string | number | boolean;

/**
 * 変数展開。本体の src/lib/variables.ts と同じ規則:
 * `{{ 名前 }}`（前後の空白は無視）を置換、システム変数 YYYYMMDD は executionDate（なければ今日）のローカル日付、
 * カスタム変数が優先、未定義はそのまま残す。
 */
export function expandVariables(text: string, vars: Record<string, VariableValue> | null | undefined, executionDate: string | null | undefined, now = new Date()): string {
  const d = executionDate ? new Date(executionDate) : now;
  const yyyymmdd = `${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, '0')}${String(d.getDate()).padStart(2, '0')}`;
  const all: Record<string, VariableValue> = { YYYYMMDD: yyyymmdd, ...(vars ?? {}) };
  return text.replace(/\{\{([^}]+)\}\}/g, (m, name: string) => {
    const n = name.trim();
    return Object.prototype.hasOwnProperty.call(all, n) ? String(all[n]) : m;
  });
}

/** 展開後も残っている（未定義の）変数名 */
export function unresolvedVariables(expanded: string): string[] {
  return [...new Set([...expanded.matchAll(/\{\{([^}]+)\}\}/g)].map((m) => m[1].trim()))];
}

/** 秘密扱いの変数名か（Rust 側 handrail_core::mask::is_secret_name と同じ） */
export function isSecretName(name: string): boolean {
  const n = name.toUpperCase();
  return ['PASS', 'SECRET', 'TOKEN', 'PRIVATE', 'CREDENTIAL', 'APIKEY', 'API_KEY', 'ACCESS_KEY'].some((k) => n.includes(k));
}

export function secretValues(vars: Record<string, VariableValue> | null | undefined): string[] {
  return Object.entries(vars ?? {})
    .filter(([k]) => isSecretName(k))
    .map(([, v]) => String(v))
    .filter((v) => v.length > 0);
}

/** 比較用にコマンドを正規化する（前後の空白・連続する空白・行末の空白をそろえる） */
export function normalizeCommand(c: string): string {
  return c
    .replace(/\r\n/g, '\n')
    .split('\n')
    .map((l) => l.trim().replace(/\s+/g, ' '))
    .filter((l) => l.length > 0)
    .join('\n');
}

export function sameCommand(a: string | null | undefined, b: string | null | undefined): boolean {
  return normalizeCommand(a ?? '') === normalizeCommand(b ?? '');
}

/** 確認ダイアログを出すべき指摘（危険なコマンドなど）。重大度 CRITICAL / HIGH のもの */
export function seriousFindings(lint: LintFinding[], stepId: string): LintFinding[] {
  return lint.filter((f) => f.stepId === stepId && (f.severity === 'CRITICAL' || f.severity === 'HIGH'));
}

/** 次に実行するステップ（無効・完了済みを除いた最初のもの） */
export function nextStep(p: Procedure, done: (s: Step) => boolean): Step | null {
  return [...p.steps].sort((a, b) => a.order - b.order).find((s) => !s.isDisabled && !done(s)) ?? null;
}

/** 本体の Step.result に入れる文字列（`$ コマンド` の後に出力） */
export function formatResult(records: { command: string | null; output: string; exitCode: number | null }[]): string {
  return records
    .map((r) => {
      const head = r.command ? `$ ${r.command}` : '';
      const tail = r.exitCode !== null && r.exitCode !== 0 ? `\n（終了コード ${r.exitCode}）` : '';
      return [head, r.output].filter((x) => x.length > 0).join('\n') + tail;
    })
    .join('\n\n');
}

export type PendingRun = { stepId: string; command: string; t: number };

/**
 * 区切った出力を、「▶実行」で送ったステップに割り当てるか決める。
 * 送った後に始まった最初の区間を、送った順に割り当てる（手動の区間は必ず送ったものに対応する）
 */
export function matchPending(pending: PendingRun[], seg: Segment): PendingRun | null {
  const first = pending[0];
  if (!first) return null;
  if (seg.source === 'manual') return first;
  // 送るより前に始まっていたコマンド（手で打って実行中だったもの）は対象外。少しの時刻のずれは許す
  return seg.startedAt >= first.t - 0.5 ? first : null;
}

/** バイト数を読みやすく */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

/** バージョンの比較（a < b なら負） */
export function compareVersions(a: string, b: string): number {
  const pa = a.split('.').map((x) => Number.parseInt(x, 10) || 0);
  const pb = b.split('.').map((x) => Number.parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/**
 * `handrail-terminal://open?procedure=<id>&origin=<本体のオリジン>` を読む。
 * 設定している本体と同じオリジンのときだけ手順 ID を返す（仕様書 §9.1.7）
 */
export function parseDeepLink(url: string, serverOrigin: string): { procedureId: string } | { error: string } {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return { error: 'URL の形式が正しくありません' };
  }
  if (u.protocol !== 'handrail-terminal:') return { error: '対応していない URL です' };
  const action = (u.hostname || u.pathname.replace(/^\/+/, '')).toLowerCase();
  if (action !== 'open') return { error: '対応していない操作です' };
  const id = u.searchParams.get('procedure') ?? '';
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(id)) return { error: '手順の ID が正しくありません' };
  const origin = u.searchParams.get('origin') ?? '';
  if (!serverOrigin || origin !== serverOrigin) return { error: `設定している本体（${serverOrigin || '未設定'}）とは別の本体からのリンクです` };
  return { procedureId: id };
}
