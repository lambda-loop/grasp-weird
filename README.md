# GRASP Weird

Este repositório é um **protótipo exploratório** da ideia de aplicar o sorteio 50/25/25 em diferentes pontos de decisão de variantes de GRASP para o *Orienteering Problem*. O histórico público do projeto serve como registro datado da proposta e de sua autoria, caso surjam dúvidas sobre a origem da ideia. Os experimentos são preliminares e servem para decidir rapidamente se vale a pena investir em uma implementação e em uma avaliação mais completas.

Base em Rust para carregar instâncias do Orienteering Problem, avaliar rotas e comparar variantes de GRASP. O projeto traz as 89 instâncias clássicas em `data/` e as 344 instâncias da OPLib em `OPLib/`. As referências dos acervos estão em [data/README.org](data/README.org).

## Linha de comando

Na raiz do projeto, liste todas as instâncias ou filtre pelo formato. `inspect` aceita tanto o nome de uma instância do acervo quanto o caminho para um arquivo `.txt` ou `.oplib`.

```sh
cargo run --locked -- list
cargo run --locked -- list classical
cargo run --locked -- inspect berlin52-gen1-50.oplib
cargo run --locked -- inspect data/tsiligirides_problem_2_budget_35.txt
```

## Comparar os métodos

```sh
cargo run --release --locked -- methods
cargo run --release --locked -- solve campos2014-grasp-pr berlin52-gen1-50.oplib --seed 7 --builds 100
cargo run --release --locked -- compare tsiligirides_problem_2_budget_35.txt berlin52-gen1-50.oplib --seed 7 --repeats 5 --builds 500 > comparacao.csv
```

`compare` aceita nomes, caminhos e os acervos `classical` e `oplib`. Cada método recebe a mesma sequência de sementes e, por padrão, até 500 construções por repetição. O CSV registra `builds`, `evaluations`, pontuação, custo e tempo. Use `--methods ID,ID` para restringir a comparação. `--evaluations` define um teto por avaliações. Se você passar `--builds` e `--evaluations`, os dois limites se aplicam. `--iterations` controla os ciclos internos do método, por exemplo as gerações do MemGRASP.

Uma build conta quando começa a construção principal de uma rota. As avaliações da construção, da busca local, dos reparos e do *path relinking* entram no total de avaliações. A fase de melhoria da última build recebe o mesmo tratamento que nas builds anteriores. No Järv paralelo, o número de builds é o total entre todos os trabalhadores.

No MemGRASP, cada solução inicial e cada filho construído consome uma build. No AIDCH, cada reconstrução candidata consome uma build. No modo por builds, Souffriau e AIDCH usam esse orçamento no lugar da parada por estagnação. Se o método terminar antes do teto, o CSV registra o total observado. O Tabu isolado, por exemplo, parte de uma única construção.

Os construtores C1–C4, suas versões com busca local, o GRASP-SR e as adaptações de Bouatouche aceitam `--alpha`. Em `compare`, use `--methods` para selecionar os métodos que aceitam esse parâmetro. Nas versões paralelas de Järv, `--workers` seleciona de 1 a 128 trabalhadores. Use `--tours` para incluir os IDs originais das visitas e o limite de custo da instância no CSV.

```sh
cargo run --release --locked -- compare classical \
  --methods campos2014-grasp-c1,campos2014-grasp-c2,campos2014-grasp-c3,campos2014-grasp-c4 \
  --alpha 0.4 --seed 7 --repeats 5 --builds 100
```

## Rodadas locais e no NPAD

O array Slurm usa uma tarefa por instância. Dentro de cada nó, cada método roda 30 vezes em **5, 10, 25, 50, 100, 250 e 500 builds**. As execuções dos sete orçamentos são independentes e usam a mesma sequência de sementes. `OP_JOBS` define as CPUs disponíveis para as repetições em paralelo. `OP_WORKERS` controla o paralelismo interno de Järv dentro da mesma alocação.

