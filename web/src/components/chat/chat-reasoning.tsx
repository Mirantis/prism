import { useState } from 'react';
import { Collapsible, CollapsibleTrigger, CollapsibleContent } from '@/components/ui/collapsible';
import { Brain, ChevronRight } from 'lucide-react';

/** What the model wrote while it reasoned toward a reply: one closed chip that opens into each step's text, shown verbatim. */
export function ChatReasoning({ texts }: { texts: string[] }) {
  const [open, setOpen] = useState(false);
  if (texts.length === 0) return null;
  return (
    <Collapsible open={open} onOpenChange={setOpen} data-testid="message-reasoning">
      <CollapsibleTrigger className="inline-flex h-7 items-center gap-1.5 rounded-full bg-muted/25 pr-2.5 pl-2 text-xs text-muted-foreground ring-1 ring-border transition-colors ring-inset outline-none hover:bg-muted/40 hover:text-strong focus-visible:ring-2 focus-visible:ring-ring">
        <ChevronRight className={`size-3.5 transition-transform ${open ? 'rotate-90' : ''}`} />
        <Brain className="size-3.5" />
        <span>{texts.length === 1 ? 'Thinking' : `Thinking · ${texts.length} steps`}</span>
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div className="mt-2 min-w-0 space-y-3 border-l-2 border-border pl-3 text-sm break-words text-muted-foreground">
          {texts.map((text, index) => (
            <p key={index} className="whitespace-pre-wrap">
              {text.trim()}
            </p>
          ))}
        </div>
      </CollapsibleContent>
    </Collapsible>
  );
}
