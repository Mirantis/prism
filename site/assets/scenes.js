// Scripted sessions for the replicas. The names, hosts and numbers are invented.
import { icon } from './icons.js';
import { WebUI, el, esc, taskHtml, toolRow, LOGO } from './webui.js';
import { TUI } from './tui.js';
import { Player } from './player.js';

const PHONE = () => `<span class="pw-round">${icon('phone')}</span>`;
const RECENTS = ['Kubernetes cost review', 'Set up nightly backups', 'Weekly on-call summary', 'Migrate auth to Postgres 16'];

const RETRY_PROMPT = "The retry tests fail. Run them and show me the fix as a diff. Don't edit any file.";
const RETRY_TOOLS = [
  ['Shell Exec', 'pwd; ls; git status 2>&1 | head; grep -ril retry --include=*.* . 2>/dev/null'],
  ['Shell Exec', 'cat -n payments/retry.py; cat -n tests/test_retry.py; python -m pytest tests/test_retry.py -q'],
  ['Shell Exec', 'PYTHONDONTWRITEBYTECODE=1 python -m unittest tests.test_retry 2>&1 | tail -20'],
  ['Shell Exec', 'PYTHONDONTWRITEBYTECODE=1 python -c "import payments.retry as r; r.BASE_DELAY_S = 30 …"'],
];
const RETRY_TEXT = 'Both tests in `tests/test_retry.py` fail because `backoff` uses `2 ** attempt` on a 1-based attempt number, which doubles every delay (60…960 instead of 30…480). With the change below patched in at runtime, both tests passed, and no file was edited:';
const RETRY_DIFF = [
  '--- a/payments/retry.py',
  '+++ b/payments/retry.py',
  '@@ -9 +9 @@ def backoff(attempt: int) -> int:',
  '-    return BASE_DELAY_S * 2 ** attempt',
  '+    return BASE_DELAY_S * 2 ** (attempt - 1)',
];

