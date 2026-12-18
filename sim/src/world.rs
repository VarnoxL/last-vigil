use std::collections::VecDeque;

use crate::rng::Rng;

pub const W: usize = 64;
pub const H: usize = 48;
const ROAD_X: usize = 32;
const ROAD_Y: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Grass,
    Road,
    Wall,
    Floor,
    Door,
}

impl Tile {
    pub fn walkable(self) -> bool {
        self != Tile::Wall
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    Home,
    Chapel,
    Tavern,
    Market,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub x: u16,
    pub y: u16,
}

impl Pos {
    fn idx(self) -> usize {
        debug_assert!((self.x as usize) < W && (self.y as usize) < H, "{self:?} off the map");
        self.y as usize * W + self.x as usize
    }

    fn from_idx(i: usize) -> Self {
        Pos { x: (i % W) as u16, y: (i / W) as u16 }
    }
}

#[derive(Debug, Clone)]
pub struct Building {
    pub kind: BuildingKind,
    pub door: Pos,
}

#[derive(Debug, Clone)]
pub struct World {
    pub tiles: Vec<Tile>,
    pub buildings: Vec<Building>,
    /// Building index for each tile (walls and door included), `None` outdoors.
    room: Vec<Option<u8>>,
}

impl World {
    /// The one fixed town layout: two crossing roads, a chapel at the north end,
    /// tavern and market south of the crossing, and two rows of homes.
    pub fn town() -> Self {
        use BuildingKind::*;
        let mut tiles = vec![Tile::Grass; W * H];
        let mut room = vec![None; W * H];
        for x in 0..W {
            tiles[ROAD_Y * W + x] = Tile::Road;
        }
        for y in 0..H {
            tiles[y * W + ROAD_X] = Tile::Road;
        }

        // (kind, x, y, w, h)
        let mut layout = vec![(Chapel, 28, 4, 9, 7), (Tavern, 36, 26, 8, 6), (Market, 20, 26, 8, 6)];
        for x in [2, 8, 14, 20, 38, 44, 50, 56] {
            layout.push((Home, x, 18, 5, 4));
            layout.push((Home, x, 34, 5, 4));
        }

        let mut buildings = Vec::new();
        for (i, (kind, x, y, w, h)) in layout.into_iter().enumerate() {
            for yy in y..y + h {
                for xx in x..x + w {
                    room[yy * W + xx] = Some(u8::try_from(i).expect("at most 256 buildings"));
                    let edge = xx == x || xx == x + w - 1 || yy == y || yy == y + h - 1;
                    tiles[yy * W + xx] = if edge { Tile::Wall } else { Tile::Floor };
                }
            }
            // Door in the middle of the wall that faces the main road.
            let door_y = if y + h <= ROAD_Y { y + h - 1 } else { y };
            let door = Pos { x: (x + w / 2) as u16, y: door_y as u16 };
            tiles[door.idx()] = Tile::Door;
            buildings.push(Building { kind, door });
        }
        Self { tiles, buildings, room }
    }

    /// Which building `p` is in (door counts as inside), or `None` outdoors.
    pub fn room_of(&self, p: Pos) -> Option<u8> {
        self.room[p.idx()]
    }

    /// Same building or both outdoors. A doorway belongs to both its building and the outside.
    pub fn same_room(&self, a: Pos, b: Pos) -> bool {
        let (ra, rb) = (self.room_of(a), self.room_of(b));
        ra == rb
            || (self.tile(a) == Tile::Door && rb.is_none())
            || (self.tile(b) == Tile::Door && ra.is_none())
    }

    pub fn tile(&self, p: Pos) -> Tile {
        self.tiles[p.idx()]
    }

    /// Door of the first building of this kind. Only homes come in multiples.
    pub fn door_of(&self, kind: BuildingKind) -> Pos {
        self.buildings.iter().find(|b| b.kind == kind).expect("town has one of each").door
    }

    /// A random floor tile in the building whose door is `door`.
    pub fn random_floor(&self, door: Pos, rng: &mut Rng) -> Pos {
        debug_assert_eq!(self.tile(door), Tile::Door, "{door:?} is not a door");
        let room = self.room_of(door).expect("door is inside a building");
        let mut floors =
            (0..W * H).filter(|&i| self.tiles[i] == Tile::Floor && self.room[i] == Some(room));
        let count = floors.clone().count();
        assert!(count > 0, "every building has a floor");
        Pos::from_idx(floors.nth(rng.below(count)).unwrap())
    }

    /// A random outdoor tile.
    pub fn random_open(&self, rng: &mut Rng) -> Pos {
        loop {
            let i = rng.below(W * H);
            if matches!(self.tiles[i], Tile::Grass | Tile::Road) {
                return Pos::from_idx(i);
            }
        }
    }

    /// Shortest path, excluding `from`, with the next step *last* so callers can `pop()`.
    /// BFS is enough on a uniform-cost grid; switch to A* if tiles get movement costs.
    pub fn path(&self, from: Pos, to: Pos) -> Option<Vec<Pos>> {
        let (start, goal) = (from.idx(), to.idx());
        let mut prev = vec![usize::MAX; W * H];
        prev[start] = start;
        let mut queue = VecDeque::from([start]);
        while let Some(i) = queue.pop_front() {
            if i == goal {
                let mut path = Vec::new();
                let mut j = goal;
                while j != start {
                    path.push(Pos::from_idx(j));
                    j = prev[j];
                }
                return Some(path);
            }
            let (x, y) = (i % W, i / W);
            // Fixed neighbor order keeps paths deterministic.
            for (nx, ny) in [(x, y.wrapping_sub(1)), (x + 1, y), (x, y + 1), (x.wrapping_sub(1), y)] {
                if nx < W && ny < H {
                    let n = ny * W + nx;
                    if prev[n] == usize::MAX && self.tiles[n].walkable() {
                        prev[n] = i;
                        queue.push_back(n);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_door_reachable() {
        let world = World::town();
        let from = world.buildings[0].door;
        for b in &world.buildings {
            assert!(world.path(from, b.door).is_some(), "{:?} door unreachable", b.kind);
        }
    }

    #[test]
    fn random_floor_covers_the_doors_building() {
        let world = World::town();
        let mut seen = vec![std::collections::BTreeSet::new(); world.buildings.len()];
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            for (i, b) in world.buildings.iter().enumerate() {
                let floor = world.random_floor(b.door, &mut rng);
                assert_eq!(world.tile(floor), Tile::Floor);
                assert_eq!(world.room_of(floor), world.room_of(b.door));
                seen[i].insert((floor.x, floor.y));
            }
        }
        for (i, b) in world.buildings.iter().enumerate() {
            let room = world.room_of(b.door);
            let floors = (0..W * H)
                .filter(|&j| world.tiles[j] == Tile::Floor && world.room[j] == room)
                .count();
            assert_eq!(seen[i].len(), floors, "{:?} floor not fully covered", b.kind);
        }
    }
}
