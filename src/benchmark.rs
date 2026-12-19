use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::str::FromStr;
use std::thread;
use std::time::{Duration, Instant};

use orienteering::Problem;
use orienteering::grasp::{
    MAX_WORKERS, Method, PaperProfile, Route, RunConfig, RunResult, methods,
};
use orienteering::instances::{Instance, InstanceFormat};

mod route_output;
use route_output::RouteOutput;

const DEFAULT_BUILDS: u64 = 500;

fn classical_methods() -> impl Iterator<Item = &'static Method> {
    methods().iter().filter(|method| method.classical_reference)
}

pub(super) fn experiment_methods(marginal: bool, output: &mut impl Write) -> io::Result<()> {
    for method in classical_methods() {
        writeln!(output, "{}", method.id)?;
        if marginal {
            for variant in method.marginal_variants() {
                writeln!(output, "{}", variant.experiment_id())?;
            }
        }
    }
    Ok(())
}

pub(super) fn experiment(root: &Path, output: &mut impl Write) -> io::Result<()> {
    let instance = std::env::var_os("OP_INSTANCE")
        .ok_or_else(|| invalid("Defina OP_INSTANCE com o nome ou caminho da instância."))?;
    let mut args = vec![instance, "--tours".into()];
    let defaults = [
        ("OP_SEED", "--seed", "1"),
        ("OP_REPEATS", "--repeats", "30"),
        ("OP_WORKERS", "--workers", "23"),
    ];
    for (key, flag, default) in defaults {
        args.push(flag.into());
        args.push(
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.into()),
        );
    }
    let builds = std::env::var_os("OP_BUILDS").filter(|value| !value.is_empty());
    let credits = std::env::var_os("OP_CREDITS").filter(|value| !value.is_empty());
    if builds.is_some() || credits.is_none() {
        args.extend([
            "--builds".into(),
            builds.unwrap_or_else(|| DEFAULT_BUILDS.to_string().into()),
        ]);
    }
    if let Some(credits) = credits {
        args.extend(["--evaluations".into(), credits]);
    }
    let methods = std::env::var_os("OP_METHODS")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("OP_METHOD").filter(|value| !value.is_empty()))
        .unwrap_or_else(|| {
            classical_methods()
                .map(|method| method.id)
                .collect::<Vec<_>>()
                .join(",")
                .into()
        });
    args.extend(["--methods".into(), methods]);
    compare(root, &args, output)
}

pub(super) fn list_methods(output: &mut impl Write) -> io::Result<()> {
    for method in methods() {
        for version in std::iter::once(*method).chain(method.marginal_variants()) {
            writeln!(
                output,
                "{}\t{}\t{}\t{}",
                version.experiment_id(),
                version.name,
                version.citation,
                version.url
            )?;
        }
    }
    Ok(())
}

pub(super) fn list_marginal_methods(id: Option<&OsStr>, output: &mut impl Write) -> io::Result<()> {
    let selected;
    let base = if let Some(id) = id {
        selected = find_method(id)?;
        std::slice::from_ref(&selected)
    } else {
        methods()
    };
    for method in base {
        for version in method.marginal_variants() {
            let sites = version
                .active_criterion_sites()
                .map(|site| site.name())
                .collect::<Vec<_>>()
                .join(",");
            writeln!(
                output,
                "{}\t{}\t{sites}",
                version.experiment_id(),
                method.id
            )?;
        }
    }
    Ok(())
}

