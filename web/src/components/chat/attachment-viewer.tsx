import { Download } from 'lucide-react';
import { attachmentUrl } from '@/api/runtime-client';
import { buttonVariants } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import type { PreviewKind } from '@/lib/attachment-preview';
import { formatFileSize } from '@/lib/format';
import type { Attachment } from '@/types';
import AttachmentPreview from './attachment-preview';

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
        <AttachmentPreview attachment={attachment} kind={kind} />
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
