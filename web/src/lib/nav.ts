import {
  Activity,
  Bot,
  CircleDollarSign,
  Clock,
  LayoutDashboard,
  MessageSquare,
  MessagesSquare,
  MonitorPlay,
  Puzzle,
  Webhook,
} from 'lucide-react';

export interface NavItem {
  to: '/' | '/chat' | '/channels' | '/cron' | '/webhooks' | '/profile' | '/computer' | '/activity' | '/spending' | '/extensions';
  label: string;
  icon: typeof Bot;
}

/** The app's pages, grouped as the sidebar shows them. */
export const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: 'Workspace',
    items: [
      { to: '/', label: 'Overview', icon: LayoutDashboard },
      { to: '/chat', label: 'Chat', icon: MessageSquare },
    ],
  },
  {
    label: 'Automation',
    items: [
      { to: '/channels', label: 'Channels', icon: MessagesSquare },
      { to: '/cron', label: 'Scheduled Tasks', icon: Clock },
      { to: '/webhooks', label: 'Webhooks', icon: Webhook },
    ],
  },
  {
    label: 'Agent',
    items: [
      { to: '/profile', label: 'Profile', icon: Bot },
      { to: '/computer', label: 'Computer', icon: MonitorPlay },
      { to: '/extensions', label: 'Extensions', icon: Puzzle },
      { to: '/activity', label: 'Activity', icon: Activity },
      { to: '/spending', label: 'Spending', icon: CircleDollarSign },
    ],
  },
];

/** A sidebar row. The page on screen: a tinted row, its icon in the accent, and a short bar at its left edge. */
export const NAV_ITEM_CLASS =
  'relative before:absolute before:top-1/2 before:-left-2 before:h-4 before:w-0.5 before:-translate-y-1/2 before:rounded-full before:bg-primary before:opacity-0 before:transition-opacity data-active:bg-primary/10 data-active:text-strong data-active:before:opacity-100 data-active:[&>svg]:text-primary group-data-[collapsible=icon]:before:hidden';

/** The page a path belongs to: `/` exactly, any other page by prefix. */
export function navItemFor(pathname: string): NavItem | undefined {
  return NAV_GROUPS.flatMap((g) => g.items).find((item) =>
    item.to === '/' ? pathname === '/' : pathname.startsWith(item.to),
  );
}
