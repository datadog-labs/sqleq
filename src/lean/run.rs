// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Run Lean on a batch file and read off which pairs the kernel accepted.
//!
//! A pair counts as proved only if **all** of these hold:
//! - the batch file passes [`audit`]: it holds nothing but the forms `emit::batch` writes, so each
//!   proof states exactly `EquivGather A B` of its own pair, and nothing in the file can change how
//!   it is checked;
//! - Lean reported no error inside the pair's lines;
//! - `#print axioms` printed a report for its `equiv`, its list closed by `]` (Lean wraps a long
//!   one over several lines);
//! - every axiom in that list is in [`ALLOWED`].
//!
//! The axiom check, not the exit code, says the kernel accepted the proof on its own: a theorem
//! whose proof failed to elaborate is still added to the environment with `sorryAx`, and
//! `native_decide` adds an axiom of its own (on the pinned toolchain one named
//! `<theorem>._native.native_decide.ax_…`; older ones reported `Lean.ofReduceBool`), and all of
//! these fall outside the allow-list. The audit says *what* was proved, which the axiom check
//! cannot.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Lean's three standard axioms. Anything else means the kernel did not check the proof on its own.
pub const ALLOWED: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

/// Where `lake` and the `lean/` package are.
#[derive(Clone, Debug)]
pub struct Lean {
    pub lake: PathBuf,
    pub package: PathBuf,
    pub timeout: Duration,
}

impl Lean {
    /// `$LAKE` or `lake` on `PATH`; `$SQLEQ_LEAN_DIR` or the repository's `lean/` package.
    pub fn from_env(timeout: Duration) -> Lean {
        let lake = std::env::var_os("LAKE").map(PathBuf::from).unwrap_or_else(|| "lake".into());
        let package = std::env::var_os("SQLEQ_LEAN_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("lean"));
        Lean { lake, package, timeout }
    }

    /// Build the library once, so every batch imports compiled `.olean`s.
    pub fn build(&self) -> Result<(), String> {
        // The package ships in this repository, not in the published crate: an installed build has
        // none unless `$SQLEQ_LEAN_DIR` names one.
        if !self.package.join("lakefile.toml").is_file() {
            return Err(format!(
                "no Lean package at {}: run from a checkout of the sqleq repository, or set SQLEQ_LEAN_DIR \
                 to its lean/ directory",
                self.package.display()
            ));
        }
        let out = Command::new(&self.lake)
            .arg("build")
            .arg("Sqleq")
            .current_dir(&self.package)
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.lake.display()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "lake build failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    /// Check one batch file. Returns Lean's combined output, or `None` on timeout.
    pub fn check(&self, file: &Path) -> Result<Option<String>, String> {
        let mut child = Command::new(&self.lake)
            .args(["env", "lean"])
            .arg(file)
            .current_dir(&self.package)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", self.lake.display()))?;
        let start = Instant::now();
        // Drain both pipes on threads so a large output cannot block the child.
        let mut so = child.stdout.take().unwrap();
        let mut se = child.stderr.take().unwrap();
        let t_out = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut so, &mut s);
            s
        });
        let t_err = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut se, &mut s);
            s
        });
        loop {
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                break;
            }
            if start.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Some(t_out.join().unwrap_or_default() + &t_err.join().unwrap_or_default()))
    }
}

/// What the kernel said about one entry of a batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Proved,
    /// Not proved; the first Lean error in the entry, or why the axiom check failed.
    Failed(String),
}

/// The only names a definition in a batch may mention: the Lean package's constructors. With
/// these, numerals and booleans, a definition is pure data. It cannot refer to a theorem, an axiom
/// or another definition.
const CONSTRUCTORS: [&str; 26] = [
    "Sqleq.Insert.mk", "Sqleq.Source.values", "Sqleq.Source.unnest", "Sqleq.Arg.mk",
    "Sqleq.Cell.p", "Sqleq.Cell.pc", "Sqleq.Cell.null", "Sqleq.Cell.gen", "Sqleq.Cell.seqp", "Sqleq.Cell.comp",
    "Sqleq.GenKind.dflt",
    "Sqleq.GenKind.fresh", "Sqleq.GenKind.once", "Sqleq.Tok.word", "Sqleq.Tok.param",
    "Sqleq.Spec.mk", "Sqleq.Col.mk", "Sqleq.Dflt.null", "Sqleq.Dflt.same", "Sqleq.Dflt.fresh",
    "Sqleq.Uniq.mk", "Sqleq.Conflict.none", "Sqleq.Conflict.nothing", "Sqleq.Conflict.nothingOn",
    "Sqleq.Conflict.update", "Sqleq.Conflict.noArbiter",
];

