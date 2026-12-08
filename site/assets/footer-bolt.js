// A bolt of lightning across the window behind the footer logo. Its shape is fixed by a seed and
// passes through the logo's centre; the prism colours flow along it. Fine noise scatters the pixels
// of its glow into grain.
const H = 180; // height of the band the bolt is drawn in
const SEED = 11;
const COLOURS = ['#e04150', '#ffa545', '#e98f46', '#e03256', '#b62c7f', '#5c6cc3', '#e04150'];
const FLOW_S = 9; // seconds for the colours to move one gradient length

function random(seed) {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// The jagged line from a to b: each midpoint moves sideways by up to half of spread, and each half
// is split again with a little more than half the spread, which keeps the finest kinks sharp.
function jag(rand, a, b, spread, depth) {
  if (!depth) return [a, b];
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const len = Math.hypot(dx, dy) || 1;
  const off = (rand() - 0.5) * spread;
  const m = [(a[0] + b[0]) / 2 - (dy / len) * off, (a[1] + b[1]) / 2 + (dx / len) * off];
  const next = spread * 0.62;
  return [...jag(rand, a, m, next, depth - 1), ...jag(rand, m, b, next, depth - 1).slice(1)];
}

const d = (pts) => `M${pts.map(([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`).join('L')}`;

export function footerBolt(host) {
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.classList.add('foot-bolt');
  svg.setAttribute('aria-hidden', 'true');
  host.prepend(svg);
  let width = 0;

  function draw() {
    const w = innerWidth;
    if (w === width) return;
    width = w;
    const rand = random(SEED);
    const mid = H / 2;
    const depth = Math.max(4, Math.round(Math.log2(w / 2 / 22)));
    const main = [
      ...jag(rand, [0, mid + 10], [w / 2, mid], 70, depth),
      ...jag(rand, [w / 2, mid], [w, mid - 8], 70, depth).slice(1),
    ];
    // Forks leave the main bolt away from the logo and run outwards at an angle.
    const forks = [];
    for (let i = 0; i < 7; i++) {
      const at = main[Math.floor(rand() * main.length)];
      if (Math.abs(at[0] - w / 2) < 170) continue;
      const out = Math.sign(at[0] - w / 2);
      const angle = (0.35 + rand() * 0.45) * (rand() < 0.5 ? -1 : 1);
      const len = 70 + rand() * 120;
      const end = [at[0] + out * Math.cos(angle) * len, at[1] + Math.sin(angle) * len * 0.6];
      forks.push(jag(rand, at, end, len * 0.45, 3));
    }
    const all = d(main) + forks.map(d).join('');
    svg.setAttribute('viewBox', `0 0 ${w} ${H}`);
    svg.innerHTML = `<defs>
      <linearGradient id="bolt-c" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="${w / 2}" y2="0" spreadMethod="repeat">
        ${COLOURS.map((c, i) => `<stop offset="${i / (COLOURS.length - 1)}" stop-color="${c}"/>`).join('')}
        ${reduce ? '' : `<animateTransform attributeName="gradientTransform" type="translate" from="0 0" to="${w / 2} 0" dur="${FLOW_S}s" repeatCount="indefinite"/>`}
      </linearGradient>
      <filter id="bolt-glow" x="-5%" y="-80%" width="110%" height="260%">
        <feGaussianBlur stdDeviation="9" result="soft"/>
        <feTurbulence type="fractalNoise" baseFrequency="0.9" numOctaves="1" seed="4" result="noise"/>
        <feDisplacementMap in="soft" in2="noise" scale="16" xChannelSelector="R" yChannelSelector="G"/>
      </filter>
    </defs>
    <g fill="none" stroke="url(#bolt-c)" stroke-linejoin="round" stroke-linecap="round">
      <path d="${all}" stroke-width="16" opacity=".6" filter="url(#bolt-glow)"/>
      <path d="${d(main)}" stroke-width="2"/>
      <path d="${forks.map(d).join('')}" stroke-width="1.2" opacity=".75"/>
    </g>`;
  }

  draw();
  addEventListener('resize', draw);
}
