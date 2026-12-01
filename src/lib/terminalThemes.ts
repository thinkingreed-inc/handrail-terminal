// 端末（xterm.js）の配色。設定の terminalTheme に id を保存する
import type { ITheme } from '@xterm/xterm';

export type TerminalThemeDef = {
  id: string;
  label: string;
  dark: boolean;
  theme: ITheme;
};

const githubLight: ITheme = {
  background: '#f3f4f6', foreground: '#1f2328', cursor: '#1f2328', cursorAccent: '#f3f4f6', selectionBackground: '#b6cdf5',
  black: '#24292f', red: '#cf222e', green: '#116329', yellow: '#7d4e00', blue: '#0969da', magenta: '#8250df', cyan: '#1b7c83', white: '#6e7781',
  brightBlack: '#57606a', brightRed: '#a40e26', brightGreen: '#1a7f37', brightYellow: '#633c01', brightBlue: '#218bff', brightMagenta: '#a475f9', brightCyan: '#3192aa', brightWhite: '#8c959f',
};

const githubDark: ITheme = {
  background: '#191a1d', foreground: '#e3e5e8', cursor: '#e3e5e8', cursorAccent: '#191a1d', selectionBackground: '#2f4a78',
  black: '#484f58', red: '#ff7b72', green: '#3fb950', yellow: '#d29922', blue: '#58a6ff', magenta: '#bc8cff', cyan: '#39c5cf', white: '#b1bac4',
  brightBlack: '#6e7681', brightRed: '#ffa198', brightGreen: '#56d364', brightYellow: '#e3b341', brightBlue: '#79c0ff', brightMagenta: '#d2a8ff', brightCyan: '#56d4dd', brightWhite: '#f0f6fc',
};

/** OS の配色に合わせる */
export const AUTO_THEME = 'auto';
/** 既定の配色 */
export const DEFAULT_THEME = 'dark';

