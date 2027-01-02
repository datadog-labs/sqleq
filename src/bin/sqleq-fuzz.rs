// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! CLI for the concrete differential tester. `sqleq-check` normally runs it, as its `fuzz` axis.
//!
//! Modes:
//!   * `sqleq-fuzz csv <corpus.csv> <names.txt> [out.json]` — batch a corpus (rows are `a,b,ddl`);
//!     `names.txt` lists `pairNNNN` entries (the digits index a corpus row). Parallel with `--jobs`.
//!     `out.json` defaults to the corpus path with its extension replaced by `.fuzz.json`.
//!   * `sqleq-fuzz row <corpus.csv> <index>` — test a single corpus row and print the verdict.
//!   * `sqleq-fuzz file <pair.sql>` — test a self-contained file (CREATE and ALTER statements + exactly
//!     two statements).
//!
//! Options: `--jobs N` (or `-j N`), `--trials N`, `--rows N`, `--seed N`,
//! `--engine postgres|duckdb|mysql|sqlite` (default `$SQLEQ_FUZZ_ENGINE`, else `postgres`; see
//! `sqleq::fuzz::pg`, `sqleq::fuzz::my` for MySQL, which reads the pair as MySQL does, and
//! `sqleq::fuzz::lite` for SQLite, which reads it as SQLite does; a pair file that names its
//! dialect in a `-- dialect:` header runs on that dialect's engine, see [`engine_of_file`]), and
//! `--order compare|ignore` (default `compare`: where a query of the pair ends in an `ORDER BY`,
//! the two lists are compared as well as the two bags, by the columns the frontend finds each
//! query to sort by, see `sqleq::pair_orderings`; the same rows in an order the other query's
//! `ORDER BY` never gives are `NOT-EQUIVALENT-ORDER`, and a pair with no counterexample whose two
//! queries the frontend does not show ordered alike is `NO-COUNTEREXAMPLE-UNORDERED`; `ignore`
//! compares the rows alone and says `NO-COUNTEREXAMPLE`, as before #474; see [`orderings_of`]).
//! `--budget SECONDS` and `--further N` go on where those trials found no counterexample, with
//! further rounds of larger and of other tables ([`More`], `sqleq::fuzz::Further`): for as long as
//! the pair has been given less than `SECONDS`, or for `N` rounds. A round changes the answer
//! only by a counterexample, and the report then names it on a `further:` line.
//! Any
//! verdict exits 0; an input that cannot be read, a missing argument, or an engine this build has
//! not got, exits 1; no mode, an unknown one, an unknown engine, an unknown `--order`, or a
//! `--budget` or `--further` that is no number, prints the
//! usage and exits 2, and so does, with its reason alone, a pair file whose `-- dialect:` header
//! and `--engine` name two dialects. A
//! panic while testing one pair is that pair's `ERROR:panic: …` verdict, and in `csv` mode the
//! worker goes on to the next row.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sqleq::fuzz::lex::{split_statements, split_statements_mysql, split_statements_sqlite};
#[cfg(feature = "sqlite")]
use sqleq::fuzz::lite;
#[cfg(feature = "mysql")]
use sqleq::fuzz::my;
#[cfg(feature = "duckdb")]
use sqleq::fuzz::test_pair;
use sqleq::fuzz::{pg, Config, Verdict};

/// The engines `--engine` names, whether or not this build has them.
const ENGINES: [&str; 4] = ["postgres", "duckdb", "mysql", "sqlite"];

/// How an unknown engine's error names them.
const ENGINES_LISTED: &str = "postgres, duckdb, mysql or sqlite";

/// The dialect the pairs of `engine` are written in: the engine's own SQL for PostgreSQL, MySQL
/// and SQLite, and PostgreSQL's for DuckDB, which runs PostgreSQL pairs as far as it reads them.
/// `None` for a name that is none of [`ENGINES`]: an engine's name is not read as PostgreSQL's
/// because no line here names it.
fn written_for(engine: &str) -> Option<sqleq::Dialect> {
    match engine {
        "postgres" | "duckdb" => Some(sqleq::Dialect::Postgres),
        "mysql" => Some(sqleq::Dialect::MySql),
        "sqlite" => Some(sqleq::Dialect::Sqlite),
        _ => None,
    }
}

/// The stack of a `csv` worker's thread: 64 MiB, of which only what is touched is ever memory.
const WORKER_STACK: usize = 64 << 20;

const USAGE: &str = "\
usage:
  sqleq-fuzz csv  <corpus.csv> <names.txt> [out.json]   batch a corpus (out.json defaults to the
                                                        corpus path with extension .fuzz.json)
  sqleq-fuzz row  <corpus.csv> <index>                  test one corpus row (counting from 0)
  sqleq-fuzz file <pair.sql>                            test a file: DDL, then two statements
options:
  -j, --jobs N   parallel workers (csv mode, default 1)
  --trials N     random instances per pair (default 120)
  --rows N       rows per table per instance (default 5)
  --seed N       RNG seed (default 0)
  --engine E     where the statements run: postgres (default; $SQLEQ_FUZZ_ENGINE overrides), a
                 private PostgreSQL 17 cluster from $SQLEQ_PG_BIN or PATH; duckdb (a build
                 with the `duckdb` feature); mysql (a build with the `mysql` feature), the
                 MySQL 8.4 server $SQLEQ_MYSQL_URL names, which reads the pair as MySQL does
                 and compares SELECT pairs only; or sqlite (a build with the `sqlite`
                 feature), the SQLite 3.55.0 compiled into it, which reads the pair as SQLite
                 does and compares SELECT pairs only, on rows of the kinds their columns declare.
                 A pair file with a `-- dialect: <name>` header runs on that dialect's engine,
                 whatever the default is; --engine against such a header is an error
  --order O      compare (default): where a query ends in an ORDER BY, the order of the rows is
                 compared too. The same rows in an order the other query's ORDER BY never gives
                 are NOT-EQUIVALENT-ORDER; no counterexample, where the frontend does not show
                 the two results ordered alike, is NO-COUNTEREXAMPLE-UNORDERED, with the reason
                 on an `order:` line. ignore: the rows alone are compared, and no counterexample
                 is NO-COUNTEREXAMPLE
  --budget S     where the trials above find no counterexample, go on with further rounds, of
                 tables up to sixteen times the size and of other seeds, until the pair has had S
                 seconds (in file and row mode, counted from the start of sqleq-fuzz). A round
                 changes the answer only by a counterexample, which a `further:` line then names.
                 Not on the duckdb engine. Off by default
  --further N    the same, for N rounds and however long they take: `--further 3` repeats what
                 `further: round 3` found under a budget";

