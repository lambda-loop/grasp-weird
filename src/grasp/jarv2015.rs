//! Järv (2015), §§2.1–2.3 e 3.1.

use std::collections::HashSet;
use std::sync::Mutex;
use std::thread;

use rand::{RngExt, SeedableRng, rngs::SmallRng};

use super::{Criterion, CriterionSite, Route, Search, Solution, better};
use crate::Point;
use crate::problem::TourStatus;

// A tabela 2.1 lista estes nove valores e indica m = 10.
const ALPHAS: [f64; 9] = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];
// Järv indica atualizações periódicas. Usamos o intervalo de Prais e Ribeiro.
const UPDATE_EVERY: usize = 100;
// §2.1 e §2.3 definem a política do conjunto de elite. Estes valores são locais.
const ELITE_SIZE: usize = 10;
const MAX_SIMILARITY: f64 = 0.8;

pub const DEFAULT_WORKERS: usize = 23;
pub const MAX_WORKERS: usize = 128;

#[derive(Clone, Copy)]
pub enum Mode {
    Independent,
    TrajectoryRejoining,
    PathRelinking,
}

pub fn solve_parallel(search: &mut Search<'_>, mode: Mode, workers: usize) -> Route {
    let global_best = Mutex::new(None);
    let elite = Mutex::new(Vec::with_capacity(ELITE_SIZE));
    let run = |search: &mut Search<'_>| match mode {
        Mode::Independent => solve(search),
        Mode::TrajectoryRejoining => solve_ils(search, Some(&global_best)),
        Mode::PathRelinking => solve_pr(search, &elite),
    };
    let workers = workers
        .min(usize::try_from(search.remaining()).unwrap_or(usize::MAX))
        .min(usize::try_from(search.builds_remaining()).unwrap_or(usize::MAX));
    if workers == 0 {
        return Vec::new();
    }
    if workers == 1 {
        return run(search);
    }

    let best = thread::scope(|scope| {
        let mut tasks = Vec::with_capacity(workers);
        let problem = search.problem;
        let budget = search.limit().map(|_| search.remaining());
        let build_budget = search.build_limit.map(|_| search.builds_remaining());
        let iterations = search.iterations;
        let marginal = search.marginal;
        let trace = search.trace;
        let run = &run;
        for index in 0..workers as u64 {
            let worker_seed = search.rng.random::<u64>();
            let share = |total| {
                let workers = workers as u64;
                total / workers + u64::from(index < total % workers)
            };
            let worker_budget = budget.map(share);
            let worker_build_budget = build_budget.map(share);
            tasks.push(scope.spawn(move || {
                let mut worker = Search {
                    problem,
                    rng: SmallRng::seed_from_u64(worker_seed),
                    iterations,
                    evaluation_limit: worker_budget,
                    evaluations: 0,
                    build_limit: worker_build_budget,
                    builds: 0,
                    marginal,
                    trace,
                };
                let route = run(&mut worker);
                (route, worker.evaluations, worker.builds)
            }));
        }

        let mut best: Option<Solution> = None;
        for task in tasks {
            let (route, used, builds) = task.join().expect("worker de Järv");
            search.evaluations = search.evaluations.saturating_add(used);
            search.builds = search.builds.saturating_add(builds);
            let result = problem.eval_route(&route);
            let status = TourStatus {
                cost: result.total_consume,
                score: result.total_score,
            };
            if status.cost <= problem.tmax
                && best
                    .as_ref()
                    .is_none_or(|known| better(status, known.status))
            {
                best = Some(Solution { route, status });
            }
        }
        best
    });
    best.map_or_else(Route::new, |solution| solution.route)
}

pub fn solve(search: &mut Search<'_>) -> Route {
    solve_ils(search, None)
}

