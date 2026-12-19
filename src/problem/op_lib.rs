use std::io;
use std::str::FromStr;

use grid::Grid;

use super::{InstanceData, Point, Problem, new_cost_matrix};

type Coordinates = [f64; 2];

enum EdgeWeights {
    Euc2D,
    Ceil2D,
    Geo,
    Att,
    Explicit(WeightLayout),
}

#[derive(Clone, Copy)]
enum WeightLayout {
    Full,
    Triangular { lower: bool, diagonal: bool },
}

impl WeightLayout {
    fn parse(value: &str) -> io::Result<Self> {
        // Triangular column layouts are the transposes of the corresponding row layouts.
        let (lower, diagonal) = match value {
            "FULL_MATRIX" => return Ok(Self::Full),
            "LOWER_ROW" | "UPPER_COL" => (true, false),
            "LOWER_DIAG_ROW" | "UPPER_DIAG_COL" => (true, true),
            "UPPER_ROW" | "LOWER_COL" => (false, false),
            "UPPER_DIAG_ROW" | "LOWER_DIAG_COL" => (false, true),
            _ => {
                return Err(invalid_data(format!(
                    "unsupported EDGE_WEIGHT_FORMAT: {value}"
                )));
            }
        };
        Ok(Self::Triangular { lower, diagonal })
    }

    fn weight_count(self, dimension: usize) -> usize {
        match self {
            Self::Full => dimension * dimension,
            Self::Triangular { diagonal: true, .. } => dimension * (dimension + 1) / 2,
            Self::Triangular {
                diagonal: false, ..
            } => dimension * (dimension - 1) / 2,
        }
    }
}

#[derive(Clone, Copy)]
enum Section {
    Ignore,
    NodeCoord,
    DisplayData,
    NodeScore,
    EdgeWeight,
    Depot,
}

impl Section {
    fn from_title(title: &str) -> Option<Self> {
        match title {
            "NODE_COORD_SECTION" => Some(Self::NodeCoord),
            "DISPLAY_DATA_SECTION" => Some(Self::DisplayData),
            "NODE_SCORE_SECTION" => Some(Self::NodeScore),
            "EDGE_WEIGHT_SECTION" => Some(Self::EdgeWeight),
            "DEPOT_SECTION" => Some(Self::Depot),
            _ if title.ends_with("_SECTION")
                && !title.contains(':')
                && !title.contains(char::is_whitespace) =>
            {
                Some(Self::Ignore)
            }
            _ => None,
        }
    }
}

