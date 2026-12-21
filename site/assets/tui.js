// The prism terminal UI replica: a fixed grid of cells that a scene writes lines into.
import { LOGO, esc } from './webui.js';

const FRAMES = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
// The logo's gradient, as cli/src/term/theme.rs SPECTRUM and SPECTRUM_OFFSETS place it.
const SPECTRUM = [[0xe0, 0x41, 0x50], [0xff, 0xa5, 0x45], [0xe9, 0x8f, 0x46], [0xe0, 0x32, 0x56], [0xb6, 0x2c, 0x7f], [0x5c, 0x6c, 0xc3]];
const OFFSETS = [0, 0.225962, 0.456731, 0.658969, 0.816946, 1];
function spectrumAt(t) {
  for (let i = 1; i < SPECTRUM.length; i++) {
    if (t > OFFSETS[i]) continue;
    const f = (t - OFFSETS[i - 1]) / (OFFSETS[i] - OFFSETS[i - 1]);
    return SPECTRUM[i].map((c, k) => Math.round(SPECTRUM[i - 1][k] + (c - SPECTRUM[i - 1][k]) * f));
  }
  return SPECTRUM[SPECTRUM.length - 1];
}
// The slash commands in popup order: name, description, arguments, group
// (cli/src/commands/mod.rs COMMANDS).
const COMMANDS = [["/copy", "Copy the last message to the clipboard", "", "Conversation"], ["/compact", "Summarize older history to free up context", "", "Conversation"], ["/clear", "Start a new conversation with empty context", "", "Conversation"], ["/context", "Show what fills the context", "", "Conversation"], ["/tasks", "Manage tasks (list, create, delete)", "", "Automation"], ["/heartbeat", "Control the heartbeat", "status | start | stop | trigger | every Nm|Nh", "Automation"], ["/goal", "Set or manage a background goal", "<objective> | status | stop | pause | resume | list", "Automation"], ["/webhooks", "Manage webhook subscriptions (list, pause, edit)", "", "Automation"], ["/model", "Set the agent model", "<id> | reset", "Agent"], ["/model-mode", "Show or switch Auto and Fixed model selection", "auto | fixed", "Agent"], ["/heartbeat-model", "Set the heartbeat model", "<id> | reset", "Agent"], ["/task-model", "Set the task model", "<id> | reset", "Agent"], ["/agent-guide", "Edit the agent guide in $EDITOR", "", "Agent"], ["/rename", "Rename the agent (up to 64 characters: letters, digits, spaces and - ' . &)", "<name>", "Agent"], ["/usage", "Show how much of each coding agent's subscription is used", "", "Agent"], ["/config", "View agent identity and config files", "", "Agent"], ["/skills", "List available skills, or run one", "list | run <name>", "Agent"], ["/plugins", "List installed plugins and what each contributes", "", "Agent"], ["/extensions", "Manage extensions (install, enable, disable, uninstall)", "", "Agent"], ["/attach", "Attach a file to your next message", "<path>", "Files"], ["/detach", "Remove all staged attachments", "", "Files"], ["/save", "Save the agent’s shared file(s) to disk", "[dir | file]", "Files"], ["/diff", "Show or hide the uncommitted changes beside the chat", "", "Files"], ["/theme", "Choose the colour theme, with a live preview", "", "App"], ["/update", "Check for a newer Prism release and install it", "", "App"], ["/feedback", "Send feedback to the Prism team or report a bug", "", "App"], ["/help", "List all commands", "", "App"], ["/exit", "Shut down the TUI", "", "App"]];
// The /context report's category colours on a dark background (cli/src/ui/context_report.rs).
const CATEGORY_COLORS = ['#338ced', '#e76624', '#00a888', '#d28e05', '#e24d8b', '#0aac23', '#9887ef'];
// The selected popup row: the background mixed 12% toward white (cli/src/term/theme.rs).
const SELECTED_BG = '#313036';

// `text` cut to `width` cells with an ellipsis (cli/src/ui/tool_call.rs `fit`).
const fit = (text, width) => (text.length <= width ? text : width <= 0 ? '' : `${text.slice(0, width - 1)}…`);

// `950`, `2.9k`, `196.4k`, `1M` (cli/src/ui/context_report.rs `tokens`).
function tokenCount(n) {
  const short = (v, unit) => `${v.toFixed(1).replace(/\.0$/, '')}${unit}`;
  if (n < 1000) return String(n);
  if (n < 1e6) return short(n / 1000, 'k');
  return short(n / 1e6, 'M');
}

// `0.7%` under one percent, whole percents above.
function percent(part, whole) {
  const p = (100 * part) / Math.max(whole, 1);
  if (p > 0 && p < 0.05) return '<0.1%';
  if (p > 0 && p < 1) return `${p.toFixed(1)}%`;
  return `${Math.round(p)}%`;
}

