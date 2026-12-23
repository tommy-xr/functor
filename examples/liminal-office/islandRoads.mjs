// The island's roads, for island.mjs: a loop through the places in `LOOP` from
// one end of the town to the other, and a spur from it to every site it
// misses. Each is the cheapest way over the ground (Dijkstra over a grid:
// steep costs most, and running along a road already there costs least), then
// smoothed, and graded: its height eased along its length, and the ground
// either side eased up or down to it.

// Metres. A road's `half` is half its paved width; the ground is level `SHOULDER`
// past that, and its own again `EASE` farther.
const HALF = 3.4;
const SPUR_HALF = 2.4;
// A driveway off the turning circle, and how far past the kerb it goes.
const LOT_HALF = 1.5;
const LOT = 10;
const SHOULDER = 1.2;
const EASE = 5;
// The radius of the corners where a road comes in to another.
const FLARE = 5;
const CELL = 8;
const REACH = 960; // the grid's half width
const N = (2 * REACH) / CELL + 1;
// How far out a way that joins a road is square to it.
const SQUARE = 14;
// Between points along a finished road.
const POINT = 4;

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const at = (i) => -REACH + i * CELL;
const cellOf = (v) => clamp(Math.round((v + REACH) / CELL), 0, N - 1);

// A binary heap of [cost, cell].
const heap = () => {
  const a = [];
  return {
    get size() { return a.length; },
    push(e) {
      let k = a.push(e) - 1;
      while (k > 0 && a[(k - 1) >> 1][0] > a[k][0]) { const p = (k - 1) >> 1; [a[p], a[k]] = [a[k], a[p]]; k = p; }
    },
    pop() {
      const top = a[0];
      const last = a.pop();
      if (a.length) {
        a[0] = last;
        for (let k = 0; ;) {
          let m = 2 * k + 1;
          if (m >= a.length) break;
          if (m + 1 < a.length && a[m + 1][0] < a[m][0]) m += 1;
          if (a[k][0] <= a[m][0]) break;
          [a[m], a[k]] = [a[k], a[m]];
          k = m;
        }
      }
      return top;
    },
  };
};
const STEPS = [[1, 0], [0, 1], [-1, 0], [0, -1], [1, 1], [-1, 1], [1, -1], [-1, -1], [2, 1], [1, 2], [-1, 2], [-2, 1], [-2, -1], [-1, -2], [1, -2], [2, -1]];

// The cheapest way from cell `start` to the first cell `done`; `closed` cells are impassable.
const route = (heights, closed, paved, start, done) => {
  const cost = new Float64Array(N * N).fill(Infinity);
  const back = new Int32Array(N * N).fill(-1);
  const open = heap();
  cost[start] = 0;
  open.push([0, start]);
  while (open.size) {
    const [c, k] = open.pop();
    if (c > cost[k]) continue;
    if (done(k)) {
      const cells = [];
      for (let q = k; q !== -1; q = back[q]) cells.push([at(q % N), at(Math.floor(q / N))]);
      return cells.reverse();
    }
    const [i, j] = [k % N, Math.floor(k / N)];
    for (const [di, dj] of STEPS) {
      const [ni, nj] = [i + di, j + dj];
      if (ni < 0 || nj < 0 || ni >= N || nj >= N) continue;
      const n = nj * N + ni;
      if (closed[n]) continue;
      const far = CELL * Math.hypot(di, dj);
      const grade = Math.abs(heights[n] - heights[k]) / far;
      const next = c + far * (1 + (grade / 0.035) ** 2) * (paved[n] && paved[k] ? 0.25 : 1);
      if (next < cost[n]) { cost[n] = next; back[n] = k; open.push([next, n]); }
    }
  }
  return null;
};

const length = (ps) => ps.slice(1).reduce((s, p, k) => s + Math.hypot(p[0] - ps[k][0], p[1] - ps[k][1]), 0);
// Points `step` apart along `ps`, both ends kept.
const spaced = (ps, step) => {
  const n = Math.max(1, Math.round(length(ps) / step));
  const each = length(ps) / n;
  const out = [ps[0]];
  let want = each;
  for (let k = 0, run = 0; k + 1 < ps.length; k += 1) {
    const [a, b] = [ps[k], ps[k + 1]];
    const d = Math.hypot(b[0] - a[0], b[1] - a[1]);
    while (out.length < n && run + d >= want) {
      const t = (want - run) / d;
      out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
      want += each;
    }
    run += d;
  }
  out.push(ps.at(-1));
  return out;
};
// Each value (a list of numbers) eased towards its neighbours', `times` over: the
// ends stay, and those by them give less, the `soft` nearest, so nothing kinks there.
const eased = (vs, times, soft) => {
  let a = vs;
  for (let t = 0; t < times; t += 1) {
    a = a.map((v, k) => {
      const by = Math.min(1, Math.min(k, a.length - 1 - k) / soft) / 4;
      return by ? v.map((_, i) => v[i] + by * (a[k - 1][i] - 2 * v[i] + a[k + 1][i])) : v;
    });
  }
  return a;
};

