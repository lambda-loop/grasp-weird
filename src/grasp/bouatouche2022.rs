//! Adaptação ao OP sem janelas do GRASP-TB de Bouatouche e Belkadi (2022).
//! O Algoritmo 1 aplica tabu a cada construção e o texto também menciona tabu
//! fora do laço. Seguimos o Algoritmo 1. Para o passo tabu, a prosa indica avanço
//! à melhor vizinha admissível e o Algoritmo 3 usa a melhor histórica. Mantemos
//! a distinção entre a rota corrente e a incumbente para permitir diversificação.

use std::collections::VecDeque;

use rand::RngExt;

use super::{CriterionSite, Route, Search, Solution, better};
use crate::Point;
use crate::problem::TourStatus;

type TaskPair = (Point, Point);

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Hybrid,
    Grasp,
    Tabu,
}

#[derive(Clone, Copy)]
pub(super) struct Parameters {
    pub(super) alpha: f64,
    pub(super) tabu_list_size: usize,
    pub(super) tabu_passes: usize,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            alpha: 0.4,
            tabu_list_size: 5,
            tabu_passes: 100,
        }
    }
}

pub(super) fn solve_with_parameters(
    search: &mut Search<'_>,
    mode: Mode,
    parameters: Parameters,
) -> Route {
    let Some(initial_status) = search.evaluate(&[]) else {
        return Route::new();
    };
    let mut best = Solution {
        route: Route::new(),
        status: initial_status,
    };

    let (starts, tabu_passes) = match mode {
        Mode::Hybrid => (search.iterations, parameters.tabu_passes),
        Mode::Grasp => (search.iterations, 0),
        // A Figura 4 não detalha a semente do Tabu isolado. Usamos uma
        // construção do Algoritmo 2, que o Algoritmo 3 indica como ponto inicial.
        Mode::Tabu => (1, parameters.tabu_passes.min(search.iterations)),
    };
    for _ in 0..starts {
        if !search.start_build() {
            break;
        }
        let mut current = construct(search, initial_status, parameters.alpha);
        if current.route.is_empty() {
            break;
        }
        let mut build_best = current.clone();
        tabu_search(
            search,
            &mut current,
            &mut build_best,
            tabu_passes,
            parameters.tabu_list_size,
        );
        search.record_build(&build_best.route, build_best.status);
        keep_best(&build_best, &mut best, search.problem.tmax);
    }
    best.route
}

#[derive(Clone, Copy)]
struct Insertion {
    point: Point,
    index: usize,
    status: TourStatus,
    value: f64,
}

fn construct(search: &mut Search<'_>, initial_status: TourStatus, alpha: f64) -> Solution {
    let mut current = Solution {
        route: Route::new(),
        status: initial_status,
    };
    let mut available = vec![true; search.problem.len];
    let mut candidates = Vec::with_capacity(search.problem.len - 2);
    let mut rcl = Vec::with_capacity(candidates.capacity());

    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::Construction);
        candidates.clear();
        for (index, &pending) in available.iter().enumerate().skip(2) {
            if pending
                && let Some(mut candidate) = cheapest_insertion(search, &current, index as Point)
            {
                let gain = f64::from(candidate.status.score - current.status.score);
                let delta = candidate.status.cost - current.status.cost;
                candidate.value = criterion.rank(candidate.value, gain, delta);
                candidates.push(candidate);
            }
            if search.exhausted() {
                break;
            }
        }
        if !candidates
            .iter()
            .any(|c| c.status.cost <= search.problem.tmax)
        {
            break;
        }

        loop {
            let (minimum, maximum) = candidates
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), candidate| {
                    (lo.min(candidate.value), hi.max(candidate.value))
                });
            let threshold = if maximum == f64::INFINITY {
                maximum
            } else {
                alpha * (maximum - minimum)
            };
            rcl.clear();
            rcl.extend(
                candidates
                    .iter()
                    .enumerate()
                    .filter_map(|(index, candidate)| {
                        (candidate.value >= threshold).then_some(index)
                    }),
            );
            if rcl.is_empty() {
                return current;
            }
            let index = rcl[search.rng.random_range(0..rcl.len())];
            let candidate = candidates.swap_remove(index);
            // O Algoritmo 2 descarta a tarefa sorteada mesmo se ela for inviável.
            available[usize::from(candidate.point)] = false;
            if candidate.status.cost <= search.problem.tmax {
                current.route.insert(candidate.index, candidate.point);
                current.status = candidate.status;
                break;
            }
        }
    }

    current
}

fn cheapest_insertion(
    search: &mut Search<'_>,
    current: &Solution,
    point: Point,
) -> Option<Insertion> {
    let mut cheapest: Option<(usize, TourStatus)> = None;
    for index in 0..=current.route.len() {
        let Some(status) = search.insertion(&current.route, current.status, point, index) else {
            break;
        };
        if status.cost.is_finite() && cheapest.is_none_or(|(_, old)| status.cost < old.cost) {
            cheapest = Some((index, status));
        }
    }
    let (index, status) = cheapest?;
    let prize = f64::from(search.problem.scores[usize::from(point)]);
    let delta = status.cost - current.status.cost;
    // O artigo deixa H_STask em aberto. Usamos a razão prêmio/custo marginal
    // do GRASP para TOP de Souffriau (2010), §3.5.1, na melhor posição.
    Some(Insertion {
        point,
        index,
        status,
        value: prize / delta.max(f64::EPSILON),
    })
}

