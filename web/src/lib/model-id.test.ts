import { describe, expect, it } from 'vitest';
import { modelDisplayName } from './model-id';

describe('modelDisplayName', () => {
  it('names a model by its family and version', () => {
    expect(modelDisplayName('global.anthropic.claude-sonnet-5-5')).toBe('Sonnet 5.5');
    expect(modelDisplayName('claude-opus-5-5')).toBe('Opus 5.5');
    expect(modelDisplayName('us.anthropic.claude-haiku-4-5-20251001-v1:0')).toBe('Haiku 4.5');
    expect(modelDisplayName('claude-opus-4-20250514')).toBe('Opus 4');
  });

  it('keeps an id it cannot name', () => {
    expect(modelDisplayName('gpt-5.6')).toBe('gpt-5.6');
  });
});
