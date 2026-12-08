// Captures the web UI pages the website lets a visitor browse, into site/assets/app/.
//
// Runs this checkout's release runtime against a throwaway data dir filled with invented data,
// renders each page of the built web UI in Chromium, and saves its DOM with the web UI's stylesheet.
// Build both first: `cargo build --release` in backend/ and `npm run build --workspace=prism-agent-web`.
//
//   node scripts/site-pages/capture.mjs
import { spawn } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { adaptCss, adaptHtml, PAGE_PATHS } from './adapt.mjs';
import { mock } from './mocks.mjs';
import { seed } from './seed.mjs';

const ROOT = fileURLToPath(new URL('../../', import.meta.url));
const OUT = join(ROOT, 'site/assets/app');
// Always this checkout's build: a dev build reads the .env of the repository it was built in, which
// the blanking below covers only for this checkout.
const BIN = join(ROOT, 'backend/target/release/prism-server');
const PORT = 3013;
const BASE = `http://127.0.0.1:${PORT}`;

for (const need of [BIN, join(ROOT, 'web/dist/index.html')]) {
  if (!existsSync(need)) throw new Error(`${need} is missing: build the runtime and the web UI first.`);
}

// The runtime serves no file under a dot directory, which a worktree path has, so the UI is copied out.
const dir = mkdtempSync(join(tmpdir(), 'prism-site-pages-'));
cpSync(join(ROOT, 'web/dist'), join(dir, 'web'), { recursive: true });
for (const sub of ['data', 'home']) mkdirSync(join(dir, sub));

// The runtime fills unset variables from the checkout's .env, so every key there is set empty, and
// the capture never reaches a real chat workspace or model. The key pattern is the one the runtime's
// .env parser reads (`LINE` in backend/src/lib/environment.rs): `KEY=`, `KEY = ` and `KEY: `.
const dotenv = existsSync(join(ROOT, '.env')) ? readFileSync(join(ROOT, '.env'), 'utf8') : '';
const blank = Object.fromEntries([...dotenv.matchAll(/^\s*(?:export\s+)?([A-Za-z0-9_.-]+)(?:\s*=|:\s)/gm)].map(([, key]) => [key, '']));
const runtime = spawn(BIN, [], {
  cwd: dir,
  stdio: ['ignore', 'pipe', 'pipe'],
  env: {
    ...blank,
    HOME: join(dir, 'home'),
    PATH: '/usr/bin:/bin:/usr/sbin:/sbin',
    TZ: 'UTC',
    PORT: String(PORT),
    PRISM_HOST: '127.0.0.1',
    PRISM_WEB_DIR: join(dir, 'web'),
    PRISM_DATA_DIR: join(dir, 'data'),
    DATABASE_URL: `file:${join(dir, 'data/agent.db')}`,
    AGENT_ID: '7d2f8c1e-4b3a-4e9f-9a61-2c5d8e0f1a37',
    EXECUTION_ENVIRONMENT: 'local',
    LLM_PROVIDER: 'anthropic',
    ANTHROPIC_API_KEY: 'demo-key-not-real',
  },
});

let log = '';
runtime.stdout.on('data', (b) => { log += b; });
runtime.stderr.on('data', (b) => { log += b; });
const exited = new Promise((r) => runtime.once('exit', r));

try {
  for (let i = 0; ; i++) {
    if (runtime.exitCode !== null) throw new Error(`The runtime exited with ${runtime.exitCode}:\n${log.slice(-4000)}`);
    if (await fetch(`${BASE}/health`).then((r) => r.ok, () => false)) break;
    if (i > 120) throw new Error('The runtime did not answer /health within a minute.');
    await new Promise((r) => setTimeout(r, 500));
  }
  seed(join(dir, 'data/agent.db'));

  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, colorScheme: 'dark' });
  await mock(page);
  const pages = {};
  for (const [name, path] of Object.entries(PAGE_PATHS)) {
    await page.goto(BASE + path);
    await page.waitForTimeout(2500);
    await page.mouse.move(1279, 799); // no hover state in the capture
    await page.waitForTimeout(300);
    pages[name] = await page.evaluate(() => document.getElementById('root').outerHTML);
  }
  await browser.close();

  const cssFile = readdirSync(join(dir, 'web/assets')).find((f) => f.endsWith('.css'));
  const { css, properties } = adaptCss(readFileSync(join(dir, 'web/assets', cssFile), 'utf8'));
  rmSync(OUT, { recursive: true, force: true });
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, 'app.css'), css);
  writeFileSync(join(OUT, 'properties.css'), properties);
  for (const [name, html] of Object.entries(pages)) writeFileSync(join(OUT, `${name}.html`), adaptHtml(name, html));
  console.log(`Wrote ${Object.keys(pages).length} pages to ${OUT}`);
} finally {
  runtime.kill();
  await exited;
  rmSync(dir, { recursive: true, force: true });
}