pub(super) fn solve(root: &Path, args: &[OsString], output: &mut impl Write) -> io::Result<()> {
    let [id, path, flags @ ..] = args else {
        return Err(invalid(
            "Use solve <método> <instância>. Consulte methods para listar os métodos.",
        ));
    };
    let mut options = Options::parse(flags, false)?;
    let method = configure(find_method(id)?, &options)?;
    if options.builds.is_none()
        && options.config.evaluations.is_none()
        && options.config.iterations.is_none()
    {
        options.builds = Some(method.default_iterations as u64);
    }
    let instance = super::input_instance(root, Path::new(path))?;
    let instance_data = instance.load()?;
    let start = Instant::now();
    let result = options.run(method, &instance_data.problem, options.config);
    let elapsed = start.elapsed().as_secs_f64() * 1_000.0;

    writeln!(
        output,
        "Método\t{} ({})",
        method.experiment_id(),
        method.name
    )?;
    writeln!(
        output,
        "Referência\t{}\nInstância\t{}",
        method.citation, instance.name
    )?;
    if let Some(alpha) = method.alpha() {
        writeln!(output, "α\t{alpha}")?;
    }
    if let Some(workers) = method.workers() {
        writeln!(output, "Trabalhadores configurados\t{workers}")?;
    }
    writeln!(
        output,
        "Semente\t{}\nBuilds iniciadas\t{}\nAvaliações\t{}\nTempo (ms)\t{elapsed:.3}",
        options.config.seed, result.builds, result.evaluations
    )?;
    if let Some(solution) = result.solution {
        writeln!(
            output,
            "Pontuação\t{}\nCusto\t{}",
            solution.status.score, solution.status.cost
        )?;
        write!(output, "Rota\t{}", instance_data.node_ids[0])?;
        for point in solution.route {
            write!(output, " -> {}", instance_data.node_ids[usize::from(point)])?;
        }
        writeln!(output, " -> {}", instance_data.node_ids[1])?;
    } else {
        writeln!(output, "Rota viável não encontrada")?;
    }
    Ok(())
}

pub(super) fn compare(root: &Path, args: &[OsString], output: &mut impl Write) -> io::Result<()> {
    let mut options = Options::parse(args, true)?;
    if options.builds.is_none() && options.config.iterations.is_none() {
        if options.config.evaluations.is_some() {
            options.config.iterations = Some(usize::MAX);
        } else {
            options.builds = Some(DEFAULT_BUILDS);
        }
    }

    let base = if options.methods.is_empty() {
        methods()
    } else {
        &options.methods
    };
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    for &method in base {
        if seen.insert(method.experiment_id()) {
            selected.push(method);
        }
        if options.marginal && method.active_criterion_sites().next().is_none() {
            selected.extend(
                method
                    .marginal_variants()
                    .filter(|variant| seen.insert(variant.experiment_id())),
            );
        }
    }
    compare_selected(root, &options, selected, output)
}

pub(super) fn paper(root: &Path, args: &[OsString], output: &mut impl Write) -> io::Result<()> {
    let Some((profile, flags)) = args.split_first() else {
        return Err(invalid("Informe um perfil de paper. Consulte --help."));
    };
    let profile = match profile.to_str() {
        Some("campos-table1") => PaperProfile::CamposTable1,
        Some("campos-table2") => PaperProfile::CamposTable2,
        Some("campos-table3") => PaperProfile::CamposTable3,
        Some("keshtkaran-alpha") => PaperProfile::KeshtkaranAlpha,
        Some("jarv") => PaperProfile::Jarv,
        _ => return Err(invalid(format!("Perfil desconhecido {profile:?}."))),
    };
    let mut options = Options::parse(flags, true)?;
    if !options.methods.is_empty() || options.alpha.is_some() || options.marginal {
        return Err(invalid(
            "O perfil de paper define os métodos e os valores de α.",
        ));
    }
    if matches!(profile, PaperProfile::KeshtkaranAlpha) && !options.repeats_explicit {
        options.repeats = 100;
    }
    let selected = profile.methods();
    if !matches!(profile, PaperProfile::CamposTable1) {
        return compare_selected(root, &options, selected, output);
    }
    if options.tours {
        return Err(invalid(
            "campos-table1 gera as estatísticas agregadas das construções. Consulte compare --tours para exportar rotas.",
        ));
    }
    if options.routes_output.is_some() {
        return Err(invalid("Use compare para gravar o arquivo de rotas."));
    }
    if options.progress_output.is_some() {
        return Err(invalid(
            "Use compare para gravar o progresso das repetições.",
        ));
    }
    let instances = selected_instances(root, &options.instances)?;
    let last_seed = options.last_seed()?;
    writeln!(
        output,
        "instance,method,seed,alpha,samples,mean_score,mean_diversity,builds,evaluations"
    )?;
    for instance in instances {
        let data = instance.load()?;
        let name = instance.name.replace('"', "\"\"");
        for method in &selected {
            let alpha = method.alpha().unwrap();
            for seed in options.config.seed..=last_seed {
                let config = RunConfig {
                    seed,
                    ..options.config
                };
                write!(output, "\"{name}\",{},{seed},{alpha}", method.id)?;
                let report = method
                    .construction_report(&data.problem, config, options.builds)
                    .expect("método de construção de Campos");
                if let Some(stats) = report.statistics {
                    let diversity = stats
                        .mean_diversity
                        .map_or_else(String::new, |value| value.to_string());
                    write!(
                        output,
                        ",{},{},{diversity}",
                        stats.samples, stats.mean_score
                    )?;
                } else {
                    write!(output, ",0,,")?;
                }
                writeln!(output, ",{},{}", report.builds, report.evaluations)?;
            }
            output.flush()?;
        }
    }
    Ok(())
}

