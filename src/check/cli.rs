// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The command line.

use clap::{Parser, ValueEnum};

use crate::check::suite;

const EPILOG: &str = "\
Each .sql file holds optional table/function declarations and exactly two statements to compare:
two SELECTs, or two DELETEs, UPDATEs or INSERTs. A .json input is an already-lowered plan, and
--corpus reads the rows of a CSV instead of files.

Exit codes:
  0    policy satisfied (see --expect)
  1    policy not satisfied (some case failed expectation), or an alarm in any mode: a proof and a
       counterexample on one pair
  2    usage / setup error (a missing tool, a bad flag)
  130  interrupted by Ctrl-C (143 by SIGTERM); every backend still running is killed first";

/// The catalog a case is lowered against when its own header names none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Catalog {
    /// The DDL's tables and columns only; a bare `$N` is refused.
    Declared,
    /// Everything inferred from the queries.
    Inferred,
    /// Tables and columns from the DDL, parameter types inferred.
    InferredSeeded,
}

impl Catalog {
    /// The name a `-- catalog:` header gives it.
    pub fn name(self) -> &'static str {
        match self {
            Catalog::Declared => "declared",
            Catalog::Inferred => "inferred",
            Catalog::InferredSeeded => "inferred-seeded",
        }
    }
}

/// The dialect a case is read in when its own header names none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Dialect {
    /// PostgreSQL 17.
    Postgres,
    /// MySQL 8.4 under its default sql_mode, strings compared by identity (utf8mb4_0900_bin).
    Mysql,
    /// SQLite 3.55.0 with foreign keys enforced, over rows of the kinds their columns declare.
    Sqlite,
}

impl Dialect {
    /// The dialect itself, as the frontend names it.
    pub fn get(self) -> crate::Dialect {
        match self {
            Dialect::Postgres => crate::Dialect::Postgres,
            Dialect::Mysql => crate::Dialect::MySql,
            Dialect::Sqlite => crate::Dialect::Sqlite,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Expect {
    /// Nonzero exit unless every case is provable -- for validating known-equivalent rewrite pairs
    /// in CI. Under --portfolio, unless every case's verdict is equivalent.
    Equivalent,
    /// Exit 0 whatever the cases say, unless a case is an alarm: a proof and a counterexample on one
    /// pair always exit 1.
    ReportOnly,
    /// Every case's header pins each axis's answer, and any movement fails (tests/pairs/README.md).
    Pinned,
}

/// What is made of the `ORDER BY` a query ends in (`--order`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Order {
    /// Two queries are equivalent when they return the same rows in the same order. Where one ends
    /// in an ORDER BY and the frontend does not show the two orders the same, a proof is of the
    /// rows alone, and every word that claims the pair equivalent ends in `-unordered`.
    Compare,
    /// Two queries are equivalent when they return the same rows, in any order: the comparison
    /// from before the order was read. No sort key is put into a plan.
    Ignore,
}

/// The semantics the cvc5 axis encodes under (`--cvc5-semantics`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Cvc5Semantics {
    /// SQL's own: a table is a bag of rows, and a row's multiplicity counts.
    Bags,
    /// An approximation under which duplicates collapse, which the solver finds far easier.
    Sets,
}

impl Cvc5Semantics {
    pub fn name(self) -> &'static str {
        match self {
            Cvc5Semantics::Bags => "bags",
            Cvc5Semantics::Sets => "sets",
        }
    }
}

/// A wall-clock budget in seconds, as `-t` and `--retry-timeout` take it: a positive number, or
/// `inf` for none. A budget too large for a deadline to be set is none as well. NaN, zero and a
/// negative number are usage errors: no case can run within them, and under --portfolio a NaN
/// deadline had passed before a case started, so every case came back `timeout` unrun.
fn seconds(text: &str) -> Result<f64, String> {
    let t: f64 = text.parse().map_err(|e| format!("{e}"))?;
    if t.is_nan() || t <= 0.0 {
        return Err("expected a positive number of seconds, or inf for no deadline".into());
    }
    Ok(t)
}

fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(8)
}

#[derive(Debug, Parser)]
#[command(
    name = "sqleq-check",
    about = "Batch SQL equivalence checking: run each pair past the axes asked for -- by default \
             the frontend and sqleq-solver -- and report or judge the answers.",
    after_help = EPILOG,
    infer_long_args = true
)]
pub struct Args {
    /// One or more .sql / .json files or directories (recursed). .json inputs are treated as
    /// pre-parsed plans and skip the frontend stage. A .sql and its sibling .json are
    /// de-duplicated.
    #[arg(value_name = "PATH", required_unless_present = "corpus", conflicts_with = "corpus")]
    pub paths: Vec<String>,

    /// A corpus CSV instead of PATHs: rows of `query A, query B, DDL`, no header line. Row N is case
    /// `pairNNNN`, named and read exactly as the frontend's, sqleq-fuzz's and sqleq-lean's corpus
    /// modes name and read it, and each row reaches every backend through that backend's own corpus
    /// code -- its DDL included, which the corpus reader takes leniently, statement by statement.
    #[arg(long, value_name = "FILE")]
    pub corpus: Option<String>,

    /// Run only the cases named in FILE, one name per line (corpus rows by `pairNNNN`, files by
    /// their display name). Applied after naming, so names never renumber.
    #[arg(long, value_name = "FILE")]
    pub only: Option<String>,

    /// The catalog every case is lowered against unless its own `-- catalog:` header names one
    /// (default: declared).
    #[arg(long, value_enum)]
    pub catalog: Option<Catalog>,

    /// The SQL every pair file is written in unless its own `-- dialect:` header names one
    /// (default: postgres). A pair read as MySQL is lowered by MySQL's rules and fuzzed on a MySQL
    /// server (SQLEQ_MYSQL_URL); one read as SQLite by SQLite's, over rows of the kinds their
    /// columns declare, and fuzzed on the SQLite 3.55.0 compiled into a sqleq-fuzz built with the
    /// `sqlite` feature. The Lean axis and the JVM fork read PostgreSQL only, and answer
    /// `unsupported`. Not with --expect pinned, where a pin's file names its own dialect, nor with
    /// --corpus, whose rows are read as PostgreSQL only.
    #[arg(long, value_enum)]
    pub dialect: Option<Dialect>,

    /// Read a pair file whose `-- dialect:` header names a dialect there is no reading of
    /// (spark, calcite, cockroach, tsql, standard) as this one. Without it such a pair is passed
    /// over, with a note. The answers are then about the text as this dialect reads it, which is
    /// not what its author wrote it for. Not with --expect pinned or --corpus.
    #[arg(long, value_enum, value_name = "DIALECT")]
    pub other_dialects_as: Option<Dialect>,

    /// Write each case to FILE as one JSON line the moment its last asked axis has answered: the
    /// same object `--json` holds, written as the run goes, so an interrupted run keeps what it had.
    /// FILE is started afresh unless --resume.
    #[arg(long, value_name = "FILE")]
    pub jsonl: Option<String>,

    /// With --jsonl: keep FILE, skip every case already in it, and append the rest.
    #[arg(long, requires = "jsonl")]
    pub resume: bool,

    /// Cap the QED prover's address space -- its z3 and cvc5 included -- at GIB, as `ulimit -v` does.
    #[arg(long, value_name = "GIB")]
    pub qed_mem_gib: Option<f64>,

    /// Cap each sqleq-solver driver's address space at GIB. A row it dies on is recorded as an
    /// error and the rest go on.
    #[arg(long, value_name = "GIB")]
    pub sqleq_solver_mem_gib: Option<f64>,

    /// Cap each sqleq-cvc5 process's address space at GIB. Its workers reserve a 512 MiB stack
    /// each, which the cap counts, so give it a few GiB at least. A case it dies on is an error.
    #[arg(long, value_name = "GIB")]
    pub cvc5_mem_gib: Option<f64>,

