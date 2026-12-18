/// <reference types="vitest/config" />
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { TanStackRouterVite } from '@tanstack/router-plugin/vite';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';

/** The pdf.js folders the PDF viewer reads (`src/components/chat/pdf-pages.tsx`). */
const PDFJS_DATA = ['cmaps', 'wasm'];

/**
 * pdf.js's built-in CMaps and image decoders at `/pdfjs/<folder>/<file>`:
 * served from `pdfjs-dist` in development and copied into the bundle on build.
 */
function pdfjsData(): Plugin {
  const root = path.dirname(createRequire(import.meta.url).resolve('pdfjs-dist/package.json'));
  const files = (folder: string) => fs.readdirSync(path.join(root, folder));
  const types: Record<string, string> = { '.js': 'text/javascript', '.wasm': 'application/wasm' };
  return {
    name: 'pdfjs-data',
    configureServer(server) {
      server.middlewares.use('/pdfjs/', (req, res, next) => {
        const [folder, name, ...rest] = (req.url ?? '').split('?')[0].split('/').filter(Boolean);
        if (rest.length > 0 || !PDFJS_DATA.includes(folder) || !files(folder).includes(name)) return next();
        res.setHeader('Content-Type', types[path.extname(name)] ?? 'application/octet-stream');
        fs.createReadStream(path.join(root, folder, name)).pipe(res);
      });
    },
    generateBundle() {
      for (const folder of PDFJS_DATA) {
        for (const name of files(folder)) {
          this.emitFile({
            type: 'asset',
            fileName: `pdfjs/${folder}/${name}`,
            source: fs.readFileSync(path.join(root, folder, name)),
          });
        }
      }
    },
  };
}

export default defineConfig({
  plugins: [tailwindcss(), TanStackRouterVite({ quoteStyle: 'single' }), react(), pdfjsData()],
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
  test: {
    setupFiles: ['./src/test-setup.ts'],
  },
  server: {
    port: 5173,
    proxy: {
      '/agents': {
        target: 'http://localhost:3003',
        changeOrigin: true,
      },
      '/api/ws': {
        target: 'ws://localhost:3003',
        ws: true,
      },
      '/api/computer': {
        target: 'ws://localhost:3003',
        ws: true,
      },
    },
  },
});
