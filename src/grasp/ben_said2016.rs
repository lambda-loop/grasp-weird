//! AIDCH de Ben-Said et al. (2016), especializado para uma rota sem demanda.

use rand::RngExt;

use crate::Point;
use crate::problem::TourStatus;

use super::{CriterionSite, Route, Search, Solution, better, shorten};

const INITIAL_DESTRUCTION: usize = 3;
const REBUILDS: usize = 5;

#[derive(Clone, Copy)]
pub(super) struct Parameters {
    pub(super) adaptive_construction: bool,
    pub(super) adaptive_destruction: bool,
    /// Largura da janela de amostragem de β, denotada por ϕ no artigo.
    pub(super) sampling_width: f64,
    /// Usa n iterações sem melhora, como na calibração de ϕ da seção 4.1.
    pub(super) fast_stagnation: bool,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            adaptive_construction: true,
            adaptive_destruction: true,
            sampling_width: 0.1,
            fast_stagnation: false,
        }
    }
}

pub(super) fn solve(search: &mut Search<'_>, adaptive_construction: bool) -> Route {
    solve_with_parameters(
        search,
        Parameters {
            adaptive_construction,
            ..Parameters::default()
        },
    )
}

pub(super) fn solve_without_adaptive_destruction(search: &mut Search<'_>) -> Route {
    solve_with_parameters(
        search,
        Parameters {
            adaptive_destruction: false,
            ..Parameters::default()
        },
    )
}

pub(super) fn solve_with_parameters(search: &mut Search<'_>, parameters: Parameters) -> Route {
    let Some(status) = search.evaluate(&[]) else {
        return Vec::new();
    };
    let initial = Solution {
        route: Vec::new(),
        status,
    };
    let mut exponent = 0.5;
    let mut current = rebuild(search, &initial, &mut exponent, parameters);
    let mut best = current.clone();
    let mut destruction = INITIAL_DESTRUCTION;
    let visits = search.problem.len - 2;
    let max_stagnation = if parameters.fast_stagnation {
        visits
    } else {
        visits.saturating_mul(visits)
    };
    let mut stagnation = 0;

    for _ in 0..search.iterations {
        if search.exhausted()
            || search.builds_remaining() == 0
            || current.route.len() == visits
            || (search.build_limit.is_none() && stagnation == max_stagnation)
        {
            break;
        }
        let evaluations_before = search.used();
        let mut partial = current.clone();
        let limit = destruction.min(partial.route.len());
        if limit > 0 {
            for _ in 0..search.rng.random_range(1..=limit) {
                let remove = search.rng.random_range(0..partial.route.len());
                partial.route.remove(remove);
            }
            let Some(status) = search.evaluate(&partial.route) else {
                break;
            };
            partial.status = status;
        }
        shorten(search, &mut partial);
        current = rebuild(search, &partial, &mut exponent, parameters);
        if search.used() == evaluations_before {
            break;
        }
        let improved = current.status.cost <= search.problem.tmax
            && (best.status.cost > search.problem.tmax || better(current.status, best.status));
        let repeats_best =
            current.status.score == best.status.score && current.status.cost == best.status.cost;
        if improved {
            best = current.clone();
            stagnation = 0;
        } else {
            stagnation += 1;
        }
        if parameters.adaptive_destruction {
            if improved || repeats_best {
                destruction = INITIAL_DESTRUCTION;
            } else {
                destruction = (destruction + 1).min(visits);
            }
        }
    }

    best.route
}

fn rebuild(
    search: &mut Search<'_>,
    origin: &Solution,
    exponent: &mut f64,
    parameters: Parameters,
) -> Solution {
    let mut best = origin.clone();
    let mut winning_exponent = *exponent;
    let criterion = search.criterion(CriterionSite::Reconstruction);
    let rank = |status: TourStatus| criterion.rank(0.0, f64::from(status.score), status.cost);
    let mut best_rank = rank(best.status);
    let range = if parameters.adaptive_construction {
        let radius = parameters.sampling_width.max(0.0) / 2.0;
        (*exponent - radius).max(0.0)..=(*exponent + radius).min(1.0)
    } else {
        0.0..=1.0
    };
    for _ in 0..REBUILDS {
        if !search.start_build() {
            break;
        }
        let sample = search.rng.random_range(range.clone());
        let candidate = best_insertion(search, origin.clone(), sample);
        search.record_build(&candidate.route, candidate.status);
        let candidate_rank = rank(candidate.status);
        if candidate.status.cost <= search.problem.tmax
            && (best.status.cost > search.problem.tmax
                || candidate_rank > best_rank
                || (candidate_rank == best_rank && better(candidate.status, best.status)))
        {
            best = candidate;
            best_rank = candidate_rank;
            winning_exponent = sample;
        }
    }
    *exponent = winning_exponent;
    best
}

fn best_insertion(search: &mut Search<'_>, mut solution: Solution, exponent: f64) -> Solution {
    let mut visited = vec![false; search.problem.len];
    for &point in &solution.route {
        visited[usize::from(point)] = true;
    }

    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::Construction);
        let mut best: Option<(usize, usize, TourStatus, f64)> = None;
        'moves: for (point, &present) in visited.iter().enumerate().skip(2) {
            let reward = f64::from(search.problem.scores[point]);
            if present || reward == 0.0 {
                continue;
            }
            for index in 0..=solution.route.len() {
                let Some(status) =
                    search.insertion(&solution.route, solution.status, point as Point, index)
                else {
                    break 'moves;
                };
                if status.cost <= search.problem.tmax {
                    // Um delta negativo não consome orçamento nas instâncias arredondadas.
                    let delta = (status.cost - solution.status.cost).max(0.0);
                    let original = reward / (1.0 + delta).powf(exponent);
                    let desirability = criterion.rank(original, reward, delta);
                    if best.is_none_or(|(_, _, incumbent, rank)| {
                        desirability > rank
                            || (desirability == rank && status.cost < incumbent.cost)
                    }) {
                        best = Some((point, index, status, desirability));
                    }
                }
            }
        }
        let Some((point, index, status, _)) = best else {
            break;
        };
        solution.route.insert(index, point as Point);
        visited[point] = true;
        solution.status = status;
    }
    solution
}