const span = (text, cls) => (cls ? `<span class="${cls}">${esc(text)}</span>` : esc(text));

// Splits "plain `code` **bold**" into styled words for wrapping.
function tokens(text) {
  const out = [];
  const re = /(`[^`]+`|\*\*[^*]+\*\*)/g;
  let last = 0;
  for (const m of text.matchAll(re)) {
    if (m.index > last) out.push([text.slice(last, m.index), '']);
    const t = m[0];
    out.push(t[0] === '`' ? [t.slice(1, -1), 'code'] : [t.slice(2, -2), 'b']);
    last = m.index + t.length;
  }
  if (last < text.length) out.push([text.slice(last), '']);
  const words = [];
  for (const [s, cls] of out) for (const w of s.split(/(\s+)/)) if (w) words.push([w, cls]);
  return words;
}

// Wraps words to `width` cells; returns lines of [text, cls] segments.
function wrap(text, width) {
  const lines = [[]];
  let used = 0;
  for (const [w, cls] of tokens(text)) {
    const space = /^\s+$/.test(w);
    if (!space && used + w.length > width && used > 0) {
      lines.push([]);
      used = 0;
    }
    if (space && used === 0) continue;
    lines[lines.length - 1].push([space ? ' ' : w, cls]);
    used += space ? 1 : w.length;
  }
  return lines;
}

export class TUI {
  constructor(host, player, { cwd = '~/payments-api', model = 'Opus 5.5', cols = 128, rows = 34, meter = 2 } = {}) {
    this.p = player;
    this.cols = cols;
    this.model = model;
    const root = document.createElement('div');
    root.className = 'pt';
    root.style.setProperty('--cols', cols);
    root.style.setProperty('--rows', rows);
    root.innerHTML = `<div class="pt-body"><div class="pt-scroll">
        <div class="pt-header"><img alt="" src="${LOGO}"><div><b>Atlas</b><span class="dim">${esc(cwd)}</span></div></div>
        <div class="pt-lines"></div></div></div>
      <div class="pt-live"></div><div class="pt-rule pt-rule-top"></div>
      <div class="pt-input"><span class="accent b"> › </span><span class="txt"></span><span class="pt-cur"></span></div>
      <div class="pt-rule"></div>
      <div class="pt-popup"></div>
      <div class="pt-status"><span><span class="b">ctrl+o</span><span class="dim"> details</span></span><span class="meter"></span></div>`;
    host.replaceChildren(root);
    this.root = root;
    this.lines = root.querySelector('.pt-lines');
    this.scrollEl = root.querySelector('.pt-scroll');
    this.body = root.querySelector('.pt-body');
    this.live = root.querySelector('.pt-live');
    this.ruleTop = root.querySelector('.pt-rule-top');
    this.txt = root.querySelector('.pt-input .txt');
    this.popup = root.querySelector('.pt-popup');
    // The session opens on a conversation the runtime already measured.
    this.setMeter(meter);
  }

  // The status bar's model and context gauge; a new conversation has no reading yet.
  setMeter(pct) {
    const meter = this.root.querySelector('.meter');
    if (pct === null) {
      meter.innerHTML = span(this.model, 'dim');
      return;
    }
    const filled = Math.round((pct / 100) * 8);
    meter.innerHTML =
      span(this.model, 'dim') + span(' · ', 'faint') + span('▰'.repeat(filled), 'ok') + span('▱'.repeat(8 - filled), 'faint') + span(` ${pct}%`, 'dim');
  }

  line(html, cls = '') {
    const d = document.createElement('div');
    d.className = `pt-l new ${cls}`;
    d.innerHTML = html || ' ';
    this.lines.append(d);
    this.fit();
    return d;
  }

  fit() {
    const over = Math.ceil((this.scrollEl.scrollHeight - this.body.clientHeight) / 20) * 20;
    this.scrollEl.style.transform = over > 0 ? `translateY(${-over}px)` : '';
    if (this.p.instant) this.scrollEl.style.transition = 'none';
  }

  blank() { this.line(''); }

  async type(text, cps = 40) {
    await this.p.wait(250);
    for (let i = 0; i < text.length; i++) {
      this.txt.textContent = text.slice(0, i + 1).slice(-(this.cols - 4));
      await this.p.wait(1000 / cps + (text[i] === ' ' ? 15 : 0));
    }
    await this.p.wait(400);
  }

  // The person's message: the accent bar and a band across the full width.
  prompt(text) {
    this.txt.textContent = '';
    this.blank();
    wrap(text, this.cols - 3).forEach((segs, i) => {
      const lead = span('▌', 'accent') + (i === 0 ? span('› ', 'accent b') : '  ');
      this.line(lead + segs.map(([s, c]) => span(s, c)).join(''), 'pt-band');
    });
    this.blank();
  }

