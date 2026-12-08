import { Player } from './player.js';
import { heroWeb, heroTui, meet, computer, schedule, coding } from './scenes.js';
import { footerBolt } from './footer-bolt.js';
import { footerLogo } from './footer-logo.js';
import { heroBackdrop } from './hero-backdrop.js';
import { arch } from './arch.js';
import { browse } from './webui-pages.js';
import { navOnly } from './webui.js';

const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

// ---- Install tabs: one choice for every install card on the page.
const OS_KEY = 'prism.site.os';
function pickOs(os) {
  $$('[data-install]').forEach((card) => {
    $$('[data-os]', card).forEach((b) => b.setAttribute('aria-selected', String(b.dataset.os === os)));
    $$('[data-for]', card).forEach((c) => { c.hidden = c.dataset.for !== os; });
  });
}
$$('[data-install] [data-os]').forEach((b) => b.addEventListener('click', () => {
  pickOs(b.dataset.os);
  try { localStorage.setItem(OS_KEY, b.dataset.os); } catch { /* storage blocked */ }
}));
let savedOs = null;
try { savedOs = localStorage.getItem(OS_KEY); } catch { /* storage blocked */ }
pickOs(savedOs || (/Win/.test(navigator.platform) ? 'windows' : 'unix'));

// ---- Copy buttons
$$('.copy').forEach((b) => b.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(b.dataset.copy);
    const label = b.textContent;
    b.textContent = 'Copied';
    b.setAttribute('data-done', '');
    setTimeout(() => { b.textContent = label; b.removeAttribute('data-done'); }, 1600);
  } catch { /* clipboard refused: the text stays selectable */ }
}));

// ---- Nav border once the page scrolls
const nav = document.querySelector('.nav');
addEventListener('scroll', () => nav.toggleAttribute('data-scrolled', scrollY > 8), { passive: true });

// ---- Reveal sections as they enter
const io = new IntersectionObserver((entries) => entries.forEach((e) => {
  if (e.isIntersecting) { e.target.setAttribute('data-in', ''); io.unobserve(e.target); }
}), { rootMargin: '0px 0px -8% 0px' });
$$('.sec-head, .arch, .cases').forEach((n, i) => {
  n.classList.add('reveal');
  n.style.transitionDelay = `${(i % 4) * 60}ms`;
  io.observe(n);
});

// The install section comes into focus word by word: each word starts blurred and scaled, and
// clears in reading order. --i is the word's place, which sets its delay.
{
  let i = 0;
  const words = (node, from = i) => {
    i = from;
    for (const t of Array.from(node.childNodes)) {
      if (t.nodeType === Node.ELEMENT_NODE) { words(t, i); continue; }
      const frag = document.createDocumentFragment();
      for (const part of t.textContent.split(/(\s+)/)) {
        if (!part) continue;
        if (/^\s+$/.test(part)) { frag.append(part); continue; }
        frag.append(Object.assign(document.createElement('span'), { className: 'bw', textContent: part, style: `--i:${i++}` }));
      }
      t.replaceWith(frag);
    }
  };
  const agents = document.querySelector('.agents');
  words(agents.querySelector('h2'), 0);
  words(agents.querySelector('h2 + p'), i + 3);
  agents.querySelectorAll('.txt-links li').forEach((li, n) => li.style.setProperty('--i', i + 4 + n * 3));
  words(agents.querySelector('.prompt p'), 0);
  agents.classList.add('blur-in');
  io.observe(agents);
}