fn main() -> ExitCode {
    let begun = Instant::now();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = Config::default();
    let mut more = More::default();
    let mut jobs = 1usize;
    // What `--engine` names, where the command line has it. `$SQLEQ_FUZZ_ENGINE` is a default; only
    // this is a statement about the pair at hand, which a pair file's header is held against
    // ([`engine_of_file`]).
    let mut flag: Option<String> = None;
    let mut order = "compare".to_string();
    let mut pos: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--jobs" | "-j" => {
                i += 1;
                jobs = raw.get(i).and_then(|v| v.parse().ok()).unwrap_or(jobs);
            }
            "--trials" => {
                i += 1;
                cfg.trials = raw
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(cfg.trials);
            }
            "--rows" => {
                i += 1;
                cfg.nrows = raw.get(i).and_then(|v| v.parse().ok()).unwrap_or(cfg.nrows);
            }
            "--engine" => {
                i += 1;
                flag = Some(raw.get(i).cloned().unwrap_or_default());
            }
            "--seed" => {
                i += 1;
                cfg.seed = raw.get(i).and_then(|v| v.parse().ok()).unwrap_or(cfg.seed);
            }
            "--order" => {
                i += 1;
                order = raw.get(i).cloned().unwrap_or_default();
            }
            "--budget" => {
                i += 1;
                let seconds = raw.get(i).and_then(|v| v.parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.0);
                let Some(seconds) = seconds else {
                    eprintln!("--budget takes a number of seconds\n{USAGE}");
                    return ExitCode::from(2);
                };
                more.budget = Some(Duration::from_secs_f64(seconds.min(MOST_BUDGET)));
            }
            "--further" => {
                i += 1;
                let Some(rounds) = raw.get(i).and_then(|v| v.parse::<usize>().ok()) else {
                    eprintln!("--further takes a number of rounds\n{USAGE}");
                    return ExitCode::from(2);
                };
                more.rounds = Some(rounds);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => pos.push(other.to_string()),
        }
        i += 1;
    }

    let engine = flag
        .clone()
        .or_else(|| std::env::var("SQLEQ_FUZZ_ENGINE").ok())
        .unwrap_or_else(|| "postgres".to_string());
    if !ENGINES.contains(&engine.as_str()) {
        eprintln!("unknown engine {engine:?}: expected {ENGINES_LISTED}\n{USAGE}");
        return ExitCode::from(2);
    }
    let ordered = match order.as_str() {
        "compare" => true,
        "ignore" => false,
        other => {
            eprintln!("unknown --order {other:?}: expected compare or ignore\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match pos.first().map(String::as_str) {
        Some("csv") => run_csv(&pos[1..], cfg, jobs.max(1), &engine, ordered, more),
        Some("row") => run_row(&pos[1..], cfg, &engine, ordered, more.since(begun)),
        Some("file") => match run_file(&pos[1..], cfg, &engine, flag.as_deref(), ordered, more.since(begun)) {
            // What the file says it is written in does not go with what the command line says: a
            // mistake in how the tool was called, as an unknown engine is.
            Err(FileError::Dialect(e)) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
            Err(FileError::Other(e)) => Err(e),
            Ok(()) => Ok(()),
        },
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Load a corpus CSV as `(a, b, ddl)` rows (no header; ddl optional).
fn load_corpus(path: &str) -> Result<Vec<(String, String, String)>, String> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_path(path)
        .map_err(|e| format!("cannot read {path}: {e}"))?;
    let mut out = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| format!("csv parse error in {path}: {e}"))?;
        let get = |i: usize| rec.get(i).unwrap_or("").to_string();
        out.push((get(0), get(1), get(2)));
    }
    Ok(out)
}

/// Test one pair, turning a panic into that pair's `ERROR` verdict instead of the process's end.
///
/// A panic is a defect in this crate, never a fact about the pair, so it must not read as a verdict
/// about it; but it must not take other rows down with it either. In `csv` mode an uncaught panic
/// killed the worker thread that drew the row, and with it every row that worker would have run
/// next, while the run still exited 0.
#[cfg(feature = "duckdb")]
fn guarded_test(a: &str, b: &str, ddl: &str, cfg: Config) -> Verdict {
    guarded(|| test_pair(a, b, ddl, cfg))
}

/// Run `f`, turning a panic into an `ERROR:panic: …` verdict.
fn guarded(f: impl FnOnce() -> Verdict) -> Verdict {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let msg = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("unknown panic");
        Verdict::Error(format!("panic: {}", msg.lines().next().unwrap_or("")))
    })
}

