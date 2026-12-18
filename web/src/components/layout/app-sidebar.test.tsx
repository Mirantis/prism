// @vitest-environment jsdom
import { afterEach, describe, it, expect, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import type { AgentSummary } from '@/types';

/** The router and the sidebar chrome are not what this asserts; the nav list is. */
let pathname = '/';
vi.mock('@tanstack/react-router', () => ({
  Link: ({ children }: { children?: React.ReactNode }) => <a>{children}</a>,
  useRouterState: () => pathname,
}));
vi.mock('./recents-nav', () => ({ RecentsNav: () => <div>Recents</div> }));
vi.mock('./agent-presence', () => ({ AgentPresence: () => null }));
vi.mock('./new-chat-button', () => ({ NewChatButton: () => <div>New chat</div> }));
vi.mock('./search-button', () => ({ SearchButton: () => null }));
vi.mock('./extension-pages-nav', () => ({ ExtensionPagesNav: () => null }));
vi.mock('@/components/ui/sidebar', () => {
  const passthrough =
    (tag: string) =>
    ({ children }: { children?: React.ReactNode }) =>
      tag === 'button' ? <button type="button">{children}</button> : <div>{children}</div>;
  return {
    Sidebar: passthrough('div'),
    SidebarContent: passthrough('div'),
    SidebarGroup: passthrough('div'),
    SidebarGroupLabel: passthrough('div'),
    SidebarHeader: passthrough('div'),
    SidebarMenu: passthrough('div'),
    SidebarMenuButton: passthrough('button'),
    SidebarMenuItem: passthrough('div'),
    SidebarRail: passthrough('div'),
    useSidebar: () => ({ setOpenMobile: () => {} }),
  };
});

let agent: AgentSummary = { agentId: 'a1', userId: 'u1', name: 'Prism' };
vi.mock('@/lib/agent-context', () => ({
  useAgent: () => agent,
  useSingleThreadMode: () => agent.threadMode === 'single',
}));

const { AppSidebar } = await import('./app-sidebar');

afterEach(cleanup);

describe('the computer in the sidebar', () => {
  it('has no page of its own: it opens beside the chat', () => {
    agent = { agentId: 'a1', userId: 'u1', name: 'Prism', hasComputer: true };
    render(<AppSidebar />);
    expect(screen.queryByText('Computer')).not.toBeInTheDocument();
    expect(screen.getByText('Chat')).toBeInTheDocument();
    expect(screen.getByText('Activity')).toBeInTheDocument();
  });
});

describe('the conversations in the sidebar', () => {
  it('offers a new chat and the Recents list when the agent keeps many conversations', () => {
    pathname = '/chat';
    agent = { agentId: 'a1', userId: 'u1', name: 'Prism', threadMode: 'multi' };
    render(<AppSidebar />);
    expect(screen.getByText('New chat')).toBeInTheDocument();
    expect(screen.getByText('Recents')).toBeInTheDocument();
  });

  it('offers neither when the agent keeps one conversation', () => {
    pathname = '/chat';
    agent = { agentId: 'a1', userId: 'u1', name: 'Prism', threadMode: 'single' };
    render(<AppSidebar />);
    expect(screen.queryByText('New chat')).not.toBeInTheDocument();
    expect(screen.queryByText('Recents')).not.toBeInTheDocument();
    expect(screen.getByText('Chat')).toBeInTheDocument();
  });
});
