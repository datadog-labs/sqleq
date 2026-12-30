// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Stand-ins for the backend binaries, as `/bin/sh` scripts, and a pair-file builder.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::RwLock;

/// Writing a script and running one exclude each other within this test process. A process forked
/// by another test thread while a script is open for writing holds that file open until it execs,
/// and running the script in that window fails with `ETXTBSY` ("Text file busy"). Writers take it
/// exclusively, spawners shared.
static EXEC: RwLock<()> = RwLock::new(());

/// Run `f`, which starts subprocesses, while no stand-in is being written.
pub fn spawning<T>(f: impl FnOnce() -> T) -> T {
    let _shared = EXEC.read().unwrap_or_else(|e| e.into_inner());
    f()
}

pub const LICENCE: &str = "-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.
";
pub const SQL: &str =
    "create table \"t\" (\"a\" INTEGER);\nSELECT \"a\" FROM \"t\";\nSELECT \"a\" FROM \"t\" WHERE \"a\" = 1;\n";

pub const NEQ_OK: [&str; 3] = ["-- truth: not-equivalent", "-- origin: a test", "-- witness: t = {(0)}"];
pub const EQ_OK: [&str; 3] = ["-- truth: equivalent", "-- origin: a test", "-- argument: because"];
/// The same rows, and two lists: what a `-unordered` proof is evidence for.
pub const EQU_OK: [&str; 4] =
    ["-- truth: equivalent-unordered", "-- origin: a test", "-- argument: because", "-- witness: t = {(0), (1)}"];
/// What the frontend writes in the plan of a pair whose two final orderings differ.
pub const DIFFERS: &str = r#"{"finding": "unordered", "reason": "differs"}"#;

pub fn pair(base: &[&str], more: &[&str]) -> String {
    let mut s = format!("{LICENCE}\n");
    for d in base.iter().chain(more) {
        s.push_str(d);
        s.push('\n');
    }
    s.push('\n');
    s.push_str(SQL);
    s
}

/// Write an executable `/bin/sh` script.
pub fn exe(path: &Path, body: &str) -> PathBuf {
    let _exclusive = EXEC.write().unwrap_or_else(|e| e.into_inner());
    std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    let mut perm = std::fs::metadata(path).unwrap().permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(path, perm).unwrap();
    path.to_path_buf()
}

/// Lowers every pair to two different plans and records its arguments in `$FAKE_ARGV`; packages a
/// second-opinion job on `--sqlsolver`. Asked for `--dialect mysql`, the plan says so. The plan
/// carries `$FAKE_FE_ORDER`, a JSON value, as its `order` when that is set, as the real binary's
/// does for a pair in which a query ends in an `ORDER BY`. Asked with `--gather`, and only then,
/// it names `$FAKE_FE_BINDING` as its `binding` when that is set, as the real binary's names
/// `gather` for a pair it lowers under that rule.
pub const FAKE_FRONTEND: &str = r#"printf '%s\n' "$*" >> "$FAKE_ARGV"
order=""; [ -n "$FAKE_FE_ORDER" ] && order=", \"order\": $FAKE_FE_ORDER"
binding=""
case " $* " in *" --gather "*) [ -n "$FAKE_FE_BINDING" ] && binding=", \"binding\": \"$FAKE_FE_BINDING\"" ;; esac
case " $* " in *" --sqlsolver "*)
    name=""; out=""
    while [ $# -gt 0 ]; do
        case "$1" in --name) name=$2; shift ;; -o) out=$2; shift ;; esac
        shift
    done
    printf '{"name": "%s", "ir": {"queries": [1, 2]}, "schema": ""}\n' "$name" > "$out"
    exit 0 ;;
