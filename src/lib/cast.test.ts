import { describe, expect, it } from 'vitest';
import { formatDuration, markerLabel, outputUntil, parseCast } from './cast';

const SAMPLE = [
  JSON.stringify({ version: 2, width: 100, height: 30, timestamp: 1764465302 }),
  JSON.stringify([0.1, 'o', 'web01$ ']),
  JSON.stringify([1.0, 'm', JSON.stringify({ type: 'step-start', order: 2 })]),
  JSON.stringify([1.2, 'o', 'ls\r\n']),
  JSON.stringify([2.0, 'r', '140x40']),
  'BROKEN',
  JSON.stringify([2.5, 'i', 'secret']),
  JSON.stringify([3.0, 'o', 'done']),
  '',
].join('\n');

describe('parseCast', () => {
  it('ヘッダーとイベントを読む。壊れた行と入力イベントは捨てる', () => {
    const c = parseCast(SAMPLE);
    expect(c).not.toBeNull();
    if (!c) return;
    expect(c.width).toBe(100);
    expect(c.height).toBe(30);
    expect(c.events.map((e) => e.kind)).toEqual(['o', 'm', 'o', 'r', 'o']);
    expect(c.duration).toBe(3.0);
    expect(c.events[3]).toEqual({ t: 2.0, kind: 'r', cols: 140, rows: 40 });
  });
  it('asciicast v2 でなければ null', () => {
    expect(parseCast('')).toBeNull();
    expect(parseCast('{"version":1}')).toBeNull();
    expect(parseCast('not json')).toBeNull();
  });
  it('時刻までの出力', () => {
    const c = parseCast(SAMPLE);
    if (!c) throw new Error();
    expect(outputUntil(c, 1.5)).toBe('web01$ ls\r\n');
    expect(outputUntil(c, 99)).toBe('web01$ ls\r\ndone');
    expect(outputUntil(c, 0)).toBe('');
  });
});

describe('表示', () => {
  it('マーカーの見出し', () => {
    expect(markerLabel({ type: 'step-start', order: 3 })).toBe('ステップ 3 を実行');
    expect(markerLabel({ type: 'step-start', order: 3, enter: false })).toBe('ステップ 3 を貼り付け');
    expect(markerLabel({ type: 'record-start' })).toBe('記録開始');
    expect(markerLabel({ type: 'unknown' })).toBe('unknown');
  });
  it('経過時間', () => {
    expect(formatDuration(3725.9)).toBe('01:02:05');
    expect(formatDuration(-1)).toBe('00:00:00');
  });
});
