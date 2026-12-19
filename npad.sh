#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

usage() {
    cat <<'EOF'
Uso: ./npad.sh [--prepare] grasp|grasp-oplib|grasp-marginal
     ./npad.sh --local <run_dir>
     ./npad.sh --submit <run_dir>

OP_JOBS=23  OP_WORKERS=23  OP_REPEATS=30  OP_SEED=1
OP_JOBS define os CPUs de cálculo por instância. OP_WORKERS limita cada execução de Järv.
OP_BUILDS aceita uma lista separada por vírgulas. Padrão 5,10,25,50,100,250,500.
OP_CREDITS seleciona um limite de avaliações em vez de construções.
OP_INSTANCE filtra por nome ou caminho da instância no acervo.
OP_METHODS aceita IDs separados por vírgula. OP_METHOD aceita um ID.
NPAD_PARTITION=amd-3tb  NPAD_TIME=24:00:00
NPAD_RESULTS_DIR seleciona onde criar o diretório do lote (padrão results-npad).
EOF
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

uint() {
    local value=$1 lower=$2 upper=$3 field=$4
    if [[ ! $value =~ ^(0|[1-9][0-9]*)$ || ( $lower == 1 && $value == 0 ) ]] ||
        (( ${#value} > ${#upper} )) ||
        { (( ${#value} == ${#upper} )) && [[ $value > $upper ]]; }; then
        fail "$field deve ser um inteiro entre $lower e $upper."
    fi
}

require_binary() {
    [[ -x $binary ]] || fail 'Compile primeiro com cargo build --release --locked.'
}

validate_builds() {
    local budget
    local -a selected_builds
    local -A seen_builds=()
    [[ $1 =~ ^[1-9][0-9]*(,[1-9][0-9]*)*$ ]] ||
        fail 'OP_BUILDS deve conter números positivos separados por vírgulas.'
    IFS=, read -r -a selected_builds <<< "$1"
    for budget in "${selected_builds[@]}"; do
        uint "$budget" 1 18446744073709551615 OP_BUILDS
        [[ -z ${seen_builds[$budget]+seen} ]] || fail "Orçamento repetido em OP_BUILDS: $budget."
        seen_builds[$budget]=1
    done
}

validate_run_options() {
    local padded_seed padded_repeats sum_low sum_high
    uint "$workers" 1 128 OP_WORKERS
    if [[ $schema_version == 3 ]]; then
        uint "$jobs" 1 128 OP_JOBS
        (( workers <= jobs )) || fail 'OP_WORKERS deve ser menor ou igual a OP_JOBS.'
    fi
    uint "$repeats" 1 18446744073709551615 OP_REPEATS
    uint "$seed" 0 18446744073709551615 OP_SEED
    [[ $methods =~ ^[a-zA-Z0-9_-]+(,[a-zA-Z0-9_-]+)*$ ]] ||
        fail 'Use IDs de métodos separados por vírgula.'
    # Soma por grupos de dígitos para não ultrapassar o inteiro com sinal do Bash.
    printf -v padded_seed '%020s' "$seed"
    printf -v padded_repeats '%020s' "$repeats"
    padded_seed=${padded_seed// /0}
    padded_repeats=${padded_repeats// /0}
    sum_low=$((10#${padded_seed:11} + 10#${padded_repeats:11} - 1))
    sum_high=$((10#${padded_seed:0:11} + 10#${padded_repeats:0:11}))
    if (( sum_low < 0 )); then
        sum_low=$((sum_low + 1000000000))
        sum_high=$((sum_high - 1))
    fi
    sum_high=$((sum_high + sum_low / 1000000000))
    sum_low=$((sum_low % 1000000000))
    if (( sum_high > 18446744073 || (sum_high == 18446744073 && sum_low > 709551615) )); then
        fail 'A sequência de sementes excede o limite de u64.'
    fi
}

normalize_methods() {
    local id normalized='' catalog
    local -a requested
    local -A seen=()
    IFS=, read -r -a requested <<< "$methods"
    if [[ -x $binary ]]; then
        catalog=$("$binary" methods | cut -f1) || fail 'Falha ao consultar o catálogo de métodos.'
    fi
    for id in "${requested[@]}"; do
        if [[ -v catalog && $'\n'"$catalog"$'\n' != *$'\n'"$id"$'\n'* ]]; then
            fail "Método desconhecido: $id. Consulte grasp-weird methods."
        fi
        if [[ -z ${seen[$id]+seen} ]]; then
            seen[$id]=1
            normalized+="${normalized:+,}$id"
        fi
    done
    methods=$normalized
}

prepare_run() {
    local budgets=${OP_BUILDS:-} filter=${OP_INSTANCE:-} matches instance results_dir
    local -a classical=() oplib=() selected=() catalog_args=()
    schema_version=3
    budget_kind=builds
    if [[ -n ${OP_CREDITS:-} ]]; then
        [[ -z $budgets ]] || fail 'Use apenas um orçamento por lote, OP_BUILDS ou OP_CREDITS.'
        schema_version=2
        budget_kind=evaluations
        budgets=$OP_CREDITS
        uint "$budgets" 1 18446744073709551615 OP_CREDITS
        workers=${OP_WORKERS:-23}
    else
        budgets=${budgets:-5,10,25,50,100,250,500}
        validate_builds "$budgets"
        jobs=${OP_JOBS:-23}
        uint "$jobs" 1 128 OP_JOBS
        workers=${OP_WORKERS:-$((jobs < 23 ? jobs : 23))}
    fi
    repeats=${OP_REPEATS:-30}
    seed=${OP_SEED:-1}
    methods=${OP_METHODS:-${OP_METHOD:-}}
    if [[ -z $methods ]]; then
        require_binary
        if [[ $profile == grasp-marginal ]]; then
            catalog_args+=(--marginal)
        fi
        methods=$("$binary" experiment-methods "${catalog_args[@]}" | paste -sd, -) ||
            fail 'Falha ao consultar os métodos para a execução.'
    fi
    validate_run_options
    normalize_methods

    shopt -s nullglob
    if [[ $profile != grasp-oplib ]]; then
        classical=(data/*.txt)
    fi
    oplib=(OPLib/*.oplib)
    if [[ $profile == grasp-marginal && ${#oplib[@]} != 0 ]]; then
        matches=$(awk -F: '
            /^[[:space:]]*EDGE_WEIGHT_TYPE[[:space:]]*:/ {
                gsub(/[[:space:]]/, "", $2)
                if ($2 == "EUC_2D") print FILENAME
                nextfile
            }
        ' "${oplib[@]}") || fail 'Falha ao selecionar instâncias EUC_2D.'
        oplib=()
        if [[ -n $matches ]]; then
            mapfile -t oplib <<< "$matches"
        fi
    fi
    shopt -u nullglob
    filter=${filter#"$repo_root"/}
    filter=${filter#./}
    for instance in "${classical[@]}" "${oplib[@]}"; do
        if [[ -z $filter || $filter == "$instance" || $filter == "${instance##*/}" ||
            $instance -ef $filter ]]; then
            selected+=("$instance")
        fi
    done
    (( ${#selected[@]} > 0 )) || fail 'Nenhuma instância encontrada para o perfil e o filtro.'

    results_dir=${NPAD_RESULTS_DIR:-$repo_root/results-npad}
    mkdir -p -- "$results_dir"
    results_dir=$(cd -- "$results_dir" && pwd -P)
    run_dir=$(mktemp -d "$results_dir/$profile.XXXXXXXX")
    printf '%s\n' "${selected[@]}" > "$run_dir/instances.txt"
    printf 'job_id\tfirst_task\tlast_task\n' > "$run_dir/jobs.tsv"
    {
        printf 'key\tvalue\nschema_version\t%s\nprofile\t%s\nbudget_kind\t%s\nworkers\t%s\nrepeats\t%s\nseed\t%s\nmethods\t%s\n' \
            "$schema_version" "$profile" "$budget_kind" "$workers" "$repeats" "$seed" "$methods"
        if [[ $schema_version == 3 ]]; then
            printf 'jobs\t%s\n' "$jobs"
        fi
    } > "$run_dir/metadata.tsv"

    task_count=0
    {
        printf 'task\tinstance\t%s\n' "$budget_kind"
        for instance in "${selected[@]}"; do
            task_count=$((task_count + 1))
            printf '%s\t%s\t%s\n' "$task_count" "$instance" "$budgets"
        done
    } > "$run_dir/tasks.tsv"
}

load_run_options() {
    local header key value extra
    schema_version='' profile='' workers='' jobs='' repeats='' seed='' methods='' budget_kind=''
    [[ -r $run_dir/metadata.tsv && -r $run_dir/tasks.tsv ]] ||
        fail "Manifestos ausentes em $run_dir."
    {
        IFS= read -r header
        [[ $header == $'key\tvalue' ]] || fail "Cabeçalho inválido em $run_dir/metadata.tsv."
        while IFS=$'\t' read -r key value extra; do
            [[ -z $extra ]] || fail "Linha inválida em $run_dir/metadata.tsv."
            case "$key" in
                schema_version) schema_version=$value ;;
                profile) profile=$value ;;
                budget_kind) budget_kind=$value ;;
                workers) workers=$value ;;
                jobs) jobs=$value ;;
                repeats) repeats=$value ;;
                seed) seed=$value ;;
                methods) methods=$value ;;
            esac
        done
    } < "$run_dir/metadata.tsv"
    case "$schema_version:$budget_kind" in
        1:) budget_kind=evaluations ;;
        2:builds|2:evaluations|3:builds) ;;
        *) fail "Versão de manifesto ou orçamento incompatível em $run_dir." ;;
    esac
    case "$profile" in
        grasp|grasp-oplib|grasp-marginal) ;;
        *) fail "Perfil desconhecido em $run_dir/metadata.tsv." ;;
    esac
    validate_run_options
    IFS= read -r header < "$run_dir/tasks.tsv"
    [[ $header == $'task\tinstance\t'"$budget_kind" ]] ||
        fail "Cabeçalho inválido em $run_dir/tasks.tsv."
}

run_budget() (
    local task=$1 instance=$2 budget=$3 stem output archive temporary='' error progress='' trial_pid='' exit_code
    local abandoned
    local -a batch_args=()
    stem="$run_dir/task-$task"
    if [[ $schema_version == 3 ]]; then
        stem+="-builds-$budget"
    fi
    output="$stem.csv"
    archive="$stem.routes.csv.gz"
    error="$stem.err"
    if [[ -s $output ]] && { [[ $schema_version != 3 ]] || [[ -s $archive ]]; }; then
        return 0
    fi
    cleanup_budget() {
        local status=$?
        if [[ $schema_version == 3 ]] && (( status != 0 )); then
            printf '%s\n' "$status" > "$stem.failed" || :
        fi
        if [[ -n $temporary ]]; then
            rm -f -- "$temporary/results.csv" "$temporary/routes.csv.gz"
            rmdir -- "$temporary"
        fi
    }
    stop_budget() {
        if [[ -n $trial_pid ]]; then
            kill -TERM "$trial_pid" 2>/dev/null || :
            wait "$trial_pid" 2>/dev/null || :
        fi
        exit "$1"
    }
    trap cleanup_budget EXIT
    trap 'stop_budget 130' INT
    trap 'stop_budget 143' TERM
    if [[ $schema_version == 3 ]]; then
        progress="$stem.progress"
        rm -f -- "$progress" "$progress.tmp" "$stem.failed" || return 1
    fi
    # Retomada sob o bloqueio da instância, inclusive após um cancelamento forçado.
    for abandoned in "$run_dir/.task-$task-$budget."*; do
        if [[ -d $abandoned && ! -L $abandoned ]]; then
            rm -f -- "$abandoned/results.csv" "$abandoned/routes.csv.gz" || return 1
            rmdir -- "$abandoned" || return 1
        fi
    done
    temporary=$(mktemp -d "$run_dir/.task-$task-$budget.XXXXXXXX") || return 1
    if [[ $schema_version == 3 ]]; then
        batch_args+=(--jobs "$jobs" --routes-output "$temporary/routes.csv.gz" --progress-output "$progress")
    fi
    "$binary" compare "$instance" --seed "$seed" --repeats "$repeats" \
        "--$budget_kind" "$budget" --workers "$workers" --tours --methods "$methods" "${batch_args[@]}" \
        > "$temporary/results.csv" 2> "$error" &
    trial_pid=$!
    if wait "$trial_pid"; then
        trial_pid=''
    else
        exit_code=$?
        trial_pid=''
        printf 'Falha na tarefa %s (%s). Consulte %s.\n' "$task" "$instance" "$error" >&2
        return "$exit_code"
    fi
    if [[ ! -s $temporary/results.csv ]]; then
        printf 'A tarefa %s (%s) produziu um CSV vazio.\n' "$task" "$instance" >&2
        return 1
    fi
    if [[ $schema_version == 3 ]]; then
        if [[ ! -s $temporary/routes.csv.gz ]]; then
            printf 'A tarefa %s (%s) não produziu o arquivo de rotas.\n' "$task" "$instance" >&2
            return 1
        fi
        mv -- "$temporary/routes.csv.gz" "$archive" || return 1
    fi
    mv -- "$temporary/results.csv" "$output" || return 1
    if [[ $schema_version == 3 ]]; then
        rm -f -- "$progress" "$stem.failed" || :
    fi
    if [[ ! -s $error ]]; then
        rm -f -- "$error"
    fi
)

run_task() (
    local task=$1 instance=$2 budgets=$3 budget task_lock status=0
    local -a limits
    if [[ $schema_version == 3 ]]; then
        validate_builds "$budgets"
    else
        uint "$budgets" 1 18446744073709551615 "$budget_kind"
    fi
    IFS=, read -r -a limits <<< "$budgets"
    exec {task_lock}> "$run_dir/.task-$task.lock"
    flock -x "$task_lock" || fail "Falha ao bloquear a tarefa $task em $run_dir."
    for budget in "${limits[@]}"; do
        if ! run_budget "$task" "$instance" "$budget"; then
            status=1
        fi
    done
    return "$status"
)

run_local() {
    local task instance budget extra expected=1 status=0
    require_binary
    load_run_options
    {
        read -r
        while IFS=$'\t' read -r task instance budget extra; do
            [[ $task == "$expected" && -n $instance && -z $extra ]] ||
                fail "Linha inválida para a tarefa $expected em $run_dir/tasks.tsv."
            if ! run_task "$task" "$instance" "$budget"; then
                status=1
            fi
            expected=$((expected + 1))
        done
    } < "$run_dir/tasks.tsv"
    return "$status"
}

run_slurm_task() {
    local first=$1 array_index=${SLURM_ARRAY_TASK_ID:?Ausente SLURM_ARRAY_TASK_ID} line
    local task instance budget extra expected
    require_binary
    load_run_options
    uint "$first" 1 4294967295 first_task
    uint "$array_index" 0 4294967295 SLURM_ARRAY_TASK_ID
    expected=$((first + array_index))
    line=$(sed -n "$((expected + 1))p" "$run_dir/tasks.tsv")
    IFS=$'\t' read -r task instance budget extra <<< "$line"
    [[ $task == "$expected" && -n $instance && -z $extra ]] ||
        fail "Linha inválida para a tarefa $expected em $run_dir/tasks.tsv."
    run_task "$task" "$instance" "$budget"
}

submit_jobs() {
    local batch_size=20 first last submission job_id previous_first previous_last extra header jobs_lock
    local log="$run_dir/sbatch.err"
    local cpus=$((workers + 1))
    local -a node_args=(--nodes=1 --ntasks=1)
    if [[ $schema_version == 3 ]]; then
        cpus=$((jobs + 1))
        node_args+=(--exclusive)
    fi
    command -v sbatch >/dev/null || fail 'sbatch indisponível. Use --prepare ou --local sem SLURM.'
    [[ -r $run_dir/jobs.tsv ]] || fail "Manifesto de submissões ausente em $run_dir."
    # O flock exclusivo em NFS precisa de um descritor aberto para escrita.
    exec {jobs_lock}>> "$run_dir/.submit.lock"
    flock -x "$jobs_lock" || fail "Falha ao bloquear o manifesto de submissões em $run_dir."
    first=1
    {
        IFS= read -r header
        [[ $header == $'job_id\tfirst_task\tlast_task' ]] || fail "Cabeçalho inválido em $run_dir/jobs.tsv."
        while IFS=$'\t' read -r job_id previous_first previous_last extra; do
            [[ $job_id =~ ^[0-9]+$ && $previous_first == "$first" && -z $extra ]] ||
                fail "Linha inválida em $run_dir/jobs.tsv."
            uint "$previous_last" 1 "$task_count" last_task
            (( previous_last >= first )) || fail "Faixa inválida em $run_dir/jobs.tsv."
            first=$((previous_last + 1))
        done
    } < "$run_dir/jobs.tsv"

    while (( first <= task_count )); do
        last=$((first + batch_size - 1))
        if (( last > task_count )); then
            last=$task_count
        fi
        if submission=$(sbatch --parsable --partition="${NPAD_PARTITION:-amd-3tb}" \
            "${node_args[@]}" --cpus-per-task="$cpus" \
            --time="${NPAD_TIME:-24:00:00}" --job-name="$profile" --chdir="$repo_root" \
            --array="0-$((last - first))" --output="$run_dir/slurm-%A_%a.out" \
            --error="$run_dir/slurm-%A_%a.err" "$repo_root/npad.sh" --run "$repo_root" \
            "$run_dir" "$first" 2> "$log"); then
            if [[ -s $log ]]; then
                cat -- "$log" >&2
            fi
            job_id=${submission%%;*}
            [[ $job_id =~ ^[0-9]+$ ]] || fail "Resposta inesperada do sbatch: $submission"
            printf '%s\t%s\t%s\n' "$job_id" "$first" "$last" >> "$run_dir/jobs.tsv"
            first=$((last + 1))
        elif [[ $(< "$log") == *QOSMaxSubmitJobPerUserLimit* ]]; then
            if (( last > first )); then
                batch_size=$(((last - first + 1) / 2))
                printf 'Limite de submissão atingido. Tentando lote de %s.\n' "$batch_size" >&2
            else
                printf 'Limite de submissão atingido. Aguardando 15 s por vagas.\n' >&2
                sleep 15
                batch_size=20
            fi
        else
            cat -- "$log" >&2
            fail "Falha ao submeter as tarefas $first a $last. Manifestos em $run_dir."
        fi
    done
}

case ${1:-} in
    --run)
        (( $# == 4 )) || fail 'Argumentos inválidos para a tarefa SLURM.'
        repo_root=$2
        run_dir=$3
        binary="$repo_root/target/release/grasp-weird"
        cd -- "$repo_root"
        run_slurm_task "$4"
        exit
        ;;
    -h|--help)
        usage
        exit
        ;;
esac

repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
binary="$repo_root/target/release/grasp-weird"
if [[ ${1:-} == --local || ${1:-} == --submit ]]; then
    (( $# == 2 )) || fail "Use $1 <run_dir>."
    run_dir=$(cd -- "$2" && pwd -P) || fail "Diretório inacessível: $2"
    cd -- "$repo_root"
    if [[ $1 == --local ]]; then
        run_local
    else
        printf '%s\n' "$run_dir"
        require_binary
        load_run_options
        task_count=$(awk 'END {print NR - 1}' "$run_dir/tasks.tsv")
        uint "$task_count" 1 4294967295 task_count
        submit_jobs
    fi
    exit
fi

case "$#:${1:-}:${2:-}" in
    1:*:) profile=$1; prepare_only=0 ;;
    2:--prepare:*) profile=$2; prepare_only=1 ;;
    2:*:--prepare) profile=$1; prepare_only=1 ;;
    *) usage >&2; exit 2 ;;
esac
case "$profile" in
    grasp|grasp-oplib|grasp-marginal) ;;
    *) usage >&2; exit 2 ;;
esac

cd -- "$repo_root"
prepare_run
printf '%s\n' "$run_dir"
if (( !prepare_only )); then
    require_binary
    submit_jobs
fi