esac
case " $* " in *" --csv "*)
    out=""; rep=""; r0="pair$(printf '%04d' 0)"
    while [ $# -gt 0 ]; do
        case "$1" in -o) out=$2; shift ;; --report) rep=$2; shift ;; esac
        shift
    done
    mkdir -p "$out"
    case "${FAKE_FE_STATUS:-emit}" in
    emit)
        printf '{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}]%s%s}' "$order" "$binding" > "$out/$r0.json"
        printf '{"detail": [{"row": 0, "name": "%s", "status": "emit"}]}' "$r0" > "$rep" ;;
    *)
        printf '{"detail": [{"row": 0, "name": "%s", "status": "%s", "kind": "unsupported", "reason": "unsupported: LIMIT"}]}' "$r0" "$FAKE_FE_STATUS" > "$rep" ;;
    esac
    exit 0 ;;
esac
all=" $* "
pos=""; skip=""
for a in "$@"; do
    if [ -n "$skip" ]; then skip=""; continue; fi
    case "$a" in --dialect|--order) skip=1 ;; --*) ;; *) pos="$pos $a" ;; esac
done
set -- $pos
# A single pair refuses as the real binary does: the refusal last on stderr, after the reflexive
# note ($FAKE_FE_NOTE) when the two sides are one query.
case "${FAKE_FE_STATUS:-emit}" in
emit) ;;
reflexive) printf '%s\n' "$FAKE_FE_NOTE" "unsupported: LIMIT" >&2; exit 1 ;;
*) printf '%s\n' "unsupported: LIMIT" >&2; exit 1 ;;
esac
# The plan names the dialect it was asked for, as the real binary's does, unless $FAKE_FE_NO_DIALECT
# is set: a frontend that took the flag and lowered the pair as PostgreSQL all the same.
dialect=""
case "$all" in *" --dialect mysql "*) [ -z "$FAKE_FE_NO_DIALECT" ] && dialect=', "dialect": "mysql"' ;; esac
printf '{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}]%s%s%s}' "$dialect" "$order" "$binding" > "$2"
"#;

/// Answers `$FAKE_SS` for every job, after `$FAKE_SS_SLEEP` seconds when that is set; kills itself
/// on reaching the job named `$FAKE_SS_DIE_ON`, as a driver out of memory would die. Each row
/// echoes the dialect `$FAKE_SS_DIALECT` when that is set, as the real driver echoes the plan's,
/// and the binding `$FAKE_SS_BINDING` likewise.
pub const FAKE_SOLVER: &str = r#"[ -n "$FAKE_SS_SLEEP" ] && sleep "$FAKE_SS_SLEEP"
dialect=""; [ -n "$FAKE_SS_DIALECT" ] && dialect=", \"dialect\": \"$FAKE_SS_DIALECT\""
[ -n "$FAKE_SS_BINDING" ] && dialect="$dialect, \"binding\": \"$FAKE_SS_BINDING\""
while IFS= read -r line || [ -n "$line" ]; do
    name=$(printf '%s' "$line" | sed -n 's/.*"name": *"\([^"]*\)".*/\1/p')
    [ -n "$FAKE_SS_DIE_ON" ] && [ "$name" = "$FAKE_SS_DIE_ON" ] && kill -9 $$
    printf '{"name": "%s", "verdict": "%s", "ms": 1%s}\n' "$name" "$FAKE_SS" "$dialect" >> "$2"
done < "$1"
"#;

