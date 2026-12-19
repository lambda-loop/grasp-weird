//! Variantes de GRASP para instâncias de uma rota, com controle de limites e sementes.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Mutex;

use rand::{SeedableRng, rngs::SmallRng};

use crate::problem::TourStatus;
use crate::{Point, Problem};

mod alonso2023;
mod ben_said2016;
mod bouatouche2022;
mod campos2014;
mod jarv2015;
mod keshtkaran2016;
mod marginal;
mod marinakis2015;
mod souffriau2010;

pub type Route = Vec<Point>;
pub use campos2014::ConstructionStatistics;
pub use marginal::CriterionSite;
use marginal::{Criterion, MarginalSites};

pub const MAX_WORKERS: usize = jarv2015::MAX_WORKERS;

#[derive(Clone, Copy)]
pub enum PaperProfile {
    CamposTable1,
    CamposTable2,
    CamposTable3,
    KeshtkaranAlpha,
    Jarv,
}

impl PaperProfile {
    pub fn methods(self) -> Vec<Method> {
        let mut selected = Vec::new();
        for &method in methods() {
            match (self, method.algorithm) {
                (Self::CamposTable1, Algorithm::Campos(_, _, false)) => {
                    selected.extend(
                        campos2014::TABLE1_ALPHAS.map(|alpha| method.with_alpha(alpha).unwrap()),
                    );
                }
                (Self::CamposTable2, Algorithm::Campos(construction, _, true)) => {
                    for (candidate, alpha) in campos2014::TABLE2_CONFIGURATIONS {
                        if candidate == construction {
                            let mut method = method.with_alpha(alpha).unwrap();
                            method.default_iterations = campos2014::EXPERIMENT_SAMPLES;
                            selected.push(method);
                        }
                    }
                }
                (Self::CamposTable3, Algorithm::CamposCombined(_)) => selected.push(method),
                (Self::KeshtkaranAlpha, Algorithm::Keshtkaran(_)) => {
                    selected.extend(keshtkaran2016::APPENDIX_ALPHAS.map(|alpha| {
                        let mut method = method.with_alpha(alpha).unwrap();
                        method.default_iterations = 5_000;
                        method
                    }));
                }
                (Self::Jarv, Algorithm::Jarv(_, _)) => selected.push(method),
                _ => {}
            }
        }
        selected
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RunConfig {
    pub seed: u64,
    /// Com `None`, usa o limite de iterações padrão do método.
    pub iterations: Option<usize>,
    /// Limita o número de avaliações de rotas e movimentos, quando informado.
    pub evaluations: Option<u64>,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            iterations: None,
            evaluations: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Solution {
    /// Índices internos das visitas, com origem e destino implícitos.
    pub route: Route,
    pub status: TourStatus,
}

#[derive(Debug, Clone)]
pub struct RunResult {
    pub solution: Option<Solution>,
    /// Construções iniciadas, inclusive quando o teto de avaliações interrompe a última.
    pub builds: u64,
    pub evaluations: u64,
}

pub struct ConstructionReport {
    pub statistics: Option<ConstructionStatistics>,
    pub builds: u64,
    pub evaluations: u64,
}

#[derive(Clone, Copy)]
pub struct Method {
    pub id: &'static str,
    pub name: &'static str,
    pub citation: &'static str,
    pub url: &'static str,
    pub default_iterations: usize,
    /// O trabalho de referência testa o algoritmo no OP clássico.
    pub classical_reference: bool,
    algorithm: Algorithm,
    criterion_sites: &'static [CriterionSite],
    marginal_sites: MarginalSites,
}

#[derive(Clone, Copy)]
enum Algorithm {
    Campos(campos2014::Construction, f64, bool),
    CamposCombined(bool),
    Keshtkaran(f64),
    Jarv(jarv2015::Mode, usize),
    Bouatouche(bouatouche2022::Mode, f64),
    Fixed(fn(&mut Search<'_>) -> Route),
}

impl Method {
    pub fn criterion_sites(&self) -> &'static [CriterionSite] {
        self.criterion_sites
    }

    pub fn active_criterion_sites(&self) -> impl Iterator<Item = CriterionSite> + '_ {
        self.criterion_sites
            .iter()
            .copied()
            .filter(|&site| self.marginal_sites.contains(site))
    }

    pub fn with_marginal_sites(
        mut self,
        sites: impl IntoIterator<Item = CriterionSite>,
    ) -> Option<Self> {
        let mut marginal = MarginalSites::EMPTY;
        for site in sites {
            if !self.criterion_sites.contains(&site) || marginal.contains(site) {
                return None;
            }
            marginal.insert(site);
        }
        self.marginal_sites = marginal;
        Some(self)
    }

    pub fn experiment_id(&self) -> Cow<'static, str> {
        if self.marginal_sites == MarginalSites::EMPTY {
            return Cow::Borrowed(self.id);
        }
        let suffix = self
            .active_criterion_sites()
            .map(CriterionSite::name)
            .collect::<Vec<_>>()
            .join("_");
        Cow::Owned(format!("{}-marginal-{suffix}", self.id))
    }

    pub fn marginal_variants(&self) -> impl Iterator<Item = Method> + '_ {
        let count = self.criterion_sites.len();
        // Com três pontos: A, B, C, A+B, A+C, B+C. Um ponto sozinho
        // ainda precisa de uma variante experimental.
        let end = if count == 1 { 2 } else { (1u16 << count) - 1 };
        (1..end).map(|mask| {
            let sites = self
                .criterion_sites
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(index, site)| (mask & (1 << index) != 0).then_some(site));
            self.with_marginal_sites(sites).unwrap()
        })
    }

