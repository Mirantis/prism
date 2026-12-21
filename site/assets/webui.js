// The Prism web UI replica: builds the app frame and exposes the moves a scene makes.
import { icon } from './icons.js';

const LOGO = new URL('./prism-logo.svg', import.meta.url).href;

/** The chat header's buttons: the computer, then the call. */
export const CHAT_ACTIONS = () =>
  `<span class="pw-round">${icon('monitor')}</span><span class="pw-round">${icon('phone')}</span>`;
const NAV = [
  ['Workspace', [['overview', 'Overview', 'layout-dashboard'], ['chat', 'Chat', 'message-square']]],
  ['Automation', [['channels', 'Channels', 'messages-square'], ['cron', 'Tasks', 'clock'], ['webhooks', 'Webhooks', 'webhook']]],
  ['Agent', [['profile', 'Profile', 'bot'], ['extensions', 'Extensions', 'puzzle'], ['activity', 'Activity', 'activity'], ['spending', 'Spending', 'circle-dollar-sign']]],
];

const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const el = (html) => {
  const t = document.createElement('template');
  t.innerHTML = html.trim();
  return t.content.firstElementChild;
};
const tile = (size, logo) => `<span class="pw-tile" style="width:${size}px;height:${size}px"><img alt="" width="${logo}" height="${logo}" src="${LOGO}"></span>`;

export class WebUI {
  constructor(host, player) {
    this.p = player;
    this.root = el(`<div class="pw" data-status="idle">
      <aside class="pw-side">
        <div class="pw-side-head">
          <div class="pw-brand"><span class="pw-tile"><img alt="" width="20" height="20" src="${LOGO}"><span class="pw-presence"><i></i></span></span>
            <div class="pw-brand-text"><b>Atlas</b><span>Prism Agent</span></div></div>
          <div class="pw-btn-row pw-newchat">${icon('square-pen')}<span>New chat</span></div>
          <div class="pw-btn-row pw-search">${icon('search')}<span>Search</span><span class="pw-kbd">⌘ K</span></div>
        </div>
        <div class="pw-side-body">
          ${NAV.map(([label, items]) => `<div class="pw-group"><div class="pw-glabel">${label}</div>${items
            .map(([id, name, ic]) => `<div class="pw-btn-row pw-nav" data-nav="${id}">${icon(ic)}<span>${name}</span></div>`)
            .join('')}</div>`).join('')}
          <div class="pw-group pw-recents"><div class="pw-glabel">Recents ${icon('square-pen')}</div><div class="pw-glabel">Today</div><div class="pw-recent-list"></div></div>
        </div>
      </aside>
      <div class="pw-inset">
        <header class="pw-head"><span class="pw-iconbtn">${icon('panel-left')}</span><span class="pw-sep"></span><nav class="pw-crumbs"></nav>
          <div class="pw-head-right"></div></header>
        <div class="pw-view"></div>
      </div>
      <span class="pw-pointer">${POINTER}</span>
    </div>`);
    host.replaceChildren(this.root);
    this.view = this.root.querySelector('.pw-view');
    this.pointer = this.root.querySelector('.pw-pointer');
  }

  set status(s) { this.root.dataset.status = s; }

  nav(id) {
    this.p.onNav?.(id);
    this.root.querySelectorAll('.pw-nav').forEach((n) => n.toggleAttribute('data-active', n.dataset.nav === id));
  }

  crumbs(list, right = '') {
    this.root.querySelector('.pw-crumbs').innerHTML = list
      .map((c, i) => `<span class="${i === list.length - 1 ? 'cur' : ''}">${esc(c)}</span>`)
      .join(icon('chevron-right', 14));
    this.root.querySelector('.pw-head-right').innerHTML = right;
  }

  recents(list, active) {
    this.root.querySelector('.pw-recent-list').innerHTML = list
      .map((r) => `<div class="pw-btn-row pw-recent"${r === active ? ' data-active' : ''}>${esc(r)}</div>`)
      .join('');
  }

  addRecent(name) {
    const list = this.root.querySelector('.pw-recent-list');
    list.querySelectorAll('[data-active]').forEach((n) => n.removeAttribute('data-active'));
    list.prepend(el(`<div class="pw-btn-row pw-recent pw-new" data-active>${esc(name)}</div>`));
  }