// ---- Stages: a window that plays scenes, scaled to its width.
class Stage {
  constructor(el) {
    this.win = el.querySelector('.window');
    this.screen = el.querySelector('.screen');
    this.title = el.querySelector('[data-title]');
    this.pauseBtn = el.querySelector('.pause');
    this.paused = false;
    this.visible = false;
    this.player = null;
    // Counts what the screen was last asked to show, so a page that loads after a newer request
    // is dropped.
    this.view = 0;
    new ResizeObserver(() => this.fit()).observe(this.screen);
    new MutationObserver(() => this.fit()).observe(this.screen, { childList: true });
    // A scene adds to its replica as it plays, so the hiding follows every change.
    new MutationObserver(() => navOnly(this.screen)).observe(this.screen, { childList: true, subtree: true });
    new IntersectionObserver(([e]) => { this.visible = e.isIntersecting; this.sync(); }, { threshold: 0.2 }).observe(el);
    this.pauseBtn.addEventListener('click', () => {
      if (this.browsing) return this.onReplay?.();
      this.paused = !this.paused;
      this.showPause(this.paused);
      this.sync();
    });
    // The replica's sidebar opens its pages, which stops the scene.
    this.screen.addEventListener('click', (e) => {
      const nav = e.composedPath().find((n) => n.dataset?.nav);
      if (nav) this.browse(nav.dataset.nav);
    });
    this.screen.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      const nav = e.composedPath().find((n) => n.dataset?.nav);
      if (!nav) return;
      e.preventDefault();
      this.browse(nav.dataset.nav, { focus: true });
    });
    if (reduce) this.pauseBtn.hidden = true;
  }

  showPause(paused) {
    this.pauseBtn.setAttribute('aria-pressed', String(paused));
    this.pauseBtn.setAttribute('aria-label', paused ? 'Play animation' : 'Pause animation');
  }

  // Opens a page of the web UI replica. `focus` puts the keyboard on that page's sidebar link once
  // it shows, since the page may replace the scene the focused link was in.
  async browse(id, { focus = false } = {}) {
    this.player?.stop();
    this.player = null;
    this.browsing = true;
    this.paused = false;
    this.showPause(true);
    this.pauseBtn.hidden = false;
    this.win.dataset.kind = 'web';
    const view = ++this.view;
    const shown = browse(this.screen, id, () => this.view === view);
    this.tabs([`localhost:3003/${id === 'overview' ? '' : id}`], 0);
    this.sync();
    if (!(await shown) || !focus) return;
    this.screen.querySelector(':scope > .pw-app')?.shadowRoot.querySelector(`[data-nav="${id}"]`)?.focus();
  }

  fit() {
    const root = this.screen.firstElementChild;
    if (!root) return;
    const w = root.offsetWidth;
    const h = root.offsetHeight;
    const s = this.screen.clientWidth / w;
    root.style.transform = `scale(${s})`;
    this.screen.style.height = `${h * s}px`;
  }

  sync() {
    if (this.player) {
      this.player.paused = this.paused;
      this.player.visible = this.visible;
    }
    this.screen.firstElementChild?.toggleAttribute('data-paused', this.paused || !this.visible);
  }

  // The chrome's tabs: the first is the page's own title, and a scene may open more.
  tabs(list, active) {
    this.win.querySelectorAll('.title[data-extra]').forEach((t) => t.remove());
    this.title.textContent = list[0];
    this.title.after(...list.slice(1).map((text) => Object.assign(document.createElement('span'), { className: 'title', textContent: text })));
    this.win.querySelectorAll('.title').forEach((t, i) => {
      if (i > 0) t.dataset.extra = '';
      t.toggleAttribute('data-active', list.length > 1 && i === active);
    });
  }

  // Plays one scene; resolves true when it ran to its end.
  async play(scene, { kind, title }, { fade = true, seek = 0 } = {}) {
    this.view++;
    this.player?.stop();
    this.browsing = false;
    this.showPause(this.paused);
    if (reduce) this.pauseBtn.hidden = true;
    const p = new Player({ instant: reduce, seek });
    this.player = p;
    p.onNav = (id) => { this.title.textContent = `localhost:3003/${id === 'overview' ? '' : id}`; };
    p.onTabs = (list, active) => this.tabs(list, active);
    this.win.dataset.kind = kind;
    this.tabs([title], 0);
    if (fade) {
      this.screen.removeAttribute('data-swap');
      void this.screen.offsetWidth;
      this.screen.setAttribute('data-swap', '');
    }
    this.sync();
    const done = p.run((pl) => scene(this.screen, pl));
    this.sync();
    return done;
  }
}

// ---- Hero: the same task in either client
const CLIENTS = {
  web: [heroWeb, { kind: 'web', title: 'localhost:3003/chat' }],
  tui: [heroTui, { kind: 'tui', title: 'prism — ~/payments-api' }],
};
const hero = new Stage(document.querySelector('[data-stage="hero"]'));
let heroClient = 'web';
async function playHero() {
  const client = heroClient;
  // A repeat continues in the same window, so it starts without the fade.
  for (let fade = true; ; fade = false) {
    const ok = await hero.play(...CLIENTS[client], { fade });
    if (!ok || reduce || client !== heroClient) return;
  }
}
$$('[data-client]').forEach((b) => b.addEventListener('click', () => {
  if (b.dataset.client === heroClient && !hero.browsing) return;
  heroClient = b.dataset.client;
  document.querySelector('.hero-bg').dataset.client = heroClient;
  $$('[data-client]').forEach((x) => x.setAttribute('aria-selected', String(x === b)));
  playHero();
}));
hero.onReplay = playHero;
playHero();