    pub fn alpha(&self) -> Option<f64> {
        match self.algorithm {
            Algorithm::Campos(_, alpha, _)
            | Algorithm::Keshtkaran(alpha)
            | Algorithm::Bouatouche(_, alpha) => Some(alpha),
            _ => None,
        }
    }

    /// Configura o α da RCL nos métodos com um α fixo ajustável.
    pub fn with_alpha(mut self, alpha: f64) -> Option<Self> {
        if !(0.0..=1.0).contains(&alpha) {
            return None;
        }
        self.algorithm = match self.algorithm {
            Algorithm::Campos(construction, _, local_search) => {
                Algorithm::Campos(construction, alpha, local_search)
            }
            Algorithm::Keshtkaran(_) => Algorithm::Keshtkaran(alpha),
            Algorithm::Bouatouche(mode, _) => Algorithm::Bouatouche(mode, alpha),
            _ => return None,
        };
        Some(self)
    }

    pub fn workers(&self) -> Option<usize> {
        match self.algorithm {
            Algorithm::Jarv(_, workers) => Some(workers),
            _ => None,
        }
    }

    pub fn with_workers(mut self, workers: usize) -> Option<Self> {
        let Algorithm::Jarv(mode, _) = self.algorithm else {
            return None;
        };
        if !(1..=MAX_WORKERS).contains(&workers) {
            return None;
        }
        self.algorithm = Algorithm::Jarv(mode, workers);
        Some(self)
    }

    pub fn construction_statistics(
        &self,
        problem: &Problem,
        config: RunConfig,
    ) -> Option<ConstructionStatistics> {
        self.construction_report(problem, config, None)?.statistics
    }

    pub fn construction_report(
        &self,
        problem: &Problem,
        config: RunConfig,
        builds: Option<u64>,
    ) -> Option<ConstructionReport> {
        let Algorithm::Campos(construction, alpha, false) = self.algorithm else {
            return None;
        };
        let mut search = self.search(problem, config, builds);
        let statistics =
            if search.iterations == 0 || search.exhausted() || search.builds_remaining() == 0 {
                None
            } else {
                campos2014::construction_statistics(&mut search, construction, alpha)
            };
        Some(ConstructionReport {
            statistics,
            builds: search.builds,
            evaluations: search.evaluations,
        })
    }

