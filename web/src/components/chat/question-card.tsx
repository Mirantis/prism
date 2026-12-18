import { useId, useLayoutEffect, useRef, useState } from 'react';
import { ApiError } from '@/api/errors';
import { runtimeApi } from '@/api/runtime-client';
import { answeredCount, emptyChoice, toAnswers, type QuestionChoice } from '@/lib/question-card';
import type { Viewer } from '@/lib/chat-socket/protocol';
import { isQuestionCard, type QuestionCardBlock } from '@/types';
import { QuestionCardClosed } from './question-card-closed';
import { QuestionCardWaiting, type SendState } from './question-card-waiting';

const REPLY_DELAYED = 'Your answers are saved. The reply is delayed.';

function answeredFirstNotice(card: QuestionCardBlock, viewer: Viewer | undefined, choseUnsent: boolean): string | null {
  if (card.status !== 'answered' || !choseUnsent) return null;
  if (card.answeredBy && card.answeredBy.id === viewer?.id) return null;
  const first = card.answeredBy ? `${card.answeredBy.name} answered first.` : 'Another answer arrived first.';
  return `${first} Your choices weren’t sent.`;
}

/** The agent's questions in the chat. Choices live here until they are sent, so a reload drops them. */
export function QuestionCard({ block, viewer }: { block: QuestionCardBlock; viewer: Viewer | undefined }) {
  // The answer route's copy, for a client whose socket missed the change. A closed card never changes again.
  const [served, setServed] = useState<QuestionCardBlock | null>(null);
  const [choices, setChoices] = useState<QuestionChoice[]>(() => block.questions.map(emptyChoice));
  const [sendState, setSendState] = useState<SendState>('idle');
  // Why an extension refused the answers, which says what to change before sending again.
  const [refusal, setRefusal] = useState<string | null>(null);
  const [sent, setSent] = useState(false);
  const [replyPending, setReplyPending] = useState(false);
  const titleId = useId();
  const root = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const moveFocus = useRef(false);

  const card = served ?? block;
  const waiting = card.status === 'waiting';
  const wasWaiting = useRef(waiting);
  // Read in the render that closes the card, while the focused control is still in the document.
  if (wasWaiting.current && !waiting) moveFocus.current = root.current?.contains(document.activeElement) ?? false;
  wasWaiting.current = waiting;
  // The socket can close the card before this person's own send answers, so an unresolved send says nothing.
  const choseUnsent = !sent && sendState === 'idle' && answeredCount(choices) > 0;
  const notice = replyPending ? REPLY_DELAYED : answeredFirstNotice(card, viewer, choseUnsent);

  useLayoutEffect(() => {
    if (!moveFocus.current) return;
    moveFocus.current = false;
    titleRef.current?.focus();
  }, [card.status]);

  const send = async () => {
    setSendState('sending');
    setRefusal(null);
    try {
      const { card: stored, replyPending: pending } = await runtimeApi.answerQuestionCard(block.id, toAnswers(choices));
      setSent(true);
      setReplyPending(Boolean(pending));
      setServed(stored);
      setSendState('idle');
    } catch (error) {
      const status = error instanceof ApiError ? error.status : 0;
      if (status === 422) {
        setRefusal((error as ApiError).message);
        setSendState('error');
        return;
      }
      const stored = status === 409 ? ((error as ApiError).body as { card?: unknown } | undefined)?.card : undefined;
      if (!isQuestionCard(stored)) {
        setSendState(status === 404 ? 'refused' : 'error');
        return;
      }
      setServed(stored);
      setSendState('idle');
    }
  };

  return (
    <div
      ref={root}
      aria-busy={sendState === 'sending'}
      // On a phone the card takes the avatar's column too, so that the questions have the full width.
      className="@container w-full rounded-xl border border-foreground/10 bg-secondary p-3.5 text-sm shadow-sm max-sm:-ml-10 max-sm:w-[calc(100%+2.5rem)] sm:p-4"
      data-testid="question-card"
      data-status={card.status}
    >
      {waiting ? (
        <QuestionCardWaiting
          card={card}
          choices={choices}
          sendState={sendState}
          refusal={refusal}
          titleId={titleId}
          onChoice={(index, choice) => setChoices((current) => current.map((item, at) => (at === index ? choice : item)))}
          onSend={() => void send()}
        />
      ) : (
        <QuestionCardClosed
          card={card}
          viewer={viewer}
          notice={notice}
          titleRef={titleRef}
        />
      )}
      {/* Mounted from the start, since a screen reader announces a change to a region it already has. */}
      <p role="status" className="sr-only">
        {notice}
      </p>
    </div>
  );
}