```sh
cargo build --release --locked
run_dir=$(bash npad.sh --prepare grasp-marginal)
bash npad.sh --submit "$run_dir"
python3 npad_grasp_status.py "$run_dir" --watch 60
```

O perfil `grasp-marginal` inclui os métodos de referência do OP clássico e suas variantes marginais nas clássicas e nas instâncias EUC_2D da OPLib. `grasp` usa os métodos de referência em `data/` e `OPLib/`. `grasp-oplib` usa os mesmos métodos só na OPLib. `OP_METHODS` aceita uma lista explícita de IDs, `OP_BUILDS` aceita uma grade separada por vírgulas e `OP_REPEATS`, `OP_SEED` e `OP_INSTANCE` permitem rodar um piloto. `OP_CREDITS` seleciona o fluxo legado por avaliações. `NPAD_RESULTS_DIR` permite preparar a execução em um diretório compartilhado com espaço para os arquivos.

Por padrão, cada execução fica em `results-npad/<perfil>.XXXXXXXX/`. O manifesto `tasks.tsv` lista as instâncias e os orçamentos. `jobs.tsv` recebe os IDs dos arrays. Cada par instância e orçamento publica dois arquivos.

- `task-X-builds-K.csv` tem uma linha por método e semente, com a melhor rota, o tempo, as builds iniciadas, as avaliações e `unique_routes`.
- `task-X-builds-K.routes.csv.gz` tem uma linha por rota viável única de cada método, orçamento e semente. A unidade registrada é a rota final da build, após a busca local e as melhorias daquela build. O arquivo também inclui a melhor rota global, identificada em `is_best`. A ordem das visitas define a igualdade e os depósitos são implícitos.

O CSV leve é publicado quando o arquivo de rotas está completo. A retomada pula pares já publicados. Durante uma execução, `--watch` mostra o progresso, falhas registradas e espaço já publicado sem abrir os arquivos de rotas.

```sh
python3 npad_grasp_status.py "$run_dir" --csv "$run_dir/resumo.csv"
python3 grasp_plots.py "$run_dir/resumo.csv" --top 15
```

O relatório de pontuação inclui todos os métodos e traz `mean_builds`, `mean_evaluations` e a soma de `unique_routes` nas repetições. `--raw` é opcional e exporta as linhas leves de todas as sementes para outro CSV. Os gráficos usam Matplotlib e destacam os melhores métodos por padrão. `--top 0` inclui todos no gráfico.

Uma execução de `grasp-marginal` com 151 métodos e 369 instâncias prevê **11.700.990 repetições** e até **1,57 bilhão de builds**. Uma repetição arquiva até `K + 1` rotas, incluindo a melhor global. O volume compactado varia conforme o tamanho das rotas e a repetição de sequências. Use um piloto com `OP_INSTANCE`, `OP_METHODS` e `OP_REPEATS` para medir o espaço na partição.

## Variantes com critério marginal

Cada ponto selecionado sorteia um critério por lista de candidatos, seguindo o construtor do repositório original. Usa o critério do método em 50% das decisões, ganho²/custo incremental (`marginal_envy`) em 25% e ganho/custo incremental² (`marginal_wise`) nos outros 25%.

Para ranquear remoções, a comparação minimiza a perda de prêmio em relação ao custo poupado. Em decisões entre rotas inteiras, como a seleção de pais no MemGRASP ou de vizinhas na busca tabu, as alternativas usam prêmio e custo totais. O orçamento, as restrições de cada movimento e o objetivo da melhor rota devolvida continuam aplicados.

Com três pontos, o catálogo gera as três trocas individuais e os três pares. Em geral, gera os subconjuntos próprios não vazios, com uma variante quando existe um único ponto. O método base mantém seu ID e entra na comparação como referência.

