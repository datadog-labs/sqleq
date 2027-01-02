// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The pinned-pair suite: header grammar, lint, judgement and `--bless`.
//!
//! A pinned pair is an ordinary pair file -- DDL and two statements -- whose leading comment block
//! says what the pair *is* and what each axis said about it:
//!
//! ```text
//! -- truth: not-equivalent
//! -- expect frontend: emit
//! -- expect fuzz: counterexample
//! -- expect sqleq-solver: proved !known-unsound
//! -- origin: why this pair is here
//! -- witness: the instance on which the two sides differ
//! ```
//!
//! `truth` is written by a person and nothing here ever writes it. The `expect` lines are a
//! ratchet: `sqleq-check --expect pinned` fails on *any* movement, an improvement included, and
//! `--bless` rewrites them so the move is reviewed as a diff. What `--bless` cannot do is pin an
//! answer that contradicts `truth` -- a proof of a non-equivalent pair, a counterexample to an
//! equivalent one. Those fail every run until the bug is fixed, or until a person marks that one
//! line `!known-unsound`, which turns it into a strict expected failure: it passes while the bug
//! reproduces and fails the run that fixes it, so the marker cannot outlive the bug.
//!
//! There are three truths. `equivalent`: on every database the two queries return the same rows,
//! and, where one ends in an `ORDER BY`, in the same order, up to rows that tie on every key.
//! `equivalent-unordered`: the same rows, and not the same list: two orderings that differ, or an
//! ordering on one side only (#474). `not-equivalent`: the rows differ on some database. An axis
//! says which of the first two it claims by its word: `proved` claims both the rows and the
//! order, `proved-unordered` the rows alone. So a plain proof of an `equivalent-unordered` pair is
//! as much a contradiction as any proof of a `not-equivalent` one.
//!
//! `truth` is stated under a parameter binding. The default, `index`, is the one every axis but
//! Lean answers under: `$N` on one side is `$N` on the other. A pair headed `-- binding: gather`
//! states its truth under the gather rule instead (the `unnest` side's array `$j` is column `j` of
//! the `VALUES` rows; docs/LEAN.md), which the Lean axis proves under and sqleq-fuzz tests under,
//! with its own words for what it finds there. An answer can contradict a truth only when the axis
//! and the pair use the same binding; under the other one it is an ordinary pin.
//!
//! The frontend and the provers that read its plan answer under the gather rule too, where the
//! frontend lowers the pair under it ([`crate::gather`]): `emit-gather`, `proved-gather`. Each is
//! a claim about the pair that rule binds, so it contradicts a `not-equivalent` truth stated
//! under `gather`, and a counterexample sqleq-fuzz finds under it. None is evidence for a truth
//! ([`evidence_equivalent`]): the family is Lean's to decide, and the provers cross-check it.
//!
//! This is the logic only; the harness runs the axes and calls it.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;

pub const EQUIVALENT: &str = "equivalent";
/// The two queries return the same rows on every database, and a query ends in an `ORDER BY`
/// under which they do not return one list: the truth a `-unordered` proof is evidence for, and a
/// plain proof contradicts.
pub const EQUIVALENT_UNORDERED: &str = "equivalent-unordered";
pub const NOT_EQUIVALENT: &str = "not-equivalent";
pub const TRUTHS: [&str; 3] = [EQUIVALENT, EQUIVALENT_UNORDERED, NOT_EQUIVALENT];

/// Canonical order: the order `--bless` inserts missing lines in, and the table's column order.
pub const AXES: [&str; 6] = ["frontend", "fuzz", "sqleq-solver", "cvc5", "cvc5-bounded", "lean"];
/// The axes handed the frontend's plan, so asking one asks the frontend. cvc5-bounded proves
/// nothing, but it reads the plan as the provers do.
pub const PROVERS: [&str; 3] = ["sqleq-solver", "cvc5", "cvc5-bounded"];

/// The axes that are gone, each with what it was: `sqlsolver-jvm` asked the JVM fork of the
/// original SQLSolver in sqleq-solver's place, and `qed` asked the QED prover about the frontend's
/// plan. An `expect` line that still names one is a header error that says so.
pub const REMOVED_AXES: [(&str, &str); 2] =
    [("sqlsolver-jvm", "the JVM fork of the original SQLSolver"), ("qed", "the QED prover")];

/// An axis name as [`AXES`] spells it. `sqlsolver-rust` is sqleq-solver's axis from before the
/// rename, still read wherever an axis is named -- `--axes` and `expect` lines -- so a pin or a
/// script written before it keeps working. A pin `--bless` rewrites gets the new name.
pub fn canonical_axis(name: &str) -> &str {
    if name == "sqlsolver-rust" {
        "sqleq-solver"
    } else {
        name
    }
}

pub const INDEX: &str = "index";
pub const GATHER: &str = "gather";
pub const GATHER_GENERATED: &str = "gather-generated";
pub const GATHER_COMPUTED: &str = "gather-computed";
/// The bindings a pair may be stated under.
pub const BINDINGS: [&str; 4] = [INDEX, GATHER, GATHER_GENERATED, GATHER_COMPUTED];
/// The gather rule's bindings, each a weaker claim than the one before it: the `unnest` side's
/// arrays carry the `VALUES` side's parameters, then also what its generated cells evaluated to,
/// then also what its computed cells did.
pub const GATHERS: [&str; 3] = [GATHER, GATHER_GENERATED, GATHER_COMPUTED];
/// The plan's own reading: the IR as the provers get it, with `$N` bound alike on both sides and
/// without the constraints the frontend does not carry (an expression or opclass unique index,
/// `UNIQUE NULLS NOT DISTINCT`; for every prover but cvc5, a `CHECK` or a foreign key). A proof under it is a proof under `index` -- fewer
/// constraints are more databases -- so every prover claims under both; a refutation under it is
/// only a refutation under it, since the database found may be one the DDL forbids. No pair is
/// stated under it: it exists so that a model from cvc5 and a proof over the same plan can be the
/// contradiction they are.
pub const IR: &str = "ir";
/// The bindings under which a claim and a refutation contradict each other.
pub const ALARM_BINDINGS: [&str; 5] = [INDEX, IR, GATHER, GATHER_GENERATED, GATHER_COMPUTED];

/// The bindings an axis answers under. Lean reads a scalar and an array at the same `$N` only as
/// the gather rule relates them. sqleq-fuzz answers under `index`, and under `gather` for a pair of
/// the gather rule's shape, which it runs with the `unnest` side's arrays built from the `VALUES`
/// side's values; it refuses a generated or computed cell, so it never answers under
/// `gather-generated` or `gather-computed`. Every other axis answers under `index` and the plan's
/// own reading, [`IR`]; and under the gather rule where the frontend lowers the pair under it,
/// with words that say so ([`PROVED_GATHER_WORDS`]). A generated or computed cell is not lowered,
/// so the pair such a word is of has none, and the three gather bindings are one relation on it:
/// the word claims under each of them, as Lean's plain proof does.
pub fn axis_bindings(axis: &str) -> &'static [&'static str] {
    match axis {
        "lean" => &GATHERS,
        "fuzz" => &[INDEX, GATHER],
        a if AXES.contains(&a) => &[INDEX, IR, GATHER, GATHER_GENERATED, GATHER_COMPUTED],
        _ => &[],
    }
}

pub const PROVED_WORDS: [&str; 2] = ["proved", "proved-literal"];
/// A prover's proof of a pair whose two final orderings the frontend does not show the same
/// ([`crate::check::case::Case::unordered`]): a proof that the two queries return the same rows,
/// which says nothing of their order.
pub const PROVED_UNORDERED_WORDS: [&str; 2] = ["proved-unordered", "proved-literal-unordered"];
/// Every word of a prover that claims the two queries return the same rows.
pub const PROVED_ROWS_WORDS: [&str; 4] = ["proved", "proved-literal", "proved-unordered", "proved-literal-unordered"];

/// A prover's proof of a plan lowered under the gather rule
/// ([`crate::check::case::Case::gathered`]): a proof of the pair that rule binds, in which the
/// `unnest` side's arrays are the `VALUES` side's rows. Not one of [`PROVED_WORDS`], so it is a
/// proof of no pair with `$N` bound alike, and evidence for none under any binding.
pub const PROVED_GATHER_WORDS: [&str; 2] = ["proved-gather", "proved-literal-gather"];
/// Every word of a prover that claims the plan's two queries return the same rows, whatever the
/// plan is of: what a model of that plan contradicts ([`IR`]).
pub const PROVED_PLAN_WORDS: [&str; 6] = [
    "proved",
    "proved-literal",
    "proved-unordered",
    "proved-literal-unordered",
    "proved-gather",
    "proved-literal-gather",
];
/// The frontend's finding that the pair the gather rule binds lowers to one plan twice.
pub const FRONTEND_SAME_GATHER: [&str; 1] = ["emit-reflexive-gather"];

/// The frontend's two ways of finding the sides one query: `emit-reflexive`, lowered to the same
/// IR, and `reflexive`, refused but normalized to the same tree. Either settles the pair without a
/// prover, so either is a claim of equivalence -- and against a fuzz counterexample, an alarm.
pub const FRONTEND_SAME: [&str; 2] = ["emit-reflexive", "reflexive"];
/// The same two findings of a pair whose two sides are one query but for the `ORDER BY` each ends
/// in, which the frontend does not show the same: the same rows, and not one list.
pub const FRONTEND_SAME_UNORDERED: [&str; 2] = ["emit-reflexive-unordered", "reflexive-unordered"];
/// Every word of the frontend that claims the two queries return the same rows.
pub const FRONTEND_SAME_ROWS: [&str; 4] =
    ["emit-reflexive", "reflexive", "emit-reflexive-unordered", "reflexive-unordered"];