/// The pair as the frontend is handed it, for the finding about its order ([`orderings_of`]).
enum Text<'a> {
    /// A pair file's own text.
    File(&'a str),
    /// A corpus row: its number, the two statements and the DDL.
    Row(usize, &'a str, &'a str, &'a str),
}

/// What the frontend finds about the order of the pair's two lists, and the columns it finds each
/// query to sort by (`sqleq::pair_orderings`): `None` of a pair neither query of which ends in an
/// `ORDER BY`, and where `ordered` is off (`--order ignore`). Read before the pair is run, since
/// the engine compares the two lists by those columns.
///
/// The pair is read as the engine's dialect reads it: MySQL's for the MySQL engine, SQLite's for
/// the SQLite engine, PostgreSQL's for PostgreSQL and DuckDB. A panic in the frontend is a defect
/// in it and no finding about the pair.
///
/// A pair the frontend does not read in its dialect, which is most of what SQLite runs, has the
/// finding its text gives (`sqleq::pair_orderings`): one query that ends in an `ORDER BY` and one
/// that does not, or two orders not compared. The two lists are then compared by no column, and
/// no counterexample is `NO-COUNTEREXAMPLE-UNORDERED`, the word every part of sqleq puts on such
/// a pair (#474).
fn orderings_of(text: &Text, engine: &str, ordered: bool) -> Option<sqleq::Orderings> {
    if !ordered {
        return None;
    }
    let dialect = written_for(engine)?;
    let found = || match (text, dialect) {
        (Text::File(src), _) => sqleq::pair_orderings(src, dialect),
        // MySQL's reader, and SQLite's, takes the DDL where the pair is.
        (Text::Row(_, a, b, ddl), sqleq::Dialect::MySql | sqleq::Dialect::Sqlite) => {
            let end = |s: &str| s.trim().trim_end_matches(';').to_string();
            sqleq::pair_orderings(&format!("{};\n{};\n{};", end(ddl), end(a), end(b)), dialect)
        }
        (Text::Row(index, a, b, ddl), sqleq::Dialect::Postgres) => {
            sqleq::corpus::pair_orderings(&sqleq::corpus::Row {
                index: *index,
                a: a.to_string(),
                b: b.to_string(),
                ddl: Some(ddl.to_string()).filter(|d| !d.trim().is_empty()),
            })
        }
    };
    catch_unwind(AssertUnwindSafe(found)).unwrap_or(None)
}

/// The finding a verdict is reported with: the frontend's, for the two verdicts the order of the
/// two lists bears on, no counterexample and a counterexample in the order; `None` for any other.
fn order_of(v: &Verdict, found: &Option<sqleq::Orderings>) -> Option<sqleq::Order> {
    let bears = v.found_none() || matches!(v, Verdict::NotEquivalentOrder(_));
    found.as_ref().filter(|_| bears).map(|found| found.order)
}

/// No sort columns: what an engine is handed for a pair whose order is not read.
static UNSORTED: [Option<sqleq::SortKeys>; 2] = [None, None];

/// Where the pairs run: in-process DuckDB, a private Postgres cluster with a database per worker,
/// a MySQL server that is already up, with a connection per worker, or the SQLite compiled in.
enum Runner {
    /// DuckDB's version, as `SELECT version()` reports it.
    #[cfg(feature = "duckdb")]
    Duck(String),
    Pg(pg::Server),
    #[cfg(feature = "mysql")]
    My(my::Server),
    #[cfg(feature = "sqlite")]
    Lite,
}

impl Runner {
    /// The engine named, or why there is none to run on. Each engine is named: one this build was
    /// not given must not fall through to another, whose verdicts would be claims about the wrong
    /// database.
    fn start(engine: &str, workers: usize) -> Result<Runner, String> {
        match engine {
            "postgres" => Ok(Runner::Pg(pg::Server::start(workers)?)),
            #[cfg(feature = "duckdb")]
            "duckdb" => {
                let version = sqleq::fuzz::duck::open_db()
                    .and_then(|c| c.query_row("SELECT version()", [], |r| r.get::<_, String>(0)))
                    .map_err(|e| format!("cannot open DuckDB: {e}"))?;
                Ok(Runner::Duck(version.trim_start_matches('v').to_string()))
            }
            #[cfg(not(feature = "duckdb"))]
            "duckdb" => {
                Err("the DuckDB engine is not in this build: build sqleq with `--features duckdb`".to_string())
            }
            #[cfg(feature = "mysql")]
            "mysql" => Ok(Runner::My(my::Server::connect()?)),
            #[cfg(not(feature = "mysql"))]
            "mysql" => {
                Err("the MySQL engine is not in this build: build sqleq with `--features mysql`".to_string())
            }
            #[cfg(feature = "sqlite")]
            "sqlite" => lite::version().map(|_| Runner::Lite),
            #[cfg(not(feature = "sqlite"))]
            "sqlite" => {
                Err("the SQLite engine is not in this build: build sqleq with `--features sqlite`".to_string())
            }
            other => Err(format!("unknown engine {other:?}: expected {ENGINES_LISTED}")),
        }
    }

    /// `postgres 17.11`, `duckdb 2.0.1`, `mysql 8.4.13` or `sqlite 3.55.0`: the engine a verdict is
    /// a claim about. A DuckDB verdict is about DuckDB's semantics, a MySQL one about MySQL's and a
    /// SQLite one about SQLite's, which is why it always says so.
    fn engine(&self) -> String {
        match self {
            #[cfg(feature = "duckdb")]
            Runner::Duck(v) => format!("duckdb {v}"),
            Runner::Pg(s) => format!("postgres {}", s.version()),
            #[cfg(feature = "mysql")]
            Runner::My(s) => format!("mysql {}", s.version()),
            #[cfg(feature = "sqlite")]
            Runner::Lite => format!("sqlite {}", lite::VERSION),
        }
    }

    fn worker(&self, i: usize) -> Result<Worker, String> {
        match self {
            #[cfg(feature = "duckdb")]
            Runner::Duck(_) => Ok(Worker::Duck),
            Runner::Pg(s) => Ok(Worker::Pg(Box::new(s.worker(i)?))),
            #[cfg(feature = "mysql")]
            Runner::My(s) => Ok(Worker::My(Box::new(s.session()?))),
            #[cfg(feature = "sqlite")]
            Runner::Lite => Ok(Worker::Lite(lite::Session::open()?)),
        }
    }
}

enum Worker {
    #[cfg(feature = "duckdb")]
    Duck,
    Pg(Box<postgres::Client>),
    #[cfg(feature = "mysql")]
    My(Box<my::Session>),
    #[cfg(feature = "sqlite")]
    Lite(lite::Session),
}

impl Worker {
    /// Whether the worker has nothing left to run a pair on: a MySQL session whose connection
    /// went and could not be opened again. The pair it was on has an `ERROR` that says so, which
    /// is no verdict on the pair.
    fn lost(&self) -> bool {
        #[cfg(feature = "mysql")]
        if let Worker::My(session) = self {
            return session.lost();
        }
        false
    }

    /// The pair's verdict, what it rests on beyond the DDL as written ([`pg::Timing::caveat`]), how
    /// many trials it was given ([`pg::Timing::trials`]), whether its error is the engine's
    /// refusal of a statement ([`pg::Timing::engine_refused`]), and what its schema cost beside
    /// its trials ([`Cost`]), which a further round pays over again ([`begins`]). `sort` is the
    /// returned columns each query sorts by, for the two lists to be compared by
    /// ([`orderings_of`]); the DuckDB engine compares the rows alone.
    fn test(
        &mut self,
        a: &str,
        b: &str,
        ddl: &str,
        cfg: Config,
        sort: &[Option<sqleq::SortKeys>; 2],
    ) -> (Verdict, Option<String>, usize, bool, Cost) {
        match self {
            #[cfg(feature = "duckdb")]
            Worker::Duck => (guarded_test(a, b, ddl, cfg), None, cfg.total_trials(), false, Cost::default()),
            Worker::Pg(client) => {
                let mut caveat = None;
                let mut trials = cfg.total_trials();
                let mut engine_refused = false;
                let mut cost = Cost::default();
                let v = guarded(|| {
                    let o = pg::test_pair_pg_sorted(client, a, b, ddl, cfg, sort);
                    caveat = o.timing.caveat();
                    trials = trials.max(o.timing.trials);
                    engine_refused = o.timing.engine_refused;
                    cost = Cost::of(&o.timing);
                    o.verdict
                });
                if v.label().starts_with("ERROR:panic") {
                    // A panic can leave the pair's transaction open.
                    let _ = client.batch_execute("ROLLBACK");
                }
                (v, caveat, trials, engine_refused, cost)
            }
            #[cfg(feature = "mysql")]
            Worker::My(session) => {
                let mut caveat = None;
                let mut trials = cfg.total_trials();
                let mut engine_refused = false;
                let mut cost = Cost::default();
                let v = guarded(|| {
                    let o = my::test_pair_mysql_sorted(session, a, b, ddl, cfg, sort);
                    caveat = o.timing.caveat();
                    trials = trials.max(o.timing.trials);
                    engine_refused = o.timing.engine_refused;
                    cost = Cost::of(&o.timing);
                    o.verdict
                });
                if v.label().starts_with("ERROR:panic") {
                    // A panic can leave the pair's transaction open and its database in place.
                    session.recover();
                }
                (v, caveat, trials, engine_refused, cost)
            }
            // A pair's database is its own and is gone with the pair, a panic or none.
            #[cfg(feature = "sqlite")]
            Worker::Lite(session) => {
                let mut caveat = None;
                let mut trials = cfg.total_trials();
                let mut engine_refused = false;
                let mut cost = Cost::default();
                let v = guarded(|| {
                    let o = lite::test_pair_sqlite_sorted(session, a, b, ddl, cfg, sort);
                    caveat = o.timing.caveat();
                    trials = trials.max(o.timing.trials);
                    engine_refused = o.timing.engine_refused;
                    cost = Cost::of(&o.timing);
                    o.verdict
                });
                (v, caveat, trials, engine_refused, cost)
            }
        }
    }
}

/// The longest `--budget`, in seconds: a day, which no pair is given, and which an `Instant`
/// holds whatever number was typed.
const MOST_BUDGET: f64 = 86_400.0;

/// The least time a further round is begun with: less would go on the pair's DDL alone.
const ROUND_LEAST: Duration = Duration::from_millis(150);

/// What a pair's schema costs beside its trials, as its engine timed it on the pair: the time
/// to put it in place ([`pg::Timing::ddl_ms`]) and the time to put it away again
/// ([`pg::Timing::down_ms`]). A further round pays both over again, whatever it then runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cost {
    up: Duration,
    down: Duration,
}

