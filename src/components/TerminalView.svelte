<script lang="ts">
  // 1 つの端末の画面（xterm.js）。mark-shell の TerminalView をもとにしている
  import { onDestroy, onMount } from 'svelte';
  import { Terminal, type ITheme } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import { WebLinksAddon } from '@xterm/addon-web-links';
  import { Unicode11Addon } from '@xterm/addon-unicode11';
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { api } from '../lib/api';
  import { isMac, store, type Term } from '../lib/store.svelte';

  let { term: t, active }: { term: Term; active: boolean } = $props();

  let host: HTMLDivElement;
  let xterm: Terminal;
  let fit: FitAddon;
  let observer: ResizeObserver;

  const light: ITheme = {
    background: '#f3f4f6', foreground: '#1f2328', cursor: '#1f2328', selectionBackground: '#b6cdf5',
    black: '#24292f', red: '#cf222e', green: '#116329', yellow: '#7d4e00', blue: '#0969da', magenta: '#8250df', cyan: '#1b7c83', white: '#6e7781',
    brightBlack: '#57606a', brightRed: '#a40e26', brightGreen: '#1a7f37', brightYellow: '#633c01', brightBlue: '#218bff', brightMagenta: '#a475f9', brightCyan: '#3192aa', brightWhite: '#8c959f',
  };
  const dark: ITheme = {
    background: '#191a1d', foreground: '#e3e5e8', cursor: '#e3e5e8', selectionBackground: '#2f4a78',
    black: '#484f58', red: '#ff7b72', green: '#3fb950', yellow: '#d29922', blue: '#58a6ff', magenta: '#bc8cff', cyan: '#39c5cf', white: '#b1bac4',
    brightBlack: '#6e7681', brightRed: '#ffa198', brightGreen: '#56d364', brightYellow: '#e3b341', brightBlue: '#79c0ff', brightMagenta: '#d2a8ff', brightCyan: '#56d4dd', brightWhite: '#f0f6fc',
  };
  const media = window.matchMedia('(prefers-color-scheme: dark)');
  const applyTheme = () => xterm && (xterm.options.theme = media.matches ? dark : light);

  function resize() {
    if (!xterm || !host.offsetParent) return;
    try {
      fit.fit();
    } catch {
      return;
    }
    if (t.ptyId !== null && !t.exited) void api.ptyResize(t.ptyId, xterm.cols, xterm.rows).catch(() => {});
  }

  async function copySelection() {
    const text = xterm.getSelection();
    if (text) await navigator.clipboard.writeText(text);
  }
  async function paste() {
    const text = await navigator.clipboard.readText();
    if (text) xterm.paste(text);
  }

  onMount(() => {
    xterm = new Terminal({
      fontFamily: "'Cascadia Mono', 'Cascadia Code', Menlo, Consolas, 'Noto Sans Mono CJK JP', 'MS Gothic', monospace",
      fontSize: store.settings?.fontSize ?? 14,
      scrollback: 10000,
      allowProposedApi: true,
      cursorBlink: true,
      theme: media.matches ? dark : light,
    });
    fit = new FitAddon();
    xterm.loadAddon(fit);
    xterm.loadAddon(new WebLinksAddon((_e, uri) => void openUrl(uri)));
    xterm.loadAddon(new Unicode11Addon());
    xterm.unicode.activeVersion = '11';
    xterm.open(host);
    media.addEventListener('change', applyTheme);

    xterm.attachCustomKeyEventHandler((e) => {
      if (e.type !== 'keydown') return true;
      const key = e.key.toLowerCase();
      // 記録の開始・終了のショートカットは画面側で扱う
      if ((isMac ? e.metaKey : e.ctrlKey) && e.shiftKey && key === 'r') return false;
      if (isMac) {
        if (e.metaKey && !e.ctrlKey && !e.altKey && key === 'c' && xterm.hasSelection()) {
          void copySelection();
          return false;
        }
        if (e.metaKey && !e.ctrlKey && !e.altKey && key === 'v') {
          e.preventDefault();
          void paste();
          return false;
        }
        return true;
      }
      if (e.ctrlKey && key === 'c' && (e.shiftKey || xterm.hasSelection())) {
        void copySelection();
        if (!e.shiftKey) xterm.clearSelection();
        return false;
      }
      if (e.ctrlKey && key === 'v') {
        e.preventDefault();
        void paste();
        return false;
      }
      return true;
    });

    // 入力はそのまま端末へ。ログには書かない（Rust 側も入力は記録しない）
    xterm.onData((d) => {
      if (t.ptyId !== null && !t.exited) void api.ptyWrite(t.ptyId, d).catch(() => {});
    });

    t.write = (d: string) => xterm.write(d);
    t.focus = () => xterm.focus();
    for (const d of t.buffer) xterm.write(d);
    t.buffer = [];

    observer = new ResizeObserver(() => resize());
    observer.observe(host);
    requestAnimationFrame(() => {
      resize();
      if (active) xterm.focus();
    });
  });

  // 起動直後に大きさを合わせる（pty の ID が付いたとき）
  $effect(() => {
    if (t.ptyId !== null) requestAnimationFrame(resize);
  });

  $effect(() => {
    if (active && xterm) {
      requestAnimationFrame(() => {
        resize();
        xterm.focus();
      });
    }
  });

  onDestroy(() => {
    observer?.disconnect();
    media.removeEventListener('change', applyTheme);
    t.write = null;
    t.focus = null;
    xterm?.dispose();
  });
</script>

<div class="term" class:active bind:this={host}></div>

<style>
  .term {
    position: absolute;
    inset: 4px 0 0 8px;
    visibility: hidden;
  }
  .term.active {
    visibility: visible;
  }
</style>