// `ends` are the town's: where a street leaves the pad and a point straight
// out from it. `court` is a dead end: `at` the middle of a turning circle `bulb` in
// radius, `out` the way it's left, and a driveway to each of its six empty lots.
// `gates` are the sites': { name, at, out, by }, the middle of the front, a point
// straight out from it, and one farther that the loop goes by. `shut(x, z)` is whether nothing may be paved there.
export const layRoads = ({ ground, shut, ends, gates, loop, court }) => {
  const heights = new Float64Array(N * N);
  const closed = new Uint8Array(N * N);
  for (let j = 0; j < N; j += 1) for (let i = 0; i < N; i += 1) {
    heights[j * N + i] = ground(at(i), at(j));
    closed[j * N + i] = shut(at(i), at(j)) ? 1 : 0;
  }
  const paved = new Uint8Array(N * N);
  // The open cell nearest a point.
  const openAt = ([x, z]) => {
    const [i, j] = [cellOf(x), cellOf(z)];
    let best = null;
    for (let dj = -4; dj <= 4; dj += 1) for (let di = -4; di <= 4; di += 1) {
      const n = clamp(j + dj, 0, N - 1) * N + clamp(i + di, 0, N - 1);
      if (!closed[n] && (!best || Math.hypot(di, dj) < best[0])) best = [Math.hypot(di, dj), n];
    }
    if (!best) throw new Error(`nothing may be paved by (${x}, ${z})`);
    return best[1];
  };
  const roads = [];
  const lay = (name, half, from, to, done) => {
    const way = route(heights, closed, paved, openAt(from.out), done);
    if (!way) throw new Error(`no way for the road "${name}"`);
    const ps = [from.at, from.out, ...way.slice(1, to ? -1 : undefined), ...(to ? [to.out, to.at] : [])];
    return { name, half, ps };
  };
  const pave = (road, times) => {
    // Easing a kink bunches its points, so space them again.
    const flat = eased(spaced(eased(spaced(road.ps, POINT), times, 6), POINT), 8, 6);
    // Its heights, over the ground as the roads before it left it.
    const before = grader(roads);
    const ys = eased(flat.map(([x, z]) => [before(x, z, ground(x, z))]), 90, 6);
    const ps = flat.map(([x, z], k) => [x, ys[k][0], z]);
    roads.push({ name: road.name, half: road.half, bulb: road.bulb ?? 0, ps });
    for (const [x, z] of flat) paved[cellOf(z) * N + cellOf(x)] = 1;
  };
  const stop = (name) => {
    if (Array.isArray(name)) return { at: name, out: name };
    const gate = gates.find((g) => g.name === name);
    if (!gate) throw new Error(`the loop goes by "${name}", which isn't a site`);
    return { at: gate.by, out: gate.by };
  };
  // The loop, stop by stop, as one road.
  const stops = [ends[0], ...loop.map(stop), ends[1]];
  const legs = stops.slice(1).map((to, k) => {
    const goal = openAt(to.out);
    const leg = lay("loop", HALF, stops[k], to, (c) => c === goal);
    return leg.ps;
  });
  pave({ name: "loop", half: HALF, ps: legs.flatMap((l, k) => (k ? l.slice(1) : l)).filter((p, k, all) => !k || Math.hypot(p[0] - all[k - 1][0], p[1] - all[k - 1][1]) > 0.5) }, 140);
  // Then each site's own way to the nearest road, and each street's.
  for (const g of [...ends.slice(2).map((e, k) => ({ ...e, name: `street-${k}`, half: HALF })), { ...court, name: "court", half: HALF }, ...gates]) {
    const way = lay(g.name, g.half ?? SPUR_HALF, g, null, (c) => paved[c] === 1);
    // Its last cell is only near the road it joins: on to that road's middle, square to it.
    const [x, z] = way.ps.at(-1);
    const [, ps, k] = roads.flatMap((r) => r.ps.map(([a, , b], n) => [Math.hypot(a - x, b - z), r.ps, n])).reduce((a, b) => (b[0] < a[0] ? b : a));
    const [a, m, b] = [ps[Math.max(0, k - 1)], ps[k], ps[Math.min(ps.length - 1, k + 1)]];
    const from = way.ps.findLast((p) => Math.hypot(p[0] - m[0], p[1] - m[2]) > SQUARE + CELL) ?? g.at;
    const side = Math.sign((b[2] - a[2]) * (from[0] - m[0]) - (b[0] - a[0]) * (from[1] - m[2])) * (SQUARE / Math.hypot(b[0] - a[0], b[2] - a[2]));
    way.ps = [...way.ps.slice(0, way.ps.lastIndexOf(from) + 1), [m[0] + side * (b[2] - a[2]), m[2] - side * (b[0] - a[0])], [m[0], m[2]]];
    pave({ ...way, bulb: g.bulb }, 50);
  }
  const [cx, cz] = court.at;
  for (let k = 0; k < 6; k += 1) {
    const a = Math.atan2(court.out[1] - cz, court.out[0] - cx) + ((60 + 48 * k) * Math.PI) / 180;
    const p = (r) => [cx + r * Math.cos(a), cz + r * Math.sin(a)];
    pave({ name: `lot-${k}`, half: LOT_HALF, ps: [p(court.bulb + LOT), p(court.bulb - 2)] }, 0);
  }
  return roads;
};

