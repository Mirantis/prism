// @vitest-environment jsdom
import { describe, it, expect } from 'vitest';
import { render, screen } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import VoiceCaptions from './voice-captions';

describe('VoiceCaptions', () => {
  it('shows the agent words the person has not heard yet apart from those they have', () => {
    render(
      <VoiceCaptions
        agentName="Prism"
        captions={{ agent: { role: 'agent', text: 'It is two. 👋 Bye.', heard: 12 } }}
      />,
    );
    // Counted in code points, so the emoji is one character.
    expect(screen.getByTestId('voice-caption-unheard')).toHaveTextContent(/^Bye\.$/);
    expect(screen.getByTestId('voice-caption-agent')).toHaveTextContent('It is two. 👋 Bye.');
    expect(screen.queryByTestId('voice-caption-user')).toBeNull();
  });

  it('shows the person words in progress', () => {
    render(<VoiceCaptions agentName="Prism" captions={{ user: { role: 'user', text: 'What time' } }} />);
    expect(screen.getByTestId('voice-caption-user')).toHaveTextContent('What time');
  });
});
