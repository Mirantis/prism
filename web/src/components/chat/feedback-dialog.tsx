import { useState } from 'react';
import { runtimeApi } from '@/api/runtime-client';
import { CreateModal } from '@/components/shared/create-modal';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Textarea } from '@/components/ui/textarea';
import type { FeedbackKind } from '@/types';

/** The longest text the runtime takes. */
const FEEDBACK_TEXT_LIMIT = 4000;

const KIND_LABELS: Record<FeedbackKind, string> = {
  feedback: 'Feedback',
  feature_request: 'Feature request',
  problem: 'Bug report',
};

/** `/feedback`: the person writes to the Prism team. */
export default function FeedbackDialog({
  isOpen,
  onClose,
  onSent,
}: {
  isOpen: boolean;
  onClose: () => void;
  onSent: () => void;
}) {
  const [kind, setKind] = useState<FeedbackKind>('feedback');
  const [text, setText] = useState('');
  const [isSending, setIsSending] = useState(false);

  const send = async () => {
    setIsSending(true);
    try {
      await runtimeApi.sendFeedback(kind, text.trim());
    } finally {
      setIsSending(false);
    }
    setKind('feedback');
    setText('');
    onSent();
  };

  return (
    <CreateModal
      isOpen={isOpen}
      onClose={onClose}
      title="Send feedback to the Prism team"
      onSubmit={send}
      isSubmitting={isSending}
      submitLabel="Send"
      submitDisabled={!text.trim()}
    >
      <Field>
        <FieldLabel htmlFor="feedback-kind">Kind</FieldLabel>
        <Select
          value={kind}
          onValueChange={(value) => {
            if (value) setKind(value as FeedbackKind);
          }}
        >
          <SelectTrigger id="feedback-kind" className="w-full min-w-0">
            <SelectValue>{KIND_LABELS[kind]}</SelectValue>
          </SelectTrigger>
          <SelectContent>
            {(Object.keys(KIND_LABELS) as FeedbackKind[]).map((value) => (
              <SelectItem key={value} value={value}>
                {KIND_LABELS[value]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Field>
      <Field>
        <FieldLabel htmlFor="feedback-text">Message</FieldLabel>
        <Textarea
          id="feedback-text"
          value={text}
          onChange={(event) => setText(event.target.value)}
          maxLength={FEEDBACK_TEXT_LIMIT}
          rows={6}
          placeholder="What you tried, and what happened"
        />
        <FieldDescription>
          The Prism team reads your feedback but does not reply. Leave out secrets, personal data and customer data.
        </FieldDescription>
      </Field>
    </CreateModal>
  );
}