    fn search<'a>(
        &self,
        problem: &'a Problem,
        config: RunConfig,
        build_limit: Option<u64>,
    ) -> Search<'a> {
        let default_iterations = if build_limit.is_some() {
            usize::MAX
        } else {
            self.default_iterations
        };
        Search {
            problem,
            rng: SmallRng::seed_from_u64(config.seed),
            iterations: config.iterations.unwrap_or(default_iterations),
            build_limit,
            builds: 0,
            evaluation_limit: config.evaluations,
            evaluations: 0,
            marginal: self.marginal_sites,
            trace: None,
        }
    }

    pub fn run(&self, problem: &Problem, config: RunConfig) -> RunResult {
        self.run_search(self.search(problem, config, None))
    }

    /// Limita o total de construções principais. Com vários trabalhadores,
    /// o teto é compartilhado entre eles.
    pub fn run_with_builds(&self, problem: &Problem, config: RunConfig, builds: u64) -> RunResult {
        self.run_search(self.search(problem, config, Some(builds)))
    }

    /// Registra as rotas finais das construções e a melhor rota da repetição.
    pub fn run_recording(
        &self,
        problem: &Problem,
        config: RunConfig,
        builds: Option<u64>,
    ) -> (RunResult, Vec<Route>) {
        let mut trace = Mutex::new(HashSet::new());
        let mut search = self.search(problem, config, builds);
        search.trace = Some(&trace);
        let result = self.run_search(search);
        if let Some(solution) = &result.solution {
            trace
                .get_mut()
                .expect("coletor de rotas")
                .insert(solution.route.clone());
        }
        let mut routes: Vec<_> = trace
            .into_inner()
            .expect("coletor de rotas")
            .into_iter()
            .collect();
        routes.sort_unstable();
        (result, routes)
    }

    fn run_search(&self, mut search: Search<'_>) -> RunResult {
        let problem = search.problem;
        let route =
            if search.iterations == 0 || search.exhausted() || search.builds_remaining() == 0 {
                Vec::new()
            } else {
                match self.algorithm {
                    Algorithm::Campos(construction, alpha, true) => {
                        campos2014::solve(&mut search, construction, alpha, false)
                    }
                    Algorithm::Campos(construction, alpha, false) => {
                        campos2014::solve_construction(&mut search, construction, alpha)
                    }
                    Algorithm::CamposCombined(path_relinking) => {
                        campos2014::solve_combined(&mut search, path_relinking)
                    }
                    Algorithm::Keshtkaran(alpha) => {
                        keshtkaran2016::solve_with_alpha(&mut search, alpha)
                    }
                    Algorithm::Jarv(mode, workers) => {
                        jarv2015::solve_parallel(&mut search, mode, workers)
                    }
                    Algorithm::Bouatouche(mode, alpha) => bouatouche2022::solve_with_parameters(
                        &mut search,
                        mode,
                        bouatouche2022::Parameters {
                            alpha,
                            ..Default::default()
                        },
                    ),
                    Algorithm::Fixed(solve) => solve(&mut search),
                }
            };

        // Recalcula o custo final diretamente, sem o erro acumulado dos deltas.
        let result = problem.eval_route(&route);
        let solution = if result.total_consume <= problem.tmax {
            Some(Solution {
                route,
                status: TourStatus {
                    cost: result.total_consume,
                    score: result.total_score,
                },
            })
        } else if problem.costs[(0, 1)] <= problem.tmax {
            Some(Solution {
                route: Vec::new(),
                status: TourStatus {
                    cost: problem.costs[(0, 1)],
                    score: 0,
                },
            })
        } else {
            None
        };
        RunResult {
            solution,
            builds: search.builds,
            evaluations: search.evaluations,
        }
    }
}

