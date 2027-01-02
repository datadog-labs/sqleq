# bench/suite: every tool over the benchmark suite

Runs SQL equivalence tools over sets of the benchmark suite (`sql-equivalence-bench`: case files
in sqleq's format, a manifest and an engine for every set, and one exporter a tool) and writes
one record for every pair and tool. `../verieql-comparison/` stays as it is: it reproduces the
passes of December 2026, sets up the tools (`setup.sh`, `config.sh`), and lends this directory
its per-tool code.

    python3 -I bench/suite/run_suite.py bench/suite/run.toml PASS    # the pass: every tool, every set, 10 s a pair
    python3 -I bench/suite/replay.py PASS                            # its counterexamples, on each set's engine
    python3 -I bench/suite/tables.py PASS                            # PASS/tables/
    python3 -I bench/suite/tests/test_suite_run.py                   # a whole pass of a made-up tool; no tool needed

## What is the same for every tool

- **The input.** A tool is handed what the suite's exporter for it writes from the case file
  (`export/to_TOOL.py`), unchanged. What the exporter changed for the tool is in the record
  (`changed`). A pair the exporter refuses, or whose dialect the tool does not read, is not run:
  its record says `not-applicable` and why. sqleq's own rows read the case files.
- **The slot.** A pair is answered alone in a slot: whole physical cores on one NUMA node and a
  share of memory, a cgroup of its own (`pin.py`). Every slot works on the same tool at a time,
  and a pair is in the same slot for every tool.
- **The limit.** `t` seconds a pair; what has not answered at `t + grace` is killed. An answer
  later than `t` is a timeout, whatever the tool said, with one exception: a tool that searches
  bound after bound until its time is up answers when it is up, and its `BOUNDED` stands.
- **The measurements.** Wall time, CPU time and peak memory of a pair are the kernel's, read
  from the slot's cgroup (`drivers/rows.py`), not the tool's.
- **The executor.** `slot_worker.py` starts a tool's driver in the slot, restarts it where a
  pair ended it, gives a pair that ends it twice a record that says so, and leaves nothing
  behind in the slot.

## What differs, and is said

How a tool's processes start is the tool's own way, and `tools.toml` says it for every row
(`starts`), with whether the start is inside a pair's time (`startup_in_limit`). A bound `k`
means what the tool means by it.

## The run file

Everything a run depends on is in RUN.toml; nothing has a default, and an unknown key is refused.

```toml
suite = "/path/to/sql-equivalence-bench"
sets = ["*"]             # or the names of sets
tools = ["sqleq_cvc5", "verieql"]   # tables of tools.toml, in the order to run them within a set
t = 10                   # seconds a pair
grace = 5                # seconds past t at which a pair is killed
seed = 20261224          # of the shuffle that deals a set's pairs to the slots
sample = 0               # 0: every pair. 0.02: that share of every directory of a set. 200: 200 pairs a set
selection = ""           # "": every pair of the sets. "core": the pairs of the suite's selections/core.jsonl only

[slots]
cores = 2                # physical cores a slot
reserve = 2              # cores of each NUMA node kept for the system and the harness
count = 0                # slots to use; 0 for all the machine has
memory = "16G"
pin = "cgroup"           # cgroup | taskset | none
tmp = "/tmp/sb"          # a slot's TMPDIR is made here and removed after every step; short, for unix sockets

[settings]               # what a tool needs said (`settings` in tools.toml), and any variable of config.sh
CVC5_BOUND = "40"
FUZZ_BUDGET = "8"        # sqleq_fuzz: seconds of the limit it may go on for; "0" for its fixed trials alone
```

Where each tool is installed is `../verieql-comparison/config.sh`'s to say (and `config.local.sh`'s
for the machine). [`run.toml`](run.toml) is the run file of a full pass, and
[`run-core.toml`](run-core.toml) the same pass over the suite's shared core.

**A selection.** The suite's tools read different dialects, so over whole sets no two tools are
run on the same pairs. A selection of the suite (`selections/NAME.jsonl` there) is a list of its
pairs chosen by a rule about the pairs alone; its `core` is the pairs that PostgreSQL, MySQL and
SQLite all run exactly as written and read alike. A run with `selection = "core"` covers those
pairs of the run's sets and no other, and asks every exporter to hand a pair over as it is
written, whatever dialect its tool reads (the exporters' `--as-written`; the record's `changed`
says so). Every tool is then given the same text of the same pairs. A pair an exporter still
refuses, as SPES's does every pair that is not over its own four tables, is `not-applicable` for
that tool, as in any run. A tool that runs the queries on an engine is told the engine of the
pair's dialect, as in any run. sqleq's own rows read the case files, as in any run.