fn solve_ils(search: &mut Search<'_>, global_best: Option<&Mutex<Option<Solution>>>) -> Route {
    let mut route = Route::new();
    let mut best = Route::new();
    let Some(mut status) = search.evaluate(&route) else {
        return best;
    };
    let mut best_status = (status.cost <= search.problem.tmax).then_some(status);
    let mut means = [0.0; ALPHAS.len()];
    let mut samples = [0usize; ALPHAS.len()];
    let mut weights = [1.0; ALPHAS.len()];

    for iteration in 0..search.iterations {
        if !search.start_build() {
            break;
        }
        let arm = select_alpha(search, &weights);
        construct(search, &mut route, &mut status, ALPHAS[arm]);
        search.record_build(&route, status);

        // A busca 2-opt de §3.1 pertence ao GRASP-PR. Aqui o passo ILS remove
        // vértices e carrega a rota parcial para a construção seguinte.
        if status.cost <= search.problem.tmax {
            if best_status.is_none_or(|known| status.score > known.score) {
                best_status = Some(status);
                best.clone_from(&route);
            }
            samples[arm] += 1;
            means[arm] += (f64::from(status.score) - means[arm]) / samples[arm] as f64;
        }

        let best_score = best_status.map_or(0, |known| known.score);
        if (iteration + 1).is_multiple_of(UPDATE_EVERY) && best_score > 0 {
            for (index, weight) in weights.iter_mut().enumerate() {
                if samples[index] > 0 {
                    *weight = (means[index] / f64::from(best_score)).powi(2);
                }
            }
            if weights.iter().all(|&weight| weight == 0.0) {
                weights.fill(1.0);
            }
        }

        if let Some(global_best) = global_best {
            let mut global_best = global_best.lock().expect("monitor de GRILS-T");
            if let Some(known) = global_best.as_ref()
                && best_status.is_none_or(|ours| known.status.score > ours.score)
            {
                best_status = Some(known.status);
                best.clone_from(&known.route);
                route.clone_from(&known.route);
                status = known.status;
            } else if let Some(ours) = best_status
                && global_best
                    .as_ref()
                    .is_none_or(|known| ours.score > known.status.score)
            {
                *global_best = Some(Solution {
                    route: best.clone(),
                    status: ours,
                });
            }
        }

        if search.exhausted()
            || search.builds_remaining() == 0
            || route.is_empty()
            || iteration + 1 == search.iterations
        {
            break;
        }
        // Com custos arredondados ou não métricos, remover um vértice pode
        // aumentar o custo da rota. Nesse caso preservamos a rota anterior.
        let mut partial = route.clone();
        perturb(search, &mut partial);
        let Some(partial_status) = search.evaluate(&partial) else {
            break;
        };
        if partial_status.cost <= search.problem.tmax {
            route = partial;
            status = partial_status;
        }
    }

    best
}

fn select_alpha(search: &mut Search<'_>, weights: &[f64; ALPHAS.len()]) -> usize {
    let total = weights.iter().sum::<f64>();
    let mut draw = search.rng.random::<f64>() * total;
    for (index, &weight) in weights.iter().enumerate() {
        if draw < weight {
            return index;
        }
        draw -= weight;
    }
    // Protege o limite superior contra arredondamento em ponto flutuante.
    weights.iter().rposition(|&weight| weight > 0.0).unwrap()
}

#[derive(Clone, Copy)]
struct Candidate {
    point: Point,
    index: usize,
    status: TourStatus,
    heuristic: f64,
}

fn construct(search: &mut Search<'_>, route: &mut Route, status: &mut TourStatus, alpha: f64) {
    let mut visited = vec![false; search.problem.len];
    for &point in route.iter() {
        visited[usize::from(point)] = true;
    }
    let mut candidates = Vec::with_capacity(search.problem.len - 2);
    let cost_limit = search.problem.tmax;

    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::Construction);
        for (point_index, &already_visited) in visited.iter().enumerate().skip(2) {
            if already_visited {
                continue;
            }
            let point = point_index as Point;
            if let Some(candidate) =
                best_insertion(search, route, *status, point, cost_limit, criterion)
            {
                candidates.push(candidate);
            }
            if search.exhausted() {
                break;
            }
        }

        if candidates.is_empty() {
            break;
        }
        let (minimum, maximum) = candidates
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), candidate| {
                (lo.min(candidate.heuristic), hi.max(candidate.heuristic))
            });
        let threshold = if alpha == 1.0 {
            minimum
        } else if maximum.is_infinite() {
            maximum
        } else {
            maximum - alpha * (maximum - minimum)
        };
        candidates.retain(|candidate| candidate.heuristic >= threshold);
        let picked = candidates[search.rng.random_range(0..candidates.len())];
        visited[usize::from(picked.point)] = true;
        route.insert(picked.index, picked.point);
        *status = picked.status;
        candidates.clear();
    }
}