impl Cost {
    fn of(timing: &pg::Timing) -> Cost {
        Cost { up: millis(timing.ddl_ms), down: millis(timing.down_ms) }
    }

    /// The longer of each part: a server that has grown busier since the fixed schedule shows in
    /// a round's own cost.
    fn longest(self, other: Cost) -> Cost {
        Cost { up: self.up.max(other.up), down: self.down.max(other.down) }
    }

    fn both(self) -> Duration {
        self.up.saturating_add(self.down)
    }
}

/// A time an engine measured in milliseconds; none for a pair that ended before it was measured.
fn millis(ms: f64) -> Duration {
    if ms.is_finite() && ms > 0.0 {
        Duration::from_secs_f64(ms / 1000.0)
    } else {
        Duration::ZERO
    }
}

/// Whether a further round is begun with `left` of the budget to go, on a pair whose schema has
/// cost `cost` at the longest so far.
///
/// A round puts the pair's schema in place over again and puts it away at its end, and nothing
/// holds either to the budget: the round's statement limit is for its `SELECT`s. On a schema of
/// many tables, on a MySQL server busy with other pairs, each takes a second or two, and a round
/// begun near the end ran that far past the budget (#609). So a round is begun only with more
/// left than twice what the schema costs, which leaves its trials at least as long as that, and
/// never with [`ROUND_LEAST`] or less. Its trials are over early enough for the schema to be put
/// away by the budget's end ([`trials_until`]).
fn begins(left: Duration, cost: Cost) -> bool {
    left > ROUND_LEAST.max(cost.both().saturating_mul(2))
}

