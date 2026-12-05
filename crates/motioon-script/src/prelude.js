// motioon scripting environment: deterministic and free of side effects.
(() => {
  // Seeded random (xorshift32). Math.random returns the same sequence on every run.
  const rng = (seed) => {
    let x = (seed >>> 0) || 0x9e3779b9;
    return () => {
      x ^= x << 13; x >>>= 0;
      x ^= x >>> 17;
      x ^= x << 5; x >>>= 0;
      return x / 4294967296;
    };
  };
  let rand = rng(1);
  Math.random = () => rand();
  globalThis.__seedRandom = (s) => { rand = rng(s); };
  globalThis.rng = (seed) => rng(seed);

  // The clock is frozen: script output must not depend on the time.
  const FIXED = 1767225600000; // 2026-01-01T00:00:00Z
  const RealDate = Date;
  globalThis.Date = class extends RealDate {
    constructor(...a) { if (a.length) { super(...a); } else { super(FIXED); } }
    static now() { return FIXED; }
  };

  // ---- Expression helpers ----
  const vmap = (a, f) => (Array.isArray(a) ? a.map((x, i) => f(x, i)) : f(a, 0));
  const hash = (n) => { const s = Math.sin(n * 12.9898 + 78.233) * 43758.5453; return s - Math.floor(s); };
  // Value noise: [-1, 1], smooth.
  const noise1 = (x, s) => {
    const i = Math.floor(x), f = x - i, u = f * f * (3 - 2 * f);
    const a = hash(i + s * 0.1234567), b = hash(i + 1 + s * 0.1234567);
    return (a + (b - a) * u) * 2 - 1;
  };
  globalThis.noise = (x, seed = 0) => noise1(x, seed);
  globalThis.clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
  globalThis.lerp = (a, b, k) => vmap(a, (x, i) => x + ((Array.isArray(b) ? b[i] : b) - x) * k);
  globalThis.add = (a, b) => vmap(a, (x, i) => x + (Array.isArray(b) ? b[i] : b));
  globalThis.mul = (a, s) => vmap(a, (x) => x * s);
  // Maps x linearly from [x0, x1] → [y0, y1] (clamped).
  globalThis.linear = (x, x0, x1, y0, y1) => {
    const k = x1 === x0 ? 1 : clamp((x - x0) / (x1 - x0), 0, 1);
    return lerp(y0, y1, k);
  };
  // Smooth (smoothstep) version of linear.
  globalThis.ease = (x, x0, x1, y0, y1) => {
    const k = x1 === x0 ? 1 : clamp((x - x0) / (x1 - x0), 0, 1);
    return lerp(y0, y1, k * k * (3 - 2 * k));
  };

  globalThis.__c = null;
  // A fixed random number specific to the layer and property.
  globalThis.random = (lo = 0, hi = 1) => lo + hash(__c.seed % 100000 + 0.5) * (hi - lo);
  globalThis.wiggle = (freq, amp, octaves = 1) => {
    const c = __c;
    return vmap(c.base, (v, k) => {
      let n = 0, a = 1, f = freq, norm = 0;
      for (let o = 0; o < octaves; o++) {
        n += noise1(c.t * f, (c.seed % 9973) + k * 17 + o * 31) * a;
        norm += a; a *= 0.5; f *= 2;
      }
      return v + (n / norm) * amp;
    });
  };
  globalThis.oscillate = (freq, amp, phase = 0) =>
    vmap(__c.base, (v) => v + Math.sin((__c.t * freq + phase) * 2 * Math.PI) * amp);
  // Sum step responses. Each new contribution starts at zero displacement and velocity.
  globalThis.springTrack = (initial, targets, frequency = 4, damping = 1, at = __c.t) => {
    if (!(frequency > 0) || !(damping > 0)) throw new Error("springTrack needs positive frequency and damping");
    const w = 2 * Math.PI * frequency;
    const response = (dt) => {
      if (Math.abs(damping - 1) < 1e-5) return 1 - Math.exp(-w * dt) * (1 + w * dt);
      if (damping < 1) {
        const a = damping * w, b = w * Math.sqrt(1 - damping * damping);
        return 1 - Math.exp(-a * dt) * (Math.cos(b * dt) + a / b * Math.sin(b * dt));
      }
      const d = Math.sqrt(damping * damping - 1), slow = -w / (damping + d), fast = -w * (damping + d);
      return 1 - (fast * Math.exp(slow * dt) - slow * Math.exp(fast * dt)) / (fast - slow);
    };
    let previous = initial, out = initial, last = -Infinity;
    for (const [time, target] of targets) {
      if (!Number.isFinite(time) || time < last) throw new Error("springTrack targets must be ordered by time");
      if (time > at) break;
      const amount = response(at - time);
      out = vmap(out, (x, i) => x + amount * ((Array.isArray(target) ? target[i] : target) -
                                              (Array.isArray(previous) ? previous[i] : previous)));
      previous = target;
      last = time;
    }
    return out;
  };
  globalThis.valueAt = (s) => JSON.parse(__value_at(s));
  // Repeats the keyframe range: "cycle" or "pingpong".
  globalThis.loop = (mode = "cycle") => {
    const { k0, k1, t } = __c;
    if (k1 === null || k1 <= k0 || t <= k1) return __c.base;
    const d = k1 - k0;
    let u = (t - k0) % d;
    if (mode === "pingpong" && Math.floor((t - k0) / d) % 2 === 1) u = d - u;
    return valueAt(k0 + u);
  };

  const cache = new Map();
  globalThis.__expr = (code, input) => {
    const c = JSON.parse(input);
    globalThis.__c = c;
    let f = cache.get(code);
    if (!f) {
      const body = /\breturn\b/.test(code) ? code : "return (" + code + "\n);";
      f = new Function("t", "time", "value", "index", "duration", body);
      if (cache.size > 512) cache.clear();
      cache.set(code, f);
    }
    const r = f(c.t, c.time, c.base, c.index, c.duration);
    return JSON.stringify(r === undefined ? null : r);
  };

  globalThis.__generate = (code, input) => {
    const c = JSON.parse(input);
    __seedRandom(c.seed || 1);
    const f = new Function("project", "params", code);
    const r = f(c.project, c.params || {});
    return JSON.stringify(r === undefined ? null : r);
  };
})();
