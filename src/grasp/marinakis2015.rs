//! MemGRASP, Marinakis et al. (2015), seção 3.

use rand::RngExt;

use crate::Point;
use crate::problem::TourStatus;

use super::{CriterionSite, Route, Search, Solution, better, shorten};

const POPULATION_SIZE: usize = 20;
const RCL_SIZE: usize = 4;

#[derive(Clone, Copy)]
enum Construction {
    Greedy,
    Random,
    Grasp,
}

pub(super) fn solve(search: &mut Search<'_>) -> Route {
    let all_points = vec![true; search.problem.len];
    let mut population = Vec::with_capacity(POPULATION_SIZE + 2);
    let mut missing_seeds = Vec::new();
    for member in 0..POPULATION_SIZE {
        let construction = match member {
            0 => Construction::Greedy,
            index if index < POPULATION_SIZE / 2 => Construction::Random,
            _ => Construction::Grasp,
        };
        let Some(solution) = seed(search, &all_points, construction) else {
            break;
        };
        if !add_member(&mut population, solution, search.problem.tmax)
            && !matches!(construction, Construction::Greedy)
        {
            missing_seeds.push(construction);
        }
    }
    // Para cada vaga restante, repetimos uma vez o construtor original da vaga.
    // A instância pode admitir menos de 20 caminhos viáveis distintos.
    for construction in missing_seeds {
        let Some(solution) = seed(search, &all_points, construction) else {
            break;
        };
        add_member(&mut population, solution, search.problem.tmax);
    }

    let mut best_discarded: Option<Solution> = None;
    for _ in 0..search.iterations {
        if population.len() < 2
            || search.problem.len < 4
            || search.exhausted()
            || search.builds_remaining() == 0
        {
            break;
        }
        let first = select_parent(search, &population, None);
        let second = select_parent(search, &population, Some(first));
        let cut = search.rng.random_range(3..search.problem.len);
        let mut left = membership(search.problem.len, &population[first].route);
        let mut right = membership(search.problem.len, &population[second].route);
        left[cut..].swap_with_slice(&mut right[cut..]);

        for genes in [&left, &right] {
            let Some(mut child) = construct(search, genes, Construction::Greedy, false) else {
                break;
            };
            if repair(search, &mut child) {
                improve(search, &mut child);
                search.record_build(&child.route, child.status);
                add_member(&mut population, child, search.problem.tmax);
            }
        }
        let criterion = search.criterion(CriterionSite::Survivors);
        let rank = |status: TourStatus| criterion.rank(0.0, f64::from(status.score), status.cost);
        population.sort_unstable_by(|left, right| {
            rank(right.status)
                .total_cmp(&rank(left.status))
                .then_with(|| right.status.score.cmp(&left.status.score))
                .then_with(|| left.status.cost.total_cmp(&right.status.cost))
                .then_with(|| left.route.cmp(&right.route))
        });
        if !criterion.is_original() && population.len() > POPULATION_SIZE {
            for discarded in population.drain(POPULATION_SIZE..) {
                if best_discarded
                    .as_ref()
                    .is_none_or(|incumbent| better(discarded.status, incumbent.status))
                {
                    best_discarded = Some(discarded);
                }
            }
        }
        population.truncate(POPULATION_SIZE);
    }

    population
        .into_iter()
        .chain(best_discarded)
        .reduce(|best, candidate| {
            if better(candidate.status, best.status) {
                candidate
            } else {
                best
            }
        })
        .map_or_else(Vec::new, |solution| solution.route)
}

fn seed(search: &mut Search<'_>, allowed: &[bool], construction: Construction) -> Option<Solution> {
    let mut solution = construct(search, allowed, construction, true)?;
    improve(search, &mut solution);
    search.record_build(&solution.route, solution.status);
    Some(solution)
}

fn construct(
    search: &mut Search<'_>,
    allowed: &[bool],
    rule: Construction,
    require_feasible: bool,
) -> Option<Solution> {
    if !search.start_build() {
        return None;
    }
    let mut solution = Solution {
        route: Vec::new(),
        status: search.evaluate(&[])?,
    };
    let mut available = allowed.to_vec();
    let mut candidates = Vec::new();
    while !search.exhausted() {
        let last = solution.route.last().copied().map_or(0, usize::from);
        for (index, &unused) in available.iter().enumerate().skip(2) {
            if !unused {
                continue;
            }
            let point = index as Point;
            let Some(assessment) = search.insertion(
                &solution.route,
                solution.status,
                point,
                solution.route.len(),
            ) else {
                break;
            };
            if !require_feasible || assessment.cost <= search.problem.tmax {
                candidates.push((point, assessment));
            }
        }
        if candidates.is_empty() {
            break;
        }
        let criterion = (!matches!(rule, Construction::Random))
            .then(|| search.criterion(CriterionSite::Construction));
        let priority = |candidate: &(Point, TourStatus)| {
            criterion.map_or(0.0, |criterion| {
                criterion.rank(
                    0.0,
                    f64::from(search.problem.scores[usize::from(candidate.0)]),
                    candidate.1.cost - solution.status.cost,
                )
            })
        };
        let rank = |left: &(Point, TourStatus), right: &(Point, TourStatus)| {
            let preference = priority(right).total_cmp(&priority(left));
            let left = usize::from(left.0);
            let right = usize::from(right.0);
            preference
                .then_with(|| search.problem.scores[right].cmp(&search.problem.scores[left]))
                .then_with(|| {
                    search.problem.costs[(last, left)]
                        .total_cmp(&search.problem.costs[(last, right)])
                })
                .then_with(|| left.cmp(&right))
        };
        let (point, assessment) = match rule {
            Construction::Greedy => *candidates.iter().min_by(|left, right| rank(left, right))?,
            Construction::Random => candidates[search.rng.random_range(0..candidates.len())],
            Construction::Grasp => {
                candidates.sort_unstable_by(rank);
                let size = RCL_SIZE.min(candidates.len());
                candidates[search.rng.random_range(0..size)]
            }
        };
        solution.route.push(point);
        solution.status = assessment;
        available[usize::from(point)] = false;
        candidates.clear();
    }
    Some(solution)
}

