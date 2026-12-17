// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { computerWebSocketUrl } from './runtime-client';

describe('the computer screen socket address', () => {
  it('names the computer, and asks for a preview only when told to', () => {
    const host = window.location.host;
    expect(computerWebSocketUrl('local')).toBe(`ws://${host}/api/computer?computer=local`);
    expect(computerWebSocketUrl('my laptop', true)).toBe(
      `ws://${host}/api/computer?computer=my%20laptop&quality=preview`,
    );
  });
});
