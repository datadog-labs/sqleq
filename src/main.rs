// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! CLI: `sqleq-frontend [--infer|--infer-seeded] <input.sql> [out.json]` — lower a SQL pair to the
//! prover's `Input` JSON.
//!
//! This is the binary `sqleq-check` runs for its `frontend` axis, and the one it hands the provers'
//! input from. To check pairs end to end, run `sqleq-check`; this is for driving the lowering
//! alone.
//!
//! Writes the JSON to `out.json` (default: the input path with a `.fe.json` extension) and prints
//! that path on success. On any lowering error it prints the reason to stderr and exits non-zero —
//! the frontend never emits partial/best-effort IR. When the two sides of a refused pair normalize
//! to one query, the line [`sqleq::REFLEXIVE_NOTE`] comes first, so the refusal is still
//! the last line a caller reads.
//!
//! By default the schema is read from the input's `CREATE TABLE`s. The two flags turn type inference
//! on instead; see [`sqleq::CatalogSource`] for what each decides, and note that they also
//! enable the cast rules and the `DECLARE` synthesis, which are not separable from it.
//!
//! A pair file may say which of the three it is to be lowered against, in a `-- catalog:` line of
//! the comment block it opens with (`declared`, `inferred`, `inferred-seeded`), and then it is
//! lowered against that one with no flag: the plan is the one `sqleq-check` has of the same file.
//! The flags are for a file with no such line. A flag for another catalog than the line names is a
//! usage error, exit 2, and so is a line that names none of the three
//! ([`sqleq::check::inputs::single_file_catalog`]).
//!
//! `--ddl <file>` reads the schema from raw Postgres DDL instead. The input then holds the pair: a
//! `CREATE TABLE` in it of a table the schema file declares is passed over, and any other statement
//! before the pair's two refuses the pair, since the reader does not read it. It composes with the
//! inference flags.
//!
//! A pair is read in the dialect its file says it is written in: a `-- dialect: mysql` line in the
//! comment block the file opens with reads it as MySQL 8.4 does, as far as [`sqleq::mysql`] says,
//! `-- dialect: sqlite` as SQLite 3.55 does over typed rows, as far as [`sqleq::sqlite`] says, and
//! a file with no such line is PostgreSQL's. `--dialect <name>` says the same of a file that has
//! no header; against a header that names another dialect it is a usage error, exit 2, and so is
//! a header that names a dialect there is no reading of (`spark`, say) without a `--dialect` to
//! read it as ([`sqleq::check::inputs::single_file`]). The MySQL and SQLite dialects read their
//! schema from the input's `CREATE TABLE`s only, so they go with none of the flags above.
//!
//! `--order ignore` lowers each pair as its rows alone: where two queries sort by values they do
//! not return, the plan does not carry those values ([`sqleq::rows_alone`]). `--order compare` is
//! the default. It goes with every mode that lowers.
//!
//! `--csv <corpus.csv> -o <dir>` is the batch form: every row of the corpus is lowered directly,
//! reading its DDL out of the row, and no `.sql` intermediate is written. `--report <report.json>`
//! adds every row's outcome and the refusal histogram; `--limit N` stops after the first N rows.
//! See [`sqleq::corpus`].
//!
//! `--sqlsolver --ir <input.json>` is the only mode whose input is an `Input` rather than SQL: it
//! packages an *already lowered* plan as one job for `sqleq-solver`, deriving the DDL from the
//! plan's own `schemas`. The job is named by
//! `--name <id>` (default: the file stem) and written to `-o <job.jsonl>` (default: stdout). It
//! lowers nothing — deliberately, so that `sqleq-check` can hand the SQLSolver axis the very bytes
//! every other axis reads, with no second lowering between them. See
//! [`sqleq::sqlsolver::ir_job_from_input`].

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sqleq::{corpus, ByDialect, CatalogSource, Dialect};

const USAGE: &str = "usage: sqleq-frontend [--infer|--infer-seeded] [--ddl <schema.sql>] [--order compare|ignore] [--gather] <input.sql> [out.json]
       sqleq-frontend [--dialect postgres|mysql|sqlite] [--order compare|ignore] <input.sql> [out.json]
       sqleq-frontend [--infer|--infer-seeded] [--order compare|ignore] [--gather] --csv <corpus.csv> -o <dir> [--report <report.json>] [--limit N]
       sqleq-frontend --sqlsolver --ir <input.json> [--name <id>] [-o <job.jsonl>]

Lowers a SQL pair to prover input. To check pairs end to end, run sqleq-check.

