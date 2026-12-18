import type { Attachment } from '@/types';

/** How the attachment viewer shows a file. */
export type PreviewKind = 'image' | 'pdf' | 'video';

/** The viewer's preview for a file, or null for a file that a click downloads. */
export function previewKind(attachment: Attachment): PreviewKind | null {
  if (attachment.category === 'image' || attachment.category === 'pdf') return attachment.category;
  if (attachment.mediaType.startsWith('video/')) return 'video';
  return null;
}
