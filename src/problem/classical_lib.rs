use std::io;

use super::{InstanceData, Point, Problem, new_cost_matrix};

pub(crate) fn cost_limit(header: &str) -> Option<f64> {
    header
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|limit| limit.is_finite() && *limit >= 0.0)
}

pub(crate) fn parse(input: &str) -> io::Result<InstanceData> {
    let mut lines = input.lines();
    let tmax = lines.next().and_then(cost_limit).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Limite de custo inválido na linha 1",
        )
    })?;

    let max_nodes = usize::from(Point::MAX) + 1;
    let mut coordinates = Vec::new();
    let mut scores = Vec::new();
    for (index, line) in lines.enumerate() {
        if index == max_nodes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("A instância clássica aceita no máximo {max_nodes} nós"),
            ));
        }

        let line_number = index + 2;
        let mut fields = line.split_ascii_whitespace();
        let mut read_coordinate = |axis| {
            fields
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Coordenada {axis} inválida na linha {line_number}"),
                    )
                })
        };
        let x = read_coordinate('x')?;
        let y = read_coordinate('y')?;
        let score = fields
            .next()
            .and_then(|value| value.parse::<u16>().ok())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Pontuação inválida na linha {line_number}"),
                )
            })?;

        coordinates.push([x, y]);
        scores.push(score);
    }

    let len = coordinates.len();
    if len < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "A instância clássica precisa de dois nós para a partida e a chegada",
        ));
    }

    let mut costs = new_cost_matrix(len)?;
    for (from, &[from_x, from_y]) in coordinates.iter().enumerate() {
        for (to, &[to_x, to_y]) in coordinates.iter().enumerate().skip(from + 1) {
            let distance = (from_x - to_x).hypot(from_y - to_y);
            if !distance.is_finite() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Distância inválida entre os nós {from} e {to}"),
                ));
            }
            costs[(from, to)] = distance;
            costs[(to, from)] = distance;
        }
    }

    Ok(InstanceData {
        problem: Problem {
            tmax,
            costs,
            scores,
            len,
        },
        coordinates: Some(coordinates),
        node_ids: (0..len).collect(),
    })
}
