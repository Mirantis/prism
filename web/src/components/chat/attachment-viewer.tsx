import { useCallback, useEffect, useState } from 'react';
import { Download, File as FileIcon } from 'lucide-react';
import { attachmentUrl } from '@/api/runtime-client';
import { Button, buttonVariants } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import type { PreviewKind } from '@/lib/attachment-preview';
import { formatFileSize } from '@/lib/format';
import type { Attachment } from '@/types';
import PdfPages from './pdf-pages';

/** A message's image, PDF or video in a dialog, with a link that downloads it. */
export default function AttachmentViewer({
  attachment,
  kind,
  open,
  onClose,
}: {
  attachment: Attachment;
  kind: PreviewKind;
  open: boolean;
  onClose: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-3xl">
        <DialogHeader className="pr-6">
          <DialogTitle className="leading-snug break-words">{attachment.filename}</DialogTitle>
          <DialogDescription>
            {formatFileSize(attachment.sizeBytes)} · {attachment.mediaType}
          </DialogDescription>
        </DialogHeader>
        <Preview attachment={attachment} kind={kind} />
        <DialogFooter className="pt-0">
          <a href={attachmentUrl(attachment.id)} download={attachment.filename} className={buttonVariants()}>
            <Download />
            Download
          </a>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/**
 * The file's content, read once per opening. The bytes get the file's own media
 * type, since the runtime sends a video as an untyped download.
 */
function Preview({ attachment, kind }: { attachment: Attachment; kind: PreviewKind }) {
  const [file, setFile] = useState<{ blob: Blob; url: string }>();
  const [loadFailed, setLoadFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [unshowable, setUnshowable] = useState(false);
  const markUnshowable = useCallback(() => setUnshowable(true), []);

  useEffect(() => {
    const controller = new AbortController();
    let url: string | undefined;
    setLoadFailed(false);
    fetch(attachmentUrl(attachment.id), { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const blob = new Blob([await response.blob()], { type: attachment.mediaType });
        if (controller.signal.aborted) return;
        url = URL.createObjectURL(blob);
        setFile({ blob, url });
      })
      .catch(() => {
        if (!controller.signal.aborted) setLoadFailed(true);
      });
    return () => {
      controller.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [attachment.id, attachment.mediaType, attempt]);

  if (loadFailed) {
    return (
      <div role="alert" className="flex items-center gap-3 text-destructive">
        The file could not be loaded.
        <Button variant="outline" size="sm" onClick={() => setAttempt((n) => n + 1)}>
          Try again
        </Button>
      </div>
    );
  }
  if (!file) {
    return (
      <p role="status" className="text-muted-foreground">
        Loading…
      </p>
    );
  }
  if (unshowable) {
    return (
      <div className="flex flex-col items-center gap-3 py-8 text-center text-muted-foreground">
        <FileIcon className="size-10" />
        <p>This file cannot be shown here. Download it to open it in another app.</p>
      </div>
    );
  }
  if (kind === 'pdf') return <PdfPages file={file.blob} label={attachment.filename} onFail={markUnshowable} />;
  return (
    <div className="flex min-h-0 flex-1 justify-center overflow-auto">
      {kind === 'video' ? (
        <video
          src={file.url}
          controls
          playsInline
          aria-label={attachment.filename}
          onError={markUnshowable}
          className="max-h-[70dvh] max-w-full rounded-md bg-black"
        />
      ) : (
        <img
          src={file.url}
          alt={attachment.filename}
          onError={markUnshowable}
          className="max-h-[70dvh] max-w-full object-contain"
        />
      )}
    </div>
  );
}
