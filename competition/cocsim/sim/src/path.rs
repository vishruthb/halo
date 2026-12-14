//! Ground movement on a half-tile grid. Solid building bases block; walls are passable at a cost, which is how a
//! troop decides between walking around and breaking through. Costs are computed backwards from a target's attack
//! positions (a flow field), so every troop heading for the same building at the same range shares one search.

use crate::geom::{Pos, Rect};
use crate::layout::GRID;
use crate::rules::{self, TILE};

pub const CELL: i64 = TILE / 2;
pub const SIDE: usize = ((GRID + 2 * rules::MAP_BORDER_TILES) * 2) as usize;
const ORIGIN: i64 = -rules::MAP_BORDER_TILES * TILE;
pub const UNREACHABLE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terrain {
    Open,
    Blocked,
    /// A standing wall; the index is its building index.
    Wall(usize),
}

/// How a route treats standing walls: walked through (jumpers), crossed at a cost (attackers, who break them: the
/// grid's cost, or a unit's own per wall cell, rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST), or never entered (units
/// chasing other units, which do not break walls).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Walls {
    Ignore,
    Cost,
    CostOf(u32),
    Block,
}

impl Walls {
    pub fn of(ignore_walls: bool) -> Self {
        if ignore_walls {
            Walls::Ignore
        } else {
            Walls::Cost
        }
    }

    /// Crossing a one-tile wall costs `wall_cost` (the unit of rules::STEP_COST), as Grid::new reads its cost.
    pub fn costing(wall_cost: u32) -> Self {
        Walls::CostOf(wall_cost / 2)
    }

    pub fn ignored(self) -> bool {
        self == Walls::Ignore
    }
}

#[derive(Clone)]
pub struct Grid {
    cells: Vec<Terrain>,
    /// Extra cost of stepping into one half-tile wall cell.
    wall_cell_cost: u32,
    /// Bumped whenever terrain changes, so cached fields know they are stale.
    pub version: u64,
}

pub fn cell_of(p: Pos) -> usize {
    let c = |v: i64| ((v - ORIGIN).div_euclid(CELL)).clamp(0, SIDE as i64 - 1) as usize;
    c(p.y) * SIDE + c(p.x)
}

/// Cells whose closed square holds `p`: one inside a cell, two on the edge between two, four on a corner (where every
/// building's centre lies). Off the grid, the edge cells.
pub fn cells_at(p: Pos) -> impl Iterator<Item = usize> {
    let axis = |v: i64| {
        let q = v - ORIGIN;
        let c = q.div_euclid(CELL);
        let lo = if q.rem_euclid(CELL) == 0 { c - 1 } else { c };
        let fit = |c: i64| c.clamp(0, SIDE as i64 - 1) as usize;
        (fit(lo), fit(c))
    };
    let ((x0, x1), (y0, y1)) = (axis(p.x), axis(p.y));
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| y * SIDE + x))
}

/// Where a route to a unit standing at `p` leads, as an index: the centre of the cell holding `p`, or, for `p` on a
/// border between cells, that border's point on the line through the cell centres (a corner: the corner). Units
/// chasing a unit reroute when it moves to another spot. A border point keeps its place under a turned base, where
/// [`cell_of`] would move it half a cell right and down (rules ROUTE_START_ON_A_BORDER).
pub fn spot_of(p: Pos) -> usize {
    let k = |v: i64| {
        let q = (v - ORIGIN).clamp(0, SIDE as i64 * CELL);
        (2 * q.div_euclid(CELL) + i64::from(q.rem_euclid(CELL) != 0)) as usize
    };
    k(p.y) * (2 * SIDE + 1) + k(p.x)
}

/// The point a spot ([`spot_of`]) stands for.
pub fn spot_center(spot: usize) -> Pos {
    let (x, y) = ((spot % (2 * SIDE + 1)) as i64, (spot / (2 * SIDE + 1)) as i64);
    Pos { x: ORIGIN + x * CELL / 2, y: ORIGIN + y * CELL / 2 }
}

/// The cell a unit at `p` follows `field` from: of the cells holding `p` (see [`cells_at`]), the one lowest on the
/// field, so a unit on a border between cells sets off on whichever side leads on; of those equally low, the one
/// nearest `toward`, the route's goal point (rules ROUTE_TIES_TOWARD_GOAL). [`cell_of`] alone would take the cell right
/// of and below a border, which turns with a turned base into a different choice (rules ROUTE_START_ON_A_BORDER).
pub fn start_cell(p: Pos, field: &[u32], toward: Pos) -> usize {
    cells_at(p).min_by_key(|&c| (field[c], crate::geom::dist2(center_of(c), toward), c)).expect("a point is in at least one cell")
}

