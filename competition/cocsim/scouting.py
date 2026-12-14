"""What an attacker sees of a base (coceval's observe), where it may drop units (cocsim's plan::DeployZone) and the
grid symmetries coceval turns bases by (eval::Sym)."""

import math

GRID = 44
BORDER = 3
RED_ZONE = 1.0
CELL = 0.5
SIDE = int((GRID + 2 * BORDER) / CELL)
HERO_BANNER_TILES = 2
# The eight symmetries of the square grid as x' = a x + b y, y' = c x + d y, shifted by GRID where a row has a minus.
MATRICES = (
    (1, 0, 0, 1),
    (0, -1, 1, 0),
    (-1, 0, 0, -1),
    (0, 1, -1, 0),
    (-1, 0, 0, 1),
    (1, 0, 0, -1),
    (0, 1, 1, 0),
    (0, -1, -1, 0),
)
# Keys of a placement a scouted layout keeps (cocsim's Placement minus the Clan Castle troops); others are dropped.
SHOWN_KEYS = ("defId", "x", "y", "mode", "facing")


def observe(tables, layout):
    """The scouted base: visible buildings and the defending heroes' banners, in layout order, no Clan Castle troops."""
    kept = []
    for p in layout["buildings"]:
        if p["defId"] == "hero-banner" or tables.visible(p["defId"]):
            kept.append({k: p[k] for k in SHOWN_KEYS if p.get(k) is not None})
    return {"name": layout.get("name", ""), "buildings": kept}


def grid_point(sym, x, y):
    a, b, c, d = MATRICES[sym]
    return (a * x + b * y + (GRID if a + b < 0 else 0), c * x + d * y + (GRID if c + d < 0 else 0))


def facing_vector(degrees):
    """Layout facings are degrees clockwise from -y (cocsim's rules::facing_vector, a stated hypothesis)."""
    r = math.radians(degrees)
    return math.sin(r), -math.cos(r)


def turned_facing(sym, degrees):
    a, b, c, d = MATRICES[sym]
    vx, vy = facing_vector(degrees)
    wx, wy = a * vx + b * vy, c * vx + d * vy
    return min(range(360), key=lambda g: (facing_vector(g)[0] - wx) ** 2 + (facing_vector(g)[1] - wy) ** 2)


def footprint(tables, layout_id):
    """Side in tiles a placement turns with (coceval's eval::footprint): banners are 2, unknown ids 1."""
    if layout_id == "hero-banner":
        return HERO_BANNER_TILES
    return tables.width(layout_id) or 1


def transformed(tables, layout, sym):
    """The layout under symmetry `sym` (0..7): each footprint's corner moves with the grid (Layout::transformed)."""
    out = []
    for p in layout["buildings"]:
        q = dict(p)
        w = footprint(tables, p["defId"])
        (x0, y0), (x1, y1) = grid_point(sym, p["x"], p["y"]), grid_point(sym, p["x"] + w, p["y"] + w)
        q["x"], q["y"] = min(x0, x1), min(y0, y1)
        if p.get("facing") is not None:
            q["facing"] = turned_facing(sym, p["facing"])
        out.append(q)
    return {**layout, "buildings": out}


def cell_point(c):
    """Tile coordinate of the centre of half-tile cell `c` (0..SIDE-1): the deploy zone's own raster."""
    return -BORDER + (c + 0.5) * CELL


def point_cell(x):
    """The half-tile cell holding tile coordinate `x`, or None off the deployable square."""
    c = int((x + BORDER) // CELL)
    return c if 0 <= c < SIDE else None


class DeployZone:
    """Legal drop cells: inside the map and its border, outside one tile around every visible building's footprint."""

    def __init__(self, tables, scouted):
        self.legal = [[True] * SIDE for _ in range(SIDE)]
        for p in scouted["buildings"]:
            width = tables.width(p["defId"])
            if width is None:
                continue
            xs = self._inside(p["x"] - RED_ZONE, p["x"] + width + RED_ZONE)
            for j in self._inside(p["y"] - RED_ZONE, p["y"] + width + RED_ZONE):
                for i in xs:
                    self.legal[j][i] = False

    @staticmethod
    def _inside(lo, hi):
        """Cells whose centre lies strictly between lo and hi."""
        return [c for c in range(SIDE) if lo < cell_point(c) < hi]

    def is_legal(self, x, y):
        i, j = point_cell(x), point_cell(y)
        return i is not None and j is not None and self.legal[j][i]

    def columns(self):
        """Cells x with at least one legal cell in their column."""
        return [i for i in range(SIDE) if any(self.legal[j][i] for j in range(SIDE))]

    def rows(self, i):
        """Legal cells y in column x = i."""
        return [j for j in range(SIDE) if self.legal[j][i]]