pub fn methods() -> &'static [Method] {
    use CriterionSite::{
        Construction, Elite, LocalExchange, LocalInsert, Parents, Perturbation, Reconstruction,
        RelinkInsert, RelinkRemove, Repair, Survivors, Tabu,
    };
    use campos2014::Construction::{C1, C2, C3, C4};

    const CONSTRUCTION: &[CriterionSite] = &[Construction];
    const CONSTRUCTION_LOCAL: &[CriterionSite] = &[Construction, LocalInsert, LocalExchange];
    const CAMPOS_RELINKING: &[CriterionSite] = &[
        Construction,
        LocalInsert,
        LocalExchange,
        RelinkInsert,
        RelinkRemove,
    ];
    const SOUFFRIAU_RELINKING: &[CriterionSite] = &[
        Construction,
        LocalInsert,
        LocalExchange,
        RelinkInsert,
        RelinkRemove,
        Elite,
    ];
    const MEMGRASP: &[CriterionSite] = &[Construction, LocalInsert, Repair, Parents, Survivors];
    const GRILS: &[CriterionSite] = &[Construction, Perturbation];
    const JARV_RELINKING: &[CriterionSite] = &[Construction, RelinkInsert, RelinkRemove, Elite];
    const GRASP_SR: &[CriterionSite] = &[Construction, Reconstruction, LocalExchange];
    const AIDCH: &[CriterionSite] = &[Construction, Reconstruction];
    const TABU_SEARCH: &[CriterionSite] = &[Construction, Tabu];
    const ALONSO_LOCAL: &[CriterionSite] = &[Construction, LocalExchange];

    const CAMPOS_URL: &str = "https://doi.org/10.1057/jors.2013.156";
    const CAMPOS: &str = "Campos, Martí, Sánchez-Oro e Duarte (2014)";
    const JARV_URL: &str =
        "https://digikogu.taltech.ee/en/Download/e884acce-52bd-4b7a-82ee-cdfd9efdbcd0";
    const JARV: &str = "Järv (2015)";
    const SOUFFRIAU_URL: &str = "https://doi.org/10.1016/j.cor.2009.05.002";
    const SOUFFRIAU: &str = "Souffriau, Vansteenwegen, Vanden Berghe e Van Oudheusden (2010)";
    const BEN_SAID_URL: &str = "https://doi.org/10.1016/j.ifacol.2016.07.819";
    const BEN_SAID: &str = "Ben-Said, El-Hajj e Moukrim (2016)";
    const BOUATOUCHE_URL: &str = "https://doi.org/10.4018/IJAMC.292502";
    const BOUATOUCHE: &str = "Bouatouche e Belkadi (2022)";
    const ALONSO_URL: &str = "https://dialnet.unirioja.es/servlet/articulo?codigo=9207195";
    const ALONSO: &str = "Alonso, Gutiérrez, Moreno-Pérez e Brito (2023)";
    static METHODS: &[Method] = &[
        Method {
            id: "souffriau2010-grasp-top1",
            name: "GRASP (TOP de uma rota)",
            citation: SOUFFRIAU,
            url: SOUFFRIAU_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| souffriau2010::solve(search, false)),
        },
        Method {
            id: "souffriau2010-grasp-pr-fast-top1",
            name: "Fast Path Relinking (TOP de uma rota)",
            citation: SOUFFRIAU,
            url: SOUFFRIAU_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: SOUFFRIAU_RELINKING,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| souffriau2010::solve(search, true)),
        },
        Method {
            id: "souffriau2010-grasp-pr-slow-top1",
            name: "Slow Path Relinking (TOP de uma rota)",
            citation: SOUFFRIAU,
            url: SOUFFRIAU_URL,
            default_iterations: 2_000,
            classical_reference: false,
            criterion_sites: SOUFFRIAU_RELINKING,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(souffriau2010::solve_slow),
        },
        Method {
            id: "campos2014-grasp-c1",
            name: "GRASP C1",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C1, 0.2, true),
        },
        Method {
            id: "campos2014-grasp-c2",
            name: "GRASP C2",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C2, 0.2, true),
        },
        Method {
            id: "campos2014-grasp-c3",
            name: "GRASP C3",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C3, 0.2, true),
        },
        Method {
            id: "campos2014-grasp-c4",
            name: "GRASP C4",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C4, 0.2, true),
        },
        Method {
            id: "campos2014-c1",
            name: "Construction C1",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: campos2014::EXPERIMENT_SAMPLES,
            classical_reference: true,
            criterion_sites: CONSTRUCTION,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C1, 0.2, false),
        },
        Method {
            id: "campos2014-c2",
            name: "Construction C2",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: campos2014::EXPERIMENT_SAMPLES,
            classical_reference: true,
            criterion_sites: CONSTRUCTION,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C2, 0.2, false),
        },
        Method {
            id: "campos2014-c3",
            name: "Construction C3",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: campos2014::EXPERIMENT_SAMPLES,
            classical_reference: true,
            criterion_sites: CONSTRUCTION,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C3, 0.2, false),
        },
        Method {
            id: "campos2014-c4",
            name: "Construction C4",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: campos2014::EXPERIMENT_SAMPLES,
            classical_reference: true,
            criterion_sites: CONSTRUCTION,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Campos(C4, 0.2, false),
        },
        Method {
            id: "campos2014-grasp-pr",
            name: "GRASP-PR",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CAMPOS_RELINKING,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::CamposCombined(true),
        },
        Method {
            id: "campos2014-grasp",
            name: "GRASP",
            citation: CAMPOS,
            url: CAMPOS_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: CONSTRUCTION_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::CamposCombined(false),
        },
        Method {
            id: "marinakis2015-memgrasp",
            name: "MemGRASP",
            citation: "Marinakis, Politis, Marinaki e Matsatsinis (2015)",
            url: "https://doi.org/10.1007/978-3-319-18167-7_10",
            default_iterations: 100,
            classical_reference: true,
            criterion_sites: MEMGRASP,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(marinakis2015::solve),
        },
        Method {
            id: "jarv2015-grils-i",
            name: "GRILS-I (um trabalhador)",
            citation: JARV,
            url: JARV_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: GRILS,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(jarv2015::solve),
        },
        Method {
            id: "jarv2015-grasp-pr",
            name: "GRASP-PR (um trabalhador)",
            citation: JARV,
            url: JARV_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: JARV_RELINKING,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(jarv2015::solve_path_relinking),
        },
        Method {
            id: "jarv2015-grils-i-parallel",
            name: "GRILS-I (independent parallel search)",
            citation: JARV,
            url: JARV_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: GRILS,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Jarv(jarv2015::Mode::Independent, jarv2015::DEFAULT_WORKERS),
        },
        Method {
            id: "jarv2015-grils-t",
            name: "GRILS-T (trajectory rejoining)",
            citation: JARV,
            url: JARV_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: GRILS,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Jarv(
                jarv2015::Mode::TrajectoryRejoining,
                jarv2015::DEFAULT_WORKERS,
            ),
        },
        Method {
            id: "jarv2015-grasp-pr-parallel",
            name: "GRASP-PR (cooperative parallel search)",
            citation: JARV,
            url: JARV_URL,
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: JARV_RELINKING,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Jarv(jarv2015::Mode::PathRelinking, jarv2015::DEFAULT_WORKERS),
        },
        Method {
            id: "keshtkaran2016-grasp-sr",
            name: "GRASP-SR (reimplementação de Le et al.)",
            citation: "Keshtkaran e Ziarati (2016)",
            url: "https://doi.org/10.1007/s10732-016-9316-7",
            default_iterations: 500,
            classical_reference: true,
            criterion_sites: GRASP_SR,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Keshtkaran(0.2),
        },
        Method {
            id: "ben-said2016-aidch-op",
            name: "AIDCH (adaptação para OP)",
            citation: BEN_SAID,
            url: BEN_SAID_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: AIDCH,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| ben_said2016::solve(search, true)),
        },
        Method {
            id: "ben-said2016-aidch-op-random",
            name: "AIDCH without adaptive construction (adaptação para OP)",
            citation: BEN_SAID,
            url: BEN_SAID_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: AIDCH,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| ben_said2016::solve(search, false)),
        },
        Method {
            id: "ben-said2016-aidch-op-fixed-destruction",
            name: "AIDCH without adaptive destruction (adaptação para OP)",
            citation: BEN_SAID,
            url: BEN_SAID_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: AIDCH,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(ben_said2016::solve_without_adaptive_destruction),
        },
        Method {
            id: "bouatouche2022-grasp-tb-op",
            name: "GRASP-TB (adaptação para OP)",
            citation: BOUATOUCHE,
            url: BOUATOUCHE_URL,
            default_iterations: 100,
            classical_reference: false,
            criterion_sites: TABU_SEARCH,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Bouatouche(bouatouche2022::Mode::Hybrid, 0.4),
        },
        Method {
            id: "bouatouche2022-grasp-op",
            name: "GRASP (adaptação para OP)",
            citation: BOUATOUCHE,
            url: BOUATOUCHE_URL,
            default_iterations: 100,
            classical_reference: false,
            criterion_sites: CONSTRUCTION,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Bouatouche(bouatouche2022::Mode::Grasp, 0.4),
        },
        Method {
            id: "bouatouche2022-tabu-op",
            name: "Tabu (adaptação para OP)",
            citation: BOUATOUCHE,
            url: BOUATOUCHE_URL,
            default_iterations: 100,
            classical_reference: false,
            criterion_sites: TABU_SEARCH,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Bouatouche(bouatouche2022::Mode::Tabu, 0.4),
        },
        Method {
            id: "alonso2023-grasp-k3-op",
            name: "GRASP (RCL size = 3, adaptação para OP)",
            citation: ALONSO,
            url: ALONSO_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: ALONSO_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| alonso2023::solve(search, 3)),
        },
        Method {
            id: "alonso2023-grasp-k4-op",
            name: "GRASP (RCL size = 4, adaptação para OP)",
            citation: ALONSO,
            url: ALONSO_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: ALONSO_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| alonso2023::solve(search, 4)),
        },
        Method {
            id: "alonso2023-grasp-k5-op",
            name: "GRASP (RCL size = 5, adaptação para OP)",
            citation: ALONSO,
            url: ALONSO_URL,
            default_iterations: 500,
            classical_reference: false,
            criterion_sites: ALONSO_LOCAL,
            marginal_sites: MarginalSites::EMPTY,
            algorithm: Algorithm::Fixed(|search| alonso2023::solve(search, 5)),
        },
    ];
    METHODS
}

