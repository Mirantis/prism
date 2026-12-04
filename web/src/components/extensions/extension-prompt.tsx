import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

/** A section text longer than this shows three lines until the owner opens it. */
const COLLAPSED_CHARS = 240;
const COLLAPSED_LINES = 3;

/** The section an extension adds to the agent's system prompt, cut to three lines until opened. */
export function ExtensionPrompt({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const long = text.length > COLLAPSED_CHARS || text.split('\n').length > COLLAPSED_LINES;

  return (
    <div className="w-full min-w-0 space-y-1">
      <p
        data-testid="extension-prompt"
        className={cn(
          'rounded-md bg-muted/50 p-2 font-mono text-xs break-words whitespace-pre-wrap',
          long && !open && 'line-clamp-3',
        )}
      >
        {text}
      </p>
      {long && (
        <Button variant="link" size="sm" className="h-auto p-0 text-xs" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Show less' : 'Show all'}
        </Button>
      )}
    </div>
  );
}