// The nearest point of each road at hand to (x, z): how far, and its height there. A road isn't
// at hand behind its first point, in the site or the town it leaves.
const BIN = 32;
const binsOf = (roads) => {
  const bins = new Map();
  roads.forEach((road, n) => road.ps.slice(1).forEach((b, k) => {
    const a = road.ps[k];
    const reach = Math.max(road.half, k ? 0 : road.bulb) + SHOULDER + EASE;
    for (let j = Math.floor((Math.min(a[2], b[2]) - reach) / BIN); j <= Math.floor((Math.max(a[2], b[2]) + reach) / BIN); j += 1) {
      for (let i = Math.floor((Math.min(a[0], b[0]) - reach) / BIN); i <= Math.floor((Math.max(a[0], b[0]) + reach) / BIN); i += 1) {
        const key = 4096 * (j + 2048) + i + 2048;
        if (!bins.has(key)) bins.set(key, []);
        bins.get(key).push([n, a, b]);
      }
    }
  }));
  return bins;
};
const nearest = (roads) => {
  const bins = binsOf(roads);
  return (x, z) => {
    const best = new Map();
    for (const [n, a, b] of bins.get(4096 * (Math.floor(z / BIN) + 2048) + Math.floor(x / BIN) + 2048) ?? []) {
      const [dx, dz] = [b[0] - a[0], b[2] - a[2]];
      const t = ((x - a[0]) * dx + (z - a[2]) * dz) / (dx * dx + dz * dz);
      let u = clamp(t, 0, 1);
      let d = Math.hypot(x - a[0] - u * dx, z - a[2] - u * dz);
      const { ps, half, bulb } = roads[n];
      if (bulb && a === ps[0]) {
        const round = Math.hypot(x - a[0], z - a[2]) - bulb + half;
        if (round < d) [d, u] = [round, 0];
      }
      if (!best.has(n) || d < best.get(n).d) best.set(n, { d, y: a[1] + (b[1] - a[1]) * u, behind: !bulb && a === ps[0] && t < 0 });
    }
    for (const [n, e] of best) if (e.behind) best.delete(n);
    return best;
  };
};
// The ground's height at (x, z), `h` before the roads, each road over those after it, so one that comes in to another leaves it level.
export const grader = (roads) => {
  const near = nearest(roads);
  return (x, z, h) => {
    const by = near(x, z);
    if (!by.size) return h;
    let y = h;
    for (let n = roads.length - 1; n >= 0; n -= 1) {
      const [road, e] = [roads[n], by.get(n)];
      if (!e) continue;
      const t = clamp((e.d - road.half - SHOULDER) / EASE, 0, 1);
      y = e.y + (y - e.y) * t * t * (3 - 2 * t);
    }
    return y;
  };
};
// How far (x, z) is past the paving of the nearest road: negative on it.
export const fromPaving = (roads) => {
  const near = nearest(roads);
  return (x, z) => Math.min(Infinity, ...[...near(x, z)].map(([n, e]) => e.d - roads[n].half));
};
// One more point between each two, on the curve through those either side. This and
// `widths` are as highways.fun's `curved` and `halfAt`, which draw the roads.
const curved = (ps) => ps.flatMap((a, k) => {
  if (k + 1 === ps.length) return [a];
  const [p, b, q] = [ps[Math.max(0, k - 1)], ps[k + 1], ps[Math.min(ps.length - 1, k + 2)]];
  return [a, a.map((v, i) => (9 * (v + b[i]) - p[i] - q[i]) / 16)];
});
// Half a road's width at each of `n` of those: it opens out where it comes in to another.
const widths = (road, n) => Array.from({ length: n }, (_, k) => {
  const t = clamp((2 * (n - 1 - k) - HALF) / FLARE, 0, 1);
  return road.half + (road.name === "loop" || road.half < 2 ? 0 : FLARE * (1 - Math.sqrt(1 - (1 - t) ** 2)));
});
// Where the ground under a road isn't level with its point `k` of those (it leans
// in to another road, or round a steep bend): [k, ...metres over it, left to right].
export const leans = (road, ground) => {
  const ps = curved(road.ps);
  const half = widths(road, ps.length);
  return ps.map(([x, y, z], k) => {
    const [a, b] = [ps[Math.max(0, k - 1)], ps[Math.min(ps.length - 1, k + 1)]];
    const d = Math.hypot(b[0] - a[0], b[2] - a[2]) / half[k];
    return [k, ...[1, 0.5, 0, -0.5, -1].map((s) => ground(x + (s * (b[2] - a[2])) / d, z - (s * (b[0] - a[0])) / d) - y)];
  }).filter(([, ...by]) => by.some((h) => Math.abs(h) > 0.01));
};