## A pass

| | |
|---|---|
| `PASS/run.toml`, `tools.toml`, `slots.tsv` | the run as it was started |
| `PASS/items/SET/TOOL.jsonl`, `TOOL.na.jsonl` | what the tool is handed for each pair, and the pairs it is not run on |
| `PASS/export/SET/TOOL/` | the exporter's output, as written |
| `PASS/slots/SET/TOOL/sNN/` | a slot's `in.jsonl`, `out.jsonl` (the driver's rows), `log`, `done.json` |
| `PASS/stats.tsv` | set, tool, slot, try, exit, seconds, rows, pairs, driver starts, pairs that ended the driver, the largest peak memory of a pair (bytes), this try's out-of-memory kills, this try's CPU time (microseconds) |
| `PASS/runs/SET/TOOL.jsonl` | **the result**: one record a pair, in the manifest's order |
| `PASS/log`, `heartbeat`, `sampler.tsv` | what happened when |

In `stats.tsv` the peak is the largest among all the rows the slot has for that set and tool, an
earlier try's included. It leaves out the tool's warm-up and any attempt at a pair that ended the
driver. `-` is a figure that is not known.

A pass that stopped goes on where it stopped. A step during which the machine paused is marked
spoiled and must be named with `--redo SET.TOOL`.

## A record

`record.py` has the fields. `status` is the harness's word (`ok`, `timeout`, `out-of-memory`,
`engine-refused`, `crash`, `harness-error`, `not-applicable`) and `verdict` the tool's (`EQ`,
`EQ-UNORDERED`, `NEQ`, `BOUNDED`, `UNKNOWN`, `UNSUPPORTED`), null unless the status is `ok`.

`engine-refused` says something of the pair and not of the tool: the engine the pair was run on
refuses one of its two queries as written, for a column the schema has not or a cast the engine
has not. Only `sqleq_fuzz` reports it; SQLWitness, LASSO and ParSEval, which run an engine too,
say `UNSUPPORTED` there. Where the pair was read as another dialect (`changed` says so), it is that
dialect's engine that refuses the query, which may be fine in the dialect it was written in.

## After a pass: replay, then tables

    python3 -I bench/suite/replay.py PASS -j 8      # every counterexample, on the engine that judges its set
    python3 -I bench/suite/tables.py PASS           # PASS/tables/
    python3 -I bench/suite/tables.py PASS --check   # the tables again from the records: 1 if they differ

**Replay.** A tool's word that two queries differ counts for nothing until the set's engine gives
two results on the tool's rows. `replay.py` hands every counterexample of the pass to the suite's
own `check/validate.py`, the program that made the suite's labels, so a tool's counterexample and
the suite's witness are held to one standard. The engine's word is about the rows it was given:
after a step is run again (`--redo`), run `replay.py` again too. Until then `tables.py` counts a
counterexample that changed as not replayed, and says how many there are.

**Truth.** A pair is not equivalent when the suite has a confirmed witness for it or a
counterexample of the pass is confirmed. Otherwise it is graded by the evidence that it is
equivalent: proved by provers of different construction (`family` in `tools.toml`), proved by one,
the source's label only, or open. A confirmed counterexample outranks every proof and every label.