/// What may be pinned, per axis. Only the stable *kind* of an answer is pinned, never its message,
/// so rewording a refusal does not move a pin and changing what is refused does.
pub fn words(axis: &str) -> &'static [&'static str] {
    match axis {
        "frontend" => &[
            "emit",
            "emit-reflexive",
            "reflexive",
            "emit-reflexive-unordered",
            "reflexive-unordered",
            // A plan lowered under the gather rule: `emit-gather` claims nothing of the pair, as
            // `emit` does not, and `emit-reflexive-gather` that the pair the rule binds is one
            // plan twice.
            "emit-gather",
            "emit-reflexive-gather",
            "refuse:parse",
            "refuse:unsupported",
            "refuse:schema",
            "refuse:parameter-misaligned",
        ],
        // The `-gather` pair is what it found under the gather binding. `-unordered`: no
        // counterexample in the rows, of a pair whose two lists the frontend does not show
        // ordered alike. `-order`: an instance on which the two queries returned the same rows,
        // one of them in an order the other's `ORDER BY` never gives.
        "fuzz" => &[
            "counterexample",
            "counterexample-order",
            "no-counterexample",
            "no-counterexample-unordered",
            "counterexample-gather",
            "no-counterexample-gather",
            "param-misaligned",
            "not-comparable",
            "nondet-skip",
            "no-schema",
            "no-tables",
            "error",
        ],
        // `-gather`: a proof of a plan lowered under the gather rule ([`PROVED_GATHER_WORDS`]).
        "sqleq-solver" => &[
            "proved",
            "proved-literal",
            "proved-unordered",
            "proved-literal-unordered",
            "proved-gather",
            "proved-literal-gather",
            "no-proof",
            "unsupported",
            "no-plan",
            "error",
        ],
        // `model`: cvc5 found a database on which its encodings of the two queries differ. A
        // refutation under the plan's own reading ([`IR`]), not under `index`: the encoding reads
        // the IR's types its own way, so the database may be one the DDL forbids. One whose rows
        // may break a constraint the plan says it lacks (#462), or of a plan that says it lacks
        // something of the statements, is no `model` but a candidate, under `no-proof`. An
        // equivalent pair may still be pinned `model`; a pair proved over the same plan may not,
        // which is an alarm.
        // The pins are bags answers: `--expect pinned` refuses `--cvc5-semantics sets`, whose
        // `proved-sets` and `model-sets` are about an approximation and so are no pin's words.
        // `-gather`: a proof of a plan lowered under the gather rule ([`PROVED_GATHER_WORDS`]).
        "cvc5" => &[
            "proved",
            "proved-literal",
            "proved-unordered",
            "proved-literal-unordered",
            "proved-gather",
            "proved-literal-gather",
            "model",
            "no-proof",
            "unsupported",
            "no-plan",
            "error",
        ],
        // cvc5 under `--bound`: `model` as above, found with at most the bound's rows a table, and
        // `no-model` when there is none that small, which is no proof. Its only proof is a literal
        // one, the two plans being one.
        "cvc5-bounded" => &[
            "proved-literal",
            "proved-literal-unordered",
            "proved-literal-gather",
            "model",
            "no-model",
            "unknown",
            "unsupported",
            "no-plan",
            "error",
        ],
        // `no-witness` is a kernel proof too, only possibly vacuous, so it is a claim of
        // equivalence.
        "lean" => &[
            "proved-gather",
            "no-witness",
            "proved-gather-generated",
            "no-witness-generated",
            "proved-gather-computed",
            "no-witness-computed",
            "unsupported",
            "invalid-sql",
            "error",
        ],
        _ => &[],
    }
}

/// The answers that claim equivalence under `binding`: the same rows, and, where a query ends in
/// an `ORDER BY`, the same order. Under `gather-generated`, Lean's
/// `*-generated` answers claim the relation the truth is stated in, and a plain gather proof claims
/// more than that, so it counts too. Under `gather` a generated answer claims less than the truth,
/// so it does not. `gather-computed` is one step weaker again: every Lean proof counts under it,
/// and a `*-computed` answer counts under nothing else.
///
/// Under each gather binding the frontend and the provers claim too, in the words they have for
/// a plan the frontend lowers under the rule ([`PROVED_GATHER_WORDS`]): words of their own, which
/// claim nothing under `index`. Such a plan is of a pair with no generated or computed cell, which
/// the three bindings relate alike ([`axis_bindings`]).
pub fn claims_equivalent(axis: &str, binding: &str) -> &'static [&'static str] {
    if GATHERS.contains(&binding) && axis != "lean" {
        return match axis {
            "sqleq-solver" | "cvc5" => &PROVED_GATHER_WORDS,
            "cvc5-bounded" => &["proved-literal-gather"],
            "frontend" => &FRONTEND_SAME_GATHER,
            _ => &[],
        };
    }
    if binding == GATHER_COMPUTED {
        return &[
            "proved-gather-computed",
            "no-witness-computed",
            "proved-gather-generated",
            "no-witness-generated",
            "proved-gather",
            "no-witness",
        ];
    }
    if binding == GATHER_GENERATED {
        return &["proved-gather-generated", "no-witness-generated", "proved-gather", "no-witness"];
    }
    if binding == GATHER {
        return &["proved-gather", "no-witness"];
    }
    // Of the plan as it stands, whatever pair it is of.
    if binding == IR {
        return match axis {
            "sqleq-solver" | "cvc5" => &["proved", "proved-literal", "proved-gather", "proved-literal-gather"],
            "cvc5-bounded" => &["proved-literal", "proved-literal-gather"],
            "frontend" => &["emit-reflexive", "reflexive", "emit-reflexive-gather"],
            _ => &[],
        };
    }
    match axis {
        "sqleq-solver" | "cvc5" => &PROVED_WORDS,
        "cvc5-bounded" => &["proved-literal"],
        "frontend" => &FRONTEND_SAME,
        _ => &[],
    }
}

/// The answers that claim the two queries return the same rows under `binding`:
/// [`claims_equivalent`]'s, and beside them the `-unordered` ones, which claim the rows and not
/// their order. These are what a counterexample in the rows contradicts, so they are what an
/// alarm and a `not-equivalent` truth are held against. Lean proves pairs of `INSERT`s, which
/// return no list, so it has no such word.
pub fn claims_rows(axis: &str, binding: &str) -> &'static [&'static str] {
    if GATHERS.contains(&binding) {
        return claims_equivalent(axis, binding);
    }
    // A model is of the plan, so every proof of that plan is held against it, one of a plan
    // lowered under the gather rule included.
    if binding == IR {
        return match axis {
            "sqleq-solver" | "cvc5" => &PROVED_PLAN_WORDS,
            "cvc5-bounded" => &["proved-literal", "proved-literal-unordered", "proved-literal-gather"],
            "frontend" => &[
                "emit-reflexive",
                "reflexive",
                "emit-reflexive-unordered",
                "reflexive-unordered",
                "emit-reflexive-gather",
            ],
            _ => &[],
        };
    }
    match axis {
        "sqleq-solver" | "cvc5" => &PROVED_ROWS_WORDS,
        "cvc5-bounded" => &["proved-literal", "proved-literal-unordered"],
        "frontend" => &FRONTEND_SAME_ROWS,
        _ => claims_equivalent(axis, binding),
    }
}

/// Evidence for an `equivalent-unordered` truth, and for the portfolio's verdict of that name:
/// [`evidence_equivalent`]'s words as they are said of a pair whose order the frontend does not
/// show the same.
pub fn evidence_rows(axis: &str, binding: &str) -> &'static [&'static str] {
    if GATHERS.contains(&binding) {
        return &[];
    }
    match axis {
        "sqleq-solver" | "cvc5" => &PROVED_UNORDERED_WORDS,
        "frontend" => &FRONTEND_SAME_UNORDERED,
        _ => &[],
    }
}

/// Evidence for an equivalent truth: a prover's proof, the frontend finding the two sides one
/// query, or Lean's proof under a gather binding. A claim that is possibly vacuous is not one,
/// which `no-witness` is, and neither is a claim about something other than the pair: cvc5's
/// `proved-sets` is about the set approximation, and cvc5-bounded's `proved-literal` is no prover's
/// word (the search proves nothing, so a pair it alone answers has not been through a prover).
///
/// cvc5's proof under bags is evidence like sqleq-solver's: it decides a
/// `--portfolio` verdict and stands for a pinned pair's truth. What it rests on is said in
/// docs/CVC5.md: sqleq's encoding of the plan, and the bag reasoning of a cvc5 built from a pinned
/// commit of a branch no cvc5 release has yet, with no proof checked. Like every prover's, it is
/// an alarm against a refutation ([`claims_equivalent`]).
pub fn evidence_equivalent(axis: &str, binding: &str) -> &'static [&'static str] {
    if binding == GATHER_COMPUTED {
        return match axis {
            "lean" => &["proved-gather-computed", "proved-gather-generated", "proved-gather"],
            _ => &[],
        };
    }
    if binding == GATHER_GENERATED {
        return match axis {
            "lean" => &["proved-gather-generated", "proved-gather"],
            _ => &[],
        };
    }
    // Under the gather rule only Lean's proof: what a prover or the frontend says of a plan
    // lowered under the rule is a cross-check of the family, and decides nothing of a pair.
    if binding == GATHER {
        return match axis {
            "lean" => &["proved-gather"],
            _ => &[],
        };
    }
    match axis {
        "sqleq-solver" | "cvc5" => &PROVED_WORDS,
        "frontend" => &FRONTEND_SAME,
        _ => &[],
    }
}

/// The answers that claim the opposite of equivalence under `binding`: a counterexample found
/// with `$N` bound alike on both sides, or one found with the `unnest` side's arrays gathered from
/// the `VALUES` side's values; and under the plan's own reading ([`IR`]) a `model` of either cvc5
/// axis, a database on which its two encodings of the plan differ.
pub fn refutes(axis: &str, binding: &str) -> &'static [&'static str] {
    match (axis, binding) {
        ("fuzz", INDEX) => &["counterexample"],
        ("fuzz", GATHER) => &["counterexample-gather"],
        ("cvc5" | "cvc5-bounded", IR) => &["model"],
        _ => &[],
    }
}

/// The answers that claim the two queries do not return one list, and say nothing against their
/// returning the same rows: sqleq-fuzz's `counterexample-order`, an instance on which the two
/// returned the same rows and one of them in an order the other's `ORDER BY` never gives (#474).
/// It contradicts a claim of the order, which a plain proof is ([`claims_equivalent`]), and
/// none of the rows alone ([`claims_rows`]): against `proved-unordered` it is the difference that
/// word leaves open. Found with `$N` bound alike; a pair of the gather rule is two `INSERT`s,
/// which return no list.
pub fn refutes_order(axis: &str, binding: &str) -> &'static [&'static str] {
    match (axis, binding) {
        ("fuzz", INDEX) => &["counterexample-order"],
        _ => &[],
    }
}

/// Never pinnable: each says the run did not get an answer, not what the answer was.
pub const UNPINNABLE: [&str; 2] = ["timeout", "missing"];

/// The frontend flags each `-- catalog:` value asks for, in the order the names are listed.
pub const CATALOGS: [(&str, &[&str]); 3] =
    [("declared", &[]), ("inferred", &["--infer"]), ("inferred-seeded", &["--infer-seeded"])];

pub fn catalog_flags(name: &str) -> Option<&'static [&'static str]> {
    CATALOGS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f)
}

