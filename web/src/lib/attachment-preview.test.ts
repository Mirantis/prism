import { describe, expect, it } from 'vitest';
import type { Attachment } from '@/types';
import { previewKind } from './attachment-preview';

function attachment(mediaType: string, category: Attachment['category']): Attachment {
  return { id: 'att-1', filename: 'file', mediaType, sizeBytes: 1, category };
}

describe('previewKind', () => {
  it('shows images, PDFs and videos', () => {
    expect(previewKind(attachment('image/svg+xml', 'image'))).toBe('image');
    expect(previewKind(attachment('application/pdf', 'pdf'))).toBe('pdf');
    expect(previewKind(attachment('video/webm', 'unreadable'))).toBe('video');
  });

  it('leaves any other file to a download', () => {
    expect(previewKind(attachment('text/plain', 'text'))).toBeNull();
    expect(previewKind(attachment('application/octet-stream', 'unreadable'))).toBeNull();
    expect(previewKind(attachment('audio/mpeg', 'unreadable'))).toBeNull();
  });
});
