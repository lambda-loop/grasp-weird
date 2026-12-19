use std::fmt;
use std::ops::Deref;

use fixedbitset::FixedBitSet;
use grid::Grid;

pub type Point = u16;

/// Sequência de pontos visitados entre os dois depósitos implícitos.
#[derive(Clone)]
pub struct Tour {
    route: Vec<Point>,
    visited: FixedBitSet,
}

impl Tour {
    pub fn new(n_points: usize) -> Self {
        assert!((2..=usize::from(Point::MAX) + 1).contains(&n_points));
        let mut visited = FixedBitSet::with_capacity(n_points);
        visited.insert_range(0..2);
        Self {
            route: Vec::with_capacity(n_points - 2),
            visited,
        }
    }

    pub fn len(&self) -> u16 {
        self.route.len() as u16
    }

    pub fn is_empty(&self) -> bool {
        self.route.is_empty()
    }

    pub fn push(&mut self, point: Point) {
        if !self.visited.put(usize::from(point)) {
            self.route.push(point);
        }
    }

    pub fn as_slice(&self) -> &[Point] {
        &self.route
    }

    /// Permite reordenar os pontos sem mudar o conjunto de visitados.
    pub fn as_mut_slice(&mut self) -> &mut [Point] {
        &mut self.route
    }

    pub fn reset(&mut self) {
        self.route.clear();
        self.visited.clear();
        self.visited.insert_range(0..2);
    }

    pub fn reverse_in(&mut self, begin: usize, end: usize) {
        assert!(begin <= end);
        self.route[begin..=end].reverse();
    }

    pub fn visited(&self) -> &FixedBitSet {
        &self.visited
    }

    pub fn visited_block(&self) -> &[usize] {
        self.visited.as_slice()
    }

    /// Aplique `fix` depois de alterar diretamente o conjunto de visitados.
    pub fn visited_block_mut(&mut self) -> &mut [usize] {
        self.visited.as_mut_slice()
    }

    pub fn avaiable(&self) -> fixedbitset::Zeroes<'_> {
        self.visited.zeroes()
    }

    pub fn extend_from_slice(&mut self, points: &[Point]) {
        self.reset();
        for &point in points {
            self.push(point);
        }
    }

    /// Reconstrói a rota em ordem crescente a partir do conjunto de visitados.
    pub fn fix(&mut self) {
        let remainder = self.visited.len() % usize::BITS as usize;
        if remainder != 0 {
            let last = self.visited.as_mut_slice().last_mut().unwrap();
            *last &= (1usize << remainder) - 1;
        }
        self.visited.insert_range(0..2);
        self.route.clear();
        self.route
            .extend(self.visited.ones().skip(2).map(|point| point as Point));
    }

    pub fn cost(&self, costs: &Grid<f64>) -> f64 {
        route_cost(costs, self.as_slice())
    }

    pub fn score(&self, scores: &[u16]) -> u32 {
        route_score(scores, self.as_slice())
    }

    pub fn remove_idx(&mut self, index: usize) {
        let point = self.route.remove(index);
        self.visited.remove(usize::from(point));
    }

    pub fn insert_in(&mut self, point: Point, index: usize) {
        let point_index = usize::from(point);
        assert!(index <= self.route.len());
        assert!((2..self.visited.len()).contains(&point_index));
        assert!(!self.visited.contains(point_index));
        self.route.insert(index, point);
        self.visited.insert(point_index);
    }
}

pub(super) fn route_cost(costs: &Grid<f64>, route: &[Point]) -> f64 {
    let mut cost = 0.0;
    let mut previous = 0;
    for &point in route {
        let point = usize::from(point);
        cost += costs[(previous, point)];
        previous = point;
    }
    cost + costs[(previous, 1)]
}

pub(super) fn route_score(scores: &[u16], route: &[Point]) -> u32 {
    route
        .iter()
        .map(|&point| u32::from(scores[usize::from(point)]))
        .sum()
}

impl Deref for Tour {
    type Target = [Point];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl fmt::Debug for Tour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tour")
            .field("len", &self.len())
            .field("capacity", &self.route.capacity())
            .field("route", &self.route)
            .finish()
    }
}

impl fmt::Display for Tour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0")?;
        for point in &self.route {
            write!(f, " -> {point}")?;
        }
        write!(f, " -> 1")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TourStatus {
    pub cost: f64,
    pub score: u32,
}

#[derive(Debug, Clone)]
pub struct RouteStatus {
    pub total_score: u32,
    pub total_consume: f64,
}
