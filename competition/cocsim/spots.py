"""The numbered deploy spots an answer drops units at: N_SPOTS points round the scouted base, spot k being cocsim's
planner edge walk (plan::DeployZone::point on a centred zone) at edge position s = (k + 0.5) / PER_SIDE.

The walk, ported exactly: s in [0, 4) runs clockwise round the map's edge from the top-left corner, one unit per side
(top left to right, right top to bottom, bottom right to left, left bottom to top). From that edge point it goes
straight inward, one half-tile cell at a time, and stops at the last legal cell before the first illegal one (the red
zone, DeployZone), at that cell's centre. Edge cases, as in the engine:

- A line no red zone crosses is walked across the whole map to the far border cell (far_end). The lines next to every
  corner (more than a tile outside any building) are such lines, so spots 0, 15, 16, 31, 32, 47, 48 and 63 land at
  the far end of their line, next to another corner (spot 0, on the top side's leftmost line, lands at the
  bottom-left); on a base whose buildings keep off an edge, a spot further along may too.
- The walk's first cell, the outermost border cell, is never checked: it is always legal, as no red zone reaches more
  than a tile outside the 44-tile grid.
- On the whole-step grid s = k / PER_SIDE, k = 4, 8 and 12 of every side put the edge point on a cell edge, which
  the engine gives to the cell of larger coordinate: the next cell along the clockwise walk on the top and right
  sides, the previous one on the bottom and left. A turned base's spots would then not be the base's spots turned,
  and k = 0 would sit on a corner. The half step (as cocsim's env slot_edge takes it) keeps every edge point strictly
  inside a cell and off the corners, so turning the base permutes its spots exactly (spot_permutation).
"""

import math

from .scouting import BORDER, CELL, GRID, MATRICES, SIDE, DeployZone, cell_point, grid_point, point_cell

N_SPOTS = 64
PER_SIDE = 16
# The first and last spot of each side, whose lines pass every building more than a tile off: they reach the far border.
CORNER_SPOTS = tuple(k for side in range(4) for k in (side * PER_SIDE, (side + 1) * PER_SIDE - 1))
# Length of one side of the walk in tiles: the map and its border on both sides.
SPAN = GRID + 2 * BORDER
# Centres of the first and last half-tile cells, where the walk starts on each side.
FIRST, LAST = cell_point(0), cell_point(SIDE - 1)


def spot_edge(k):
    """The edge position s of spot ``k``: half a step past the k-th of PER_SIDE equal steps along each side."""
    return (k + 0.5) / PER_SIDE


def _start(s):
    """(x, y, dx, dy): the edge point the engine's walk at ``s`` (a finite number) starts from, and its inward step."""
    s %= 4.0
    side = math.floor(s)
    u = s - side
    forward = min(max(-BORDER + u * SPAN, FIRST), LAST)
    backward = min(max(-BORDER + SPAN - u * SPAN, FIRST), LAST)
    if side == 0:
        return forward, FIRST, 0.0, CELL
    if side == 1:
        return LAST, forward, -CELL, 0.0
    if side == 2:
        return backward, LAST, 0.0, -CELL
    # s % 4.0 can round up to 4.0 for a tiny negative s; the engine's match takes it as the left side too.
    return FIRST, backward, CELL, 0.0


def _centre(x):
    """The centre of the half-tile cell holding ``x``, or of the nearest cell off the square (plan::cell_centre)."""
    return cell_point(min(max(math.floor((x + BORDER) / CELL), 0), SIDE - 1))


def edge_point(zone, s):
    """The engine planner's point for edge position ``s`` on ``zone`` (a DeployZone): DeployZone::point, centred."""
    x, y, dx, dy = _start(s)
    while zone.is_legal(x + dx, y + dy):
        x, y = x + dx, y + dy
    return _centre(x), _centre(y)


def spots(tables, scouted):
    """Each spot's point (tile coordinates of a legal cell's centre) on the scouted base, by spot id."""
    zone = DeployZone(tables, scouted)
    return [edge_point(zone, spot_edge(k)) for k in range(N_SPOTS)]


def _line(k):
    """Spot ``k``'s walk in cells: its first cell (i, j) and its inward step (di, dj)."""
    x, y, dx, dy = _start(spot_edge(k))
    return (point_cell(x), point_cell(y)), (round(dx / CELL), round(dy / CELL))


def far_end(k):
    """The point spot ``k``'s walk reaches when no red zone crosses its line: the centre of its far border cell."""
    (i, j), (di, dj) = _line(k)
    return cell_point(i + di * (SIDE - 1)), cell_point(j + dj * (SIDE - 1))


def spot_permutation(sym):
    """The id spot ``k`` gets when the base is turned by symmetry ``sym`` (scouting.MATRICES order): spots of the turned
    base at permutation[k] is grid_point(sym, spot k of the base). A symmetry moves a spot's line (first cell and
    inward step) onto another spot's line and the deploy zone's cells onto the turned base's, so the walks stop on
    cells that match and their centres map exactly."""
    a, b, c, d = MATRICES[sym]
    lines = [_line(k) for k in range(N_SPOTS)]
    ids = {line: k for k, line in enumerate(lines)}
    permutation = []
    for (i, j), (di, dj) in lines:
        x, y = grid_point(sym, cell_point(i), cell_point(j))
        image = (point_cell(x), point_cell(y)), (a * di + b * dj, c * di + d * dj)
        if image not in ids:
            raise ValueError(f"symmetry {sym} moves a spot's line onto no spot's line")
        permutation.append(ids[image])
    return permutation