fn improve(search: &mut Search<'_>, solution: &mut Solution) {
    let mut visited = membership(search.problem.len, &solution.route);
    while !search.exhausted() {
        shorten(search, solution);
        let criterion = search.criterion(CriterionSite::LocalInsert);
        let rank = |status: TourStatus| {
            criterion.rank(
                0.0,
                f64::from(status.score - solution.status.score),
                status.cost - solution.status.cost,
            )
        };
        let mut best = None;
        for (point, &present) in visited.iter().enumerate().skip(2) {
            if present || search.problem.scores[point] == 0 {
                continue;
            }
            for index in 0..=solution.route.len() {
                let Some(status) =
                    search.insertion(&solution.route, solution.status, point as Point, index)
                else {
                    break;
                };
                if status.cost <= search.problem.tmax
                    && best.is_none_or(|(_, _, incumbent)| {
                        let candidate_rank = rank(status);
                        let incumbent_rank = rank(incumbent);
                        candidate_rank > incumbent_rank
                            || (candidate_rank == incumbent_rank && better(status, incumbent))
                    })
                {
                    best = Some((point, index, status));
                }
            }
            if search.exhausted() {
                break;
            }
        }
        let Some((point, index, status)) = best else {
            break;
        };
        visited[point] = true;
        solution.route.insert(index, point as Point);
        solution.status = status;
    }
}

fn repair(search: &mut Search<'_>, solution: &mut Solution) -> bool {
    if solution.status.cost > search.problem.tmax {
        shorten(search, solution);
    }
    while solution.status.cost > search.problem.tmax {
        let criterion = search.criterion(CriterionSite::Repair);
        if criterion.is_original() {
            let removal = solution
                .route
                .iter()
                .enumerate()
                .min_by_key(|&(_, point)| search.problem.scores[usize::from(*point)]);
            let Some((index, _)) = removal else {
                return false;
            };
            solution.route.remove(index);
            let Some(status) = search.evaluate(&solution.route) else {
                return false;
            };
            solution.status = status;
            continue;
        }

        let mut best: Option<(usize, TourStatus, f64)> = None;
        for index in 0..solution.route.len() {
            let point = solution.route.remove(index);
            let candidate = search.evaluate(&solution.route);
            solution.route.insert(index, point);
            let Some(status) = candidate else { break };
            let loss = f64::from(solution.status.score - status.score);
            let saving = solution.status.cost - status.cost;
            let rank = criterion.rank(loss, loss, saving);
            if best.is_none_or(|(_, other, priority)| {
                rank < priority || (rank == priority && better(status, other))
            }) {
                best = Some((index, status, rank));
            }
        }
        let Some((index, status, _)) = best else {
            return false;
        };
        solution.route.remove(index);
        solution.status = status;
    }
    true
}

fn membership(size: usize, route: &[Point]) -> Vec<bool> {
    let mut visited = vec![false; size];
    for &point in route {
        visited[usize::from(point)] = true;
    }
    visited
}

fn select_parent(
    search: &mut Search<'_>,
    population: &[Solution],
    exclude: Option<usize>,
) -> usize {
    let criterion = search.criterion(CriterionSite::Parents);
    let selectable = population
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != exclude);
    if !criterion.is_original() {
        let mut weights: Vec<_> = selectable
            .clone()
            .map(|(index, solution)| {
                let score = f64::from(solution.status.score);
                (index, criterion.rank(score, score, solution.status.cost))
            })
            .collect();
        let highest = weights
            .iter()
            .map(|&(_, weight)| weight)
            .fold(0.0, f64::max);
        if highest.is_infinite() {
            weights.retain(|&(_, weight)| weight == highest);
            return weights[search.rng.random_range(0..weights.len())].0;
        }
        if highest > 0.0 {
            for (_, weight) in &mut weights {
                *weight /= highest;
            }
            let total: f64 = weights.iter().map(|&(_, w)| w).sum();
            let mut draw = search.rng.random_range(0.0..total);
            for &(index, weight) in &weights {
                if draw < weight {
                    return index;
                }
                draw -= weight;
            }
            return weights
                .iter()
                .rfind(|&&(_, weight)| weight > 0.0)
                .unwrap()
                .0;
        }
    }
    let total: u64 = selectable
        .clone()
        .map(|(_, s)| u64::from(s.status.score))
        .sum();
    if total == 0 {
        return selectable
            .map(|(index, _)| index)
            .nth(
                search
                    .rng
                    .random_range(0..population.len() - usize::from(exclude.is_some())),
            )
            .unwrap();
    }
    let mut draw = search.rng.random_range(0..total);
    for (index, solution) in selectable {
        let score = u64::from(solution.status.score);
        if draw < score {
            return index;
        }
        draw -= score;
    }
    unreachable!("o sorteio está dentro da soma dos pesos")
}

fn add_member(population: &mut Vec<Solution>, solution: Solution, limit: f64) -> bool {
    if solution.status.cost <= limit
        && !population.iter().any(|other| other.route == solution.route)
    {
        population.push(solution);
        true
    } else {
        false
    }
}
