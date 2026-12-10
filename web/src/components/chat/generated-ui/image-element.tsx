import type { Attachment } from '@/types';
import InlineImage from '../inline-image';

/** An image an extension's page embeds as a `data:` URI. */
const PAGE_IMAGE = /^data:image\/(png|jpeg|gif|webp);base64,/;

/** One of the message's own images, loaded as an inline image is, or an image a page embeds. */
export function ImageElement({ attachment, alt, attachments }: { attachment: string; alt: string; attachments: Attachment[] | null | undefined }) {
  if (PAGE_IMAGE.test(attachment)) {
    return <img src={attachment} alt={alt} className="max-h-[480px] max-w-full rounded-lg ring-1 ring-border" data-testid="page-image" />;
  }
  return <InlineImage src={attachment} alt={alt} attachments={attachments} />;
}