    /// The retry pass's own wall-clock budget per case, in seconds (default: --timeout): a second,
    /// longer tier for the cases the first one ran out of time or crashed on. Positive, or `inf`.
    #[arg(long, value_name = "S", value_parser = seconds)]
    pub retry_timeout: Option<f64>,

    /// The retry pass's QED_SMT_TIMEOUT, in ms (default: --smt-timeout).
    #[arg(long, value_name = "MS")]
    pub retry_smt_timeout: Option<u64>,

    /// Cases the retry pass runs at once (default: 1, serially, so a case starved under -j gets the
    /// machine to itself).
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub retry_jobs: usize,

    /// sqleq-solver drivers to run side by side, each over its share of the rows (default: 1). More
    /// is faster, but the per-row cap is load-sensitive: a row near it can decide differently with
    /// other drivers running, so one is the reproducible choice. Not used under --portfolio, which
    /// runs sqleq-solver per case.
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub sqleq_solver_jobs: usize,

    /// Take sqleq-frontend, sqleq-fuzz, sqleq-solver and sqleq-lean out of DIR -- every one of them,
    /// unless a flag names it -- instead of looking them up one by one.
    #[arg(long, value_name = "DIR")]
    pub bin_dir: Option<String>,

    /// With the Lean axis: have sqleq-lean also write FILE, what `tools/lean_replay.py` needs to
    /// re-run its proved pairs on Postgres. Not under --portfolio, which runs Lean per case.
    #[arg(long, value_name = "FILE")]
    pub lean_replay_plan: Option<String>,

    /// Parallel cases (default: min(8, ncpu)). Each case itself runs z3+cvc5, so avoid heavy
    /// oversubscription.
    #[arg(short = 'j', long, default_value_t = default_jobs())]
    pub jobs: usize,

    /// Per-case wall-clock timeout in seconds: positive, or `inf` for no deadline. Under
    /// --portfolio, the one deadline every backend on the case shares.
    #[arg(short = 't', long, default_value_t = 60.0, value_parser = seconds)]
    pub timeout: f64,

    /// Run every asked backend on each case at once, within the one --timeout, and report one
    /// combined verdict per case: equivalent, equivalent-gather, equivalent-gather-generated or
    /// equivalent-gather-computed (Lean's weaker claims), not-equivalent, alarm (a proof and a
    /// counterexample), timeout or undecided. Asks frontend, sqleq-solver and fuzz, and cvc5 when
    /// its binary (sqleq-cvc5) is found, unless --axes says otherwise; --qed adds the QED prover
    /// and --lean adds Lean. The verdict decides the exit code, and an alarm always fails the run.
    /// Not with --expect pinned or --sqlsolver-jvm.
    #[arg(long)]
    pub portfolio: bool,

    /// QED_SMT_TIMEOUT for each SMT request, in ms (default: prover's own default of 10000).
    #[arg(long, value_name = "MS")]
    pub smt_timeout: Option<u64>,

    /// Exit-code policy.
    #[arg(long, value_enum, default_value_t = Expect::Equivalent)]
    pub expect: Expect,

    /// What an ORDER BY that ends a query counts for. `compare`: the two queries must return
    /// their rows in the same order, so a pair proved to return the same rows whose two orders
    /// the frontend does not show the same is `provable-unordered` (`proved-unordered`,
    /// `equivalent-unordered`), which --expect equivalent fails. `ignore`: the rows alone are
    /// compared, and such a pair is `provable`. Not with --expect pinned: the pins are answers
    /// under `compare`.
    #[arg(long, value_enum, default_value_t = Order::Compare)]
    pub order: Order,

