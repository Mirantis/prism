import { useEffect, useRef, useState, type RefObject } from 'react';
import type { PDFDocumentLoadingTask, PDFPageProxy } from 'pdfjs-dist';
import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';

/**
 * A pdf.js data folder, which `web/vite.config.ts` serves at `pdfjs/` beside the
 * bundle: `cmaps` holds the built-in CMaps a CJK font can name, `wasm` the JPEG
 * 2000 and JBIG2 image decoders. Absolute, since the worker resolves it.
 */
function pdfjsData(folder: 'cmaps' | 'wasm'): string {
  return new URL(`${import.meta.env.BASE_URL}pdfjs/${folder}/`, location.href).href;
}

interface Page {
  page: PDFPageProxy;
  ratio: number;
}

/**
 * Every page of a PDF in a scroll area. pdf.js loads only when a PDF opens, and
 * each document runs on a worker of its own, which closing the document stops.
 * `onFail` runs when the document or one of its pages cannot be drawn.
 */
export default function PdfPages({ file, label, onFail }: { file: Blob; label: string; onFail: () => void }) {
  const scroller = useRef<HTMLDivElement>(null);
  const [pages, setPages] = useState<Page[]>();

  useEffect(() => {
    let stopped = false;
    let task: PDFDocumentLoadingTask | undefined;
    const open = async () => {
      const pdfjs = await import('pdfjs-dist');
      const data = new Uint8Array(await file.arrayBuffer());
      if (stopped) return;
      pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
      task = pdfjs.getDocument({ data, cMapUrl: pdfjsData('cmaps'), wasmUrl: pdfjsData('wasm') });
      const pdf = await task.promise;
      const all = await Promise.all(Array.from({ length: pdf.numPages }, (_, index) => pdf.getPage(index + 1)));
      if (stopped) return;
      setPages(
        all.map((page) => {
          const { width, height } = page.getViewport({ scale: 1 });
          return { page, ratio: width / height };
        }),
      );
    };
    open().catch(() => {
      if (!stopped) onFail();
    });
    return () => {
      stopped = true;
      void task?.destroy();
    };
  }, [file, onFail]);

  return (
    <div
      ref={scroller}
      role="region"
      aria-label={label}
      tabIndex={0}
      className="min-h-0 flex-1 overflow-auto rounded-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
    >
      {pages ? (
        <>
          <p className="sr-only">The pages are pictures. Download the file to read it with a screen reader.</p>
          <div className="flex flex-col gap-3">
            {pages.map(({ page, ratio }, index) => (
              <PdfPage
                key={index}
                page={page}
                ratio={ratio}
                root={scroller}
                label={`Page ${index + 1} of ${pages.length}`}
                onFail={onFail}
              />
            ))}
          </div>
        </>
      ) : (
        <p role="status" className="text-muted-foreground">
          Loading…
        </p>
      )}
    </div>
  );
}

/**
 * One page, drawn while it is within a screen's height of the visible part of
 * `root`. A page further away frees its pixels and pdf.js's copy of its
 * content, because a phone browser limits the memory of a tab.
 */
function PdfPage({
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
