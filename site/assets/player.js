// Runs a scripted scene. Time only moves while the stage is on screen and not paused,
// so a scene never races ahead while nobody watches it. A player made with `seek` runs the scene's
// first `seek` ms at once, which starts it part way through.
const STOPPED = Symbol('stopped');

export class Player {
  constructor({ instant = false, seek = 0 } = {}) {
    this.instant = instant;
    this.seek = seek;
    this.paused = false;
    this.visible = true;
    this.stopped = false;
    this.elapsed = 0;
    this.stops = [];
  }

  wait(ms) {
    if (this.stopped) return Promise.reject(STOPPED);
    if (this.instant) return Promise.resolve();
    const skip = Math.max(0, Math.min(ms, this.seek - this.elapsed));
    this.elapsed += skip;
    if (skip === ms) return Promise.resolve();
    return new Promise((resolve, reject) => {
      let left = ms - skip;
      let last = performance.now();
      const tick = (now) => {
        if (this.stopped) return reject(STOPPED);
        const dt = Math.min(now - last, 100);
        last = now;
        if (!this.paused && this.visible) {
          left -= dt;
          this.elapsed += dt;
        }
        if (left <= 0) resolve();
        else requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    });
  }

  onStop(fn) { this.stops.push(fn); }

  stop() {
    this.stopped = true;
    this.stops.splice(0).forEach((fn) => fn());
  }

  // Runs scene(player) and swallows the rejection a stop causes.
  async run(scene) {
    try {
      await scene(this);
      return true;
    } catch (e) {
      if (e === STOPPED) return false;
      throw e;
    }
  }
}
