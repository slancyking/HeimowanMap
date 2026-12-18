use cg_core::{Cell, CellKind};
use cg_map::TerrainMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePlan {
    pub path: Vec<Cell>,
    pub uses_unknown: bool,
    pub approximate: bool,
}

pub struct RoutePlanner;

impl RoutePlanner {
    pub fn find_path(map: &TerrainMap, from: Cell, to: Cell) -> Option<RoutePlan> {
        if !map.contains(from.east, from.south) || !map.contains(to.east, to.south) {
            return None;
        }
        if let Some(path) = find_shortest(map, from, to, false) {
            return Some(plan_from_path(map, path, false));
        }
        if let Some(path) = find_shortest(map, from, to, true) {
            return Some(plan_from_path(map, path, false));
        }
        Some(RoutePlan {
            path: vec![from, to],
            uses_unknown: false,
            approximate: true,
        })
    }
}

fn plan_from_path(map: &TerrainMap, path: Vec<Cell>, approximate: bool) -> RoutePlan {
    let uses_unknown = path
        .iter()
        .any(|cell| map.kind_at(cell.east, cell.south) == CellKind::Unexplored)
        || path.windows(2).any(|pair| {
            let from = pair[0];
            let to = pair[1];
            let dx = to.east - from.east;
            let dy = to.south - from.south;
            dx != 0
                && dy != 0
                && [
                    Cell::new(from.east + dx, from.south),
                    Cell::new(from.east, from.south + dy),
                ]
                .iter()
                .any(|cell| map.kind_at(cell.east, cell.south) == CellKind::Unexplored)
        });
    RoutePlan {
        path,
        uses_unknown,
        approximate,
    }
}

type Cost = (u64, u64, u64, u64);
const MAX_COST: Cost = (u64::MAX, u64::MAX, u64::MAX, u64::MAX);

fn find_shortest(map: &TerrainMap, from: Cell, to: Cell, allow_unknown: bool) -> Option<Vec<Cell>> {
    if from == to {
        return Some(vec![from]);
    }
    if !can_enter(map, from, to, allow_unknown) || !can_enter(map, to, to, allow_unknown) {
        return None;
    }

    let width = map.width();
    let total = map.kinds().len();
    let mut open = BinaryHeap::new();
    let mut cost = vec![MAX_COST; total];
    let mut parent = vec![None::<Cell>; total];
    let start_cost = (0, 0, 0, 0);
    cost[index(from, width)] = start_cost;
    open.push(Reverse((heuristic(from, to), start_cost, from)));

    while let Some(Reverse((_, current_cost, current))) = open.pop() {
        if current == to {
            return Some(reconstruct(&parent, from, to, width));
        }
        if current_cost > cost[index(current, width)] {
            continue;
        }
        for (dx, dy) in [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (-1, 1),
            (1, -1),
            (1, 1),
        ] {
            let next = Cell::new(current.east + dx, current.south + dy);
            if !map.contains(next.east, next.south) || !can_enter(map, next, to, allow_unknown) {
                continue;
            }
            if dx != 0
                && dy != 0
                && (!can_enter(
                    map,
                    Cell::new(current.east + dx, current.south),
                    to,
                    allow_unknown,
                ) || !can_enter(
                    map,
                    Cell::new(current.east, current.south + dy),
                    to,
                    allow_unknown,
                ))
            {
                continue;
            }
            let step_distance = if dx != 0 && dy != 0 { 14 } else { 10 };
            let mut move_cost = step_cost(map, next, to, step_distance);
            if dx != 0 && dy != 0 {
                move_cost = add_cost(
                    move_cost,
                    crossing_cost(map, Cell::new(current.east + dx, current.south)),
                );
                move_cost = add_cost(
                    move_cost,
                    crossing_cost(map, Cell::new(current.east, current.south + dy)),
                );
            }
            let next_cost = add_cost(current_cost, move_cost);
            let next_index = index(next, width);
            if next_cost >= cost[next_index] {
                continue;
            }
            cost[next_index] = next_cost;
            parent[next_index] = Some(current);
            open.push(Reverse((
                add_cost(next_cost, heuristic(next, to)),
                next_cost,
                next,
            )));
        }
    }
    None
}

fn can_enter(map: &TerrainMap, cell: Cell, target: Cell, allow_unknown: bool) -> bool {
    if cell == target {
        return true;
    }
    match map.kind_at(cell.east, cell.south) {
        CellKind::Walkable | CellKind::Teleport => true,
        CellKind::Unexplored => allow_unknown,
        CellKind::Wall | CellKind::WallInterior => false,
    }
}

fn step_cost(map: &TerrainMap, cell: Cell, target: Cell, distance: u64) -> Cost {
    if cell == target {
        return (distance, 0, 0, 1);
    }
    match map.kind_at(cell.east, cell.south) {
        CellKind::Unexplored => (distance, 1, 0, 1),
        CellKind::Teleport => (distance, 0, 1, 1),
        CellKind::Walkable | CellKind::Wall | CellKind::WallInterior => (distance, 0, 0, 1),
    }
}

fn crossing_cost(map: &TerrainMap, cell: Cell) -> Cost {
    match map.kind_at(cell.east, cell.south) {
        CellKind::Unexplored => (0, 1, 0, 0),
        CellKind::Teleport => (0, 0, 1, 0),
        CellKind::Walkable | CellKind::Wall | CellKind::WallInterior => (0, 0, 0, 0),
    }
}

fn add_cost(left: Cost, right: Cost) -> Cost {
    (
        left.0.saturating_add(right.0),
        left.1.saturating_add(right.1),
        left.2.saturating_add(right.2),
        left.3.saturating_add(right.3),
    )
}

fn heuristic(cell: Cell, target: Cell) -> Cost {
    let dx = (cell.east - target.east).unsigned_abs() as u64;
    let dy = (cell.south - target.south).unsigned_abs() as u64;
    let diagonal = dx.min(dy);
    let straight = dx.max(dy) - diagonal;
    (diagonal * 14 + straight * 10, 0, 0, 0)
}

fn index(cell: Cell, width: i32) -> usize {
    cell.east as usize + cell.south as usize * width as usize
}

fn reconstruct(parent: &[Option<Cell>], from: Cell, to: Cell, width: i32) -> Vec<Cell> {
    let mut path = vec![to];
    let mut current = to;
    while current != from {
        current = parent[index(current, width)].expect("path node has a parent");
        path.push(current);
    }
    path.reverse();
    path
}
