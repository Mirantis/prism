import { describe, it, expect } from 'vitest';
import type { ContextBreakdown } from '@/types';
import { arcPath, contextSlices, formatShare, slicePath, sliceTurns } from './context-breakdown';

function breakdown(overrides: Partial<ContextBreakdown> = {}): ContextBreakdown {
  return {
    modelId: 'model-a',
    windowTokens: 400_000,
    usedTokens: 196_400,
    measured: true,
    categories: [
      { id: 'systemPrompt', label: 'System prompt', tokens: 2_900 },
      { id: 'messages', label: 'Messages', tokens: 193_500 },
    ],
    freeTokens: 203_600,
    compactionThresholdPercent: 90,
    mcpTools: 0,
    deferredTools: 0,
    skills: 0,
    ...overrides,
  };
}

describe('contextSlices', () => {
  it('lists the categories, then free space', () => {
    expect(contextSlices(breakdown()).map((s) => [s.kind, s.label])).toEqual([
      [0, 'System prompt'],
      [1, 'Messages'],
      ['free', 'Free space'],
    ]);
  });

  it('leaves out what the runtime does not give', () => {
    const slices = contextSlices(breakdown({ freeTokens: null }));
    expect(slices.map((s) => s.kind)).toEqual([0, 1]);
  });
});

describe('sliceTurns', () => {
  it('shares one turn out by tokens, in order', () => {
    const turns = sliceTurns(
      contextSlices(breakdown({ categories: [{ id: 'messages', label: 'Messages', tokens: 100 }], freeTokens: 300 })),
    );
    expect(turns).toEqual([
      { start: 0, end: 0.25 },
      { start: 0.25, end: 1 },
    ]);
  });
});

describe('slicePath', () => {
  it('draws a quarter clockwise from twelve o’clock', () => {
    expect(slicePath(0, 0.25, 10)).toBe('M 10 10 L 10 0 A 10 10 0 0 1 20 10 Z');
  });

  it('draws a whole circle as two halves', () => {
    expect(slicePath(0, 1, 10)).toMatch(/^M 10 0 A 10 10 0 1 1 10 20 A/);
  });
});

describe('arcPath', () => {
  it('draws the arc alone, around the centre it is given', () => {
    expect(arcPath(0.25, 0.5, 10, 60)).toBe('M 70 60 A 10 10 0 0 1 60 70');
  });
});

describe('formatShare', () => {
  it('keeps one decimal under one percent', () => {
    expect(formatShare(2_900, 400_000)).toBe('0.7%');
    expect(formatShare(15_300, 400_000)).toBe('4%');
  });

  it('marks a sliver of the window as under 0.1 percent', () => {
    expect(formatShare(380, 1_000_000)).toBe('<0.1%');
    expect(formatShare(0, 1_000_000)).toBe('0%');
  });
});