const md = (s) => esc(s).replace(/`([^`]+)`/g, '<code>$1</code>').replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
const codeBlock = (lang, lines) =>
  `<div class="pw-code"><div class="pw-code-h"><span>${lang}</span><span class="pw-iconbtn">${icon('copy', 14)}</span></div><pre><code>${esc(lines.join('\n'))}</code></pre></div>`;

// Sends a message the way a person does: type, press Enter, wait for the turn.
async function send(ui, p, text, time) {
  await ui.type(text);
  ui.userMessage(text, time);
  ui.status = 'working';
  await p.wait(500);
  ui.typing();
}

async function openTools(ui, p, msg) {
  const tools = msg.querySelector('.pw-tools');
  const pill = tools.querySelector('.pw-pill');
  await ui.point(pill);
  pill.setAttribute('data-hover', '');
  tools.setAttribute('data-open', '');
  ui.scrollEnd();
  await p.wait(400);
  pill.removeAttribute('data-hover');
}

// ---------------------------------------------------------------- Hero
export async function heroWeb(host, p) {
  const ui = new WebUI(host, p);
  ui.chat({ crumbs: ['New chat'], recents: RECENTS });
  ui.parkPointer();
  await p.wait(700);
  await send(ui, p, RETRY_PROMPT, '09:41 AM');
  ui.addRecent('Retry test failures');
  ui.crumbs(['Atlas', 'Chat', 'Retry test failures'], PHONE());
  await p.wait(3200);
  const msg = ui.agentMessage(`<p>${md(RETRY_TEXT)}</p>${codeBlock('diff', RETRY_DIFF)}`, '09:41 AM', RETRY_TOOLS);
  ui.status = 'idle';
  ui.meter('3% context used');
  await p.wait(1600);
  await openTools(ui, p, msg);
  await p.wait(1200);
  ui.hidePointer();
  await p.wait(3000);
}

// The hero backdrop's terminal: the hero's first turn, finished, sized to the web UI's 1280x800.
export async function heroTuiStill(host) {
  const t = new TUI(host, new Player({ instant: true }), { cols: 148, rows: 38 });
  t.prompt(RETRY_PROMPT);
  await t.say(RETRY_TEXT);
  t.blank();
  await t.code(RETRY_DIFF);
  t.tool('Ran', 'cat -n payments/retry.py; cat -n tests/test_retry.py; python -m pytest tests/test_retry.py -q', 'exit 0 · 30 lines');
  t.tool('Ran', 'PYTHONDONTWRITEBYTECODE=1 python -m unittest tests.test_retry 2>&1 | tail -20', 'exit 0 · 20 lines');
  t.turnEnd('Worked 12s · 4 tool calls · Opus 5.5');
  t.setMeter(3);
}

export async function heroTui(host, p) {
  const t = new TUI(host, p);
  await p.wait(600);
  await t.type(RETRY_PROMPT);
  t.prompt(RETRY_PROMPT);
  const w = t.working();
  await p.wait(900);
  for (let step = 0; step < 4; step++) {
    w.tool = 'shell_exec';
    await p.wait(950);
  }
  w.stop();
  await t.say(RETRY_TEXT);
  t.blank();
  await t.code(RETRY_DIFF);
  t.tool('Ran', 'pwd; ls; git status 2>&1 | head; grep -ril retry --include=*.* . 2>/dev/null', 'exit 0 · 8 lines');
  await p.wait(60);
  t.tool('Ran', 'cat -n payments/retry.py; cat -n tests/test_retry.py; python -m pytest tests/test_retry.py -q', 'exit 0 · 30 lines');
  await p.wait(60);
  t.tool('Ran', 'PYTHONDONTWRITEBYTECODE=1 python -m unittest tests.test_retry 2>&1 | tail -20', 'exit 0 · 20 lines');
  await p.wait(60);
  t.tool('Ran', 'PYTHONDONTWRITEBYTECODE=1 python -c " …', 'exit 0 · 3 lines');
  t.turnEnd('Worked 12s · 4 tool calls · Opus 5.5');
  t.setMeter(3);
  // A still frame (reduced motion) ends on the finished task; /context and /clear only play.
  if (p.instant) return;
  await p.wait(3500);
  await t.command('/context');
  t.blank();
  t.contextReport({
    window: 1_000_000,
    categories: [['System prompt', 6200], ['Built-in tools', 9400], ['MCP tools', 4100], ['Agent documents', 2300], ['Memory', 1200], ['Skills and plugins', 1600], ['Messages', 6800]],
    compaction: 90,
    mcpTools: 24,
    skills: 12,
  });
  await p.wait(5000);
  await t.command('/clear');
  t.clear();
  await p.wait(1500);
}

// ---------------------------------------------------------------- Google Meet
export async function meet(host, p) {
  const ui = new WebUI(host, p);
  ui.chat({ crumbs: ['New chat'], recents: RECENTS });
  ui.parkPointer();
  await p.wait(600);
  const link = 'https://meet.google.com/kfp-qzvb-wrt';
  await send(ui, p, `Join our standup and stay for questions: ${link}`, '09:58 AM');
  ui.addRecent('Standup');
  ui.crumbs(['Atlas', 'Chat', 'Standup'], PHONE());
  await p.wait(2200);
  ui.agentMessage(`<p>I'm in the waiting room. When a host admits me, I'll listen and answer when someone asks me something.</p>`, '09:58 AM', [['Join Meeting', 'meet.google.com/kfp-qzvb-wrt']]);
  ui.status = 'idle';
  await p.wait(2000);

  // The call as Mia sees it, drawn at Meet's own size and scaled to the window.
  // Each person: name, initial, avatar colour, the two tile shades, badge colour, badge icon colour.
  const people = {
    DO: ['Dana Ortiz', 'D', '#e8710a', '#3f1d08', '#633d26', '#542100', '#f6c8a9'],
    RM: ['Ravi Menon', 'R', '#129eaf', '#05282e', '#244a50', '#00404a', '#a6e6ef'],
    AT: ['Atlas', '', '#0f0f12', '#2c0c22', '#4d2a40', '#561137', '#f5c0d8'],
    ME: ['You', 'M', '#8430ce', '#1f0c33', '#3d2b55', '#3a1463', '#dcc4f7'],
  };
  const avatar = (who, cls) => (who === 'AT'
    ? `<span class="${cls} mt-av-logo"><img alt="" src="${LOGO}"></span>`
    : `<span class="${cls}" style="background:${people[who][2]}">${people[who][1]}</span>`);
  const tile = (who) => {
    const [n, , , a, b, badge, ic] = people[who];
    return `<div class="mt-tile" data-who="${who}" style="--t1:${a};--t2:${b};--bd:${badge};--bi:${ic}">${avatar(who, 'mt-av')}
      <span class="mt-badge">${icon('mic-off', 18)}<span class="mt-bars"><i></i><i></i><i></i></span></span><span class="mt-name">${n}</span></div>`;
  };
  const notes = '<svg class="ic" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.17 6.81a2.83 2.83 0 0 0-4-4L4.84 15.17a2 2 0 0 0-.5.83l-1.32 4.35a.5.5 0 0 0 .62.62l4.35-1.32a2 2 0 0 0 .83-.5z"/><path d="M6 2.5 6.8 4.2 8.5 5 6.8 5.8 6 7.5 5.2 5.8 3.5 5 5.2 4.2z" fill="currentColor" stroke-width="1"/></svg>';
  const star = '<svg width="24" height="24" viewBox="0 0 24 24"><defs><linearGradient id="mt-star" x1="3" y1="21" x2="21" y2="3"><stop offset="0" stop-color="#4f7ff6"/><stop offset=".45" stop-color="#9b72cb"/><stop offset=".7" stop-color="#e2526b"/><stop offset="1" stop-color="#f6b93b"/></linearGradient></defs><path d="M12 2c.6 5.3 4.7 9.4 10 10-5.3.6-9.4 4.7-10 10-.6-5.3-4.7-9.4-10-10 5.3-.6 9.4-4.7 10-10z" fill="url(#mt-star)"/></svg>';
  const call = el(`<div class="mt">
      <div class="mt-page">
        <div class="mt-top">
          <span class="mt-meta"><span>9:59 AM</span><i></i><span>kfp-qzvb-wrt</span>${icon('info', 20)}</span>
          <span class="mt-tr"><span class="mt-ppl">${avatar('DO', 'mt-pav')}${avatar('RM', 'mt-pav')}${avatar('AT', 'mt-pav')}<b>4</b></span><span class="mt-round">${notes}</span></span>
        </div>
        <div class="mt-main">
          <div class="mt-grid">${tile('DO')}${tile('RM')}${tile('AT')}${tile('ME')}</div>
          <div class="mt-cap"></div>
          <div class="mt-snack">Atlas left the meeting</div>
        </div>
        <aside class="mt-panel">
          <div class="mt-ph"><b>In-call messages</b>${icon('x', 24)}</div>
          <div class="mt-toggle"><span>Let everyone send messages</span><i></i></div>
          <p class="mt-note">Unless they're pinned, messages can only be seen by people in the call when the message is sent. All messages are deleted when the call ends.</p>
          <div class="mt-msgs"></div>
          <div class="mt-send"><span>Send a message</span>${icon('send-horizontal', 20)}</div>
        </aside>
        <div class="mt-bottom">
          <span class="mt-ask"><span class="st">${star}</span><span class="t">Ask Gemini</span><span class="chip">${icon('eye', 16)}Only you</span><span class="up">${icon('arrow-up', 18)}</span></span>
          <span class="mt-ctrl">
            <span class="mt-split">${icon('chevron-up', 18)}<span>${icon('mic-off', 24)}</span></span>
            <span class="mt-split">${icon('chevron-up', 18)}<span>${icon('video-off', 24)}</span></span>
            <span class="mt-b">${icon('monitor-up', 24)}</span><span class="mt-b">${icon('smile', 24)}</span><span class="mt-b on">${icon('languages', 24)}</span>
            <span class="mt-b">${icon('hand', 24)}</span><span class="mt-b more">${icon('ellipsis-vertical', 24)}</span><span class="mt-b end">${icon('phone', 24)}</span>
          </span>
          <span class="mt-side"><span class="on">${icon('message-square-text', 24)}</span><span>${icon('grip', 24)}</span><span>${icon('user-lock', 24)}</span></span>
        </div>
      </div></div>`);
  // The user opens the meeting in a second tab of the same browser.
  const TABS = ['localhost:3003/chat', 'meet.google.com/kfp-qzvb-wrt'];
  p.onTabs?.(TABS, 1);
  ui.root.append(call);
  const cap = call.querySelector('.mt-cap');
  const speak = async (who, name, text, ms = 2600) => {
    call.querySelectorAll('.mt-tile').forEach((t) => t.toggleAttribute('data-speaking', t.dataset.who === who));
    const av = avatar(who, 'mt-cav');
    cap.innerHTML = `<div class="mt-cn">${av}<b>${name}</b></div><p></p>`;
    const line = cap.querySelector('p');
    const words = text.split(' ');
    for (let i = 0; i < words.length; i++) {
      line.textContent = words.slice(0, i + 1).join(' ');
      await p.wait(who === 'AT' ? 150 : 120);
    }
    await p.wait(ms);
  };
  await p.wait(1400);
  await speak('DO', 'Dana Ortiz', "Atlas, how does the checkout error rate look since this morning's deploy?", 900);
  await p.wait(1500);
  await speak('AT', 'Atlas', "Since the 9:20 deploy it's 0.4 percent, down from 2.1 before it. I've put the dashboard link in the chat.", 300);
  call.querySelector('.mt-msgs').append(el(`<div class="mt-msg"><div><b>Atlas</b><small>9:59 AM</small></div><p><a>https://grafana.example.com/d/checkout-errors</a></p></div>`));
  await p.wait(1600);
  await speak('RM', 'Ravi Menon', "Great. I'm rolling the retry fix out to the EU region now. Can you check its error rate in an hour?", 600);
  await speak('AT', 'Atlas', "Yes. I've scheduled that check for 11:00, and the result will come to the chat.", 1600);
  call.querySelectorAll('.mt-tile').forEach((t) => t.removeAttribute('data-speaking'));
  cap.innerHTML = '';
  call.querySelector('[data-who="AT"]').remove();
  call.querySelector('.mt-ppl .mt-av-logo').remove();
  call.querySelector('.mt-ppl b').textContent = '3';
  call.querySelector('.mt-snack').setAttribute('data-on', '');
  await p.wait(2200);
  // Back to the Prism tab; the call stays open in the other one.
  p.onTabs?.(TABS, 0);
  call.remove();
  await p.wait(1200);
  ui.agentMessage(`<p><strong>EU checkout errors, an hour after the retry fix</strong></p><ul>
    <li>The EU error rate is 0.3%, down from 1.9% before the rollout.</li>
    <li>No payment retry has failed since 10:04.</li></ul>
    <p>The other regions have stayed at 0.4% since the 09:20 deploy.</p>`, '11:00 AM');
  await p.wait(5500);
}

