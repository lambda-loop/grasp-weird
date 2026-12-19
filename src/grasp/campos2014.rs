//! GRASP e path relinking de Campos, Martí, Sánchez-Oro e Duarte (2014).
//! Referência: <https://doi.org/10.1057/jors.2013.156>.

use std::cmp::Reverse;
use std::collections::{HashSet, VecDeque};

use rand::RngExt;

use crate::{Point, Problem, problem::TourStatus};

use super::{CriterionSite, Route, Search, Solution, better};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Construction {
    C1,
    C2,
    C3,
    C4,
}

pub const EXPERIMENT_SAMPLES: usize = 100;
pub const TABLE1_ALPHAS: [f64; 4] = [0.2, 0.4, 0.6, 0.8];
pub const TABLE2_CONFIGURATIONS: [(Construction, f64); 5] = [
    (Construction::C1, 0.2),
    (Construction::C1, 0.4),
    (Construction::C1, 0.6),
    (Construction::C2, 0.2),
    (Construction::C3, 0.2),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConstructionStatistics {
    pub samples: usize,
    pub mean_score: f64,
    pub mean_diversity: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Construction,
    LocalSearch,
    PathRelinking,
}

impl Mode {
    fn grasp(path_relinking: bool) -> Self {
        if path_relinking {
            Self::PathRelinking
        } else {
            Self::LocalSearch
        }
    }
}

#[derive(Clone, Copy)]
struct Insertion {
    point: Point,
    index: usize,
    status: TourStatus,
}

impl Insertion {
    fn apply(self, solution: &mut Solution) {
        solution.route.insert(self.index, self.point);
        solution.status = self.status;
    }
}

// O teto da primeira fase preserva créditos para o pós-processamento.
struct Phase<'search, 'problem> {
    search: &'search mut Search<'problem>,
    end: u64,
}

impl Phase<'_, '_> {
    fn has_credit(&self) -> bool {
        self.search.used() < self.end && !self.search.exhausted()
    }

    fn evaluate(&mut self, route: &[Point]) -> Option<TourStatus> {
        if !self.has_credit() {
            return None;
        }
        self.search.evaluate(route)
    }

    fn insertion(&mut self, solution: &Solution, point: Point, index: usize) -> Option<TourStatus> {
        if !self.has_credit() {
            return None;
        }
        self.search
            .insertion(&solution.route, solution.status, point, index)
    }
}

pub fn solve(
    search: &mut Search<'_>,
    construction: Construction,
    alpha: f64,
    path_relinking: bool,
) -> Route {
    solve_with(
        search,
        &[(construction, alpha)],
        Mode::grasp(path_relinking),
    )
}

pub fn solve_construction(
    search: &mut Search<'_>,
    construction: Construction,
    alpha: f64,
) -> Route {
    solve_with(search, &[(construction, alpha)], Mode::Construction)
}

/// Alterna as construções C1 e C2 com α = 0,2, identificadas na seção 3.1.
/// A alternância dá o mesmo peso às duas construções.
pub fn solve_combined(search: &mut Search<'_>, path_relinking: bool) -> Route {
    solve_with(
        search,
        &[(Construction::C1, 0.2), (Construction::C2, 0.2)],
        Mode::grasp(path_relinking),
    )
}

/// Estatísticas de uma instância na Tabela 1, com uma amostra por construção completa.
/// Para o protocolo do artigo, configure `search.iterations` com `EXPERIMENT_SAMPLES`.
pub fn construction_statistics(
    search: &mut Search<'_>,
    construction: Construction,
    alpha: f64,
) -> Option<ConstructionStatistics> {
    let mut phase = Phase {
        search,
        end: u64::MAX,
    };
    let problem = phase.search.problem;
    let empty = Solution {
        route: Route::new(),
        status: phase.evaluate(&[])?,
    };
    let mut samples: Vec<Route> = Vec::new();
    let mut score_sum = 0.0;
    let mut diversity_sum = 0.0;
    for _ in 0..phase.search.iterations {
        if !phase.search.start_build() {
            break;
        }
        let mut solution = empty.clone();
        if !construct(&mut phase, &mut solution, construction, alpha) {
            break;
        }
        phase.search.record_build(&solution.route, solution.status);
        if solution.status.cost <= problem.tmax {
            score_sum += f64::from(solution.status.score);
            let present = membership(problem.len, &solution.route);
            diversity_sum += samples
                .iter()
                .map(|other| diversity(&present, solution.route.len(), other))
                .sum::<f64>();
            samples.push(solution.route);
        }
    }
    let count = samples.len();
    if count == 0 {
        return None;
    }
    Some(ConstructionStatistics {
        samples: count,
        mean_score: score_sum / count as f64,
        mean_diversity: (count >= 2)
            .then(|| diversity_sum / (count as f64 * (count - 1) as f64 / 2.0)),
    })
}

fn diversity(present: &[bool], size: usize, other: &[Point]) -> f64 {
    let total = size + other.len();
    if total == 0 {
        return 0.0;
    }
    let common = other
        .iter()
        .filter(|&&point| present[usize::from(point)])
        .count();
    (total - 2 * common) as f64 / total as f64
}

fn solve_with(search: &mut Search<'_>, constructions: &[(Construction, f64)], mode: Mode) -> Route {
    let end = match search.limit() {
        Some(limit) if mode == Mode::PathRelinking => limit - search.remaining() / 4,
        Some(limit) => limit,
        None => u64::MAX,
    };
    let mut phase = Phase { search, end };
    let Some(status) = phase.evaluate(&[]) else {
        return Vec::new();
    };
    let problem = phase.search.problem;
    if problem.len == 2 {
        return Vec::new();
    }
    let empty = Solution {
        route: Vec::new(),
        status,
    };
    let mut best = (status.cost <= problem.tmax).then(|| empty.clone());
    let mut pool = Vec::new();
    let mut seen = HashSet::new();

    for &(construction, alpha) in constructions.iter().cycle().take(phase.search.iterations) {
        if !phase.has_credit() || !phase.search.start_build() {
            break;
        }
        let mut solution = empty.clone();
        construct(&mut phase, &mut solution, construction, alpha);
        if solution.status.cost <= problem.tmax {
            keep_best(&mut best, &solution, problem);
            if mode != Mode::Construction {
                improve(&mut phase, &mut solution);
                keep_best(&mut best, &solution, problem);
            }
            phase.search.record_build(&solution.route, solution.status);
            if mode == Mode::PathRelinking && seen.insert(solution.route.clone()) {
                pool.push(solution);
            }
        }
    }

    if mode == Mode::PathRelinking {
        phase.end = u64::MAX;
        for solution in &mut pool {
            two_opt(&mut phase, solution);
            keep_best(&mut best, solution, problem);
        }
        'pairs: for (index, source) in pool.iter().enumerate() {
            for guide in &pool[index + 1..] {
                for (source, guide) in [(source, guide), (guide, source)] {
                    if !phase.has_credit() {
                        break 'pairs;
                    }
                    if let Some(mut solution) = relink(&mut phase, source, guide) {
                        keep_best(&mut best, &solution, problem);
                        if solution.status.score > source.status.score
                            || solution.status.score > guide.status.score
                        {
                            improve(&mut phase, &mut solution);
                            keep_best(&mut best, &solution, problem);
                        }
                    }
                }
            }
        }
    }

    best.map_or_else(Vec::new, |solution| solution.route)
}