export const TERMINAL_THEMES: TerminalThemeDef[] = [
  { id: 'light', label: 'ライト', dark: false, theme: githubLight },
  { id: 'dark', label: 'ダーク', dark: true, theme: githubDark },
  {
    id: 'campbell',
    label: 'Campbell（Windows ターミナル風）',
    dark: true,
    theme: {
      background: '#0c0c0c', foreground: '#cccccc', cursor: '#ffffff', cursorAccent: '#0c0c0c', selectionBackground: '#3a3a3a',
      black: '#0c0c0c', red: '#c50f1f', green: '#13a10e', yellow: '#c19c00', blue: '#0037da', magenta: '#881798', cyan: '#3a96dd', white: '#cccccc',
      brightBlack: '#767676', brightRed: '#e74856', brightGreen: '#16c60c', brightYellow: '#f9f1a5', brightBlue: '#3b78ff', brightMagenta: '#b4009e', brightCyan: '#61d6d6', brightWhite: '#f2f2f2',
    },
  },
  {
    id: 'powershell',
    label: 'PowerShell（青）',
    dark: true,
    theme: {
      background: '#012456', foreground: '#eeedf0', cursor: '#fedba9', cursorAccent: '#012456', selectionBackground: '#264f78',
      black: '#0c0c0c', red: '#c50f1f', green: '#13a10e', yellow: '#c19c00', blue: '#0037da', magenta: '#881798', cyan: '#3a96dd', white: '#cccccc',
      brightBlack: '#767676', brightRed: '#e74856', brightGreen: '#16c60c', brightYellow: '#f9f1a5', brightBlue: '#3b78ff', brightMagenta: '#b4009e', brightCyan: '#61d6d6', brightWhite: '#f2f2f2',
    },
  },
  {
    id: 'solarized-light',
    label: 'Solarized ライト',
    dark: false,
    theme: {
      background: '#fdf6e3', foreground: '#586e75', cursor: '#586e75', cursorAccent: '#fdf6e3', selectionBackground: '#eee8d5',
      black: '#073642', red: '#dc322f', green: '#859900', yellow: '#b58900', blue: '#268bd2', magenta: '#d33682', cyan: '#2aa198', white: '#eee8d5',
      brightBlack: '#002b36', brightRed: '#cb4b16', brightGreen: '#586e75', brightYellow: '#657b83', brightBlue: '#839496', brightMagenta: '#6c71c4', brightCyan: '#93a1a1', brightWhite: '#fdf6e3',
    },
  },
  {
    id: 'solarized-dark',
    label: 'Solarized ダーク',
    dark: true,
    theme: {
      background: '#002b36', foreground: '#839496', cursor: '#93a1a1', cursorAccent: '#002b36', selectionBackground: '#073642',
      black: '#073642', red: '#dc322f', green: '#859900', yellow: '#b58900', blue: '#268bd2', magenta: '#d33682', cyan: '#2aa198', white: '#eee8d5',
      brightBlack: '#586e75', brightRed: '#cb4b16', brightGreen: '#859900', brightYellow: '#b58900', brightBlue: '#268bd2', brightMagenta: '#6c71c4', brightCyan: '#2aa198', brightWhite: '#fdf6e3',
    },
  },
  {
    id: 'one-dark',
    label: 'One Dark',
    dark: true,
    theme: {
      background: '#282c34', foreground: '#abb2bf', cursor: '#528bff', cursorAccent: '#282c34', selectionBackground: '#3e4451',
      black: '#282c34', red: '#e06c75', green: '#98c379', yellow: '#e5c07b', blue: '#61afef', magenta: '#c678dd', cyan: '#56b6c2', white: '#abb2bf',
      brightBlack: '#5c6370', brightRed: '#e06c75', brightGreen: '#98c379', brightYellow: '#e5c07b', brightBlue: '#61afef', brightMagenta: '#c678dd', brightCyan: '#56b6c2', brightWhite: '#ffffff',
    },
  },
  {
    id: 'dracula',
    label: 'Dracula',
    dark: true,
    theme: {
      background: '#282a36', foreground: '#f8f8f2', cursor: '#f8f8f2', cursorAccent: '#282a36', selectionBackground: '#44475a',
      black: '#21222c', red: '#ff5555', green: '#50fa7b', yellow: '#f1fa8c', blue: '#bd93f9', magenta: '#ff79c6', cyan: '#8be9fd', white: '#f8f8f2',
      brightBlack: '#6272a4', brightRed: '#ff6e6e', brightGreen: '#69ff94', brightYellow: '#ffffa5', brightBlue: '#d6acff', brightMagenta: '#ff92df', brightCyan: '#a4ffff', brightWhite: '#ffffff',
    },
  },
  {
    id: 'nord',
    label: 'Nord',
    dark: true,
    theme: {
      background: '#2e3440', foreground: '#d8dee9', cursor: '#d8dee9', cursorAccent: '#2e3440', selectionBackground: '#434c5e',
      black: '#3b4252', red: '#bf616a', green: '#a3be8c', yellow: '#ebcb8b', blue: '#81a1c1', magenta: '#b48ead', cyan: '#88c0d0', white: '#e5e9f0',
      brightBlack: '#4c566a', brightRed: '#bf616a', brightGreen: '#a3be8c', brightYellow: '#ebcb8b', brightBlue: '#81a1c1', brightMagenta: '#b48ead', brightCyan: '#8fbcbb', brightWhite: '#eceff4',
    },
  },
  {
    id: 'monokai',
    label: 'Monokai',
    dark: true,
    theme: {
      background: '#272822', foreground: '#f8f8f2', cursor: '#f8f8f0', cursorAccent: '#272822', selectionBackground: '#49483e',
      black: '#272822', red: '#f92672', green: '#a6e22e', yellow: '#f4bf75', blue: '#66d9ef', magenta: '#ae81ff', cyan: '#a1efe4', white: '#f8f8f2',
      brightBlack: '#75715e', brightRed: '#f92672', brightGreen: '#a6e22e', brightYellow: '#f4bf75', brightBlue: '#66d9ef', brightMagenta: '#ae81ff', brightCyan: '#a1efe4', brightWhite: '#f9f8f5',
    },
  },
];

const byId = (id: string) => TERMINAL_THEMES.find((t) => t.id === id) as TerminalThemeDef;

/** 設定の id から配色を決める。auto は OS の配色に合わせ、未設定・知らない id は既定（ダーク） */
export function resolveTerminalTheme(id: string | null | undefined, systemDark: boolean): TerminalThemeDef {
  if (id === AUTO_THEME) return byId(systemDark ? 'dark' : 'light');
  return TERMINAL_THEMES.find((t) => t.id === id) ?? byId(DEFAULT_THEME);
}

// ---------------- アプリ全体の配色 ----------------

/** アプリの CSS 変数（app.css の :root と同じ名前） */
export type AppPalette = {
  bg: string;
  panel: string;
  'panel-2': string;
  border: string;
  text: string;
  muted: string;
  accent: string;
  'accent-text': string;
  ok: string;
  warn: string;
  danger: string;
  rec: string;
  pause: string;
  'term-bg': string;
  shadow: string;
};