/// When the trials of a round are over, for a budget that ends at `end`: before it by what
/// putting the schema away takes.
fn trials_until(end: Instant, cost: Cost) -> Instant {
    end.checked_sub(cost.down).unwrap_or(end)
}

/// What `--budget` and `--further` ask for once the fixed schedule has found no counterexample:
/// further rounds ([`sqleq::fuzz::Further`]), each a run of the engine's own schedule at another
/// size and seed ([`Config::round`]). With neither, none is run, and a pair is answered as it
/// always was.
#[derive(Clone, Copy, Debug, Default)]
struct More {
    /// `--further N`: this many rounds and no more.
    rounds: Option<usize>,
    /// `--budget SECONDS`: the pair is through when it has had this long. No round is begun
    /// that what is left does not cover ([`begins`]), and a round's trials are over in time for
    /// its schema to be put away by then ([`trials_until`]).
    budget: Option<Duration>,
    /// When the pair was begun, where that is before its fixed schedule was: the start of the
    /// process, which `file` and `row` mode count a budget from, since that is what their
    /// caller's own time limit is counted from.
    begun: Option<Instant>,
}

impl More {
    fn since(self, begun: Instant) -> More {
        More { begun: Some(begun), ..self }
    }

    fn asked(&self) -> bool {
        self.rounds.is_some() || self.budget.is_some()
    }
}

/// The further round that found a pair's counterexample: its number, counting from 1, and what
/// it ran at.
type Round = (usize, Config);

impl Worker {
    /// [`Worker::test`], and where that found no counterexample, the further rounds `more` asks
    /// for, up to the first that finds one: the answer is then that round's, with its number.
    /// Whatever else a round comes to (an error, a statement that ran into its limit, nothing)
    /// is dropped, and the answer is the fixed schedule's, caveat and count of trials and all: a
    /// round counts toward nothing.
    ///
    /// The rounds are fixed by `cfg` and their number, so `--further N` runs again what a
    /// budget ran, but for a statement that ran into its limit on one run and not on the other.
    /// The DuckDB engine runs none: it has no limit to hold a statement of a large table to.
    fn test_more(
        &mut self,
        a: &str,
        b: &str,
        ddl: &str,
        cfg: Config,
        sort: &[Option<sqleq::SortKeys>; 2],
        more: More,
    ) -> (Verdict, Option<String>, usize, bool, Option<Round>) {
        let begun = more.begun.unwrap_or_else(Instant::now);
        let (v, caveat, trials, engine_refused, mut cost) = self.test(a, b, ddl, cfg, sort);
        #[cfg(feature = "duckdb")]
        if matches!(self, Worker::Duck) {
            return (v, caveat, trials, engine_refused, None);
        }
        if !more.asked() || !v.found_none() {
            return (v, caveat, trials, engine_refused, None);
        }
        let until = more.budget.map(|budget| begun + budget);
        // The rounds in a row that came to no verdict on the pair. As many as there are sizes
        // says that no size runs, and that the next would not either.
        let mut failed = 0usize;
        for r in 1.. {
            if self.lost() || more.rounds.is_some_and(|n| r > n) || failed >= sqleq::fuzz::pair::ROUNDS.len() {
                break;
            }
            if until.is_some_and(|t| !begins(t.saturating_duration_since(Instant::now()), cost)) {
                break;
            }
            let round = cfg.round(r, until.map(|t| trials_until(t, cost)));
            let (found, rests_on, _, _, took) = self.test(a, b, ddl, round, sort);
            cost = cost.longest(took);
            if matches!(found, Verdict::NotEquivalent(_) | Verdict::NotEquivalentOrder(_)) {
                return (found, rests_on, trials, false, Some((r, round)));
            }
            failed = if found.found_none() { 0 } else { failed + 1 };
        }
        (v, caveat, trials, engine_refused, None)
    }
}

/// The `further:` line of a report, and the `further` field of a `csv` run's record: which
/// round found the counterexample, and the size and number of trials it ran at.
fn further_line((r, round): &Round) -> String {
    format!("round {r} ({} rows, {} trials)", round.nrows, round.trials)
}

/// Where `csv` mode writes when no `out.json` is given: beside the corpus, as `<corpus>.fuzz.json`.
/// A fixed path elsewhere would let two runs overwrite each other.
fn default_out(corpus_path: &str) -> String {
    Path::new(corpus_path)
        .with_extension("fuzz.json")
        .to_string_lossy()
        .into_owned()
}