/// Prints `$FAKE_FUZZ`, after `$FAKE_FUZZ_SLEEP` seconds when that is set, then `partial:
/// $FAKE_FUZZ_PARTIAL` when that is set; appends its arguments to `$FAKE_FUZZ_ARGV`. Like the real
/// one it then says which engine ran the pair: the one `--engine` asked for, or `$FAKE_FUZZ_ENGINE`
/// when that is set, and nothing when that is `none`; then `caveat: $FAKE_FUZZ_CAVEAT` when
/// that is set; and last `order: unordered ($FAKE_FUZZ_ORDER)` when that is, as the real one says
/// why it calls a pair `NO-COUNTEREXAMPLE-UNORDERED`, or `order: same` when that is `same`, as
/// the real one says with a `NOT-EQUIVALENT-ORDER` of a pair the frontend shows ordered alike.
pub const FAKE_FUZZ: &str = r#"[ -n "$FAKE_FUZZ_ARGV" ] && printf '%s\n' "$*" >> "$FAKE_FUZZ_ARGV"
[ -n "$FAKE_FUZZ_SLEEP" ] && sleep "$FAKE_FUZZ_SLEEP"
echo "$FAKE_FUZZ"
[ -n "$FAKE_FUZZ_PARTIAL" ] && echo "partial: $FAKE_FUZZ_PARTIAL"
engine=""; prev=""
for a in "$@"; do
    [ "$prev" = "--engine" ] && engine="$a 0.0"
    prev=$a
done
[ -n "$FAKE_FUZZ_ENGINE" ] && engine=$FAKE_FUZZ_ENGINE
[ -n "$engine" ] && [ "$engine" != none ] && echo "engine: $engine"
[ -n "$FAKE_FUZZ_CAVEAT" ] && echo "caveat: $FAKE_FUZZ_CAVEAT"
case "$FAKE_FUZZ_ORDER" in
    "") ;;
    same) echo "order: same" ;;
    *) echo "order: unordered ($FAKE_FUZZ_ORDER)" ;;
esac
exit 0
"#;

/// Writes `<stem>.result` saying `provable` when `$FAKE_QED` is `proved`. Appends its pid to
/// `$FAKE_PIDS`, sleeps `$FAKE_QED_SLEEP` seconds when that is set, and 30 seconds the first time
/// it runs when `$FAKE_QED_ONCE` names a file that does not exist yet. Copies the plan it was given
/// to `$FAKE_QED_SEEN`.
pub const FAKE_PROVER: &str = r#"for a in "$@"; do json=$a; done
[ -n "$FAKE_QED_SEEN" ] && cp "$json" "$FAKE_QED_SEEN"
[ -n "$FAKE_PIDS" ] && echo $$ >> "$FAKE_PIDS"
[ -n "$FAKE_ULIMIT" ] && ulimit -v >> "$FAKE_ULIMIT"
if [ -n "$FAKE_QED_ONCE" ] && [ ! -e "$FAKE_QED_ONCE" ]; then : > "$FAKE_QED_ONCE"; sleep 30; fi
[ -n "$FAKE_QED_SLEEP" ] && sleep "$FAKE_QED_SLEEP"
[ -n "$FAKE_QED_SIGNAL" ] && kill -"$FAKE_QED_SIGNAL" $$
case "$FAKE_QED" in proved) p=true ;; *) p=false ;; esac
printf '{"provable": %s, "panicked": false}' "$p" > "${json%.json}.result"
"#;

/// Answers `$FAKE_LEAN` for every pair file it is given, or under `--csv` for every name in
/// `--names` (row 0's name without one); appends its arguments to `$FAKE_LEAN_ARGV` when that is set.
pub const FAKE_LEAN: &str = r#"[ -n "$FAKE_LEAN_ARGV" ] && printf '%s\n' "$*" >> "$FAKE_LEAN_ARGV"
out=""; prev=""; body=""; sep=""; csv=""; names=""
for a in "$@"; do
    [ "$prev" = "--json" ] && out=$a
    [ "$prev" = "--csv" ] && csv=$a
    [ "$prev" = "--names" ] && names=$a
    case "$a" in *.sql) body="$body$sep\"$a\": {\"verdict\": \"$FAKE_LEAN\", \"ms\": 1}"; sep=", " ;; esac
    prev=$a
done
if [ -n "$csv" ]; then
    if [ -n "$names" ]; then list=$(cat "$names"); else list="pair$(printf '%04d' 0)"; fi
    for n in $list; do body="$body$sep\"$n\": {\"verdict\": \"$FAKE_LEAN\", \"ms\": 1, \"generated\": true}"; sep=", "; done
