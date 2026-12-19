import { useEffect, useState } from 'react';
import { attachmentUrl } from '@/api/runtime-client';
import type { PreviewKind } from '@/lib/attachment-preview';
import type { Attachment } from '@/types';
import AttachmentLoadFailure from './attachment-load-failure';
import PdfPages from './pdf-pages';

/**
 * A PDF or video, read once per opening. pdf.js reads the PDF's bytes. A video
 * plays from a `blob:` URL of its own media type, since the runtime sends a
 * video as an untyped download; a video type runs no script. `onFail` runs when
 * the browser cannot draw or play the file.
 */
export default function FetchedPreview({
  attachment,
  kind,
  onFail,
}: {
  attachment: Attachment;
  kind: Exclude<PreviewKind, 'image'>;
  onFail: () => void;
}) {
  const [file, setFile] = useState<{ blob: Blob; url?: string }>();
  const [loadFailed, setLoadFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    let url: string | undefined;
    setLoadFailed(false);
    fetch(attachmentUrl(attachment.id), { signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        const blob = await response.blob();
        if (controller.signal.aborted) return;
        if (kind === 'video') {
          const video = new Blob([blob], { type: attachment.mediaType });
          url = URL.createObjectURL(video);
          setFile({ blob: video, url });
        } else {
          setFile({ blob });
        }
      })
      .catch(() => {
        if (!controller.signal.aborted) setLoadFailed(true);
      });
    return () => {
      controller.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [attachment.id, attachment.mediaType, kind, attempt]);

  if (loadFailed) return <AttachmentLoadFailure onRetry={() => setAttempt((n) => n + 1)} />;
  if (!file) {
    return (
      <p role="status" className="text-muted-foreground">
        Loading…
      </p>
    );
  }
  if (kind === 'pdf') return <PdfPages file={file.blob} label={attachment.filename} onFail={onFail} />;
  return (
    <div className="flex min-h-0 flex-1 justify-center overflow-auto">
      <video
        src={file.url}
        controls
        playsInline
        aria-label={attachment.filename}
        onError={onFail}
        className="max-h-[70dvh] max-w-full rounded-md bg-black"
      />
    </div>
  );
}
