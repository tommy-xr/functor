// The hour, and what it does to the light: interiors switch between the night
// and day bakes at a threshold; outdoors follows `daylight` continuously.
// Not hashed into the bakes' provenance (the bakes don't depend on it).

// 0 by night, 1 by day: dawn is 5–8 h, dusk 17–20 h.
let daylight = (hour: float): float =>
  Math.smoothstep(5.0, 8.0, hour) * (1.0 - Math.smoothstep(17.0, 20.0, hour))

// Interiors draw the day bake from here up; there is no blend.
let dayThreshold = 0.5
let isDay = (hour: float): bool => daylight(hour) >= dayThreshold

// Outdoor colours, 0..1 channels.
type Rgb = { r: float, g: float, b: float }
let mix = (a: Rgb, b: Rgb, t: float): Rgb =>
  { r: a.r |> Math.lerp(b.r, t), g: a.g |> Math.lerp(b.g, t), b: a.b |> Math.lerp(b.b, t) }
let color = (c: Rgb): Color.t => Color.rgb(c.r, c.g, c.b)
// Night to dusk over the first half of `d` = daylight, dusk to day over the second.
let throughDusk = (night: Rgb, dusk: Rgb, day: Rgb, d: float): Rgb =>
  if d < 0.5 then mix(night, dusk, 2.0 * d) else mix(dusk, day, 2.0 * d - 1.0)

// The sky at the horizon (the fog's colour too): night → dusk mauve → day haze.
let nightSky = { r: 68.0 / 255.0, g: 42.0 / 255.0, b: 98.0 / 255.0 }
let duskSky = { r: 118.0 / 255.0, g: 94.0 / 255.0, b: 126.0 / 255.0 }
let daySky = { r: 178.0 / 255.0, g: 192.0 / 255.0, b: 204.0 / 255.0 }
// Straight up: near black → violet → a pale overcast blue.
let nightZenith = { r: 4.0 / 255.0, g: 4.0 / 255.0, b: 12.0 / 255.0 }
let duskZenith = { r: 44.0 / 255.0, g: 36.0 / 255.0, b: 84.0 / 255.0 }
let dayZenith = { r: 112.0 / 255.0, g: 140.0 / 255.0, b: 176.0 / 255.0 }

// The moon's direction, and the sun's (travelling east, down and north; 33°
// up), which by day lights only the outdoors: the interior's day bake is
// overcast.
let moonDirection = Vec3.make(0.3, -0.8, 0.5)
let sunDirection = Vec3.make(0.7, -0.55, 0.45)

// Mist: its density at the ground, thinning by e every `1 / falloff` m up.
type Mist = { density: float, falloff: float }
let mixMist = (a: Mist, b: Mist, t: float): Mist =>
  { density: a.density |> Math.lerp(b.density, t), falloff: a.falloff |> Math.lerp(b.falloff, t) }
// By night it is thickest at the street, and what's tall stands out of it; by day, and in ground-floor rooms at any hour, it's a haze.
let nightMist = { density: 0.0285, falloff: 0.3 }
let haze = { density: 0.0025, falloff: 0.08 }

// The outdoors at `d` = daylight: the sky's horizon and zenith, the ground
// mist and the linear fade's near end (`fogAt`), the frame's
// ambient and moon-to-sun light, and how strongly the neon and the sodium
// lamps glow (1 at night).
// By day a wall facing away from the sun gets only the ambient's blue, about a
// quarter of a sunlit one's light.
type Outdoor = { sky: Rgb, zenith: Rgb, mist: Mist, fogNear: float, ambient: Rgb, sun: Rgb, sunIntensity: float, sunDirection: Vec3.t, neon: float, lamps: float }
let outdoorAt = (d: float): Outdoor => {
  sky: throughDusk(nightSky, duskSky, daySky, d),
  zenith: throughDusk(nightZenith, duskZenith, dayZenith, d),
  mist: mixMist(nightMist, haze, d),
  fogNear: 35.0 |> Math.lerp(70.0, d),
  ambient: mix({ r: 0.09, g: 0.08, b: 0.14 }, { r: 0.52, g: 0.58, b: 0.70 }, d),
  sun: mix({ r: 0.35, g: 0.38, b: 0.55 }, { r: 1.0, g: 0.93, b: 0.8 }, d),
  sunIntensity: 0.6 |> Math.lerp(2.0, d),
  sunDirection: moonDirection |> Vec3.lerp(sunDirection, d),
  neon: 1.0 |> Math.lerp(0.7, d),
  lamps: 1.0 |> Math.lerp(0.0, d),
}

// How far out in the mist an eye `away` m from the nearest building and `up` m
// over the street is, 0..1. The fog is the whole frame's, so it clears as the
// eye nears a door, or it would fill the rooms; above `mistTop` it can't, and
// upstairs windows and roofs look down on it.
let clearing = 6.0
let mistTop = 5.0
let outInMist = (away: float, up: float): float =>
  Math.max(Math.smoothstep(0.0, clearing, away), Math.smoothstep(2.0, mistTop, up))
// Where the mist lies for an eye `up` m over the street: at the street, or
// `crouched` under an eye on lower ground (the island's shore, 16 m down),
// where a base at the street would make it many times thicker. Crouching on
// the street doesn't move it.
let crouched = 1.0
let mistBase = (up: float): float => Math.min(0.0, up - crouched)
// The fog for an eye that far `out`: total by `far`, the camera's far plane.
let fogAt = (o: Outdoor, out: float, up: float, far: float): Fog.t =>
  let m = mixMist(haze, o.mist, out) in
  Fog.height(m.density, m.falloff, mistBase(up), o.fogNear, far, color(o.sky))

// On the island: the sun or moon and ambient island.mjs baked the ground's
// colormaps with (a high sun), so live-lit props and buildings match it.
let islandOutdoorAt = (d: float): Outdoor =>
  let day = IslandLayout.light.day in
  let night = IslandLayout.light.night in
  let toVec = (p) => Vec3.make(p.x, p.y, p.z) in
  { outdoorAt(d) with
    ambient: mix(night.ambient, day.ambient, d),
    sun: mix(night.sun, day.sun, d),
    sunIntensity: night.intensity |> Math.lerp(day.intensity, d),
    sunDirection: toVec(night.direction) |> Vec3.lerp(toVec(day.direction), d) }

// How far a town is seen, by night and by day: the fog's far end, which is
// also the camera's far plane (past the fog there is only the sky).
type Reach = { night: float, day: float }
let reachAt = (r: Reach, d: float): float => r.night |> Math.lerp(r.day, d)
let farthest = (r: Reach): float => Math.max(r.night, r.day)
// The office, the block and the grids.
let streetReach: Reach = { night: 140.0, day: 140.0 }
