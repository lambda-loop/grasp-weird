//! GRASP-SR for the point orienteering problem.
//!
//! Keshtkaran and Ziarati (2016), <https://doi.org/10.1007/s10732-016-9316-7>.
//! The publisher preview describes the linear segment sweep. The remaining
//! algorithm follows the reconstruction by Le et al.
//! (<https://doi.org/10.1007/s42979-022-01205-x>) and the discrete steps of
//! Algorithms 1–3 by Štefaníková et al. (<https://doi.org/10.1145/3341105.3374010>).
//! Appendix 1 tests α = 0, 0.2, 0.4, 0.6, 0.8 and 1 as fractions of the
//! best available score gain, and recommends 0.2. The experiment that reports
//! the best of 5,000 generated solutions can be run with that many starts.

use std::ops::Range;

use rand::RngExt;

use crate::{Point, Problem, problem::TourStatus};

use super::{CriterionSite, Route, Search, better};

pub const APPENDIX_ALPHAS: [f64; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];

pub(super) fn solve_with_alpha(search: &mut Search<'_>, alpha: f64) -> Route {
    debug_assert!((0.0..=1.0).contains(&alpha));
    let mut best = Route::new();
    let initial_status = TourStatus {
        cost: search.problem.costs[(0, 1)],
        score: 0,
    };
    let mut best_status = initial_status;

    for _ in 0..search.iterations {
        if !search.start_build() {
            break;
        }
        let mut route = Route::new();
        let mut status = initial_status;
        extend_route(search, &mut route, &mut status, None, alpha);
        if route.is_empty() {
            break;
        }
        improve_route(search, &mut route, &mut status, alpha);
        search.record_build(&route, status);
        if status.cost <= search.problem.tmax && better(status, best_status) {
            best = route;
            best_status = status;
        }
    }

    best
}

struct Addition {
    point: Point,
    position: usize,
    removed: Range<usize>,
    status: TourStatus,
}

impl Addition {
    fn apply(self, route: &mut Route) {
        route.insert(self.position, self.point);
        route.drain(self.removed);
    }
}

fn extend_route(
    search: &mut Search<'_>,
    route: &mut Route,
    status: &mut TourStatus,
    blocked: Option<Point>,
    alpha: f64,
) {
    while let Some(addition) = pick_addition(search, route, *status, blocked, alpha) {
        let requires_exact_cost = !addition.removed.is_empty();
        let mut accepted_status = addition.status;
        addition.apply(route);
        if requires_exact_cost {
            // This removal already consumed its credit during the sweep.
            accepted_status.cost = search.problem.eval_route(route).total_consume;
        }
        *status = accepted_status;
        two_opt(search, route, status);
    }
}

fn pick_addition(
    search: &mut Search<'_>,
    route: &[Point],
    status: TourStatus,
    blocked: Option<Point>,
    alpha: f64,
) -> Option<Addition> {
    if search.exhausted() {
        return None;
    }

    let site = if blocked.is_some() {
        CriterionSite::Reconstruction
    } else {
        CriterionSite::Construction
    };
    let criterion = search.criterion(site);
    let rank = |after: TourStatus| {
        let gain = f64::from(after.score - status.score);
        criterion.rank(gain, gain, after.cost - status.cost)
    };
    let mut candidates = Vec::new();
    let mut unavailable = vec![false; search.problem.len];
    for &point in route {
        unavailable[usize::from(point)] = true;
    }
    if let Some(point) = blocked {
        unavailable[usize::from(point)] = true;
    }

    for (point, _) in unavailable
        .iter()
        .enumerate()
        .skip(2)
        .filter(|&(_, &used)| !used)
    {
        let point = point as Point;
        let Some((position, augmented, inserted)) =
            cheapest_insertion(search, route, status, point)
        else {
            break;
        };
        if inserted.cost <= search.problem.tmax {
            if better(inserted, status) {
                candidates.push(Addition {
                    point,
                    position,
                    removed: 0..0,
                    status: inserted,
                });
            }
        } else {
            repair_segments(search, &augmented, status, point, position, &mut candidates);
        }
    }

    if search.exhausted() {
        return candidates.into_iter().reduce(|best, candidate| {
            let order = rank(candidate.status).total_cmp(&rank(best.status));
            if order.is_gt() || (order.is_eq() && better(candidate.status, best.status)) {
                candidate
            } else {
                best
            }
        });
    }

    let maximum = candidates
        .iter()
        .map(|candidate| rank(candidate.status))
        .max_by(f64::total_cmp)?;
    let threshold = if maximum == f64::INFINITY {
        maximum
    } else {
        alpha * maximum
    };
    candidates.retain(|candidate| rank(candidate.status) >= threshold);
    let index = search.rng.random_range(0..candidates.len());
    Some(candidates.swap_remove(index))
}

