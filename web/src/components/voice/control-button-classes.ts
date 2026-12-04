/** A voice control button: the frame shared by every state, and its idle fill. */
export const CONTROL_BUTTON =
  'flex h-10 items-center justify-center gap-2 rounded-lg border border-white/10 px-3 text-sm font-medium text-white transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/70 disabled:cursor-not-allowed disabled:opacity-50 light:border-border light:text-foreground light:focus-visible:ring-ring';

export const CONTROL_BUTTON_IDLE = 'bg-zinc-800 hover:bg-zinc-700 light:bg-secondary light:hover:bg-muted';