    /// Comma-separated axes to run: frontend, fuzz, qed, sqleq-solver, sqlsolver-jvm, cvc5,
    /// cvc5-bounded, lean
    /// (default: frontend,sqleq-solver). A prover axis brings in frontend; at most one SQLSolver
    /// per run. sqlsolver-rust is the old name of sqleq-solver.
    #[arg(long, value_name = "LIST")]
    pub axes: Option<String>,

    /// With --expect pinned: rewrite each case's `expect` lines for the axes that ran. Never pins
    /// an answer that contradicts the case's truth, nor a timeout.
    #[arg(long)]
    pub bless: bool,

    /// Path to sqleq-fuzz (else --bin-dir / $SQLEQ_FUZZ / PATH / the newer of this repo's
    /// target/{release,debug} builds).
    #[arg(long, value_name = "PATH")]
    pub fuzz_bin: Option<String>,

    /// The seed sqleq-fuzz draws its instances from. Another seed tries other instances, so it can
    /// refute a pair that seed 0 finds no counterexample for. Not with --expect pinned: the pins
    /// are answers at seed 0.
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub fuzz_seed: u64,

    /// Write full results as JSON.
    #[arg(long, value_name = "FILE")]
    pub json: Option<String>,

    /// Write results as CSV.
    #[arg(long, value_name = "FILE")]
    pub csv: Option<String>,

    /// Keep intermediate .json/.result under DIR (default: ephemeral temp dirs, cleaned up). Each
    /// case's directory under DIR is emptied before the case runs, so a re-run never reads the
    /// files a previous run left there.
    #[arg(long, value_name = "DIR")]
    pub keep: Option<String>,

    /// Don't re-run transient failures (panic/timeout/error) serially at the end. By default they
    /// are retried once with no contention, so a heavy case starved under -j isn't misreported as
    /// a failure.
    #[arg(long)]
    pub no_retry: bool,

    /// Print each case as it finishes (not under --expect pinned, which prints a table of pins).
    #[arg(short, long)]
    pub verbose: bool,

    /// Only print the final summary.
    #[arg(short, long)]
    pub quiet: bool,

    /// Disable ANSI color.
    #[arg(long)]
    pub no_color: bool,

    /// Path to sqleq-frontend (else --bin-dir / $SQLEQ_FRONTEND / PATH / the newer of this repo's
    /// target/{release,debug} builds).
    #[arg(long, value_name = "PATH")]
    pub frontend: Option<String>,

    /// Path to qed-prover (else $QED_PROVER / PATH / the newest Nix-wrapped build).
    #[arg(long, value_name = "PATH")]
    pub prover: Option<String>,

    /// Ask sqleq-solver, this repo's prover, about every case that lowered. It is the default prover,
    /// asked unless --axes leaves it out, so the flag only matters beside an --axes list. Its NEQ is
    /// never a refutation. See docs/SQLSOLVER.md.
    #[arg(long, conflicts_with = "sqlsolver_jvm")]
    pub sqleq_solver: bool,

    /// Also ask the QED prover about every case that lowered, over the same Input JSON
    /// sqleq-solver gets: a second opinion, asked only on request. Under --portfolio its proof
    /// decides a verdict like any prover's. Outside --portfolio and --expect pinned it never changes
    /// the exit code while sqleq-solver is asked, unless its proof meets a fuzz counterexample (an
    /// alarm); with --axes leaving sqleq-solver out, the policy reads QED instead.
    #[arg(long)]
    pub qed: bool,

    /// The sqleq-solver binary, whenever a run asks it (else --bin-dir / $SQLEQ_SOLVER_BIN / PATH /
    /// the newer of this repo's target/{release,debug} builds).
    #[arg(long, value_name = "PATH")]
    pub sqleq_solver_bin: Option<String>,

    /// Ask the original SQLSolver in sqleq-solver's place, as a JVM fork through
    /// tools/sqlsolver/IrDriver: sqleq-solver's backup cross-check, and deprecated. Same jobs, same
    /// result rows, same buckets; needs a JDK and the fork tree. It never decides --expect
    /// equivalent (it has known false proofs): with it, ask --qed for that policy, or use --expect
    /// report-only or pinned. Not with --sqleq-solver or --portfolio.
    #[arg(long)]
    pub sqlsolver_jvm: bool,

