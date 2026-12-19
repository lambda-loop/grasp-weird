import argparse
import csv
import math
import statistics
import time
from collections import Counter, defaultdict
from contextlib import ExitStack, contextmanager, suppress
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path
from tempfile import NamedTemporaryFile


SAMPLE_FIELDS = (
    "instance", "method", "seed", "alpha", "feasible", "score", "cost",
    "evaluations", "elapsed_ms", "visits", "workers", "tour",
)
PROBLEM_FIELDS = ("problem_size", "problem_budget")
RAW_FIELDS = (
    "task", "credits", "build_limit", "profile", "instance_path",
    *SAMPLE_FIELDS, *PROBLEM_FIELDS, "builds", "unique_routes",
)
SUMMARY_FIELDS = (
    "problem_name", "problem_size", "problem_budget", "method_name",
    "best_score", "worst_score", "mean_score", "median_score",
    "score_variance", "standard_deviation", "worst_tour", "best_tour",
    "mean_time", "mean_iters", "num_shots", "credits", "extra_info",
    "num_feasible", "mean_evaluations", "task", "profile", "instance_path",
    "build_limit", "mean_builds", "total_unique_routes",
)


@dataclass(frozen=True)
class Task:
    number: int
    path: str
    budget: int
    budget_kind: str
    archive_routes: bool = False

    @property
    def name(self):
        return Path(self.path).name

    @property
    def budget_fields(self):
        return {
            "credits": self.budget if self.budget_kind == "evaluations" else "",
            "build_limit": self.budget if self.budget_kind == "builds" else "",
        }

    @property
    def file_stem(self):
        if self.archive_routes:
            return f"task-{self.number}-builds-{self.budget}"
        return f"task-{self.number}"

    def route_archive_size(self, run_dir):
        if not self.archive_routes:
            return 0
        archive = run_dir / f"{self.file_stem}.routes.csv.gz"
        size = archive.stat().st_size
        if not size:
            raise ValueError(f"O arquivo de rotas está vazio: {archive}")
        return size


@dataclass
class BudgetProgress:
    task_count: int = 0
    complete: int = 0
    received: int = 0
    in_progress: int = 0
    failed: int = 0
    comparable: int = 0
    bytes_written: int = 0
    route_count: int = 0
    save_routes: bool = False
    solo: Counter = field(default_factory=Counter)
    tied: Counter = field(default_factory=Counter)


def read_tsv(path, fields):
    with path.open(encoding="utf-8", newline="") as source:
        reader = csv.DictReader(source, delimiter="\t", strict=True)
        if reader.fieldnames != list(fields):
            raise ValueError(f"{path} tem um cabeçalho inesperado.")
        for row in reader:
            if None in row or None in row.values():
                raise ValueError(f"{path}, linha {reader.line_num}, tem campos incompletos.")
            yield row


def read_manifest(run_dir):
    metadata = {}
    for row in read_tsv(run_dir / "metadata.tsv", ("key", "value")):
        key = row["key"]
        if key in metadata:
            raise ValueError(f"Metadado repetido em metadata.tsv: {key}")
        metadata[key] = row["value"]

    version = metadata["schema_version"]
    budget_kind = "evaluations" if version == "1" else metadata.get("budget_kind")
    if (
        version not in ("1", "2", "3")
        or budget_kind not in ("builds", "evaluations")
        or (version == "3" and budget_kind != "builds")
    ):
        raise ValueError("Versão de manifesto ou orçamento incompatível em metadata.tsv.")
    profile = metadata["profile"]
    repeats = int(metadata["repeats"])
    first_seed = int(metadata["seed"])
    methods = metadata["methods"].split(",")
    if (
        not profile or repeats <= 0 or first_seed < 0
        or not all(methods) or len(set(methods)) != len(methods)
    ):
        raise ValueError("Perfil, repetições, sementes ou métodos inválidos em metadata.tsv.")

    tasks = []
    seen = set()
    for number, row in enumerate(read_tsv(run_dir / "tasks.tsv", ("task", "instance", budget_kind)), 1):
        budgets = row[budget_kind].split(",") if version == "3" else [row[budget_kind]]
        for budget in budgets:
            task = Task(int(row["task"]), row["instance"], int(budget), budget_kind, version == "3")
            key = (task.path, task.budget)
            if task.number != number or not task.name or task.budget < 0 or key in seen:
                raise ValueError(f"Tarefa inválida ou repetida em tasks.tsv: {row}")
            seen.add(key)
            tasks.append(task)
    if not tasks:
        raise ValueError("Nenhuma tarefa em tasks.tsv.")
    return tasks, profile, repeats, first_seed, methods


