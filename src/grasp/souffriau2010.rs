//! GRASP and path relinking for the one-route case of Souffriau et al.
//!
//! See <https://doi.org/10.1016/j.cor.2009.05.002> and Souffriau's thesis, §3.5
//! (<https://lirias.kuleuven.be/retrieve/14ab8307-b30b-4f5e-a49f-b96d9c6cefe8#page=85>).
//! Swap in §3.3 exchanges visits between different tours and is vacuous for
//! one route. The remaining local neighborhoods use best improvement, with
//! score first and route cost as the tie-breaker.

use std::collections::HashSet;

use rand::RngExt;

use crate::{Point, problem::TourStatus};

use super::{Criterion, CriterionSite, Route, Search, Solution, better};

const FAST_STALL_LIMIT: usize = 10;
const SLOW_STALL_LIMIT: usize = 300;
const ELITE_CAPACITY: usize = 5;
const SIMILARITY_LIMIT: f64 = 0.9;

#[derive(Clone, Copy)]
struct Insertion {
    point: Point,
    position: usize,
    status: TourStatus,
}

impl Insertion {
    fn apply(self, solution: &mut Solution) {
        solution.route.insert(self.position, self.point);
        solution.status = self.status;
    }

    fn efficiency(self, current: TourStatus) -> f64 {
        let added_cost = self.status.cost - current.cost;
        let gain = self.status.score - current.score;
        if added_cost > 0.0 {
            f64::from(gain) / added_cost
        } else if gain > 0 || added_cost < 0.0 {
            f64::INFINITY
        } else {
            0.0
        }
    }
}

struct Elite {
    solution: Solution,
    age: usize,
}

pub(super) fn solve(search: &mut Search<'_>, path_relinking: bool) -> Route {
    solve_with_stall_limit(search, path_relinking, FAST_STALL_LIMIT)
}

pub(super) fn solve_slow(search: &mut Search<'_>) -> Route {
    solve_with_stall_limit(search, true, SLOW_STALL_LIMIT)
}

fn solve_with_stall_limit(
    search: &mut Search<'_>,
    path_relinking: bool,
    stall_limit: usize,
) -> Route {
    let elite_age_limit = 10.max(stall_limit / 10);
    let empty = Solution {
        route: Route::new(),
        status: TourStatus {
            cost: search.problem.costs[(0, 1)],
            score: 0,
        },
    };
    let mut best = (empty.status.cost <= search.problem.tmax).then(|| empty.clone());
    let mut elite: Vec<Elite> = Vec::with_capacity(ELITE_CAPACITY);
    let mut stalled = 0;

    for _ in 0..search.iterations {
        if (search.build_limit.is_none() && stalled == stall_limit) || !search.start_build() {
            break;
        }

        let mut current = construct(search, empty.clone());
        if current.route.is_empty() {
            break;
        }
        local_search(search, &mut current);

        let mut iteration_best = current.clone();
        if path_relinking {
            for member in &mut elite {
                if similarity(&current.route, &member.solution.route) >= SIMILARITY_LIMIT {
                    continue;
                }
                for (start, guide) in [(&current, &member.solution), (&member.solution, &current)] {
                    if search.exhausted() {
                        break;
                    }
                    member.age += 1;
                    if let Some(candidate) = link(search, start, guide)
                        && better(candidate.status, iteration_best.status)
                    {
                        iteration_best = candidate;
                    }
                }
            }
            elite.retain(|member| member.age < elite_age_limit);
            update_elite(search, &mut elite, iteration_best.clone());
        }
        search.record_build(&iteration_best.route, iteration_best.status);

        if best
            .as_ref()
            .is_none_or(|best| better(iteration_best.status, best.status))
        {
            best = Some(iteration_best);
            stalled = 0;
        } else {
            stalled += 1;
        }
    }

    best.map_or_else(Route::new, |best| best.route)
}