fn construct(
    phase: &mut Phase<'_, '_>,
    solution: &mut Solution,
    method: Construction,
    alpha: f64,
) -> bool {
    let problem = phase.search.problem;
    let mut present = membership(problem.len, &solution.route);
    let mut candidates = Vec::with_capacity(problem.len - 2);
    loop {
        let criterion = phase.search.criterion(CriterionSite::Construction);
        candidates.clear();
        let mut complete = true;
        for (node, &visited) in present.iter().enumerate().skip(2) {
            if visited {
                continue;
            }
            let (insertion, scanned_all_positions) =
                cheapest_insertion(phase, solution, node as Point);
            if let Some(insertion) = insertion
                && insertion.status.cost <= problem.tmax
            {
                let score = f64::from(problem.scores[node]);
                let delta = match method {
                    Construction::C1 | Construction::C2 if criterion.is_original() => 0.0,
                    _ => insertion_cost(problem, &solution.route, insertion),
                };
                let original = match method {
                    Construction::C1 | Construction::C2 => score,
                    Construction::C3 | Construction::C4 => {
                        if delta != 0.0 {
                            score / delta
                        } else if score > 0.0 {
                            f64::INFINITY
                        } else {
                            // Convenciona prioridade zero para o indeterminado 0/0.
                            0.0
                        }
                    }
                };
                candidates.push((insertion, criterion.rank(original, score, delta)));
            }
            if !scanned_all_positions {
                complete = false;
                break;
            }
        }
        if candidates.is_empty() {
            return complete;
        }
        let insertion = choose_candidate(phase.search, &mut candidates, method, alpha);
        present[usize::from(insertion.point)] = true;
        insertion.apply(solution);
        if !complete {
            return false;
        }
    }
}