// ---------------------------------------------------------------- Computer
export async function computer(host, p) {
  const ui = new WebUI(host, p);
  ui.chat({ crumbs: ['New chat'], recents: RECENTS });
  ui.parkPointer();
  await p.wait(600);
  await send(ui, p, 'Download the November invoice from the billing portal and attach it here.', '11:02 AM');
  ui.addRecent('November invoice');
  ui.crumbs(['Atlas', 'Chat', 'November invoice'], PHONE());
  await p.wait(1800);
  ui.agentMessage(`<p>I'm signing in to the billing portal in my browser now. You can watch on the Computer page.</p>`, '11:02 AM', [['Computer Browse', 'https://billing.example.com', 'run']]);
  await p.wait(1200);
  await ui.point(ui.root.querySelector('[data-nav="computer"]'));
  const page = ui.page('computer', 'Computer', `
    <ul class="pw-clist"><li class="pw-citem"><span class="tile">${icon('monitor', 16)}</span><span><b>This runtime</b><small><span><i></i>Connected</span><span>The runtime’s own desktop</span></small></span><span class="use">${icon('message-square', 14)} In use</span></li></ul>
    <section class="pw-screencard"><div class="pw-screen"><span class="pw-fs">${icon('maximize', 16)}</span></div>
      <div class="pw-ctrl"><div class="pw-ctrl-row"><div class="pw-ctrl-l"><span class="pw-status"><i></i><span class="lbl">Prism is working</span></span>
        <span class="pw-link">${icon('message-square', 14)} Chat</span><span class="pw-ghost sm stop">${icon('square', 12)} Stop</span></div>
        <div class="pw-ctrl-l" style="gap:8px"><span class="pw-ghost">${icon('volume-2')} Sound on</span><span class="pw-outline">${icon('mic')} Talk</span></div></div>
        <p class="pw-ctrl-hint">Click the screen to take control. <kbd>Esc</kbd> hands it back to Prism.</p></div></section>`);
  ui.hidePointer();
  const screen = page.querySelector('.pw-screen');
  const d = desktop(screen, p);
  await p.wait(1200);
  // computer_browse opens the portal in the browser's one tab.
  d.open('login');
  await p.wait(1000);
  await d.moveTo('.dk-email');
  await d.click();
  await d.typeInto('.dk-email', 'atlas@example.com');
  await d.moveTo('.dk-pass');
  await d.click();
  await d.typeInto('.dk-pass', '••••••••••••');
  await d.moveTo('.dk-btn');
  await d.click();
  d.open('dash');
  await p.wait(1300);
  await d.moveTo('[data-view="dash"] .inv');
  await d.click();
  d.open('invoices');
  await p.wait(1400);
  await d.moveTo('[data-view="invoices"] .dl');
  await d.click();
  d.download();
  await p.wait(2000);
  page.querySelector('.use').remove();
  page.querySelector('.lbl').textContent = 'Ready';
  page.querySelector('.stop').style.visibility = 'hidden';
  await p.wait(900);
  // The person takes over by clicking the screen, then hands it back.
  await ui.point(screen, { dx: 0.62, dy: 0.55 });
  page.querySelector('.lbl').textContent = 'You have control';
  page.querySelector('.pw-ctrl-hint').textContent = 'You have the mouse and keyboard. Press Esc to hand control back.';
  screen.setAttribute('data-control', '');
  await p.wait(2600);
  ui.hidePointer();
  screen.removeAttribute('data-control');
  page.querySelector('.lbl').textContent = 'Ready';
  page.querySelector('.pw-ctrl-hint').innerHTML = 'Click the screen to take control. <kbd>Esc</kbd> hands it back to Prism.';
  await p.wait(1200);
  await ui.point(ui.root.querySelector('[data-nav="chat"]'));
  ui.hidePointer();
  ui.chat({ crumbs: ['November invoice'], recents: ['November invoice', ...RECENTS], active: 'November invoice' });
  ui.col.append(el(`<div class="pw-m pw-m-user"><div class="pw-mu"><div class="pw-ub"><p>Download the November invoice from the billing portal and attach it here.</p></div><span class="pw-time">11:02 AM</span></div></div>`));
  ui.agentMessage(`<p>I'm signing in to the billing portal in my browser now. You can watch on the Computer page.</p>`, '11:02 AM', [['Computer Browse', 'https://billing.example.com']]);
  ui.status = 'working';
  await p.wait(900);
  ui.typing();
  await p.wait(1500);
  ui.agentMessage(`<p>Here is the November invoice, <strong>INV-2026-11</strong>, for €1,240.00. It is marked paid on 3 December.</p>
    <p><a>invoice-2026-11.pdf</a> (182 KB)</p>`, '11:04 AM', [['Computer Click', 'Download · INV-2026-11'], ['Share File', 'invoice-2026-11.pdf']]);
  ui.status = 'idle';
  await p.wait(5000);
}

