import { useSyncExternalStore } from 'react';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { SegmentedControl } from '@/components/shared/segmented-control';
import { readThemeChoice, saveThemeChoice, subscribeThemeChoice } from '@/lib/theme';

const THEMES = [
  { value: 'system', label: 'System' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
] as const;

/** The theme of this browser, apart from the agent's settings. */
export function AppearanceCard() {
  const choice = useSyncExternalStore(subscribeThemeChoice, readThemeChoice);

  return (
    <Card>
      <CardHeader>
        <CardTitle>Appearance</CardTitle>
        <CardDescription>
          The theme applies in this browser. System follows your operating system's setting.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <SegmentedControl label="Theme" options={THEMES} value={choice} onChange={saveThemeChoice} />
      </CardContent>
    </Card>
  );
}