fn choose_candidate(
    search: &mut Search<'_>,
    candidates: &mut Vec<(Insertion, f64)>,
    method: Construction,
    alpha: f64,
) -> Insertion {
    match method {
        Construction::C1 | Construction::C3 => {
            if alpha > 0.0 {
                let max = candidates
                    .iter()
                    .map(|(_, priority)| *priority)
                    .fold(f64::NEG_INFINITY, f64::max);
                // Com máximo negativo, o limiar do artigo pode ficar acima de todos os candidatos.
                let threshold = (alpha * max).min(max);
                candidates.retain(|(_, priority)| *priority >= threshold);
            }
            candidates[search.rng.random_range(0..candidates.len())].0
        }
        Construction::C2 | Construction::C4 => {
            // C4 usa teto. O artigo informa apenas a fração para C2.
            let size = candidates.len();
            let sample_size = ((alpha * size as f64).ceil() as usize).clamp(1, size);
            let mut best = 0;
            for index in 0..sample_size {
                let selected = search.rng.random_range(index..size);
                candidates.swap(index, selected);
                if candidates[index].1 > candidates[best].1 {
                    best = index;
                }
            }
            candidates[best].0
        }
    }
}

fn cheapest_insertion(
    phase: &mut Phase<'_, '_>,
    solution: &Solution,
    point: Point,
) -> (Option<Insertion>, bool) {
    let mut best: Option<Insertion> = None;
    for index in 0..=solution.route.len() {
        let Some(status) = phase.insertion(solution, point, index) else {
            return (best, false);
        };
        if best.is_none_or(|insertion| status.cost < insertion.status.cost) {
            best = Some(Insertion {
                point,
                index,
                status,
            });
        }
    }
    (best, true)
}

fn insertion_cost(problem: &Problem, route: &[Point], insertion: Insertion) -> f64 {
    let index = insertion.index;
    let before = index.checked_sub(1).map_or(0, |i| usize::from(route[i]));
    let after = route.get(index).copied().map_or(1, usize::from);
    let point = usize::from(insertion.point);
    problem.costs[(before, point)] + problem.costs[(point, after)] - problem.costs[(before, after)]
}

fn improve(phase: &mut Phase<'_, '_>, solution: &mut Solution) {
    two_opt(phase, solution);
    let problem = phase.search.problem;
    let mut present = membership(problem.len, &solution.route);
    let mut exchanged = false;
    while phase.has_credit() {
        let mut improved = false;
        // As inserções podem deslocar o índice do próximo vértice da passada.
        let pass = solution.route.clone();
        for point in pass {
            let index = solution
                .route
                .iter()
                .position(|&node| node == point)
                .unwrap();
            if exchange(phase, solution, &mut present, index) {
                fill(phase, solution, &mut present);
                improved = true;
                exchanged = true;
            }
            if !phase.has_credit() {
                break;
            }
        }
        if !improved {
            break;
        }
    }
    if exchanged {
        two_opt(phase, solution);
    }
}

fn exchange(
    phase: &mut Phase<'_, '_>,
    solution: &mut Solution,
    present: &mut [bool],
    index: usize,
) -> bool {
    let problem = phase.search.problem;
    let criterion = phase.search.criterion(CriterionSite::LocalExchange);
    let old = solution.route[index];
    let mut best = None;
    for (node, &visited) in present.iter().enumerate().skip(2) {
        if visited || problem.scores[node] < problem.scores[usize::from(old)] {
            continue;
        }
        let point = node as Point;
        solution.route[index] = point;
        let status = phase.evaluate(&solution.route);
        solution.route[index] = old;
        let Some(status) = status else { break };
        if status.cost <= problem.tmax && better(status, solution.status) {
            let gain = f64::from(status.score - solution.status.score);
            let delta = status.cost - solution.status.cost;
            let rank = criterion.rank(gain, gain, delta);
            if best.is_none_or(|(_, previous, previous_rank)| {
                rank > previous_rank || rank == previous_rank && better(status, previous)
            }) {
                best = Some((point, status, rank));
            }
        }
    }
    let Some((point, status, _)) = best else {
        return false;
    };
    solution.route[index] = point;
    solution.status = status;
    present[usize::from(old)] = false;
    present[usize::from(point)] = true;
    true
}

