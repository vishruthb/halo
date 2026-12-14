//! Integer geometry in position units.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Pos {
    pub x: i64,
    pub y: i64,
}

pub fn isqrt(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut r = (n as f64).sqrt() as i64;
    while r * r > n {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

pub fn dist2(a: Pos, b: Pos) -> i64 {
    (a.x - b.x).pow(2) + (a.y - b.y).pow(2)
}

/// Axis-aligned square region, edges inclusive.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl Rect {
    pub fn center(&self) -> Pos {
        Pos { x: (self.x0 + self.x1) / 2, y: (self.y0 + self.y1) / 2 }
    }

    /// Squared distance from a point to the nearest point of the rectangle (0 inside).
    pub fn dist2_to(&self, p: Pos) -> i64 {
        let dx = (self.x0 - p.x).max(0).max(p.x - self.x1);
        let dy = (self.y0 - p.y).max(0).max(p.y - self.y1);
        dx * dx + dy * dy
    }
}

/// Move `from` toward `to` by at most `step` units; returns the new position.
pub fn step_toward(from: Pos, to: Pos, step: i64) -> Pos {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let d = isqrt(dx * dx + dy * dy);
    if d <= step {
        return to;
    }
    Pos { x: from.x + div_round(dx * step, d), y: from.y + div_round(dy * step, d) }
}

/// Integer division rounding half away from zero; truncation would bias every step short of the troop's speed.
fn div_round(n: i64, d: i64) -> i64 {
    if n >= 0 {
        (n + d / 2) / d
    } else {
        -((-n + d / 2) / d)
    }
}
