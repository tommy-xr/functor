//! Cells and portals: space split into convex cells, joined by convex portal
//! polygons. Pure, immutable data, so the sim queries (`locate`, `segment`)
//! are deterministic and replay-safe.

use cgmath::{InnerSpace, Matrix4, Vector3, Vector4};
use serde::{Deserialize, Serialize};

use crate::inspect::Aabb;

/// Boundary tolerance in scene units (1 mm): validation, `locate` ties and
/// portal crossings.
pub const TOLERANCE: f32 = 1e-3;

/// A cell's inward plane: `n·p + d ≥ 0` inside.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    pub n: [f32; 3],
    pub d: f32,
}

impl Plane {
    pub fn distance(&self, p: Vector3<f32>) -> f32 {
        Vector3::from(self.n).dot(p) + self.d
    }
}

/// A convex cell: the points inside all its planes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub planes: Vec<Plane>,
}

/// The id standing for outside every cell, at either end of a portal.
pub const OUTSIDE: u32 = u32::MAX;

/// A convex polygon on a face of `from`, leading to `to`. One-way: the walk
/// from `to` back to `from` needs its own portal. An exterior portal joins a
/// cell and [`OUTSIDE`]: from it, an eye in no cell walks in; to it, the
/// walk stops.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Portal {
    pub from: u32,
    pub to: u32,
    pub polygon: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellsData {
    pub cells: Vec<Cell>,
    pub portals: Vec<Portal>,
    /// The walk stops at a portal whose clipped screen rectangle is under
    /// this fraction of the viewport on both axes. 0 walks every portal.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min_portal: f32,
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

fn check_min_portal(fraction: f32) -> Result<(), String> {
    if (0.0..=1.0).contains(&fraction) {
        Ok(())
    } else {
        Err(format!(
            "the minimum portal size {fraction} isn't a fraction from 0 to 1"
        ))
    }
}

/// Validated [`CellsData`] (unit plane normals) plus lookup tables.
/// Serializes as its data; deserializing validates again.
#[derive(Clone, Debug)]
pub struct Cells {
    data: CellsData,
    // Per cell: its box (within the tolerance) and its portals' indices.
    bounds: Vec<Aabb>,
    outgoing: Vec<Vec<u32>>,
    // The exterior portals in from outside.
    entries: Vec<u32>,
    // Per portal: the face it lies on, facing into `from` (out of `to`
    // for an entry), and its unit normal wound like its corners.
    faces: Vec<(Plane, Vector3<f32>)>,
}

impl PartialEq for Cells {
    fn eq(&self, other: &Cells) -> bool {
        self.data == other.data
    }
}

impl Serialize for Cells {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.data.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Cells {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Cells, D::Error> {
        Cells::new(CellsData::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

fn v(p: [f32; 3]) -> Vector3<f32> {
    Vector3::from(p)
}

impl Cells {
    /// Validate: every cell bounded and non-empty; every portal flat, convex,
    /// with area, on a face of each cell it joins, and between two existing
    /// cells or a cell and outside.
    pub fn new(mut data: CellsData) -> Result<Cells, String> {
        check_min_portal(data.min_portal)?;
        let count = data.cells.len();
        let mut bounds = Vec::with_capacity(count);
        for (i, cell) in data.cells.iter_mut().enumerate() {
            for plane in &mut cell.planes {
                let n = v(plane.n);
                let len = n.magnitude();
                if !(len > 1e-6 && len.is_finite() && plane.d.is_finite()) {
                    return Err(format!(
                        "cell {i} has a plane with a zero or non-finite normal"
                    ));
                }
                *plane = Plane {
                    n: (n / len).into(),
                    d: plane.d / len,
                };
            }
            bounds.push(cell_bounds(&cell.planes).map_err(|e| format!("cell {i} {e}"))?);
        }

        let mut outgoing = vec![Vec::new(); count];
        let mut entries = Vec::new();
        let mut faces = Vec::with_capacity(data.portals.len());
        for (k, portal) in data.portals.iter().enumerate() {
            let end = |id: u32| match id {
                OUTSIDE => "outside".to_string(),
                id => id.to_string(),
            };
            let what = format!("portal {k} ({} → {})", end(portal.from), end(portal.to));
            let (from, to) = (portal.from as usize, portal.to as usize);
            let exists = |id: u32| id == OUTSIDE || (id as usize) < count;
            if !(exists(portal.from) && exists(portal.to)) {
                return Err(format!(
                    "{what} names a cell that doesn't exist (there are {count})"
                ));
            }
            if from == to {
                return Err(format!("{what} leads back to where it starts"));
            }
            let polygon: Vec<Vector3<f32>> = portal.polygon.iter().map(|&p| v(p)).collect();
            let normal = flat_convex(&portal.polygon).map_err(|e| format!("{what} {e}"))?;
            // On a face of both cells: corners on one of its planes, inside the rest.
            let face_of = |cell: usize| {
                let planes = &data.cells[cell].planes;
                let inside = polygon
                    .iter()
                    .all(|&p| planes.iter().all(|plane| plane.distance(p) >= -TOLERANCE));
                planes
                    .iter()
                    .find(|plane| {
                        polygon
                            .iter()
                            .all(|&p| plane.distance(p).abs() <= TOLERANCE)
                    })
                    .filter(|_| inside)
            };
            let on = |cell: usize| {
                face_of(cell)
                    .copied()
                    .ok_or_else(|| format!("{what} isn't on a face of cell {cell}"))
            };
            // An entry faces out of `to`; an exit to outside isn't walked.
            let face = if portal.from == OUTSIDE {
                let face = on(to)?;
                entries.push(k as u32);
                Plane {
                    n: (-v(face.n)).into(),
                    d: -face.d,
                }
            } else {
                let face = on(from)?;
                if portal.to != OUTSIDE {
                    on(to)?;
                    outgoing[from].push(k as u32);
                }
                face
            };
            faces.push((face, normal));
        }
        Ok(Cells {
            data,
            bounds,
            outgoing,
            entries,
            faces,
        })
    }

    /// These cells with `Scene.cells` walks stopping at portals under
    /// `fraction` of the viewport (see [`CellsData::min_portal`]).
    pub fn with_min_portal(&self, fraction: f32) -> Result<Cells, String> {
        check_min_portal(fraction)?;
        let mut cells = self.clone();
        cells.data.min_portal = fraction;
        Ok(cells)
    }

    pub fn data(&self) -> &CellsData {
        &self.data
    }

    pub fn len(&self) -> usize {
        self.data.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.cells.is_empty()
    }

    fn contains(&self, cell: usize, p: Vector3<f32>) -> bool {
        let b = &self.bounds[cell];
        (b.min.x <= p.x && p.x <= b.max.x)
            && (b.min.y <= p.y && p.y <= b.max.y)
            && (b.min.z <= p.z && p.z <= b.max.z)
            && self.data.cells[cell]
                .planes
                .iter()
                .all(|plane| plane.distance(p) >= -TOLERANCE)
    }

    /// The cell containing `p` (within the tolerance); the lowest id on a
    /// shared boundary.
    pub fn locate(&self, p: Vector3<f32>) -> Option<u32> {
        (0..self.len())
            .find(|&cell| self.contains(cell, p))
            .map(|cell| cell as u32)
    }

    /// Line of sight from `a` to `b`: walk the segment cell to cell, leaving
    /// each only through a portal. False when either end is outside every
    /// cell or the segment meets a wall.
    pub fn segment(&self, a: Vector3<f32>, b: Vector3<f32>) -> bool {
        // On a shared face `a` is in several cells; any may start the walk.
        (0..self.len()).any(|cell| self.contains(cell, a) && self.walk(cell, a, b))
    }

    fn walk(&self, mut cell: usize, a: Vector3<f32>, b: Vector3<f32>) -> bool {
        let dir = b - a;
        let mut t = 0.0f32;
        // A segment crosses each convex cell once, so this bounds the walk.
        for _ in 0..self.len() {
            let planes = &self.data.cells[cell].planes;
            if planes.iter().all(|plane| plane.distance(b) >= -TOLERANCE) {
                return true;
            }
            // Where the segment leaves this cell.
            let exit = planes
                .iter()
                .filter_map(|plane| {
                    let s = v(plane.n).dot(dir);
                    (s < 0.0).then(|| -plane.distance(a) / s)
                })
                .fold(f32::INFINITY, f32::min)
                .max(t);
            let x = a + dir * exit;
            // A portal on a face the segment leaves through, containing `x`.
            let through = self.outgoing[cell].iter().find(|&&k| {
                let (face, normal) = &self.faces[k as usize];
                v(face.n).dot(dir) < 0.0
                    && face.distance(x).abs() <= TOLERANCE
                    && inside_edges(&self.data.portals[k as usize].polygon, *normal, x)
            });
            let Some(&k) = through else {
                return false;
            };
            cell = self.data.portals[k as usize].to as usize;
            t = exit;
        }
        false
    }
}

/// A screen rectangle in NDC: `[min x, min y, max x, max y]`.
pub(crate) type Rect = [f32; 4];

pub(crate) const FULL: Rect = [-1.0, -1.0, 1.0, 1.0];

/// One portal walk: what it reached, and how.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Walk {
    /// Per cell, whether the walk reached it. `None` draws every cell.
    pub cells: Option<Vec<bool>>,
    /// Portal crossings the walk made (a cell re-walked with a wider view
    /// crosses its portals again).
    pub portals: u32,
    /// Crossings it stopped for being under the minimum size.
    pub cut: u32,
    /// Whether the eye was in no cell and the walk entered through the
    /// exterior portals.
    pub outside: bool,
}

impl Cells {
    /// The cells an eye at `eye` sees through portals, flooding from its
    /// cell (every cell holding it, on a shared face) and narrowing a screen
    /// rectangle at each portal. An eye in no cell starts outside, entering
    /// through the exterior portals. `clip` is the eye's
    /// `projection * view * world`, `eye` in this cells' space. Draws every
    /// cell (`cells: None`) when the eye is in no cell and there are no
    /// exterior portals, or the walk runs long.
    pub fn visible(&self, eye: Vector3<f32>, clip: &Matrix4<f32>) -> Walk {
        let mut walk = Walk::default();
        let mut stack: Vec<(usize, Rect)> = (0..self.len())
            .filter(|&cell| self.contains(cell, eye))
            .map(|cell| (cell, FULL))
            .collect();
        if stack.is_empty() {
            if self.entries.is_empty() {
                return walk;
            }
            // Outside needn't be convex: the walk only leaves it.
            walk.outside = true;
            for &k in &self.entries {
                self.cross(k as usize, eye, clip, FULL, &mut stack, &mut walk);
            }
        }
        let mut reached: Vec<Option<Rect>> = vec![None; self.len()];
        // Each visit reaches a new cell or grows its rectangle; cap the
        // pathological case.
        let mut budget = 16 * (self.len() + self.data.portals.len());
        while let Some((cell, rect)) = stack.pop() {
            // A cell reached again is re-walked with the union of its
            // rectangles, unless the new one adds nothing.
            let rect = match reached[cell] {
                Some(seen) if contains(seen, rect) => continue,
                Some(seen) => union(seen, rect),
                None => rect,
            };
            reached[cell] = Some(rect);
            let Some(left) = budget.checked_sub(1) else {
                return Walk {
                    cells: None,
                    ..walk
                };
            };
            budget = left;
            for &k in &self.outgoing[cell] {
                self.cross(k as usize, eye, clip, rect, &mut stack, &mut walk);
            }
        }
        walk.cells = Some(reached.iter().map(Option::is_some).collect());
        walk
    }

    /// Portal `k` seen through `rect`: on to its cell with the view narrowed
    /// to it, unless it faces away, is out of view, or is under the minimum
    /// size.
    fn cross(
        &self,
        k: usize,
        eye: Vector3<f32>,
        clip: &Matrix4<f32>,
        rect: Rect,
        stack: &mut Vec<(usize, Rect)>,
        walk: &mut Walk,
    ) {
        let distance = self.faces[k].0.distance(eye);
        // Going through a face needs the eye on its `from` side. On the
        // portal's plane its projection degenerates, so it passes the whole
        // rectangle; an outside eye only in the opening itself, not anywhere
        // along the facade.
        let portal = &self.data.portals[k];
        let through = if distance < -TOLERANCE {
            None
        } else if distance <= TOLERANCE {
            (portal.from != OUTSIDE || inside_edges(&portal.polygon, self.faces[k].1, eye))
                .then_some(rect)
        } else {
            project(clip, &portal.polygon).and_then(|p| intersect(rect, p))
        };
        let Some(through) = through else {
            return;
        };
        // NDC spans 2 per viewport.
        let min = 2.0 * self.data.min_portal;
        if through[2] - through[0] < min && through[3] - through[1] < min {
            walk.cut += 1;
            return;
        }
        walk.portals += 1;
        stack.push((portal.to as usize, through));
    }
}

/// A polygon's screen rectangle under `clip`, clipped to the part in front
/// of the eye (`w > 0`) before the divide. `None` when it is all behind;
/// the whole screen when it only grazes the eye (`0 < w < W_MIN`).
fn project(clip: &Matrix4<f32>, polygon: &[[f32; 3]]) -> Option<Rect> {
    const W_MIN: f32 = 1e-5;
    let corners = polygon.iter().map(|&p| clip * v(p).extend(1.0));
    let mut rect = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut add = |c: Vector4<f32>| {
        // A crossing point's w can round just below W_MIN.
        let w = c.w.max(W_MIN);
        let (x, y) = (c.x / w, c.y / w);
        rect = [
            rect[0].min(x),
            rect[1].min(y),
            rect[2].max(x),
            rect[3].max(y),
        ];
    };
    let ring: Vec<Vector4<f32>> = corners.collect();
    for (i, &a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if a.w >= W_MIN {
            add(a);
        }
        // An edge crossing w = W_MIN adds its crossing point.
        if (a.w >= W_MIN) != (b.w >= W_MIN) {
            add(a + (b - a) * ((W_MIN - a.w) / (b.w - a.w)));
        }
    }
    if rect[0] <= rect[2] {
        Some(rect)
    } else {
        ring.iter().any(|c| c.w > 0.0).then_some(FULL)
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The overlap of two rectangles, if it has area.
pub(crate) fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// The unit normal of a flat, convex polygon with area, wound like its
/// corners; else what is wrong with it.
pub(crate) fn flat_convex(corners: &[[f32; 3]]) -> Result<Vector3<f32>, String> {
    if corners.len() < 3 {
        return Err(format!(
            "has {} corners; it needs 3 or more",
            corners.len()
        ));
    }
    if corners.iter().flatten().any(|c| !c.is_finite()) {
        return Err("has a corner that isn't a finite point".to_string());
    }
    let polygon: Vec<Vector3<f32>> = corners.iter().map(|&p| v(p)).collect();
    // Newell's normal: twice the area, pointing the way the corners wind.
    let newell = (0..polygon.len()).fold(Vector3::new(0.0, 0.0, 0.0), |acc, i| {
        acc + polygon[i].cross(polygon[(i + 1) % polygon.len()])
    });
    if newell.magnitude() < 1e-6 {
        return Err("has no area".to_string());
    }
    let normal = newell.normalize();
    let center = polygon.iter().sum::<Vector3<f32>>() / polygon.len() as f32;
    if polygon
        .iter()
        .any(|p| normal.dot(p - center).abs() > TOLERANCE)
    {
        return Err("isn't flat".to_string());
    }
    if !polygon.iter().all(|&p| inside_edges(corners, normal, p)) {
        return Err("isn't convex".to_string());
    }
    Ok(normal)
}

/// Whether `p` is inside every edge of the convex `polygon` (wound about
/// `normal`), within the tolerance. Ignores distance from its plane.
pub(crate) fn inside_edges(polygon: &[[f32; 3]], normal: Vector3<f32>, p: Vector3<f32>) -> bool {
    (0..polygon.len()).all(|i| {
        let a = v(polygon[i]);
        let edge = v(polygon[(i + 1) % polygon.len()]) - a;
        edge.cross(p - a).dot(normal) >= -TOLERANCE * edge.magnitude()
    })
}

/// The box of a cell grown by the tolerance (every point `locate` accepts),
/// from the corners where its tolerance-offset planes meet. A far box closes
/// an open cell, so a corner on it means unbounded.
fn cell_bounds(planes: &[Plane]) -> Result<Aabb, &'static str> {
    const FAR: f64 = 1e7;
    let mut all: Vec<([f64; 3], f64)> = planes
        .iter()
        .map(|p| (p.n.map(f64::from), f64::from(p.d) + f64::from(TOLERANCE)))
        .collect();
    for axis in 0..3 {
        for sign in [1.0, -1.0] {
            let mut n = [0.0; 3];
            n[axis] = sign;
            all.push((n, FAR));
        }
    }
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let mut bounds = Aabb::empty();
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            for k in j + 1..all.len() {
                let ((ni, di), (nj, dj), (nk, dk)) = (all[i], all[j], all[k]);
                let (jk, ki, ij) = (cross(nj, nk), cross(nk, ni), cross(ni, nj));
                let det = dot(ni, jk);
                if det.abs() < 1e-9 {
                    continue;
                }
                let p: [f64; 3] =
                    std::array::from_fn(|c| -(di * jk[c] + dj * ki[c] + dk * ij[c]) / det);
                if !all.iter().all(|&(n, d)| dot(n, p) + d >= -1e-6) {
                    continue;
                }
                if p.iter().any(|c| c.abs() > FAR / 2.0) {
                    return Err("is unbounded: its planes don't close it");
                }
                bounds.extend(Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32));
            }
        }
    }
    if bounds.is_empty() {
        return Err("is empty: its planes enclose no point");
    }
    Ok(bounds)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An axis-aligned box cell.
    pub fn room(min: [f32; 3], max: [f32; 3]) -> Cell {
        let plane = |n: [f32; 3], d: f32| Plane { n, d };
        Cell {
            planes: vec![
                plane([1.0, 0.0, 0.0], -min[0]),
                plane([-1.0, 0.0, 0.0], max[0]),
                plane([0.0, 1.0, 0.0], -min[1]),
                plane([0.0, -1.0, 0.0], max[1]),
                plane([0.0, 0.0, 1.0], -min[2]),
                plane([0.0, 0.0, -1.0], max[2]),
            ],
        }
    }

    /// Both directions of a doorway: `polygon` lies on the shared face.
    pub fn door(a: u32, b: u32, polygon: Vec<[f32; 3]>) -> [Portal; 2] {
        let mut back = polygon.clone();
        back.reverse();
        [
            Portal {
                from: a,
                to: b,
                polygon,
            },
            Portal {
                from: b,
                to: a,
                polygon: back,
            },
        ]
    }

    /// A 1 × 2 doorway in the wall x = `x`, centred on z = 0.
    pub fn x_door(x: f32) -> Vec<[f32; 3]> {
        vec![[x, 0.0, -0.5], [x, 0.0, 0.5], [x, 2.0, 0.5], [x, 2.0, -0.5]]
    }

    /// Three 4 × 3 × 4 rooms along X (0..4, 4..8, 8..12), a doorway in
    /// each shared wall.
    pub fn three_rooms() -> Cells {
        let rooms = (0..3)
            .map(|i| {
                let x = 4.0 * i as f32;
                room([x, 0.0, -2.0], [x + 4.0, 3.0, 2.0])
            })
            .collect();
        let mut portals = Vec::new();
        portals.extend(door(0, 1, x_door(4.0)));
        portals.extend(door(1, 2, x_door(8.0)));
        Cells::new(CellsData {
            cells: rooms,
            portals,
            ..Default::default()
        })
        .unwrap()
    }

    /// An L: a corridor along X (cell 0, x 0..4, z 0..2), a corner (cell 1,
    /// x 4..6, z 0..2), and a leg along Z (cell 2, x 4..6, z 2..6).
    pub fn l_corridor() -> Cells {
        let cells = vec![
            room([0.0, 0.0, 0.0], [4.0, 3.0, 2.0]),
            room([4.0, 0.0, 0.0], [6.0, 3.0, 2.0]),
            room([4.0, 0.0, 2.0], [6.0, 3.0, 6.0]),
        ];
        let mut portals = Vec::new();
        portals.extend(door(
            0,
            1,
            vec![
                [4.0, 0.0, 0.0],
                [4.0, 0.0, 2.0],
                [4.0, 3.0, 2.0],
                [4.0, 3.0, 0.0],
            ],
        ));
        portals.extend(door(
            1,
            2,
            vec![
                [4.0, 0.0, 2.0],
                [6.0, 0.0, 2.0],
                [6.0, 3.0, 2.0],
                [4.0, 3.0, 2.0],
            ],
        ));
        Cells::new(CellsData {
            cells,
            portals,
            ..Default::default()
        })
        .unwrap()
    }

    fn p(x: f32, y: f32, z: f32) -> Vector3<f32> {
        Vector3::new(x, y, z)
    }

    #[test]
    fn locate_finds_the_room_and_ties_go_to_the_lowest_id() {
        let cells = three_rooms();
        assert_eq!(cells.locate(p(1.0, 1.0, 0.0)), Some(0));
        assert_eq!(cells.locate(p(6.0, 1.0, 1.0)), Some(1));
        assert_eq!(cells.locate(p(11.0, 2.0, -1.0)), Some(2));
        // On the wall between rooms 1 and 2, and within the tolerance of it.
        assert_eq!(cells.locate(p(8.0, 1.0, 0.0)), Some(1));
        assert_eq!(cells.locate(p(8.0 - 0.0005, 1.0, 0.0)), Some(1));
        assert_eq!(cells.locate(p(8.0005, 1.0, 0.0)), Some(1));
        assert_eq!(cells.locate(p(8.01, 1.0, 0.0)), Some(2));
        // Outside every room.
        assert_eq!(cells.locate(p(1.0, 5.0, 0.0)), None);
        assert_eq!(cells.locate(p(-0.01, 1.0, 0.0)), None);
        assert_eq!(cells.locate(p(f32::NAN, 1.0, 0.0)), None);
    }

    #[test]
    fn segment_passes_doorways_and_stops_at_walls() {
        let cells = three_rooms();
        // Straight down the doorways, room 0 to room 2.
        assert!(cells.segment(p(1.0, 1.0, 0.0), p(11.0, 1.0, 0.0)));
        assert!(cells.segment(p(11.0, 1.0, 0.0), p(1.0, 1.0, 0.0)));
        // Within one room.
        assert!(cells.segment(p(1.0, 1.0, -1.5), p(3.0, 2.5, 1.5)));
        // Through the wall beside the doorway.
        assert!(!cells.segment(p(1.0, 1.0, 1.5), p(6.0, 1.0, 1.5)));
        // Over the doorway's lintel (it is 2 high, the room 3).
        assert!(!cells.segment(p(1.0, 2.5, 0.0), p(6.0, 2.5, 0.0)));
        // An end outside every cell.
        assert!(!cells.segment(p(1.0, 1.0, 0.0), p(1.0, 5.0, 0.0)));
        assert!(!cells.segment(p(-1.0, 1.0, 0.0), p(1.0, 1.0, 0.0)));
    }

    #[test]
    fn segment_around_an_l_corner_is_blocked_and_down_each_leg_is_clear() {
        let cells = l_corridor();
        // Corridor start to the far end of the leg: cuts the inside corner.
        assert!(!cells.segment(p(0.5, 1.0, 1.0), p(5.0, 1.0, 5.5)));
        // From the corner both legs are clear.
        assert!(cells.segment(p(5.0, 1.0, 1.0), p(0.5, 1.0, 1.0)));
        assert!(cells.segment(p(5.0, 1.0, 1.0), p(5.0, 1.0, 5.5)));
        // Diagonally across the corner cell into the leg, via both portals.
        assert!(cells.segment(p(3.5, 1.0, 1.0), p(4.8, 1.0, 2.5)));
        // Through the corner where both portals meet: leaves by the first
        // portal, not back by its return.
        assert!(cells.segment(p(3.0, 1.0, 1.0), p(5.0, 1.0, 3.0)));
    }

    #[test]
    fn locate_accepts_the_tolerance_at_acute_corners() {
        // A prism |x| + |y| ≤ 1, 0 ≤ z ≤ 1: 1.2 mm past the x = 1 corner is
        // within 1 mm of both slanted planes.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let plane = |n: [f32; 3], d: f32| Plane { n, d };
        let prism = Cell {
            planes: vec![
                plane([-s, -s, 0.0], s),
                plane([-s, s, 0.0], s),
                plane([s, -s, 0.0], s),
                plane([s, s, 0.0], s),
                plane([0.0, 0.0, 1.0], 0.0),
                plane([0.0, 0.0, -1.0], 1.0),
            ],
        };
        let cells = Cells::new(CellsData {
            cells: vec![prism],
            portals: vec![],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cells.locate(p(1.0012, 0.0, 0.5)), Some(0));
        assert_eq!(cells.locate(p(1.002, 0.0, 0.5)), None);
    }

    #[test]
    fn far_from_the_origin_is_still_bounded() {
        let far = room([60_000.0, 0.0, 0.0], [60_004.0, 3.0, 4.0]);
        assert!(Cells::new(CellsData {
            cells: vec![far],
            portals: vec![],
            ..Default::default()
        })
        .is_ok());
    }

    #[test]
    fn segment_through_a_corner_where_four_rooms_meet() {
        // A 2 × 2 grid of 4 × 4 rooms, every shared face fully open.
        let at =
            |i: f32, j: f32| room([4.0 * i, 0.0, 4.0 * j], [4.0 * i + 4.0, 3.0, 4.0 * j + 4.0]);
        let x_face = |z: f32| {
            vec![
                [4.0, 0.0, z],
                [4.0, 0.0, z + 4.0],
                [4.0, 3.0, z + 4.0],
                [4.0, 3.0, z],
            ]
        };
        let z_face = |x: f32| {
            vec![
                [x, 0.0, 4.0],
                [x + 4.0, 0.0, 4.0],
                [x + 4.0, 3.0, 4.0],
                [x, 3.0, 4.0],
            ]
        };
        let mut portals = Vec::new();
        portals.extend(door(0, 1, x_face(0.0)));
        portals.extend(door(2, 3, x_face(4.0)));
        portals.extend(door(0, 2, z_face(0.0)));
        portals.extend(door(1, 3, z_face(4.0)));
        let cells = Cells::new(CellsData {
            cells: vec![at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)],
            portals,
            ..Default::default()
        })
        .unwrap();
        for off in [0.0, 0.0005] {
            assert!(
                cells.segment(p(2.0, 1.0, 2.0 + off), p(6.0, 1.0, 6.0)),
                "{off}"
            );
            assert!(
                cells.segment(p(6.0, 1.0, 6.0), p(2.0, 1.0, 2.0 + off)),
                "{off}"
            );
        }
    }

    #[test]
    fn segment_from_a_shared_wall_starts_in_either_room() {
        // 0.5 mm into room 1, on the wall room 0 wins `locate` ties for.
        let cells = three_rooms();
        assert_eq!(cells.locate(p(4.0005, 1.0, 1.5)), Some(0));
        assert!(cells.segment(p(4.0005, 1.0, 1.5), p(7.0, 1.0, 1.5)));
    }

    #[test]
    fn a_one_way_portal_only_lets_sight_through_one_way() {
        let mut data = three_rooms().data().clone();
        // Drop room 1 → room 0, keeping room 0 → room 1.
        data.portals
            .retain(|portal| !(portal.from == 1 && portal.to == 0));
        let cells = Cells::new(data).unwrap();
        assert!(cells.segment(p(1.0, 1.0, 0.0), p(6.0, 1.0, 0.0)));
        assert!(!cells.segment(p(6.0, 1.0, 0.0), p(1.0, 1.0, 0.0)));
    }

    /// The walk from `eye` looking at `target` (90° square view).
    fn walk(cells: &Cells, eye: [f32; 3], target: [f32; 3]) -> Walk {
        use cgmath::{perspective, Deg, Point3};
        let clip = perspective(Deg(90.0), 1.0, 0.1, 1000.0)
            * Matrix4::look_at_rh(Point3::from(eye), Point3::from(target), Vector3::unit_y());
        cells.visible(v(eye), &clip)
    }

    /// The cells seen from `eye` looking at `target`.
    fn seen(cells: &Cells, eye: [f32; 3], target: [f32; 3]) -> Option<Vec<bool>> {
        walk(cells, eye, target).cells
    }

    /// [`three_rooms`] with a 2 × 1 window into rooms 0 and 2 in the south
    /// wall (z = -2), listed both ways.
    fn windowed() -> Cells {
        let mut data = three_rooms().data().clone();
        for (room, x) in [(0, 1.0), (2, 9.0)] {
            let window = vec![
                [x, 1.0, -2.0],
                [x + 2.0, 1.0, -2.0],
                [x + 2.0, 2.0, -2.0],
                [x, 2.0, -2.0],
            ];
            data.portals.extend(door(OUTSIDE, room, window));
        }
        Cells::new(data).unwrap()
    }

    #[test]
    fn an_outside_eye_sees_a_room_only_through_a_facing_window() {
        let cells = windowed();
        // In front of room 0's window: room 2's is out of view, and the
        // doorway on to room 1 is out of line.
        let front = walk(&cells, [2.0, 1.5, -6.0], [2.0, 1.5, 0.0]);
        assert_eq!(front.cells, Some(vec![true, false, false]));
        assert!(front.outside);
        assert_eq!((front.portals, front.cut), (1, 0));
        // Further back both windows show; room 1 has none.
        assert_eq!(
            seen(&cells, [6.0, 1.5, -10.0], [6.0, 1.5, 0.0]),
            Some(vec![true, false, true])
        );
        // Behind the building the windows face away; turned round, they are
        // out of view.
        assert_eq!(
            seen(&cells, [6.0, 1.5, 10.0], [6.0, 1.5, 0.0]),
            Some(vec![false, false, false])
        );
        assert_eq!(
            seen(&cells, [2.0, 1.5, -6.0], [2.0, 1.5, -20.0]),
            Some(vec![false, false, false])
        );
        // On the facade's plane, past its end and facing away: the windows
        // are edge-on behind the eye.
        assert_eq!(
            seen(&cells, [-10.0, 1.5, -2.0], [-20.0, 1.5, -2.0]),
            Some(vec![false, false, false])
        );
    }

    #[test]
    fn an_outside_eye_walks_on_through_the_rooms_beyond() {
        // Through room 0's window, its doorway into room 1 (which has no
        // window).
        let cells = windowed();
        let through = walk(&cells, [-1.0, 1.5, -5.0], [4.0, 1.5, 0.0]);
        assert_eq!(through.cells, Some(vec![true, true, true]));
        assert!(through.outside);
    }

    #[test]
    fn without_exterior_portals_an_outside_eye_draws_everything() {
        let cells = three_rooms();
        let outside = walk(&cells, [2.0, 1.5, -6.0], [2.0, 1.5, 0.0]);
        assert_eq!(outside.cells, None);
        assert!(!outside.outside);
    }

    #[test]
    fn inside_the_walk_ignores_exterior_portals() {
        // Facing the window from inside room 0: the way out stops the walk.
        let (plain, windowed) = (three_rooms(), windowed());
        for (eye, target) in [
            ([2.0, 1.5, 0.0], [2.0, 1.5, -10.0]),
            ([1.0, 1.5, 0.0], [12.0, 1.5, 0.0]),
            ([6.0, 1.5, 1.5], [12.0, 1.5, -2.0]),
        ] {
            let walked = walk(&windowed, eye, target);
            assert!(!walked.outside);
            assert_eq!(walked, walk(&plain, eye, target));
        }
        // Sight lines stay inside the cells.
        assert!(!windowed.segment(p(2.0, 1.5, 0.0), p(2.0, 1.5, -6.0)));
        assert!(!windowed.segment(p(2.0, 1.5, -6.0), p(2.0, 1.5, 0.0)));
    }

    #[test]
    fn a_portal_under_the_minimum_size_ends_the_walk() {
        // From room 0 the near doorway fills a third of the view's height,
        // the far one a seventh.
        let cells = three_rooms().with_min_portal(0.2).unwrap();
        let near = walk(&cells, [1.0, 1.5, 0.0], [12.0, 1.5, 0.0]);
        assert_eq!(near.cells, Some(vec![true, true, false]));
        assert_eq!((near.portals, near.cut), (1, 1));
        // From far down the street both windows are specks.
        let far = [6.0, 1.5, -200.0];
        let distant = walk(&windowed().with_min_portal(0.01).unwrap(), far, [6.0, 1.5, 0.0]);
        assert_eq!(distant.cells, Some(vec![false, false, false]));
        assert_eq!((distant.portals, distant.cut), (0, 2));
        assert_eq!(
            seen(&windowed(), far, [6.0, 1.5, 0.0]),
            Some(vec![true, false, true])
        );
    }

    #[test]
    fn make_checks_exterior_portals_and_the_minimum_size() {
        let mut data = three_rooms().data().clone();
        let window = vec![
            [1.0, 1.0, -2.0],
            [3.0, 1.0, -2.0],
            [3.0, 2.0, -2.0],
            [1.0, 2.0, -2.0],
        ];
        let with = |from, to| {
            let mut data = data.clone();
            data.portals = vec![Portal {
                from,
                to,
                polygon: window.clone(),
            }];
            Cells::new(data)
        };
        assert!(with(OUTSIDE, 0).is_ok() && with(0, OUTSIDE).is_ok());
        assert_eq!(
            with(OUTSIDE, 1).unwrap_err(),
            "portal 0 (outside → 1) isn't on a face of cell 1"
        );
        assert_eq!(
            with(OUTSIDE, OUTSIDE).unwrap_err(),
            "portal 0 (outside → outside) leads back to where it starts"
        );
        for bad in [-0.1, 1.5, f32::NAN] {
            assert!(three_rooms().with_min_portal(bad).is_err(), "{bad}");
        }
        // Both round-trip; a zero minimum isn't written.
        data.min_portal = 0.05;
        data.portals.extend(door(OUTSIDE, 0, window));
        let cells = Cells::new(data).unwrap();
        let back: Cells = serde_json::from_str(&serde_json::to_string(&cells).unwrap()).unwrap();
        assert_eq!(back, cells);
        let plain = serde_json::to_string(&three_rooms()).unwrap();
        assert!(!plain.contains("min_portal"));
    }

    #[test]
    fn each_eye_starts_outside_or_in_its_own_cell() {
        let cells = windowed();
        // Eyes 3.5 m apart facing the wall: only the left one sees room 0's
        // window, and room 1's doorway through it.
        assert_eq!(
            seen(&cells, [2.0, 1.5, -3.0], [2.0, 1.5, 0.0]),
            Some(vec![true, true, false])
        );
        assert_eq!(
            seen(&cells, [5.5, 1.5, -3.0], [5.5, 1.5, 0.0]),
            Some(vec![false, false, false])
        );
        // Straddling the window: one eye walks from room 0, the other in
        // through the window.
        let inside = walk(&cells, [2.0, 1.5, -1.99], [2.0, 1.5, 4.0]);
        let outside = walk(&cells, [2.0, 1.5, -2.01], [2.0, 1.5, 4.0]);
        assert!(!inside.outside && outside.outside);
        assert_eq!(inside.cells, Some(vec![true, true, false]));
        assert_eq!(outside.cells, inside.cells);
    }

    #[test]
    fn the_walk_sees_through_aligned_doorways_only() {
        let cells = three_rooms();
        let all = Some(vec![true, true, true]);
        assert_eq!(seen(&cells, [1.0, 1.5, 0.0], [12.0, 1.5, 0.0]), all);
        // Beside the doorway the next one is out of line: room 2 is hidden.
        assert_eq!(
            seen(&cells, [1.0, 1.5, 1.5], [12.0, 1.5, 1.5]),
            Some(vec![true, true, false])
        );
        // Facing away, or at a side wall with doorways off to the sides.
        assert_eq!(
            seen(&cells, [2.0, 1.5, 0.0], [-10.0, 1.5, 0.0]),
            Some(vec![true, false, false])
        );
        assert_eq!(
            seen(&cells, [6.0, 1.5, 0.0], [6.0, 1.5, 10.0]),
            Some(vec![false, true, false])
        );
        // Standing in a doorway (on its plane) sees through it.
        assert_eq!(seen(&cells, [4.0, 1.0, 0.0], [12.0, 1.0, 0.0]), all);
        // Outside every cell: draw everything.
        assert_eq!(seen(&cells, [1.0, 5.0, 0.0], [12.0, 5.0, 0.0]), None);
    }

    #[test]
    fn an_l_corner_hides_the_far_leg_until_the_corner() {
        // Corridor 0 (x 0..4, z 0..2) → corner 1 (x 4..6) through a door at
        // z 0..1; corner → leg 2 (z 2..6) through a door at x 5..6.
        let cells = Cells::new(CellsData {
            cells: vec![
                room([0.0, 0.0, 0.0], [4.0, 3.0, 2.0]),
                room([4.0, 0.0, 0.0], [6.0, 3.0, 2.0]),
                room([4.0, 0.0, 2.0], [6.0, 3.0, 6.0]),
            ],
            portals: [
                door(
                    0,
                    1,
                    vec![
                        [4.0, 0.0, 0.0],
                        [4.0, 0.0, 1.0],
                        [4.0, 2.0, 1.0],
                        [4.0, 2.0, 0.0],
                    ],
                ),
                door(
                    1,
                    2,
                    vec![
                        [5.0, 0.0, 2.0],
                        [6.0, 0.0, 2.0],
                        [6.0, 2.0, 2.0],
                        [5.0, 2.0, 2.0],
                    ],
                ),
            ]
            .concat(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            seen(&cells, [0.5, 1.0, 0.5], [6.0, 1.0, 0.5]),
            Some(vec![true, true, false])
        );
        assert_eq!(
            seen(&cells, [4.5, 1.0, 0.5], [5.5, 1.0, 6.0]),
            Some(vec![false, true, true])
        );
    }

    #[test]
    fn a_cell_reached_again_through_a_wider_view_is_walked_again() {
        // Two doorways from room 0 into room 1, and room 2 beyond only lined
        // up with the second. The walk takes the first doorway first (last
        // listed), reaching room 1 with a view that misses room 2's door.
        let x_door = |x: f32, z: f32| {
            vec![
                [x, 0.0, z - 0.3],
                [x, 0.0, z + 0.3],
                [x, 2.0, z + 0.3],
                [x, 2.0, z - 0.3],
            ]
        };
        let rooms = (0..3)
            .map(|i| {
                room(
                    [4.0 * i as f32, 0.0, -2.0],
                    [4.0 * i as f32 + 4.0, 3.0, 2.0],
                )
            })
            .collect();
        let cells = Cells::new(CellsData {
            cells: rooms,
            portals: [
                door(0, 1, x_door(4.0, 1.5)),
                door(0, 1, x_door(4.0, -1.5)),
                door(1, 2, x_door(8.0, 1.5)),
            ]
            .concat(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            seen(&cells, [1.0, 1.0, 1.5], [12.0, 1.0, 1.5]),
            Some(vec![true, true, true])
        );
    }

    #[test]
    fn each_eye_walks_from_its_own_cell() {
        // Eyes 1.5 m apart, both facing +X: only the one in line sees room 2.
        let cells = three_rooms();
        assert_eq!(
            seen(&cells, [1.0, 1.5, 0.0], [12.0, 1.5, 0.0]).unwrap()[2],
            true
        );
        assert_eq!(
            seen(&cells, [1.0, 1.5, 1.5], [12.0, 1.5, 1.5]).unwrap()[2],
            false
        );
        // Eyes straddling a doorway: each starts in its own room.
        assert_eq!(
            seen(&cells, [3.97, 1.0, 0.0], [3.97, 1.0, 10.0]),
            Some(vec![true, true, false])
        );
        assert_eq!(
            seen(&cells, [4.03, 1.0, 0.0], [4.03, 1.0, 10.0]),
            Some(vec![true, true, false])
        );
        assert_eq!(
            seen(&cells, [3.0, 1.0, 1.5], [3.0, 1.0, 10.0]).unwrap()[1],
            false
        );
    }

    #[test]
    fn an_eye_on_a_shared_wall_sees_its_own_room() {
        // Rooms 0 and 1 with no portal between them: an eye 0.5 mm into room
        // 1 is within room 0's tolerance too, and sees both.
        let cells = Cells::new(CellsData {
            cells: vec![
                room([0.0, 0.0, -2.0], [4.0, 3.0, 2.0]),
                room([4.0, 0.0, -2.0], [8.0, 3.0, 2.0]),
            ],
            portals: vec![],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            seen(&cells, [4.0005, 1.0, 0.0], [8.0, 1.0, 0.0]),
            Some(vec![true, true])
        );
    }

    #[test]
    fn a_portal_grazing_the_eye_passes_the_whole_view() {
        // A clip matrix whose w is 1e-6 at every corner: in front of the eye,
        // too close to divide by.
        let polygon = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut clip = Matrix4::from_scale(0.0);
        clip.w.w = 1e-6;
        assert_eq!(project(&clip, &polygon), Some(FULL));
        clip.w.w = -1.0;
        assert_eq!(project(&clip, &polygon), None);
    }

    #[test]
    fn make_rejects_bad_cells_and_portals() {
        let err = |data: CellsData| Cells::new(data).unwrap_err();
        let unit = || room([0.0; 3], [1.0; 3]);
        let mut open = unit();
        open.planes.pop();
        assert_eq!(
            err(CellsData {
                cells: vec![open],
                portals: vec![],
                ..Default::default()
            }),
            "cell 0 is unbounded: its planes don't close it"
        );
        let mut empty = unit();
        empty.planes[0].d = -2.0; // x ≥ 2 and x ≤ 1
        assert_eq!(
            err(CellsData {
                cells: vec![empty],
                portals: vec![],
                ..Default::default()
            }),
            "cell 0 is empty: its planes enclose no point"
        );
        let mut zero = unit();
        zero.planes[0].n = [0.0; 3];
        assert!(err(CellsData {
            cells: vec![zero],
            portals: vec![],
            ..Default::default()
        })
        .contains("zero or non-finite normal"));

        let two = || vec![unit(), room([1.0, 0.0, 0.0], [2.0, 1.0, 1.0])];
        let face = vec![
            [1.0, 0.2, 0.2],
            [1.0, 0.2, 0.8],
            [1.0, 0.8, 0.8],
            [1.0, 0.8, 0.2],
        ];
        let portal = |from, to, polygon: Vec<[f32; 3]>| CellsData {
            cells: two(),
            portals: vec![Portal { from, to, polygon }],
            ..Default::default()
        };
        assert!(Cells::new(portal(0, 1, face.clone())).is_ok());
        assert_eq!(
            err(portal(0, 2, face.clone())),
            "portal 0 (0 → 2) names a cell that doesn't exist (there are 2)"
        );
        assert_eq!(
            err(portal(0, 0, face.clone())),
            "portal 0 (0 → 0) leads back to where it starts"
        );
        assert!(err(portal(0, 1, face[..2].to_vec())).contains("it needs 3 or more"));
        // Off the face: the plane x = 0.5 cuts through cell 0.
        let inside: Vec<[f32; 3]> = face.iter().map(|&[_, y, z]| [0.5, y, z]).collect();
        assert_eq!(
            err(portal(0, 1, inside)),
            "portal 0 (0 → 1) isn't on a face of cell 0"
        );
        // On cell 0's face, but cell 1 starts 1 m further on.
        let gap = CellsData {
            cells: vec![unit(), room([2.0, 0.0, 0.0], [3.0, 1.0, 1.0])],
            portals: vec![Portal {
                from: 0,
                to: 1,
                polygon: face.clone(),
            }],
            ..Default::default()
        };
        assert_eq!(err(gap), "portal 0 (0 → 1) isn't on a face of cell 1");
        // On the face's plane but past the cell's edge.
        let past: Vec<[f32; 3]> = face.iter().map(|&[x, y, z]| [x, y + 0.5, z]).collect();
        assert!(err(portal(0, 1, past)).contains("isn't on a face"));
        let mut bent = face.clone();
        bent[2][0] = 1.1;
        assert_eq!(err(portal(0, 1, bent)), "portal 0 (0 → 1) isn't flat");
        let dart = vec![
            [1.0, 0.2, 0.2],
            [1.0, 0.4, 0.5],
            [1.0, 0.2, 0.8],
            [1.0, 0.8, 0.5],
        ];
        assert_eq!(err(portal(0, 1, dart)), "portal 0 (0 → 1) isn't convex");
        let line = vec![[1.0, 0.2, 0.2], [1.0, 0.5, 0.5], [1.0, 0.8, 0.8]];
        assert_eq!(err(portal(0, 1, line)), "portal 0 (0 → 1) has no area");
    }

    #[test]
    fn make_normalizes_planes_and_round_trips_through_serde() {
        let mut cell = room([0.0; 3], [1.0; 3]);
        cell.planes[0] = Plane {
            n: [2.0, 0.0, 0.0],
            d: -1.0,
        };
        let cells = Cells::new(CellsData {
            cells: vec![cell],
            portals: vec![],
            ..Default::default()
        })
        .unwrap();
        // 2x - 1 ≥ 0 is x ≥ 0.5.
        assert_eq!(
            cells.data().cells[0].planes[0],
            Plane {
                n: [1.0, 0.0, 0.0],
                d: -0.5
            }
        );
        assert_eq!(cells.locate(p(0.25, 0.5, 0.5)), None);
        let json = serde_json::to_string(&cells).unwrap();
        let back: Cells = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cells);
        // Deserializing validates.
        let bad = json.replace("-0.5", "-5.0");
        assert!(serde_json::from_str::<Cells>(&bad).is_err());
    }
}
