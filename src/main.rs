use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use orienteering::instances::{Instance, InstanceFormat};

mod benchmark;

const USAGE: &str = "\
Uso
  grasp-weird list [classical|oplib]
  grasp-weird inspect <nome ou caminho da instância>
  grasp-weird methods
  grasp-weird marginal-methods [método]
  grasp-weird experiment-methods [--marginal]
  grasp-weird experiment   # OP_INSTANCE, OP_METHOD, OP_BUILDS, OP_CREDITS, OP_REPEATS, OP_SEED e OP_WORKERS
  grasp-weird solve <método> <instância> [--seed N] [--builds N] [--iterations N] [--evaluations N]
      [--alpha X] [--workers N]
  grasp-weird compare <instância|classical|oplib>... [--methods ID,ID] [--marginal]
      [--seed N] [--repeats N] [--builds N] [--iterations N] [--evaluations N]
      [--alpha X] [--jobs N] [--workers N] [--tours] [--routes-output arquivo.csv[.gz]]
  grasp-weird paper <campos-table1|campos-table2|campos-table3|keshtkaran-alpha|jarv>
      <instância|classical|oplib>...
      [--seed N] [--repeats N] [--builds N] [--iterations N] [--evaluations N] [--workers N] [--tours]
      campos-table1 gera estatísticas agregadas e não aceita --tours.
";

fn main() -> ExitCode {
    let mut output = io::BufWriter::new(io::stdout().lock());
    match run(&mut output).and_then(|()| output.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

fn run(output: &mut impl Write) -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let root = Path::new("");
    let formats: &[InstanceFormat] = match args.as_slice() {
        [] if std::env::var_os("OP_INSTANCE").is_some() => {
            return benchmark::experiment(root, output);
        }
        [] => return write!(output, "{USAGE}"),
        [arg] if arg == "--help" || arg == "-h" => return write!(output, "{USAGE}"),
        [cmd] if cmd == "list" => &[InstanceFormat::Classical, InstanceFormat::OpLib],
        [cmd, format] if cmd == "list" && format == "classical" => &[InstanceFormat::Classical],
        [cmd, format] if cmd == "list" && format == "oplib" => &[InstanceFormat::OpLib],
        [cmd] if cmd == "methods" => return benchmark::list_methods(output),
        [cmd] if cmd == "marginal-methods" => {
            return benchmark::list_marginal_methods(None, output);
        }
        [cmd, id] if cmd == "marginal-methods" => {
            return benchmark::list_marginal_methods(Some(id), output);
        }
        [cmd] if cmd == "experiment-methods" => {
            return benchmark::experiment_methods(false, output);
        }
        [cmd, flag] if cmd == "experiment-methods" && flag == "--marginal" => {
            return benchmark::experiment_methods(true, output);
        }
        [cmd] if cmd == "experiment" => return benchmark::experiment(root, output),
        [cmd, rest @ ..] if cmd == "solve" => return benchmark::solve(root, rest, output),
        [cmd, rest @ ..] if cmd == "compare" => return benchmark::compare(root, rest, output),
        [cmd, rest @ ..] if cmd == "paper" => return benchmark::paper(root, rest, output),
        [cmd, path] if cmd == "inspect" => {
            let instance = input_instance(root, Path::new(path))?;
            let data = instance.load()?;
            let format = match instance.format {
                InstanceFormat::Classical => "Clássico",
                InstanceFormat::OpLib => "OPLib",
            };
            return writeln!(
                output,
                "Instância\t{}\nFormato\t{format}\nPontos visitáveis\t{}\nLimite de custo\t{}\n\
                 Depósito de origem\t{}\nDepósito de destino\t{}\nCoordenadas\t{}",
                instance.name,
                data.problem.len - 2,
                data.problem.tmax,
                data.node_ids[0],
                data.node_ids[1],
                if data.coordinates.is_some() {
                    "disponíveis"
                } else {
                    "indisponíveis"
                },
            );
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                USAGE.trim_end(),
            ));
        }
    };

    for &format in formats {
        for instance in Instance::list(root, format)? {
            writeln!(output, "{}", instance.path().display())?;
        }
    }
    Ok(())
}

fn input_instance(root: &Path, path: &Path) -> io::Result<Instance> {
    match path.to_str() {
        Some(name) if path.file_name() == Some(path.as_os_str()) && !path.is_file() => {
            Instance::from_name(root, name)
        }
        _ => Instance::from_path(path),
    }
}