**A proof of the rows alone.** Where a query ends in an `ORDER BY` and a tool proves the two
results have the same rows without showing they come in one order, its verdict is `EQ-UNORDERED`
(today only sqleq's drivers give it, for its words ending in `-unordered`). It is an outcome of its
own, `proof-unordered`, counted as decided, so a reader may add it to the proofs or keep it apart.
It grades a pair as proved only where one query alone ends in an `ORDER BY` (the record's
`more.order` is `one-side`): the suite compares two results in order only where both queries end
in one, so there the rows are all it asks. A confirmed counterexample contradicts it, as it does a
proof. The source's "not equivalent" contradicts it only where one query alone ends in an
`ORDER BY`; where both do, the label may be about the order.

**Outcomes by cause.** What a tool did with a pair is one of: a proof; a proof of the rows alone; a
proof against a witness; a proof against the source's label; a counterexample the engine confirms;
one it does not confirm (with the engine's reason); a claim of a difference without rows; no
counterexample up to a bound; gave up; unsupported; and the record's status where the tool gave no
verdict (timeout, out of memory, engine refused, crash, harness error, not applicable).
`tables.py`'s header has every table.

**Disagreements.** `PASS/tables/disagreements.jsonl` lists every answer something contradicts,
one line each with both sides, for a person to close: the tables count them and decide nothing.

**By directory.** For a set whose pairs lie in directories (LeetCode's 56 problems), the tables
also count by directory, and a sample of such a set (`sample = 0.02`) takes its share of every
directory: 24,000 pairs of 56 problems are not 24,000 independent pairs.

**By dialect.** `dialects.tsv` counts every tool's outcomes by the dialect a pair is written in.
In a pass of a selection, where every tool is handed every pair, it shows what a tool does with
text that is not in its own dialect.

**The recompute gate.** Every table is a function of the records, the replay and the suite, and
`tables.py --check` computes them again and compares. A copy of a pass on another machine gives
the same files.

A pair that two sets have is counted in both; the suite's manifests name such pairs (`same_as`).

## Adding a tool

An exporter in the suite, a table in `tools.toml`, and a driver in `drivers/`. A driver is a
program under the tool's own interpreter (`drivers/rows.py` has the contract):

    <python> -I drivers/TOOL.py [OPTION] IN.jsonl OUT.jsonl

Every driver here keeps to this:

- **One row a pair, in IN's order, written when the pair is answered.** `rows.main(answer, setup)`
  does it for a driver that answers a pair at a time; a driver with a long-lived worker uses
  `rows.Rows` and calls `mark()` when its warm-up is over.
- **The limit is `rows.T` and the kill is at `rows.T + rows.GRACE`**, for every tool: a driver has
  no margin of its own. A tool with a time budget of its own is given `rows.T`.
- **`seconds` is the pair's time as the limit counts it**: from the moment the tool is given the
  pair until it answers. Whether the start of a process is in it is the row's `startup_in_limit`
  in `tools.toml`; `wall_seconds`, the kernel's clock from one row to the next, has it always.
- **The verdict is the tool's word, mapped once:** `EQ` a proof; `EQ-UNORDERED` a proof that the
  two results have the same rows, which does not show they come in one order (with the reason
  under `order`); `NEQ` a counterexample (`cex`:
  INSERT statements with the case file's table and column names, in the pair's dialect, or null
  with the tool's own rendering under another key); `BOUNDED` no counterexample up to `k`;
  `UNKNOWN` it gave up; `UNSUPPORTED` it does not take the pair (its parser, or a construct it
  names); `ENGINE-REFUSED` the engine it runs the pair on refuses one of the two queries as
  written, with the engine's message in `note`; `TIMEOUT` its budget ran out or it was killed;
  `ERROR` anything else, with the first line of what it said in `note`. The tool's own word goes
  along as `raw`.
- **A process started for a pair is in a session of its own** and is killed with all it started
  at the deadline. Scratch files go under `$TMPDIR` and are removed with the pair.
- **An engine a tool needs** is the driver's to start and stop: a PostgreSQL of the slot's own
  under `$TMPDIR` (`$PG_BIN`), a scratch database named after `$SUITE_SLOT` on the MySQL server
  (`$SQLEQ_MYSQL_URL`, never printed or logged), SQLite in a file under `$TMPDIR`.
- **Nothing is fixed up.** A driver does not rewrite a query or a schema: what the tool cannot
  take is the tool's answer. What a driver must add (a column order, a bound the tool's authors
  set none for) is said in the row.
- Python's standard library and the tool's own packages only; no newer than Python 3.8 where
  the tool's interpreter may be that old.

The environment a driver sees is `config.sh`'s, the run's `[settings]`, and `T`, `SUITE_GRACE`,
`SUITE_SET`, `SUITE_TOOL`, `SUITE_SLOT`, `SUITE_SUITE` (the suite's checkout), `SUITE_CGROUP`
(the slot's, when pinned by cgroup) and `TMPDIR`.
