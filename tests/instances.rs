use std::io::ErrorKind;
use std::path::Path;

use orienteering::instances::{Instance, InstanceFormat};
use orienteering::{Problem, Tour};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn catalogs_are_sorted_and_include_both_formats() {
    let root = Path::new(ROOT);
    for (format, example, extension) in [
        (InstanceFormat::Classical, "set_64_1_15.txt", ".txt"),
        (InstanceFormat::OpLib, "berlin52-gen1-50.oplib", ".oplib"),
    ] {
        let instances = Instance::list(root, format).unwrap();
        assert!(instances.iter().any(|instance| instance.name == example));
        assert!(
            instances.iter().all(|instance| {
                instance.format == format && instance.name.ends_with(extension)
            })
        );
        assert!(instances.windows(2).all(|pair| pair[0].name < pair[1].name));
    }
}

#[test]
fn classical_depots_and_route_use_unrounded_euclidean_distances() {
    let entry = Instance::from_name(Path::new(ROOT), "set_64_1_15.txt").unwrap();
    let instance = entry.load().unwrap();

    assert_eq!(entry.cost_limit().unwrap(), 15.0);
    assert_eq!(instance.problem.tmax, 15.0);
    assert_eq!(instance.problem.len, 64);
    assert_eq!(&instance.node_ids[..3], &[0, 1, 2]);
    assert!(!instance.same_depot());
    assert_eq!(
        &instance.coordinates.as_ref().unwrap()[..3],
        &[[0.0, -7.0], [0.0, 7.0], [-1.0, -6.0]],
    );

    let mut tour = Tour::new(instance.problem.len);
    tour.push(2);
    tour.push(2);
    assert_eq!(tour.as_slice(), &[2]);

    let route = instance.problem.eval_route(&tour);
    let expected_cost = 1.0_f64.hypot(1.0) + 1.0_f64.hypot(13.0);
    assert!((route.total_consume - expected_cost).abs() < 1e-12);
    assert_eq!(route.total_score, 6);
}

#[test]
fn oplib_loads_each_weight_type_and_both_corpus_matrix_formats() {
    let directory = Path::new(ROOT).join("OPLib");
    let cases = [
        ("berlin52-gen1-50.oplib", 52, 3771.0, 666.0, true),
        ("dsj1000-gen1-50.oplib", 1000, 9329844.0, 709145.0, true),
        ("gr96-gen1-50.oplib", 96, 27605.0, 1690.0, true),
        ("att48-gen1-50.oplib", 48, 5314.0, 1495.0, true),
        ("gr48-gen1-50.oplib", 48, 2523.0, 593.0, false),
        ("brazil58-gen1-50.oplib", 58, 12698.0, 2635.0, false),
    ];

    for (name, dimension, budget, edge_cost, has_coordinates) in cases {
        let entry = Instance::from_path(directory.join(name)).unwrap();
        let instance = entry.load().unwrap();
        let problem = &instance.problem;

        assert_eq!(entry.cost_limit().unwrap(), budget, "{name}");
        assert_eq!(problem.tmax, budget, "{name}");
        assert_eq!(problem.len, dimension + 1, "{name}");
        assert!(instance.same_depot(), "{name}");
        assert_eq!(&instance.node_ids[..3], &[1, 1, 2], "{name}");
        assert_eq!(instance.coordinates.is_some(), has_coordinates, "{name}");
        assert_eq!(problem.costs[(0, 2)], edge_cost, "{name}");
        assert_eq!(&problem.scores[..3], &[0, 0, 1], "{name}");

        let route = problem.eval_route(&[2]);
        assert_eq!(route.total_consume, edge_cost * 2.0, "{name}");
        assert_eq!(route.total_score, 1, "{name}");
    }
}

#[test]
fn malformed_instances_return_invalid_data_errors() {
    let oversized_score = "10\n0 0 0\n1 0 0\n2 0 65536";
    assert_eq!(
        Problem::parse_classical(oversized_score)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData,
    );

    let truncated_oplib = "DIMENSION: 2\nCOST_LIMIT: 10\nEDGE_WEIGHT_TYPE: EXPLICIT\n\
        EDGE_WEIGHT_FORMAT: FULL_MATRIX\nEDGE_WEIGHT_SECTION\n0 1\n\
        NODE_SCORE_SECTION\n1 0\n2 10\nDEPOT_SECTION\n1\n-1\nEOF";
    assert_eq!(
        Problem::parse_oplib(truncated_oplib).unwrap_err().kind(),
        ErrorKind::InvalidData,
    );
}