fn run_csv(args: &[String], cfg: Config, jobs: usize, engine: &str, ordered: bool, more: More) -> Result<(), String> {
    let corpus_path = args.first().ok_or("csv mode needs <corpus.csv>")?;
    let names_path = args.get(1).ok_or("csv mode needs <names.txt>")?;
    let out_path = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| default_out(corpus_path));

    let corpus = Arc::new(load_corpus(corpus_path)?);
    let runner = Arc::new(Runner::start(engine, jobs)?);
    let engine_tag = runner.engine();
    let names_txt = std::fs::read_to_string(names_path)
        .map_err(|e| format!("cannot read {names_path}: {e}"))?;
    // Each name maps to a corpus row via its trailing digits: `pairNNNN` is row NNNN.
    let work: Vec<(String, Option<usize>)> = names_txt
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let digits: String = l.chars().filter(|c| c.is_ascii_digit()).collect();
            (l.to_string(), digits.parse::<usize>().ok())
        })
        .collect();
    let work = Arc::new(work);

    // name -> (verdict label, Some((ok trials, last error)) when only some trials ran, wall ms,
    // what the verdict rests on beyond the DDL, what the frontend finds about the pair's order,
    // the further round that found the counterexample)
    type Row = (String, Option<(usize, String)>, u128, Option<String>, Option<sqleq::Order>, Option<String>);
    let results: Arc<Mutex<BTreeMap<String, Row>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let next = Arc::new(AtomicUsize::new(0));
    // The workers that stopped for want of a server to run on ([`Worker::lost`]).
    let stopped = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for w in 0..jobs {
        let corpus = Arc::clone(&corpus);
        let work = Arc::clone(&work);
        let results = Arc::clone(&results);
        let next = Arc::clone(&next);
        let stopped = Arc::clone(&stopped);
        let engine = engine.to_string();
        let mut worker = runner.worker(w)?;
        // A stack of its own size: what reads a pair recurses on its tree, which is as deep as
        // the pair's author made it, up to the frontend's limit.
        let spawned = std::thread::Builder::new().stack_size(WORKER_STACK).spawn(move || loop {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            if idx >= work.len() {
                break;
            }
            let (name, row) = &work[idx];
            let started = std::time::Instant::now();
            let (label, partial, caveat, trials, order, round) = match row.and_then(|r| corpus.get(r).map(|pair| (r, pair))) {
                Some((r, (a, b, ddl))) => {
                    let found = orderings_of(&Text::Row(r, a, b, ddl), &engine, ordered);
                    let sort = found.as_ref().map_or(&UNSORTED, |found| &found.sorted);
                    // A row's budget is counted from the row's own start.
                    let (v, caveat, trials, _, round) = worker.test_more(a, b, ddl, cfg, sort, more);
                    if worker.lost() {
                        // Not a verdict on the pair, and none of the rows this worker would
                        // have drawn next would get one: they are left out, and the run fails.
                        eprintln!("{name}: {}", v.label());
                        stopped.fetch_add(1, Ordering::Relaxed);
                        break;
                    }
                    let p = v.partial().map(|(ok, e)| (ok, e.to_string()));
                    let order = order_of(&v, &found);
                    (v.label_ordered(order), p, caveat, trials, order, round.as_ref().map(further_line))
                }
                None => ("NO-ROW".to_string(), None, None, cfg.total_trials(), None, None),
            };
            let ms = started.elapsed().as_millis();
            match &partial {
                Some((ok, _)) => {
                    println!("{name}: {label} (ok={ok}/{trials}) {ms}ms")
                }
                None => println!("{name}: {label} {ms}ms"),
            }
            results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(name.clone(), (label, partial, ms, caveat, order, round));
        });
        handles.push(spawned.map_err(|e| format!("cannot start a worker: {e}"))?);
    }
    // A worker can only die now through a defect outside `test_pair`; its unfinished rows would be
    // missing from the output, so that is the run's failure rather than a quiet gap.
    let died = handles.into_iter().map(|h| h.join()).filter(Result::is_err).count();

    // Write `{name: {"verdict": label, "ms": wall}}` (a superset of the Python tester's output
    // shape). Partially-run pairs carry two extra keys; consumers that only read "verdict" are
    // unaffected.
    let map = results.lock().unwrap_or_else(|e| e.into_inner());
    let json: serde_json::Map<String, serde_json::Value> = map
        .iter()
        .map(|(k, (label, partial, ms, caveat, order, round))| {
            let mut o = serde_json::Map::new();
            o.insert("verdict".to_string(), serde_json::json!(label));
            o.insert("ms".to_string(), serde_json::json!(ms));
            o.insert("engine".to_string(), serde_json::json!(engine_tag));
            if let Some(c) = caveat {
                o.insert("caveat".to_string(), serde_json::json!(c));
            }
            // What the frontend finds about the order of the two lists, where no counterexample
            // was found, or one in the order alone, and a query ends in an `ORDER BY`: the plan's
            // own `order` field.
            if let Some(order) = order {
                o.insert("order".to_string(), order.to_json());
            }
            if let Some((ok, err)) = partial {
                o.insert("ok_trials".to_string(), serde_json::json!(ok));
                o.insert("trial_error".to_string(), serde_json::json!(err));
            }
            // The further round a counterexample is from, where no trial of the fixed schedule
            // found one (`--budget`, `--further`).
            if let Some(round) = round {
                o.insert("further".to_string(), serde_json::json!(round));
            }
            (k.clone(), serde_json::Value::Object(o))
        })
        .collect();
    std::fs::write(
        &out_path,
        serde_json::to_string(&serde_json::Value::Object(json)).unwrap(),
    )
    .map_err(|e| format!("cannot write {out_path}: {e}"))?;
    eprintln!("wrote {} verdicts to {out_path}", map.len());
    if died > 0 {
        return Err(format!(
            "{died} worker(s) died; {} of {} rows have no verdict",
            work.len() - map.len(),
            work.len()
        ));
    }
    let stopped = stopped.load(Ordering::Relaxed);
    if stopped > 0 {
        return Err(format!(
            "{stopped} worker(s) stopped with no connection to the server; {} of {} rows have no verdict",
            work.len() - map.len(),
            work.len()
        ));
    }
    Ok(())
}

fn run_row(args: &[String], cfg: Config, engine: &str, ordered: bool, more: More) -> Result<(), String> {
    let corpus_path = args.first().ok_or("row mode needs <corpus.csv>")?;
    let idx: usize = args
        .get(1)
        .ok_or("row mode needs <index>")?
        .parse()
        .map_err(|_| "index must be a number")?;
    let corpus = load_corpus(corpus_path)?;
    let (a, b, ddl) = corpus
        .get(idx)
        .ok_or(format!("row {idx} out of range (len {})", corpus.len()))?;
    test_one(a, b, ddl, cfg, engine, &Text::Row(idx, a, b, ddl), ordered, more)
}

/// Why `file` mode tested no pair: what the file and the command line say of its dialect do not
/// go together (exit 2), or anything else (exit 1).
enum FileError {
    Dialect(String),
    Other(String),
}

impl From<String> for FileError {
    fn from(e: String) -> FileError {
        FileError::Other(e)
    }
}