fn best_insertion(
    search: &mut Search<'_>,
    route: &[Point],
    status: TourStatus,
    point: Point,
    cost_limit: f64,
    criterion: Criterion,
) -> Option<Candidate> {
    let mut cheapest: Option<(usize, TourStatus)> = None;
    for index in 0..=route.len() {
        let Some(inserted) = search.insertion(route, status, point, index) else {
            break;
        };
        if inserted.cost.is_finite()
            && inserted.cost <= cost_limit
            && cheapest.is_none_or(|(_, best)| inserted.cost < best.cost)
        {
            cheapest = Some((index, inserted));
        }
    }
    let (index, inserted) = cheapest?;
    let prize = f64::from(search.problem.scores[usize::from(point)]);
    let delta = inserted.cost - status.cost;
    Some(Candidate {
        point,
        index,
        status: inserted,
        heuristic: criterion.rank(efficiency(prize, delta), prize, delta),
    })
}

fn efficiency(prize: f64, cost: f64) -> f64 {
    // §3.5 usa um piso positivo para custos marginais não positivos.
    prize / cost.max(f64::EPSILON)
}

fn perturb(search: &mut Search<'_>, route: &mut Route) {
    let size = route.len();
    // A tese especifica o viés, sem detalhar a distribuição de β.
    let count = search
        .rng
        .random_range(1..=size)
        .min(search.rng.random_range(1..=size));
    for _ in 0..count {
        let draw = search.rng.random_range(0..=route.len());
        let index = if draw == route.len() {
            // A entrada extra duplica a chance de remover o menor prêmio.
            preferred_perturbation(search, route)
        } else {
            draw
        };
        route.remove(index);
    }
}

fn preferred_perturbation(search: &mut Search<'_>, route: &[Point]) -> usize {
    let criterion = search.criterion(CriterionSite::Perturbation);
    let scores = &search.problem.scores;
    let original = route
        .iter()
        .enumerate()
        .min_by_key(|&(_, &point)| scores[usize::from(point)])
        .unwrap()
        .0;
    if criterion.is_original() {
        return original;
    }

    let costs = &search.problem.costs;
    let mut best = None;
    let mut previous = 0;
    for (index, &point) in route.iter().enumerate() {
        if search.exhausted() {
            break;
        }
        search.evaluations += 1;
        let next = route.get(index + 1).copied().map_or(1, usize::from);
        let point = usize::from(point);
        let loss = f64::from(scores[point]);
        let saving = (costs[(previous, point)] + costs[(point, next)]) - costs[(previous, next)];
        let rank = criterion.rank(loss, loss, saving);
        if best.is_none_or(|(_, previous_rank)| rank < previous_rank) {
            best = Some((index, rank));
        }
        previous = point;
    }
    best.map_or(original, |(index, _)| index)
}

pub fn solve_path_relinking(search: &mut Search<'_>) -> Route {
    solve_pr(search, &Mutex::new(Vec::with_capacity(ELITE_SIZE)))
}

fn solve_pr(search: &mut Search<'_>, elite: &Mutex<Vec<Solution>>) -> Route {
    let Some(initial) = search.evaluate(&[]) else {
        return Route::new();
    };
    let mut best = Solution {
        route: Route::new(),
        status: initial,
    };
    for _ in 0..search.iterations {
        if !search.start_build() {
            break;
        }
        let mut solution = Solution {
            route: Route::new(),
            status: initial,
        };
        let alpha = search.rng.random::<f64>();
        construct(search, &mut solution.route, &mut solution.status, alpha);
        if solution.route.is_empty() {
            break;
        }
        two_opt(search, &mut solution);

        if !search.exhausted() {
            let guiding = {
                let elite = elite.lock().expect("monitor de GRASP-PR");
                (!elite.is_empty()).then(|| elite[search.rng.random_range(0..elite.len())].clone())
            };
            if let Some(guiding) = guiding {
                solution = mixed_relinking(search, solution, &guiding);
            }
        }
        search.record_build(&solution.route, solution.status);
        if best.status.cost > search.problem.tmax || better(solution.status, best.status) {
            best.clone_from(&solution);
        }
        update_elite(
            search,
            &mut elite.lock().expect("monitor de GRASP-PR"),
            solution,
        );
    }

    best.route
}

