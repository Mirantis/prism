// The footer's Prism logo: a solid, extruded logo turning on its vertical axis, drawn the way an
// old CRT shows it. Each frame is rendered on a coarse pixel grid, enlarged with hard edges, split
// into red, green and blue phosphor stripes with dark scanlines, and given a glow, a slow rolling
// band and a little flicker.
const LOGO = new URL('./prism-logo.svg', import.meta.url).href;
const CELL = 6; // CSS px per screen pixel
const MASK = ['rgb(255, 80, 80)', 'rgb(80, 255, 110)', 'rgb(90, 110, 255)'];
const TURN_MS = 12000; // one full turn
const SIDE_W = 190; // raster the side walls are traced from
const SIDE_H = 170;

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

  img.onload = () => {
    // The logo's face, and for each row of it the runs of solid pixels with the darker colour of
    // their side walls.
    face = make(380, 340);
    face.getContext('2d').drawImage(img, 0, 0, 380, 340);
    const small = make(SIDE_W, SIDE_H);
    const sm = small.getContext('2d');
    sm.drawImage(img, 0, 0, SIDE_W, SIDE_H);
    const px = sm.getImageData(0, 0, SIDE_W, SIDE_H).data;
    const shade = (i) => `rgb(${(px[i] * 0.38 + 3) | 0}, ${(px[i + 1] * 0.38 + 2) | 0}, ${(px[i + 2] * 0.38 + 5) | 0})`;
    rows = [];
    for (let y = 0; y < SIDE_H; y++) {
      const runs = [];
      for (let x = 0; x < SIDE_W; x++) {
        if (px[(y * SIDE_W + x) * 4 + 3] < 128) continue;
        const x0 = x;
        while (x + 1 < SIDE_W && px[(y * SIDE_W + x + 1) * 4 + 3] >= 128) x++;
        runs.push([x0, x + 1, shade((y * SIDE_W + x0) * 4), shade((y * SIDE_W + x) * 4)]);
      }
      rows.push(runs);
    }
    build();
    if (reduce) draw(TURN_MS * 0.07);
    else watch();
  };
  img.src = LOGO;

  function build() {
    const dpr = Math.min(2, devicePixelRatio || 1);
    canvas.width = Math.round(canvas.clientWidth * dpr);
    canvas.height = Math.round(canvas.clientHeight * dpr);
    cell = Math.max(2, Math.round(CELL * dpr));
    low = make(Math.ceil(canvas.width / cell), Math.ceil(canvas.height / cell));
    lc = low.getContext('2d');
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
    rows.forEach((runs, r) => {
      const y = H / 2 - lh / 2 + r * ky;
      for (const [x0, x1, left, right] of runs) {
        const a0 = (x0 - SIDE_W / 2) * kx * cos;
        const a1 = (x1 - SIDE_W / 2) * kx * cos;
        const lo = Math.min(a0, a1) - Math.abs(dz);
        const hi = Math.max(a0, a1) + Math.abs(dz);
        lc.fillStyle = (sin * cos >= 0) ? right : left;
        lc.fillRect(W / 2 + lo, y, hi - lo, ky + 0.05);
      }
    });
    if (Math.abs(cos) < 0.02) return;
    lc.setTransform(cos, 0, 0, 1, W / 2 + Math.sign(cos) * dz, H / 2);
    lc.drawImage(face, -lw / 2, -lh / 2, lw, lh);
    lc.setTransform(1, 0, 0, 1, 0, 0);
  }

  function draw(t) {
    render(((t % TURN_MS) / TURN_MS) * Math.PI * 2);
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
    ctx.drawImage(low, -cell, -cell, phos.width + cell * 2, phos.height + cell * 2);
    ctx.globalAlpha = reduce ? 1 : 0.92 + 0.08 * Math.sin(t * 0.031) * Math.sin(t * 0.017);
    ctx.drawImage(phos, 0, 0);
    ctx.globalAlpha = 1;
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

  function watch() {
    new IntersectionObserver(([e]) => {
      cancelAnimationFrame(raf);
      if (e.isIntersecting) raf = requestAnimationFrame(frame);
    }).observe(canvas);
  }

  addEventListener('resize', () => {
    if (!rows) return;
    build();
    if (reduce) draw(TURN_MS * 0.07);
  });
}