fn fill(phase: &mut Phase<'_, '_>, solution: &mut Solution, present: &mut [bool]) {
    let tmax = phase.search.problem.tmax;
    while phase.has_credit() {
        let criterion = phase.search.criterion(CriterionSite::LocalInsert);
        let mut best = None;
        for (node, &visited) in present.iter().enumerate().skip(2) {
            if visited {
                continue;
            }
            if let (Some(insertion), _) = cheapest_insertion(phase, solution, node as Point)
                && insertion.status.cost <= tmax
            {
                let gain = f64::from(insertion.status.score - solution.status.score);
                let delta = if criterion.is_original() {
                    0.0
                } else {
                    insertion_cost(phase.search.problem, &solution.route, insertion)
                };
                let rank = criterion.rank(-insertion.status.cost, gain, delta);
                if best.is_none_or(|(_, previous_rank)| rank > previous_rank) {
                    best = Some((insertion, rank));
                }
            }
            if !phase.has_credit() {
                break;
            }
        }
        let Some((insertion, _)) = best else { break };
        present[usize::from(insertion.point)] = true;
        insertion.apply(solution);
    }
}

fn two_opt(phase: &mut Phase<'_, '_>, solution: &mut Solution) {
    'search: while phase.has_credit() {
        for first in 0..solution.route.len() {
            for last in first + 1..solution.route.len() {
                solution.route[first..=last].reverse();
                let status = phase.evaluate(&solution.route);
                if let Some(status) = status
                    && status.cost < solution.status.cost
                    && status.cost <= phase.search.problem.tmax
                {
                    solution.status = status;
                    continue 'search;
                }
                solution.route[first..=last].reverse();
                if status.is_none() {
                    return;
                }
            }
        }
        return;
    }
}

fn relink(phase: &mut Phase<'_, '_>, source: &Solution, guide: &Solution) -> Option<Solution> {
    let problem = phase.search.problem;
    let source_nodes = membership(problem.len, &source.route);
    let guide_nodes = membership(problem.len, &guide.route);
    let mut incoming = difference(&guide.route, &source_nodes);
    incoming.sort_by_key(|&point| Reverse(problem.scores[usize::from(point)]));
    let mut incoming = VecDeque::from(incoming);
    let mut outgoing = difference(&source.route, &guide_nodes);
    outgoing.sort_by_key(|&point| problem.scores[usize::from(point)]);
    let mut outgoing = VecDeque::from(outgoing);

    let mut current = source.clone();
    let mut best = None;
    'walk: while let Some(insertion) = relink_insertion(phase, &current, &mut incoming) {
        insertion.apply(&mut current);
        while current.status.cost > problem.tmax {
            if outgoing.is_empty() {
                break;
            }
            if !relink_remove(phase, &mut current, &mut outgoing) {
                break 'walk;
            }
        }
        keep_best(&mut best, &current, problem);
    }
    best
}

fn relink_insertion(
    phase: &mut Phase<'_, '_>,
    current: &Solution,
    incoming: &mut VecDeque<Point>,
) -> Option<Insertion> {
    if incoming.is_empty() || !phase.has_credit() {
        return None;
    }
    let criterion = phase.search.criterion(CriterionSite::RelinkInsert);
    if criterion.is_original() {
        return cheapest_insertion(phase, current, incoming.pop_front()?).0;
    }

    let mut best = None;
    for (index, &point) in incoming.iter().enumerate() {
        let (Some(insertion), _) = cheapest_insertion(phase, current, point) else {
            break;
        };
        let gain = f64::from(insertion.status.score - current.status.score);
        let delta = insertion_cost(phase.search.problem, &current.route, insertion);
        let rank = criterion.rank(gain, gain, delta);
        if best.is_none_or(|(_, _, previous)| rank > previous) {
            best = Some((index, insertion, rank));
        }
        if !phase.has_credit() {
            break;
        }
    }
    let (index, insertion, _) = best?;
    incoming.remove(index);
    Some(insertion)
}