pub fn center_of(cell: usize) -> Pos {
    let (x, y) = ((cell % SIDE) as i64, (cell / SIDE) as i64);
    Pos { x: ORIGIN + x * CELL + CELL / 2, y: ORIGIN + y * CELL + CELL / 2 }
}

/// Cells whose centre lies inside the rectangle.
fn cells_in(r: &Rect) -> impl Iterator<Item = usize> {
    // First and one-past-last cell index whose centre falls in [lo, hi).
    let span = |lo: i64, hi: i64| {
        let first = |v: i64| (v - ORIGIN - CELL / 2 + CELL - 1).div_euclid(CELL).clamp(0, SIDE as i64) as usize;
        first(lo)..first(hi)
    };
    let (xs, ys) = (span(r.x0, r.x1), span(r.y0, r.y1));
    ys.flat_map(move |y| xs.clone().map(move |x| y * SIDE + x))
}

/// Cells whose centre lies within `reach` of the rectangle: where a unit with that reach can attack it from (the goal
/// cells of [`Grid::field_with`] for it, those of them that are open).
pub fn cells_within(r: &Rect, reach: i64) -> impl Iterator<Item = usize> {
    let grown = Rect { x0: r.x0 - reach, y0: r.y0 - reach, x1: r.x1 + reach + 1, y1: r.y1 + reach + 1 };
    let r = *r;
    cells_in(&grown).filter(move |&c| r.dist2_to(center_of(c)) <= reach * reach)
}

impl Grid {
    /// `wall_cost`: extra path cost of crossing a one-tile wall, in the same units as [`rules::STEP_COST`].
    pub fn new(wall_cost: u32) -> Self {
        Grid { cells: vec![Terrain::Open; SIDE * SIDE], wall_cell_cost: wall_cost / 2, version: 0 }
    }

    pub fn place(&mut self, solid: &Rect, terrain: Terrain) {
        for c in cells_in(solid) {
            self.cells[c] = terrain;
        }
        self.version += 1;
    }

    pub fn clear(&mut self, solid: &Rect) {
        self.place(solid, Terrain::Open);
    }

    pub fn at(&self, cell: usize) -> Terrain {
        self.cells[cell]
    }

    /// Cost of stepping into `cell`, or None if it cannot be entered.
    fn enter(&self, cell: usize, walls: Walls) -> Option<u32> {
        match (self.cells[cell], walls) {
            (Terrain::Open, _) => Some(0),
            (Terrain::Blocked, _) | (Terrain::Wall(_), Walls::Block) => None,
            (Terrain::Wall(_), Walls::Ignore) => Some(0),
            (Terrain::Wall(_), Walls::Cost) => Some(self.wall_cell_cost),
            (Terrain::Wall(_), Walls::CostOf(c)) => Some(c),
        }
    }

