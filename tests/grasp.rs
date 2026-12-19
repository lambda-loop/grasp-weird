use std::collections::HashSet;
use std::path::Path;

use orienteering::Problem;
use orienteering::grasp::{CriterionSite, RunConfig, Solution, methods};
use orienteering::instances::Instance;

#[test]
fn catalog_has_unique_ids_and_cites_each_method() {
    let mut ids = HashSet::new();
    for method in methods() {
        assert!(ids.insert(method.id), "método duplicado: {}", method.id);
        assert!(!method.name.is_empty(), "{}", method.id);
        assert!(!method.citation.is_empty(), "{}", method.id);
        assert!(method.url.starts_with("https://"), "{}", method.id);
        assert!(method.default_iterations > 0, "{}", method.id);
    }
    for id in [
        "campos2014-grasp-pr",
        "marinakis2015-memgrasp",
        "jarv2015-grils-i",
        "jarv2015-grasp-pr",
        "jarv2015-grils-i-parallel",
        "jarv2015-grils-t",
        "jarv2015-grasp-pr-parallel",
        "keshtkaran2016-grasp-sr",
        "ben-said2016-aidch-op",
    ] {
        assert!(ids.contains(id), "método ausente: {id}");
    }
}

#[test]
fn marginal_catalog_contains_each_proper_combination_once() {
    let mut ids: HashSet<_> = methods()
        .iter()
        .map(|method| method.experiment_id())
        .collect();
    for method in methods() {
        let sites = method.criterion_sites();
        let variants: Vec<_> = method.marginal_variants().collect();
        let expected = match sites.len() {
            0 => 0,
            1 => 1,
            count => (1 << count) - 2,
        };
        assert_eq!(variants.len(), expected, "{}", method.id);
        let mut covered = Vec::new();
        for variant in variants {
            let active: Vec<_> = variant.active_criterion_sites().collect();
            assert!(!active.is_empty());
            assert!(sites.len() == 1 || active.len() < sites.len());
            covered.extend(active);
            assert!(ids.insert(variant.experiment_id()), "{}", method.id);
        }
        assert!(sites.iter().all(|site| covered.contains(site)));
    }

    let campos = methods()
        .iter()
        .find(|method| method.id == "campos2014-grasp-c1")
        .unwrap();
    let combinations: Vec<Vec<_>> = campos
        .marginal_variants()
        .map(|method| method.active_criterion_sites().collect())
        .collect();
    use CriterionSite::{Construction, LocalExchange, LocalInsert};
    assert_eq!(
        combinations,
        [
            vec![Construction],
            vec![LocalInsert],
            vec![Construction, LocalInsert],
            vec![LocalExchange],
            vec![Construction, LocalExchange],
            vec![LocalInsert, LocalExchange],
        ]
    );
}

#[test]
fn methods_return_feasible_routes_and_deterministic_methods_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let evaluations = 5_000;
    let config = RunConfig {
        seed: 42,
        iterations: Some(4),
        evaluations: Some(evaluations),
    };

    for name in ["set_64_1_20.txt", "berlin52-gen1-50.oplib"] {
        let instance = Instance::from_name(root, name).unwrap().load().unwrap();
        for method in methods() {
            let context = format!("{} em {name}", method.id);
            let run = method.run(&instance.problem, config);
            let rerun = method.run(&instance.problem, config);
            assert!((1..=evaluations).contains(&run.evaluations), "{context}");
            assert!((1..=evaluations).contains(&rerun.evaluations), "{context}");

            let first = run
                .solution
                .unwrap_or_else(|| panic!("{context}, sem solução"));
            let second = rerun
                .solution
                .unwrap_or_else(|| panic!("{context}, sem solução na repetição"));
            // Cooperative workers can receive messages in a different order.
            if !matches!(method.id, "jarv2015-grils-t" | "jarv2015-grasp-pr-parallel") {
                assert_eq!(run.evaluations, rerun.evaluations, "{context}");
                assert_eq!(first.route, second.route, "{context}");
            }
            assert!(first.status.score > 0, "{context}");
            assert_feasible(&instance.problem, &first, &context);
            assert_feasible(&instance.problem, &second, &context);
        }
    }
}

