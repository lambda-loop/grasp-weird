import argparse
import csv
import statistics
from collections import defaultdict
from decimal import Decimal
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt


def instance_type(name):
    if name.endswith(".txt"):
        return "Clássicas"
    path = Path(__file__).resolve().parent / "OPLib" / name
    if path.is_file():
        with path.open(encoding="utf-8") as source:
            for line in source:
                key, _, value = line.partition(":")
                if key.strip() == "EDGE_WEIGHT_TYPE":
                    return value.strip()
    return "OPLib"


def read_comparisons(path):
    scores = defaultdict(dict)
    methods = {}
    unit = None
    with path.open(encoding="utf-8", newline="") as source:
        for row in csv.DictReader(source):
            method = row["method_name"]
            methods.setdefault(method, None)
            if not row["mean_score"] or row.get("num_feasible", row["num_shots"]) != row["num_shots"]:
                continue
            build_limit = row.get("build_limit")
            row_unit = "construções" if build_limit else "avaliações"
            if unit is not None and unit != row_unit:
                raise ValueError("Gere gráficos separados para orçamentos de construções e de avaliações.")
            unit = row_unit
            entry = scores[row["problem_name"], int(build_limit or row["credits"])]
            if method in entry:
                raise ValueError(f"Resultado duplicado para {row['problem_name']} e {method}.")
            entry[method] = Decimal(row["mean_score"])

    reference = defaultdict(Decimal)
    for (name, _), values in scores.items():
        if len(values) == len(methods):
            reference[name] = max(reference[name], *values.values())
    groups = defaultdict(list)
    types = {name: instance_type(name) for name in reference}
    for (name, budget), values in scores.items():
        if len(values) == len(methods):
            groups[types[name], budget].append((values, reference[name]))
    if not groups:
        raise ValueError("Nenhuma instância com resultados viáveis para todos os métodos.")
    return methods, groups, unit


def plot_group(methods, groups, group, unit, output, top):
    budgets = sorted(budget for kind, budget in groups if kind == group)
    coordinates = list(range(len(budgets)))
    labels = [f"{budget:,}".replace(",", ".") for budget in budgets]

    relative = {
        method: [
            statistics.median([
                float(100 * values[method] / reference) if reference else 0
                for values, reference in groups[group, budget]
            ])
            for budget in budgets
        ]
        for method in methods
    }
    shown = list(methods)
    subset_label = ""
    if 0 < top < len(shown):
        shown = sorted(methods, key=lambda method: (-statistics.mean(relative[method]), method))[:top]
        subset_label = f" · {len(shown)}/{len(methods)} métodos por qualidade relativa"
    quality_label = "Mediana em % da melhor média por instância"
    figure, ax = plt.subplots(figsize=(11, max(5.2, 1.3 + len(shown) * 0.24)), layout="constrained")
    if len(budgets) == 1:
        ranking = sorted(shown, key=lambda method: relative[method][0], reverse=True)
        ax.scatter([relative[method][0] for method in ranking], ranking, color="#087c76")
        ax.invert_yaxis()
        ax.set(xlabel=quality_label, title=f"Qualidade · {group} · {labels[0]} {unit}{subset_label}")
        ax.grid(axis="x", alpha=0.25)
    else:
        palette = plt.get_cmap("tab20").colors
        for index, method in enumerate(shown):
            style = index // len(palette)
            ax.plot(coordinates, relative[method], marker=("o", "s", "^")[style % 3],
                    color=palette[index % len(palette)], label=method,
                    linestyle=("-", "--", ":", "-.")[style % 4])
        ax.set_xticks(coordinates, labels)
        ax.set(xlabel=f"{unit.capitalize()} por repetição", ylabel=quality_label,
               title=f"Qualidade das soluções · {group}{subset_label}")
        ax.grid(axis="y", alpha=0.25)
        ax.legend(loc="center left", bbox_to_anchor=(1, 0.5), fontsize=8)
    tag = "classicas" if group == "Clássicas" else group.lower()
    figure.savefig(output / f"qualidade-{tag}.png", dpi=180)
    plt.close(figure)

    figure, axes = plt.subplots(1, len(budgets), figsize=(4.2 * len(budgets) + 3, 2 + len(shown) * 0.33),
                                sharey=True, layout="constrained", squeeze=False)
    for ax, budget, label in zip(axes[0], budgets, labels):
        solo = dict.fromkeys(methods, 0)
        tied = dict.fromkeys(methods, 0)
        group_rows = groups[group, budget]
        for values, _ in group_rows:
            best = max(values.values())
            winners = [method for method, value in values.items() if value == best]
            counts = solo if len(winners) == 1 else tied
            for winner in winners:
                counts[winner] += 1
        ax.barh(shown, [solo[method] for method in shown], color="#087c76", label="Vitórias")
        ax.barh(shown, [tied[method] for method in shown], left=[solo[method] for method in shown],
                color="#a1bfcb", label="Empates")
        ax.set(title=f"{label} {unit} · {len(group_rows)} instâncias",
               xlabel="Instâncias em que o método liderou")
    axes[0, 0].invert_yaxis()
    axes[0, -1].legend(loc="lower right")
    figure.suptitle(f"Vitórias e empates contra todos os métodos · {group}{subset_label}")
    figure.savefig(output / f"vitorias-{tag}.png", dpi=180)
    plt.close(figure)


def main():
    parser = argparse.ArgumentParser(description="Gera gráficos para o resumo de GRASP no NPAD.")
    parser.add_argument("csv", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument(
        "--top", type=int, default=15,
        help="Máximo de métodos exibidos por grupo, ordenados pela qualidade relativa. Use 0 para exibir todos.",
    )
    args = parser.parse_args()
    if args.top < 0:
        parser.error("--top deve ser não negativo.")
    output = args.output or args.csv.parent / "graficos"
    try:
        methods, groups, unit = read_comparisons(args.csv)
        output.mkdir(parents=True, exist_ok=True)
        for kind in sorted({kind for kind, _ in groups}):
            plot_group(methods, groups, kind, unit, output, args.top)
    except (OSError, ValueError, KeyError, ArithmeticError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