fn cheapest_insertion(
    search: &mut Search<'_>,
    route: &[Point],
    status: TourStatus,
    point: Point,
) -> Option<(usize, Route, TourStatus)> {
    let mut position = 0;
    if !route.is_empty() {
        let mut least_cost = f64::INFINITY;
        for index in 0..=route.len() {
            let candidate = search.insertion(route, status, point, index)?;
            if candidate.cost < least_cost {
                least_cost = candidate.cost;
                position = index;
            }
        }
    }

    let mut augmented = route.to_vec();
    augmented.insert(position, point);
    let status = search.evaluate(&augmented)?;
    Some((position, augmented, status))
}

fn repair_segments(
    search: &mut Search<'_>,
    augmented: &[Point],
    current: TourStatus,
    point: Point,
    position: usize,
    candidates: &mut Vec<Addition>,
) {
    if search.exhausted() {
        return;
    }
    let problem = search.problem;
    let totals = SegmentTotals::new(problem, augmented);
    let mut end = 1;
    for start in 0..augmented.len() {
        // As in GRASP-SR, keep the right endpoint monotonic even for a
        // nonmetric matrix, in which case some repairs can be missed.
        end = end.max(start + 1);
        loop {
            if search.exhausted() {
                return;
            }
            search.evaluations += 1;
            let status = totals.without(problem, augmented, start..end, current.cost);
            if status.cost <= problem.tmax {
                if better(status, current) {
                    candidates.push(Addition {
                        point,
                        position,
                        removed: start..end,
                        status,
                    });
                }
                break;
            }
            if end == augmented.len() {
                break;
            }
            end += 1;
        }
    }
}

struct SegmentTotals {
    prefix: Vec<TourStatus>,
    suffix_cost: Vec<f64>,
    integer_arcs: bool,
}

impl SegmentTotals {
    fn new(problem: &Problem, route: &[Point]) -> Self {
        let mut prefix = Vec::with_capacity(route.len() + 1);
        let mut suffix_cost = vec![0.0; route.len() + 1];
        let mut status = TourStatus {
            cost: 0.0,
            score: 0,
        };
        prefix.push(status);
        let mut integer_arcs = true;
        let mut previous = 0;
        for &point in route {
            let point = usize::from(point);
            let arc = problem.costs[(previous, point)];
            status.cost += arc;
            status.score += u32::from(problem.scores[point]);
            prefix.push(status);
            integer_arcs &= arc.fract() == 0.0;
            previous = point;
        }
        let mut next = 1;
        for (index, &point) in route.iter().enumerate().rev() {
            let point = usize::from(point);
            let arc = problem.costs[(point, next)];
            suffix_cost[index] = arc + suffix_cost[index + 1];
            integer_arcs &= arc.fract() == 0.0;
            next = point;
        }

        Self {
            prefix,
            suffix_cost,
            integer_arcs,
        }
    }

    fn without(
        &self,
        problem: &Problem,
        route: &[Point],
        removed: Range<usize>,
        incumbent_cost: f64,
    ) -> TourStatus {
        let previous = if removed.start == 0 {
            0
        } else {
            usize::from(route[removed.start - 1])
        };
        let next = route.get(removed.end).copied().map_or(1, usize::from);
        let bridge = problem.costs[(previous, next)];
        let before = self.prefix[removed.start];
        let after = self.prefix[removed.end];
        let score = self.prefix[route.len()].score - (after.score - before.score);
        let mut cost = before.cost + bridge + self.suffix_cost[removed.end];

        // All parsed arc costs are nonnegative. Integer OPLib tours with
        // representable sums are exact. Near a comparison boundary for a
        // noninteger tour, use the same summation order as eval_route.
        let exact = self.integer_arcs && bridge.fract() == 0.0 && cost <= (1u64 << 53) as f64;
        let rounding = 4.0 * f64::EPSILON * (route.len() + 2) as f64 * cost.max(1.0);
        if !exact
            && (!cost.is_finite()
                || (cost - problem.tmax).abs() <= rounding
                || (cost - incumbent_cost).abs() <= rounding)
        {
            let mut previous = 0;
            cost = 0.0;
            for next in route[..removed.start]
                .iter()
                .chain(&route[removed.end..])
                .copied()
                .map(usize::from)
                .chain(std::iter::once(1))
            {
                cost += problem.costs[(previous, next)];
                previous = next;
            }
        }

        TourStatus { cost, score }
    }
}

fn improve_route(search: &mut Search<'_>, route: &mut Route, status: &mut TourStatus, alpha: f64) {
    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::LocalExchange);
        let rank = |after: TourStatus| {
            let gain = f64::from(after.score - status.score);
            criterion.rank(gain, gain, after.cost - status.cost)
        };
        let mut best_trial = None;
        let mut best_status = *status;
        for position in 0..route.len() {
            let mut trial = route.clone();
            let blocked = trial.remove(position);
            let Some(mut trial_status) = search.evaluate(&trial) else {
                break;
            };
            two_opt(search, &mut trial, &mut trial_status);
            extend_route(search, &mut trial, &mut trial_status, Some(blocked), alpha);
            if trial_status.cost <= search.problem.tmax && better(trial_status, *status) {
                let order = rank(trial_status).total_cmp(&rank(best_status));
                if best_trial.is_none()
                    || order.is_gt()
                    || (order.is_eq() && better(trial_status, best_status))
                {
                    best_trial = Some(trial);
                    best_status = trial_status;
                }
            }
        }
        let Some(best_trial) = best_trial else {
            return;
        };
        *route = best_trial;
        *status = best_status;
    }
}

