import { Link } from '@tanstack/react-router';
import { AppWindow } from 'lucide-react';
import {
  SidebarGroup,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@/components/ui/sidebar';
import { useCurrentExtensionPage, useExtensionPages } from '@/hooks/use-extension-pages';
import { NAV_ITEM_CLASS } from '@/lib/nav';

/** The sidebar's links to the pages that loaded extensions draw. Nothing when no extension has a page. */
export function ExtensionPagesNav() {
  const pages = useExtensionPages();
  const current = useCurrentExtensionPage();
  if (pages.length === 0) return null;

  return (
    <SidebarGroup className="py-1" role="group" aria-label="Extension pages">
      <SidebarGroupLabel>Extension pages</SidebarGroupLabel>
      <SidebarMenu>
        {pages.map((entry) => {
          const isActive = current?.extensionId === entry.extensionId && current.name === entry.name;
          return (
            <SidebarMenuItem key={`${entry.extensionId}/${entry.name}`}>
              <SidebarMenuButton
                isActive={isActive}
                tooltip={entry.title}
                render={
                  <Link
                    to="/pages/$extensionId/$page"
                    params={{ extensionId: entry.extensionId, page: entry.name }}
                    aria-current={isActive ? 'page' : undefined}
                  />
                }
                className={NAV_ITEM_CLASS}
              >
                <AppWindow className="size-4" />
                <span>{entry.title}</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          );
        })}
      </SidebarMenu>
    </SidebarGroup>
  );
}