#[test]
fn build_budget_counts_constructions_across_generations_and_workers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let instance = Instance::from_name(root, "tsiligirides_problem_2_budget_35.txt")
        .unwrap()
        .load()
        .unwrap();
    let problem = &instance.problem;
    let config = RunConfig::default();
    let find = |id| methods().iter().find(|method| method.id == id).unwrap();
    for (id, expected) in [
        ("campos2014-grasp-pr", 3),
        ("jarv2015-grasp-pr-parallel", 3),
        ("keshtkaran2016-grasp-sr", 3),
        ("marinakis2015-memgrasp", 3),
        ("ben-said2016-aidch-op", 3),
        ("bouatouche2022-tabu-op", 1),
    ] {
        let method = find(id);
        let skipped = method.run_with_builds(problem, config, 0);
        assert_eq!((skipped.builds, skipped.evaluations), (0, 0), "{id}");
        let result = method.run_with_builds(problem, config, 3);
        assert_eq!(result.builds, expected, "{id}");
        assert!(result.evaluations > 0, "{id}");
        assert_feasible(problem, &result.solution.unwrap(), id);
    }

    let grasp = find("bouatouche2022-grasp-op").run_with_builds(problem, config, 1);
    let hybrid = find("bouatouche2022-grasp-tb-op").run_with_builds(problem, config, 1);
    assert_eq!((grasp.builds, hybrid.builds), (1, 1));
    assert!(hybrid.evaluations > grasp.evaluations);
}

#[test]
fn recording_preserves_the_search_and_deduplicates_feasible_routes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let instance = Instance::from_name(root, "tsiligirides_problem_2_budget_35.txt")
        .unwrap()
        .load()
        .unwrap();
    let method = methods()
        .iter()
        .find(|method| method.id == "campos2014-grasp-pr")
        .unwrap();
    let config = RunConfig {
        seed: 7,
        ..RunConfig::default()
    };
    let baseline = method.run_with_builds(&instance.problem, config, 5);
    let (recorded, routes) = method.run_recording(&instance.problem, config, Some(5));

    assert_eq!(baseline.evaluations, recorded.evaluations);
    assert_eq!(baseline.builds, recorded.builds);
    let best = recorded.solution.unwrap().route;
    assert_eq!(baseline.solution.unwrap().route, best);
    assert!(routes.contains(&best));
    assert!(routes.len() as u64 <= recorded.builds + 1);
    assert_eq!(routes.iter().collect::<HashSet<_>>().len(), routes.len());
    assert!(routes.iter().all(|route| {
        instance.problem.eval_route(route).total_consume <= instance.problem.tmax
    }));
}

#[test]
fn coincident_nodes_are_handled_under_tight_evaluation_limits() {
    let instance = Problem::parse_classical("0\n0 0 0\n0 0 0\n0 0 4\n0 0 7").unwrap();
    for method in methods() {
        for (iterations, evaluations) in [(0, 100), (4, 0), (4, 1), (4, 2), (4, 7), (4, 100)] {
            let context = format!(
                "{} com {iterations} ciclos e {evaluations} avaliações",
                method.id
            );
            let result = method.run(
                &instance.problem,
                RunConfig {
                    seed: 1,
                    iterations: Some(iterations),
                    evaluations: Some(evaluations),
                },
            );
            assert!(result.evaluations <= evaluations, "{context}");
            let solution = result
                .solution
                .unwrap_or_else(|| panic!("{context}, sem solução"));
            assert_feasible(&instance.problem, &solution, &context);
            if evaluations == 0 || iterations == 0 {
                assert_eq!(result.evaluations, 0, "{context}");
                assert!(solution.route.is_empty(), "{context}");
            } else if evaluations == 100 {
                assert_eq!(solution.status.score, 11, "{context}");
            }
        }
    }
}

#[test]
fn campos_score_and_marginal_ratio_rank_different_first_visits() {
    let instance = Problem::parse_oplib(
        "DIMENSION: 3\nCOST_LIMIT: 10\nEDGE_WEIGHT_TYPE: EXPLICIT\n\
         EDGE_WEIGHT_FORMAT: FULL_MATRIX\nEDGE_WEIGHT_SECTION\n0 5 1\n4 0 100\n1 100 0\n\
         NODE_SCORE_SECTION\n1 0\n2 10\n3 6\nDEPOT_SECTION\n1\n-1\nEOF",
    )
    .unwrap();
    let config = RunConfig {
        seed: 2,
        iterations: Some(1),
        evaluations: Some(3),
    };
    for (name, expected) in [("campos2014-grasp-c1", 2), ("campos2014-grasp-c3", 3)] {
        let method = methods().iter().find(|method| method.id == name).unwrap();
        let run = method
            .with_alpha(1.0)
            .unwrap()
            .run(&instance.problem, config);
        assert_eq!(run.solution.unwrap().route, [expected]);
        assert_eq!(run.evaluations, 3);
    }
}

fn assert_feasible(problem: &Problem, solution: &Solution, context: &str) {
    let mut visited = HashSet::new();
    for &point in &solution.route {
        assert!((2..problem.len).contains(&usize::from(point)), "{context}");
        assert!(visited.insert(point), "{context}, ponto repetido {point}");
    }
    let evaluated = problem.eval_route(&solution.route);
    assert!(evaluated.total_consume <= problem.tmax, "{context}");
    assert_eq!(solution.status.cost, evaluated.total_consume, "{context}");
    assert_eq!(solution.status.score, evaluated.total_score, "{context}");
}