/// Which theorem an entry of a batch proves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// `EquivGather A B`, by `checkGather_sound`.
    Gather,
    /// `EquivGatherGen A B`, by `checkGatherGen_sound`: the weaker claim, for generated cells.
    GatherGenerated,
    /// `EquivGatherGen A B`, by `checkGatherComp_sound`: the same claim, of a pair with computed
    /// cells, where it says less.
    GatherComputed,
}

/// The two forms an entry's proof may take, written out here rather than taken from `emit`, so that
/// the audit is a second statement of the format.
const CLAIMS: [(Claim, &str, &str); 3] = [
    (
        Claim::Gather,
        "theorem ok : checkGather tys A B = true := by decide +kernel",
        "theorem equiv : EquivGather A B := checkGather_sound tys A B ok",
    ),
    (
        Claim::GatherGenerated,
        "theorem ok : checkGatherGen tys A B = true := by decide +kernel",
        "theorem equiv : EquivGatherGen A B := checkGatherGen_sound tys A B ok",
    ),
    (
        Claim::GatherComputed,
        "theorem ok : checkGatherComp tys A B = true := by decide +kernel",
        "theorem equiv : EquivGatherGen A B := checkGatherComp_sound tys A B ok",
    ),
];

fn is_data(term: &str) -> bool {
    let mut words = term
        .split(|c: char| c.is_whitespace() || "[](),".contains(c))
        .filter(|w| !w.is_empty())
        .peekable();
    words.peek().is_some()
        && words.all(|w| {
            w.bytes().all(|b| b.is_ascii_digit()) || w == "true" || w == "false" || CONSTRUCTORS.contains(&w)
        })
}

/// Check a batch file before any of its proofs is believed.
///
/// [`ALLOWED`] says the kernel accepted `Q<i>.equiv` using no axiom beyond the standard three. It
/// says nothing about what `Q<i>.equiv` states, or about whether something else in the file changed
/// how it was checked: an `axiom`, a `set_option` such as `debug.skipKernelTC`, a macro or a
/// tactic. This closes both. A batch passes only if every line is one `emit::batch` writes, in
/// order:
/// - each proof is literally `theorem equiv : EquivGather A B := checkGather_sound tys A B ok`, or
///   the same with `EquivGatherGen` and `checkGatherGen_sound` or `checkGatherComp_sound`, inside
///   `namespace Q<i>`, so it is about that namespace's own `A` and `B`;
/// - each witness is literally `(witness Q<i>.spec Q<i>.A).isOk = true` in `namespace W<i>`;
/// - every definition is data, built only from `CONSTRUCTORS`, numerals and booleans;
/// - nothing else appears.
///
/// Returns which of the three claims each entry proves, in order. The verdict is taken from this,
/// so a pair is called `proved-gather-generated` or `proved-gather-computed` because the kernel
/// checked that statement, not because the translator said so.
///
/// It is written separately from `emit` on purpose: it is a second statement of the format, so an
/// emitter change that alters what is proved fails here instead of passing silently.
pub fn audit(src: &str) -> Result<Vec<Claim>, String> {
    let mut lines = src.lines().enumerate().filter(|(_, l)| !l.is_empty()).peekable();
    let fail = |at: Option<(usize, &str)>, want: &str| -> String {
        match at {
            Some((n, l)) => format!("line {}: expected {want}, found `{}`", n + 1, l.chars().take(80).collect::<String>()),
            None => format!("end of file: expected {want}"),
        }
    };
    let mut exact = |want: &str| -> Result<(), String> {
        match lines.next() {
            Some((_, l)) if l == want => Ok(()),
            other => Err(fail(other, &format!("`{want}`"))),
        }
    };
    exact("import Sqleq")?;
    exact("open Sqleq")?;
    let mut claims = Vec::new();
    let mut i = 0usize;
    while let Some(&(n, l)) = lines.peek() {
        if l != format!("namespace Q{i}") {
            return Err(fail(Some((n, l)), &format!("`namespace Q{i}`")));
        }
        lines.next();
        let mut def = |head: &str, required: bool| -> Result<bool, String> {
            match lines.peek().copied() {
                Some((n, l)) if l.starts_with(head) => {
                    lines.next();
                    if is_data(&l[head.len()..]) {
                        Ok(true)
                    } else {
                        Err(format!("line {}: a definition that is not pure data: `{}`", n + 1, l.chars().take(80).collect::<String>()))
                    }
                }
                other if required => Err(fail(other, &format!("`{head}…`"))),
                _ => Ok(false),
            }
        };
        def("noncomputable def tys : List Nat := ", true)?;
        def("noncomputable def A : Insert := ", true)?;
        def("noncomputable def B : Insert := ", true)?;
        let spec = def("noncomputable def spec : Spec := ", false)?;
        // The `ok` line picks the claim; the `equiv` line must then be that claim's.
        let claim = match lines.next() {
            Some((_, l)) => match CLAIMS.iter().find(|(_, ok, _)| l == *ok) {
                Some(&(c, _, equiv)) => match lines.next() {
                    Some((_, l)) if l == equiv => c,
                    other => return Err(fail(other, &format!("`{equiv}`"))),
                },
                None => return Err(fail(Some((n, l)), "a `theorem ok` line")),
            },
            None => return Err(fail(None, "a `theorem ok` line")),
        };
        claims.push(claim);
        let mut exact = |want: String| -> Result<(), String> {
            match lines.next() {
                Some((_, l)) if l == want => Ok(()),
                other => Err(fail(other, &format!("`{want}`"))),
            }
        };
        exact(format!("end Q{i}"))?;
        exact(format!("#print axioms Q{i}.equiv"))?;
        if lines.peek().is_some_and(|&(_, l)| l == format!("namespace W{i}")) {
            if !spec {
                return Err(format!("namespace W{i} without a witness spec in Q{i}"));
            }
            lines.next();
            let mut exact = |want: String| -> Result<(), String> {
                match lines.next() {
                    Some((_, l)) if l == want => Ok(()),
                    other => Err(fail(other, &format!("`{want}`"))),
                }
            };
            exact(format!("theorem wit : (witness Q{i}.spec Q{i}.A).isOk = true := by decide +kernel"))?;
            exact(format!("end W{i}"))?;
            exact(format!("#print axioms W{i}.wit"))?;
        }
        i += 1;
    }
    Ok(claims)
}