  // ---- Chat ----
  chat({ crumbs, recents, active, day = 'Today' }) {
    this.nav('chat');
    this.crumbs(['Atlas', 'Chat', ...crumbs], CHAT_ACTIONS());
    this.recents(recents, active);
    this.view.innerHTML = `<div class="pw-view-in">
      <div class="pw-scroll"><div class="pw-col">${day ? `<div class="pw-day"><i></i><span>${day}</span><i></i></div>` : ''}</div></div>
      <div class="pw-composer-wrap"><div class="pw-composer">
        <div class="pw-ta"><span class="ph">Message your agent...</span><span class="txt"></span><span class="caret"></span></div>
        <div class="pw-addon"><span class="pw-cbtn">${icon('paperclip')}</span>
          <span class="pw-addon-r"><span class="pw-meter">2% context used</span><span class="pw-cbtn pw-stop">${icon('square', 12)}</span>
            <span class="pw-cbtn">${icon('mic')}</span><span class="pw-cbtn pw-send">${icon('arrow-up')}</span></span></div>
      </div><p class="pw-hint">Enter to send · Shift + Enter for a new line · / for commands</p></div></div>`;
    this.scroller = this.view.querySelector('.pw-scroll');
    this.col = this.view.querySelector('.pw-col');
    this.composer = this.view.querySelector('.pw-composer');
  }

  meter(text) { this.view.querySelector('.pw-meter').textContent = text; }

  async type(text, cps = 38) {
    const c = this.composer;
    const ph = c.querySelector('.ph');
    const txt = c.querySelector('.txt');
    c.setAttribute('data-focus', '');
    await this.p.wait(300);
    ph.hidden = true;
    for (let i = 0; i < text.length; i++) {
      txt.textContent = text.slice(0, i + 1);
      if (i === 0) c.querySelector('.pw-send').setAttribute('data-ready', '');
      await this.p.wait(1000 / cps + (text[i] === ' ' ? 18 : 0));
    }
    await this.p.wait(350);
  }

  clearComposer() {
    const c = this.composer;
    c.querySelector('.txt').textContent = '';
    c.querySelector('.ph').hidden = false;
    c.querySelector('.pw-send').removeAttribute('data-ready');
  }

  scrollEnd() {
    const s = this.scroller;
    const top = s.scrollHeight - s.clientHeight;
    if (top <= 0) return;
    if (this.p.instant) s.scrollTop = top;
    else s.scrollTo({ top, behavior: 'smooth' });
  }

  userMessage(text, time) {
    this.clearComposer();
    this.composer.removeAttribute('data-focus');
    // A URL in the message renders as a link, as the chat's markdown does.
    const body = esc(text).replace(/https?:\/\/[^\s<]+/g, (url) => `<a>${url}</a>`);
    this.col.append(el(`<div class="pw-m pw-m-user"><div class="pw-mu"><div class="pw-ub"><p>${body}</p></div><span class="pw-time">${time}</span></div></div>`));
    this.scrollEnd();
  }

  typing() {
    const t = el(`<div class="pw-typing">${tile(28, 16).replace('pw-tile', 'pw-tile pw-av')}<div class="pw-dots"><i></i><i></i><i></i></div></div>`);
    this.col.append(t);
    this.scrollEnd();
    return t;
  }

  // An agent reply: html is the bubble's content; tools is a list of [name, args, state].
  // `thinking` is the number of steps whose thinking the reply shows, folded above it.
  agentMessage(html, time, tools, thinking = 0) {
    this.col.querySelector('.pw-typing')?.remove();
    const m = el(`<div class="pw-m pw-m-agent">${tile(28, 16).replace('pw-tile', 'pw-tile pw-av')}<div class="pw-ab">
      <div class="pw-an"><span class="n">Atlas</span><span class="pw-time">${time}</span></div>
      ${thinking ? thinkingHtml(thinking) : ''}${html ? `<div class="pw-bub">${html}</div>` : ''}${tools ? toolsHtml(tools) : ''}</div></div>`);
    this.col.append(m);
    this.scrollEnd();
    return m;
  }

  // ---- Pointer ----
  async point(target, { click = true, dx = 0.5, dy = 0.5 } = {}) {
    const r = this.root.getBoundingClientRect();
    const scale = r.width / this.root.offsetWidth || 1;
    let x, y;
    if (Array.isArray(target)) [x, y] = target;
    else {
      const b = target.getBoundingClientRect();
      x = (b.left - r.left + b.width * dx) / scale;
      y = (b.top - r.top + b.height * dy) / scale;
    }
    this.pointer.setAttribute('data-on', '');
    this.pointer.style.transform = `translate(${x}px, ${y}px)`;
    await this.p.wait(this.p.instant ? 0 : 750);
    if (!click) return;
    this.pointer.removeAttribute('data-click');
    void this.pointer.offsetWidth;
    this.pointer.setAttribute('data-click', '');
    await this.p.wait(220);
  }