    /// With --sqlsolver-jvm: the SQLSolver fork to run (else $SQLEQ_SQLSOLVER; one of the two is
    /// required). Its exploded dependency directory comes from $SQLEQ_SQLSOLVER_DEPS.
    #[arg(long, value_name = "DIR")]
    pub sqlsolver_tree: Option<String>,

    /// Also ask cvc5 (sqleq-cvc5) about every case that lowered: the same Input JSON, encoded as
    /// an SMT problem over cvc5's bags (or sets) of tuples. Its `proved` is a proof under that
    /// encoding and its `model` a database on which the two encodings differ: a refutation of the
    /// plan, which is an alarm against a proof over the same plan but decides no verdict on its
    /// own, since the plan lacks the constraints the frontend does not carry. Under --portfolio
    /// its proof decides a verdict like any prover's, and it is asked by default when the binary
    /// is found; outside --portfolio it is a second opinion, and an alarm against a refutation.
    /// The same as adding `cvc5` to --axes. See docs/CVC5.md.
    #[arg(long)]
    pub cvc5: bool,

    /// The sqleq-cvc5 binary, whenever a run asks it (else --bin-dir / $SQLEQ_CVC5_BIN / PATH / the
    /// newer of this repo's target/{release,debug} builds).
    #[arg(long, value_name = "PATH")]
    pub cvc5_bin: Option<String>,

    /// The semantics sqleq-cvc5 encodes under (default: bags, SQL's own; sets is an approximation
    /// the solver finds far easier).
    #[arg(long, value_enum, default_value_t = Cvc5Semantics::Bags)]
    pub cvc5_semantics: Cvc5Semantics,

    /// A further cvc5 option for sqleq-cvc5, as NAME=VALUE (`bags-deq-decompose=false`, say); may be
    /// repeated.
    #[arg(long, value_name = "NAME=VALUE")]
    pub cvc5_opt: Vec<String>,

    /// Per-case time limit for the cvc5 axis, in ms (default: --timeout). cvc5 is given it as its
    /// own limit, and the driver ends a case that has no answer a moment after it whether or not
    /// cvc5 stops, with the process killed at the case's deadline as the backstop. Under
    /// --portfolio it is also capped by what is left of the case's deadline. It caps cvc5-bounded
    /// too.
    #[arg(long, value_name = "MS")]
    pub cvc5_timeout: Option<u64>,

    /// Also ask cvc5 for a small database on which the two queries differ: sqleq-cvc5 --bound,
    /// every table a bag of at most --cvc5-bound symbolic rows, tried from 0 rows up. Its `model`
    /// is the cvc5 axis's, a refutation of the plan; `no-model` (none that small) is no proof. It
    /// shares --cvc5-bin, --cvc5-opt, --cvc5-timeout and --cvc5-mem-gib, and always encodes under
    /// bags. The same as adding `cvc5-bounded` to --axes. See docs/CVC5.md.
    #[arg(long)]
    pub cvc5_bounded: bool,

    /// The most rows a table the queries read holds under cvc5-bounded. Under --expect pinned a pair whose header
    /// has a `cvc5-bound:` line is asked at that bound instead, the one its pin was blessed at, and
    /// --bless writes the line beside the pin.
    #[arg(long, value_name = "N", default_value_t = crate::check::axes::cvc5::DEFAULT_BOUND, value_parser = clap::value_parser!(u32).range(1..))]
    pub cvc5_bound: u32,

    /// Also run the Lean axis (sqleq-lean) over the .sql cases and corpus rows: INSERT ... VALUES
    /// vs INSERT ... SELECT * FROM unnest(..) pairs, proved under the gather rule. The same as
    /// adding `lean` to --axes; outside --expect pinned it never changes the exit code, and under
    /// --portfolio its proof is a gather verdict, not `equivalent`.
    #[arg(long)]
    pub lean: bool,

