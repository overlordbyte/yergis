//! Yo'l tarmog'i xotirada: chiziqlar umumiy nuqtalarida ulanadi, eng arzon yo'l A* bilan topiladi.

use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
};

use rstar::{
    RTree,
    primitives::{GeomWithData, Rectangle},
};
use yergis_core::measure::distance;

type Point = [f64; 2];
/// Taxminan 1 sm aniqlikdagi koordinata: shu nuqtada uchrashgan chiziqlar bir-biriga ulanadi.
type Key = (i32, i32);

/// Masofa formulasi taxminiy, A* bahosi esa haqiqiy narxdan oshib ketmasligi kerak.
const HEURISTIC_MARGIN: f64 = 0.999;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Both,
    Forward,
    Backward,
}

impl Direction {
    /// OSM (`yes`, `-1`) va Geofabrik (`F`, `T`, `B`) belgilari, mantiqiy ustun ham mumkin.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_lowercase().as_str() {
            "yes" | "true" | "1" | "f" | "ft" => Self::Forward,
            "-1" | "reverse" | "t" | "tf" => Self::Backward,
            _ => Self::Both,
        }
    }

    const fn allows(self, forward: bool) -> bool {
        matches!((self, forward), (Self::Both, _) | (Self::Forward, true) | (Self::Backward, false))
    }
}

pub struct Road {
    pub points: Vec<Point>,
    /// Bir narx birligida o'tiladigan metr: vaqt bo'yicha hisobda m/s, masofa bo'yicha 1.
    pub speed: f64,
    pub direction: Direction,
}

struct Edge {
    from: u32,
    to: u32,
    points: Box<[Point]>,
    meters: f64,
    speed: f64,
    direction: Direction,
}

/// Tarmoqdagi istalgan nuqta: qirra va uning boshidan masofa, metr.
#[derive(Debug, Clone, Copy)]
pub struct Position {
    edge: u32,
    along: f64,
    point: Point,
    /// So'ralgan nuqtadan yo'lgacha, metr.
    pub offset: f64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Path {
    pub points: Vec<Point>,
    pub meters: f64,
    pub cost: f64,
}

pub struct Graph {
    nodes: Vec<Point>,
    edges: Vec<Edge>,
    /// Tugundan chiqish mumkin bo'lgan qirralar: `exits[first[n]..first[n + 1]]`.
    first: Vec<u32>,
    exits: Vec<u32>,
    index: RTree<GeomWithData<Rectangle<Point>, u32>>,
    /// Indeksda uzunlik shu songa ko'paytiriladi: bir gradus ikkala o'qda deyarli teng bo'ladi.
    squeeze: f64,
    top_speed: f64,
}

#[allow(clippy::cast_possible_truncation)]
fn key([x, y]: Point) -> Key {
    ((x * 1e7).round() as i32, (y * 1e7).round() as i32)
}

#[allow(clippy::cast_possible_truncation)]
fn number(length: usize) -> u32 {
    length as u32
}

impl Graph {
    pub fn build(roads: Vec<Road>) -> Self {
        // Uchlar va ikki marta uchragan nuqtalar chorraha; qolganlari faqat shakl.
        let mut uses: HashMap<Key, u32> = HashMap::new();
        for road in &roads {
            let last = road.points.len().saturating_sub(1);
            for (index, point) in road.points.iter().enumerate() {
                *uses.entry(key(*point)).or_default() += if index == 0 || index == last { 2 } else { 1 };
            }
        }
        uses.retain(|_, count| *count > 1);
        let mut ids: HashMap<Key, u32> = HashMap::with_capacity(uses.len());
        let mut nodes = Vec::with_capacity(uses.len());
        let mut edges = Vec::new();
        for Road { points, speed, direction } in roads {
            let mut start = 0;
            for index in 1..points.len() {
                if !uses.contains_key(&key(points[index])) {
                    continue;
                }
                let part = &points[start..=index];
                start = index;
                let meters = length(part);
                if meters <= 0.0 {
                    continue;
                }
                let mut node = |point: Point| {
                    *ids.entry(key(point)).or_insert_with(|| {
                        nodes.push(point);
                        number(nodes.len() - 1)
                    })
                };
                let (from, to) = (node(part[0]), node(part[part.len() - 1]));
                edges.push(Edge { from, to, points: part.into(), meters, speed, direction });
            }
        }
        let (first, exits) = exits(nodes.len(), &edges);
        let latitudes = nodes.iter().map(|point| point[1]);
        let middle = f64::midpoint(latitudes.clone().fold(90.0, f64::min), latitudes.fold(-90.0, f64::max));
        let squeeze = middle.to_radians().cos();
        let boxes = edges
            .iter()
            .enumerate()
            .map(|(id, edge)| {
                let corners: Vec<Point> = edge.points.iter().map(|[x, y]| [x * squeeze, *y]).collect();
                GeomWithData::new(Rectangle::from_aabb(rstar::AABB::from_points(&corners)), number(id))
            })
            .collect();
        let top_speed = edges.iter().map(|edge| edge.speed).fold(0.0, f64::max);
        Self { nodes, edges, first, exits, index: RTree::bulk_load(boxes), squeeze, top_speed }
    }

    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }

    /// Nuqtaga eng yaqin yo'l ustidagi joy.
    pub fn snap(&self, [x, y]: Point) -> Option<Position> {
        let target = [x * self.squeeze, y];
        let mut best = None::<(f64, Position)>;
        for (item, box_distance) in self.index.nearest_neighbor_iter_with_distance_2(target) {
            // To'rtburchaklar yaqinidan uzog'iga keladi: keyingilari endi yaqinroq bo'la olmaydi.
            if best.as_ref().is_some_and(|(shortest, _)| box_distance > *shortest) {
                break;
            }
            let edge = &self.edges[item.data as usize];
            let mut passed = 0.0;
            for pair in edge.points.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                let [dx, dy] = [(to[0] - from[0]) * self.squeeze, to[1] - from[1]];
                let square = dx * dx + dy * dy;
                let share = if square > 0.0 {
                    let [px, py] = [target[0] - from[0] * self.squeeze, y - from[1]];
                    ((px * dx + py * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let point = between(from, to, share);
                let away = ((point[0] * self.squeeze - target[0]).powi(2)) + (point[1] - y).powi(2);
                let meters = distance(from, to);
                if best.as_ref().is_none_or(|(shortest, _)| away < *shortest) {
                    let offset = distance([x, y], point);
                    best = Some((
                        away,
                        Position { edge: item.data, along: passed + meters * share, point, offset },
                    ));
                }
                passed += meters;
            }
        }
        best.map(|(_, position)| position)
    }

    /// Eng arzon yo'l; `None` – ikki joy bir-biriga ulanmagan.
    pub fn route(&self, start: Position, end: Position) -> Option<Path> {
        let (first, last) = (&self.edges[start.edge as usize], &self.edges[end.edge as usize]);
        let mut best = f64::INFINITY;
        // Yo'lning oxirgi tuguni; `None` – chorrahaga chiqmasdan yetib boriladi.
        let mut arrival = None;
        let is_same_spot = (end.along - start.along).abs() < f64::EPSILON;
        if start.edge == end.edge && (is_same_spot || first.direction.allows(end.along > start.along)) {
            best = (end.along - start.along).abs() / first.speed;
        }

        let mut reached: HashMap<u32, Step> = HashMap::new();
        let mut queue = BinaryHeap::new();
        let estimate =
            |node: u32| distance(self.nodes[node as usize], end.point) * HEURISTIC_MARGIN / self.top_speed;
        for (forward, node, meters) in
            [(true, first.to, first.meters - start.along), (false, first.from, start.along)]
        {
            let cost = meters / first.speed;
            if first.direction.allows(forward) && reached.get(&node).is_none_or(|step| cost < step.cost) {
                reached.insert(node, Step { cost, came: None, edge: start.edge, forward });
                queue.push(Candidate { total: cost + estimate(node), cost, node });
            }
        }
        while let Some(Candidate { total, cost, node }) = queue.pop() {
            if total >= best {
                break;
            }
            if cost > reached[&node].cost {
                continue;
            }
            for (forward, entrance, meters) in
                [(true, last.from, end.along), (false, last.to, last.meters - end.along)]
            {
                let finish = cost + meters / last.speed;
                if entrance == node && last.direction.allows(forward) && finish < best {
                    best = finish;
                    arrival = Some((node, forward));
                }
            }
            let range = self.first[node as usize] as usize..self.first[node as usize + 1] as usize;
            for &id in &self.exits[range] {
                let edge = &self.edges[id as usize];
                let forward = edge.from == node;
                let next = if forward { edge.to } else { edge.from };
                let cost = cost + edge.meters / edge.speed;
                if reached.get(&next).is_none_or(|step| cost < step.cost) {
                    reached.insert(next, Step { cost, came: Some(node), edge: id, forward });
                    queue.push(Candidate { total: cost + estimate(next), cost, node: next });
                }
            }
        }
        if best.is_infinite() {
            return None;
        }

        let mut path = Path { cost: best, ..Path::default() };
        let Some((node, forward)) = arrival else {
            path.add(first, start.along, end.along);
            return Some(path);
        };
        let mut steps = Vec::new();
        let mut current = Some(node);
        while let Some(step) = current.map(|node| &reached[&node]) {
            steps.push(step);
            current = step.came;
        }
        for step in steps.into_iter().rev() {
            let edge = &self.edges[step.edge as usize];
            let from = if step.came.is_none() {
                start.along
            } else if step.forward {
                0.0
            } else {
                edge.meters
            };
            path.add(edge, from, if step.forward { edge.meters } else { 0.0 });
        }
        path.add(last, if forward { 0.0 } else { last.meters }, end.along);
        Some(path)
    }
}

impl Path {
    /// Qirraning `from` dan `to` gacha bo'lagini qo'shadi; `to < from` bo'lsa, teskari yo'nalishda.
    fn add(&mut self, edge: &Edge, from: f64, to: f64) {
        let (low, high) = (from.min(to), from.max(to));
        self.meters += high - low;
        let mut part = Vec::new();
        let mut passed = 0.0;
        for pair in edge.points.windows(2) {
            let meters = distance(pair[0], pair[1]);
            if meters > 0.0 && passed <= high && passed + meters >= low {
                part.push(between(pair[0], pair[1], ((low - passed) / meters).clamp(0.0, 1.0)));
                part.push(between(pair[0], pair[1], ((high - passed) / meters).clamp(0.0, 1.0)));
            }
            passed += meters;
        }
        if to < from {
            part.reverse();
        }
        for point in part {
            if self.points.last().is_none_or(|last| key(*last) != key(point)) {
                self.points.push(point);
            }
        }
    }
}

struct Step {
    cost: f64,
    /// Oldingi tugun; boshlang'ich qirrada `None`.
    came: Option<u32>,
    edge: u32,
    forward: bool,
}

struct Candidate {
    /// Narx va manzilgacha taxmin.
    total: f64,
    cost: f64,
    node: u32,
}

/// `BinaryHeap` eng kattasini beradi, bizga eng arzoni kerak: tartib teskari.
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        other.total.total_cmp(&self.total)
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Candidate {}

fn between(from: Point, to: Point, share: f64) -> Point {
    [from[0] + (to[0] - from[0]) * share, from[1] + (to[1] - from[1]) * share]
}

fn length(points: &[Point]) -> f64 {
    points.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

fn exits(nodes: usize, edges: &[Edge]) -> (Vec<u32>, Vec<u32>) {
    let allowed = |edge: &Edge| {
        // Halqada bosh va oxir bitta tugun: uni aylanib o'tishdan foyda yo'q.
        let is_loop = edge.from == edge.to;
        [(edge.from, true), (edge.to, false)]
            .into_iter()
            .filter(move |_| !is_loop)
            .filter({
                let direction = edge.direction;
                move |(_, forward)| direction.allows(*forward)
            })
            .map(|(node, _)| node as usize)
    };
    let mut first = vec![0_u32; nodes + 1];
    edges.iter().flat_map(allowed).for_each(|node| first[node + 1] += 1);
    for node in 0..nodes {
        first[node + 1] += first[node];
    }
    let mut free = first.clone();
    let mut exits = vec![0_u32; first[nodes] as usize];
    for (id, edge) in edges.iter().enumerate() {
        for node in allowed(edge) {
            exits[free[node] as usize] = number(id);
            free[node] += 1;
        }
    }
    (first, exits)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn road(points: &[Point], speed: f64, direction: Direction) -> Road {
        Road { points: points.to_vec(), speed, direction }
    }

    fn go(graph: &Graph, from: Point, to: Point) -> Option<Path> {
        graph.route(graph.snap(from).unwrap(), graph.snap(to).unwrap())
    }

    /// Kvadrat: pastki tomoni bitta uzun yo'l, uning o'rtasiga (69.01) tik ko'cha ulangan.
    fn block() -> Vec<Road> {
        vec![
            road(&[[69.0, 41.0], [69.01, 41.0], [69.02, 41.0]], 1.0, Direction::Both),
            road(&[[69.01, 41.0], [69.01, 41.01]], 1.0, Direction::Both),
            road(&[[69.02, 41.0], [69.02, 41.01]], 1.0, Direction::Both),
            road(&[[69.01, 41.01], [69.02, 41.01]], 1.0, Direction::Both),
        ]
    }

    #[test]
    fn roads_join_at_shared_vertices_and_cost_equals_length() {
        let graph = Graph::build(block());
        let path = go(&graph, [69.005, 41.0], [69.01, 41.005]).unwrap();
        let keys: Vec<Key> = path.points.iter().copied().map(key).collect();
        assert_eq!(keys, [[69.005, 41.0], [69.01, 41.0], [69.01, 41.005]].map(key));
        let expected = distance([69.005, 41.0], [69.01, 41.0]) + distance([69.01, 41.0], [69.01, 41.005]);
        assert!((path.meters - expected).abs() < 0.01 && (path.cost - expected).abs() < 0.01);
    }

    #[test]
    fn one_way_streets_force_a_detour() {
        let mut roads = block();
        roads[1].direction = Direction::Backward;
        let graph = Graph::build(roads);
        let up = go(&graph, [69.005, 41.0], [69.01, 41.005]).unwrap();
        assert!(up.points.contains(&[69.02, 41.01]), "{:?}", up.points);
        let down = go(&graph, [69.01, 41.005], [69.005, 41.0]).unwrap();
        assert_eq!(down.points.len(), 3);
        // Bitta qirra ustida ham teskari yurib bo'lmaydi.
        let same = go(&graph, [69.01, 41.002], [69.01, 41.008]).unwrap();
        assert!(same.meters > 3000.0);
    }

    #[test]
    fn faster_road_wins_over_shorter_one() {
        let mut roads = block();
        roads[0].speed = 10.0;
        roads[2].speed = 10.0;
        roads[3].speed = 10.0;
        let graph = Graph::build(roads);
        let path = go(&graph, [69.01, 41.0], [69.0101, 41.01]).unwrap();
        assert!(path.points.contains(&[69.02, 41.0]));
    }

    #[test]
    fn crossing_without_a_shared_vertex_is_a_bridge() {
        let graph = Graph::build(vec![
            road(&[[69.0, 41.0], [69.02, 41.0]], 1.0, Direction::Both),
            road(&[[69.01, 40.99], [69.01, 41.01]], 1.0, Direction::Both),
        ]);
        assert_eq!(go(&graph, [69.0, 41.0], [69.01, 41.01]), None);
    }

    /// Tasodifiy to'rda A* natijasi to'liq (Floyd–Warshall) hisob bilan bir xil.
    #[test]
    fn matches_exhaustive_search() {
        const SIDE: usize = 5;
        let at = |index: usize| [69.0 + (index % SIDE) as f64 * 0.01, 41.0 + (index / SIDE) as f64 * 0.01];
        let mut seed = 7_u64;
        let mut random = |limit: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % limit
        };
        for _ in 0..40 {
            let mut costs = [[f64::INFINITY; SIDE * SIDE]; SIDE * SIDE];
            let mut roads = Vec::new();
            for index in 0..SIDE * SIDE {
                let right = (index % SIDE + 1 < SIDE).then_some(index + 1);
                let above = (index + SIDE < SIDE * SIDE).then_some(index + SIDE);
                for other in right.into_iter().chain(above) {
                    let direction =
                        [Direction::Both, Direction::Forward, Direction::Backward, Direction::Both]
                            [random(4) as usize];
                    let speed = 1.0 + random(20) as f64;
                    let cost = distance(at(index), at(other)) / speed;
                    if direction.allows(true) {
                        costs[index][other] = cost;
                    }
                    if direction.allows(false) {
                        costs[other][index] = cost;
                    }
                    roads.push(road(&[at(index), at(other)], speed, direction));
                }
            }
            (0..SIDE * SIDE).for_each(|index| costs[index][index] = 0.0);
            for middle in 0..SIDE * SIDE {
                for from in 0..SIDE * SIDE {
                    for to in 0..SIDE * SIDE {
                        costs[from][to] = costs[from][to].min(costs[from][middle] + costs[middle][to]);
                    }
                }
            }
            let graph = Graph::build(roads);
            for from in 0..graph.edges.len() {
                for to in 0..graph.edges.len() {
                    let (a, b) = (&graph.edges[from], &graph.edges[to]);
                    let half = |edge: &Edge| edge.meters / 2.0;
                    let position = |id: usize, edge: &Edge| Position {
                        edge: id as u32,
                        along: half(edge),
                        point: between(edge.points[0], edge.points[1], 0.5),
                        offset: 0.0,
                    };
                    let node = |id: u32| {
                        (0..SIDE * SIDE)
                            .find(|index| key(at(*index)) == key(graph.nodes[id as usize]))
                            .unwrap()
                    };
                    let mut expected = if from == to { 0.0 } else { f64::INFINITY };
                    for (out, leaves) in
                        [(a.to, a.direction.allows(true)), (a.from, a.direction.allows(false))]
                    {
                        for (into, enters) in
                            [(b.from, b.direction.allows(true)), (b.to, b.direction.allows(false))]
                        {
                            if leaves && enters {
                                let middle = costs[node(out)][node(into)];
                                expected = expected.min(half(a) / a.speed + middle + half(b) / b.speed);
                            }
                        }
                    }
                    let found = graph.route(position(from, a), position(to, b));
                    match found {
                        Some(path) => {
                            assert!((path.cost - expected).abs() < 1e-6 * expected.max(1.0));
                            assert!((length(&path.points) - path.meters).abs() < 0.01);
                        }
                        None => assert!(expected.is_infinite()),
                    }
                }
            }
        }
    }
}