// ---- Use cases: auto-advance through the list
const CASES = {
  meet: [meet, { kind: 'web', title: 'localhost:3003/chat' },
    'Animated replica: the user asks Atlas to join a Google Meet standup. Atlas joins, answers a question about the checkout error rate by voice, posts a dashboard link in the meeting chat, and schedules a check that Ravi asks for. An hour later the result reaches the chat.'],
  computer: [computer, { kind: 'web', title: 'localhost:3003/computer' },
    'Animated replica: the user asks Atlas to download the November invoice. The Computer page shows Atlas signing in to a billing portal in its own browser and downloading the invoice. The user takes control for a moment, then Atlas attaches the PDF in chat.'],
  schedule: [schedule, { kind: 'web', title: 'localhost:3003/cron' },
    'Animated replica: the user asks for a weekday 9:00 summary of stale pull requests. Atlas creates the scheduled task, and the Scheduled Tasks page lists it with its cron expression and Slack delivery.'],
  coding: [coding, { kind: 'tui', title: 'prism — ~/payments-api' },
    'Animated replica in the terminal UI: the user asks Atlas to have Claude Code add rate limiting and open a pull request. Atlas delegates the task, answers another question meanwhile, and reports when the pull request is up.'],
};
const order = Object.keys(CASES);
const casesStage = new Stage(document.querySelector('[data-stage="cases"]'));
const desc = document.querySelector('[data-case-desc]');
let current = null;
let progressId = 0;

function selectCase(name) {
  current = name;
  $$('[data-case]').forEach((b) => {
    b.setAttribute('aria-selected', String(b.dataset.case === name));
    b.style.setProperty('--p', '0%');
  });
  desc.textContent = CASES[name][2];
}

// A scene's length: the scene run off screen with every wait skipped.
const lengths = {};
async function sceneLength(name) {
  if (!lengths[name]) {
    const p = new Player({ seek: Infinity });
    await p.run((pl) => CASES[name][0](document.createElement('div'), pl));
    p.stop();
    lengths[name] = p.elapsed;
  }
  return lengths[name];
}

async function playCase(name, at = 0) {
  selectCase(name);
  const [scene, opts] = CASES[name];
  const est = await sceneLength(name);
  if (current !== name) return;
  const run = casesStage.play(scene, opts, { seek: at * est });
  const p = casesStage.player;
  const btn = document.querySelector(`[data-case="${name}"]`);
  cancelAnimationFrame(progressId);
  const tick = () => {
    btn.style.setProperty('--p', `${Math.min(100, (p.elapsed / est) * 100)}%`);
    if (!p.stopped) progressId = requestAnimationFrame(tick);
  };
  if (!reduce) tick();
  const ok = await run;
  if (!ok || reduce || current !== name) return;
  playCase(order[(order.indexOf(name) + 1) % order.length]);
}

// The title starts a case from its beginning; a point on its progress bar starts it there.
$$('[data-case]').forEach((b) => {
  const bar = b.querySelector('.bar');
  const at = (e) => {
    const r = bar.getBoundingClientRect();
    return Math.min(0.98, Math.max(0, (e.clientX - r.left) / r.width));
  };
  b.addEventListener('click', (e) => playCase(b.dataset.case, e.target.closest('.bar') ? at(e) : 0));
  bar.addEventListener('pointermove', (e) => bar.style.setProperty('--h', `${at(e) * 100}%`));
});
casesStage.onReplay = () => playCase(current);
$$('[data-case]').forEach((b, i, all) => b.addEventListener('keydown', (e) => {
  const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!step) return;
  e.preventDefault();
  const next = all[(i + step + all.length) % all.length];
  next.focus();
  next.click();
}));

// Start the cases once they first come into view, so the first scene is seen from its start.
new IntersectionObserver(([e], obs) => {
  if (!e.isIntersecting) return;
  obs.disconnect();
  playCase('meet');
}, { threshold: 0.25 }).observe(document.querySelector('.cases'));

footerBolt(document.querySelector('.foot-art'));
footerLogo(document.querySelector('.foot-art canvas'));
heroBackdrop(document.querySelector('.hero-bg'));
arch(document.querySelector('.arch'));
