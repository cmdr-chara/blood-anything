// Verbatim bodies for iterator-lowered crate methods whose input types need
// deterministic numeric scaffolding in the standalone verifier.

type Word = u64;
const RC: [u32; 4] = [32, 24, 16, 63];

#[inline]
fn add(a: &mut Word, b: Word) {
    *a = a.overflowing_add(b).0;
}

fn g(v: &mut [Word; 16], a: usize, b: usize, c: usize, d: usize, x: Word, y: Word) {
    for (m, r) in [x, y].into_iter().zip(RC.chunks(2)) {
        let v_b = v[b];
        add(&mut v[a], v_b);
        add(&mut v[a], m);

        v[d] = (v[d] ^ v[a]).rotate_right(r[0]);

        let v_d = v[d];
        add(&mut v[c], v_d);

        v[b] = (v[b] ^ v[c]).rotate_right(r[1]);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct City {
    x: f64,
    y: f64,
}

impl City {
    fn distance_to(&self, other: &City) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

struct AntColonyOptimization {
    cities: Vec<City>,
    pheromones: Vec<Vec<f64>>,
    evaporation_rate: f64,
    pheromone_constant: f64,
}

impl AntColonyOptimization {
    fn calculate_route_distance(&self, route: &[usize]) -> f64 {
        route
            .windows(2)
            .map(|pair| self.cities[pair[0]].distance_to(&self.cities[pair[1]]))
            .sum()
    }

    fn update_pheromones(&mut self, routes: &[Vec<usize>]) {
        let n = self.cities.len();

        // Evaporate pheromones
        for i in 0..n {
            for j in 0..n {
                self.pheromones[i][j] *= self.evaporation_rate;
            }
        }

        // Deposit new pheromones
        for route in routes {
            let distance = self.calculate_route_distance(route);
            let deposit = self.pheromone_constant / distance;

            for pair in route.windows(2) {
                let (i, j) = (pair[0], pair[1]);
                self.pheromones[i][j] += deposit;
                self.pheromones[j][i] += deposit; // Symmetric for undirected graph
            }
        }
    }
}

fn cities(seed: u32) -> Vec<City> {
    (0..(4 + (seed % 4) as usize))
        .map(|i| City {
            x: ((i * 13 + seed as usize) % 29) as f64 + 0.5,
            y: ((i * 17 + seed as usize) % 31) as f64 + 0.25,
        })
        .collect()
}

fn solver(seed: u32) -> AntColonyOptimization {
    let cities = cities(seed);
    let n = cities.len();
    AntColonyOptimization {
        cities,
        pheromones: vec![vec![1.0; n]; n],
        evaporation_rate: 0.7,
        pheromone_constant: 10.0,
    }
}

fn routes(n: usize) -> Vec<Vec<usize>> {
    let mut forward: Vec<usize> = (0..n).collect();
    forward.push(0);
    let mut reverse: Vec<usize> = (0..n).rev().collect();
    reverse.push(0);
    vec![forward, reverse]
}

pub fn blake_g_probe(seed: u32) -> u64 {
    let mut v = [0u64; 16];
    for (i, x) in v.iter_mut().enumerate() {
        *x = (seed as u64).wrapping_mul(0x9e3779b97f4a7c15) ^ i as u64;
    }
    g(&mut v, 0, 4, 8, 12, seed as u64, (seed as u64).rotate_left(17));
    v.iter().fold(0u64, |acc, x| acc.rotate_left(1) ^ x)
}

pub fn route_distance_probe(seed: u32) -> u64 {
    let solver = solver(seed);
    let n = solver.cities.len();
    solver.calculate_route_distance(&routes(n)[0]).to_bits()
}

pub fn update_pheromones_probe(seed: u32) -> u64 {
    let mut solver = solver(seed);
    let n = solver.cities.len();
    solver.update_pheromones(&routes(n));
    let mut acc = 0u64;
    for row in &solver.pheromones {
        for x in row {
            acc = acc.rotate_left(1) ^ x.to_bits();
        }
    }
    acc
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Point<T> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    pub fn new(x: T, y: T) -> Point<T> {
        Point::<T> { x, y }
    }
}

impl std::ops::Sub for Point<f64> {
    type Output = Self;

    fn sub(self, other: Point<f64>) -> Point<f64> {
        Point::new(self.x - other.x, self.y - other.y)
    }
}

pub fn point_sub_probe(seed: u32) -> u64 {
    let x = seed as f64 + 0.5;
    let y = (seed % 17) as f64 - 3.25;
    let out = Point::new(x, y) - Point::new(x / 3.0, y * 2.0);
    out.x.to_bits() ^ out.y.to_bits().rotate_left(1)
}
