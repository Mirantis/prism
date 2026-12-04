// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { followThemeChanges, readThemeChoice, saveThemeChoice } from './theme';

/** A browser that blocks site storage throws on every `localStorage` access. */
function blockStorage() {
  const blocked = () => {
    throw new DOMException('The operation is insecure.', 'SecurityError');
  };
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(blocked);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(blocked);
  vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(blocked);
}

function prefersLight(light: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: light,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
}

afterEach(() => {
  saveThemeChoice('system');
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
});

describe('theme choice', () => {
  it('keeps the choice in storage', () => {
    saveThemeChoice('light');
    expect(localStorage.getItem('prism.theme')).toBe('light');
    expect(readThemeChoice()).toBe('light');
    saveThemeChoice('system');
    expect(localStorage.getItem('prism.theme')).toBeNull();
  });

  it('follows the system and keeps a choice for the page when storage is blocked', () => {
    prefersLight(true);
    blockStorage();
    expect(() => followThemeChanges()).not.toThrow();
    expect(readThemeChoice()).toBe('system');
    expect(document.documentElement.dataset.theme).toBe('light');

    saveThemeChoice('dark');
    expect(readThemeChoice()).toBe('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
  });
});
