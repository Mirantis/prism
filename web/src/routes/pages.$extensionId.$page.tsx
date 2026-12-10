import { createFileRoute } from '@tanstack/react-router';
import { ExtensionPageView } from '@/components/extensions/extension-page-view';

export const Route = createFileRoute('/pages/$extensionId/$page')({
  component: ExtensionPageRoute,
});

function ExtensionPageRoute() {
  const { extensionId, page } = Route.useParams();
  // Keyed, so a move to another page starts with that page's state.
  return <ExtensionPageView key={`${extensionId}/${page}`} extensionId={extensionId} page={page} />;
}