impl From<&str> for FileError {
    fn from(e: &str) -> FileError {
        FileError::Other(e.to_string())
    }
}

/// The engine a pair file runs on. The file's dialect is its `-- dialect:` header's, else
/// `--engine`'s (`flag`), else that of `engine`, the engine in force
/// ([`sqleq::check::inputs::single_file`], the rule `sqleq-frontend` reads a file by). Where the
/// engine in force runs pairs of that dialect it is the engine; where it does not, it is a
/// default (`$SQLEQ_FUZZ_ENGINE`, or `postgres`) that was set for no file at all, and the pair
/// runs on its own dialect's engine: a verdict on a file headed `-- dialect: sqlite` is SQLite's.
/// `--engine` against the header is the `Err`, as is a header no engine reads without one.
fn engine_of_file(src: &str, path: &Path, engine: &str, flag: Option<&str>) -> Result<String, String> {
    let unknown = |e: &str| format!("{e} is not an engine: one of {}", ENGINES.join(", "));
    let given = match flag {
        Some(e) => Some((e, written_for(e).ok_or_else(|| unknown(e))?)),
        None => None,
    };
    let default = written_for(engine).ok_or_else(|| unknown(engine))?;
    let dialect = sqleq::check::inputs::single_file(src, path, "--engine", given, default)?;
    Ok(if dialect == default { engine } else { sqleq::check::axes::fuzz::engine(dialect) }.to_string())
}

fn run_file(
    args: &[String],
    cfg: Config,
    engine: &str,
    flag: Option<&str>,
    ordered: bool,
    more: More,
) -> Result<(), FileError> {
    let path = args.first().ok_or("file mode needs <pair.sql>")?;
    let src = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let engine = engine_of_file(&src, Path::new(path), engine, flag).map_err(FileError::Dialect)?;
    let engine = engine.as_str();
    // Drop the frontend's `declare ... function` DSL lines (not runnable SQL), then split into
    // statements: CREATE*, ALTER* and DROP* form the DDL, the remaining two are the query pair. An
    // `ALTER TABLE ... ADD PRIMARY KEY` or a `DROP INDEX` is as much a part of the schema as the
    // CREATE it alters.
    let cleaned: String = src
        .lines()
        .filter(|l| !declares_a_function(l))
        .collect::<Vec<_>>()
        .join("\n");
    let mut ddl_parts: Vec<String> = Vec::new();
    let mut queries: Vec<String> = Vec::new();
    // A file for MySQL is cut where MySQL's lexer ends a statement: a backslash escapes in its
    // strings, `"…"` is a string and `#` starts a comment. One for SQLite where SQLite's does:
    // nothing escapes in a string, and `[…]` and `` `…` `` are names.
    let cut = match written_for(engine) {
        Some(sqleq::Dialect::MySql) => split_statements_mysql(&cleaned),
        Some(sqleq::Dialect::Postgres) => split_statements(&cleaned),
        Some(sqleq::Dialect::Sqlite) => split_statements_sqlite(&cleaned),
        None => Err(format!("{engine} is not an engine: one of {}", ENGINES.join(", "))),
    };
    let stmts = cut.map_err(|e| format!("cannot cut {path} into statements: {e}"))?;
    for s in stmts {
        let upper = s.to_uppercase();
        if upper.starts_with("CREATE") || upper.starts_with("ALTER") || upper.starts_with("DROP") {
            ddl_parts.push(s.to_string());
        } else {
            queries.push(s.to_string());
        }
    }
    if queries.len() != 2 {
        return Err(format!("expected exactly 2 statements besides the DDL, got {}", queries.len()).into());
    }
    let ddl = ddl_parts.join(";\n");
    // The frontend reads the file as it is written, `declare` lines and all.
    Ok(test_one(&queries[0], &queries[1], &ddl, cfg, engine, &Text::File(&src), ordered, more)?)
}

/// Whether a line of a pair file is one of the frontend's `declare ... function` lines.
fn declares_a_function(line: &str) -> bool {
    let line = line.trim_start().to_lowercase();
    line.starts_with("declare ") && line.contains("function")
}

/// Test one pair on `engine` and print its report. `text` is the pair as the frontend reads it,
/// for what it finds about the order of the two lists ([`orderings_of`]); `more` is what is run
/// past the fixed schedule ([`More`]).
#[allow(clippy::too_many_arguments)]
fn test_one(
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    engine: &str,
    text: &Text,
    ordered: bool,
    more: More,
) -> Result<(), String> {
    let runner = Runner::start(engine, 1)?;
    let found = orderings_of(text, engine, ordered);
    let sort = found.as_ref().map_or(&UNSORTED, |found| &found.sorted);
    let (v, caveat, _, engine_refused, round) = runner.worker(0)?.test_more(a, b, ddl, cfg, sort, more);
    // A function the file declares is not made here, which is no fault of the query that calls it.
    let declares = matches!(text, Text::File(src) if src.lines().any(declares_a_function));
    let engine_refused = engine_refused && !declares;
    report(&v, &runner.engine(), caveat.as_deref(), engine_refused, order_of(&v, &found), round.as_ref());
    Ok(())
}