fi
printf '{%s}' "$body" > "$out"
"#;

/// Answers `$FAKE_CVC5` for every job, after `$FAKE_CVC5_SLEEP` seconds when that is set: on `NEQ`
/// with a model, exact unless `$FAKE_CVC5_INEXACT` is set; appends its arguments to `$FAKE_CVC5_ARGV`
/// when that is set. Each row says the semantics it was asked under, as the real driver's does,
/// and echoes the binding `$FAKE_CVC5_BINDING` when that is set, as the real driver echoes the
/// plan's.
pub const FAKE_CVC5: &str = r#"[ -n "$FAKE_CVC5_ARGV" ] && printf '%s\n' "$*" >> "$FAKE_CVC5_ARGV"
[ -n "$FAKE_CVC5_SLEEP" ] && sleep "$FAKE_CVC5_SLEEP"
binding=""; [ -n "$FAKE_CVC5_BINDING" ] && binding=", \"binding\": \"$FAKE_CVC5_BINDING\""
jobs=""; out=""; sem=bags
for a in "$@"; do case "$a" in --semantics=*) sem=${a#--semantics=} ;; --*) ;; *) if [ -z "$jobs" ]; then jobs=$a; else out=$a; fi ;; esac; done
exact=true; [ -n "$FAKE_CVC5_INEXACT" ] && exact=false
while IFS= read -r line || [ -n "$line" ]; do
    name=$(printf '%s' "$line" | sed -n 's/.*"name": *"\([^"]*\)".*/\1/p')
    case "$FAKE_CVC5" in
    NEQ) printf '{"name": "%s", "verdict": "NEQ", "ms": 1, "killed": false, "semantics": "%s", "model": {"tables": [{"name": "t", "rows": [[["0"], 1]]}]}, "model_exact": %s, "counterexample": "t=[(0)]"%s}\n' "$name" "$sem" "$exact" "$binding" >> "$out" ;;
    *) printf '{"name": "%s", "verdict": "%s", "ms": 1, "killed": false, "semantics": "%s"%s}\n' "$name" "$FAKE_CVC5" "$sem" "$binding" >> "$out" ;;
    esac
done < "$jobs"
"#;

pub struct Fakes {
    pub dir: sqleq::check::util::TempDir,
    pub frontend: PathBuf,
    pub solver: PathBuf,
    pub cvc5: PathBuf,
    pub fuzz: PathBuf,
    pub prover: PathBuf,
    pub lean: PathBuf,
    pub argv_log: PathBuf,
    pub case: PathBuf,
}

impl Fakes {
    pub fn new() -> Fakes {
        let dir = sqleq::check::util::TempDir::new("sqleq-check-test-").unwrap();
        let d = dir.path().to_path_buf();
        Fakes {
            frontend: exe(&d.join("fe"), FAKE_FRONTEND),
            solver: exe(&d.join("ss"), FAKE_SOLVER),
            cvc5: exe(&d.join("cv"), FAKE_CVC5),
            fuzz: exe(&d.join("fz"), FAKE_FUZZ),
            prover: exe(&d.join("qed"), FAKE_PROVER),
            lean: exe(&d.join("ln"), FAKE_LEAN),
            argv_log: d.join("argv.log"),
            case: d.join("case.sql"),
            dir,
        }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// Run the real binary with the fakes' environment.
pub fn run(cwd: &Path, argv: &[String], env: &[(&str, &str)]) -> Ran {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sqleq-check"));
    cmd.args(argv).current_dir(cwd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let Output { status, stdout, stderr } = spawning(|| cmd.output().unwrap());
    Ran {
        code: status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&stdout).into_owned(),
        err: String::from_utf8_lossy(&stderr).into_owned(),
    }
}

pub fn s(v: &str) -> String {
    v.to_string()
}