pub(super) fn parse(content: &str) -> io::Result<InstanceData> {
    let (dimension, tmax, weight_type) = parse_header(content)?;
    let expected_weights = match weight_type {
        EdgeWeights::Explicit(layout) => Some(layout.weight_count(dimension)),
        _ => None,
    };
    let mut points = vec![None; dimension];
    let mut display_points = vec![None; dimension];
    let mut scores = vec![None; dimension];
    let mut depot = None;
    let mut weights = Vec::new();
    let mut section = Section::Ignore;

    for (index, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        let line_number = index + 1;
        if line == "EOF" {
            break;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(next) = Section::from_title(line) {
            section = next;
            continue;
        }

        let mut fields = line.split_whitespace();
        match section {
            Section::Ignore => {}
            Section::NodeCoord | Section::DisplayData => {
                let id = node_index(fields.next(), dimension, line_number)?;
                let x = parse_field::<f64>(fields.next(), "x coordinate", line_number)?;
                let y = parse_field::<f64>(fields.next(), "y coordinate", line_number)?;
                if fields.next().is_some() || !x.is_finite() || !y.is_finite() {
                    return Err(line_error(line_number, "invalid coordinate entry"));
                }
                let target = if matches!(section, Section::NodeCoord) {
                    &mut points
                } else {
                    &mut display_points
                };
                if target[id].replace([x, y]).is_some() {
                    return Err(line_error(line_number, "duplicate coordinates for node"));
                }
            }
            Section::NodeScore => {
                let id = node_index(fields.next(), dimension, line_number)?;
                let score = parse_field(fields.next(), "node score", line_number)?;
                if fields.next().is_some() {
                    return Err(line_error(line_number, "invalid NODE_SCORE_SECTION entry"));
                }
                if scores[id].replace(score).is_some() {
                    return Err(line_error(line_number, "duplicate score for node"));
                }
            }
            Section::EdgeWeight => {
                for field in fields {
                    let weight = parse_field::<f64>(Some(field), "edge weight", line_number)?;
                    if !weight.is_finite() || weight < 0.0 {
                        return Err(line_error(line_number, "invalid edge weight"));
                    }
                    if let Some(expected) = expected_weights {
                        if weights.len() == expected {
                            return Err(line_error(line_number, "too many edge weights"));
                        }
                        weights.push(weight);
                    }
                }
            }
            Section::Depot => {
                if line == "-1" {
                    section = Section::Ignore;
                    continue;
                }
                let id = node_index(Some(line), dimension, line_number)?;
                if depot.replace(id).is_some() {
                    return Err(line_error(line_number, "more than one depot"));
                }
            }
        }
    }

    let depot = depot.ok_or_else(|| invalid_data("missing depot"))?;
    let scores: Vec<u16> = scores
        .into_iter()
        .enumerate()
        .map(|(index, score)| {
            score.ok_or_else(|| invalid_data(format!("missing score for node {}", index + 1)))
        })
        .collect::<io::Result<_>>()?;

    // The internal route runs from 0 to 1, two copies of the original depot.
    let mut node_map = Vec::with_capacity(dimension + 1);
    node_map.extend([depot, depot]);
    node_map.extend((0..dimension).filter(|&node| node != depot));
    let len = node_map.len();
    let mut internal_scores = vec![0; len];
    for (internal, &original) in node_map.iter().enumerate().skip(2) {
        internal_scores[internal] = scores[original];
    }

    let costs = match weight_type {
        EdgeWeights::Explicit(layout) => explicit_costs(dimension, layout, &weights, &node_map)?,
        _ => coordinate_costs(weight_type, &points, &node_map)?,
    };
    let locations = if display_points.iter().all(Option::is_some) {
        &display_points
    } else {
        &points
    };

    Ok(InstanceData {
        problem: Problem {
            tmax,
            costs,
            scores: internal_scores,
            len,
        },
        coordinates: node_map.iter().map(|&node| locations[node]).collect(),
        node_ids: node_map.into_iter().map(|node| node + 1).collect(),
    })
}

fn parse_header(content: &str) -> io::Result<(usize, f64, EdgeWeights)> {
    let dimension = required_header(content, "DIMENSION")?
        .parse::<usize>()
        .ok()
        .filter(|&value| (1..=usize::from(Point::MAX)).contains(&value))
        .ok_or_else(|| invalid_data("invalid DIMENSION"))?;
    let cost_limit = required_header(content, "COST_LIMIT")?
        .parse::<f64>()
        .ok()
        .filter(|&value| value.is_finite() && value >= 0.0)
        .ok_or_else(|| invalid_data("invalid COST_LIMIT"))?;
    let weight_type = match required_header(content, "EDGE_WEIGHT_TYPE")? {
        "EUC_2D" => EdgeWeights::Euc2D,
        "CEIL_2D" => EdgeWeights::Ceil2D,
        "GEO" => EdgeWeights::Geo,
        "ATT" => EdgeWeights::Att,
        "EXPLICIT" => EdgeWeights::Explicit(WeightLayout::parse(required_header(
            content,
            "EDGE_WEIGHT_FORMAT",
        )?)?),
        other => {
            return Err(invalid_data(format!(
                "unsupported EDGE_WEIGHT_TYPE: {other}"
            )));
        }
    };
    Ok((dimension, cost_limit, weight_type))
}

fn required_header<'a>(content: &'a str, key: &str) -> io::Result<&'a str> {
    content
        .lines()
        .take_while(|line| is_header_line(line))
        .find_map(|line| header_value(line, key))
        .ok_or_else(|| invalid_data(format!("missing {key}")))
}

pub(crate) fn is_header_line(line: &str) -> bool {
    let line = line.trim();
    line != "EOF" && Section::from_title(line).is_none()
}

pub(crate) fn header_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (left, right) = line.split_once(':')?;
    (left.trim() == key).then(|| right.trim())
}

fn parse_field<T: FromStr>(value: Option<&str>, name: &str, line: usize) -> io::Result<T> {
    value
        .ok_or_else(|| line_error(line, format!("missing {name}")))?
        .parse()
        .map_err(|_| line_error(line, format!("invalid {name}")))
}

fn node_index(value: Option<&str>, dimension: usize, line: usize) -> io::Result<usize> {
    let id = parse_field::<usize>(value, "node id", line)?;
    if !(1..=dimension).contains(&id) {
        return Err(line_error(line, "node id out of range"));
    }
    Ok(id - 1)
}

