// asciicast v2 の読み込み（ログの再生用）

export type CastEvent =
  | { t: number; kind: 'o'; data: string }
  | { t: number; kind: 'r'; cols: number; rows: number }
  | { t: number; kind: 'm'; value: Record<string, unknown> };

export type Cast = {
  width: number;
  height: number;
  timestamp: number | null;
  events: CastEvent[];
  duration: number;
};

export function parseCast(text: string): Cast | null {
  const lines = text.split('\n');
  let header: Record<string, unknown>;
  try {
    header = JSON.parse(lines[0] ?? '');
  } catch {
    return null;
  }
  if (!header || typeof header !== 'object' || header.version !== 2) return null;
  const events: CastEvent[] = [];
  for (const line of lines.slice(1)) {
    if (!line.trim()) continue;
    let v: unknown;
    try {
      v = JSON.parse(line);
    } catch {
      continue;
    }
    if (!Array.isArray(v) || v.length < 3 || typeof v[0] !== 'number' || typeof v[2] !== 'string') continue;
    const [t, kind, data] = v as [number, string, string];
    if (kind === 'o') events.push({ t, kind, data });
    else if (kind === 'r') {
      const [c, r] = data.split('x').map(Number);
      if (c > 0 && r > 0) events.push({ t, kind, cols: c, rows: r });
    } else if (kind === 'm') {
      try {
        const value = JSON.parse(data);
        if (value && typeof value === 'object') events.push({ t, kind, value });
      } catch {
        // 文字列だけのマーカーは使わない
      }
    }
  }
  return {
    width: Number(header.width) || 80,
    height: Number(header.height) || 24,
    timestamp: typeof header.timestamp === 'number' ? header.timestamp : null,
    events,
    duration: events.at(-1)?.t ?? 0,
  };
}

/** マーカーの見出し */
export function markerLabel(v: Record<string, unknown>): string {
  switch (v.type) {
    case 'step-start':
      return `ステップ ${v.order ?? ''} を${v.enter === false ? '貼り付け' : '実行'}`;
    case 'record-start':
      return '記録開始';
    case 'record-stop':
      return '記録終了';
    case 'assign':
      return '割り当て変更';
    case 'exit':
      return '端末の終了';
    case 'app-exit':
      return 'アプリの終了';
    default:
      return String(v.type ?? 'マーカー');
  }
}

/** 先頭から時刻 t までの出力（シーク用） */
export function outputUntil(cast: Cast, t: number): string {
  let s = '';
  for (const e of cast.events) {
    if (e.t > t) break;
    if (e.kind === 'o') s += e.data;
  }
  return s;
}

export function formatDuration(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(Math.floor(s / 3600))}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`;
}