    /// Path to sqleq-lean (else --bin-dir / $SQLEQ_LEAN / this repo's target/release, then
    /// target/debug). Given but not an executable, it falls through to $SQLEQ_LEAN and the builds,
    /// skipping --bin-dir.
    #[arg(long, value_name = "PATH")]
    pub lean_bin: Option<String>,

    /// Per-row cap for the SQLSolver axis (sqleq-solver, or the fork with --sqlsolver-jvm), in ms
    /// (default: --timeout): a budget for each row, not a share of one. Under --portfolio it is
    /// also capped by what is left of the case's deadline.
    #[arg(long, value_name = "MS")]
    pub sqleq_solver_timeout: Option<u64>,
}

/// Which SQLSolver the flags name: `sqleq-solver`, `jvm` for the JVM fork, or `None`.
pub fn sqlsolver_flag(args: &Args) -> Option<&'static str> {
    if args.sqlsolver_jvm {
        Some("jvm")
    } else if args.sqleq_solver {
        Some("sqleq-solver")
    } else {
        None
    }
}

/// What `--portfolio` asks when `--axes` names nothing: the backends a build of this crate's
/// default features has. The QED prover is asked on request (`--qed`), and cvc5 joins these when
/// its binary is found ([`default_portfolio`], [`with_cvc5`]).
pub const PORTFOLIO_DEFAULT: [&str; 3] = ["frontend", "sqleq-solver", "fuzz"];

/// Whether the run is a portfolio whose backends the flags left to the default: the one case in
/// which cvc5 is asked because it is there, not because it was named.
pub fn default_portfolio(args: &Args) -> bool {
    args.portfolio && args.axes.is_none()
}