    /// Neighbours with the step cost between centres. A diagonal needs both orthogonal cells open, so troops do not
    /// slip between two diagonal walls or around a building corner.
    fn neighbours(&self, cell: usize) -> impl Iterator<Item = (usize, u32)> + '_ {
        let (x, y) = ((cell % SIDE) as i64, (cell / SIDE) as i64);
        const DIRS: [(i64, i64, u32); 8] = [
            (1, 0, rules::STEP_COST),
            (-1, 0, rules::STEP_COST),
            (0, 1, rules::STEP_COST),
            (0, -1, rules::STEP_COST),
            (1, 1, rules::DIAGONAL_COST),
            (1, -1, rules::DIAGONAL_COST),
            (-1, 1, rules::DIAGONAL_COST),
            (-1, -1, rules::DIAGONAL_COST),
        ];
        let side = SIDE as i64;
        let open = move |x: i64, y: i64| self.cells[(y * side + x) as usize] == Terrain::Open;
        DIRS.iter().filter_map(move |&(dx, dy, cost)| {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= side || ny >= side {
                return None;
            }
            if dx != 0 && dy != 0 && !(open(x + dx, y) && open(x, y + dy)) {
                return None;
            }
            Some(((ny * side + nx) as usize, cost))
        })
    }

    /// Cheapest cost from every cell to any open cell satisfying `goal`.
    pub fn field(&self, goal: impl Fn(Pos) -> bool, ignore_walls: bool) -> Vec<u32> {
        self.field_with(goal, Walls::of(ignore_walls))
    }

    /// Dijkstra over the half-tile grid with a bucket queue (Dial's algorithm): every step costs a small integer
    /// (at most a diagonal plus one wall cell), so distances pending at any moment span fewer than `buckets` values
    /// and the buckets form a ring. The costs are the unique shortest distances, the same as a binary heap gives.
    pub fn field_with(&self, goal: impl Fn(Pos) -> bool, walls: Walls) -> Vec<u32> {
        let mut cost = vec![UNREACHABLE; SIDE * SIDE];
        let longest = rules::STEP_COST.max(rules::DIAGONAL_COST)
            + match walls {
                Walls::Cost => self.wall_cell_cost,
                Walls::CostOf(c) => c,
                Walls::Ignore | Walls::Block => 0,
            };
        let buckets = (longest as usize + 1).next_power_of_two();
        let mask = buckets - 1;
        let mut ring: Vec<Vec<usize>> = vec![Vec::new(); buckets];
        let mut pending = 0usize;
        for (c, slot) in cost.iter_mut().enumerate() {
            if self.cells[c] == Terrain::Open && goal(center_of(c)) {
                *slot = 0;
                ring[0].push(c);
                pending += 1;
            }
        }
        let mut d: u32 = 0;
        while pending > 0 {
            let at = d as usize & mask;
            while let Some(u) = ring[at].pop() {
                pending -= 1;
                // An entry left behind when a shorter way to u was found later.
                if cost[u] != d {
                    continue;
                }
                // Walking from v into u costs the step plus u's entry cost.
                let Some(enter_u) = self.enter(u, walls) else { continue };
                for (v, step) in self.neighbours(u) {
                    if self.enter(v, walls).is_none() {
                        continue;
                    }
                    let nd = d + step + enter_u;
                    if nd < cost[v] {
                        cost[v] = nd;
                        ring[nd as usize & mask].push(v);
                        pending += 1;
                    }
                }
            }
            d += 1;
        }
        cost
    }

    /// The open cell a unit at `p` steps to before following `field`: the open cell whose centre is nearest `p`, so
    /// the cell holding `p` when that is open; a unit standing inside a building, such as a Clan Castle troop or a
    /// builder at its hut's centre, steps out to the nearest open cell. Of open cells equally near (those holding a
    /// point on a border, or around a building's centre) the one lowest on the field, then the one nearest `toward`,
    /// the route's goal point (rules ROUTE_START_ON_A_BORDER, ROUTE_TIES_TOWARD_GOAL).
    pub fn nearest_open(&self, p: Pos, field: &[u32], toward: Pos) -> Option<usize> {
        let c0 = cell_of(p);
        let (x, y) = ((c0 % SIDE) as i64, (c0 / SIDE) as i64);
        let side = SIDE as i64;
        let mut best: Option<(i64, u32, i64, usize)> = None;
        for r in 0..side {
            // A cell r rings out has its centre at least (r - 1/2) cells from `p` along one axis.
            if best.is_some_and(|(d, ..)| (2 * r - 1) * (2 * r - 1) * CELL * CELL > 4 * d) {
                break;
            }
            let ring = (-r..=r).flat_map(|dx| (-r..=r).map(move |dy| (dx, dy))).filter(|&(dx, dy)| dx.abs() == r || dy.abs() == r);
            for (dx, dy) in ring {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= side || ny >= side || self.cells[(ny * side + nx) as usize] != Terrain::Open {
                    continue;
                }
                let c = (ny * side + nx) as usize;
                let key = (crate::geom::dist2(p, center_of(c)), field[c], crate::geom::dist2(center_of(c), toward), c);
                if best.is_none_or(|b| key < b) {
                    best = Some(key);
                }
            }
        }
        best.map(|(.., c)| c)
    }

    /// Whether a troop can walk the straight segment without touching a blocked (or, unless jumping, wall) cell. A
    /// sample on a border between cells touches every cell there: a line through a corner needs all four open, as a
    /// diagonal step does (rules ROUTE_START_ON_A_BORDER).
    pub fn clear_line(&self, a: Pos, b: Pos, ignore_walls: bool) -> bool {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        // Four samples a cell, at most as many as cross the whole grid (a safety net for far-off points).
        let samples = (dx.abs().max(dy.abs()) / (CELL / 4)).clamp(1, 8 * SIDE as i64);
        (0..=samples).all(|k| {
            let p = Pos { x: a.x + dx * k / samples, y: a.y + dy * k / samples };
            cells_at(p).all(|c| match self.cells[c] {
                Terrain::Open => true,
                Terrain::Wall(_) => ignore_walls,
                Terrain::Blocked => false,
            })
        })
    }

    /// Drop route cells the troop can skip by walking straight, so open ground is crossed in straight lines.
    pub fn smooth(&self, from: Pos, cells: &[usize], ignore_walls: bool) -> Vec<usize> {
        let mut kept = Vec::new();
        let mut anchor = from;
        for k in 1..cells.len() {
            if !self.clear_line(anchor, center_of(cells[k]), ignore_walls) {
                kept.push(cells[k - 1]);
                anchor = center_of(cells[k - 1]);
            }
        }
        kept.extend(cells.last());
        kept
    }

    /// Cells from `start` (exclusive) down the field to a goal cell. Empty if `start` is a goal or unreachable. Of
    /// equally cheap next cells it takes the one whose centre is nearest `toward` (the field's goal point), then the
    /// one nearest `from` (where the unit stands), then the first in grid order (rules ROUTE_TIES_TOWARD_GOAL).
    pub fn descend(&self, field: &[u32], start: usize, ignore_walls: bool, from: Pos, toward: Pos) -> Vec<usize> {
        self.descend_with(field, start, Walls::of(ignore_walls), from, toward)
    }

    pub fn descend_with(&self, field: &[u32], start: usize, walls: Walls, from: Pos, toward: Pos) -> Vec<usize> {
        let mut path = Vec::new();
        let mut at = start;
        while field[at] != 0 && field[at] != UNREACHABLE {
            let next = self
                .neighbours(at)
                .filter_map(|(v, step)| {
                    let cost = field[v].checked_add(step + self.enter(v, walls)?)?;
                    Some((cost, crate::geom::dist2(center_of(v), toward), crate::geom::dist2(center_of(v), from), v))
                })
                .min();
            match next {
                Some((_, _, _, v)) if field[v] < field[at] => {
                    path.push(v);
                    at = v;
                }
                _ => break,
            }
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    /// The plain binary-heap Dijkstra the bucket queue replaced.
    fn heap_field(g: &Grid, goal: impl Fn(Pos) -> bool, walls: Walls) -> Vec<u32> {
        let mut cost = vec![UNREACHABLE; SIDE * SIDE];
        let mut heap = BinaryHeap::new();
        for (c, slot) in cost.iter_mut().enumerate() {
            if g.cells[c] == Terrain::Open && goal(center_of(c)) {
                *slot = 0;
                heap.push(Reverse((0u32, c)));
            }
        }
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > cost[u] {
                continue;
            }
            let Some(enter_u) = g.enter(u, walls) else { continue };
            for (v, step) in g.neighbours(u) {
                if g.enter(v, walls).is_some() && d + step + enter_u < cost[v] {
                    cost[v] = d + step + enter_u;
                    heap.push(Reverse((cost[v], v)));
                }
            }
        }
        cost
    }

    /// The bucket queue gives the heap's costs on a grid of buildings and wall rings, for every wall handling.
    #[test]
    fn bucket_field_matches_the_heap() {
        let mut g = Grid::new(1000);
        let tile = |x: i64, y: i64, w: i64| Rect { x0: x * TILE, y0: y * TILE, x1: (x + w) * TILE, y1: (y + w) * TILE };
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as i64
        };
        for k in 0..60 {
            let (x, y) = (next() % 44, next() % 44);
            g.place(&tile(x, y, 1 + next() % 3), Terrain::Blocked);
            g.place(&tile(next() % 44, next() % 44, 1), Terrain::Wall(k));
        }
        for x in 10..30 {
            g.place(&tile(x, 10, 1), Terrain::Wall(100 + x as usize));
            g.place(&tile(x, 30, 1), Terrain::Wall(200 + x as usize));
        }
        let target = tile(20, 20, 3);
        for walls in [Walls::Cost, Walls::costing(64), Walls::Ignore, Walls::Block] {
            for reach in [CELL / 2, 3 * TILE] {
                let goal = |p: Pos| target.dist2_to(p) <= reach * reach;
                assert_eq!(g.field_with(goal, walls), heap_field(&g, goal, walls), "{walls:?} reach {reach}");
            }
        }
    }
}