// The agent's desktop (docker/: XFCE, Plank, Chromium), drawn the size the screen shows it.
const PAGES = {
  start: ['Start page', 'about:blank'],
  login: ['Sign in · Northwind Billing', 'billing.example.com/login'],
  dash: ['Overview · Northwind Billing', 'billing.example.com/overview'],
  invoices: ['Invoices · Northwind Billing', 'billing.example.com/invoices'],
};
const NAV = (on) => `<nav><div class="dk-brand">Northwind</div>${['Overview', 'Invoices', 'Payment methods', 'Settings']
  .map((n) => `<span class="${n === on ? 'on' : ''}${n === 'Invoices' ? ' inv' : ''}">${n}</span>`).join('')}</nav>`;

export function desktop(screen, pl) {
  const root = el(`<div class="dk">
    <div class="dk-panel"><span><i class="dk-xfce"></i>Applications</span><span class="dk-grip">⋮</span><span class="dk-task"><i class="dk-chr"></i><span class="tt"></span></span>
      <span class="dk-fill"></span><span class="dk-pager"><i class="on"></i></span><span>${icon('volume-2', 14)}</span>
      <span class="dk-clock">2026-12-09<br>11:03</span><span>node</span></div>
    <div class="dk-win">
      <div class="dk-title"><span>•</span><b class="tt"></b><span class="wc">${icon('chevron-up', 14)}${icon('minus', 14)}${icon('square', 12)}${icon('x', 14)}</span></div>
      <div class="dk-tabs"><span class="tl">${icon('chevron-down', 14)}</span><span class="dk-tab"><i class="fav">${icon('globe', 14)}</i><span class="t"></span>${icon('x', 14)}</span><span class="plus">${icon('plus', 16)}</span></div>
      <div class="dk-bar">${icon('arrow-left', 18)}${icon('arrow-right', 18)}${icon('rotate-cw', 16)}
        <span class="dk-url">${icon('info', 15)}<span class="u"></span>${icon('star', 15)}</span>
        <span class="dk-signin">${icon('circle-user', 16)} Sign in to Chromium?</span>${icon('ellipsis-vertical', 18)}</div>
      <div class="dk-page">
        <div class="dk-view dk-start" data-view="start"><img alt="" src="${LOGO}"><p>This is my desktop. You can watch me work here, and take over at any time.</p></div>
        <div class="dk-view" data-view="login" hidden><div class="dk-brand">Northwind</div>
          <div class="dk-card"><h4>Sign in to Billing</h4><label>Email</label><div class="dk-in dk-email"></div><label>Password</label><div class="dk-in dk-pass"></div><div class="dk-btn">Sign in</div></div></div>
        <div class="dk-view" data-view="dash" hidden><div class="dk-app">${NAV('Overview')}
          <main><h4>Overview</h4><div class="dk-kpis"><div><small>Balance</small><b>€0.00</b></div><div><small>Last payment</small><b>€1,240.00</b></div><div><small>Next invoice</small><b>1 Jan</b></div></div></main></div></div>
        <div class="dk-view" data-view="invoices" hidden><div class="dk-app">${NAV('Invoices')}
          <main><h4>Invoices</h4><table><tr><th>Period</th><th>Invoice</th><th>Amount</th><th>Status</th><th></th></tr>
          ${[['November 2026', 'INV-2026-11', '€1,240.00'], ['October 2026', 'INV-2026-10', '€1,180.00'], ['September 2026', 'INV-2026-09', '€1,180.00'], ['August 2026', 'INV-2026-08', '€960.00']]
            .map(([a, b, c]) => `<tr><td>${a}</td><td>${b}</td><td>${c}</td><td><span class="paid">Paid</span></td><td><span class="dl">Download</span></td></tr>`).join('')}</table></main></div></div>
      </div>
      <div class="dk-download"><b>Recent download history</b><div>${icon('file-text', 20)}<span>invoice-2026-11.pdf<small>182 KB • Done</small></span></div></div>
    </div>
    <div class="dk-dock"><span><i class="dk-chr"></i></span><span><i class="dk-files"></i></span><span><i class="dk-term">&gt;_</i></span><span class="run"><i class="dk-chr"></i></span></div>
    <span class="dk-cursor"><svg width="22" height="22" viewBox="0 0 24 24"><path d="M5 2.5v17.2l4.3-4.1 2.8 6.4 2.7-1.2-2.8-6.3h6.1z" fill="#fff" stroke="#000" stroke-width="1.4" stroke-linejoin="round"/></svg></span>
  </div>`);
  screen.append(root);
  const scale = () => screen.clientWidth / 1920;
  root.style.transform = `scale(${scale()})`;
  const cursor = root.querySelector('.dk-cursor');
  cursor.style.transform = 'translate(1040px, 640px)';
  const api = {
    // Moves the pointer to the middle of the element `sel` names.
    async moveTo(sel) {
      const r = root.getBoundingClientRect();
      const b = root.querySelector(sel).getBoundingClientRect();
      const k = r.width / 1920;
      cursor.style.transform = `translate(${(b.left - r.left + b.width / 2) / k}px, ${(b.top - r.top + b.height / 2) / k}px)`;
      await pl.wait(pl.instant ? 0 : 800);
    },
    async click() {
      cursor.removeAttribute('data-click');
      void cursor.offsetWidth;
      cursor.setAttribute('data-click', '');
      await pl.wait(250);
    },
    async typeInto(sel, text) {
      const f = root.querySelector(sel);
      f.setAttribute('data-focus', '');
      for (let i = 0; i < text.length; i++) {
        f.textContent = text.slice(0, i + 1);
        await pl.wait(45);
      }
      f.removeAttribute('data-focus');
      await pl.wait(200);
    },
    open(view) {
      const [title, url] = PAGES[view];
      root.querySelectorAll('.dk-view').forEach((v) => { v.hidden = v.dataset.view !== view; });
      root.querySelectorAll('.tt').forEach((t) => { t.textContent = `${title} - Chromium`; });
      root.querySelector('.dk-tab .t').textContent = title;
      root.querySelector('.dk-tab .fav').classList.toggle('nw', view !== 'start');
      root.querySelector('.dk-url .u').textContent = url;
    },
    download() { root.querySelector('.dk-download').setAttribute('data-on', ''); },
  };
  api.open('start');
  return api;
}

