// The features section as an isometric diagram: the runtime in the middle of a 3×3 floor, each
// feature a raised block around it. Hovering, focusing or tapping a block lifts it, sends packets
// along its wire and shows its card beside the diagram. While nobody points at it, the diagram
// steps through the blocks by itself.
import { icon } from './icons.js';

const G = 180; // floor cell
const VIEW_W = 820;
const STEP_MS = 4200;
const HOLD_MS = 9000; // pause after a tap before stepping on again
// A block's outline on screen at the resting tilt (--rx 56deg, --rz 45deg): a diamond A wide and B
// tall on each side of its centre, with its sides S deep below it. W and T are --w and --t in
// site.css.
const W = 104;
const T = 14;
const A = (W / 2) * Math.SQRT2;
const B = A * Math.cos((56 * Math.PI) / 180);
const S = T * Math.sin((56 * Math.PI) / 180);
const E = Math.hypot(A, B);

export function arch(root) {
  const feats = [...root.querySelectorAll('.feat')];
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const mid = (G * 3) / 2;
  const nodes = feats.map((f) => {
    const [c, r] = f.dataset.at.split(',').map(Number);
    const k = f.id.slice(2);
    f.setAttribute('role', 'tabpanel');
    f.setAttribute('aria-labelledby', `t-${k}`);
    return { f, k, x: G / 2 + c * G, y: G / 2 + r * G, c: f.style.getPropertyValue('--c').trim(), l: labelAt(c - 1, r - 1) };
  });
  // The reveal brings the blocks out in turn around the runtime.
  [...nodes].sort((a, b) => Math.atan2(a.y - mid, a.x - mid) - Math.atan2(b.y - mid, b.x - mid)).forEach((n, i) => { n.i = i; });

  const stage = document.createElement('div');
  stage.className = 'arch-stage';
  stage.innerHTML = `<div class="arch-view"><div class="arch-plane" role="tablist" aria-label="Features" style="--mid: ${mid}px">
    <div class="arch-floor" aria-hidden="true"></div>
    <svg class="arch-links" viewBox="0 0 ${G * 3} ${G * 3}" aria-hidden="true">${nodes.map((n) =>
      `<path class="wire" d="M${mid} ${mid}L${n.x} ${n.y}"/><path class="pkt" pathLength="100" d="M${n.x} ${n.y}L${mid} ${mid}" style="--c: ${n.c}"/>`).join('')}</svg>
    <div class="arch-ring" aria-hidden="true"></div>
    <div class="arch-n arch-core" aria-hidden="true" style="--x: ${mid}px; --y: ${mid}px"><span class="arch-sh"></span><span class="arch-slab"><img src="assets/prism-logo.svg" alt="" width="66" height="59"></span></div>
    ${nodes.map((n) => `<button class="arch-n" type="button" role="tab" id="t-${n.k}" aria-controls="${n.f.id}" aria-selected="false" style="--x: ${n.x}px; --y: ${n.y}px; --i: ${n.i}; --c: ${n.c}; ${n.l}"><span class="arch-sh"></span><span class="arch-slab">${icon(n.f.dataset.icon, 38)}</span><span class="arch-l">${n.f.dataset.label}</span></button>`).join('')}
  </div></div>`;
  root.prepend(stage);
  root.dataset.live = '';
  const view = stage.firstElementChild;
  const tabs = [...stage.querySelectorAll('[role="tab"]')];
  const pkts = [...stage.querySelectorAll('.pkt')];

  let on = -1;
  function select(i) {
    if (i === on) return;
    on = i;
    tabs.forEach((t, j) => t.setAttribute('aria-selected', String(j === i)));
    pkts.forEach((p, j) => p.toggleAttribute('data-on', j === i));
    feats.forEach((f, j) => f.toggleAttribute('data-on', j === i));
  }
  select(0);

  // Stepping: only while the diagram is on screen and nobody is pointing at it.
  let visible = false;
  let held = false;
  let until = 0;
  let timer = 0;
  function schedule() {
    clearTimeout(timer);
    if (reduce || !visible || held) return;
    timer = setTimeout(() => {
      if (Date.now() < until) return schedule();
      select((on + 1) % tabs.length);
      schedule();
    }, STEP_MS);
  }
  if (!reduce) root.setAttribute('data-hidden', '');
  new IntersectionObserver(([e]) => {
    visible = e.isIntersecting;
    if (visible && root.hasAttribute('data-hidden')) {
      root.removeAttribute('data-hidden');
      root.setAttribute('data-revealing', '');
      setTimeout(() => root.removeAttribute('data-revealing'), 2600);
    }
    schedule();
  }, { threshold: 0.3 }).observe(stage);

  tabs.forEach((t, i) => {
    t.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse') select(i); });
    t.addEventListener('focus', () => select(i));
    t.addEventListener('click', () => { select(i); until = Date.now() + HOLD_MS; schedule(); });
  });
  const hold = (h) => { held = h; schedule(); };
  stage.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse') hold(true); });
  stage.addEventListener('pointerleave', () => hold(false));
  root.addEventListener('focusin', () => hold(true));
  root.addEventListener('focusout', () => hold(false));

  // A click pushes the block down.
  if (!reduce) {
    stage.querySelectorAll('.arch-n').forEach((n) => {
      n.addEventListener('click', () => {
        n.removeAttribute('data-press');
        void n.offsetWidth; // restarts the animation on a click during one
        n.setAttribute('data-press', '');
      });
      n.addEventListener('animationend', () => n.removeAttribute('data-press'));
    });
  }

  // A slight turn of the floor towards the pointer.
  if (!reduce) {
    stage.addEventListener('pointermove', (e) => {
      if (e.pointerType !== 'mouse') return;
      const r = stage.getBoundingClientRect();
      const dx = (e.clientX - r.left) / r.width - 0.5;
      const dy = (e.clientY - r.top) / r.height - 0.5;
      view.style.setProperty('--rz', `${45 + dx * 10}deg`);
      view.style.setProperty('--rx', `${56 - dy * 8}deg`);
    });
    stage.addEventListener('pointerleave', () => {
      view.style.removeProperty('--rz');
      view.style.removeProperty('--rx');
    });
  }

  new ResizeObserver(() => {
    const s = stage.clientWidth / VIEW_W;
    view.style.setProperty('--s', s);
    root.toggleAttribute('data-narrow', s < 0.7);
  }).observe(stage);
}

// The label sits on the side of the block that faces away from the runtime, except that a block at
// the far left or right keeps it on its lower outer edge, inside the diagram's width. It is pinned by its nearest
// corner or edge to a point on the block's outline, and moved off it along the outline's normal by
// --gap, so the gap is the same for every label whatever its width. dc and dr are the block's
// column and row relative to the runtime.
function labelAt(dc, dr) {
  const x = Math.sign(dc - dr);
  const y = Math.sign(dc + dr) || 1;
  const onEdge = x !== 0;
  const k = onEdge ? 0.5 : 1;
  const px = x * A * k;
  const py = y * B * k + (y > 0 ? S : 0);
  const [gx, gy] = onEdge ? [(x * B) / E, (y * A) / E] : [0, y];
  const ax = (1 - x) / 2;
  const ay = (1 - y) / 2;
  return `--px: ${px.toFixed(1)}px; --py: ${py.toFixed(1)}px; --gx: ${gx.toFixed(3)}; --gy: ${gy.toFixed(3)}; --ax: ${ax}; --ay: ${ay}`;
}