/// The catalog a `-- catalog:` value names, as the library has it: what `sqleq-frontend` lowers
/// against when it reads the header itself ([`crate::check::inputs::single_file_catalog`]), where
/// `sqleq-check` hands it [`catalog_flags`]. Every name of [`CATALOGS`] has one.
pub fn catalog_source(name: &str) -> Option<crate::CatalogSource> {
    match name {
        "declared" => Some(crate::CatalogSource::Declared),
        "inferred" => Some(crate::CatalogSource::Inferred),
        "inferred-seeded" => Some(crate::CatalogSource::InferredSeeded),
        _ => None,
    }
}

pub const MARKER: &str = "!known-unsound";
pub const TEXT_KEYS: [&str; 10] =
    ["truth", "binding", "catalog", "dialect", "cvc5-bound", "origin", "witness", "argument", "id", "note"];

/// The header line that says at which bound the pair's `expect cvc5-bounded:` was blessed: a
/// `no-model` is true of one bound only. `--bless` writes it beside the pin, and `--expect pinned`
/// asks the cvc5-bounded axis about the pair at that bound.
pub const CVC5_BOUND: &str = "cvc5-bound";

/// Python's `str.splitlines()`: every line boundary it knows, and no empty last line for a final
/// terminator. `bless_text` rewrites by line index, so it has to cut the file where the rest of
/// the suite's history cut it.
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = text.char_indices().peekable();
    while let Some((i, ch)) = it.next() {
        let boundary = matches!(
            ch,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !boundary {
            continue;
        }
        out.push(&text[start..i]);
        let mut end = i + ch.len_utf8();
        if ch == '\r' {
            if let Some(&(j, '\n')) = it.peek() {
                it.next();
                end = j + 1;
            }
        }
        start = end;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A directive is `-- key: value` with a lowercase key right after `-- `: one word or two, each
/// `[a-z][a-z0-9-]*`. Prose in the header starts with a capital or with more indentation, so a typo
/// such as `-- expect fuz:` is a lint error instead of a comment nobody reads.
fn directive(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("-- ")?;
    let colon = rest.find(':')?;
    let key = &rest[..colon];
    let mut parts = key.split(' ');
    let ok_word = |w: &str| {
        let mut cs = w.chars();
        matches!(cs.next(), Some('a'..='z'))
            && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    let first = parts.next()?;
    if !ok_word(first) {
        return None;
    }
    if let Some(second) = parts.next() {
        if !ok_word(second) || parts.next().is_some() {
            return None;
        }
    }
    let after = &rest[colon + 1..];
    if after.is_empty() {
        Some((key, ""))
    } else {
        after.strip_prefix(' ').map(|v| (key, v))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub word: String,
    pub marker: bool,
    /// Index into the file's lines.
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub truth: Option<String>,
    pub binding: String,
    pub catalog: String,
    /// The SQL the pair is written in, as [`crate::Dialect::NAMES`] spells it. A truth, a pin and a
    /// witness are all about the pair as this dialect reads it.
    pub dialect: String,
    /// Key -> value, for every [`TEXT_KEYS`] key present.
    pub text: HashMap<String, String>,
    /// Key -> line index, for every directive.
    pub lines: HashMap<String, usize>,
    /// Axis -> pin, in the order the lines appear.
    pub expect: Vec<(String, Pin)>,
    pub errors: Vec<String>,
}

impl Default for Header {
    fn default() -> Header {
        Header {
            truth: None,
            binding: INDEX.to_string(),
            catalog: "declared".to_string(),
            dialect: crate::Dialect::Postgres.name().to_string(),
            text: HashMap::new(),
            lines: HashMap::new(),
            expect: Vec::new(),
            errors: Vec::new(),
        }
    }
}

impl Header {
    pub fn pin(&self, axis: &str) -> Option<&Pin> {
        self.expect.iter().find(|(a, _)| a == axis).map(|(_, p)| p)
    }

    /// The `cvc5-bound:` line's bound, when there is one and it is a number of rows, 1 or more.
    pub fn cvc5_bound(&self) -> Option<u32> {
        self.text.get(CVC5_BOUND)?.parse().ok().filter(|n| *n >= 1)
    }
}

/// The index of the first line past the leading comment block -- the same rule as
/// `tests/lean/examples.rs`: comment lines and blank lines, up to the first SQL.
fn block_end(lines: &[&str]) -> usize {
    lines.iter().position(|ln| !(ln.starts_with("--") || ln.trim().is_empty())).unwrap_or(lines.len())
}

/// Read the directives in the leading comment block. Grammar errors are collected in `errors`, not
/// raised: a malformed case is reported beside the others, not instead of them.
pub fn parse_header(text: &str) -> Header {
    let mut h = Header::default();
    let lines = splitlines(text);
    let end = block_end(&lines);
    for (i, raw) in lines.iter().enumerate() {
        let Some((key, value)) = directive(raw.trim_end()) else { continue };
        let value = value.trim();
        if i >= end {
            // A directive below the SQL would be silently ignored, which for a pin is worse than an
            // error: the case would look pinned and check nothing.
            if TEXT_KEYS.contains(&key) || key.starts_with("expect ") {
                h.errors.push(format!("line {}: `{key}:` below the first SQL line is not read", i + 1));
            }
            continue;
        }
        if h.lines.contains_key(key) {
            h.errors.push(format!("line {}: duplicate `{key}:`", i + 1));
            continue;
        }
        h.lines.insert(key.to_string(), i);
        if let Some(axis) = key.strip_prefix("expect ") {
            let axis = canonical_axis(axis);
            if h.pin(axis).is_some() {
                h.errors.push(format!("line {}: a second `expect` line for `{axis}`", i + 1));
                continue;
            }
            if let Some((_, what)) = REMOVED_AXES.iter().find(|(name, _)| *name == axis) {
                // Named, so that a pair file written before the axis went says what to do.
                h.errors.push(format!("line {}: the axis `{axis}`, {what}, was removed; delete the line", i + 1));
                continue;
            }
            if !AXES.contains(&axis) {
                h.errors.push(format!("line {}: unknown axis `{axis}` (one of {})", i + 1, AXES.join(", ")));
                continue;
            }
            let parts: Vec<&str> = value.split_whitespace().collect();
            let marker = parts.contains(&MARKER);
            let ws: Vec<&str> = parts.into_iter().filter(|p| *p != MARKER).collect();
            if ws.len() != 1 {
                h.errors.push(format!(
                    "line {}: `expect {axis}:` takes one word, then optionally {MARKER}",
                    i + 1
                ));
                continue;
            }
            let word = ws[0];
            if !words(axis).contains(&word) {
                let why = if UNPINNABLE.contains(&word) {
                    "is never pinnable: it says the run got no answer".to_string()
                } else {
                    format!("is not one of {}", words(axis).join(", "))
                };
                h.errors.push(format!("line {}: `{word}` {why}", i + 1));
                continue;
            }
            h.expect.push((axis.to_string(), Pin { word: word.to_string(), marker, line: i }));
        } else if TEXT_KEYS.contains(&key) {
            h.text.insert(key.to_string(), value.to_string());
            match key {
                "truth" => h.truth = Some(value.to_string()),
                "catalog" => h.catalog = value.to_string(),
                "dialect" => h.dialect = value.to_string(),
                "binding" => h.binding = value.to_string(),
                _ => {}
            }
        } else {
            h.errors.push(format!("line {}: unknown directive `{key}:`", i + 1));
        }
    }
    h
}

/// Whether an answer is impossible for a pair of this truth -- a soundness failure of that axis
/// (or of the frontend feeding it), as opposed to a capability move. An axis answering under
/// another binding than the one the truth is stated under contradicts nothing.
///
/// A `not-equivalent` pair's rows differ, so any claim of the same rows contradicts it, a
/// `-unordered` one included. An `equivalent-unordered` pair's rows are the same and its two lists
/// are not, so a counterexample in the rows contradicts it, and so does a claim of the order: a
/// plain proof. A `-unordered` proof of an `equivalent` pair contradicts nothing: it claims less
/// than is true. A counterexample in the order ([`refutes_order`]) contradicts an `equivalent`
/// pair, whose two lists are one, and no other: it is what an `equivalent-unordered` pair's
/// truth says there is, and on a `not-equivalent` pair it is one instance whose rows agree.
pub fn contradicts(truth: Option<&str>, axis: &str, word: &str, binding: &str) -> bool {
    if !axis_bindings(axis).contains(&binding) {
        return false;
    }
    match truth {
        Some(NOT_EQUIVALENT) => claims_rows(axis, binding).contains(&word),
        Some(EQUIVALENT_UNORDERED) => {
            claims_equivalent(axis, binding).contains(&word) || refutes(axis, binding).contains(&word)
        }
        Some(EQUIVALENT) => {
            refutes(axis, binding).contains(&word) || refutes_order(axis, binding).contains(&word)
        }
        _ => false,
    }
}

/// Every grammar error, then the rules that make a case worth having: a truth, a reason for being
/// here, evidence for the truth, and no marker that excuses nothing.
pub fn lint(h: &Header) -> Vec<String> {
    let mut errs = h.errors.clone();
    let truth = h.truth.as_deref();
    match truth {
        None => errs.push("no `truth:` line".to_string()),
        Some(t) if !TRUTHS.contains(&t) => {
            errs.push(format!("`truth: {t}` is not one of {}", TRUTHS.join(", ")))
        }
        _ => {}
    }
    if catalog_flags(&h.catalog).is_none() {
        let names: Vec<&str> = CATALOGS.iter().map(|(n, _)| *n).collect();
        errs.push(format!("`catalog: {}` is not one of {}", h.catalog, names.join(", ")));
    }
    if crate::Dialect::parse(&h.dialect).is_none() {
        errs.push(format!("`dialect: {}` is not one of {}", h.dialect, crate::Dialect::NAMES.join(", ")));
    }
    if !BINDINGS.contains(&h.binding.as_str()) {
        errs.push(format!("`binding: {}` is not one of {}", h.binding, BINDINGS.join(", ")));
    }
    if let Some(v) = h.text.get(CVC5_BOUND).filter(|_| h.cvc5_bound().is_none()) {
        errs.push(format!("`{CVC5_BOUND}: {v}` is not a number of rows, 1 or more"));
    }
    // A cvc5-bounded answer holds at one bound, so its pin carries that bound. `--bless` writes it;
    // a pin without one was written by hand, and would be asked at whatever bound a run has.
    if h.expect.iter().any(|(axis, _)| axis == "cvc5-bounded") && !h.text.contains_key(CVC5_BOUND) {
        errs.push(format!("`expect cvc5-bounded:` with no `{CVC5_BOUND}:` line naming the bound it holds at"));
    }
    if h.text.get("origin").is_none_or(|o| o.is_empty()) {
        errs.push("no `origin:` line saying why this pair is pinned".to_string());
    }
    let truth_word = truth.unwrap_or("None");
    for (axis, pin) in &h.expect {
        let contra = contradicts(truth, axis, &pin.word, &h.binding);
        if pin.marker && !contra {
            errs.push(format!(
                "`expect {axis}: {}` carries {MARKER}, but that answer does not contradict `truth: {truth_word}`",
                pin.word
            ));
        }
        // --bless never writes one of these, so it was written by hand. Caught here, it fails every
        // run, including the CI runs that do not ask that axis.
        if contra && !pin.marker {
            errs.push(format!(
                "`expect {axis}: {}` contradicts `truth: {truth_word}`; mark it {MARKER} if that is a known bug",
                pin.word
            ));
        }
    }
    // Evidence for the truth counts only from an axis answering under the pair's binding.
    let says = |ws: &dyn Fn(&str) -> &'static [&'static str]| {
        h.expect.iter().any(|(a, p)| {
            ws(a).contains(&p.word.as_str()) && !p.marker && axis_bindings(a).contains(&h.binding.as_str())
        })
    };
    let gather = GATHERS.contains(&h.binding.as_str());
    let has = |k: &str| h.text.get(k).is_some_and(|v| !v.is_empty());
    if truth == Some(NOT_EQUIVALENT) && !says(&|a| refutes(a, &h.binding)) && !has("witness") {
        errs.push(match refutes("fuzz", &h.binding) {
            [word] => format!("a non-equivalent pair needs `expect fuzz: {word}` or a `witness:`"),
            _ => "a non-equivalent pair needs a `witness:`".to_string(),
        });
    }
    // The same rows, and not one list: a proof of the rows, and a word on how the two lists differ.
    // The gather bindings are stated of `INSERT`s, which return none.
    if truth == Some(EQUIVALENT_UNORDERED) {
        if gather {
            errs.push(format!("`truth: {EQUIVALENT_UNORDERED}` is about the order of the rows two queries return, and `binding: {}` is stated of two INSERTs", h.binding));
        } else {
            if !says(&|a| evidence_rows(a, &h.binding)) && !has("argument") {
                errs.push(
                    "an equivalent-unordered pair needs a prover's `proved-unordered` pin, the frontend's \
                     `reflexive-unordered` or `emit-reflexive-unordered`, or an `argument:`"
                        .to_string(),
                );
            }
            if !says(&|a| refutes_order(a, &h.binding)) && !has("witness") {
                errs.push(
                    "an equivalent-unordered pair needs `expect fuzz: counterexample-order` or a `witness:` saying \
                     how the two orders differ"
                        .to_string(),
                );
            }
        }
    }
    if truth == Some(EQUIVALENT) && !says(&|a| evidence_equivalent(a, &h.binding)) && !has("argument") {
        let proved = match h.binding.as_str() {
            GATHER_COMPUTED => "proved-gather-computed",
            GATHER_GENERATED => "proved-gather-generated",
            _ => "proved-gather",
        };
        errs.push(if gather {
            format!("an equivalent pair needs `expect lean: {proved}` or an `argument:`")
        } else {
            "an equivalent pair needs a prover's `proved` pin, the frontend's `reflexive` or \
             `emit-reflexive`, or an `argument:`"
                .to_string()
        });
    }
    errs
}

// Judgement states. Only OK and KNOWN pass.
/// The pin holds.
pub const OK: &str = "ok";
/// A pinned `!known-unsound` answer, still reproducing.
pub const KNOWN: &str = "known";
/// The answer moved (either way); `--bless` takes it.
pub const CHANGED: &str = "changed";
/// The axis ran and the case has no line for it; `--bless` adds one.
pub const UNPINNED: &str = "unpinned";
/// A `!known-unsound` line whose bug no longer reproduces; `--bless` drops it.
pub const STALE: &str = "stale-marker";
/// The answer contradicts truth and nobody said that is known.
pub const INVARIANT: &str = "invariant";
/// `timeout` / `missing`: there is no answer to pin.
pub const UNANSWERED: &str = "unanswered";
pub const PASSING: [&str; 2] = [OK, KNOWN];
pub const BLESSABLE: [&str; 3] = [CHANGED, UNPINNED, STALE];

#[derive(Clone, Debug)]
pub struct Judgement {
    pub axis: String,
    pub state: &'static str,
    pub observed: String,
    pub pin: Option<Pin>,
    pub note: String,
}

impl Judgement {
    pub fn passed(&self) -> bool {
        PASSING.contains(&self.state)
    }
}

/// Compare what each axis that ran said (`observed`: axis -> (word, note)) with the pins. Axes that
/// did not run are not judged at all: their lines are neither checked nor stale.
pub fn judge(h: &Header, observed: &HashMap<String, (String, String)>) -> Vec<Judgement> {
    let mut out = Vec::new();
    for axis in AXES {
        let Some((word, note)) = observed.get(axis) else { continue };
        let pin = h.pin(axis);
        let state = if UNPINNABLE.contains(&word.as_str()) {
            UNANSWERED
        } else if contradicts(h.truth.as_deref(), axis, word, &h.binding) {
            match pin {
                Some(p) if p.marker => {
                    if &p.word == word {
                        KNOWN
                    } else {
                        CHANGED
                    }
                }
                _ => INVARIANT,
            }
        } else {
            match pin {
                None => UNPINNED,
                Some(p) if p.marker => STALE,
                Some(p) if &p.word != word => CHANGED,
                Some(_) => OK,
            }
        };
        out.push(Judgement {
            axis: axis.to_string(),
            state,
            observed: word.clone(),
            pin: pin.cloned(),
            note: note.clone(),
        });
    }
    out
}

fn rank(axis: &str) -> usize {
    AXES.iter().position(|a| *a == axis).unwrap_or(AXES.len())
}

/// The file with its `expect` lines brought up to date, and nothing else touched.
///
/// Only blessable judgements are written. A line that exists is rewritten in place, which is
/// where the lines this call inserts above it have moved it. A missing one
/// goes in canonical axis order among the `expect` lines already there -- after the last one for an
/// earlier axis, else before the first one for a later axis, else after `truth:` -- so the order
/// does not depend on which axes were blessed first. A marker survives only while its contradiction
/// does, and is never added. Line endings and the final newline are kept, so a second bless is a
/// no-op.
/// `bound` is the bound the cvc5-bounded axis was asked at, when it was: a `cvc5-bound:` line with
/// it goes beside that axis's pin ([`CVC5_BOUND`]), replacing one that is there.
pub fn bless_text(text: &str, h: &Header, judgements: &[Judgement], bound: Option<u32>) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = splitlines(text).into_iter().map(str::to_string).collect();
    let trailing = text.ends_with('\n') || text.ends_with('\r');
    let mut at_line: Vec<(String, usize)> = h.expect.iter().map(|(a, p)| (a.clone(), p.line)).collect();
    let mut sorted: Vec<&Judgement> = judgements.iter().collect();
    sorted.sort_by_key(|j| rank(&j.axis));
    for j in sorted {
        if !BLESSABLE.contains(&j.state) {
            continue;
        }
        let keep_marker = j.pin.as_ref().is_some_and(|p| p.marker)
            && contradicts(h.truth.as_deref(), &j.axis, &j.observed, &h.binding);
        let new = format!("-- expect {}: {}{}", j.axis, j.observed, if keep_marker { format!(" {MARKER}") } else { String::new() });
        if let Some(p) = &j.pin {
            // Where the line is now: one inserted above it for an earlier axis has moved it down.
            let at = at_line.iter().find(|(a, _)| *a == j.axis).map_or(p.line, |(_, n)| *n);
            lines[at] = new;
            continue;
        }
        let r = rank(&j.axis);
        let before = at_line.iter().filter(|(a, _)| rank(a) < r).map(|(_, n)| *n).max();
        let after = at_line.iter().filter(|(a, _)| rank(a) > r).map(|(_, n)| *n).min();
        let at = match (before, after) {
            (Some(b), _) => b + 1,
            (None, Some(a)) => a,
            // Python's `h.lines.get("truth", -1) + 1`: with no `truth:` line, the very top.
            (None, None) => h.lines.get("truth").map_or(0, |t| t + 1),
        };
        lines.insert(at, new);
        for (_, n) in at_line.iter_mut() {
            if *n >= at {
                *n += 1;
            }
        }
        at_line.retain(|(a, _)| a != &j.axis);
        at_line.push((j.axis.clone(), at));
    }
    // The bound beside the cvc5-bounded pin, whenever that axis answered and the pair has the pin:
    // written always, the default included, so that no reader has to know it.
    let answered = judgements.iter().any(|j| j.axis == "cvc5-bounded" && !UNPINNABLE.contains(&j.observed.as_str()));
    let pin_at = |lines: &[String]| lines.iter().position(|l| l.starts_with("-- expect cvc5-bounded:"));
    if let (Some(n), true, Some(p)) = (bound, answered, pin_at(&lines)) {
        let new = format!("-- {CVC5_BOUND}: {n}");
        match lines.iter().position(|l| directive(l.trim_end()).is_some_and(|(k, _)| k == CVC5_BOUND)) {
            Some(b) => lines[b] = new,
            None => lines.insert(p + 1, new),
        }
    }
    let out = lines.join(nl);
    if trailing {
        out + nl
    } else {
        out
    }
}

/// Replace the file atomically, and only when its bytes would change.
pub fn write_if_changed(path: &Path, text: &str) -> std::io::Result<bool> {
    if std::fs::read(path)? == text.as_bytes() {
        return Ok(false);
    }
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (tmp, mut f) = crate::check::util::create_unique(|suffix| dir.join(format!(".{name}.{suffix}")))?;
    let result = (|| {
        f.write_all(text.as_bytes())?;
        drop(f);
        let mode = std::fs::metadata(path)?.permissions();
        std::fs::set_permissions(&tmp, mode)?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|()| true)
}

fn glyph(state: &str) -> &'static str {
    match state {
        OK => "✓",
        KNOWN => "≈",
        CHANGED | STALE => "✗",
        UNPINNED => "+",
        INVARIANT => "‼",
        UNANSWERED => "⏱",
        _ => "?",
    }
}

/// One table cell: what the axis said, and how that compares with the pin.
pub fn cell(j: Option<&Judgement>) -> String {
    let Some(j) = j else { return "·".to_string() };
    let g = glyph(j.state);
    match &j.pin {
        Some(p) if j.state == CHANGED || j.state == STALE => format!("{g} {}→{}", p.word, j.observed),
        _ => format!("{g} {}", j.observed),
    }
}

/// The one-line reason a judgement failed, with what to do about it.
pub fn explain(j: &Judgement, truth: Option<&str>) -> String {
    let pinned = j.pin.as_ref().map_or("None", |p| p.word.as_str());
    let truth = truth.unwrap_or("None");
    let (axis, observed) = (&j.axis, &j.observed);
    match j.state {
        INVARIANT => format!(
            "{axis} says `{observed}` on a pair whose truth is `{truth}` — a soundness failure; --bless will \
             not pin it. Fix the bug, or mark the line {MARKER} and file an issue."
        ),
        UNANSWERED => format!("{axis} gave no answer (`{observed}`); shrink the case or raise --timeout."),
        STALE => format!(
            "{axis}: the {MARKER} answer `{pinned}` no longer reproduces (now `{observed}`); --bless drops the marker."
        ),
        UNPINNED => format!("{axis}: no `expect {axis}:` line; --bless adds `{observed}`."),
        _ => format!("{axis}: pinned `{pinned}`, now `{observed}`; --bless takes the new answer."),
    }
}

#[cfg(test)]
mod tests {
    //! Ported table for table from the Python suite's tests.

    use super::*;

    pub(crate) const LICENCE: &str = "-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.
";
    const SQL: &str = "create table \"t\" (\"a\" INTEGER);\nSELECT \"a\" FROM \"t\";\nSELECT \"a\" FROM \"t\" WHERE \"a\" = 1;\n";

    fn pair_sql(directives: &[&str], sql: &str) -> String {
        let mut s = format!("{LICENCE}\n");
        for d in directives {
            s.push_str(d);
            s.push('\n');
        }
        s.push('\n');
        s.push_str(sql);
        s
    }

    fn pair(directives: &[&str]) -> String {
        pair_sql(directives, SQL)
    }

    const NEQ_OK: [&str; 3] = ["-- truth: not-equivalent", "-- origin: a test", "-- witness: t = {(0)}"];
    const EQ_OK: [&str; 3] = ["-- truth: equivalent", "-- origin: a test", "-- argument: because"];

    fn with(base: &[&'static str], more: &[&'static str]) -> Vec<&'static str> {
        base.iter().chain(more).copied().collect()
    }

    fn errors(directives: &[&str]) -> Vec<String> {
        lint(&parse_header(&pair(directives)))
    }

    fn assert_lints(needle: &str, directives: &[&str]) {
        let errs = errors(directives);
        assert!(errs.iter().any(|e| e.contains(needle)), "no {needle:?} in {errs:?} for {directives:?}");
    }

    /// An axis that is gone: a pair file that still pins it is told what to do, whatever the
    /// line says.
    #[test]
    fn an_expect_line_for_a_removed_axis_says_so() {
        for (line, needle) in [
            (
                "-- expect sqlsolver-jvm: no-proof",
                "the axis `sqlsolver-jvm`, the JVM fork of the original SQLSolver, was removed; delete the line",
            ),
            ("-- expect qed: no-proof", "the axis `qed`, the QED prover, was removed; delete the line"),
            ("-- expect qed: proved !known-unsound", "the axis `qed`, the QED prover, was removed; delete the line"),
        ] {
            let errs = errors(&with(&NEQ_OK, &[line]));
            assert_eq!(errs.len(), 1, "{line}: {errs:?}");
            assert!(errs[0].contains(needle), "{line}: {errs:?}");
        }
        for (name, _) in REMOVED_AXES {
            assert!(!AXES.contains(&name), "{name}");
        }
    }

    #[test]
    fn a_complete_header_is_clean() {
        assert_eq!(errors(&with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"])), Vec::<String>::new());
        assert_eq!(errors(&with(&EQ_OK, &["-- expect fuzz: no-counterexample"])), Vec::<String>::new());
    }

    #[test]
    fn the_licence_and_prose_are_not_directives() {
        let h = parse_header(&pair(&with(&NEQ_OK, &["-- A sentence: with a colon in it."])));
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        let mut keys: Vec<&String> = h.lines.keys().collect();
        keys.sort();
        assert_eq!(keys, ["origin", "truth", "witness"]);
    }

    #[test]
    fn lint_rows() {
        let rows: Vec<(&str, Vec<&str>)> = vec![
            ("no `truth:` line", vec!["-- origin: x", "-- witness: w"]),
            ("is not one of", vec!["-- truth: maybe", "-- origin: x", "-- argument: a"]),
            ("no `origin:` line", vec!["-- truth: equivalent", "-- argument: a"]),
            ("unknown axis `fuz`", with(&NEQ_OK, &["-- expect fuz: counterexample"])),
            ("unknown directive `remark:`", with(&NEQ_OK, &["-- remark: hello"])),
            ("duplicate `expect sqleq-solver:`", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof", "-- expect sqleq-solver: no-proof"])),
            ("`proven` is not one of", with(&NEQ_OK, &["-- expect sqleq-solver: proven"])),
            ("never pinnable", with(&NEQ_OK, &["-- expect sqleq-solver: timeout"])),
            ("takes one word", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof extra"])),
            ("does not contradict", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof !known-unsound"])),
            ("does not contradict", with(&EQ_OK, &["-- expect sqleq-solver: proved !known-unsound"])),
            (
                "needs `expect fuzz: counterexample` or a `witness:`",
                vec!["-- truth: not-equivalent", "-- origin: x", "-- expect fuzz: no-counterexample"],
            ),
            (
                "needs a prover's `proved` pin, the frontend's `reflexive` or `emit-reflexive`, or an `argument:`",
                vec!["-- truth: equivalent", "-- origin: x", "-- expect sqleq-solver: no-proof"],
            ),
            (
                "needs a prover's `proved` pin, the frontend's `reflexive` or `emit-reflexive`, or an `argument:`",
                // A proof that is itself marked unsound is no evidence for anything.
                vec!["-- truth: equivalent", "-- origin: x", "-- expect fuzz: counterexample"],
            ),
            ("`catalog: guessed` is not one of", with(&EQ_OK, &["-- catalog: guessed"])),
            ("`binding: sideways` is not one of", with(&EQ_OK, &["-- binding: sideways"])),
            ("`cvc5-bound: 0` is not a number of rows", with(&NEQ_OK, &["-- cvc5-bound: 0"])),
            ("`cvc5-bound: three` is not a number of rows", with(&NEQ_OK, &["-- cvc5-bound: three"])),
            ("with no `cvc5-bound:` line", with(&NEQ_OK, &["-- expect cvc5-bounded: no-model"])),
            // A contradicting pin can only have been written by hand; it is caught without the axis.
            ("contradicts `truth: not-equivalent`", with(&NEQ_OK, &["-- expect sqleq-solver: proved"])),
            ("contradicts `truth: equivalent`", with(&EQ_OK, &["-- expect fuzz: counterexample"])),
            (
                "contradicts `truth: not-equivalent`",
                with(&NEQ_OK, &["-- binding: gather", "-- expect lean: no-witness"]),
            ),
            // Under the gather rule a counterexample found with `$N` bound alike is no evidence...
            (
                "a non-equivalent pair needs `expect fuzz: counterexample-gather` or a `witness:`",
                vec!["-- truth: not-equivalent", "-- binding: gather", "-- origin: x", "-- expect fuzz: counterexample"],
            ),
            // ...under its generated form sqleq-fuzz answers nothing, so only a written witness is...
            (
                "a non-equivalent pair needs a `witness:`",
                vec!["-- truth: not-equivalent", "-- binding: gather-generated", "-- origin: x"],
            ),
            // ...and a gather counterexample contradicts a gather truth, as `counterexample` does an index one.
            (
                "contradicts `truth: equivalent`",
                with(&EQ_OK, &["-- binding: gather", "-- expect fuzz: counterexample-gather"]),
            ),
            (
                "needs `expect lean: proved-gather` or an `argument:`",
                vec!["-- truth: equivalent", "-- binding: gather", "-- origin: x", "-- expect sqleq-solver: proved"],
            ),
            (
                "needs `expect lean: proved-gather` or an `argument:`",
                vec!["-- truth: equivalent", "-- binding: gather", "-- origin: x", "-- expect lean: no-witness"],
            ),
            // Under `gather` a generated proof claims less than the truth, so it is no evidence...
            (
                "needs `expect lean: proved-gather` or an `argument:`",
                vec![
                    "-- truth: equivalent",
                    "-- binding: gather",
                    "-- origin: x",
                    "-- expect lean: proved-gather-generated",
                ],
            ),
            // ...under `gather-generated` it is, but its possibly vacuous form is not...
            (
                "needs `expect lean: proved-gather-generated` or an `argument:`",
                vec![
                    "-- truth: equivalent",
                    "-- binding: gather-generated",
                    "-- origin: x",
                    "-- expect lean: no-witness-generated",
                ],
            ),
            // ...and either form contradicts a non-equivalent truth.
            (
                "contradicts `truth: not-equivalent`",
                with(&NEQ_OK, &["-- binding: gather-generated", "-- expect lean: no-witness-generated"]),
            ),
            // A computed proof claims less than either stronger binding's truth, so it is evidence
            // under neither...
            (
                "needs `expect lean: proved-gather` or an `argument:`",
                vec!["-- truth: equivalent", "-- binding: gather", "-- origin: x", "-- expect lean: proved-gather-computed"],
            ),
            (
                "needs `expect lean: proved-gather-generated` or an `argument:`",
                vec![
                    "-- truth: equivalent",
                    "-- binding: gather-generated",
                    "-- origin: x",
                    "-- expect lean: proved-gather-computed",
                ],
            ),
            // ...its possibly vacuous form is none under its own...
            (
                "needs `expect lean: proved-gather-computed` or an `argument:`",
                vec![
                    "-- truth: equivalent",
                    "-- binding: gather-computed",
                    "-- origin: x",
                    "-- expect lean: no-witness-computed",
                ],
            ),
            // ...where sqleq-fuzz answers nothing, and every Lean proof contradicts the other truth.
            (
                "a non-equivalent pair needs a `witness:`",
                vec!["-- truth: not-equivalent", "-- binding: gather-computed", "-- origin: x"],
            ),
            (
                "contradicts `truth: not-equivalent`",
                with(&NEQ_OK, &["-- binding: gather-computed", "-- expect lean: no-witness-computed"]),
            ),
            (
                "contradicts `truth: not-equivalent`",
                with(&NEQ_OK, &["-- binding: gather-computed", "-- expect lean: proved-gather-generated"]),
            ),
            (
                "contradicts `truth: not-equivalent`",
                with(&NEQ_OK, &["-- binding: gather-generated", "-- expect lean: proved-gather"]),
            ),
        ];
        for (needle, directives) in rows {
            assert_lints(needle, &directives);
        }
    }

    #[test]
    fn evidence_from_an_axis_replaces_a_written_one() {
        let none = Vec::<String>::new();
        assert_eq!(errors(&["-- truth: not-equivalent", "-- origin: x", "-- expect fuzz: counterexample"]), none);
        assert_eq!(errors(&["-- truth: equivalent", "-- origin: x", "-- expect sqleq-solver: proved"]), none);
        // cvc5's proof under bags is a prover's proof. The bounded search's literal word is not:
        // the search proves nothing.
        assert_eq!(errors(&["-- truth: equivalent", "-- origin: x", "-- expect cvc5: proved"]), none);
        let bounded =
            ["-- truth: equivalent", "-- origin: x", "-- expect cvc5-bounded: proved-literal", "-- cvc5-bound: 3"];
        assert!(errors(&bounded).iter().any(|e| e.contains("an equivalent pair needs")));
        // Under a gather binding a prover's word is a cross-check of the family and evidence for
        // no pair: not its proof with `$N` bound alike, which is of another relation, and not
        // its proof of the plan the frontend lowers under the rule either.
        for pin in [
            "-- expect cvc5: proved",
            "-- expect cvc5: proved-gather",
            "-- expect sqleq-solver: proved-literal-gather",
            "-- expect frontend: emit-reflexive-gather",
        ] {
            let gathered = ["-- truth: equivalent", "-- binding: gather", "-- origin: x", pin];
            let errs = errors(&gathered);
            assert!(errs.iter().any(|e| e.contains("an equivalent pair needs `expect lean: proved-gather`")), "{pin}: {errs:?}");
        }
        // Beside Lean's proof it is an ordinary pin.
        let both = [
            "-- truth: equivalent",
            "-- binding: gather",
            "-- origin: x",
            "-- expect frontend: emit-reflexive-gather",
            "-- expect sqleq-solver: proved-literal-gather",
            "-- expect cvc5: proved-gather",
            "-- expect lean: proved-gather",
        ];
        assert_eq!(errors(&both), none);
        assert_eq!(
            errors(&["-- truth: equivalent", "-- binding: gather", "-- origin: x", "-- expect lean: proved-gather"]),
            none
        );
        assert_eq!(
            errors(&["-- truth: not-equivalent", "-- binding: gather", "-- origin: x", "-- expect fuzz: counterexample-gather"]),
            none
        );
        assert_eq!(
            errors(&[
                "-- truth: equivalent",
                "-- binding: gather-generated",
                "-- origin: x",
                "-- expect lean: proved-gather-generated"
            ]),
            none
        );
        // Under `gather-computed` a computed proof is the evidence, and a stronger proof is too.
        for proved in ["proved-gather-computed", "proved-gather-generated", "proved-gather"] {
            let expect = format!("-- expect lean: {proved}");
            assert_eq!(errors(&["-- truth: equivalent", "-- binding: gather-computed", "-- origin: x", &expect]), none);
        }
    }

    #[test]
    fn an_axis_under_the_other_binding_contradicts_nothing() {
        // A prover's proof with `$N` bound alike says nothing of a gather pair, and its proof of a
        // plan lowered under the gather rule nothing of an index one; Lean has nothing to say
        // about an index pair, and each of sqleq-fuzz's counterexamples is about its own binding
        // only.
        let none = Vec::<String>::new();
        assert_eq!(errors(&with(&NEQ_OK, &["-- binding: gather", "-- expect sqleq-solver: proved"])), none);
        assert_eq!(errors(&with(&NEQ_OK, &["-- expect sqleq-solver: proved-gather"])), none);
        assert_eq!(errors(&with(&NEQ_OK, &["-- expect frontend: emit-reflexive-gather"])), none);
        assert_eq!(
            errors(&[
                "-- truth: equivalent",
                "-- binding: gather",
                "-- origin: x",
                "-- argument: a",
                "-- expect fuzz: counterexample"
            ]),
            none
        );
        assert_eq!(errors(&with(&NEQ_OK, &["-- expect lean: proved-gather"])), none);
        assert_eq!(errors(&with(&EQ_OK, &["-- expect fuzz: counterexample-gather"])), none);
    }

    #[test]
    fn the_frontends_reflexive_answers_are_evidence_on_their_own() {
        for word in FRONTEND_SAME {
            let pin = format!("-- expect frontend: {word}");
            let directives = ["-- truth: equivalent", "-- origin: a test", pin.as_str()];
            assert_eq!(errors(&directives), Vec::<String>::new(), "{word}");
        }
        let refused = ["-- truth: equivalent", "-- origin: a test", "-- expect frontend: refuse:unsupported"];
        assert!(errors(&refused).iter().any(|e| e.contains("an equivalent pair needs")));
    }

    #[test]
    fn a_pin_below_the_sql_is_an_error_not_a_comment() {
        let errs = lint(&parse_header(&pair_sql(&NEQ_OK, &format!("{SQL}-- expect sqleq-solver: no-proof\n"))));
        assert!(errs.iter().any(|e| e.contains("below the first SQL line")), "{errs:?}");
    }

    #[test]
    fn a_marker_on_a_real_contradiction_is_clean() {
        for directives in [
            with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]),
            with(&NEQ_OK, &["-- expect frontend: emit-reflexive !known-unsound"]),
            with(&NEQ_OK, &["-- expect frontend: reflexive !known-unsound"]),
            with(&EQ_OK, &["-- expect fuzz: counterexample !known-unsound"]),
        ] {
            assert_eq!(errors(&directives), Vec::<String>::new(), "{directives:?}");
        }
    }

    #[test]
    fn the_old_name_of_sqleq_solvers_axis_is_read_as_the_new_one() {
        let h = parse_header(&pair(&with(&NEQ_OK, &["-- expect sqlsolver-rust: no-proof"])));
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        assert!(h.pin("sqleq-solver").is_some());
        assert_eq!(canonical_axis("sqlsolver-rust"), "sqleq-solver");
    }

    #[test]
    fn both_spellings_in_one_header_are_one_axis_twice() {
        let h = parse_header(&pair(&with(
            &NEQ_OK,
            &["-- expect sqleq-solver: no-proof", "-- expect sqlsolver-rust: no-proof"],
        )));
        assert!(h.errors.iter().any(|e| e.contains("second `expect` line for `sqleq-solver`")), "{:?}", h.errors);
    }

    fn obs(axis: &str, word: &str) -> HashMap<String, (String, String)> {
        HashMap::from([(axis.to_string(), (word.to_string(), String::new()))])
    }

    fn judge_one(observed: &HashMap<String, (String, String)>, directives: &[&str]) -> Vec<(String, &'static str)> {
        let h = parse_header(&pair(directives));
        judge(&h, observed).into_iter().map(|j| (j.axis, j.state)).collect()
    }

    /// (label, header directives, (axis, observed word), expected state)
    type JudgeRow<'a> = (&'a str, Vec<&'a str>, (&'a str, &'a str), &'a str);

    #[test]
    fn judge_rows() {
        let rows: Vec<JudgeRow> = vec![
            ("holds", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"]), ("sqleq-solver", "no-proof"), OK),
            // The ratchet: an improvement is a movement too, and fails until blessed.
            ("improvement", with(&EQ_OK, &["-- expect sqleq-solver: no-proof"]), ("sqleq-solver", "proved"), CHANGED),
            ("regression", with(&EQ_OK, &["-- expect sqleq-solver: proved"]), ("sqleq-solver", "no-proof"), CHANGED),
            ("unpinned", NEQ_OK.to_vec(), ("sqleq-solver", "no-proof"), UNPINNED),
            ("false proof", NEQ_OK.to_vec(), ("sqleq-solver", "proved"), INVARIANT),
            ("false proof over a pin", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"]), ("sqleq-solver", "proved-literal"), INVARIANT),
            ("lowered alike", NEQ_OK.to_vec(), ("frontend", "emit-reflexive"), INVARIANT),
            ("refused, but alike", NEQ_OK.to_vec(), ("frontend", "reflexive"), INVARIANT),
            ("a refusal, not alike", NEQ_OK.to_vec(), ("frontend", "refuse:unsupported"), UNPINNED),
            ("false refutation", EQ_OK.to_vec(), ("fuzz", "counterexample"), INVARIANT),
            ("known", with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]), ("sqleq-solver", "proved"), KNOWN),
            (
                "known, another word",
                with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]),
                ("sqleq-solver", "proved-literal"),
                CHANGED,
            ),
            ("fixed", with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]), ("sqleq-solver", "no-proof"), STALE),
            ("timeout", with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"]), ("sqleq-solver", "timeout"), UNANSWERED),
            ("missing", NEQ_OK.to_vec(), ("sqleq-solver", "missing"), UNANSWERED),
            ("lean false proof", with(&NEQ_OK, &["-- binding: gather"]), ("lean", "proved-gather"), INVARIANT),
            ("lean vacuous false proof", with(&NEQ_OK, &["-- binding: gather"]), ("lean", "no-witness"), INVARIANT),
            ("lean on an index pair", NEQ_OK.to_vec(), ("lean", "proved-gather"), UNPINNED),
            // A proof with `$N` bound alike is of another relation than a gather truth...
            ("prover on a gather pair", with(&NEQ_OK, &["-- binding: gather"]), ("cvc5", "proved"), UNPINNED),
            ("second prover on a gather pair", with(&NEQ_OK, &["-- binding: gather"]), ("sqleq-solver", "proved"), UNPINNED),
            // ...and a proof of the plan the frontend lowers under the rule is of that truth's:
            // false where the pair is not equivalent under it, whoever says it.
            ("false gather proof", with(&NEQ_OK, &["-- binding: gather"]), ("sqleq-solver", "proved-gather"), INVARIANT),
            ("false literal gather proof", with(&NEQ_OK, &["-- binding: gather"]), ("cvc5", "proved-literal-gather"), INVARIANT),
            (
                "false bounded literal gather proof",
                with(&NEQ_OK, &["-- binding: gather"]),
                ("cvc5-bounded", "proved-literal-gather"),
                INVARIANT,
            ),
            ("one plan twice under the rule", with(&NEQ_OK, &["-- binding: gather"]), ("frontend", "emit-reflexive-gather"), INVARIANT),
            ("two plans under the rule", with(&NEQ_OK, &["-- binding: gather"]), ("frontend", "emit-gather"), UNPINNED),
            ("gather proof of an equivalent gather pair", with(&EQ_OK, &["-- binding: gather"]), ("cvc5", "proved-gather"), UNPINNED),
            ("gather proof of an index pair", NEQ_OK.to_vec(), ("sqleq-solver", "proved-gather"), UNPINNED),
            ("one plan twice under the rule, of an index pair", NEQ_OK.to_vec(), ("frontend", "emit-reflexive-gather"), UNPINNED),
            // A plan lowered under the rule is of a pair with no generated or computed cell, which
            // the weaker bindings relate as `gather` does.
            (
                "false gather proof of a gather-generated pair",
                with(&NEQ_OK, &["-- binding: gather-generated"]),
                ("sqleq-solver", "proved-gather"),
                INVARIANT,
            ),
            (
                "false gather proof of a gather-computed pair",
                with(&NEQ_OK, &["-- binding: gather-computed"]),
                ("cvc5", "proved-literal-gather"),
                INVARIANT,
            ),
            // sqleq-fuzz's two kinds of counterexample, each against the truth of its own binding only.
            ("fuzz on a gather pair", with(&EQ_OK, &["-- binding: gather"]), ("fuzz", "counterexample"), UNPINNED),
            ("false gather refutation", with(&EQ_OK, &["-- binding: gather"]), ("fuzz", "counterexample-gather"), INVARIANT),
            ("gather refutation of an index pair", EQ_OK.to_vec(), ("fuzz", "counterexample-gather"), UNPINNED),
            (
                "gather refutation of a gather-generated pair",
                with(&EQ_OK, &["-- binding: gather-generated"]),
                ("fuzz", "counterexample-gather"),
                UNPINNED,
            ),
            ("gather refutation", with(&NEQ_OK, &["-- binding: gather"]), ("fuzz", "counterexample-gather"), UNPINNED),
            (
                "lean generated false proof",
                with(&NEQ_OK, &["-- binding: gather-generated"]),
                ("lean", "proved-gather-generated"),
                INVARIANT,
            ),
            (
                "lean generated proof of a gather truth",
                with(&NEQ_OK, &["-- binding: gather"]),
                ("lean", "proved-gather-generated"),
                UNPINNED,
            ),
            (
                "prover on a gather-generated pair",
                with(&NEQ_OK, &["-- binding: gather-generated"]),
                ("cvc5", "proved"),
                UNPINNED,
            ),
        ];
        for (label, directives, (axis, word), want) in rows {
            assert_eq!(judge_one(&obs(axis, word), &directives), vec![(axis.to_string(), want)], "{label}");
        }
    }

    /// The same rows, and not one list (#474).
    const EQU_OK: [&str; 4] =
        ["-- truth: equivalent-unordered", "-- origin: a test", "-- argument: because", "-- witness: t = {(0), (1)}"];

    #[test]
    fn an_unordered_truth_needs_a_proof_of_the_rows_and_a_word_on_the_order() {
        let none = Vec::<String>::new();
        assert_eq!(errors(&EQU_OK), none);
        // A proof of the rows stands in for the argument, from a prover or from the frontend...
        for pin in [
            "-- expect sqleq-solver: proved-unordered",
            "-- expect sqleq-solver: proved-literal-unordered",
            "-- expect cvc5: proved-unordered",
            "-- expect frontend: reflexive-unordered",
            "-- expect frontend: emit-reflexive-unordered",
        ] {
            let directives = ["-- truth: equivalent-unordered", "-- origin: x", "-- witness: w", pin];
            assert_eq!(errors(&directives), none, "{pin}");
        }
        // ...and the fuzz's word for such a pair is an ordinary pin.
        assert_eq!(errors(&with(&EQU_OK, &["-- expect fuzz: no-counterexample-unordered"])), none);
        // An instance on which the fuzzer got the same rows as two lists is the truth shown, and
        // stands in for the witness.
        assert_eq!(errors(&with(&EQU_OK, &["-- expect fuzz: counterexample-order"])), none);
        let shown =
            ["-- truth: equivalent-unordered", "-- origin: x", "-- expect sqleq-solver: proved-unordered", "-- expect fuzz: counterexample-order"];
        assert_eq!(errors(&shown), none);
        // Of a pair whose rows differ it is one instance on which they agree: an ordinary pin.
        assert_eq!(errors(&with(&NEQ_OK, &["-- expect fuzz: counterexample-order"])), none);
        let rows: Vec<(&str, Vec<&str>)> = vec![
            (
                "an equivalent-unordered pair needs a prover's `proved-unordered` pin",
                vec!["-- truth: equivalent-unordered", "-- origin: x", "-- witness: w", "-- expect sqleq-solver: no-proof"],
            ),
            // The bounded search proves nothing, so its literal word is evidence for no truth.
            (
                "an equivalent-unordered pair needs a prover's `proved-unordered` pin",
                vec![
                    "-- truth: equivalent-unordered",
                    "-- origin: x",
                    "-- witness: w",
                    "-- expect cvc5-bounded: proved-literal-unordered",
                    "-- cvc5-bound: 3",
                ],
            ),
            (
                "needs `expect fuzz: counterexample-order` or a `witness:` saying how the two orders differ",
                vec!["-- truth: equivalent-unordered", "-- origin: x", "-- expect sqleq-solver: proved-unordered"],
            ),
            // The two lists of an equivalent pair are one: a counterexample in the order is as
            // false as one in the rows, and no evidence that a pair's rows differ.
            ("contradicts `truth: equivalent`", with(&EQ_OK, &["-- expect fuzz: counterexample-order"])),
            (
                "a non-equivalent pair needs `expect fuzz: counterexample` or a `witness:`",
                vec!["-- truth: not-equivalent", "-- origin: x", "-- expect fuzz: counterexample-order"],
            ),
            // A plain proof claims the order too, and the rows are the same: both ends contradict.
            ("contradicts `truth: equivalent-unordered`", with(&EQU_OK, &["-- expect cvc5: proved"])),
            ("contradicts `truth: equivalent-unordered`", with(&EQU_OK, &["-- expect sqleq-solver: proved-literal"])),
            ("contradicts `truth: equivalent-unordered`", with(&EQU_OK, &["-- expect frontend: reflexive"])),
            ("contradicts `truth: equivalent-unordered`", with(&EQU_OK, &["-- expect fuzz: counterexample"])),
            // A proof of the rows of a pair whose rows differ is a false proof all the same.
            ("contradicts `truth: not-equivalent`", with(&NEQ_OK, &["-- expect sqleq-solver: proved-unordered"])),
            ("contradicts `truth: not-equivalent`", with(&NEQ_OK, &["-- expect cvc5: proved-literal-unordered"])),
            ("contradicts `truth: not-equivalent`", with(&NEQ_OK, &["-- expect frontend: emit-reflexive-unordered"])),
            // Of an equivalent pair it claims less than is true: no contradiction, and no evidence.
            ("does not contradict", with(&EQ_OK, &["-- expect sqleq-solver: proved-unordered !known-unsound"])),
            (
                "needs a prover's `proved` pin, the frontend's `reflexive` or `emit-reflexive`, or an `argument:`",
                vec!["-- truth: equivalent", "-- origin: x", "-- expect sqleq-solver: proved-unordered"],
            ),
            // Two INSERTs return no list.
            ("is about the order of the rows two queries return", with(&EQU_OK, &["-- binding: gather"])),
        ];
        for (needle, directives) in rows {
            assert_lints(needle, &directives);
        }
    }

    #[test]
    fn judge_rows_of_an_unordered_truth() {
        let rows: Vec<JudgeRow> = vec![
            ("a proof of the rows", EQU_OK.to_vec(), ("sqleq-solver", "proved-unordered"), UNPINNED),
            ("held", with(&EQU_OK, &["-- expect sqleq-solver: proved-unordered"]), ("sqleq-solver", "proved-unordered"), OK),
            ("a proof of the order too", EQU_OK.to_vec(), ("cvc5", "proved"), INVARIANT),
            (
                "a proof of the order over a pin",
                with(&EQU_OK, &["-- expect sqleq-solver: proved-unordered"]),
                ("sqleq-solver", "proved"),
                INVARIANT,
            ),
            ("one query, two orders", EQU_OK.to_vec(), ("frontend", "emit-reflexive"), INVARIANT),
            ("one query but for its order", EQU_OK.to_vec(), ("frontend", "reflexive-unordered"), UNPINNED),
            ("the rows refuted", EQU_OK.to_vec(), ("fuzz", "counterexample"), INVARIANT),
            ("no counterexample in the rows", EQU_OK.to_vec(), ("fuzz", "no-counterexample-unordered"), UNPINNED),
            ("the two lists told apart", EQU_OK.to_vec(), ("fuzz", "counterexample-order"), UNPINNED),
            (
                "told apart since",
                with(&EQU_OK, &["-- expect fuzz: no-counterexample-unordered"]),
                ("fuzz", "counterexample-order"),
                CHANGED,
            ),
            ("one list told apart from itself", EQ_OK.to_vec(), ("fuzz", "counterexample-order"), INVARIANT),
            ("the same rows on one instance of a pair whose rows differ", NEQ_OK.to_vec(), ("fuzz", "counterexample-order"), UNPINNED),
            ("a false proof of the rows", NEQ_OK.to_vec(), ("sqleq-solver", "proved-unordered"), INVARIANT),
            ("a false literal proof of the rows", NEQ_OK.to_vec(), ("cvc5-bounded", "proved-literal-unordered"), INVARIANT),
            ("alike but for the order, and not", NEQ_OK.to_vec(), ("frontend", "reflexive-unordered"), INVARIANT),
            (
                "known",
                with(&NEQ_OK, &["-- expect sqleq-solver: proved-unordered !known-unsound"]),
                ("sqleq-solver", "proved-unordered"),
                KNOWN,
            ),
            // Of an equivalent pair, a proof of the rows is a pin like any other, and showing the
            // order since is a movement.
            ("less than is true", EQ_OK.to_vec(), ("sqleq-solver", "proved-unordered"), UNPINNED),
            ("the order shown since", with(&EQ_OK, &["-- expect sqleq-solver: proved-unordered"]), ("sqleq-solver", "proved"), CHANGED),
            ("the order no longer shown", with(&EQ_OK, &["-- expect sqleq-solver: proved"]), ("sqleq-solver", "proved-unordered"), CHANGED),
        ];
        for (label, directives, (axis, word), want) in rows {
            assert_eq!(judge_one(&obs(axis, word), &directives), vec![(axis.to_string(), want)], "{label}");
        }
    }

    #[test]
    fn every_word_that_claims_the_rows_is_pinnable_and_says_which_claim_it_is() {
        for axis in AXES {
            for binding in axis_bindings(axis) {
                let (rows, order) = (claims_rows(axis, binding), claims_equivalent(axis, binding));
                for word in rows {
                    assert!(words(axis).contains(word), "{axis}: {word} is not pinnable");
                    // Claims the order too, or says it does not.
                    assert_eq!(order.contains(word), !word.ends_with("-unordered"), "{axis} under {binding}: {word}");
                }
                for word in order.iter().chain(evidence_rows(axis, binding)) {
                    assert!(rows.contains(word), "{axis} under {binding}: {word} claims no rows");
                }
                for word in evidence_rows(axis, binding) {
                    assert!(!evidence_equivalent(axis, binding).contains(word), "{axis}: {word} is evidence of the order");
                }
            }
        }
    }

    #[test]
    fn an_axis_that_did_not_run_is_not_judged() {
        let got = judge_one(&obs("fuzz", "counterexample"), &with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]));
        assert_eq!(got, vec![("fuzz".to_string(), UNPINNED)]);
    }

    fn bless(text: &str, observed: &[(&str, &str)]) -> String {
        let h = parse_header(text);
        let observed: HashMap<String, (String, String)> =
            observed.iter().map(|(a, w)| (a.to_string(), (w.to_string(), String::new()))).collect();
        bless_text(text, &h, &judge(&h, &observed), None)
    }

    #[test]
    fn a_cvc5_bounded_pin_is_blessed_with_the_bound_it_was_answered_at() {
        let bless_at = |text: &str, bound: Option<u32>| {
            let h = parse_header(text);
            let observed: HashMap<String, (String, String)> =
                [("cvc5-bounded".to_string(), ("no-model".to_string(), String::new()))].into();
            bless_text(text, &h, &judge(&h, &observed), bound)
        };
        // a new pin gets the line beside it, the default bound included
        let out = bless_at(&pair(&NEQ_OK), Some(3));
        assert!(out.contains("-- expect cvc5-bounded: no-model\n-- cvc5-bound: 3\n"), "{out}");
        assert_eq!(parse_header(&out).cvc5_bound(), Some(3));
        // a pin that holds still gets the line when it has none, and a line already there is replaced
        let held = pair(&with(&NEQ_OK, &["-- expect cvc5-bounded: no-model"]));
        assert!(bless_at(&held, Some(2)).contains("-- expect cvc5-bounded: no-model\n-- cvc5-bound: 2\n"));
        let lined = pair(&with(&NEQ_OK, &["-- expect cvc5-bounded: model", "-- cvc5-bound: 1"]));
        let out = bless_at(&lined, Some(1));
        assert!(out.contains("-- expect cvc5-bounded: no-model\n-- cvc5-bound: 1\n"), "{out}");
        assert_eq!(out.matches("cvc5-bound:").count(), 1, "{out}");
        // a run that did not ask the axis writes no line
        let h = parse_header(&pair(&NEQ_OK));
        assert!(!bless_text(&pair(&NEQ_OK), &h, &[], Some(3)).contains("cvc5-bound"));
    }

    #[test]
    fn only_expect_lines_change() {
        let text = pair(&with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound", "-- expect fuzz: error"]));
        let out = bless(&text, &[("sqleq-solver", "no-proof"), ("fuzz", "counterexample")]);
        let (old, new) = (splitlines(&text), splitlines(&out));
        assert_eq!(old.len(), new.len());
        let moved: Vec<(&str, &str)> = old.iter().zip(&new).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
        assert_eq!(
            moved,
            [
                ("-- expect sqleq-solver: proved !known-unsound", "-- expect sqleq-solver: no-proof"),
                ("-- expect fuzz: error", "-- expect fuzz: counterexample")
            ]
        );
    }

    #[test]
    fn missing_lines_go_in_canonical_order_whatever_ran_first() {
        let observed = [
            ("frontend", "emit"),
            ("fuzz", "counterexample"),
            ("sqleq-solver", "no-proof"),
            ("cvc5", "no-proof"),
        ];
        let word = |a: &str| observed.iter().find(|(x, _)| *x == a).unwrap().1;
        let mut want: Option<String> = None;
        for order in [vec!["cvc5", "sqleq-solver"], vec!["sqleq-solver", "fuzz", "frontend", "cvc5"], vec!["frontend"]] {
            let mut text = pair(&NEQ_OK);
            for axis in order.iter().copied().chain(observed.iter().map(|(a, _)| *a)) {
                text = bless(&text, &[(axis, word(axis))]);
            }
            let w = want.get_or_insert_with(|| text.clone());
            assert_eq!(&text, w, "{order:?}");
        }
        let want = want.unwrap();
        let axes: Vec<&str> = splitlines(&want)
            .into_iter()
            .filter(|l| l.starts_with("-- expect "))
            .map(|l| l.split(':').next().unwrap())
            .collect();
        assert_eq!(axes, ["-- expect frontend", "-- expect fuzz", "-- expect sqleq-solver", "-- expect cvc5"]);
        assert!(want.find("-- truth:").unwrap() < want.find("-- expect frontend").unwrap());
    }

    #[test]
    fn a_line_is_rewritten_where_the_inserted_ones_have_moved_it() {
        // #346. One call that inserts a missing axis's line and rewrites a later axis's pin: the
        // insertion moves the pin down a line, and the rewrite has to follow it. Written at the
        // line it had, it overwrote the inserted line and left the stale pin beside the new one.
        let all = [("frontend", "emit"), ("fuzz", "counterexample"), ("sqleq-solver", "no-proof"), ("cvc5", "no-proof")];
        for (pinned, ran) in [
            // The issue's header: an earlier axis missing, a later one changed.
            (vec!["-- expect cvc5: unsupported"], vec!["frontend", "cvc5"]),
            // Two missing above a changed one.
            (vec!["-- expect cvc5: unsupported"], vec!["frontend", "fuzz", "cvc5"]),
            // A missing one on each side of a changed one, and of two.
            (vec!["-- expect fuzz: error"], vec!["frontend", "fuzz", "sqleq-solver"]),
            (vec!["-- expect fuzz: error", "-- expect cvc5: unsupported"], vec!["frontend", "fuzz", "sqleq-solver", "cvc5"]),
            // Lines out of canonical order, the later axis's first.
            (vec!["-- expect cvc5: unsupported", "-- expect fuzz: error"], vec!["frontend", "fuzz", "sqleq-solver", "cvc5"]),
            // A changed one above a missing one: nothing rewritten has moved.
            (vec!["-- expect frontend: refuse:unsupported"], vec!["frontend", "sqleq-solver"]),
        ] {
            let text = pair(&with(&NEQ_OK, &pinned));
            let observed: Vec<(&str, &str)> = all.iter().copied().filter(|(a, _)| ran.contains(a)).collect();
            let at_once = bless(&text, &observed);
            // One line for each axis that ran, saying what it answered, and no other `expect`.
            let mut expects: Vec<&str> = splitlines(&at_once).into_iter().filter(|l| l.starts_with("-- expect ")).collect();
            expects.sort_unstable();
            let mut want: Vec<String> = observed.iter().map(|(a, w)| format!("-- expect {a}: {w}")).collect();
            want.sort_unstable();
            assert_eq!(expects, want, "{pinned:?} {ran:?}");
            assert_eq!(splitlines(&at_once).len(), splitlines(&text).len() + ran.len() - pinned.len());
            // The same text as blessing one axis at a time, which never mixes the two.
            let one_by_one = observed.iter().fold(text.clone(), |t, o| bless(&t, &[*o]));
            assert_eq!(at_once, one_by_one, "{pinned:?} {ran:?}");
            assert!(lint(&parse_header(&at_once)).is_empty(), "{pinned:?} {ran:?}");
            assert_eq!(bless(&at_once, &observed), at_once);
        }
    }

    #[test]
    fn a_second_bless_is_a_no_op() {
        let observed = [("frontend", "emit"), ("fuzz", "counterexample")];
        let once = bless(&pair(&NEQ_OK), &observed);
        assert_ne!(once, pair(&NEQ_OK));
        assert_eq!(bless(&once, &observed), once);
    }

    #[test]
    fn an_invariant_is_never_pinned_and_a_marker_never_added() {
        let text = pair(&with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"]));
        assert_eq!(bless(&text, &[("sqleq-solver", "proved")]), text);
        assert_eq!(bless(&pair(&NEQ_OK), &[("sqleq-solver", "proved")]), pair(&NEQ_OK));
    }

    #[test]
    fn no_answer_is_never_pinned() {
        let text = pair(&with(&NEQ_OK, &["-- expect sqleq-solver: no-proof"]));
        assert_eq!(bless(&text, &[("sqleq-solver", "timeout")]), text);
    }

    #[test]
    fn a_marker_survives_while_its_contradiction_does() {
        let text = pair(&with(&NEQ_OK, &["-- expect sqleq-solver: proved !known-unsound"]));
        let out = bless(&text, &[("sqleq-solver", "proved-literal")]);
        assert!(out.contains("-- expect sqleq-solver: proved-literal !known-unsound\n"), "{out}");
    }

    #[test]
    fn line_endings_and_the_final_newline_are_kept() {
        let crlf = pair(&NEQ_OK).replace('\n', "\r\n");
        let out = bless(&crlf, &[("sqleq-solver", "no-proof")]);
        assert!(out.contains("-- expect sqleq-solver: no-proof\r\n"));
        assert!(!out.replace("\r\n", "").contains('\n'), "no bare \\n crept in");
        let bare = pair(&NEQ_OK).trim_end_matches('\n').to_string();
        assert!(!bless(&bare, &[("sqleq-solver", "no-proof")]).ends_with('\n'));
    }

    #[test]
    fn write_if_changed_does_not_touch_an_unchanged_file() {
        let dir = crate::check::util::TempDir::new("sqleq-suite-test-").unwrap();
        let p = dir.path().join("a.sql");
        std::fs::write(&p, "x\n").unwrap();
        let before = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!write_if_changed(&p, "x\n").unwrap());
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), before);
        assert!(write_if_changed(&p, "y\n").unwrap());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "y\n");
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "the temporary file is renamed over the original, not left behind");
    }

    #[test]
    fn splitlines_matches_python() {
        assert_eq!(splitlines("a\nb\r\nc\rd"), ["a", "b", "c", "d"]);
        assert_eq!(splitlines("a\n"), ["a"]);
        assert_eq!(splitlines("a\n\nb"), ["a", "", "b"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a\u{0c}b"), ["a", "b"]);
    }

    #[test]
    fn directives_follow_the_grammar() {
        assert_eq!(directive("-- expect sqleq-solver: proved"), Some(("expect sqleq-solver", "proved")));
        assert_eq!(directive("-- note:"), Some(("note", "")));
        assert_eq!(directive("-- A sentence: x"), None);
        assert_eq!(directive("-- a b c: x"), None);
        assert_eq!(directive("-- a:b"), None);
        assert_eq!(directive("--a: b"), None);
        assert_eq!(directive("-- truth:  equivalent"), Some(("truth", " equivalent")));
    }

    /// A catalog added to the table and not to the library's reading of it would be one
    /// `sqleq-check` lowers and `sqleq-frontend` refuses, on the same header.
    #[test]
    fn every_catalog_a_header_may_name_is_one_the_library_lowers_against() {
        let sources: Vec<_> = CATALOGS.iter().map(|(name, _)| catalog_source(name)).collect();
        assert_eq!(
            sources,
            [
                Some(crate::CatalogSource::Declared),
                Some(crate::CatalogSource::Inferred),
                Some(crate::CatalogSource::InferredSeeded)
            ]
        );
        assert_eq!(catalog_source("guessed"), None);
        assert_eq!(catalog_flags("guessed"), None);
    }
}