fn construct(search: &mut Search<'_>, mut solution: Solution) -> Solution {
    let greediness: f64 = search.rng.random();
    let mut candidates = Vec::new();
    let mut unused = unused_mask(search.problem.len, &solution.route);
    let mut best = solution.clone();
    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::Construction);
        candidates.clear();
        'moves: for (point, &available) in unused.iter().enumerate().skip(2) {
            if !available {
                continue;
            }
            let point = point as Point;
            for position in 0..=solution.route.len() {
                let Some(status) =
                    search.insertion(&solution.route, solution.status, point, position)
                else {
                    break 'moves;
                };
                if status.cost <= search.problem.tmax {
                    let insertion = Insertion {
                        point,
                        position,
                        status,
                    };
                    let rank = criterion.rank(
                        insertion.efficiency(solution.status),
                        f64::from(status.score - solution.status.score),
                        status.cost - solution.status.cost,
                    );
                    candidates.push((rank, insertion));
                }
            }
        }
        if candidates.is_empty() {
            break;
        }

        let (_, insertion) = if search.exhausted() {
            *candidates
                .iter()
                .max_by(|left, right| {
                    let preferred = if criterion.is_original() {
                        std::cmp::Ordering::Equal
                    } else {
                        left.0.total_cmp(&right.0)
                    };
                    preferred
                        .then_with(|| left.1.status.score.cmp(&right.1.status.score))
                        .then_with(|| right.1.status.cost.total_cmp(&left.1.status.cost))
                })
                .expect("the candidate list is nonempty")
        } else {
            let (min, max) = candidates
                .iter()
                .map(|&(rank, _)| rank)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), rank| {
                    (min.min(rank), max.max(rank))
                });
            // §3.5.1 gives the threshold as greediness times the range.
            let threshold = if max.is_infinite() {
                max
            } else {
                greediness * (max - min)
            };
            candidates.retain(|&(rank, _)| rank >= threshold);
            candidates[search.rng.random_range(0..candidates.len())]
        };
        unused[usize::from(insertion.point)] = false;
        insertion.apply(&mut solution);
        if better(solution.status, best.status) {
            best.clone_from(&solution);
        }
    }
    best
}

fn local_search(search: &mut Search<'_>, solution: &mut Solution) {
    while !search.exhausted() {
        let before = solution.status;
        two_opt(search, solution);
        replace(search, solution);

        let unused = unused_mask(search.problem.len, &solution.route);
        let points = (2..unused.len())
            .filter(|&point| unused[point])
            .map(|point| point as Point);
        let mut best = solution.status;
        let mut movement = None;
        let criterion = search.criterion(CriterionSite::LocalInsert);
        for point in points {
            if let Some(insertion) = cheapest_insertion(search, solution, point)
                && insertion.status.cost <= search.problem.tmax
                && prefer_improvement(criterion, solution.status, insertion.status, best)
            {
                best = insertion.status;
                movement = Some(insertion);
            }
            if search.exhausted() {
                break;
            }
        }
        if let Some(movement) = movement {
            movement.apply(solution);
        }
        if !better(solution.status, before) {
            break;
        }
    }
}

fn prefer_improvement(
    criterion: Criterion,
    baseline: TourStatus,
    candidate: TourStatus,
    incumbent: TourStatus,
) -> bool {
    if !better(candidate, baseline) {
        return false;
    }
    let rank = |status: TourStatus| {
        criterion.rank(
            0.0,
            f64::from(status.score - baseline.score),
            status.cost - baseline.cost,
        )
    };
    let candidate_rank = rank(candidate);
    let incumbent_rank = rank(incumbent);
    candidate_rank > incumbent_rank
        || (candidate_rank == incumbent_rank && better(candidate, incumbent))
}

