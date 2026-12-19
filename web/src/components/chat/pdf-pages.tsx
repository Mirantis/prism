import { useEffect, useRef, useState } from 'react';
import type { PDFDocumentLoadingTask, PDFPageProxy } from 'pdfjs-dist';
import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
import PdfPage from './pdf-page';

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