// ---------------------------------------------------------------- Scheduled tasks
export async function schedule(host, p) {
  const ui = new WebUI(host, p);
  ui.chat({ crumbs: ['New chat'], recents: RECENTS });
  ui.parkPointer();
  await p.wait(600);
  await send(ui, p, 'Every weekday at 9, list the payments-api pull requests open longer than two days and post a summary in #eng-payments.', '04:12 PM');
  ui.addRecent('Stale PR summary');
  ui.crumbs(['Atlas', 'Chat', 'Stale PR summary'], PHONE());
  await p.wait(2600);
  ui.agentMessage(`<p>Scheduled. <strong>Stale PR summary</strong> runs on weekdays at 09:00 and posts to <code>#eng-payments</code> in Slack. The first run is tomorrow morning, and I'll skip the post on days with nothing to report.</p>`, '04:12 PM', [['Schedule Task', 'Stale PR summary · 0 9 * * 1-5']]);
  ui.status = 'idle';
  await p.wait(2200);
  await ui.point(ui.root.querySelector('[data-nav="cron"]'));
  ui.hidePointer();
  const page = ui.page('cron', 'Scheduled Tasks', `
    <div class="pw-ptitle"><div><h2>Scheduled Tasks</h2><p>Agent runs on a schedule, or when a check finds something new. Each run can report back to you.</p></div>
      <span class="pw-primary-btn">${icon('plus')} New task</span></div>
    <div class="pw-card"><ul class="pw-tasks"></ul></div>`);
  const list = page.querySelector('.pw-tasks');
  const tasks = [
    { name: 'Stale PR summary', instruction: 'List the payments-api pull requests open longer than two days and post a summary in #eng-payments.', meta: `<span class="fg">Weekdays at 09:00</span><code>0 9 * * 1-5</code><span>Next run in 17h</span><span>Not run yet</span><span>Delivers to #eng-payments</span>` },
    { name: 'Checkout pods', event: true, instruction: 'When a checkout pod restarts, read its logs and tell me why.', meta: `<span><span class="fg">Event-triggered task:</span> <code>kubectl get pods -n checkout</code></span><span>Delivers to chat</span>` },
    { name: 'Nightly backup check', instruction: 'Confirm last night’s database backup finished and restore the newest one to the scratch instance.', meta: `<span class="fg">Every day at 02:00</span><code>0 2 * * *</code><span>Next run in 10h</span><span>Last run 14h ago</span><span>Delivers to chat</span>` },
    { name: 'Weekly on-call summary', instruction: 'Summarise last week’s pages and open incidents for the Monday handover.', meta: `<span class="fg">Mondays at 08:00</span><code>0 8 * * 1</code><span>Next run in 4d</span><span>Last run 3d ago</span><span>Delivers to #oncall</span>` },
  ];
  list.innerHTML = tasks.map((t, i) => taskHtml(t, i === 0)).join('');
  await p.wait(6500);
}

