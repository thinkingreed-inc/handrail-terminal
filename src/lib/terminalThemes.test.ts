import { describe, expect, it } from 'vitest';
import { AUTO_THEME, appPalette, contrast, DEFAULT_THEME, mix, resolveTerminalTheme, TERMINAL_THEMES } from './terminalThemes';

const HEX = /^#[0-9a-f]{6}$/;
const KEYS = [
  'background', 'foreground', 'cursor', 'selectionBackground',
  'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
  'brightBlack', 'brightRed', 'brightGreen', 'brightYellow', 'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite',
] as const;

describe('resolveTerminalTheme', () => {
  it('auto は OS の配色に合わせる', () => {
    expect(resolveTerminalTheme(AUTO_THEME, true).id).toBe('dark');
    expect(resolveTerminalTheme(AUTO_THEME, false).id).toBe('light');
  });

  it('選んだ配色は OS の配色に関係なく使う', () => {
    expect(resolveTerminalTheme('solarized-light', true).id).toBe('solarized-light');
    expect(resolveTerminalTheme('dracula', false).id).toBe('dracula');
  });

  it('知らない id・未設定は、OS の配色に関係なく既定のダーク', () => {
    expect(DEFAULT_THEME).toBe('dark');
    expect(resolveTerminalTheme('no-such-theme', false).id).toBe('dark');
    expect(resolveTerminalTheme(undefined, false).id).toBe('dark');
    expect(resolveTerminalTheme(null, true).id).toBe('dark');
  });
});

describe('TERMINAL_THEMES', () => {
  it('id は重複せず、auto を含まない', () => {
    const ids = TERMINAL_THEMES.map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).not.toContain(AUTO_THEME);
  });

  it.each(TERMINAL_THEMES.map((t) => [t.id, t] as const))('%s は 16 色と前景・背景がそろっている', (_id, t) => {
    for (const k of KEYS) expect(t.theme[k], k).toMatch(HEX);
  });

  it.each(TERMINAL_THEMES.map((t) => [t.id, t] as const))('%s は前景と背景が違う色', (_id, t) => {
    expect(t.theme.foreground).not.toBe(t.theme.background);
  });
});

describe('appPalette（アプリ全体の配色）', () => {
  it('ライト・ダークは、これまでのアプリの配色そのまま', () => {
    expect(appPalette(resolveTerminalTheme('light', false)).bg).toBe('#f6f7f9');
    expect(appPalette(resolveTerminalTheme('dark', false)).bg).toBe('#15171c');
    expect(appPalette(resolveTerminalTheme('dark', false)).accent).toBe('#6b9bff');
  });

  it('ほかの配色は、端末の色からアプリの色を作る', () => {
    const d = resolveTerminalTheme('dracula', false);
    const p = appPalette(d);
    expect(p.text).toBe(d.theme.foreground);
    expect(p.panel).not.toBe(appPalette(resolveTerminalTheme('dark', false)).panel);
  });

  it.each(TERMINAL_THEMES.map((t) => [t.id, t] as const))('%s: 文字・強調色がパネルの上で読める（4.5:1 以上）', (_id, t) => {
    const p = appPalette(t);
    for (const k of ['text', 'muted', 'accent', 'ok', 'warn', 'danger'] as const) {
      expect(contrast(p[k], p.panel), k).toBeGreaterThanOrEqual(4.5);
    }
    expect(contrast(p['accent-text'], p.accent), 'accent-text').toBeGreaterThanOrEqual(3);
  });

  it.each(TERMINAL_THEMES.map((t) => [t.id, t] as const))('%s: 色はすべて #rrggbb（影を除く）', (_id, t) => {
    const p = appPalette(t);
    for (const [k, v] of Object.entries(p)) {
      if (k !== 'shadow') expect(v, k).toMatch(HEX);
    }
  });

  it('mix と contrast', () => {
    expect(mix('#000000', '#ffffff', 0.5)).toBe('#808080');
    expect(mix('#102030', '#102030', 0.3)).toBe('#102030');
    expect(contrast('#000000', '#ffffff')).toBeCloseTo(21, 5);
    expect(contrast('#777777', '#777777')).toBeCloseTo(1, 5);
  });
});
