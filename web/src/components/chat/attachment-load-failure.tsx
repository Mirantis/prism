import { Button } from '@/components/ui/button';

/** The viewer's note for a file that did not load, with a button that loads it again. */
export default function AttachmentLoadFailure({ onRetry }: { onRetry: () => void }) {
  return (
    <div role="alert" className="flex items-center gap-3 text-destructive">
      The file could not be loaded.
      <Button variant="outline" size="sm" onClick={onRetry}>
        Try again
      </Button>
    </div>
  );
}
