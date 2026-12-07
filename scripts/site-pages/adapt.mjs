// Fits the web UI's stylesheet and captured pages to the site's replica: a fixed 1280x800 dark
// window inside a shadow root, where only the sidebar links lead anywhere.
const W = 1280;
const H = 800;

// Whether a media query holds in that window: true or false, or null to keep the rule.
function holds(query) {
  const q = query.trim();
  const min = q.match(/^\(width>=([\d.]+)rem\)$/);
  if (min) return W >= Number(min[1]) * 16;
  if (/^\(width<=?[\d.]+rem\)$/.test(q) || q.startsWith('not all and (width>=')) return false;
  const fixed = {
    '(hover:hover)': true, '(hover:none)': false, '(forced-colors:active)': false,
    '(prefers-color-scheme:light)': false, '(prefers-color-scheme:dark)': true,
  };
  return fixed[q] ?? null;
}

function resolveMedia(css) {
  let out = '';
  let i = 0;
  for (;;) {
    const at = css.indexOf('@media', i);
    if (at < 0) return out + css.slice(i);
    const open = css.indexOf('{', at);
    const query = css.slice(at + 6, open);
    if (query.includes('\\')) { // an escaped class name, not a rule
      out += css.slice(i, open + 1);
      i = open + 1;
      continue;
    }
    let depth = 1;
    let end = open + 1;
    while (depth) depth += { '{': 1, '}': -1 }[css[end++]] ?? 0;
    const body = resolveMedia(css.slice(open + 1, end - 1));
    const verdict = holds(query);
    out += css.slice(i, at) + (verdict === true ? body : verdict === null ? `@media${query}{${body}}` : '');
    i = end;
  }
}

// Returns the stylesheet for the shadow root, and the @property rules, which work only in the document.
export function adaptCss(source) {
  let css = resolveMedia(source);
  const property = /@property[^{]*\{[^}]*\}/g;
  const properties = (css.match(property) ?? []).join('');
  css = css.replace(property, '')
    .replace(/([\d.]+)(?:dvh|svh|lvh|vh)\b/g, (_, n) => `${Number(((n * H) / 100).toPrecision(6))}px`)
    .replace(/([\d.]+)(?:dvw|vw)\b/g, (_, n) => `${Number(((n * W) / 100).toPrecision(6))}px`)
    .replaceAll(':root', ':host')
    .replace(/(^|[}{,])body\{/g, '$1.app-body{')
    .replace(/(^|[}{,])html\{/g, '$1:host{');
  return { css, properties };
}

const PAGES = { '/': 'overview', '/chat': 'chat', '/channels': 'channels', '/cron': 'cron', '/webhooks': 'webhooks', '/profile': 'profile',
  '/computer': 'computer', '/extensions': 'extensions', '/activity': 'activity', '/spending': 'spending' };

export function adaptHtml(name, html) {
  let h = html.replaceAll('src="/prism-logo.svg"', 'src="assets/prism-logo.svg"')
    .replace(/href="(\/[a-z]*)"/g, (_, path) => (PAGES[path] ? `data-nav="${PAGES[path]}"` : ''))
    .replace(/href="\/chat\/[^"]*"/g, 'data-nav="chat"')
    .replace(/href="(?:#|https?:)[^"]*"/g, '');
  if (name === 'computer') {
    // The site draws the computer-use demo's desktop on this screen, so Prism is at work on it, and
    // the capture's failed screen connection is not shown.
    h = h.replace('Preparing your computer', 'Prism is working')
      .replace('<p role="alert" class="text-sm text-destructive">Reconnecting to the computer…</p>', '');
  }
  return h;
}

export const PAGE_PATHS = Object.fromEntries(Object.entries(PAGES).map(([path, name]) => [name, path]));