fn line_error(line: usize, message: impl std::fmt::Display) -> io::Error {
    invalid_data(format!("line {line}: {message}"))
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn explicit_costs(
    dimension: usize,
    layout: WeightLayout,
    weights: &[f64],
    node_map: &[usize],
) -> io::Result<Grid<f64>> {
    let expected = layout.weight_count(dimension);
    if weights.len() != expected {
        return Err(invalid_data(format!(
            "EDGE_WEIGHT_SECTION has {} weights, expected {expected}",
            weights.len(),
        )));
    }

    let mut costs = new_cost_matrix(node_map.len())?;
    match layout {
        WeightLayout::Full => {
            for (i, &from) in node_map.iter().enumerate() {
                for (j, &to) in node_map.iter().enumerate() {
                    costs[(i, j)] = weights[from * dimension + to];
                }
            }
        }
        WeightLayout::Triangular { lower, diagonal } => {
            let mut internal_ids = vec![0; dimension];
            for (internal, &original) in node_map.iter().enumerate().skip(2) {
                internal_ids[original] = internal;
            }
            let entries = (0..dimension).flat_map(|row| {
                let columns = if lower {
                    0..row + usize::from(diagonal)
                } else {
                    row + usize::from(!diagonal)..dimension
                };
                columns.map(move |col| (row, col))
            });
            for ((row, col), &weight) in entries.zip(weights) {
                let (from, to) = (internal_ids[row], internal_ids[col]);
                costs[(from, to)] = weight;
                costs[(to, from)] = weight;
            }

            for node in 0..node_map.len() {
                costs[(node, 1)] = costs[(node, 0)];
                costs[(1, node)] = costs[(0, node)];
            }
        }
    }
    Ok(costs)
}

fn coordinate_costs(
    weight_type: EdgeWeights,
    points: &[Option<Coordinates>],
    node_map: &[usize],
) -> io::Result<Grid<f64>> {
    let distance: fn(Coordinates, Coordinates) -> f64 = match weight_type {
        EdgeWeights::Euc2D => |a, b| (squared_distance(a, b).sqrt() + 0.5).trunc(),
        EdgeWeights::Ceil2D => |a, b| squared_distance(a, b).sqrt().ceil(),
        EdgeWeights::Geo => geo,
        EdgeWeights::Att => |a, b| (squared_distance(a, b) / 10.0).sqrt().ceil(),
        EdgeWeights::Explicit(_) => unreachable!("handled by explicit_costs"),
    };
    let ordered: Vec<_> = node_map
        .iter()
        .map(|&node| {
            points[node]
                .ok_or_else(|| invalid_data(format!("missing coordinates for node {}", node + 1)))
        })
        .collect::<io::Result<_>>()?;
    let mut costs = new_cost_matrix(node_map.len())?;
    for i in 0..ordered.len() {
        for j in i + 1..ordered.len() {
            if node_map[i] != node_map[j] {
                let weight = distance(ordered[i], ordered[j]);
                if !weight.is_finite() || weight < 0.0 {
                    return Err(invalid_data(format!(
                        "invalid distance between nodes {} and {}",
                        node_map[i] + 1,
                        node_map[j] + 1,
                    )));
                }
                costs[(i, j)] = weight;
                costs[(j, i)] = weight;
            }
        }
    }
    Ok(costs)
}

fn squared_distance([x1, y1]: Coordinates, [x2, y2]: Coordinates) -> f64 {
    let dx = x1 - x2;
    let dy = y1 - y2;
    dx * dx + dy * dy
}

fn geo([x1, y1]: Coordinates, [x2, y2]: Coordinates) -> f64 {
    fn to_radians(coordinate: f64) -> f64 {
        // TSPLIB specifies this approximation for GEO distances.
        #[allow(clippy::approx_constant)]
        const PI: f64 = 3.141592;
        let degrees = coordinate.trunc();
        let minutes = coordinate - degrees;
        PI * (degrees + 5.0 * minutes / 3.0) / 180.0
    }

    let latitude_a = to_radians(x1);
    let longitude_a = to_radians(y1);
    let latitude_b = to_radians(x2);
    let longitude_b = to_radians(y2);
    let q1 = (longitude_a - longitude_b).cos();
    let q2 = (latitude_a - latitude_b).cos();
    let q3 = (latitude_a + latitude_b).cos();
    (6378.388 * (0.5 * ((1.0 + q1) * q2 - (1.0 - q1) * q3)).acos() + 1.0).trunc()
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn explicit_matrix_and_display_coordinates_follow_the_depot_mapping() {
        let instance = parse(
            "\
DIMENSION: 3
COST_LIMIT: 20
EDGE_WEIGHT_TYPE: EXPLICIT
EDGE_WEIGHT_FORMAT: FULL_MATRIX
EDGE_WEIGHT_SECTION
0 7 8
7 0 5
8 5 0
DISPLAY_DATA_SECTION
3 30 31
1 10 11
2 20 21
NODE_SCORE_SECTION
1 11
2 0
3 33
DEPOT_SECTION
2
-1
EOF",
        )
        .unwrap();
        assert!(instance.same_depot());
        assert_eq!(instance.node_ids, [2, 2, 1, 3]);
        assert_eq!(
            instance.coordinates.unwrap(),
            [[20., 21.], [20., 21.], [10., 11.], [30., 31.]]
        );
        let route = instance.problem.eval_route(&[2, 3]);
        assert_eq!(route.total_score, 44);
        assert_eq!(route.total_consume, 20.0);
    }
}