  // The model's thinking, folded to one row above the reply (cli/src/ui/reasoning.rs).
  thinking(steps = 1, { first = true } = {}) {
    const label = steps === 1 ? '✻ Thinking' : `✻ Thinking · ${steps} steps`;
    this.line((first ? span(' ◆ ', 'accent') : '   ') + span(label, 'faint it'));
  }

  // Agent prose, revealed a line at a time.
  async say(text, { first = true, gap = 55 } = {}) {
    const lines = wrap(text, this.cols - 4);
    for (let i = 0; i < lines.length; i++) {
      const lead = i === 0 && first ? span(' ◆ ', 'accent') : '   ';
      this.line(lead + lines[i].map(([s, c]) => span(s, c)).join(''));
      await this.p.wait(gap);
    }
  }

  async code(lines, gap = 40) {
    for (const l of lines) {
      let cls = '';
      if (l.startsWith('+++') || l.startsWith('---')) cls = 'b';
      else if (l.startsWith('@@')) cls = 'info';
      else if (l.startsWith('+')) cls = 'ok';
      else if (l.startsWith('-')) cls = 'err';
      this.line(span('    │ ', 'faint') + span(l, cls));
      await this.p.wait(gap);
    }
  }

  tool(verb, what, result, ok = true) {
    const room = this.cols - verb.length - 9;
    const w = what.length > room ? what.slice(0, room - 1) + '…' : what;
    this.line('   ' + span(ok ? '✓' : '✗', ok ? 'ok' : 'err') + span(` ${verb}`, 'b') + '  ' + span(w, 'dim'));
    if (result) this.line('     ' + span('⎿ ', 'faint') + span(result, 'dim'));
  }

  turnEnd(text) {
    this.blank();
    const parts = text.split(' · ');
    this.line(span(' ◇ ', 'faint') + parts.map((p) => span(p, 'dim')).join(span(' · ', 'faint')));
  }

  // The popup under the composer for a typed `/…` (cli/src/ui/command_popup.rs).
  showPopup(typed) {
    const items = typed.startsWith('/') ? COMMANDS.filter(([name]) => name.startsWith(typed)) : [];
    if (!items.length) {
      this.popup.replaceChildren();
      this.fit();
      return;
    }
    const width = this.cols - 1;
    const nameW = Math.min(24, Math.max(...items.map(([name]) => name.length)));
    const rows = [];
    let group = null;
    items.slice(0, 8).forEach(([name, description, args, g], i) => {
      if (g !== group) {
        rows.push(`<div class="pt-l">  ${span(g.toUpperCase(), 'faint')}</div>`);
        group = g;
      }
      const selected = i === 0;
      const head = name.startsWith(typed) ? name.slice(0, typed.length) : '';
      const tail = name.slice(head.length);
      let used = 3 + name.length + nameW - name.length + 2;
      const room = width - used - 2;
      const shownArgs = !args || room < 40 ? '' : fit(args, room - 24);
      const desc = fit(description, room - (shownArgs.length + 2));
      used += desc.length;
      let html = span(selected ? ' ▸ ' : '   ', 'accent b') + span(head, 'accent b') + span(tail, selected ? 'b' : '') +
        ' '.repeat(nameW - name.length + 2) + span(desc, selected ? '' : 'dim');
      if (shownArgs) {
        const pad = width - used - shownArgs.length - 2;
        html += ' '.repeat(Math.max(0, pad)) + span(shownArgs, 'faint');
      }
      rows.push(`<div class="pt-l"${selected ? ` style="background:${SELECTED_BG};width:${width - 1}ch"` : ''}>${html}</div>`);
    });
    if (items.length > 8) rows.push(`<div class="pt-l">   ${span(`↓ ${items.length - 8} more · type to narrow`, 'faint')}</div>`);
    rows.push('<div class="pt-l"> </div>');
    this.popup.innerHTML = rows.join('');
    this.fit();
  }

  // A slash command typed into the composer with its popup, then Enter.
  async command(text, cps = 14) {
    await this.p.wait(400);
    for (let i = 0; i < text.length; i++) {
      this.txt.textContent = text.slice(0, i + 1);
      this.showPopup(this.txt.textContent);
      await this.p.wait(1000 / cps);
    }
    await this.p.wait(700);
    this.txt.textContent = '';
    this.showPopup('');
  }