fn selected_instances(root: &Path, names: &[OsString]) -> io::Result<Vec<Instance>> {
    if names.is_empty() {
        return Err(invalid("Informe uma instância, classical ou oplib."));
    }
    let mut instances = Vec::new();
    for name in names {
        match name.to_str() {
            Some("classical") => instances.extend(Instance::list(root, InstanceFormat::Classical)?),
            Some("oplib") => instances.extend(Instance::list(root, InstanceFormat::OpLib)?),
            _ => instances.push(super::input_instance(root, Path::new(name))?),
        }
    }
    Ok(instances)
}

fn compare_selected(
    root: &Path,
    options: &Options,
    selected: Vec<Method>,
    output: &mut impl Write,
) -> io::Result<()> {
    let last_seed = options.last_seed()?;
    let selected: Vec<_> = selected
        .into_iter()
        .map(|method| configure(method, options))
        .collect::<io::Result<_>>()?;
    let instances = selected_instances(root, &options.instances)?;
    let mut archive = options
        .routes_output
        .as_deref()
        .map(|path| RouteOutput::create(Path::new(path)))
        .transpose()?;
    let record_routes = archive.is_some();
    let build_limit = options
        .builds
        .map_or_else(String::new, |count| count.to_string());
    write!(
        output,
        "instance,method,seed,alpha,feasible,score,cost,evaluations,elapsed_ms,visits,workers"
    )?;
    if options.tours {
        write!(output, ",tour,problem_size,problem_budget")?;
    }
    write!(output, ",builds")?;
    if record_routes {
        write!(output, ",unique_routes")?;
    }
    writeln!(output)?;
    let progress = options.progress_output.as_deref().map(Path::new);
    let mut completed = 0u128;
    let mut last_progress = Instant::now();
    for instance in instances {
        let data = instance.load()?;
        let name = instance.name.replace('"', "\"\"");
        for &method in &selected {
            let method = if let (Some(jobs), Some(workers)) = (options.jobs, method.workers()) {
                method.with_workers(workers.min(jobs)).unwrap()
            } else {
                method
            };
            let method_id = method.experiment_id();
            let alpha = method
                .alpha()
                .map_or_else(String::new, |alpha| alpha.to_string());
            let workers = method.workers().unwrap_or(1);
            let reservation = options.builds.map_or(workers, |builds| {
                usize::try_from(builds)
                    .unwrap_or(usize::MAX)
                    .min(workers)
                    .max(1)
            });
            let concurrent = options.jobs.map_or(1, |jobs| jobs / reservation);
            let run = |seed| {
                let config = RunConfig {
                    seed,
                    ..options.config
                };
                let start = Instant::now();
                let (result, routes) = if record_routes {
                    method.run_recording(&data.problem, config, options.builds)
                } else {
                    (options.run(method, &data.problem, config), Vec::new())
                };
                let elapsed = start.elapsed().as_secs_f64() * 1_000.0;
                (seed, result, routes, elapsed)
            };
            let mut write_trial = |(seed, result, routes, elapsed): (
                u64,
                RunResult,
                Vec<Route>,
                f64,
            )|
             -> io::Result<()> {
                let mut unique_routes = 0;
                if let Some(archive) = &mut archive {
                    let destination = archive.writer();
                    for route in routes {
                        let evaluated = data.problem.eval_route(&route);
                        if evaluated.total_consume <= data.problem.tmax {
                            let is_best = result
                                .solution
                                .as_ref()
                                .is_some_and(|solution| solution.route == route);
                            write!(
                                destination,
                                "\"{name}\",{method_id},{seed},{alpha},{build_limit},{},{},{is_best},",
                                evaluated.total_score, evaluated.total_consume,
                            )?;
                            write_tour(destination, &route, &data.node_ids)?;
                            writeln!(destination)?;
                            unique_routes += 1;
                        }
                    }
                }
                if let Some(solution) = result.solution {
                    write!(
                        output,
                        "\"{name}\",{method_id},{seed},{alpha},true,{},{},{},{elapsed:.3},{},{workers}",
                        solution.status.score,
                        solution.status.cost,
                        result.evaluations,
                        solution.route.len()
                    )?;
                    if options.tours {
                        write!(output, ",")?;
                        write_tour(output, &solution.route, &data.node_ids)?;
                    }
                } else {
                    write!(
                        output,
                        "\"{name}\",{method_id},{seed},{alpha},false,,,{},{elapsed:.3},,{workers}",
                        result.evaluations
                    )?;
                    if options.tours {
                        write!(output, ",")?;
                    }
                }
                if options.tours {
                    write!(output, ",{},{}", data.problem.len, data.problem.tmax)?;
                }
                write!(output, ",{}", result.builds)?;
                if record_routes {
                    write!(output, ",{unique_routes}")?;
                }
                writeln!(output)?;
                completed += 1;
                if let Some(path) = progress
                    && (completed == 1 || last_progress.elapsed() >= Duration::from_secs(5))
                {
                    write_progress(path, completed)?;
                    last_progress = Instant::now();
                }
                Ok(())
            };
            let mut seeds = options.config.seed..=last_seed;
            if concurrent <= 1 {
                for seed in seeds {
                    write_trial(run(seed))?;
                }
            } else {
                while let Some(first) = seeds.next() {
                    let batch = std::iter::once(first).chain(seeds.by_ref().take(concurrent - 1));
                    thread::scope(|scope| {
                        let tasks: Vec<_> =
                            batch.map(|seed| scope.spawn(move || run(seed))).collect();
                        for task in tasks {
                            write_trial(task.join().expect("repetição do benchmark"))?;
                        }
                        Ok::<(), io::Error>(())
                    })?;
                }
            }
            output.flush()?;
        }
    }
    if let Some(archive) = archive {
        archive.finish()?;
    }
    if let Some(path) = progress {
        write_progress(path, completed)?;
    }
    Ok(())
}

