import { describe, expect, it } from 'vitest';
import type { LintFinding, Procedure, Segment } from './api';
import {
  compareVersions,
  expandVariables,
  formatBytes,
  formatResult,
  isSecretName,
  matchPending,
  nextStep,
  normalizeCommand,
  parseDeepLink,
  sameCommand,
  secretValues,
  seriousFindings,
  unresolvedVariables,
} from './procedure';

describe('expandVariables（本体と同じ規則）', () => {
  it('カスタム変数を展開し、前後の空白を無視する', () => {
    expect(expandVariables('ssh {{HOST}} && cd {{ DIR }}', { HOST: 'web01', DIR: '/opt' }, null)).toBe('ssh web01 && cd /opt');
  });
  it('YYYYMMDD は executionDate のローカル日付', () => {
    const d = new Date(2026, 10, 30, 9, 0, 0);
    expect(expandVariables('backup_{{YYYYMMDD}}.tar', {}, d.toISOString())).toBe('backup_20261130.tar');
  });
  it('executionDate がなければ今日', () => {
    expect(expandVariables('{{YYYYMMDD}}', {}, null, new Date(2026, 0, 5))).toBe('20260105');
  });
  it('カスタム変数が優先', () => {
    expect(expandVariables('{{YYYYMMDD}}', { YYYYMMDD: 'x' }, null)).toBe('x');
  });
  it('未定義は残し、未解決として検出できる', () => {
    const s = expandVariables('echo {{A}} {{B}} {{B}}', { A: 1 }, null);
    expect(s).toBe('echo 1 {{B}} {{B}}');
    expect(unresolvedVariables(s)).toEqual(['B']);
  });
  it('数値・真偽値も文字列にする', () => {
    expect(expandVariables('{{N}} {{F}}', { N: 3, F: false }, null)).toBe('3 false');
  });
  it('Object のプロトタイプの名前に反応しない', () => {
    expect(expandVariables('{{toString}}', {}, null)).toBe('{{toString}}');
  });
});

describe('秘密の変数', () => {
  it('名前で判定する', () => {
    expect(isSecretName('DB_PASSWORD')).toBe(true);
    expect(isSecretName('api_key')).toBe(true);
    expect(isSecretName('HOST')).toBe(false);
  });
  it('秘密の値だけを集める', () => {
    expect(secretValues({ HOST: 'web01', DB_PASSWORD: 'pw1234', TOKEN: '' })).toEqual(['pw1234']);
    expect(secretValues(null)).toEqual([]);
  });
});

describe('コマンドの比較', () => {
  it('空白の違いを無視する', () => {
    expect(normalizeCommand('  ls   -l  \r\n\n cd  /x ')).toBe('ls -l\ncd /x');
    expect(sameCommand('ls  -l', 'ls -l ')).toBe(true);
    expect(sameCommand('ls -l', 'ls -la')).toBe(false);
    expect(sameCommand(null, '')).toBe(true);
  });
});

describe('seriousFindings', () => {
  const f = (stepId: string | null, severity: LintFinding['severity']): LintFinding => ({
    ruleId: 'r',
    severity,
    category: 'DESTRUCTIVE',
    stepId,
    stepOrder: 1,
    title: 't',
    detail: '',
    suggestion: '',
  });
  it('そのステップの CRITICAL / HIGH だけ', () => {
    const lint = [f('s1', 'CRITICAL'), f('s1', 'MEDIUM'), f('s2', 'HIGH'), f(null, 'CRITICAL'), f('s1', 'HIGH')];
    expect(seriousFindings(lint, 's1').map((x) => x.severity)).toEqual(['CRITICAL', 'HIGH']);
  });
});