struct Search<'a> {
    problem: &'a Problem,
    rng: SmallRng,
    iterations: usize,
    build_limit: Option<u64>,
    builds: u64,
    evaluation_limit: Option<u64>,
    evaluations: u64,
    marginal: MarginalSites,
    trace: Option<&'a Mutex<HashSet<Route>>>,
}

impl Search<'_> {
    fn record_build(&self, route: &[Point], status: TourStatus) {
        if let Some(trace) = self.trace
            && status.cost <= self.problem.tmax
        {
            let mut trace = trace.lock().expect("coletor de rotas");
            if !trace.contains(route) {
                trace.insert(route.to_vec());
            }
        }
    }

    fn builds_remaining(&self) -> u64 {
        self.build_limit
            .unwrap_or(u64::MAX)
            .saturating_sub(self.builds)
    }

    fn start_build(&mut self) -> bool {
        if self.builds_remaining() == 0 || self.exhausted() {
            return false;
        }
        self.builds += 1;
        true
    }

    fn criterion(&mut self, site: CriterionSite) -> Criterion {
        if self.marginal.contains(site) {
            Criterion::draw(&mut self.rng)
        } else {
            Criterion::Original
        }
    }

    fn limit(&self) -> Option<u64> {
        self.evaluation_limit
    }

    fn used(&self) -> u64 {
        self.evaluations
    }

    fn remaining(&self) -> u64 {
        self.evaluation_limit
            .unwrap_or(u64::MAX)
            .saturating_sub(self.evaluations)
    }

    fn exhausted(&self) -> bool {
        self.remaining() == 0
    }

    fn evaluate(&mut self, route: &[Point]) -> Option<TourStatus> {
        self.problem.eval_tour(
            &mut self.evaluations,
            self.evaluation_limit.unwrap_or(u64::MAX),
            route,
        )
    }

    fn insertion(
        &mut self,
        route: &[Point],
        status: TourStatus,
        point: Point,
        index: usize,
    ) -> Option<TourStatus> {
        if self.exhausted() {
            return None;
        }
        self.evaluations += 1;
        let previous = if index == 0 {
            0
        } else {
            usize::from(route[index - 1])
        };
        let next = route.get(index).copied().map_or(1, usize::from);
        let point = usize::from(point);
        let costs = &self.problem.costs;
        let added = costs[(previous, point)] + costs[(point, next)];
        let replaced = costs[(previous, next)];
        let mut cost = status.cost + (added - replaced);
        // Perto do limite, some os arcos na mesma ordem usada pela avaliação final.
        let rounding = f64::EPSILON * (route.len() + 3) as f64 * status.cost.max(added).max(1.0);
        if !cost.is_finite() || cost < 0.0 || (cost - self.problem.tmax).abs() <= rounding {
            let mut previous = 0;
            cost = 0.0;
            for next in route[..index]
                .iter()
                .copied()
                .map(usize::from)
                .chain(std::iter::once(point))
                .chain(route[index..].iter().copied().map(usize::from))
                .chain(std::iter::once(1))
            {
                cost += costs[(previous, next)];
                previous = next;
            }
        }
        Some(TourStatus {
            cost,
            score: status.score + u32::from(self.problem.scores[point]),
        })
    }
}

fn better(candidate: TourStatus, incumbent: TourStatus) -> bool {
    candidate.score > incumbent.score
        || (candidate.score == incumbent.score && candidate.cost < incumbent.cost)
}

fn shorten(search: &mut Search<'_>, solution: &mut Solution) {
    loop {
        let mut improved = false;
        'moves: for start in 0..solution.route.len() {
            for end in start + 1..solution.route.len() {
                solution.route[start..=end].reverse();
                if let Some(status) = search.evaluate(&solution.route)
                    && status.cost < solution.status.cost
                {
                    solution.status = status;
                    improved = true;
                    break 'moves;
                }
                solution.route[start..=end].reverse();
                if search.exhausted() {
                    return;
                }
            }
        }
        if !improved {
            break;
        }
    }
}