// ---------------------------------------------------------------- Coding agents
export async function coding(host, p) {
  const t = new TUI(host, p, { cwd: '~/payments-api' });
  await p.wait(500);
  const ask = 'Have Claude Code add rate limiting to POST /login, 5 attempts per minute per IP, and open a PR. Tell me when it is up.';
  await t.type(ask);
  t.prompt(ask);
  let w = t.working();
  await p.wait(700);
  w.tool = 'coding_agent';
  await p.wait(1500);
  w.stop();
  await t.say('Claude Code is working on it in its own worktree. I will tell you when the PR is up.');
  t.tool('Delegated', 'Add rate limiting to POST /login: 5 attempts per minute per IP, 429 with Retry-After …', 'running · claude-code');
  t.turnEnd('Worked 3s · 1 tool call · Opus 5.5');
  await p.wait(1600);
  const q = "Meanwhile, what is the p95 latency on /login?";
  await t.type(q);
  t.prompt(q);
  w = t.working();
  await p.wait(600);
  w.tool = 'shell_exec';
  await p.wait(1700);
  w.stop();
  await t.say('p95 on `/login` is **182 ms** over the last hour, with no errors.');
  t.tool('Ran', "curl -s localhost:9090/api/v1/query --data-urlencode 'query=histogram_quantile(0.95, …)'", 'exit 0 · 1 line');
  t.turnEnd('Worked 5s · 1 tool call · Opus 5.5');
  t.setMeter(4);
  await p.wait(2600);
  t.blank();
  t.line('<span class="accent"> ◆ </span>Atlas<span class="faint"> · </span><span class="dim">coding task finished</span>');
  await p.wait(300);
  w = t.working();
  w.tool = 'shell_exec';
  await p.wait(1600);
  w.stop();
  await t.say('Claude Code finished, and **PR #214** is up. It adds a sliding-window limiter to `POST /login` (5 per minute per IP, 429 with `Retry-After`) and six tests. CI is green.', { first: false });
  t.tool('Ran', 'gh pr view 214 --json url,statusCheckRollup', 'exit 0 · 4 lines');
  t.turnEnd('Worked 4s · 1 tool call · Opus 5.5');
  await p.wait(5500);
}

export { toolRow };