/// `axes` with cvc5 among them, in canonical order.
pub fn with_cvc5(axes: &[&'static str]) -> Vec<&'static str> {
    suite::AXES.iter().copied().filter(|a| *a == "cvc5" || axes.contains(a)).collect()
}

/// The axes this run asks, in canonical order. By default the frontend and sqleq-solver, the
/// prover, or the JVM fork in its place with `--sqlsolver-jvm`; `--portfolio` asks the frontend,
/// sqleq-solver and sqleq-fuzz ([`PORTFOLIO_DEFAULT`]), and cvc5 beside them when `sqleq-cvc5` is
/// found, which is the caller's to look up. `--sqleq-solver` and `--sqlsolver-jvm` add the
/// SQLSolver axis they name, `--qed` adds the QED prover, and `sqlsolver-rust`, sqleq-solver's axis
/// before it was renamed, still names it. A prover is handed the frontend's plan, so asking one asks
/// the frontend.
pub fn resolve_axes(args: &Args) -> Result<Vec<&'static str>, String> {
    let mut axes: Vec<String> = match &args.axes {
        None if args.portfolio => PORTFOLIO_DEFAULT.map(String::from).to_vec(),
        None => vec!["frontend".into(), if args.sqlsolver_jvm { "sqlsolver-jvm" } else { "sqleq-solver" }.into()],
        Some(list) => {
            let named: Vec<String> = list
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(|a| suite::canonical_axis(a).to_string())
                .collect();
            let mut unknown: Vec<&String> = named.iter().filter(|a| !suite::AXES.contains(&a.as_str())).collect();
            unknown.sort();
            unknown.dedup();
            if !unknown.is_empty() {
                let unknown: Vec<&str> = unknown.iter().map(|s| s.as_str()).collect();
                return Err(format!(
                    "error: unknown axis {} (one of {})",
                    unknown.join(", "),
                    suite::AXES.join(", ")
                ));
            }
            named
        }
    };
    if let Some(solver) = sqlsolver_flag(args) {
        axes.push(if solver == "sqleq-solver" { "sqleq-solver".into() } else { "sqlsolver-jvm".into() });
    }
    if args.qed {
        axes.push("qed".into());
    }
    if args.cvc5 {
        axes.push("cvc5".into());
    }
    if args.cvc5_bounded {
        axes.push("cvc5-bounded".into());
    }
    if args.lean {
        axes.push("lean".into());
    }
    if axes.iter().any(|a| suite::PROVERS.contains(&a.as_str())) {
        axes.push("frontend".into());
    }
    let has = |a: &str| axes.iter().any(|x| x == a);
    if has("sqleq-solver") && has("sqlsolver-jvm") {
        return Err("error: one SQLSolver per run; --bless only touches the axes that ran, so two runs combine."
            .to_string());
    }
    if axes.is_empty() {
        return Err("error: --axes names no axis".to_string());
    }
    Ok(suite::AXES.iter().copied().filter(|a| has(a)).collect())
}

/// The prover whose verdict `--expect equivalent` reads outside `--portfolio`: sqleq-solver when
/// the run asks it, else the QED prover when asked, else none. The JVM fork never is: it has known
/// false proofs. Any other prover the run asks is a second opinion, reported beside it.
pub fn primary_prover(axes: &[&str]) -> Option<&'static str> {
    ["sqleq-solver", "qed"].into_iter().find(|p| axes.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(["sqleq-check", "x.sql"].iter().chain(argv))
    }

    fn asks(argv: &[&str]) -> Option<&'static str> {
        sqlsolver_flag(&parse(argv).unwrap())
    }

    #[test]
    fn nothing_is_asked_by_default() {
        assert_eq!(asks(&[]), None);
    }

    #[test]
    fn each_switch_asks_its_prover() {
        assert_eq!(asks(&["--sqleq-solver"]), Some("sqleq-solver"));
        assert_eq!(asks(&["--sqlsolver-jvm"]), Some("jvm"));
    }

    #[test]
    fn the_two_switches_together_are_a_usage_error() {
        let e = parse(&["--sqleq-solver", "--sqlsolver-jvm"]).unwrap_err();
        assert_eq!(e.exit_code(), 2);
    }

    #[test]
    fn sqleq_solver_is_the_default_prover() {
        let axes = |argv: &[&str]| resolve_axes(&parse(argv).unwrap()).unwrap();
        assert_eq!(axes(&[]), ["frontend", "sqleq-solver"]);
        // `--qed` adds the QED prover beside it; an explicit list keeps what it names.
        assert_eq!(axes(&["--qed"]), ["frontend", "qed", "sqleq-solver"]);
        assert_eq!(axes(&["--axes", "frontend,qed"]), ["frontend", "qed"]);
        assert_eq!(axes(&["--axes", "fuzz", "--qed"]), ["frontend", "fuzz", "qed"]);
    }

    #[test]
    fn the_policy_reads_sqleq_solver_else_qed_never_the_fork() {
        assert_eq!(primary_prover(&["frontend", "sqleq-solver"]), Some("sqleq-solver"));
        assert_eq!(primary_prover(&["frontend", "qed", "sqleq-solver"]), Some("sqleq-solver"));
        assert_eq!(primary_prover(&["frontend", "qed"]), Some("qed"));
        assert_eq!(primary_prover(&["frontend", "qed", "sqlsolver-jvm"]), Some("qed"));
        assert_eq!(primary_prover(&["frontend", "sqlsolver-jvm"]), None);
        assert_eq!(primary_prover(&["fuzz"]), None);
    }

    #[test]
    fn the_switches_and_the_old_axis_name_choose_the_axis() {
        let axes = |argv: &[&str]| resolve_axes(&parse(argv).unwrap());
        assert_eq!(axes(&["--sqleq-solver"]).unwrap(), ["frontend", "sqleq-solver"]);
        // The fork takes sqleq-solver's place: one SQLSolver per run.
        assert_eq!(axes(&["--sqlsolver-jvm"]).unwrap(), ["frontend", "sqlsolver-jvm"]);
        assert_eq!(axes(&["--sqlsolver-jvm", "--qed"]).unwrap(), ["frontend", "qed", "sqlsolver-jvm"]);
        assert_eq!(axes(&["--axes", "sqlsolver-rust"]).unwrap(), ["frontend", "sqleq-solver"]);
        assert!(axes(&["--axes", "sqleq-solver", "--sqlsolver-jvm"]).is_err());
        assert!(axes(&["--axes", "frontend,qd"]).unwrap_err().contains("unknown axis qd"));
        assert_eq!(axes(&["--axes", "fuzz", "--lean"]).unwrap(), ["fuzz", "lean"]);
        assert_eq!(axes(&["--cvc5"]).unwrap(), ["frontend", "sqleq-solver", "cvc5"]);
        assert_eq!(axes(&["--axes", "cvc5"]).unwrap(), ["frontend", "cvc5"], "a prover brings in the frontend");
        assert_eq!(axes(&["--axes", "cvc5,sqleq-solver"]).unwrap(), ["frontend", "sqleq-solver", "cvc5"]);
        assert_eq!(axes(&["--cvc5-bounded"]).unwrap(), ["frontend", "sqleq-solver", "cvc5-bounded"]);
        assert_eq!(axes(&["--axes", "cvc5-bounded"]).unwrap(), ["frontend", "cvc5-bounded"], "it reads the plan too");
    }

    #[test]
    fn a_portfolio_asks_every_light_backend_by_default() {
        let axes = |argv: &[&str]| resolve_axes(&parse(argv).unwrap()).unwrap();
        assert_eq!(axes(&["--portfolio"]), ["frontend", "fuzz", "sqleq-solver"]);
        assert_eq!(axes(&["--portfolio", "--lean"]), ["frontend", "fuzz", "sqleq-solver", "lean"]);
        // The QED prover is asked on request.
        assert_eq!(axes(&["--portfolio", "--qed"]), ["frontend", "fuzz", "qed", "sqleq-solver"]);
        assert_eq!(axes(&["--portfolio", "--axes", "qed,fuzz"]), ["frontend", "fuzz", "qed"]);
    }

    #[test]
    fn cvc5_joins_a_portfolio_whose_backends_were_left_to_the_default() {
        let args = |argv: &[&str]| parse(argv).unwrap();
        assert!(default_portfolio(&args(&["--portfolio"])));
        assert!(default_portfolio(&args(&["--portfolio", "--lean", "--qed"])), "a flag that adds an axis names no list");
        assert!(!default_portfolio(&args(&["--portfolio", "--axes", "frontend,sqleq-solver,fuzz"])), "a list is exact");
        assert!(!default_portfolio(&args(&[])), "outside a portfolio cvc5 is asked by name");
        // In canonical order, and once.
        assert_eq!(with_cvc5(&["frontend", "fuzz", "sqleq-solver", "lean"]), ["frontend", "fuzz", "sqleq-solver", "cvc5", "lean"]);
        assert_eq!(with_cvc5(&["frontend", "sqleq-solver", "cvc5"]), ["frontend", "sqleq-solver", "cvc5"]);
    }

    #[test]
    fn long_options_may_be_abbreviated_while_unambiguous() {
        assert!(parse(&["--no-ret"]).unwrap().no_retry);
        assert_eq!(parse(&["--exp", "report-only"]).unwrap().expect, Expect::ReportOnly);
        assert!(parse(&["--sqleq-solver"]).unwrap().sqleq_solver, "an exact name wins over its longer siblings");
    }

    #[test]
    fn values_are_typed() {
        assert_eq!(parse(&["-j3", "-t", "2.5"]).map(|a| (a.jobs, a.timeout)).unwrap(), (3, 2.5));
        assert_eq!(parse(&["--jobs", "x"]).unwrap_err().exit_code(), 2);
        assert_eq!(parse(&["--expect", "maybe"]).unwrap_err().exit_code(), 2);
    }
}
