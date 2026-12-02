import { Input } from '@/components/ui/input';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';

/** How often a task triggered by event checks: a fixed number of minutes, or empty for the default wait. */
export function CheckIntervalField({
  value,
  onChange,
  error,
}: {
  value: string;
  onChange: (value: string) => void;
  error?: string;
}) {
  return (
    <Field data-invalid={Boolean(error)}>
      <FieldLabel htmlFor="cron-check-interval">Check interval (minutes)</FieldLabel>
      <Input
        id="cron-check-interval"
        type="number"
        min={5}
        max={10080}
        step={1}
        inputMode="numeric"
        aria-invalid={Boolean(error) || undefined}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="Automatic"
      />
      {error ? (
        <FieldError>{error}</FieldError>
      ) : (
        <FieldDescription>
          Leave it empty to check 5 minutes after a new item, then less often while nothing is new, up to once an
          hour.
        </FieldDescription>
      )}
    </Field>
  );
}