```sh
# IDs novos e os pontos em que a estratégia está ativa
target/release/grasp-weird marginal-methods campos2014-grasp-c1

# Método original e suas seis variantes, com as mesmas sementes e o mesmo teto
target/release/grasp-weird compare tsiligirides_problem_2_budget_35.txt \
  --methods campos2014-grasp-c1 --marginal --seed 7 --repeats 30 --builds 500

# Prepara as tarefas do NPAD com as baselines e as variantes do OP clássico
bash npad.sh --prepare grasp-marginal
```

O sufixo do ID descreve os pontos ativos. Por exemplo, `campos2014-grasp-c1-marginal-construction_local-exchange` aplica o sorteio à construção e à seleção da troca local. `methods` lista os IDs executáveis e `solve` e `compare --methods` aceitam qualquer ID listado. O perfil `grasp-marginal` seleciona por padrão os métodos de referência do OP clássico e suas variantes. `OP_METHODS` pode selecionar uma lista explícita que inclua adaptações.

## Configurações dos artigos

| Perfil de `paper` | Configurações |
| --- | --- |
| `campos-table1` | C1–C4 com α de 0,2, 0,4, 0,6 e 0,8. O CSV traz a média da pontuação e a diversidade média entre pares de 100 construções por configuração. |
| `campos-table2` | C1 com α de 0,2, 0,4 e 0,6, C2 com 0,2 e C3 com 0,2. Retorna a melhor de 100 construções seguidas de busca local. |
| `campos-table3` | GRASP e GRASP-PR com 500 construções. No GRASP-PR, o pós-processamento percorre os pares de soluções distintas. |
| `keshtkaran-alpha` | GRASP-SR com α de 0, 0,2, 0,4, 0,6, 0,8 e 1. Usa as 100 repetições por configuração do Apêndice 1 e, por padrão, 5.000 reinícios por repetição, o número de construções citado para a comparação principal. |
| `jarv` | GRILS-I paralelo, GRILS-T e GRASP-PR paralelo. Usa 23 trabalhadores por padrão, como nas rodadas principais da tese. |

```sh
target/release/grasp-weird paper campos-table1 berlin52-gen1-50.oplib
target/release/grasp-weird paper keshtkaran-alpha berlin52-gen1-50.oplib --repeats 5 --builds 500
target/release/grasp-weird paper jarv classical --workers 4 --builds 500
```