def read_samples(run_dir, task, methods, first_seed, repeats):
    path = run_dir / f"{task.file_stem}.csv"
    groups = defaultdict(dict)
    try:
        source = path.open(encoding="utf-8", newline="")
    except FileNotFoundError:
        return groups

    with source:
        reader = csv.DictReader(source, strict=True)
        problem_header = [*SAMPLE_FIELDS, *PROBLEM_FIELDS]
        builds_header = [*problem_header, "builds"]
        archive_header = [*builds_header, "unique_routes"]
        if task.archive_routes and reader.fieldnames != archive_header:
            raise ValueError(f"{path} não registra o número de rotas únicas.")
        if reader.fieldnames not in (list(SAMPLE_FIELDS), problem_header, builds_header, archive_header):
            raise ValueError(f"{path} tem um cabeçalho inesperado.")
        recorded_builds = "builds" in reader.fieldnames
        includes_problem = "problem_size" in reader.fieldnames
        if task.budget_kind == "builds" and not recorded_builds:
            raise ValueError(f"{path} não registra o número de construções.")
        problem_details = None
        for row in reader:
            try:
                if None in row or None in row.values():
                    raise ValueError("Campos incompletos.")
                if row["instance"] not in (task.name, task.path):
                    raise ValueError("Instância diferente da declarada na tarefa.")
                method = row["method"]
                seed = int(row["seed"])
                if method not in methods or not first_seed <= seed < first_seed + repeats:
                    raise ValueError("Método ou semente diferente do manifesto.")
                if seed in groups[method]:
                    raise ValueError("Método e semente duplicados.")
                elapsed = float(row["elapsed_ms"])
                evaluations = int(row["evaluations"])
                if (
                    not math.isfinite(elapsed) or elapsed < 0
                    or evaluations < 0 or (task.budget_kind == "evaluations" and evaluations > task.budget)
                    or int(row["workers"]) < 1
                ):
                    raise ValueError("Tempo, avaliações usadas ou trabalhadores inválidos.")
                if recorded_builds:
                    builds = int(row["builds"])
                    if builds < 0 or (task.budget_kind == "builds" and builds > task.budget):
                        raise ValueError("Número de construções fora do orçamento.")
                if task.archive_routes:
                    unique_routes = int(row["unique_routes"])
                    if not 0 <= unique_routes <= builds + 1:
                        raise ValueError("O número de rotas únicas deve ficar entre zero e o total de builds mais um.")
                    if row["feasible"] == "true" and unique_routes == 0:
                        raise ValueError("A repetição viável deve registrar pelo menos a melhor rota.")
                if row["feasible"] == "true":
                    cost = float(row["cost"])
                    if int(row["score"]) < 0 or not math.isfinite(cost) or cost < 0:
                        raise ValueError("Pontuação ou custo inválido.")
                elif row["feasible"] != "false":
                    raise ValueError("O campo feasible deve ser true ou false.")
                if includes_problem:
                    details = (int(row["problem_size"]), float(row["problem_budget"]))
                    if details[0] < 2 or not math.isfinite(details[1]) or details[1] < 0:
                        raise ValueError("Tamanho ou orçamento da instância inválido.")
                    if row["feasible"] == "true" and cost > details[1]:
                        raise ValueError("Custo da rota viável maior que o orçamento da instância.")
                    if problem_details is not None and details != problem_details:
                        raise ValueError("Tamanho ou orçamento da instância mudou na mesma tarefa.")
                    problem_details = details
                groups[method][seed] = row
            except ValueError as error:
                raise ValueError(f"{path}, linha {reader.line_num}. {error}") from error
    return groups


def feasible(rows):
    return [row for row in rows if row["feasible"] == "true"]


def update_progress(progress, groups, methods, repeats):
    progress.received += sum(map(len, groups.values()))
    if progress.save_routes:
        progress.route_count += sum(
            int(row["unique_routes"]) for samples in groups.values() for row in samples.values()
        )
    if not all(len(groups.get(method, ())) == repeats for method in methods):
        return
    progress.complete += 1

    # Grupos completos têm o mesmo número de sementes. Empates são exatos
    # quando comparamos a soma inteira das pontuações.
    scores = {}
    for method in methods:
        rows = feasible(groups[method].values())
        if len(rows) == repeats:
            scores[method] = sum(int(row["score"]) for row in rows)
    if len(scores) == len(methods):
        progress.comparable += 1
        best = max(scores.values())
        winners = [method for method, score in scores.items() if score == best]
        (progress.solo if len(winners) == 1 else progress.tied).update(winners)


def format_bytes(size):
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if size < 1024 or unit == "TiB":
            return f"{size:.2f} {unit}".replace(".", ",") if unit != "B" else f"{size} B"
        size /= 1024