fn two_opt(search: &mut Search<'_>, route: &mut Route, status: &mut TourStatus) {
    let mut best = *status;
    let mut reversal = None;
    'scan: for start in 0..route.len() {
        for end in start + 1..route.len() {
            route[start..=end].reverse();
            let trial = search.evaluate(route);
            route[start..=end].reverse();
            let Some(trial) = trial else {
                break 'scan;
            };
            if trial.cost < best.cost {
                reversal = Some(start..=end);
                best = trial;
            }
        }
    }
    if let Some(reversal) = reversal {
        route[reversal].reverse();
        *status = best;
    }
}

#[cfg(test)]
mod tests {
    use grid::Grid;
    use rand::{SeedableRng, rngs::SmallRng};

    use crate::Problem;

    use super::{
        APPENDIX_ALPHAS, Search, SegmentTotals, pick_addition, repair_segments, solve_with_alpha,
    };

    fn search(problem: &Problem, iterations: usize) -> Search<'_> {
        Search {
            problem,
            rng: SmallRng::seed_from_u64(1),
            iterations,
            evaluation_limit: None,
            evaluations: 0,
            build_limit: None,
            builds: 0,
            marginal: Default::default(),
            trace: None,
        }
    }

    #[test]
    fn repairs_an_over_budget_insertion_with_a_contiguous_removal() {
        let problem = Problem::from_classical("8\n0 0 0\n0 0 0\n2 0 2\n3 0 3\n0 4 10\n");
        let mut search = search(&problem, 1);
        let mut route = vec![2, 3];
        let status = search.evaluate(&route).unwrap();
        let addition = pick_addition(&mut search, &route, status, None, 0.2).unwrap();

        assert_eq!(addition.status.score, 10);
        assert_eq!(addition.status.cost, 8.0);
        addition.apply(&mut route);
        assert_eq!(route, [4]);
    }

    #[test]
    fn applies_each_alpha_in_the_appendix() {
        let problem = Problem::from_classical(
            "10\n0 0 0\n0 0 0\n1 0 10\n1 0 8\n1 0 6\n1 0 4\n1 0 2\n1 0 1\n",
        );
        for alpha in APPENDIX_ALPHAS {
            let mut search = search(&problem, 1);
            let status = search.evaluate(&[]).unwrap();
            let addition = pick_addition(&mut search, &[], status, None, alpha).unwrap();
            assert!(f64::from(addition.status.score) >= 10.0 * alpha);
        }
    }

    #[test]
    fn counts_segment_candidates_and_checks_the_true_budget_on_nonmetric_costs() {
        let len = 6;
        let mut costs = Grid::init(len, len, 40.0);
        for (from, to, cost) in [
            (0, 1, 20.0),
            (0, 2, 0.1),
            (0, 4, 0.2),
            (2, 3, 0.3),
            (2, 4, 0.2),
            (3, 4, 15.0),
            (3, 5, 1.0),
            (4, 5, 0.3),
            (5, 1, 0.4),
        ] {
            costs[(from, to)] = cost;
        }
        let problem = Problem {
            costs,
            len,
            scores: vec![0, 0, 2, 2, 4, 8],
            tmax: 1.0,
        };
        let augmented = [2, 3, 4, 5];
        let totals = SegmentTotals::new(&problem, &augmented);
        let amended = problem.eval_route(&[2, 4, 5]);
        let segment = totals.without(&problem, &augmented, 1..2, 2.0);
        assert_eq!(segment.cost, amended.total_consume);
        assert_eq!(segment.score, amended.total_score);

        let mut search = search(&problem, 1);
        let current = search.evaluate(&[2, 3, 5]).unwrap();
        search.evaluation_limit = Some(search.evaluations + 6);
        let mut candidates = Vec::new();
        repair_segments(&mut search, &augmented, current, 4, 2, &mut candidates);
        assert_eq!(search.evaluations, 7);
        assert_eq!(candidates.len(), 2);
        let mut route = vec![2, 3, 5];
        candidates.pop().unwrap().apply(&mut route);
        assert_eq!(route, [2, 4, 5]);
        assert!(problem.eval_route(&route).total_consume <= problem.tmax);
    }

    #[test]
    fn accepts_five_thousand_starts_in_the_paper_protocol() {
        let problem = Problem::from_classical("2\n0 0 0\n0 0 0\n1 0 10\n");
        let mut search = search(&problem, 5_000);
        assert_eq!(solve_with_alpha(&mut search, 0.2), [2]);
        assert_eq!(search.evaluations, 10_000);
        assert_eq!(search.builds, 5_000);
    }
}