fn write_progress(path: &Path, completed: u128) -> io::Result<()> {
    let temporary = path.with_extension("progress.tmp");
    fs::write(&temporary, format!("{completed}\n"))?;
    fs::rename(temporary, path)
}

fn write_tour(output: &mut impl Write, route: &Route, node_ids: &[usize]) -> io::Result<()> {
    write!(output, "\"[")?;
    for (index, &point) in route.iter().enumerate() {
        if index > 0 {
            write!(output, ", ")?;
        }
        write!(output, "{}", node_ids[usize::from(point)])?;
    }
    write!(output, "]\"")
}

struct Options {
    config: RunConfig,
    builds: Option<u64>,
    repeats: u64,
    repeats_explicit: bool,
    alpha: Option<f64>,
    workers: Option<usize>,
    jobs: Option<usize>,
    routes_output: Option<OsString>,
    progress_output: Option<OsString>,
    tours: bool,
    methods: Vec<Method>,
    marginal: bool,
    instances: Vec<OsString>,
}

impl Options {
    fn run(&self, method: Method, problem: &Problem, config: RunConfig) -> RunResult {
        match self.builds {
            Some(builds) => method.run_with_builds(problem, config, builds),
            None => method.run(problem, config),
        }
    }

    fn last_seed(&self) -> io::Result<u64> {
        self.config
            .seed
            .checked_add(self.repeats - 1)
            .ok_or_else(|| invalid("A sequência de sementes excede o limite de u64."))
    }

