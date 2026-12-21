// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi, beforeEach } from 'vitest';
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { ChatGptAuthCard } from './chatgpt-auth-card';

const { mockApi } = vi.hoisted(() => ({
  mockApi: {
    chatGptAuthStatus: vi.fn(),
    startChatGptSignIn: vi.fn(),
    completeChatGptSignIn: vi.fn(),
    signOutChatGpt: vi.fn(),
  },
}));

vi.mock('@/api/runtime-client', () => ({
  runtimeApi: mockApi,
}));

function renderCard(client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  return render(
    <QueryClientProvider client={client}>
      <ChatGptAuthCard />
    </QueryClientProvider>,
  );
}

describe('ChatGptAuthCard', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    cleanup();
  });

  it('renders nothing when LLM_PROVIDER is not chatgpt', async () => {
    mockApi.chatGptAuthStatus.mockResolvedValue({
      enabled: false,
      signedIn: false,
      email: null,
      expiresAt: null,
      signInPending: false,
    });
    const { container } = renderCard();
    await waitFor(() => expect(mockApi.chatGptAuthStatus).toHaveBeenCalled());
    expect(container.firstChild).toBeNull();
  });

  it('opens the authorize URL when clicking Sign in with ChatGPT', async () => {
    const openSpy = vi.spyOn(window, 'open').mockReturnValue(null);
    mockApi.chatGptAuthStatus.mockResolvedValue({
      enabled: true,
      signedIn: false,
      email: null,
      expiresAt: null,
      signInPending: false,
    });
    mockApi.startChatGptSignIn.mockResolvedValue({
      authorizeUrl: 'https://auth.openai.com/api/accounts/authorize?state=xyz',
    });

    renderCard();
    const btn = await screen.findByRole('button', { name: /Sign in with ChatGPT/i });
    fireEvent.click(btn);

    await waitFor(() =>
      expect(openSpy).toHaveBeenCalledWith(
        'https://auth.openai.com/api/accounts/authorize?state=xyz',
        '_blank',
        'noopener,noreferrer',
      ),
    );
    const fallbackLink = await screen.findByRole('link', { name: /open the ChatGPT sign-in page/i });
    expect(fallbackLink.getAttribute('href')).toBe(
      'https://auth.openai.com/api/accounts/authorize?state=xyz',
    );
    openSpy.mockRestore();
  });

  it('shows the signed-in email and signs out when requested', async () => {
    mockApi.chatGptAuthStatus.mockResolvedValue({
      enabled: true,
      signedIn: true,
      email: 'user@example.com',
      expiresAt: Date.now() + 3600_000,
      signInPending: false,
    });
    mockApi.signOutChatGpt.mockResolvedValue({
      enabled: true,
      signedIn: false,
      email: null,
      expiresAt: null,
      signInPending: false,
    });

    renderCard();
    expect(await screen.findByText('user@example.com')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /Sign out/i }));

    await waitFor(() => expect(mockApi.signOutChatGpt).toHaveBeenCalled());
    expect(await screen.findByRole('button', { name: /Sign in with ChatGPT/i })).toBeTruthy();
  });

  it('finishes sign-in with the address pasted from the browser', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    mockApi.chatGptAuthStatus.mockResolvedValue({
      enabled: true,
      signedIn: false,
      email: null,
      expiresAt: null,
      signInPending: false,
    });
    mockApi.startChatGptSignIn.mockResolvedValue({
      authorizeUrl: 'https://auth.openai.com/api/accounts/authorize?state=xyz',
    });
    mockApi.completeChatGptSignIn.mockResolvedValue({
      enabled: true,
      signedIn: true,
      email: 'user@example.com',
      expiresAt: Date.now() + 3600_000,
      signInPending: false,
    });

    renderCard();
    fireEvent.click(await screen.findByRole('button', { name: /Sign in with ChatGPT/i }));
    const field = await screen.findByLabelText('Address of the page after sign-in');
    const pasted = 'http://127.0.0.1:3003/auth/callback?code=c1&state=xyz';
    fireEvent.change(field, { target: { value: pasted } });
    fireEvent.click(screen.getByRole('button', { name: 'Finish sign-in' }));

    await waitFor(() => expect(mockApi.completeChatGptSignIn).toHaveBeenCalledWith(pasted));
    expect(await screen.findByText('user@example.com')).toBeTruthy();
  });

  it('keeps the sign-in when an older status poll answers after it', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    const signedOut = { enabled: true, signedIn: false, email: null, expiresAt: null, signInPending: false };
    let answerPoll: (status: typeof signedOut) => void = () => {};
    mockApi.chatGptAuthStatus
      .mockResolvedValueOnce(signedOut)
      .mockReturnValueOnce(new Promise((resolve) => (answerPoll = resolve)));
    mockApi.startChatGptSignIn.mockResolvedValue({
      authorizeUrl: 'https://auth.openai.com/api/accounts/authorize?state=xyz',
    });
    mockApi.completeChatGptSignIn.mockResolvedValue({
      enabled: true,
      signedIn: true,
      email: 'user@example.com',
      expiresAt: Date.now() + 3600_000,
      signInPending: false,
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    renderCard(client);
    fireEvent.click(await screen.findByRole('button', { name: /Sign in with ChatGPT/i }));
    fireEvent.change(await screen.findByLabelText('Address of the page after sign-in'), {
      target: { value: 'http://127.0.0.1:3003/auth/callback?code=c1&state=xyz' },
    });
    void client.refetchQueries({ queryKey: ['chatgpt-auth-status'] });
    fireEvent.click(screen.getByRole('button', { name: 'Finish sign-in' }));

    expect(await screen.findByText('user@example.com')).toBeTruthy();
    answerPoll(signedOut);
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.getByText('user@example.com')).toBeTruthy();
  });

  it('keeps the paste field after a reload and finishes sign-in from it', async () => {
    mockApi.chatGptAuthStatus.mockResolvedValue({
      enabled: true,
      signedIn: false,
      email: null,
      expiresAt: null,
      signInPending: true,
    });
    mockApi.completeChatGptSignIn.mockResolvedValue({
      enabled: true,
      signedIn: true,
      email: 'user@example.com',
      expiresAt: Date.now() + 3600_000,
      signInPending: false,
    });

    renderCard();
    expect(await screen.findByText('Waiting for browser sign-in')).toBeTruthy();
    expect(screen.queryByRole('link', { name: /open the ChatGPT sign-in page/i })).toBeNull();
    const pasted = 'http://127.0.0.1:3003/auth/callback?code=c1&state=xyz';
    fireEvent.change(screen.getByLabelText('Address of the page after sign-in'), {
      target: { value: pasted },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Finish sign-in' }));

    await waitFor(() => expect(mockApi.completeChatGptSignIn).toHaveBeenCalledWith(pasted));
    expect(await screen.findByText('user@example.com')).toBeTruthy();
    expect(screen.queryByLabelText('Address of the page after sign-in')).toBeNull();
  });

  it('leaves the waiting state when the runtime reports the attempt expired', async () => {
    const pending = { enabled: true, signedIn: false, email: null, expiresAt: null, signInPending: true };
    mockApi.chatGptAuthStatus
      .mockResolvedValueOnce(pending)
      .mockResolvedValue({ ...pending, signInPending: false });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    renderCard(client);
    expect(await screen.findByLabelText('Address of the page after sign-in')).toBeTruthy();
    await client.refetchQueries({ queryKey: ['chatgpt-auth-status'] });

    expect(await screen.findByText('Not signed in')).toBeTruthy();
    expect(screen.queryByLabelText('Address of the page after sign-in')).toBeNull();
  });

  it('drops the paste field and the link in the tab that started the sign-in when the runtime ends it', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    const signedOut = { enabled: true, signedIn: false, email: null, expiresAt: null, signInPending: false };
    mockApi.chatGptAuthStatus.mockResolvedValue(signedOut);
    mockApi.startChatGptSignIn.mockResolvedValue({
      authorizeUrl: 'https://auth.openai.com/api/accounts/authorize?state=xyz',
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    renderCard(client);
    fireEvent.click(await screen.findByRole('button', { name: /Sign in with ChatGPT/i }));
    expect(await screen.findByRole('link', { name: /open the ChatGPT sign-in page/i })).toBeTruthy();
    await client.refetchQueries({ queryKey: ['chatgpt-auth-status'] });

    expect(await screen.findByText('Not signed in')).toBeTruthy();
    expect(screen.queryByLabelText('Address of the page after sign-in')).toBeNull();
    expect(screen.queryByRole('link', { name: /open the ChatGPT sign-in page/i })).toBeNull();
  });

  it('keeps the paste field when a status read from before the start answers after it', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    const signedOut = { enabled: true, signedIn: false, email: null, expiresAt: null, signInPending: false };
    let answerPoll: (status: typeof signedOut) => void = () => {};
    mockApi.chatGptAuthStatus
      .mockResolvedValueOnce(signedOut)
      .mockReturnValueOnce(new Promise((resolve) => (answerPoll = resolve)))
      .mockResolvedValue({ ...signedOut, signInPending: true });
    mockApi.startChatGptSignIn.mockResolvedValue({
      authorizeUrl: 'https://auth.openai.com/api/accounts/authorize?state=xyz',
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    renderCard(client);
    const button = await screen.findByRole('button', { name: /Sign in with ChatGPT/i });
    void client.refetchQueries({ queryKey: ['chatgpt-auth-status'] });
    fireEvent.click(button);
    expect(await screen.findByLabelText('Address of the page after sign-in')).toBeTruthy();
    answerPoll(signedOut);

    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.getByText('Waiting for browser sign-in')).toBeTruthy();
    expect(screen.getByLabelText('Address of the page after sign-in')).toBeTruthy();
  });
});
