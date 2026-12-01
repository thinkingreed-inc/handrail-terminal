import { describe, expect, it } from 'vitest';
import { AUTO_THEME, DEFAULT_THEME, resolveTerminalTheme, TERMINAL_THEMES } from './terminalThemes';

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