def print_status(progress_by_budget, methods, repeats, fast):
    for (kind, budget), progress in sorted(progress_by_budget.items()):
        limit = f"{budget:,}".replace(",", ".")
        unit = "construções" if kind == "builds" else "avaliações"
        expected = progress.task_count * len(methods) * repeats
        comparable = (
            "" if fast else f" | {progress.comparable}/{progress.task_count} instâncias comparáveis"
        )
        archive = ""
        if progress.save_routes:
            count = f"{progress.route_count:,}".replace(",", ".")
            archive = f" | {format_bytes(progress.bytes_written)} de rotas comprimidas"
            if not fast:
                archive += f" | {count} rotas registradas"
        partial = ""
        if progress.in_progress:
            results = "resultado parcial" if progress.in_progress == 1 else "resultados parciais"
            partial = f" | {progress.in_progress} {results}"
        failed = ""
        if progress.failed:
            tasks = "tarefa" if progress.failed == 1 else "tarefas"
            failed = f" | {progress.failed} {tasks} com falha"
        print(
            f"{limit} {unit} | {progress.complete}/{progress.task_count} tarefas completas"
            f"{comparable} | {progress.received}/{expected} resultados{partial}{failed}{archive}"
        )
        if progress.comparable:
            width = max(map(len, methods))
            for method in methods:
                solo = progress.solo[method]
                tied = progress.tied[method]
                print(f"  {method:<{width}}  {solo:>3} vitórias, {tied:>3} empates na liderança")


def instance_metadata(path):
    with (Path(__file__).resolve().parent / path).open(encoding="utf-8") as source:
        if Path(path).suffix == ".txt":
            budget = source.readline().split()[0]
            return sum(bool(line.strip()) for line in source), budget
        headers = {}
        for line in source:
            if line.strip().endswith("_SECTION"):
                break
            key, separator, value = line.partition(":")
            if separator:
                headers[key.strip()] = value.strip()
        return int(headers["DIMENSION"]) + 1, headers["COST_LIMIT"]


def grouped_rows(groups, methods):
    for method in methods:
        rows = groups.get(method)
        if rows:
            yield method, [rows[seed] for seed in sorted(rows)]


def problem_metadata(task, groups, cache):
    group = next(rows for rows in groups.values() if rows)
    row = next(iter(group.values()))
    if "problem_size" in row:
        return row["problem_size"], row["problem_budget"]
    if task.path not in cache:
        try:
            cache[task.path] = instance_metadata(task.path)
        except FileNotFoundError:
            cache[task.path] = ("", "")
    return cache[task.path]


def summary_rows(task, groups, methods, profile, metadata):
    size, budget = metadata
    for method, rows in grouped_rows(groups, methods):
        valid = feasible(rows)
        score = [int(row["score"]) for row in valid]
        builds = [int(row["builds"]) for row in rows if "builds" in row]
        routes = [int(row["unique_routes"]) for row in rows if "unique_routes" in row]
        mean_builds = statistics.mean(builds) if builds else ""
        yield {
            "problem_name": task.name,
            "problem_size": size,
            "problem_budget": budget,
            "method_name": method,
            "best_score": max(score) if score else "",
            "worst_score": min(score) if score else "",
            "mean_score": statistics.mean(score) if score else "",
            "median_score": statistics.median(score) if score else "",
            "score_variance": statistics.pvariance(score) if score else "",
            "standard_deviation": statistics.pstdev(score) if score else "",
            "worst_tour": min(valid, key=lambda row: int(row["score"]))["tour"] if valid else "",
            "best_tour": max(valid, key=lambda row: int(row["score"]))["tour"] if valid else "",
            "mean_time": statistics.mean(float(row["elapsed_ms"]) for row in rows),
            "mean_iters": mean_builds,
            "num_shots": len(rows),
            **task.budget_fields,
            "num_feasible": len(valid),
            "mean_evaluations": statistics.mean(int(row["evaluations"]) for row in rows),
            "mean_builds": mean_builds,
            "total_unique_routes": sum(routes) if routes else "",
            "task": task.number,
            "profile": profile,
            "instance_path": task.path,
        }


def raw_rows(task, groups, methods, profile, metadata):
    size, budget = metadata
    for _, rows in grouped_rows(groups, methods):
        for row in rows:
            yield {
                **row, **task.budget_fields, "task": task.number,
                "profile": profile, "instance_path": task.path,
                "problem_size": size, "problem_budget": budget,
            }