--gather also lowers an INSERT ... VALUES against an INSERT over unnest of parameters, which is
refused without it: under the gather rule, with each array bound to a column of the VALUES rows.
The plan then says \"binding\": \"gather\", and a proof of it is not a proof of the pair with $N
bound alike. Only for a caller that reads that field.

The pair is read in the dialect its `-- dialect: <name>` header names, PostgreSQL without one.
--dialect is for a file that has no header: against a header that names another it is an error.

It is lowered against the catalog its `-- catalog: <name>` header names (declared, inferred or
inferred-seeded), the declared one without one. --infer and --infer-seeded are for a file that
has no such header: against a header that names another catalog they are an error.";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Before anything is parsed as a path, or `--help` is read as an input file and reported as
    // missing -- the worst answer of the three this binary can give to someone new to it.
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let sqlsolver = args.iter().any(|a| a == "--sqlsolver");
    args.retain(|a| a != "--sqlsolver");
    // Only meaningful with `--sqlsolver`; see [`sqleq::sqlsolver::ir_job_from_input`].
    let ir = args.iter().any(|a| a == "--ir");
    args.retain(|a| a != "--ir");
    // The catalog the command line asks for, where it asks. A pair file has its own word on that
    // (`-- catalog:`), which is read once the file is; a corpus has none.
    let mut asked: Option<(&str, CatalogSource)> = None;
    for (flag, mode) in [
        ("--infer", CatalogSource::Inferred),
        ("--infer-seeded", CatalogSource::InferredSeeded),
    ] {
        if args.iter().any(|a| a == flag) {
            asked = Some((flag, mode));
            args.retain(|a| a != flag);
        }
    }
    // `--gather`: a pair of the gather rule's shape is lowered under the rule, until `main` returns.
    let _gathering = match args.iter().position(|a| a == "--gather") {
        Some(i) => {
            args.remove(i);
            Some(sqleq::gathering())
        }
        None => None,
    };
    let mut opt = |name: &str| match args.iter().position(|a| a == name) {
        Some(i) if i + 1 < args.len() => {
            let v = args.remove(i + 1);
            args.remove(i);
            Some(v)
        }
        Some(_) => {
            eprintln!("{name} needs a value");
            std::process::exit(2);
        }
        None => None,
    };
    // What the command line says the pair is written in, where it says. The file has its own word
    // on that, which is read once the file is.
    let given: Option<(String, Dialect)> = match opt("--dialect") {
        None => None,
        Some(name) => match Dialect::parse(&name) {
            Some(d) => Some((name, d)),
            None => {
                eprintln!("--dialect {name}: not one of {}", Dialect::NAMES.join(", "));
                return ExitCode::from(2);
            }
        },
    };
    // `--order ignore`: every plan below is of its pair's rows alone, until `main` returns.
    let _rows_alone = match opt("--order").as_deref() {
        None | Some("compare") => None,
        Some("ignore") => Some(sqleq::rows_alone()),
        Some(other) => {
            eprintln!("--order {other}: not one of compare, ignore");
            return ExitCode::from(2);
        }
    };
    let ddl_path = opt("--ddl");
    let csv_path = opt("--csv");
    let outdir = opt("-o").or_else(|| opt("--outdir"));
    let report = opt("--report");
    let limit = opt("--limit").and_then(|s| s.parse::<usize>().ok());
    let name_override = opt("--name");

    if ir && !sqlsolver {
        eprintln!("--ir is only meaningful with --sqlsolver");
        return ExitCode::from(2);
    }
    // The MySQL and SQLite dialects read one pair file, with its own CREATE TABLEs: `--ddl` is
    // Postgres DDL, the corpus is Postgres's, and a plan already lowered has its dialect in it.
    let declared_only = |d: Dialect| d.pick(ByDialect { postgres: false, mysql: true, sqlite: true });
    if let Some((_, d)) = given.as_ref().filter(|(_, d)| declared_only(*d)) {
        if ddl_path.is_some() || csv_path.is_some() || sqlsolver {
            eprintln!("--dialect {} reads a pair file: it does not go with --ddl, --csv or --sqlsolver", d.name());
            return ExitCode::from(2);
        }
    }
    // The one SQLSolver-axis mode: package one already-lowered plan. It has no corpus form, because
    // the plan it packages is one a caller has already lowered.
    if sqlsolver {
        if !ir || csv_path.is_some() || args.is_empty() {
            eprintln!("--sqlsolver needs --ir <input.json>");
            return ExitCode::from(2);
        }
        return run_ir_job(Path::new(&args[0]), name_override.as_deref(), outdir.as_deref());
    }

    if let Some(csv) = csv_path {
        // A corpus row has no header: the flag alone says what the rows are lowered against.
        let source = asked.map_or(CatalogSource::Declared, |(_, c)| c);
        return run_csv(Path::new(&csv), outdir.as_deref(), report.as_deref(), limit, source);
    }

    if args.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let path = &args[0];
    let out = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| format!("{}.fe.json", path.trim_end_matches(".sql")));

    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::FAILURE;
        }
    };

    // The pair's dialect: its header's, then `--dialect`'s, then PostgreSQL. Read here and not from
    // the option alone, so that the plan of a file headed `-- dialect: sqlite` is a SQLite plan
    // whoever runs this binary on it, and never a PostgreSQL plan a prover then proves.
    let flag = given.as_ref().map(|(name, d)| (name.as_str(), *d));
    let dialect = match sqleq::check::inputs::single_file(&src, Path::new(path), "--dialect", flag, Dialect::Postgres) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    // The pair's catalog: its header's, then the flag's, then the declared one. `sqleq-check` reads
    // the same line and runs this binary with the flag it names, so the plan written for a file by
    // hand is the plan `sqleq-check` judges, and a `$N` pair that says how it is to be read is read.
    // With `--ddl` too: the header is the pair file's, whichever file the tables come from.
    let source = match sqleq::check::inputs::single_file_catalog(&src, Path::new(path), asked) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    // The same refusal as `--dialect mysql --ddl`, for a dialect the header named.
    if declared_only(dialect) && ddl_path.is_some() {
        eprintln!(
            "{path}: a pair written in {} is read with its own CREATE TABLEs: it does not go with --ddl",
            dialect.name()
        );
        return ExitCode::from(2);
    }

    let ddl = match ddl_path.as_deref().map(std::fs::read_to_string) {
        Some(Ok(d)) => Some(d),
        Some(Err(e)) => {
            eprintln!("cannot read {}: {e}", ddl_path.unwrap());
            return ExitCode::FAILURE;
        }
        None => None,
    };

    let lowered = match &ddl {
        Some(d) => sqleq::lower_with_ddl(&src, d, source),
        None => sqleq::lower_with_dialect(&src, source, dialect),
    };
    match lowered {
        Ok(input) => {
            let json = serde_json::to_string_pretty(&input).expect("serialize");
            if let Err(e) = std::fs::write(&out, json) {
                eprintln!("cannot write {out}: {e}");
                return ExitCode::FAILURE;
            }
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            // The corpus mode gives such a row a status of its own; a single pair says it here,
            // ahead of the refusal, so the refusal is still the line a caller classifies. Only of a
            // pair in Postgres: the question is asked of the text as Postgres reads it.
            // Beside the functions a DDL of its own creates: a pair file's are in the pair file.
            let _functions = ddl.as_deref().map(sqleq::beside_ddl);
            if dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: false }) && sqleq::reflexive(&src) {
                eprintln!("{}", sqleq::REFLEXIVE_NOTE);
                // And where the two sides are one query but for an `ORDER BY` each ends in, which
                // the comparison leaves out, whether the two order their rows alike.
                if let Some(note) = sqleq::reflexive_order(&src).and_then(sqleq::Order::note) {
                    eprintln!("{note}");
                }
            }
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Package one already-lowered `Input` JSON as a bridge job for the SQLSolver axis.
///
/// The only mode that reads an `Input` instead of SQL, and the asymmetry is the point: the caller
/// has already lowered this case and fed the JSON to our own prover, so lowering it again here
/// would put a second frontend pass between the two axes and let them drift. `sqleq-solver` gets
/// the same bytes, plus the MySQL DDL those bytes imply.
///
/// A plan that cannot be bridged is refused with a reason on stderr and a non-zero exit, not
/// written as an `ir: null` job: a caller that named one file wants to be told.
fn run_ir_job(path: &Path, name: Option<&str>, out: Option<&str>) -> ExitCode {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let ir: serde_json::Value = match serde_json::from_str(&src) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{} is not an Input JSON: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    // A plan file with no `queries` is not an `Input`, and the bridge's tier 0 would read the
    // absence as "two identical trees" -- an EQ out of thin air. Cheaper to refuse here.
    if ir["queries"].as_array().is_none_or(|q| q.len() != 2) {
        eprintln!("{}: expected an Input with exactly two `queries`", path.display());
        return ExitCode::from(2);
    }
    let name = name
        .map(str::to_string)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "case".to_string());
    let job = sqleq::sqlsolver::ir_job_from_input(name, ir);
    if let Some(r) = &job.refusal {
        eprintln!("{r}");
        return ExitCode::FAILURE;
    }
    let line = format!("{}\n", job.to_json());
    match out {
        Some(out) => {
            if let Err(e) = std::fs::write(out, line) {
                eprintln!("cannot write {out}: {e}");
                return ExitCode::FAILURE;
            }
            println!("{out}");
        }
        None => print!("{line}"),
    }
    ExitCode::SUCCESS
}