fn relink_remove(
    phase: &mut Phase<'_, '_>,
    current: &mut Solution,
    outgoing: &mut VecDeque<Point>,
) -> bool {
    if !phase.has_credit() {
        return false;
    }
    let criterion = phase.search.criterion(CriterionSite::RelinkRemove);
    if criterion.is_original() {
        let point = outgoing
            .pop_front()
            .expect("vértice disponível para remoção");
        let index = current
            .route
            .iter()
            .position(|&node| node == point)
            .unwrap();
        current.route.remove(index);
        let Some(status) = phase.evaluate(&current.route) else {
            return false;
        };
        current.status = status;
        return true;
    }

    let mut best = None;
    for (queue_index, &point) in outgoing.iter().enumerate() {
        let index = current
            .route
            .iter()
            .position(|&node| node == point)
            .unwrap();
        current.route.remove(index);
        let status = phase.evaluate(&current.route);
        current.route.insert(index, point);
        let Some(status) = status else { break };
        let loss = f64::from(current.status.score - status.score);
        let saving = current.status.cost - status.cost;
        let rank = criterion.rank(loss, loss, saving);
        if best.is_none_or(|(_, _, _, previous)| rank < previous) {
            best = Some((queue_index, index, status, rank));
        }
        if !phase.has_credit() {
            break;
        }
    }
    let Some((queue_index, index, status, _)) = best else {
        return false;
    };
    outgoing.remove(queue_index);
    current.route.remove(index);
    current.status = status;
    true
}

fn membership(size: usize, route: &[Point]) -> Vec<bool> {
    let mut present = vec![false; size];
    for &point in route {
        present[usize::from(point)] = true;
    }
    present
}

fn difference(route: &[Point], other: &[bool]) -> Vec<Point> {
    route
        .iter()
        .copied()
        .filter(|&point| !other[usize::from(point)])
        .collect()
}

fn keep_best(best: &mut Option<Solution>, candidate: &Solution, problem: &Problem) {
    if candidate.status.cost > problem.tmax
        || best
            .as_ref()
            .is_some_and(|solution| candidate.status.score < solution.status.score)
    {
        return;
    }
    let status = TourStatus {
        cost: problem.eval_route(&candidate.route).total_consume,
        score: candidate.status.score,
    };
    if status.cost <= problem.tmax
        && best
            .as_ref()
            .is_none_or(|solution| better(status, solution.status))
    {
        *best = Some(Solution {
            route: candidate.route.clone(),
            status,
        });
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::SmallRng};

    use super::*;

    fn search(problem: &Problem, evaluation_limit: Option<u64>) -> Search<'_> {
        Search {
            problem,
            rng: SmallRng::seed_from_u64(1),
            iterations: EXPERIMENT_SAMPLES,
            evaluation_limit,
            evaluations: 0,
            build_limit: None,
            builds: 0,
            marginal: Default::default(),
            trace: None,
        }
    }

    #[test]
    fn table_one_averages_all_samples_and_pairs() {
        let instance = Problem::parse_classical("2\n0 0 0\n0 0 0\n-1 0 4\n1 0 8").unwrap();
        let problem = &instance.problem;
        let stats =
            construction_statistics(&mut search(problem, None), Construction::C1, 0.2).unwrap();

        assert_eq!(stats.samples, 100);
        assert!(stats.mean_score > 4.0 && stats.mean_score < 8.0);
        let high_scores = ((stats.mean_score - 4.0) * 25.0).round();
        let distinct_pairs = high_scores * (100.0 - high_scores);
        assert_eq!(stats.mean_diversity, Some(distinct_pairs / 4_950.0));
        let best = solve_construction(&mut search(problem, None), Construction::C1, 0.2);
        assert_eq!(problem.eval_route(&best).total_score, 8);
    }

    #[test]
    fn table_one_excludes_interrupted_samples() {
        let instance = Problem::parse_classical("2\n0 0 0\n0 0 0\n-1 0 4\n1 0 8").unwrap();
        let problem = &instance.problem;
        assert!(
            construction_statistics(&mut search(problem, Some(4)), Construction::C1, 0.2).is_none()
        );
        let complete =
            construction_statistics(&mut search(problem, Some(5)), Construction::C1, 0.2).unwrap();
        let interrupted =
            construction_statistics(&mut search(problem, Some(6)), Construction::C1, 0.2).unwrap();
        assert_eq!(complete.samples, 1);
        assert_eq!(complete.mean_diversity, None);
        assert_eq!(interrupted, complete);
    }

    #[test]
    fn diversity_matches_the_worked_example() {
        let first = [7, 10, 4, 8, 3, 12, 20];
        let second = [12, 3, 9, 11, 7];
        let present = membership(22, &first);
        assert_eq!(diversity(&present, first.len(), &second), 0.5);
        let reordered = [3, 4, 7, 8, 10, 12, 20];
        assert_eq!(diversity(&present, first.len(), &reordered), 0.0);
    }
}
