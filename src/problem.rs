use std::io;

use grid::Grid;

pub(crate) mod classical_lib;
pub(crate) mod op_lib;
pub mod tour;

pub use tour::{Point, RouteStatus, Tour, TourStatus};

/// Problema com origem no índice 0 e destino no índice 1.
#[derive(Debug)]
pub struct Problem {
    pub tmax: f64,
    pub costs: Grid<f64>,
    pub scores: Vec<u16>,
    pub len: usize,
}

/// Dados da instância na mesma ordem dos índices internos do problema.
#[derive(Debug)]
pub struct InstanceData {
    pub problem: Problem,
    pub coordinates: Option<Vec<[f64; 2]>>,
    pub node_ids: Vec<usize>,
}

impl InstanceData {
    pub fn same_depot(&self) -> bool {
        self.node_ids[0] == self.node_ids[1]
    }
}

impl Problem {
    /// Lê uma instância clássica. Entrada inválida causa pânico.
    pub fn from_classical(input: &str) -> Self {
        Self::parse_classical(input)
            .expect("instância clássica inválida")
            .problem
    }

    /// Lê uma instância OPLib. Entrada inválida causa pânico.
    pub fn from_op(input: &str) -> Self {
        Self::parse_oplib(input)
            .expect("instância OPLib inválida")
            .problem
    }

    /// Lê o conteúdo de uma instância clássica.
    pub fn parse_classical(input: &str) -> io::Result<InstanceData> {
        classical_lib::parse(input)
    }

    /// Lê o conteúdo de uma instância OPLib.
    pub fn parse_oplib(input: &str) -> io::Result<InstanceData> {
        op_lib::parse(input)
    }

    /// Avalia a rota consumindo um crédito, quando ainda há orçamento de avaliações.
    pub fn eval_tour(&self, used: &mut u64, budget: u64, tour: &[Point]) -> Option<TourStatus> {
        if *used >= budget {
            return None;
        }
        *used += 1;
        let route = self.eval_route(tour);
        Some(TourStatus {
            cost: route.total_consume,
            score: route.total_score,
        })
    }

    /// Calcula custo e pontuação dos pontos visitados, com depósitos implícitos.
    /// A rota deve conter índices internos válidos, distintos e maiores que 1.
    pub fn eval_route(&self, route: &[Point]) -> RouteStatus {
        RouteStatus {
            total_consume: tour::route_cost(&self.costs, route),
            total_score: tour::route_score(&self.scores, route),
        }
    }
}

pub struct OutOfCredits;

fn new_cost_matrix(size: usize) -> io::Result<Grid<f64>> {
    let entries = size.checked_mul(size).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Dimensão da matriz de custos excede o limite da plataforma",
        )
    })?;
    let mut costs = Vec::new();
    costs.try_reserve_exact(entries).map_err(|error| {
        io::Error::other(format!("Falha ao alocar a matriz de custos ({error})"))
    })?;
    costs.resize(entries, 0.0);
    Ok(Grid::from_vec(costs, size))
}