#[derive(Clone, Copy)]
enum Operator {
    Insert,
    Swap,
    Replace,
}

#[derive(Clone, Copy)]
enum Movement {
    Insert { point: Point, index: usize },
    Swap { first: usize, second: usize },
    Replace { point: Point, index: usize },
}

impl Movement {
    fn apply(self, route: &mut Route) {
        match self {
            Self::Insert { point, index } => route.insert(index, point),
            Self::Swap { first, second } => route.swap(first, second),
            Self::Replace { point, index } => route[index] = point,
        }
    }
}

struct Neighbor {
    movement: Movement,
    pair: TaskPair,
    status: TourStatus,
}

fn tabu_search(
    search: &mut Search<'_>,
    current: &mut Solution,
    best: &mut Solution,
    passes: usize,
    tabu_list_size: usize,
) {
    let mut tabu = VecDeque::new();
    for _ in 0..passes {
        if search.exhausted() {
            break;
        }
        let mut moved = false;
        for operator in [Operator::Insert, Operator::Swap, Operator::Replace] {
            if let Some(neighbor) = best_neighbor(search, current, &tabu, operator) {
                neighbor.movement.apply(&mut current.route);
                current.status = neighbor.status;
                keep_best(current, best, search.problem.tmax);
                if tabu_list_size > 0 {
                    if tabu.len() == tabu_list_size {
                        tabu.pop_front();
                    }
                    tabu.push_back(neighbor.pair);
                }
                moved = true;
            }
            if search.exhausted() {
                break;
            }
        }
        if !moved {
            break;
        }
    }
}

fn best_neighbor(
    search: &mut Search<'_>,
    current: &Solution,
    tabu: &VecDeque<TaskPair>,
    operator: Operator,
) -> Option<Neighbor> {
    let mut best = None;
    let criterion = search.criterion(CriterionSite::Tabu);
    // A vizinhança tabu admite perda de prêmio. O rank usa o prêmio e custo
    // totais para que o ramo que eleva o prêmio ao quadrado mantenha sua ordem.
    let rank = |status: TourStatus| {
        let score = f64::from(status.score);
        criterion.rank(score, score, status.cost)
    };
    let cost_limit = search.problem.tmax;
    let mut consider = |movement, pair, status: TourStatus| {
        if status.cost <= cost_limit
            && best.as_ref().is_none_or(|old: &Neighbor| {
                let order = rank(status).total_cmp(&rank(old.status));
                order.is_gt() || (order.is_eq() && better(status, old.status))
            })
        {
            best = Some(Neighbor {
                movement,
                pair,
                status,
            });
        }
    };
    let route = &current.route;
    let size = search.problem.len;
    let unvisited = || {
        let mut visited = vec![false; size];
        for &point in route {
            visited[usize::from(point)] = true;
        }
        visited
            .into_iter()
            .enumerate()
            .skip(2)
            .filter_map(|(index, used)| (!used).then_some(index as Point))
    };

    match operator {
        Operator::Insert => {
            'insert: for point in unvisited() {
                for index in 0..=route.len() {
                    // O artigo não especifica o segundo membro do par de inserção.
                    // Usamos o predecessor, incluindo a origem para a primeira posição.
                    let previous = index.checked_sub(1).map_or(0, |i| route[i]);
                    let pair = task_pair(previous, point);
                    if tabu.contains(&pair) {
                        continue;
                    }
                    let Some(status) = search.insertion(route, current.status, point, index) else {
                        break 'insert;
                    };
                    consider(Movement::Insert { point, index }, pair, status);
                }
            }
        }
        Operator::Swap => {
            let mut trial = route.clone();
            'swap: for (first, &left) in route.iter().enumerate() {
                for (second, &right) in route.iter().enumerate().skip(first + 1) {
                    let pair = task_pair(left, right);
                    if tabu.contains(&pair) {
                        continue;
                    }
                    trial.swap(first, second);
                    let Some(status) = search.evaluate(&trial) else {
                        break 'swap;
                    };
                    trial.swap(first, second);
                    consider(Movement::Swap { first, second }, pair, status);
                }
            }
        }
        Operator::Replace => {
            let mut trial = route.clone();
            'replace: for point in unvisited() {
                for (index, &removed) in route.iter().enumerate() {
                    let pair = task_pair(point, removed);
                    if tabu.contains(&pair) {
                        continue;
                    }
                    trial[index] = point;
                    let Some(status) = search.evaluate(&trial) else {
                        break 'replace;
                    };
                    trial[index] = removed;
                    consider(Movement::Replace { point, index }, pair, status);
                }
            }
        }
    }
    best
}

fn task_pair(one: Point, other: Point) -> TaskPair {
    (one.min(other), one.max(other))
}

fn keep_best(candidate: &Solution, best: &mut Solution, cost_limit: f64) {
    if candidate.status.cost <= cost_limit
        && (best.status.cost > cost_limit || better(candidate.status, best.status))
    {
        best.clone_from(candidate);
    }
}