fn two_opt(search: &mut Search<'_>, solution: &mut Solution) {
    let mut status = solution.status;
    let mut reversal = None;
    'moves: for first in 0..solution.route.len() {
        for last in first + 1..solution.route.len() {
            let range = first..=last;
            solution.route[range.clone()].reverse();
            let candidate = search.evaluate(&solution.route);
            solution.route[range.clone()].reverse();
            let Some(candidate) = candidate else {
                break 'moves;
            };
            if candidate.cost < status.cost {
                status = candidate;
                reversal = Some(range);
            }
        }
    }
    if let Some(range) = reversal {
        solution.route[range].reverse();
        solution.status = status;
    }
}

fn replace(search: &mut Search<'_>, solution: &mut Solution) {
    let unused = unused_mask(search.problem.len, &solution.route);
    let scores = &search.problem.scores;
    let mut reduced = solution.clone();
    let mut best = solution.status;
    let mut movement = None;
    let criterion = search.criterion(CriterionSite::LocalExchange);
    for (index, &removed) in solution.route.iter().enumerate() {
        let old_score = scores[usize::from(removed)];
        let mut incoming = (2..unused.len())
            .filter(|&point| unused[point] && scores[point] > old_score)
            .map(|point| point as Point)
            .peekable();
        if incoming.peek().is_none() {
            continue;
        }

        reduced.route.clone_from(&solution.route);
        reduced.route.remove(index);
        let Some(status) = search.evaluate(&reduced.route) else {
            break;
        };
        reduced.status = status;
        for point in incoming {
            if let Some(insertion) = cheapest_insertion(search, &reduced, point)
                && insertion.status.cost <= search.problem.tmax
                && prefer_improvement(criterion, solution.status, insertion.status, best)
            {
                best = insertion.status;
                movement = Some((index, insertion));
            }
            if search.exhausted() {
                break;
            }
        }
    }
    if let Some((index, insertion)) = movement {
        solution.route.remove(index);
        insertion.apply(solution);
    }
}

fn cheapest_insertion(
    search: &mut Search<'_>,
    solution: &Solution,
    point: Point,
) -> Option<Insertion> {
    let mut best: Option<Insertion> = None;
    for position in 0..=solution.route.len() {
        let Some(status) = search.insertion(&solution.route, solution.status, point, position)
        else {
            break;
        };
        if best.is_none_or(|best| status.cost < best.status.cost) {
            best = Some(Insertion {
                point,
                position,
                status,
            });
        }
    }
    best
}

fn link(search: &mut Search<'_>, start: &Solution, guide: &Solution) -> Option<Solution> {
    let mut current = start.clone();
    let mut best: Option<Solution> = None;
    let unused = unused_mask(search.problem.len, &start.route);
    let mut pending: Route = guide
        .route
        .iter()
        .copied()
        .filter(|&point| unused[usize::from(point)])
        .collect();

    while !pending.is_empty() && !search.exhausted() {
        let criterion = search.criterion(CriterionSite::RelinkInsert);
        let mut next: Option<(f64, Insertion)> = None;
        for &point in &pending {
            if let Some(insertion) = cheapest_insertion(search, &current, point) {
                let rank = criterion.rank(
                    insertion.efficiency(current.status),
                    f64::from(insertion.status.score - current.status.score),
                    insertion.status.cost - current.status.cost,
                );
                if next.is_none_or(|(best, move_)| {
                    rank > best || (rank == best && better(insertion.status, move_.status))
                }) {
                    next = Some((rank, insertion));
                }
            }
            if search.exhausted() {
                break;
            }
        }
        let Some((_, insertion)) = next else { break };
        insertion.apply(&mut current);
        pending.retain(|&point| point != insertion.point);

        if !repair(search, &mut current) {
            break;
        }
        local_search(search, &mut current);
        if best
            .as_ref()
            .is_none_or(|best| better(current.status, best.status))
        {
            best = Some(current.clone());
        }
        let unused = unused_mask(search.problem.len, &current.route);
        pending.retain(|&point| unused[usize::from(point)]);
    }
    best
}

