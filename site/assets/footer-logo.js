// The footer's Prism logo: a solid, extruded logo turning on its vertical axis, drawn the way an
// old CRT shows it. Each frame is rendered on a coarse pixel grid, enlarged with hard edges, split
// into red, green and blue phosphor stripes with dark scanlines, and given a glow and a slow
// rolling band.
const LOGO = new URL('./prism-logo.svg', import.meta.url).href;
const CELL = 6; // CSS px per screen pixel
const MASK = ['rgb(255, 80, 80)', 'rgb(80, 255, 110)', 'rgb(90, 110, 255)'];
const TURN_MS = 12000; // one full turn
const SIDE_W = 190; // raster the side walls are traced from
const SIDE_H = 170;
// A click on the logo sends a ripple through it from the clicked pixel. Distances are in screen pixels.
const RIPPLE_MS = 3000;
const SPEED = 30; // per second
const TRAIN = 16; // length of the wave train behind its front
const WAVE = 5.5; // wavelength
const PUSH = 1.2; // outward shift at a crest
const LIFT = 1.6; // upward shift at a crest

const make = (w, h) => {
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
};

export function footerLogo(canvas) {
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const ctx = canvas.getContext('2d');
  const img = new Image();
  let face, rows, low, lc, phos, pc, pattern, cell;
  let raf = 0;
  const ripples = []; // [x, y, start], in screen pixels and rAF time

  img.onload = () => {
    // The logo's face, and for each row of it the runs of solid pixels its side walls are traced
    // from.
    face = make(380, 340);
    face.getContext('2d').drawImage(img, 0, 0, 380, 340);
    const small = make(SIDE_W, SIDE_H);
    const sm = small.getContext('2d');
    sm.drawImage(img, 0, 0, SIDE_W, SIDE_H);
    const px = sm.getImageData(0, 0, SIDE_W, SIDE_H).data;
    rows = [];
    for (let y = 0; y < SIDE_H; y++) {
      const runs = [];
      for (let x = 0; x < SIDE_W; x++) {
        if (px[(y * SIDE_W + x) * 4 + 3] < 128) continue;
        const x0 = x;
        while (x + 1 < SIDE_W && px[(y * SIDE_W + x + 1) * 4 + 3] >= 128) x++;
        runs.push([x0, x + 1]);
      }
      rows.push(runs);
    }
    build();
    // With reduced motion the logo stays still, facing the viewer.
    if (reduce) draw(0);
    else watch();
  };
  img.src = LOGO;

  function build() {
    const dpr = Math.min(2, devicePixelRatio || 1);
    canvas.width = Math.round(canvas.clientWidth * dpr);
    canvas.height = Math.round(canvas.clientHeight * dpr);
    cell = Math.max(2, Math.round(CELL * dpr));
    low = make(Math.ceil(canvas.width / cell), Math.ceil(canvas.height / cell));
    lc = low.getContext('2d', { willReadFrequently: true });
    phos = make(low.width * cell, low.height * cell);
    pc = phos.getContext('2d');
    // One screen pixel of the shadow mask: three stripes with gaps, a dark scanline below.
    const m = make(cell, cell);
    const mc = m.getContext('2d');
    mc.fillStyle = '#0a0a0c';
    mc.fillRect(0, 0, cell, cell);
    const stripe = cell / 3;
    const line = Math.max(1, Math.round(cell * 0.28));
    MASK.forEach((c, i) => {
      mc.fillStyle = c;
      mc.fillRect(Math.round(i * stripe), 0, Math.max(1, Math.round(stripe) - 1), cell - line);
    });
    pattern = pc.createPattern(m, 'repeat');
  }

  // The extruded logo at angle a: every row's side walls as solid spans, then the face nearest the
  // viewer, so the outline stays whole even edge on.
  function render(a) {
    const W = low.width;
    const H = low.height;
    lc.setTransform(1, 0, 0, 1, 0, 0);
    lc.clearRect(0, 0, W, H);
    const lh = H * 0.78;
    const lw = (lh * 19) / 17;
    const depth = Math.max(4, lw * 0.14);
    const cos = Math.cos(a);
    const sin = Math.sin(a);
    const kx = lw / SIDE_W;
    const ky = lh / SIDE_H;
    const dz = (depth / 2) * sin;
    // The walls go down one whole screen pixel row at a time, from the traced row at its centre,
    // so no strip is antialiased and the walls stay opaque.
    const top = H / 2 - lh / 2;
    // The walls are gray, lit by how squarely they face the viewer.
    const gray = Math.round(50 + 70 * Math.abs(sin));
    lc.fillStyle = `rgb(${gray}, ${gray}, ${gray})`;
    for (let y = Math.floor(top); y < top + lh; y++) {
      const r = Math.floor((y + 0.5 - top) / ky);
      if (r < 0 || r >= SIDE_H) continue;
      for (const [x0, x1] of rows[r]) {
        const a0 = (x0 - SIDE_W / 2) * kx * cos;
        const a1 = (x1 - SIDE_W / 2) * kx * cos;
        const lo = Math.round(W / 2 + Math.min(a0, a1) - Math.abs(dz));
        const hi = Math.round(W / 2 + Math.max(a0, a1) + Math.abs(dz));
        lc.fillRect(lo, y, hi - lo, 1);
      }
    }
    if (Math.abs(cos) < 0.02) return;
    lc.setTransform(cos, 0, 0, 1, W / 2 + Math.sign(cos) * dz, H / 2);
    lc.drawImage(face, -lw / 2, -lh / 2, lw, lh);
    lc.setTransform(1, 0, 0, 1, 0, 0);
  }

  // Each pixel inside a ripple's wave train shows the pixel a little behind and below it, so the
  // crests rise and spread like a raised surface, and is lit by the slope it sits on.
  function ripple(t) {
    while (ripples.length && t - ripples[0][2] > RIPPLE_MS) ripples.shift();
    if (!ripples.length) return;
    const W = low.width;
    const H = low.height;
    const src = lc.getImageData(0, 0, W, H).data;
    const out = lc.createImageData(W, H);
    const o = out.data;
    const k = (Math.PI * 2) / WAVE;
    for (let y = 0; y < H; y++) {
      for (let x = 0; x < W; x++) {
        let h = 0;
        let slope = 0;
        let rx = 0;
        let ry = 0;
        for (const [cx, cy, start] of ripples) {
          const age = Math.max(0, t - start);
          const dx = x - cx;
          const dy = y - cy;
          const d = Math.hypot(dx, dy) || 1;
          const p = d - (SPEED * age) / 1000; // 0 at the front, negative behind it
          if (p > 0 || p < -TRAIN) continue;
          const env = Math.sin((Math.PI * -p) / TRAIN) * (1 - age / RIPPLE_MS) ** 2;
          const w = Math.sin(p * k) * env;
          h += w;
          slope += Math.cos(p * k) * env;
          rx += (dx / d) * w;
          ry += (dy / d) * w;
        }
        const i = (y * W + x) * 4;
        const sx = Math.round(x - rx * PUSH);
        const sy = Math.round(y - ry * PUSH + h * LIFT);
        if (sx < 0 || sy < 0 || sx >= W || sy >= H) continue;
        const j = (sy * W + sx) * 4;
        const light = 1 + slope * 0.45;
        o[i] = src[j] * light;
        o[i + 1] = src[j + 1] * light;
        o[i + 2] = src[j + 2] * light;
        o[i + 3] = src[j + 3];
      }
    }
    lc.putImageData(out, 0, 0);
  }

  function draw(t) {
    render(((t % TURN_MS) / TURN_MS) * Math.PI * 2);
    ripple(t);
    const w = canvas.width;
    const h = canvas.height;

    // The phosphor picture: hard-edged pixels through the shadow mask.
    pc.globalCompositeOperation = 'source-over';
    pc.clearRect(0, 0, phos.width, phos.height);
    pc.imageSmoothingEnabled = false;
    pc.drawImage(low, 0, 0, phos.width, phos.height);
    pc.globalCompositeOperation = 'multiply';
    pc.fillStyle = pattern;
    pc.fillRect(0, 0, phos.width, phos.height);
    pc.globalCompositeOperation = 'destination-in';
    pc.drawImage(low, 0, 0, phos.width, phos.height);

    ctx.globalCompositeOperation = 'source-over';
    ctx.clearRect(0, 0, w, h);
    // Glow: the coarse picture enlarged smoothly is already a soft blur of itself.
    ctx.imageSmoothingEnabled = true;
    ctx.globalAlpha = 0.5;
    ctx.drawImage(low, 0, 0, phos.width, phos.height);
    ctx.globalAlpha = 1;
    ctx.drawImage(phos, 0, 0);
    if (reduce) return;

    // A brighter band rolls down the picture, as on a set slightly out of sync.
    const band = h * 0.25;
    const by = ((t * 0.05) % (h + band * 2)) - band;
    const g = ctx.createLinearGradient(0, by, 0, by + band);
    g.addColorStop(0, 'rgba(255, 255, 255, 0)');
    g.addColorStop(0.5, 'rgba(255, 255, 255, .14)');
    g.addColorStop(1, 'rgba(255, 255, 255, 0)');
    ctx.globalCompositeOperation = 'source-atop';
    ctx.fillStyle = g;
    ctx.fillRect(0, by, w, band);
    ctx.globalCompositeOperation = 'source-over';
  }

  function frame(now) {
    draw(now);
    raf = requestAnimationFrame(frame);
  }

  // The screen pixel under the pointer, if the logo lights it or a neighbour.
  function hit(e) {
    if (!low) return null;
    const r = canvas.getBoundingClientRect();
    const x = Math.floor(((e.clientX - r.left) * canvas.width) / r.width / cell);
    const y = Math.floor(((e.clientY - r.top) * canvas.height) / r.height / cell);
    const a = lc.getImageData(x - 1, y - 1, 3, 3).data;
    for (let i = 3; i < a.length; i += 4) if (a[i] > 60) return [x, y];
    return null;
  }

  if (!reduce) {
    canvas.addEventListener('click', (e) => {
      const at = hit(e);
      if (!at) return;
      if (ripples.length === 8) ripples.shift();
      ripples.push([...at, performance.now()]);
    });
  }

  function watch() {
    new IntersectionObserver(([e]) => {
      cancelAnimationFrame(raf);
      if (e.isIntersecting) raf = requestAnimationFrame(frame);
    }).observe(canvas);
  }

  addEventListener('resize', () => {
    if (!rows) return;
    build();
    if (reduce) draw(0);
  });
}
