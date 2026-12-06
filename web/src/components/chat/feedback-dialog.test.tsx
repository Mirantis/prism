// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ApiError } from '@/api/errors';
import { runtimeApi } from '@/api/runtime-client';
import FeedbackDialog from './feedback-dialog';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function open(onSent = vi.fn()) {
  render(<FeedbackDialog isOpen onClose={vi.fn()} onSent={onSent} />);
  return onSent;
}

describe('FeedbackDialog', () => {
  it('sends the trimmed text under the chosen kind', async () => {
    const send = vi.spyOn(runtimeApi, 'sendFeedback').mockResolvedValue({ sent: true });
    const onSent = open();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: '  The export drops the header row.  ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    await waitFor(() => expect(onSent).toHaveBeenCalled());
    expect(send).toHaveBeenCalledWith('feedback', 'The export drops the header row.');
  });

  it('sends nothing while the text is empty', () => {
    open();
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Send' }).disabled).toBe(true);
  });

  it('stays open with the runtime refusal', async () => {
    vi.spyOn(runtimeApi, 'sendFeedback').mockRejectedValue(
      new ApiError('Not sent: the feedback did not reach the Prism team.', {}, 502),
    );
    const onSent = open();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Broken.' } });
    fireEvent.click(screen.getByRole('button', { name: 'Send' }));
    expect((await screen.findByRole('alert')).textContent).toBe('Not sent: the feedback did not reach the Prism team.');
    expect(onSent).not.toHaveBeenCalled();
  });
});
