import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ExternalLink, KeyRound, LogOut } from 'lucide-react';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { runtimeApi } from '@/api/runtime-client';
import type { ChatGptAuthStatus } from '@/types';

const CHATGPT_AUTH_QUERY_KEY = ['chatgpt-auth-status'] as const;

/** Matches the backend 15-minute PKCE pending-attempt lifetime. */
const PENDING_POLL_MS = 15 * 60_000;

/**
 * Profile card for signing Prism into the user's ChatGPT subscription when
 * `LLM_PROVIDER=chatgpt`. Renders nothing on other providers.
 */
export function ChatGptAuthCard() {
  const queryClient = useQueryClient();
  const [pendingAuthorizeUrl, setPendingAuthorizeUrl] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [callbackUrl, setCallbackUrl] = useState('');

  // A reloaded page keeps the paste field while the runtime reports a pending attempt.
  const isWaiting = (current: ChatGptAuthStatus | undefined) =>
    !current?.signedIn && (pendingAuthorizeUrl !== null || current?.signInPending === true);

  const { data: status } = useQuery({
    queryKey: CHATGPT_AUTH_QUERY_KEY,
    queryFn: () => runtimeApi.chatGptAuthStatus(),
    refetchInterval: (query) => (isWaiting(query.state.data) ? 2000 : false),
  });

  const waitingForCallback = isWaiting(status);

  if (pendingAuthorizeUrl !== null && status?.signedIn) {
    setPendingAuthorizeUrl(null);
  }

  useEffect(() => {
    if (!pendingAuthorizeUrl) return;
    const timer = window.setTimeout(() => setPendingAuthorizeUrl(null), PENDING_POLL_MS);
    return () => window.clearTimeout(timer);
  }, [pendingAuthorizeUrl]);

  const startMut = useMutation({
    mutationFn: () => runtimeApi.startChatGptSignIn(),
    onSuccess: ({ authorizeUrl }) => {
      setActionError(null);
      setCallbackUrl('');
      setPendingAuthorizeUrl(authorizeUrl);
      window.open(authorizeUrl, '_blank', 'noopener,noreferrer');
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const completeMut = useMutation({
    mutationFn: () => runtimeApi.completeChatGptSignIn(callbackUrl),
    onSuccess: async (next) => {
      await queryClient.cancelQueries({ queryKey: CHATGPT_AUTH_QUERY_KEY });
      setActionError(null);
      setPendingAuthorizeUrl(null);
      setCallbackUrl('');
      queryClient.setQueryData(CHATGPT_AUTH_QUERY_KEY, next);
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  const signOutMut = useMutation({
    mutationFn: () => runtimeApi.signOutChatGpt(),
    onSuccess: (next) => {
      setActionError(null);
      setPendingAuthorizeUrl(null);
      queryClient.setQueryData(CHATGPT_AUTH_QUERY_KEY, next);
    },
    onError: (err: Error) => {
      setActionError(err.message);
    },
  });

  if (!status?.enabled) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2 text-base">
          <KeyRound className="size-4 text-muted-foreground" />
          ChatGPT subscription
        </CardTitle>
        <p className="max-w-3xl text-sm text-foreground/70">
          Sign in with your ChatGPT account to run Prism on your ChatGPT subscription plan via OpenAI&rsquo;s OAuth flow.
          Tokens stay local to this runtime.
        </p>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl bg-muted/15 p-3.5 ring-1 ring-border ring-inset">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="inline-flex h-6 items-center gap-1.5 rounded-full bg-muted/40 px-2.5 text-xs font-medium ring-1 ring-border ring-inset">
              <span
                className={
                  status.signedIn
                    ? 'size-2 rounded-full bg-emerald-500'
                    : 'size-2 rounded-full bg-muted-foreground/50'
                }
              />
              {status.signedIn ? 'Signed in' : waitingForCallback ? 'Waiting for browser sign-in' : 'Not signed in'}
            </span>
            {status.signedIn && status.email && (
              <span className="text-sm text-muted-foreground">{status.email}</span>
            )}
          </div>
          {status.signedIn ? (
            <Button
              variant="outline"
              size="sm"
              onClick={() => signOutMut.mutate()}
              disabled={signOutMut.isPending}
            >
              <LogOut className="size-3.5" />
              Sign out
            </Button>
          ) : (
            <Button
              size="sm"
              onClick={() => startMut.mutate()}
              disabled={startMut.isPending}
            >
              <ExternalLink className="size-3.5" />
              Sign in with ChatGPT
            </Button>
          )}
        </div>
        {waitingForCallback && (
          <div className="space-y-2">
            <p className="text-xs text-muted-foreground">
              {pendingAuthorizeUrl && (
                <>
                  If the browser tab did not open,{' '}
                  <a
                    href={pendingAuthorizeUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="underline underline-offset-2 hover:text-foreground"
                  >
                    open the ChatGPT sign-in page
                  </a>
                  .{' '}
                </>
              )}
              If the page after sign-in does not load or shows an error, copy its address and paste it here.
            </p>
            <form
              className="flex gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                completeMut.mutate();
              }}
            >
              <Input
                aria-label="Address of the page after sign-in"
                placeholder="http://127.0.0.1:…/auth/callback?code=…"
                value={callbackUrl}
                onChange={(event) => setCallbackUrl(event.target.value)}
              />
              <Button
                type="submit"
                size="sm"
                variant="outline"
                disabled={!callbackUrl.trim() || completeMut.isPending}
              >
                Finish sign-in
              </Button>
            </form>
          </div>
        )}
        {actionError && (
          <p role="alert" className="text-sm text-destructive">
            {actionError}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