  hidePointer() { this.pointer.removeAttribute('data-on'); }
  parkPointer(x = 1180, y = 760) {
    this.pointer.style.transition = 'none';
    this.pointer.style.transform = `translate(${x}px, ${y}px)`;
    void this.pointer.offsetWidth;
    this.pointer.style.transition = '';
  }

  // ---- Computer panel ----
  // Opens the computer panel beside the chat (web/src/components/computer/chat-computer-watch-panel.tsx).
  computerPanel(html) {
    this.view.setAttribute('data-split', '');
    const panel = el(`<aside class="pw-cpanel"><div class="pw-cpanel-head"><span class="pw-cpanel-t"><b>Computer</b><small>Atlas's screen, live</small></span>
      <span class="pw-iconbtn">${icon('x', 16)}</span></div><div class="pw-cpanel-body">${html}</div></aside>`);
    this.view.append(panel);
    return panel;
  }

  // ---- Pages ----
  page(navId, crumb, html) {
    this.nav(navId);
    this.crumbs(['Atlas', crumb]);
    this.view.innerHTML = `<div class="pw-page">${html}</div>`;
    return this.view.firstElementChild;
  }
}

// The closed Thinking chip (web/src/components/chat/chat-reasoning.tsx).
export function thinkingHtml(steps) {
  return `<span class="pw-pill">${icon('chevron-right', 14, 'chev')}${icon('brain', 14)}<span>${steps === 1 ? 'Thinking' : `Thinking · ${steps} steps`}</span></span>`;
}

export function toolsHtml(tools, open = false) {
  const n = tools.length;
  return `<div class="pw-tools"${open ? ' data-open' : ''}><span class="pw-pill">${icon('chevron-right', 14, 'chev')}${icon('wrench', 14)}<span>${n} tool${n === 1 ? '' : 's'} used</span></span>
    <div class="pw-tlist">${tools.map(toolRow).join('')}</div></div>`;
}

export function toolRow([name, args, state = 'ok']) {
  return `<div class="pw-trow">${icon('chevron-right', 14)}<span class="dot${state === 'run' ? ' run' : ''}"></span><span class="tn">${esc(name)}</span><span class="ta">${esc(args)}</span></div>`;
}

export function taskHtml(t, isNew) {
  return `<li class="pw-task${isNew ? ' pw-new' : ''}"><span class="pw-itile${t.paused ? ' neutral' : ''}">${icon(t.event ? 'zap' : 'clock', 18)}</span>
    <div class="pw-task-b"><div class="pw-task-t"><h3>${esc(t.name)}</h3><span class="pw-state"><i${t.paused ? ' style="background:#8d8f91"' : ''}></i>${t.paused ? 'Paused' : 'Active'}</span></div>
    <p class="pw-task-i">${esc(t.instruction)}</p>
    <div class="pw-task-m">${t.meta}</div></div>
    <div class="pw-task-a"><span>${icon(t.paused ? 'play' : 'pause')}</span><span>${icon('pencil')}</span><span>${icon('trash-2')}</span></div></li>`;
}

const FOCUSABLE = 'a[href], area[href], button, input, select, textarea, iframe, summary, [tabindex], [contenteditable]:not([contenteditable="false"])';

// Takes `node` and everything under it, shadow roots included, out of the tab order.
function untabbable(node) {
  for (const n of [node, ...node.querySelectorAll('*')]) {
    if (n.matches(FOCUSABLE) && n.tabIndex !== -1) n.tabIndex = -1;
    if (n.shadowRoot) for (const child of n.shadowRoot.children) untabbable(child);
  }
}

// The replicas only animate, except for the web UI's sidebar links, which open its pages. This
// keeps those links in reach of the keyboard and assistive technology, and hides the rest of
// `root` from both. A captured page draws inside a shadow root, which is followed.
export function navOnly(root) {
  const hasNav = (n) => Boolean(n.querySelector('[data-nav]') || n.shadowRoot?.querySelector('[data-nav]'));
  for (const child of (root.shadowRoot ?? root).children) {
    if (child.matches('[data-nav]')) {
      child.removeAttribute('aria-hidden');
      child.setAttribute('role', 'button');
      child.tabIndex = 0;
    } else if (hasNav(child)) {
      child.removeAttribute('aria-hidden');
      navOnly(child);
    } else {
      child.setAttribute('aria-hidden', 'true');
      untabbable(child);
    }
  }
}

export { el, esc, LOGO };

const POINTER = `<svg width="22" height="22" viewBox="0 0 24 24"><path d="M5 2.5v17.2l4.3-4.1 2.8 6.4 2.7-1.2-2.8-6.3h6.1z" fill="#fff" stroke="#111" stroke-width="1.3" stroke-linejoin="round"/></svg>`;
