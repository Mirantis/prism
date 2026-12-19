import { useEffect, useRef, useState, type RefObject } from 'react';
import type { PDFPageProxy } from 'pdfjs-dist';

/**
 * One page, drawn while it is within a screen's height of the visible part of
 * `root`. A page further away frees its pixels and pdf.js's copy of its
 * content, because a phone browser limits the memory of a tab.
 */
export default function PdfPage({
  page,
  ratio,
  root,
  label,
  onFail,
}: {
  page: PDFPageProxy;
  ratio: number;
  root: RefObject<HTMLDivElement | null>;
  label: string;
  onFail: () => void;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [near, setNear] = useState(false);
  const [drawn, setDrawn] = useState(false);

  useEffect(() => {
    const observer = new IntersectionObserver(([entry]) => setNear(entry.isIntersecting), {
      root: root.current,
      rootMargin: '100% 0px',
    });
    observer.observe(canvas.current!);
    return () => observer.disconnect();
  }, [root]);

  useEffect(() => {
    const element = canvas.current!;
    if (!near) {
      element.width = 0;
      element.height = 0;
      setDrawn(false);
      page.cleanup();
      return;
    }
    const scale = (element.clientWidth * Math.min(devicePixelRatio, 2)) / page.getViewport({ scale: 1 }).width;
    const viewport = page.getViewport({ scale });
    element.width = Math.floor(viewport.width);
    element.height = Math.floor(viewport.height);
    const render = page.render({ canvas: element, viewport });
    render.promise.then(
      () => setDrawn(true),
      (error: unknown) => {
        if ((error as Error | undefined)?.name !== 'RenderingCancelledException') onFail();
      },
    );
    return () => render.cancel();
  }, [near, page, onFail]);

  return (
    <canvas
      ref={canvas}
      role="img"
      aria-label={label}
      data-rendered={drawn || undefined}
      style={{ aspectRatio: ratio }}
      className="block w-full rounded-sm border bg-muted"
    />
  );
}