fn report(
    v: &Verdict,
    engine: &str,
    caveat: Option<&str>,
    engine_refused: bool,
    order: Option<sqleq::Order>,
    round: Option<&Round>,
) {
    println!("{}", v.label_ordered(order));
    if let Verdict::NotEquivalent(ce) | Verdict::NotEquivalentGather(ce) | Verdict::NotEquivalentOrder(ce) = v {
        println!("counterexample: {ce}");
    }
    // The counterexample is a further round's, and no trial of the fixed schedule found one:
    // `--further` with the round's number runs it again.
    if let Some(round) = round {
        println!("further: {}", further_line(round));
    }
    // The same fact `csv` mode records as `ok_trials` / `trial_error`: the label is the finding,
    // and this says how thin the coverage behind it was. A line of its own, so a reader of the
    // first line sees what it always saw.
    if let Some((ok, err)) = v.partial() {
        println!("partial: {ok} trials compared both sides; last error: {err}");
    }
    println!("engine: {engine}");
    if let Some(c) = caveat {
        // On one line, whatever the name of a table has in it.
        println!("caveat: {}", c.replace(['\r', '\n'], " "));
    }
    // The last line of the report, where `sqleq-check` looks for it: an error has no `order:` line.
    if let (Verdict::Error(e), true) = (v, engine_refused) {
        println!("engine refused: {e}");
    }
    // Why the label ends in `-UNORDERED`, as the frontend's own note spells it; with a
    // counterexample in the order, what the frontend had found of the two orders, the same or
    // not; and where the two queries sort by values they do not return, that they do
    // (`order: keys`): no list is read by such a value here, which is a prover's to compare.
    match order {
        Some(order) if matches!(v, Verdict::NotEquivalentOrder(_)) || order == sqleq::Order::Keys => {
            println!("{}", order.line())
        }
        Some(order) => {
            if let Some(note) = order.note() {
                println!("{note}");
            }
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{begins, default_out, guarded, millis, trials_until, written_for, Cost, ENGINES, ENGINES_LISTED, ROUND_LEAST};
    use sqleq::fuzz::Verdict;
    use std::time::{Duration, Instant};

    fn cost(up: u64, down: u64) -> Cost {
        Cost { up: Duration::from_millis(up), down: Duration::from_millis(down) }
    }

    /// A further round is begun only with more left of the budget than twice what the pair's
    /// schema costs to put in place and away (#609): a round begun with less ran past the budget.
    #[test]
    fn a_round_is_begun_only_where_the_time_left_is_twice_what_the_schema_costs() {
        let ms = Duration::from_millis;
        // A schema that costs next to nothing: the least a round is begun with decides, as it did.
        assert!(begins(ROUND_LEAST + ms(1), cost(10, 0)));
        assert!(!begins(ROUND_LEAST, cost(10, 0)));
        assert!(begins(ROUND_LEAST + ms(1), Cost::default()));
        assert!(!begins(Duration::ZERO, Cost::default()));
        // One that takes 1.2 s to put in place and 1.8 s to put away: three seconds left would
        // all go on the schema, and six are as much for the trials as for it.
        assert!(!begins(ms(3_000), cost(1_200, 1_800)));
        assert!(!begins(ms(6_000), cost(1_200, 1_800)));
        assert!(begins(ms(6_001), cost(1_200, 1_800)));
        // A cost too long to double is one no budget covers.
        assert!(!begins(Duration::from_secs(86_400), Cost { up: Duration::MAX, down: Duration::MAX }));
    }

    /// A round's trials are over before the budget's end by what putting the schema away takes.
    #[test]
    fn a_rounds_trials_end_in_time_for_the_schema_to_be_put_away() {
        let end = Instant::now() + Duration::from_secs(8);
        assert_eq!(trials_until(end, cost(1_200, 1_800)), end - Duration::from_millis(1_800));
        assert_eq!(trials_until(end, cost(1_200, 0)), end);
        assert_eq!(trials_until(end, Cost::default()), end);
        // A time to put away longer than the clock has run is no time before the end.
        assert_eq!(trials_until(end, Cost { up: Duration::ZERO, down: Duration::MAX }), end);
    }

    #[test]
    fn a_schemas_cost_is_what_its_engine_measured_at_the_longest() {
        assert_eq!(millis(2_500.0), Duration::from_millis(2_500));
        assert_eq!(millis(0.0), Duration::ZERO);
        // A pair that ended before its schema was in place has none, and no measurement is one.
        assert_eq!(millis(-1.0), Duration::ZERO);
        assert_eq!(millis(f64::NAN), Duration::ZERO);
        assert_eq!(millis(f64::INFINITY), Duration::ZERO);
        let timing = sqleq::fuzz::pg::Timing { ddl_ms: 1_200.0, down_ms: 1_800.0, ..Default::default() };
        assert_eq!(Cost::of(&timing), cost(1_200, 1_800));
        assert_eq!(cost(1_200, 300).longest(cost(900, 1_800)), cost(1_200, 1_800));
        assert_eq!(cost(1_200, 1_800).both(), Duration::from_millis(3_000));
    }

    /// A panic inside one pair's test is that pair's `ERROR` verdict. It used to unwind through the
    /// `csv` worker that drew the row, and every row that worker would have run next went missing.
    #[test]
    fn a_panic_is_the_rows_error_verdict() {
        match guarded(|| panic!("boom")) {
            Verdict::Error(e) => assert_eq!(e, "panic: boom"),
            other => panic!("{other:?}"),
        }
        match guarded(|| panic!("{} went wrong", 1 + 1)) {
            Verdict::Error(e) => assert_eq!(e, "panic: 2 went wrong"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(guarded(|| Verdict::NoSchema), Verdict::NoSchema));
    }

    #[test]
    fn every_engine_has_the_sql_its_pairs_are_written_in() {
        for engine in ENGINES {
            assert!(written_for(engine).is_some(), "{engine}");
            assert!(ENGINES_LISTED.contains(engine), "{engine}");
        }
        assert_eq!(written_for("mysql"), Some(sqleq::Dialect::MySql));
        assert_eq!(written_for("duckdb"), Some(sqleq::Dialect::Postgres));
        assert_eq!(written_for("sqlite"), Some(sqleq::Dialect::Sqlite));
        assert_eq!(written_for("oracle"), None);
    }

    #[test]
    fn the_default_output_sits_beside_the_corpus() {
        assert_eq!(default_out("runs/corpus.csv"), "runs/corpus.fuzz.json");
        assert_eq!(default_out("corpus"), "corpus.fuzz.json");
    }
}