`paper` usa as instâncias indicadas no comando. Para comparar desvios em relação aos ótimos publicados, é preciso usar os mesmos arquivos e valores de referência de cada estudo. Campos calibrou os construtores em 33 instâncias da Classe I de Fischetti. A grade de α de Keshtkaran usou as 48 instâncias da Classe II com até 100 vértices. Por exemplo, o artigo usa `Tmax = 21045` para `lin318` e a OPLib local registra `21015`. [Campos, §§2–5](https://jesussanchezoro.github.io/publications/campos2014a.pdf#page=4) · [Keshtkaran, Apêndices 1 e 2](https://link.springer.com/article/10.1007/s10732-016-9316-7#Sec8)

### Métodos e referências

| IDs | Nome do método e critério de construção | Referência |
| --- | --- | --- |
| `souffriau2010-grasp-top1`, `souffriau2010-grasp-pr-fast-top1`, `souffriau2010-grasp-pr-slow-top1` | GRASP e *Path Relinking* Fast e Slow no TOP de uma rota. A construção usa razão prêmio/custo marginal. No protocolo original, Fast e Slow usam limites de 10 e 300 iterações sem melhora, respectivamente. | [Souffriau et al.](https://doi.org/10.1016/j.cor.2009.05.002) · [Pseudocódigo e parâmetros](https://lirias.kuleuven.be/retrieve/14ab8307-b30b-4f5e-a49f-b96d9c6cefe8#page=85) |
| `campos2014-grasp-c1`, `campos2014-grasp-c2` | C1 sorteia entre os nós cujo prêmio supera o limiar da lista restrita. C2 sorteia a amostra primeiro e escolhe o nó de maior prêmio. Ambos usam a posição de inserção mais barata. | [Campos et al., §§2–3](https://jesussanchezoro.github.io/publications/campos2014a.pdf#page=3) |
| `campos2014-grasp-c3`, `campos2014-grasp-c4` | C3 e C4 repetem as duas formas de seleção usando prêmio dividido pelo menor aumento de custo. | [Campos et al., §2](https://jesussanchezoro.github.io/publications/campos2014a.pdf#page=3) |
| `campos2014-c1` a `campos2014-c4` | As quatro construções da Tabela 1, sem busca local. | [Campos et al., §2](https://jesussanchezoro.github.io/publications/campos2014a.pdf#page=4) |
| `campos2014-grasp`, `campos2014-grasp-pr` | GRASP com C1 e C2 alternados. GRASP-PR acrescenta *path relinking* nos dois sentidos entre pares de soluções. | [Campos et al., §§3–4](https://jesussanchezoro.github.io/publications/campos2014a.pdf#page=6) |
| `marinakis2015-memgrasp` | MemGRASP. Semeia uma população com soluções gulosas, aleatórias e GRASP. A lista restrita do GRASP usa prêmio puro. Aplica cruzamento de um ponto sobre o conjunto visitado e busca local nas rotas. | [Marinakis et al.](https://doi.org/10.1007/978-3-319-18167-7_10) |
| `jarv2015-grils-i`, `jarv2015-grasp-pr` | GRILS-I escolhe α por GRASP reativo. GRASP-PR usa um conjunto elite e faz aproximação das duas rotas simultaneamente. Ambos usam prêmio dividido pelo custo marginal de inserção. | [Järv, §§2.1–2.2 e 3.1](https://digikogu.taltech.ee/en/Download/e884acce-52bd-4b7a-82ee-cdfd9efdbcd0#page=15) |
| `jarv2015-grils-i-parallel`, `jarv2015-grils-t`, `jarv2015-grasp-pr-parallel` | GRILS-I executa trabalhadores independentes. GRILS-T retoma a busca a partir de novos recordes globais. GRASP-PR compartilha um conjunto elite. | [Järv, §§2.3 e 3.1](https://digikogu.taltech.ee/en/Download/e884acce-52bd-4b7a-82ee-cdfd9efdbcd0#page=21) |
| `keshtkaran2016-grasp-sr` | GRASP-SR. Usa inserção de menor custo, ganho de pontuação e remoção de segmentos para recuperar o orçamento. | [Keshtkaran e Ziarati](https://doi.org/10.1007/s10732-016-9316-7) · [Descrição da reimplementação](https://link.springer.com/article/10.1007/s42979-022-01205-x) |
| `ben-said2016-aidch-op`, `ben-said2016-aidch-op-random`, `ben-said2016-aidch-op-fixed-destruction` | AIDCH e as ablações da construção adaptativa e da destruição adaptativa, especializadas para uma rota. A construção usa \(s/(1+\max(0,\Delta))^\beta\). | [Ben-Said et al., §§3–4](https://doi.org/10.1016/j.ifacol.2016.07.819) |
| `bouatouche2022-grasp-tb-op`, `bouatouche2022-grasp-op`, `bouatouche2022-tabu-op` | GRASP-TB, GRASP e Tabu especializados para uma rota sem janelas. A busca tabu explora inserções, trocas de ordem e substituições. | [Bouatouche e Belkadi, algoritmos 1–3](https://www.igi-global.com/viewtitle.aspx?titleid=292502) |
| `alonso2023-grasp-k3-op`, `alonso2023-grasp-k4-op`, `alonso2023-grasp-k5-op` | GRASP com RCL de 3, 4 e 5 candidatos. Ordena por prêmio e desempata pelo menor custo marginal. A versão para OP clássico usa troca de uma visita por vez, mantendo sua posição. | [Alonso et al.](https://dialnet.unirioja.es/servlet/articulo?codigo=9207195) · [Descrição e parâmetros pela coautora, §§1.2.1 e 3.2](https://riull.ull.es/xmlui/bitstream/handle/915/41876/Recogida%20de%20residuos%20en%20nucleos%20turisticos%20analisis%20y%20optimizacion%20de%20rutas.pdf?isAllowed=y&sequence=1#page=19) |

Os métodos de Campos usam α de 0,2 por padrão. A combinação alterna C1 e C2 em proporções iguais, pois o artigo identifica a dupla e não especifica a frequência de cada construtor. Com um teto de avaliações, o GRASP-PR preserva aproximadamente um quarto para o *path relinking*. C2 e C4 arredondam para cima o tamanho da amostra.

No MemGRASP, usamos população de 20, lista restrita de quatro candidatos e 100 gerações por padrão. A descrição consultada deixa esses tamanhos em aberto. Em Järv, adotamos atualização reativa a cada 100 ciclos, os nove valores de α enumerados na tese e elite de tamanho dez no GRASP-PR. O teto de avaliações é dividido entre os trabalhadores. Nos métodos cooperativos, a ordem de chegada das soluções pode mudar entre execuções com a mesma semente. O GRASP-SR segue a reimplementação por Le et al. nas etapas omitidas na prévia do artigo. No AIDCH, o termo de capacidade foi removido para o OP, e deltas negativos contam como custo marginal zero na fórmula de prioridade.

O GRASP-TB usa α de 0,4 e lista tabu de cinco pares. Para a prioridade de inserção apresentada de forma abstrata no artigo, adotamos a razão prêmio/custo incremental usada na literatura do TOP. A busca tabu ocorre dentro de cada iteração GRASP, seguindo a ordem do pseudocódigo, e avança para a melhor vizinha admissível.

O catálogo aceita instâncias de uma rota com custos e prêmios por nó. A cobertura de artigos sobre OP clássico tem uma lacuna em Palomo-Martínez et al. A prévia descreve a combinação de GRASP reativo com GVNS e confirma testes no OP clássico. A descrição consultada deixa em aberto os detalhes da construção e das vizinhanças necessários para implementar a versão. [Palomo-Martínez et al.](https://doi.org/10.1016/j.cor.2015.11.007)

O contador registra avaliações completas de rotas candidatas e avaliações incrementais de inserção. Os recálculos feitos para verificar uma incumbente ou reportar o resultado ficam fora do teto. Avaliações incrementais e completas podem custar tempos diferentes, por isso o CSV também inclui o tempo.

## Biblioteca

```rust
use std::path::Path;

use orienteering::{Tour, instances::Instance};

fn main() -> std::io::Result<()> {
    let instance = Instance::from_name(Path::new("."), "berlin52-gen1-50.oplib")?;
    let data = instance.load()?;

    let mut tour = Tour::new(data.problem.len);
    tour.push(2);
    let route = data.problem.eval_route(&tour);
    let feasible = route.total_consume <= data.problem.tmax;
    println!("Custo {}, pontuação {}, viável {feasible}", route.total_consume, route.total_score);
    Ok(())
}
```

Os índices internos `0` e `1` são a origem e o destino e entram implicitamente no cálculo do custo. As visitas usam os índices a partir de `2`. `Problem` guarda o limite `tmax`, a pontuação `scores[i]` e o custo de ir de `i` a `j` em `costs[(i, j)]`.

`InstanceData::node_ids` mapeia os índices internos para a posição dos pontos nas clássicas, a partir de zero, ou para os IDs do arquivo na OPLib. A OPLib tem um único depósito, representado pelos dois índices internos com o mesmo ID. `coordinates` traz as coordenadas quando disponíveis.

`Problem::parse_classical` e `Problem::parse_oplib` recebem o conteúdo do arquivo. `Instance::cost_limit` lê o orçamento no cabeçalho. `Instance::load` constrói a matriz de custos densa, cujo consumo de memória cresce com o quadrado do número de pontos. Os formatos de custo da OPLib nesta base são `EUC_2D`, `CEIL_2D`, `GEO`, `ATT` e `EXPLICIT`.

```sh
cargo test --locked
```