@contextmanager
def csv_writer(path, fields):
    with NamedTemporaryFile(
        mode="w", dir=path.parent, prefix=f".{path.name}.", encoding="utf-8", newline="", delete=False
    ) as destination:
        temporary = Path(destination.name)
        try:
            writer = csv.DictWriter(destination, fieldnames=fields)
            writer.writeheader()
            yield writer
            destination.close()
            temporary.replace(path)
        finally:
            with suppress(FileNotFoundError):
                temporary.unlink()


def read_in_progress(run_dir, task, expected):
    marker = run_dir / f"{task.file_stem}.progress"
    try:
        completed = int(marker.read_text(encoding="ascii"))
    except FileNotFoundError:
        return 0
    except ValueError as error:
        raise ValueError(f"Contagem de progresso inválida em {marker}.") from error
    if not 0 <= completed <= expected:
        raise ValueError(f"Contagem de progresso fora do intervalo 0 a {expected} em {marker}.")
    return completed


def scan(run_dir, manifest, summary, raw, fast):
    tasks, profile, repeats, first_seed, methods = manifest
    progress_by_budget = defaultdict(BudgetProgress)
    remaining_shards = Counter(task.number for task in tasks if task.archive_routes)
    instance_cache = {}
    with ExitStack() as stack:
        summary_writer = stack.enter_context(csv_writer(summary, SUMMARY_FIELDS)) if summary else None
        raw_writer = stack.enter_context(csv_writer(raw, RAW_FIELDS)) if raw else None
        for task in tasks:
            progress = progress_by_budget[task.budget_kind, task.budget]
            progress.task_count += 1
            progress.save_routes = task.archive_routes
            if not (run_dir / f"{task.file_stem}.csv").is_file():
                if task.archive_routes:
                    if (run_dir / f"{task.file_stem}.failed").is_file():
                        progress.failed += 1
                    else:
                        progress.in_progress += read_in_progress(run_dir, task, len(methods) * repeats)
                continue
            progress.bytes_written += task.route_archive_size(run_dir)
            if task.archive_routes:
                remaining_shards[task.number] -= 1
            if fast:
                progress.complete += 1
                progress.received += len(methods) * repeats
                continue

            groups = read_samples(run_dir, task, methods, first_seed, repeats)
            if task.archive_routes and not all(len(groups.get(method, ())) == repeats for method in methods):
                raise ValueError(f"Resultados parciais publicados em {task.file_stem}.csv.")
            update_progress(progress, groups, methods, repeats)
            if groups and (summary_writer or raw_writer):
                metadata = problem_metadata(task, groups, instance_cache)
                if summary_writer:
                    summary_writer.writerows(summary_rows(task, groups, methods, profile, metadata))
                if raw_writer:
                    raw_writer.writerows(raw_rows(task, groups, methods, profile, metadata))
    if remaining_shards:
        complete_instances = sum(count == 0 for count in remaining_shards.values())
        total_bytes = sum(progress.bytes_written for progress in progress_by_budget.values())
        print(
            f"{complete_instances}/{len(remaining_shards)} instâncias com todos os orçamentos concluídos"
            f" | {format_bytes(total_bytes)} de rotas publicadas"
        )
    print_status(progress_by_budget, methods, repeats, fast)
    return all(p.complete == p.task_count for p in progress_by_budget.values())


def main():
    parser = argparse.ArgumentParser(description="Acompanha o experimento GRASP no NPAD.")
    parser.add_argument("run_dir", type=Path)
    parser.add_argument("--csv", type=Path, help="Grava o resumo por método, instância e orçamento.")
    parser.add_argument("--raw", type=Path, help="Grava os resultados individuais por semente.")
    parser.add_argument("--progress", action="store_true", help="Mostra o progresso e tamanho dos arquivos publicados.")
    parser.add_argument("--watch", type=float, metavar="SEGUNDOS", help="Atualiza periodicamente até o fim do lote.")
    args = parser.parse_args()

    if args.csv and args.raw and args.csv.resolve() == args.raw.resolve():
        parser.error("Indique destinos diferentes para --csv e --raw.")
    if args.progress and (args.csv or args.raw):
        parser.error("Use --progress para acompanhamento rápido ou --csv/--raw para exportar.")
    if args.watch is not None and (not math.isfinite(args.watch) or args.watch <= 0):
        parser.error("O intervalo de --watch deve ser positivo.")

    try:
        manifest = read_manifest(args.run_dir)
        fast = args.progress or (args.watch is not None and not (args.csv or args.raw))
        while True:
            if args.watch is not None:
                print(datetime.now().astimezone().isoformat(timespec="seconds"), flush=True)
            complete = scan(args.run_dir, manifest, args.csv, args.raw, fast)
            if complete or args.watch is None:
                break
            print(flush=True)
            time.sleep(args.watch)
    except KeyboardInterrupt:
        return
    except (OSError, ValueError, KeyError, csv.Error) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