/** 既定のライト・ダークは、これまでのアプリの配色そのまま */
const FIXED_PALETTES: Record<string, AppPalette> = {
  light: {
    bg: '#f6f7f9', panel: '#ffffff', 'panel-2': '#eef0f4', border: '#d8dce3', text: '#1d2330', muted: '#667085',
    accent: '#2b5fd9', 'accent-text': '#ffffff', ok: '#1a7f37', warn: '#9a6700', danger: '#c62828',
    rec: '#d92d2d', pause: '#c98a00', 'term-bg': '#f3f4f6', shadow: '0 8px 28px rgba(16, 24, 40, 0.18)',
  },
  dark: {
    bg: '#15171c', panel: '#1c1f26', 'panel-2': '#252933', border: '#343a46', text: '#e4e7ec', muted: '#98a2b3',
    accent: '#6b9bff', 'accent-text': '#0d1220', ok: '#4ac26b', warn: '#e3b341', danger: '#ff6b6b',
    rec: '#e5484d', pause: '#d29922', 'term-bg': '#191a1d', shadow: '0 8px 28px rgba(0, 0, 0, 0.5)',
  },
};

function parseHex(c: string): [number, number, number] {
  const n = Number.parseInt(c.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** a と b を t（0〜1、b の割合）で混ぜる */
export function mix(a: string, b: string, t: number): string {
  const x = parseHex(a);
  const y = parseHex(b);
  return `#${x
    .map((v, i) => Math.round(v + (y[i] - v) * t).toString(16).padStart(2, '0'))
    .join('')}`;
}

/** 相対輝度（WCAG） */
export function luminance(c: string): number {
  const [r, g, b] = parseHex(c).map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** コントラスト比（WCAG、1〜21） */
export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

/** fg が bg の上で読める（4.5:1 以上）まで、文字色の側へ寄せる。文字色でも足りなければ白か黒へ寄せる */
function readable(fg: string, bg: string, text: string): string {
  const target = contrast(text, bg) >= 4.6 ? text : luminance(bg) < 0.18 ? '#ffffff' : '#000000';
  let c = fg;
  for (let t = 0.1; contrast(c, bg) < 4.5 && t <= 1.0001; t += 0.1) c = mix(fg, target, t);
  return c;
}

/** 配色からアプリ全体の色を作る。パネル・枠線は背景と文字色を混ぜ、強調色は端末の青・緑・黄・赤から取る */
export function appPalette(def: TerminalThemeDef): AppPalette {
  const fixed = FIXED_PALETTES[def.id];
  if (fixed) return fixed;
  const t = def.theme as Required<Pick<ITheme, 'background' | 'foreground' | 'blue' | 'brightBlue' | 'green' | 'yellow' | 'red'>>;
  const bgBase = t.background;
  const text = t.foreground;
  const panel = def.dark ? mix(bgBase, text, 0.04) : mix(bgBase, '#ffffff', 0.5);
  const bg = def.dark ? mix(bgBase, '#000000', 0.15) : mix(bgBase, text, 0.03);
  const accent = readable(def.dark ? t.brightBlue : t.blue, panel, text);
  return {
    bg,
    panel,
    'panel-2': mix(panel, text, 0.08),
    border: mix(panel, text, 0.2),
    text,
    muted: readable(mix(text, panel, 0.35), panel, text),
    accent,
    'accent-text': contrast('#ffffff', accent) >= contrast(bgBase, accent) ? '#ffffff' : bgBase,
    ok: readable(t.green, panel, text),
    warn: readable(t.yellow, panel, text),
    danger: readable(t.red, panel, text),
    rec: def.dark ? '#e5484d' : '#d92d2d',
    pause: def.dark ? '#d29922' : '#c98a00',
    'term-bg': mix(panel, text, 0.05),
    shadow: def.dark ? '0 8px 28px rgba(0, 0, 0, 0.5)' : '0 8px 28px rgba(16, 24, 40, 0.18)',
  };
}

/** アプリ全体に配色を当てる（:root の CSS 変数を上書きする） */
export function applyAppPalette(def: TerminalThemeDef, root: HTMLElement = document.documentElement) {
  const p = appPalette(def);
  for (const [k, v] of Object.entries(p)) root.style.setProperty(`--${k}`, v);
  root.style.colorScheme = def.dark ? 'dark' : 'light';
  root.dataset.theme = def.dark ? 'dark' : 'light';
}
