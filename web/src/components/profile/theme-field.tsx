import { useSyncExternalStore } from 'react';
import { SegmentedControl } from '@/components/shared/segmented-control';
import { readThemeChoice, saveThemeChoice, subscribeThemeChoice } from '@/lib/theme';

const THEMES = [
  { value: 'system', label: 'System' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
] as const;

export function ThemeField() {
  const choice = useSyncExternalStore(subscribeThemeChoice, readThemeChoice);

  return (
    <div className="flex flex-col items-start gap-1">
      <span className="text-xs text-muted-foreground">Theme</span>
      <SegmentedControl label="Theme" options={THEMES} value={choice} onChange={saveThemeChoice} />
      <span className="text-xs text-muted-foreground">
        Applies in this browser. System follows your operating system's setting.
      </span>
    </div>
  );
}