    fn parse(args: &[OsString], comparison: bool) -> io::Result<Self> {
        let mut options = Self {
            config: RunConfig::default(),
            builds: None,
            repeats: 1,
            repeats_explicit: false,
            alpha: None,
            workers: None,
            jobs: None,
            routes_output: None,
            progress_output: None,
            tours: false,
            methods: Vec::new(),
            marginal: false,
            instances: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let flag = arg.to_str();
            if comparison && !flag.is_some_and(|arg| arg.starts_with("--")) {
                options.instances.push(arg.clone());
                continue;
            }
            if comparison && flag == Some("--tours") {
                options.tours = true;
                continue;
            }
            if comparison && flag == Some("--marginal") {
                options.marginal = true;
                continue;
            }
            let value = args
                .next()
                .ok_or_else(|| invalid(format!("Falta o valor para {:?}.", arg)))?;
            match flag {
                Some("--seed") => options.config.seed = number(arg, value)?,
                Some("--builds") => options.builds = Some(number(arg, value)?),
                Some("--iterations") => options.config.iterations = Some(number(arg, value)?),
                Some("--evaluations") => options.config.evaluations = Some(number(arg, value)?),
                Some("--routes-output") if comparison => {
                    options.routes_output = Some(value.clone())
                }
                Some("--progress-output") if comparison => {
                    options.progress_output = Some(value.clone())
                }
                Some("--jobs") if comparison => {
                    let jobs = number(arg, value)?;
                    if !(1..=MAX_WORKERS).contains(&jobs) {
                        return Err(invalid(format!("Informe de 1 a {MAX_WORKERS} CPUs.")));
                    }
                    options.jobs = Some(jobs);
                }
                Some("--workers") => {
                    let workers = number(arg, value)?;
                    if !(1..=MAX_WORKERS).contains(&workers) {
                        return Err(invalid(format!(
                            "Informe de 1 a {MAX_WORKERS} trabalhadores."
                        )));
                    }
                    options.workers = Some(workers);
                }
                Some("--alpha") => {
                    let alpha = value
                        .to_str()
                        .and_then(|value| value.parse().ok())
                        .filter(|alpha| (0.0..=1.0).contains(alpha))
                        .ok_or_else(|| {
                            invalid("Informe um valor entre 0 e 1 para --alpha, com ponto decimal.")
                        })?;
                    options.alpha = Some(alpha);
                }
                Some("--repeats") if comparison => {
                    options.repeats = number(arg, value)?;
                    options.repeats_explicit = true;
                    if options.repeats == 0 {
                        return Err(invalid("Informe pelo menos uma repetição."));
                    }
                }
                Some("--methods") if comparison => {
                    let value = value
                        .to_str()
                        .ok_or_else(|| invalid("IDs de métodos devem ser UTF-8."))?;
                    for id in value.split(',') {
                        let method = find_method(OsStr::new(id))?;
                        if !options
                            .methods
                            .iter()
                            .any(|previous| previous.experiment_id() == id)
                        {
                            options.methods.push(method);
                        }
                    }
                }
                _ => return Err(invalid(format!("Opção desconhecida {:?}.", arg))),
            }
        }
        Ok(options)
    }
}

fn configure(mut method: Method, options: &Options) -> io::Result<Method> {
    if let Some(alpha) = options.alpha {
        method = method
            .with_alpha(alpha)
            .ok_or_else(|| invalid(format!("O método {} não aceita --alpha.", method.id)))?;
    }
    if let Some(workers) = options.workers
        && let Some(configured) = method.with_workers(workers)
    {
        method = configured;
    }
    Ok(method)
}

fn find_method(id: &OsStr) -> io::Result<Method> {
    let unknown = || invalid(format!("Método desconhecido {:?}. Consulte methods.", id));
    let id = id.to_str().ok_or_else(unknown)?;
    let base = id.split_once("-marginal-").map_or(id, |(base, _)| base);
    let method = methods()
        .iter()
        .find(|method| method.id == base)
        .ok_or_else(unknown)?;
    if id == base {
        Ok(*method)
    } else {
        method
            .marginal_variants()
            .find(|variant| variant.experiment_id() == id)
            .ok_or_else(unknown)
    }
}

fn number<T: FromStr>(flag: &OsStr, value: &OsStr) -> io::Result<T> {
    value
        .to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            invalid(format!(
                "Esperava um inteiro não negativo para {:?}, recebi {:?}.",
                flag, value
            ))
        })
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