/// Lower a whole corpus CSV. Exits 0 whatever the emit rate: refusals are the measurement here, not
/// a failure, and the report is where they are counted.
fn run_csv(
    csv: &Path,
    outdir: Option<&str>,
    report: Option<&str>,
    limit: Option<usize>,
    source: CatalogSource,
) -> ExitCode {
    let Some(outdir) = outdir else {
        eprintln!("--csv needs -o <dir>");
        return ExitCode::from(2);
    };
    let outdir = PathBuf::from(outdir);
    if let Err(e) = std::fs::create_dir_all(&outdir) {
        eprintln!("cannot create {}: {e}", outdir.display());
        return ExitCode::FAILURE;
    }
    let mut rows = match corpus::read(csv) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(n) = limit {
        rows.truncate(n);
    }

    let mut emitted = 0usize;
    let mut reflexive = 0usize;
    let mut detail = Vec::with_capacity(rows.len());
    let mut kinds: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
    for row in &rows {
        let outcome = corpus::lower(row, source);
        // Only on the refusal path: a row that lowers is already reported by its IR, and asking the
        // question of the rows that do would be work for an answer nothing reads.
        let refl = outcome.is_err() && corpus::reflexive(row);
        reflexive += usize::from(refl);
        let order = match &outcome {
            Ok(input) => sqleq::Order::of_plan(input),
            Err(_) if refl => corpus::reflexive_order(row),
            Err(_) => None,
        };
        detail.push(corpus::record(row, &outcome, refl, order));
        match &outcome {
            Ok(input) => {
                let path = outdir.join(format!("{}.json", row.name()));
                let json = serde_json::to_string_pretty(input).expect("serialize");
                if let Err(e) = std::fs::write(&path, json) {
                    eprintln!("cannot write {}: {e}", path.display());
                    return ExitCode::FAILURE;
                }
                emitted += 1;
            }
            Err(e) => {
                *kinds.entry(corpus::kind(e)).or_default() += 1;
                *reasons.entry(generalize(&e.to_string())).or_default() += 1;
            }
        }
    }

    println!("rows processed : {}", rows.len());
    println!("cases emitted  : {emitted}  -> {}", outdir.display());
    println!("refused        : {}", rows.len() - emitted);
    // Counted inside `refused`, not beside it: the histogram below is still the first-failure
    // histogram it always was, and these rows still have the construct that stopped them. What
    // changed is that they no longer need it lowered.
    println!("  of which settled by reflexivity: {reflexive}");
    for (k, n) in &kinds {
        println!("  {n:>5}  {k}");
    }
    println!("\ntop refusal reasons:");
    let mut top: Vec<_> = reasons.iter().collect();
    top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (reason, n) in top.iter().take(25) {
        println!("  {n:>5}  {reason}");
    }

    if let Some(path) = report {
        let out = serde_json::json!({
            "total": rows.len(),
            "emitted": emitted,
            "reflexive": reflexive,
            "kinds": kinds,
            "reasons": reasons,
            "detail": detail,
        });
        if let Err(e) = std::fs::write(path, serde_json::to_string_pretty(&out).expect("serialize"))
        {
            eprintln!("cannot write {path}: {e}");
            return ExitCode::FAILURE;
        }
        println!("\nwrote {path}");
    }
    ExitCode::SUCCESS
}

/// Collapse the identifiers out of a refusal message so it can be counted as a bucket: `unknown
/// table "items"` and `unknown table "vendors"` are one reason, not two.
fn generalize(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    let mut in_quotes = false;
    let mut last_digit = false;
    for c in msg.chars() {
        match c {
            '"' | '\'' | '`' => {
                if !in_quotes {
                    out.push('X');
                }
                in_quotes = !in_quotes;
                last_digit = false;
            }
            _ if in_quotes => {}
            '0'..='9' => {
                if !last_digit {
                    out.push('N');
                }
                last_digit = true;
            }
            _ => {
                out.push(c);
                last_digit = false;
            }
        }
    }
    out
}
