/** What the person chose on the Profile page. `system` follows the operating system. */
export type ThemeChoice = 'system' | 'light' | 'dark';

/** The theme the page shows. LDS reads it from `data-theme` on `<html>`. */
type Theme = 'light' | 'dark';

/** `index.html` reads the same key, and resolves it the same way, before the first paint. */
const STORAGE_KEY = 'prism.theme';
const LIGHT_QUERY = '(prefers-color-scheme: light)';

const listeners = new Set<() => void>();

export function readThemeChoice(): ThemeChoice {
  const stored = localStorage.getItem(STORAGE_KEY);
  return stored === 'light' || stored === 'dark' ? stored : 'system';
}

export function saveThemeChoice(choice: ThemeChoice): void {
  if (choice === 'system') localStorage.removeItem(STORAGE_KEY);
  else localStorage.setItem(STORAGE_KEY, choice);
  for (const listener of listeners) listener();
}

function resolveTheme(choice: ThemeChoice): Theme {
  if (choice !== 'system') return choice;
  return window.matchMedia(LIGHT_QUERY).matches ? 'light' : 'dark';
}

function applyTheme(): void {
  document.documentElement.dataset.theme = resolveTheme(readThemeChoice());
}

/** Calls `listener` when the choice changes, in this tab or in another one. */
export function subscribeThemeChoice(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === STORAGE_KEY || event.key === null) listener();
  };
  listeners.add(listener);
  window.addEventListener('storage', onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener('storage', onStorage);
  };
}

/**
 * Keeps the page on the stored choice: the `system` choice follows the operating
 * system as it switches, and a choice made in another tab applies here too.
 */
export function followThemeChanges(): void {
  applyTheme();
  window.matchMedia(LIGHT_QUERY).addEventListener('change', applyTheme);
  subscribeThemeChoice(applyTheme);
}