/// Read Lean's output for the batch whose source is `src`. Each entry is the 0-based line range it
/// occupies and the theorem whose axiom report stands for it. If `src` fails [`audit`], no entry
/// counts as proved.
pub fn outcomes(src: &str, output: &str, entries: &[(Range<usize>, String)]) -> Vec<Outcome> {
    match audit(src) {
        Ok(_) => read_outcomes(output, entries),
        Err(e) => entries.iter().map(|_| Outcome::Failed(format!("audit: {e}"))).collect(),
    }
}

fn read_outcomes(output: &str, entries: &[(Range<usize>, String)]) -> Vec<Outcome> {
    // `<file>:<line>:<col>: error: <message>`, lines 1-based.
    let mut errors: Vec<(usize, String)> = Vec::new();
    // A theorem's axioms, or `None` when its report never closed its list.
    let mut axioms: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let mut lines = output.lines();
    while let Some(l) = lines.next() {
        if let Some((head, msg)) = l.split_once(": error") {
            let mut parts = head.rsplitn(3, ':');
            let _col = parts.next();
            if let Some(line) = parts.next().and_then(|s| s.parse::<usize>().ok()) {
                errors.push((line - 1, msg.trim_start_matches(':').trim().to_string()));
                continue;
            }
        }
        if let Some((name, rest)) = l.strip_prefix('\'').and_then(|r| r.split_once('\'')) {
            if let Some(first) = rest.trim().strip_prefix("depends on axioms: [") {
                // Lean wraps a list past its line width, one axiom per line, so the list runs to
                // the first `]`, on whichever line that is.
                let mut list = first.to_string();
                while !list.contains(']') {
                    match lines.next() {
                        Some(more) => {
                            list.push(' ');
                            list.push_str(more);
                        }
                        None => break,
                    }
                }
                let read = list.split_once(']').map(|(inside, _)| {
                    inside.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                });
                axioms.insert(name.to_string(), read);
            } else if rest.contains("does not depend on any axioms") {
                axioms.insert(name.to_string(), Some(Vec::new()));
            }
        }
    }
    entries
        .iter()
        .map(|(r, theorem)| {
            if let Some((_, msg)) = errors.iter().find(|(line, _)| r.contains(line)) {
                return Outcome::Failed(format!("lean: {msg}"));
            }
            match axioms.get(theorem) {
                None => Outcome::Failed("no axiom report for the theorem".into()),
                Some(None) => Outcome::Failed("the theorem's axiom report never closes its list".into()),
                Some(Some(ax)) => match ax.iter().find(|a| !ALLOWED.contains(&a.as_str())) {
                    Some(bad) => Outcome::Failed(format!("proof depends on {bad}")),
                    None => Outcome::Proved,
                },
            }
        })
        .collect()
}