  // The /context report: a pie of what is in use, ringed by the window, beside its
  // legend (cli/src/ui/context_report.rs).
  contextReport({ window, categories, compaction, mcpTools, skills }) {
    const used = categories.reduce((n, [, t]) => n + t, 0);
    const slices = categories.map(([label, tokens], i) => [label, tokens, CATEGORY_COLORS[i % CATEGORY_COLORS.length]]);
    slices.push(['Free space', window - used, getComputedStyle(this.root).getPropertyValue('--faint').trim()]);
    const legend = [
      span('Context usage', 'b'),
      esc(`${tokenCount(used)}/${tokenCount(window)} tokens (${percent(used, window)})`),
      '',
      ...slices.map(([label, tokens, color]) => `<span style="color:${color}">● </span>${esc(label)}: ${span(`${tokenCount(tokens)} (${percent(tokens, window)})`, 'dim')}`),
      '',
      span(`Auto-compaction at ${compaction}% of the window`, 'dim'),
      span(`${mcpTools} MCP tools · ${skills} skills`, 'dim'),
    ];
    // Square on screen: as many pixels across as the legend is tall.
    const rows = legend.length;
    const cell = this.root.querySelector('.pt-input').getBoundingClientRect();
    const scale = cell.height / 20 || 1;
    const chW = this.ruleTop.offsetWidth / (this.cols - 1);
    const cols = Math.round((rows * 20) / chW);
    const block = document.createElement('div');
    block.className = 'pt-report new';
    block.style.height = `${rows * 20}px`;
    const canvas = document.createElement('canvas');
    canvas.style.cssText = `left:3ch;width:${cols}ch;height:${rows * 20}px`;
    const px = Math.max(2, devicePixelRatio * scale);
    canvas.width = Math.round(cols * chW * px);
    canvas.height = Math.round(rows * 20 * px);
    const g = canvas.getContext('2d');
    const r = Math.min(canvas.width, canvas.height) / 2 - px;
    const cx = canvas.width / 2;
    const cy = canvas.height / 2;
    const ring = (inner, outer, wedges) => {
      const total = wedges.reduce((n, [, t]) => n + t, 0);
      let at = -Math.PI / 2;
      for (const [, t, color] of wedges) {
        const end = at + (t / total) * Math.PI * 2;
        g.beginPath();
        g.arc(cx, cy, outer * r, at, end);
        g.arc(cx, cy, inner * r, end, at, true);
        g.closePath();
        g.fillStyle = color;
        g.fill();
        at = end;
      }
    };
    ring(0, 0.74, slices.slice(0, -1));
    ring(0.84, 1, slices);
    block.append(canvas);
    const text = document.createElement('div');
    text.style.marginLeft = `${3 + cols + 3}ch`;
    text.innerHTML = legend.map((l) => `<div class="pt-l">${l || ' '}</div>`).join('');
    block.append(text);
    this.lines.append(block);
    this.fit();
  }

  // `/clear`: the screen empties and a new conversation opens under the header.
  clear() {
    this.lines.replaceChildren();
    this.scrollEl.style.transform = '';
    this.setMeter(null);
  }

  // The rule above the composer while the agent works: the logo's spectrum spans it
  // twice and drifts one cell a frame (cli/src/app/view.rs `rule`).
  drawRule(frame) {
    const width = this.cols - 1;
    let html = '';
    for (let i = 0; i < width; i++) {
      let t = ((i + frame) % (2 * width)) / width;
      if (t > 1) t = 2 - t;
      html += `<span style="color:rgb(${spectrumAt(t).join(',')})">─</span>`;
    }
    this.ruleTop.innerHTML = html;
    this.ruleTop.setAttribute('data-working', '');
  }

  // The spinner row while a turn runs (cli/src/ui/spinner.rs). Setting a tool starts
  // the next step, numbered from 1.
  working(start = 0) {
    let frame = 0;
    let tool = null;
    let step = 0;
    let secs = start;
    let ticks = 0;
    const sep = span(' · ', 'faint');
    const draw = () => {
      const word = 'Working';
      const at = Math.floor(frame / 2) % (word.length + 8);
      const shimmer = [...word].map((ch, i) => span(ch, Math.abs(i + 4 - at) <= 1 ? 'shine' : 'b')).join('');
      this.live.innerHTML = ' ' + span(FRAMES[frame % 10], 'accent') + ' ' + shimmer +
        (tool ? sep + span(tool, 'dim') : '') + (step ? sep + span(`step ${step}`, 'dim') : '') + sep + span(`${secs}s`, 'dim');
      this.drawRule(frame);
    };
    draw();
    const id = setInterval(() => {
      if (this.p.paused || !this.p.visible) return;
      frame++;
      if (++ticks % 12 === 0) secs++;
      draw();
    }, 80);
    const stop = () => {
      clearInterval(id);
      this.live.innerHTML = '';
      this.ruleTop.replaceChildren();
      this.ruleTop.removeAttribute('data-working');
    };
    this.p.onStop(stop);
    return { stop, set tool(t) { tool = t; step++; draw(); }, get secs() { return secs; } };
  }
}