fn repair(search: &mut Search<'_>, solution: &mut Solution) -> bool {
    while solution.status.cost > search.problem.tmax {
        let criterion = search.criterion(CriterionSite::RelinkRemove);
        let mut movement: Option<(f64, usize, TourStatus)> = None;
        for position in 0..solution.route.len() {
            let point = solution.route.remove(position);
            let status = search.evaluate(&solution.route);
            solution.route.insert(position, point);
            let Some(status) = status else { break };

            let saving = if status.cost == solution.status.cost {
                0.0
            } else {
                solution.status.cost - status.cost
            };
            let loss = solution.status.score - status.score;
            let original = if loss > 0 {
                saving / f64::from(loss)
            } else if saving > 0.0 {
                f64::INFINITY
            } else {
                saving
            };
            let rank = if criterion.is_original() {
                original
            } else {
                -criterion.rank(0.0, f64::from(loss), saving)
            };
            if movement.is_none_or(|(best, _, report)| {
                rank.total_cmp(&best).is_gt() || (rank == best && better(status, report))
            }) {
                movement = Some((rank, position, status));
            }
        }
        let Some((_, position, status)) = movement else {
            return false;
        };
        solution.route.remove(position);
        solution.status = status;
    }
    true
}

fn unused_mask(len: usize, route: &[Point]) -> Vec<bool> {
    let mut available = vec![true; len];
    for &point in route {
        available[usize::from(point)] = false;
    }
    available
}

fn similarity(first: &[Point], second: &[Point]) -> f64 {
    let total = first.len() + second.len();
    if total == 0 {
        return 1.0;
    }
    let first: HashSet<_> = first.iter().collect();
    let shared = second.iter().filter(|point| first.contains(point)).count();
    2.0 * shared as f64 / total as f64
}

fn update_elite(search: &mut Search<'_>, elite: &mut Vec<Elite>, solution: Solution) {
    if let Some(member) = elite
        .iter_mut()
        .find(|member| similarity(&solution.route, &member.solution.route) == 1.0)
    {
        if better(solution.status, member.solution.status) {
            *member = Elite { solution, age: 0 };
        }
        return;
    }
    if elite.len() < ELITE_CAPACITY {
        elite.push(Elite { solution, age: 0 });
        return;
    }
    let criterion = search.criterion(CriterionSite::Elite);
    let rank = |status: TourStatus| criterion.rank(0.0, f64::from(status.score), status.cost);
    let worst = elite
        .iter_mut()
        .min_by(|a, b| {
            rank(a.solution.status)
                .total_cmp(&rank(b.solution.status))
                .then_with(|| a.solution.status.score.cmp(&b.solution.status.score))
                .then_with(|| b.solution.status.cost.total_cmp(&a.solution.status.cost))
        })
        .expect("a full elite pool is nonempty");
    let candidate_rank = rank(solution.status);
    let worst_rank = rank(worst.solution.status);
    if candidate_rank > worst_rank
        || (candidate_rank == worst_rank && better(solution.status, worst.solution.status))
    {
        *worst = Elite { solution, age: 0 };
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::SmallRng};

    use crate::Problem;

    use super::{Search, Solution, link};

    #[test]
    fn relinking_inserts_a_guide_visit_and_repairs_the_budget() {
        let problem = Problem::from_classical("8\n0 0 0\n0 0 0\n2 0 2\n3 0 3\n0 4 20\n");
        let mut search = Search {
            problem: &problem,
            rng: SmallRng::seed_from_u64(1),
            iterations: 1,
            evaluation_limit: None,
            evaluations: 0,
            build_limit: None,
            builds: 0,
            marginal: Default::default(),
            trace: None,
        };
        let start = Solution {
            route: vec![2, 3],
            status: search.evaluate(&[2, 3]).unwrap(),
        };
        let guide = Solution {
            route: vec![4],
            status: search.evaluate(&[4]).unwrap(),
        };
        let best = link(&mut search, &start, &guide).unwrap();

        assert_eq!(best.route, [4]);
        assert_eq!(best.status.score, 20);
        assert_eq!(best.status.cost, 8.0);
    }
}
