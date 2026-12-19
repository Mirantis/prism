import { useCallback, useState } from 'react';
import { File as FileIcon } from 'lucide-react';
import { attachmentUrl } from '@/api/runtime-client';
import type { PreviewKind } from '@/lib/attachment-preview';
import type { Attachment } from '@/types';
import AttachmentLoadFailure from './attachment-load-failure';
import FetchedPreview from './fetched-preview';

/**
 * The file's content in the viewer. An image draws from the runtime's URL, so
 * an SVG keeps the policy the runtime sends with it, which runs no script, also
 * when the image opens in a tab of its own. An image error reads as a failed
 * load, since the browser reports a dropped connection and a bad file alike.
 */
export default function AttachmentPreview({ attachment, kind }: { attachment: Attachment; kind: PreviewKind }) {
  const [unshowable, setUnshowable] = useState(false);
  const [imageFailed, setImageFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const markUnshowable = useCallback(() => setUnshowable(true), []);

  if (unshowable) {
    return (
      <div className="flex flex-col items-center gap-3 py-8 text-center text-muted-foreground">
        <FileIcon className="size-10" />
        <p>This file cannot be shown here. Download it to open it in another app.</p>
      </div>
    );
  }
  if (kind !== 'image') return <FetchedPreview attachment={attachment} kind={kind} onFail={markUnshowable} />;
  if (imageFailed) {
    return (
      <AttachmentLoadFailure
        onRetry={() => {
          setImageFailed(false);
          setAttempt((n) => n + 1);
        }}
      />
    );
  }
  return (
    <div className="flex min-h-0 flex-1 justify-center overflow-auto">
      <img
        key={attempt}
        src={attachmentUrl(attachment.id)}
        alt={attachment.filename}
        onError={() => setImageFailed(true)}
        className="max-h-[70dvh] max-w-full object-contain"
      />
    </div>
  );
}