/// Read the `(tag, WResult.…)` lines [`crate::lean::emit::reasons`] makes Lean print.
pub fn reduced(output: &str) -> HashMap<usize, String> {
    output
        .lines()
        .filter_map(|l| {
            let inner = l.trim().strip_prefix('(')?.strip_suffix(')')?;
            let (tag, rest) = inner.split_once(", ")?;
            let rest = rest.trim();
            let rest = rest.strip_prefix("Sqleq.").unwrap_or(rest);
            Some((tag.parse().ok()?, rest.strip_prefix("WResult.")?.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduce_lines_are_read_by_tag() {
        let r = reduced("(3, WResult.unique 0)\n(12, Sqleq.WResult.notNull 4)\nnoise\n");
        assert_eq!(r[&3], "unique 0");
        assert_eq!(r[&12], "notNull 4");
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn axioms_and_errors_are_charged_to_the_right_entry() {
        let out = "\
'Q0.equiv' depends on axioms: [propext, Quot.sound]
/tmp/b.lean:14:4: error: Tactic `decide` proved that the proposition
'Q1.equiv' depends on axioms: [propext, sorryAx]
'Q2.equiv' depends on axioms: [propext, Lean.ofReduceBool]
'Q3.equiv' does not depend on any axioms
";
        let ranges: Vec<(Range<usize>, String)> = [3..12, 12..21, 21..30, 30..39, 39..48]
            .into_iter()
            .enumerate()
            .map(|(i, r)| (r, format!("Q{i}.equiv")))
            .collect();
        let got = read_outcomes(out, &ranges);
        assert_eq!(got[0], Outcome::Proved);
        assert!(matches!(&got[1], Outcome::Failed(m) if m.starts_with("lean:")));
        assert!(matches!(&got[2], Outcome::Failed(m) if m.contains("Lean.ofReduceBool")));
        assert_eq!(got[3], Outcome::Proved);
        assert!(matches!(&got[4], Outcome::Failed(m) if m.contains("no axiom report")));
    }

    mod wrapped_axiom_lists {
        use super::*;

        fn entries(n: usize) -> Vec<(Range<usize>, String)> {
            (0..n).map(|i| (i * 10..i * 10 + 9, format!("Q{i}.equiv"))).collect()
        }

        #[test]
        fn a_list_lean_wraps_is_read_to_its_closing_bracket() {
            // What Lean 4 prints for a list past 120 columns: one axiom per line.
            let out = "\
'Q0.equiv' depends on axioms: [propext,
 someAxiomWithAQuiteLongNameNumberFour,
 someAxiomWithAQuiteLongNameNumberOne,
 Classical.choice,
 Quot.sound]
'Q1.equiv' depends on axioms: [propext,
 Classical.choice,
 Quot.sound]
";
            let got = read_outcomes(out, &entries(2));
            assert!(matches!(&got[0], Outcome::Failed(m) if m.contains("someAxiomWithAQuiteLongNameNumberFour")), "{got:?}");
            assert_eq!(got[1], Outcome::Proved);
        }

        #[test]
        fn a_list_that_never_closes_is_not_a_proof() {
            let got = read_outcomes("'Q0.equiv' depends on axioms: [propext,\n Quot.sound,\n", &entries(1));
            assert!(matches!(&got[0], Outcome::Failed(m) if m.contains("never closes")), "{got:?}");
        }

        #[test]
        fn native_decide_as_this_toolchain_reports_it_is_not_allowed() {
            let out = "'Q0.equiv' depends on axioms: [propext, Q0.equiv._native.native_decide.ax_1_1, Quot.sound]\n";
            assert!(matches!(&read_outcomes(out, &entries(1))[0], Outcome::Failed(m) if m.contains("native_decide")));
        }
    }
}
