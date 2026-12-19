// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { PreviewKind } from '@/lib/attachment-preview';
import type { Attachment } from '@/types';
import AttachmentViewer from './attachment-viewer';

const pdfFiles = vi.hoisted(() => [] as Blob[]);
vi.mock('./pdf-pages', () => ({
  default: ({ file, label }: { file: Blob; label: string }) => {
    pdfFiles.push(file);
    return <p>PDF pages of {label}</p>;
  },
}));

const createObjectURL = vi.fn((blob: Blob) => `blob:viewer/${blob.type}`);
const revokeObjectURL = vi.fn();

beforeEach(() => {
  pdfFiles.length = 0;
  Object.assign(URL, { createObjectURL, revokeObjectURL });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  createObjectURL.mockClear();
  revokeObjectURL.mockClear();
});

function attachment(filename: string, mediaType: string, category: Attachment['category']): Attachment {
  return { id: `att-${filename}`, filename, mediaType, sizeBytes: 2048, category };
}

const svg = attachment('chart.svg', 'image/svg+xml', 'image');
const clip = attachment('clip.mp4', 'video/mp4', 'unreadable');
const slides = attachment('slides.pdf', 'application/pdf', 'pdf');

/** A fetch that answers each call with the next of `answers`; a missing one never settles. */
function stubFetch(...answers: Array<'ok' | 'fail'>) {
  const calls: Array<{ url: string; signal: AbortSignal }> = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    calls.push({ url, signal: init.signal! });
    const answer = answers[calls.length - 1];
    if (answer === undefined) return new Promise<Response>(() => {});
    if (answer === 'fail') return Promise.reject(new TypeError('Failed to fetch'));
    return Promise.resolve({ ok: true, blob: async () => new Blob(['bytes']) } as Response);
  });
  vi.stubGlobal('fetch', fetch);
  return calls;
}

function open(file: Attachment, kind: PreviewKind) {
  const onClose = vi.fn();
  const view = render(<AttachmentViewer attachment={file} kind={kind} open onClose={onClose} />);
  return { ...view, onClose };
}

describe('AttachmentViewer', () => {
  it('draws an image from the runtime URL, which keeps an SVG under its own policy', () => {
    const calls = stubFetch();
    open(svg, 'image');
    expect(screen.getByRole('img', { name: 'chart.svg' }).getAttribute('src')).toBe('/agents/attachments/att-chart.svg');
    expect(calls).toHaveLength(0);
    expect(createObjectURL).not.toHaveBeenCalled();
  });

  it('plays a video from a blob URL of its own media type', async () => {
    stubFetch('ok');
    const { container } = open(clip, 'video');
    await waitFor(() => expect(document.querySelector('video')).not.toBeNull());
    expect(document.querySelector('video')!.getAttribute('src')).toBe('blob:viewer/video/mp4');
    expect(createObjectURL.mock.calls[0][0].type).toBe('video/mp4');
    expect(container).toBeTruthy();
  });

  it('gives a PDF its bytes and makes no object URL', async () => {
    stubFetch('ok');
    open(slides, 'pdf');
    expect(await screen.findByText('PDF pages of slides.pdf')).toBeTruthy();
    expect(pdfFiles.at(-1)).toBeInstanceOf(Blob);
    expect(createObjectURL).not.toHaveBeenCalled();
  });

  it('frees the video URL when the viewer closes', async () => {
    stubFetch('ok');
    const { rerender, onClose } = open(clip, 'video');
    await waitFor(() => expect(document.querySelector('video')).not.toBeNull());
    rerender(<AttachmentViewer attachment={clip} kind="video" open={false} onClose={onClose} />);
    await waitFor(() => expect(revokeObjectURL).toHaveBeenCalledWith('blob:viewer/video/mp4'));
  });

  it('stops a pending read when the viewer closes', async () => {
    const calls = stubFetch();
    const { rerender, onClose } = open(clip, 'video');
    expect(screen.getByRole('status').textContent).toBe('Loading…');
    rerender(<AttachmentViewer attachment={clip} kind="video" open={false} onClose={onClose} />);
    await waitFor(() => expect(calls[0].signal.aborted).toBe(true));
    expect(createObjectURL).not.toHaveBeenCalled();
  });

  it('reads the file again after a failed load', async () => {
    const calls = stubFetch('fail', 'ok');
    open(clip, 'video');
    expect((await screen.findByRole('alert')).textContent).toContain('The file could not be loaded.');
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(document.querySelector('video')).not.toBeNull());
    expect(calls).toHaveLength(2);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('offers the download when the browser cannot play the video', async () => {
    stubFetch('ok');
    open(clip, 'video');
    await waitFor(() => expect(document.querySelector('video')).not.toBeNull());
    fireEvent.error(document.querySelector('video')!);
    expect(await screen.findByText(/This file cannot be shown here/)).toBeTruthy();
    expect(document.querySelector('video')).toBeNull();
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:viewer/video/mp4');
    expect(screen.getByRole('link', { name: 'Download' }).getAttribute('href')).toBe('/agents/attachments/att-clip.mp4');
  });

  it('loads the image again after it failed to load', async () => {
    stubFetch();
    open(svg, 'image');
    const first = screen.getByRole('img', { name: 'chart.svg' });
    fireEvent.error(first);
    expect((await screen.findByRole('alert')).textContent).toContain('The file could not be loaded.');
    expect(screen.getByRole('link', { name: 'Download' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    const second = screen.getByRole('img', { name: 'chart.svg' });
    expect(second).not.toBe(first);
    expect(second.getAttribute('src')).toBe('/agents/attachments/att-chart.svg');
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
