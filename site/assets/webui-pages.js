// The web UI's pages for browsing the replica by its sidebar. Each page is the real web UI's
// rendered DOM with invented data, captured from a running runtime and drawn with the web UI's own
// stylesheet inside a shadow root, so the site's styles and the app's never meet. Only the
// sidebar links and the page's scrolling take the pointer.
import { desktop } from './scenes.js';
import { navOnly } from './webui.js';

const BASE = new URL('./app/', import.meta.url).href;
const pages = {};
let properties = null;
let sheets = null;

// Fetches `url` as text, and rejects an error response.
function text(url) {
  return fetch(url).then((r) => {
    if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
    return r.text();
  });
}

// A failed fetch leaves the cache, so the next click fetches again.
function load(id) {
  pages[id] ||= text(`${BASE}${id}.html`).catch((e) => {
    delete pages[id];
    throw e;
  });
  return pages[id];
}

function sheet(text) {
  const s = new CSSStyleSheet();
  s.replaceSync(text);
  return s;
}

// The app's stylesheet, the rules below, and the computer-use desktop's rules from scenes.css.
function loadSheets() {
  const desk = text(new URL('./scenes.css', import.meta.url))
    .then((css) => [...sheet(css).cssRules].filter((r) => r.selectorText?.includes('.dk')).map((r) => r.cssText).join('\n'));
  return Promise.all([text(`${BASE}app.css`), desk]).then(([app, dk]) => [app, LOCAL, dk].map(sheet));
}

// Brings `from` to the shape of `to`, keeping every node that did not change, so moving between
// pages repaints only what differs.
function morph(from, to) {
  if (from.nodeType !== to.nodeType || from.nodeName !== to.nodeName) return from.replaceWith(to);
  if (from.nodeType !== Node.ELEMENT_NODE) {
    if (from.nodeValue !== to.nodeValue) from.nodeValue = to.nodeValue;
    return;
  }
  for (const { name } of Array.from(from.attributes)) if (!to.hasAttribute(name)) from.removeAttribute(name);
  for (const { name, value } of to.attributes) if (from.getAttribute(name) !== value) from.setAttribute(name, value);
  const a = [...from.childNodes];
  const b = [...to.childNodes];
  b.forEach((node, i) => (a[i] ? morph(a[i], node) : from.append(node)));
  a.slice(b.length).forEach((node) => node.remove());
}

// Shows page `id` in `host` once it has loaded, unless `current()` says by then that the host has
// moved on (another page, or a scene), and resolves whether it did.
export async function browse(host, id, current = () => true) {
  // Registered custom properties only take effect in the document.
  properties ||= document.head.appendChild(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: `${BASE}properties.css` }));
  sheets ||= loadSheets().catch((e) => {
    sheets = null;
    throw e;
  });
  const [html, adopted] = await Promise.all([load(id), sheets]);
  if (!current()) return false;
  const next = document.createElement('div');
  next.className = 'app-body';
  next.dataset.theme = 'dark';
  next.innerHTML = html;

  let root = host.querySelector(':scope > .pw-app');
  if (root) {
    morph(root.shadowRoot.querySelector('.app-body'), next);
  } else {
    root = document.createElement('div');
    root.className = 'pw-app';
    const shadow = root.attachShadow({ mode: 'open' });
    shadow.adoptedStyleSheets = adopted;
    shadow.append(next);
    host.replaceChildren(root);
  }
  const body = root.shadowRoot.querySelector('.app-body');
  body.querySelector('#main-content')?.scrollTo(0, 0);
  if (id === 'computer') showDesktop(body);
  navOnly(host);
  return true;
}

// The capture has no screen to show, so the Computer page shows the computer-use demo's desktop.
function showDesktop(body) {
  const empty = [...body.querySelectorAll('p')].find((p) => p.textContent === 'Computer unavailable')?.parentElement;
  if (!empty) return;
  const screen = empty.parentElement;
  empty.remove();
  const d = desktop(screen, { instant: true, wait: () => Promise.resolve() });
  d.open('invoices');
  // The visitor's own pointer is the one in use here; the agent's belongs to the demo.
  screen.querySelector('.dk-cursor').remove();
}

const LOCAL = `
:host { display: block; }
.app-body { position: relative; width: 1280px; height: 800px; overflow: hidden; transform: translateZ(0); text-align: left; }
.app-body * { pointer-events: none !important; }
.app-body [data-nav], .app-body #main-content { pointer-events: auto !important; cursor: pointer; }
.app-body #main-content { cursor: default; }
.app-body [data-nav]:focus-visible { outline: 2px solid #fff; outline-offset: -2px; border-radius: 8px; }
.skip-link { display: none !important; }
`;