fn mixed_relinking(search: &mut Search<'_>, mut active: Solution, guiding: &Solution) -> Solution {
    let mut best = active.clone();
    let mut other = guiding.clone();
    'relink: while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::RelinkInsert);
        let visited: HashSet<_> = active.route.iter().copied().collect();
        let mut preferred: Option<Candidate> = None;
        for &point in &other.route {
            if !visited.contains(&point)
                && let Some(candidate) = best_insertion(
                    search,
                    &active.route,
                    active.status,
                    point,
                    f64::INFINITY,
                    criterion,
                )
                && preferred.is_none_or(|old| candidate.heuristic > old.heuristic)
            {
                preferred = Some(candidate);
            }
            if search.exhausted() {
                break;
            }
        }
        let Some(candidate) = preferred else { break };
        active.route.insert(candidate.index, candidate.point);
        active.status = candidate.status;

        let guiding_vertices: HashSet<_> = other.route.iter().copied().collect();
        if active.status.cost <= search.problem.tmax {
            two_opt(search, &mut active);
        }
        while active.status.cost > search.problem.tmax {
            if !remove_for_repair(search, &mut active, &guiding_vertices) {
                break 'relink;
            }
            two_opt(search, &mut active);
        }
        if better(active.status, best.status) {
            best.clone_from(&active);
        }
        std::mem::swap(&mut active, &mut other);
    }
    best
}

fn remove_for_repair(
    search: &mut Search<'_>,
    solution: &mut Solution,
    guiding: &HashSet<Point>,
) -> bool {
    let criterion = search.criterion(CriterionSite::RelinkRemove);
    let mut worst = None;
    for index in 0..solution.route.len() {
        let point = solution.route[index];
        if guiding.contains(&point) {
            continue;
        }
        solution.route.remove(index);
        let removed = search.evaluate(&solution.route);
        solution.route.insert(index, point);
        let Some(removed) = removed else { break };
        let prize = f64::from(search.problem.scores[usize::from(point)]);
        let saving = solution.status.cost - removed.cost;
        let heuristic = criterion.rank(efficiency(prize, saving), prize, saving);
        if worst.is_none_or(|(_, _, value): (usize, TourStatus, f64)| heuristic < value) {
            worst = Some((index, removed, heuristic));
        }
    }
    let Some((index, status, _)) = worst else {
        return false;
    };
    solution.route.remove(index);
    solution.status = status;
    true
}

fn two_opt(search: &mut Search<'_>, solution: &mut Solution) {
    'improve: loop {
        for start in 0..solution.route.len() {
            for end in start + 1..solution.route.len() {
                solution.route[start..=end].reverse();
                let reversed = search.evaluate(&solution.route);
                if let Some(reversed) = reversed
                    && reversed.cost < solution.status.cost
                {
                    solution.status = reversed;
                    continue 'improve;
                }
                solution.route[start..=end].reverse();
                if search.exhausted() {
                    return;
                }
            }
        }
        return;
    }
}

fn update_elite(search: &mut Search<'_>, elite: &mut Vec<Solution>, candidate: Solution) {
    if elite.iter().any(|entry| entry.route == candidate.route) {
        return;
    }
    if elite.len() < ELITE_SIZE {
        elite.push(candidate);
        return;
    }

    let points: HashSet<_> = candidate.route.iter().copied().collect();
    let similarity = |entry: &Solution| {
        let common = entry
            .route
            .iter()
            .filter(|&&point| points.contains(&point))
            .count();
        2.0 * common as f64 / (candidate.route.len() + entry.route.len()) as f64
    };
    let better_than_all = elite
        .iter()
        .all(|entry| candidate.status.score > entry.status.score);
    if better_than_all || elite.iter().any(|entry| similarity(entry) < MAX_SIMILARITY) {
        let criterion = search.criterion(CriterionSite::Elite);
        let rank = |entry: &Solution| {
            let gain = f64::from(candidate.status.score - entry.status.score);
            let delta = candidate.status.cost - entry.status.cost;
            criterion.rank(similarity(entry), gain, delta)
        };
        let replace = elite
            .iter()
            .enumerate()
            .filter(|(_, entry)| candidate.status.score > entry.status.score)
            .max_by(|(_, first), (_, second)| rank(first).total_cmp(&rank(second)));
        if let Some((index, _)) = replace {
            elite[index] = candidate;
        }
    }
}
