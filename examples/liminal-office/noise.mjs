// Deterministic, wrapping noise for the texture scripts (facades.mjs,
// gasStation.mjs).

// Hash noise in [0, 1).
export const hash = (x, y, seed) => {
  let h = (Math.imul(x, 374761393) + Math.imul(y, 668265263) + Math.imul(seed, 1442695041)) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
};
const smooth = (t) => t * t * (3 - 2 * t);
// Value noise of `cells` cells across an `n`-texel image, wrapping, so it tiles.
export const valueNoise = (x, y, n, cells, seed) => {
  const fx = (x / n) * cells;
  const fy = (y / n) * cells;
  const x0 = Math.floor(fx);
  const y0 = Math.floor(fy);
  const at = (i, j) => hash(((i % cells) + cells) % cells, ((j % cells) + cells) % cells, seed);
  const tx = smooth(fx - x0);
  const ty = smooth(fy - y0);
  const a = at(x0, y0) + (at(x0 + 1, y0) - at(x0, y0)) * tx;
  const b = at(x0, y0 + 1) + (at(x0 + 1, y0 + 1) - at(x0, y0 + 1)) * tx;
  return a + (b - a) * ty;
};
// Wrapping fBm: octaves of value noise from `cells` cells up.
export const fbm = (x, y, n, cells, seed, octaves = 4) => {
  let sum = 0;
  let amp = 0.5;
  let norm = 0;
  for (let o = 0; o < octaves; o += 1) {
    sum += amp * valueNoise(x, y, n, cells << o, seed + o);
    norm += amp;
    amp /= 2;
  }
  return sum / norm;
};