describe('nextStep', () => {
  const proc = (): Procedure => ({
    id: 'p',
    title: 't',
    status: 'IN_PROGRESS',
    executionDate: null,
    variables: {},
    lint: [],
    steps: [
      { id: 'c', order: 3, title: null, description: '', command: 'c', language: 'shell', isDisabled: false, isCompleted: false, isIrregular: false, result: null, executedBy: null, executedAt: null, rollbackDescription: null, rollbackCommand: null, rollbackLanguage: null },
      { id: 'a', order: 1, title: null, description: '', command: 'a', language: 'shell', isDisabled: false, isCompleted: true, isIrregular: false, result: null, executedBy: null, executedAt: null, rollbackDescription: null, rollbackCommand: null, rollbackLanguage: null },
      { id: 'b', order: 2, title: null, description: '', command: 'b', language: 'shell', isDisabled: true, isCompleted: false, isIrregular: false, result: null, executedBy: null, executedAt: null, rollbackDescription: null, rollbackCommand: null, rollbackLanguage: null },
    ],
  });
  it('順序どおりで、無効・完了済みを飛ばす', () => {
    expect(nextStep(proc(), (s) => s.isCompleted)?.id).toBe('c');
    expect(nextStep(proc(), () => true)).toBeNull();
  });
});

describe('formatResult', () => {
  it('コマンドと出力、失敗時の終了コード', () => {
    expect(
      formatResult([
        { command: 'ls', output: 'a\nb', exitCode: 0 },
        { command: 'false', output: '', exitCode: 1 },
        { command: null, output: 'x', exitCode: null },
      ]),
    ).toBe('$ ls\na\nb\n\n$ false\n（終了コード 1）\n\nx');
  });
});

describe('matchPending', () => {
  const seg = (startedAt: number, source: Segment['source'] = 'integration'): Segment => ({
    command: 'x',
    output: '',
    truncated: false,
    exitCode: 0,
    startedAt,
    endedAt: startedAt + 1,
    source,
    partial: false,
    continued: false,
  });
  it('送った後に始まった区間を割り当てる', () => {
    const p = [{ stepId: 's1', command: 'x', t: 10 }];
    expect(matchPending(p, seg(10.2))?.stepId).toBe('s1');
    expect(matchPending(p, seg(9.8))?.stepId).toBe('s1'); // 少しのずれは許す
  });
  it('送る前から実行中だった区間は割り当てない', () => {
    expect(matchPending([{ stepId: 's1', command: 'x', t: 10 }], seg(3))).toBeNull();
  });
  it('手動の区間は必ず送ったものに対応する', () => {
    expect(matchPending([{ stepId: 's1', command: 'x', t: 10 }], seg(3, 'manual'))?.stepId).toBe('s1');
  });
  it('送っていなければ割り当てない', () => {
    expect(matchPending([], seg(10))).toBeNull();
  });
});

describe('parseDeepLink', () => {
  const origin = 'https://handrail.example.com';
  it('同じ本体からのリンクなら手順 ID を返す', () => {
    expect(parseDeepLink(`handrail-terminal://open?procedure=abc-123&origin=${encodeURIComponent(origin)}`, origin)).toEqual({ procedureId: 'abc-123' });
  });
  it('別の本体からのリンクは拒否する', () => {
    expect(parseDeepLink('handrail-terminal://open?procedure=abc&origin=https%3A%2F%2Fevil.example', origin)).toHaveProperty('error');
    expect(parseDeepLink('handrail-terminal://open?procedure=abc', origin)).toHaveProperty('error');
    expect(parseDeepLink(`handrail-terminal://open?procedure=abc&origin=${encodeURIComponent(origin)}`, '')).toHaveProperty('error');
  });
  it('開く以外の操作や不正な ID は拒否する', () => {
    expect(parseDeepLink(`handrail-terminal://run?procedure=abc&origin=${encodeURIComponent(origin)}`, origin)).toHaveProperty('error');
    expect(parseDeepLink(`handrail-terminal://open?procedure=..%2Fx&origin=${encodeURIComponent(origin)}`, origin)).toHaveProperty('error');
    expect(parseDeepLink('https://example.com/open?procedure=abc', origin)).toHaveProperty('error');
    expect(parseDeepLink('not a url', origin)).toHaveProperty('error');
  });
});

describe('その他', () => {
  it('formatBytes', () => {
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(2048)).toBe('2.0 KB');
    expect(formatBytes(5 * 1024 * 1024)).toBe('5.0 MB');
  });
  it('compareVersions', () => {
    expect(compareVersions('0.1.0', '0.2.0')).toBeLessThan(0);
    expect(compareVersions('1.10.0', '1.9.9')).toBeGreaterThan(0);
    expect(compareVersions('1.0', '1.0.0')).toBe(0);
  });
});
