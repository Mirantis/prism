import { useState } from 'react';
import { File as FileIcon, FileText, Image as ImageIcon, Loader2, X } from 'lucide-react';
import { attachmentUrl } from '@/api/runtime-client';
import { previewKind } from '@/lib/attachment-preview';
import { formatFileSize } from '@/lib/format';
import type { Attachment, AttachmentCategory } from '@/types';
import AttachmentViewer from './attachment-viewer';

/** A file in the composer, before/while uploading, or after it's stored. */
export interface PendingAttachment {
  localId: string;
  id?: string;
  filename: string;
  mediaType: string;
  sizeBytes: number;
  category: AttachmentCategory;
  status: 'uploading' | 'ready' | 'error';
  error?: string;
}

function CategoryIcon({ category }: { category: AttachmentCategory }) {
  if (category === 'image') return <ImageIcon className="size-4 shrink-0" />;
  if (category === 'text' || category === 'pdf') return <FileText className="size-4 shrink-0" />;
  return <FileIcon className="size-4 shrink-0" />;
}

interface ChipBodyProps {
  filename: string;
  sizeBytes: number;
  category: AttachmentCategory;
  status?: PendingAttachment['status'];
  error?: string;
}

function ChipBody({ filename, sizeBytes, category, status, error }: ChipBodyProps) {
  return (
    <>
      {status === 'uploading' ? (
        <Loader2 className="size-4 shrink-0 animate-spin" />
      ) : (
        <CategoryIcon category={category} />
      )}
      <span className="flex min-w-0 flex-col text-left">
        <span className="truncate text-xs font-medium">{filename}</span>
        <span className="truncate text-[10px] text-muted-foreground">
          {status === 'error' ? (error ?? 'Upload failed') : formatFileSize(sizeBytes)}
        </span>
      </span>
    </>
  );
}

const CHIP_CLASS =
  'flex max-w-[220px] items-center gap-2 rounded-lg border bg-muted/40 px-2.5 py-1.5';

/**
 * Read-only chip rendered on a sent/historical message. A click opens an image,
 * PDF or video in the viewer and downloads any other file.
 */
export function MessageAttachmentChip({ attachment }: { attachment: Attachment }) {
  const [viewing, setViewing] = useState(false);
  if (attachment.expired) {
    // Content was deleted by the retention sweep; only metadata remains, so
    // there is nothing to download.
    return (
      <div
        data-testid="message-attachment"
        className={`${CHIP_CLASS} opacity-60`}
        title={`${attachment.filename} — expired (files are kept for 7 days)`}
      >
        <ChipBody
          filename={attachment.filename}
          sizeBytes={attachment.sizeBytes}
          category={attachment.category}
          status="error"
          error="Expired"
        />
      </div>
    );
  }
  const kind = previewKind(attachment);
  if (kind) {
    return (
      <>
        <button
          type="button"
          onClick={() => setViewing(true)}
          data-testid="message-attachment"
          className={`${CHIP_CLASS} transition-colors hover:bg-muted`}
          title={`Open ${attachment.filename}`}
        >
          <ChipBody
            filename={attachment.filename}
            sizeBytes={attachment.sizeBytes}
            category={attachment.category}
          />
        </button>
        <AttachmentViewer attachment={attachment} kind={kind} open={viewing} onClose={() => setViewing(false)} />
      </>
    );
  }
  return (
    <a
      href={attachmentUrl(attachment.id)}
      download={attachment.filename}
      target="_blank"
      rel="noopener noreferrer"
      data-testid="message-attachment"
      className={`${CHIP_CLASS} transition-colors hover:bg-muted`}
      title={`Download ${attachment.filename}`}
    >
      <ChipBody
        filename={attachment.filename}
        sizeBytes={attachment.sizeBytes}
        category={attachment.category}
      />
    </a>
  );
}

/** Composer chip with a remove button, reflecting upload status. */
export function PendingAttachmentChip({
  attachment,
  onRemove,
}: {
  attachment: PendingAttachment;
  onRemove: (localId: string) => void;
}) {
  return (
    <div
      data-testid="composer-attachment"
      className={`${CHIP_CLASS} ${attachment.status === 'error' ? 'border-destructive/50' : ''}`}
    >
      <ChipBody
        filename={attachment.filename}
        sizeBytes={attachment.sizeBytes}
        category={attachment.category}
        status={attachment.status}
        error={attachment.error}
      />
      <button
        type="button"
        onClick={() => onRemove(attachment.localId)}
        className="ml-auto rounded-full p-0.5 text-muted-foreground hover:bg-muted-foreground/20 hover:text-foreground"
        aria-label={`Remove ${attachment.filename}`}
      >
        <X className="size-3.5" />
      </button>
    </div>
  );
}
