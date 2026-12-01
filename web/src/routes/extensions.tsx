import { useRef, type ChangeEvent } from 'react';
import { createFileRoute } from '@tanstack/react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Puzzle, Upload } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { Page } from '@/components/layout/page';
import { PageHeader } from '@/components/layout/page-header';
import { SectionHeader } from '@/components/layout/section-header';
import { EmptyState } from '@/components/shared/empty-state';
import { ExtensionCard } from '@/components/extensions/extension-card';
import { runtimeApi } from '@/api/runtime-client';
import { EXTENSIONS_QUERY_KEY, refreshExtensions } from '@/lib/extensions';

export const Route = createFileRoute('/extensions')({
  component: ExtensionsPage,
});

function ExtensionsPage() {
  const queryClient = useQueryClient();
  const fileInputRef = useRef<HTMLInputElement>(null);

  const { data: extensions, error, isLoading } = useQuery({
    queryKey: EXTENSIONS_QUERY_KEY,
    queryFn: () => runtimeApi.listExtensions(),
  });

  const install = useMutation({
    mutationFn: (file: File) => runtimeApi.installExtension(file),
    onSuccess: () => refreshExtensions(queryClient),
  });

  const handlePickFile = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    // Reset so choosing the same file again still fires onChange.
    e.target.value = '';
    if (!file) return;
    install.mutate(file);
  };

  if (isLoading) {
    return (
      <Page>
        <Skeleton className="h-8 w-64" />
        <Skeleton className="h-64" />
      </Page>
    );
  }

  return (
    <Page>
      <PageHeader
        title="Extensions"
        actions={
          <>
            <input
              ref={fileInputRef}
              type="file"
              accept=".wasm,application/wasm"
              className="hidden"
              onChange={handlePickFile}
            />
            <Button onClick={() => fileInputRef.current?.click()} disabled={install.isPending}>
              <Upload />
              {install.isPending ? 'Installing…' : 'Install extension'}
            </Button>
          </>
        }
      />

      {install.error && (
        <p role="alert" className="text-sm break-words text-destructive">
          {install.error.message}
        </p>
      )}

      <section className="space-y-3">
        <SectionHeader title={`Installed (${extensions?.length ?? 0})`} />
        {error ? (
          <p role="alert" className="text-sm text-destructive">
            {error.message}
          </p>
        ) : extensions && extensions.length > 0 ? (
          <div className="grid gap-3">
            {extensions.map((extension) => (
              <ExtensionCard key={extension.id} extension={extension} />
            ))}
          </div>
        ) : (
          <Card>
            <EmptyState
              icon={Puzzle}
              title="No extensions installed"
              description="Choose Install extension and select an extension's .wasm file. Installing a newer file with the same id updates the extension."
            />
          </Card>
        )}
      </section>
    </Page>
  );
}
