//! GRASP de [Alonso et al. (CIT 2023)](https://dialnet.unirioja.es/servlet/articulo?codigo=9207195),
//! conforme a descrição pública na monografia da coautora
//! [Beatriz Gutiérrez Fuerte (2025)](https://riull.ull.es/xmlui/bitstream/handle/915/41876/Recogida%20de%20residuos%20en%20nucleos%20turisticos%20analisis%20y%20optimizacion%20de%20rutas.pdf?isAllowed=y&sequence=1#page=19),
//! §§ 1.2.1 e 3.2.
//!
//! O estudo varia a cardinalidade da RCL entre 3, 4 e 5. Usamos os depósitos,
//! custos e prêmios da instância de OP, com seu limite de rota. O estudo de
//! caso trata de tempos de viagem e de coleta e informa a capacidade do veículo.
//! Esta especialização tem apenas o orçamento de custo do OP.
//!
//! A descrição indica melhor vizinha por troca, sem precisar o movimento.
//! Interpretamos a troca em uma rota como substituir uma visita pela não
//! visitada na mesma posição. O número de reinícios segue o limite comum.

use rand::RngExt;

use crate::Point;
use crate::problem::TourStatus;

use super::{CriterionSite, Route, Search, Solution, better};

#[derive(Clone, Copy)]
struct Movement {
    point: Point,
    index: usize,
    status: TourStatus,
}

pub(super) fn solve(search: &mut Search<'_>, k: usize) -> Route {
    let Some(initial_status) = search.evaluate(&[]) else {
        return Route::new();
    };
    let mut best = Solution {
        route: Route::new(),
        status: initial_status,
    };

    for _ in 0..search.iterations {
        if !search.start_build() {
            break;
        }
        let mut current = construct(search, k, initial_status);
        if current.route.is_empty() {
            break;
        }
        improve(search, &mut current);
        search.record_build(&current.route, current.status);
        if best.status.cost > search.problem.tmax || better(current.status, best.status) {
            best = current;
        }
    }
    best.route
}

fn construct(search: &mut Search<'_>, k: usize, initial_status: TourStatus) -> Solution {
    let mut current = Solution {
        route: Route::new(),
        status: initial_status,
    };
    let mut available = vec![true; search.problem.len];
    let mut candidates = Vec::new();

    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::Construction);
        candidates.clear();
        for (node, &pending) in available.iter().enumerate().skip(2) {
            if !pending {
                continue;
            }
            let point = node as Point;
            let mut cheapest: Option<Movement> = None;
            for index in 0..=current.route.len() {
                let Some(status) = search.insertion(&current.route, current.status, point, index)
                else {
                    break;
                };
                if status.cost <= search.problem.tmax
                    && cheapest.is_none_or(|old| status.cost < old.status.cost)
                {
                    cheapest = Some(Movement {
                        point,
                        index,
                        status,
                    });
                }
            }
            candidates.extend(cheapest);
            if search.exhausted() {
                break;
            }
        }

        let rcl_len = k.min(candidates.len());
        if rcl_len == 0 {
            break;
        }
        let rank = |status: TourStatus| {
            let gain = f64::from(status.score - current.status.score);
            criterion.rank(gain, gain, status.cost - current.status.cost)
        };
        candidates.sort_unstable_by(|left, right| {
            rank(right.status)
                .total_cmp(&rank(left.status))
                .then_with(|| right.status.score.cmp(&left.status.score))
                .then_with(|| left.status.cost.total_cmp(&right.status.cost))
                .then_with(|| left.point.cmp(&right.point))
        });
        let selected = candidates[search.rng.random_range(0..rcl_len)];
        current.route.insert(selected.index, selected.point);
        current.status = selected.status;
        available[usize::from(selected.point)] = false;
    }

    current
}

fn improve(search: &mut Search<'_>, current: &mut Solution) {
    let mut visited = vec![false; search.problem.len];
    for &point in &current.route {
        visited[usize::from(point)] = true;
    }
    let mut trial = current.route.clone();

    while !search.exhausted() {
        let criterion = search.criterion(CriterionSite::LocalExchange);
        let rank = |status: TourStatus| {
            let gain = f64::from(status.score - current.status.score);
            criterion.rank(gain, gain, status.cost - current.status.cost)
        };
        let mut best: Option<Movement> = None;
        'neighbors: for (node, &present) in visited.iter().enumerate().skip(2) {
            if present {
                continue;
            }
            for (index, &removed) in current.route.iter().enumerate() {
                if search.problem.scores[node] <= search.problem.scores[usize::from(removed)] {
                    continue;
                }
                let point = node as Point;
                trial[index] = point;
                let status = search.evaluate(&trial);
                trial[index] = removed;
                let Some(status) = status else {
                    break 'neighbors;
                };
                if status.cost <= search.problem.tmax
                    && best.is_none_or(|old| {
                        let order = rank(status).total_cmp(&rank(old.status));
                        order.is_gt() || (order.is_eq() && better(status, old.status))
                    })
                {
                    best = Some(Movement {
                        point,
                        index,
                        status,
                    });
                }
            }
        }

        let Some(selected) = best else {
            break;
        };
        let removed = std::mem::replace(&mut current.route[selected.index], selected.point);
        trial[selected.index] = selected.point;
        visited[usize::from(removed)] = false;
        visited[usize::from(selected.point)] = true;
        current.status = selected.status;
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::SmallRng};

    use crate::Problem;

    use super::{Search, Solution, construct, improve};

    fn search(problem: &Problem, seed: u64, evaluation_limit: Option<u64>) -> Search<'_> {
        Search {
            problem,
            rng: SmallRng::seed_from_u64(seed),
            iterations: 1,
            evaluation_limit,
            evaluations: 0,
            build_limit: None,
            builds: 0,
            marginal: Default::default(),
            trace: None,
        }
    }

    #[test]
    fn rcl_excludes_infeasible_points_and_orders_equal_rewards_by_cost() {
        let problem = Problem::from_classical(
            "6\n0 0 0\n0 0 0\n9 0 100\n3 0 10\n1 0 10\n2 0 8\n1 0 7\n3 0 6\n",
        );
        let mut greedy = search(&problem, 0, Some(7));
        let initial_status = greedy.evaluate(&[]).unwrap();
        assert_eq!(construct(&mut greedy, 1, initial_status).route, [4]);

        let expected_order = [4, 3, 5, 6, 7];
        for k in 3..=5 {
            for seed in 0..8 {
                let mut randomized = search(&problem, seed, Some(7));
                let initial_status = randomized.evaluate(&[]).unwrap();
                let result = construct(&mut randomized, k, initial_status);
                assert_eq!(result.route.len(), 1);
                assert!(expected_order[..k].contains(&result.route[0]));
            }
        }
    }

    #[test]
    fn exchange_keeps_the_best_feasible_replacement() {
        let problem =
            Problem::from_classical("5\n0 0 0\n5 0 0\n1 0 4\n3 0 1\n4 0 6\n2 0 10\n0 5 50\n");
        let mut search = search(&problem, 0, None);
        let route = vec![2, 3];
        let status = search.evaluate(&route).unwrap();
        let mut current = Solution { route, status };

        improve(&mut search, &mut current);

        assert_eq!(current.route, [2, 5]);
        assert_eq!(current.status.score, 14);
        assert_eq!(current.status.cost, 5.0);
    }
}
