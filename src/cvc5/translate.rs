// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `Relation`/`Expr` (from `crate::ir`) to cvc5 terms, and the check itself.
//!
//! The shape follows `Cvc5AbstractTranslator.java`, hook for hook: the two semantics differ only
//! in which collection sort holds a table and which kind implements each operator
//! ([`Semantics`]), and in what duplicate removal means (`bag.setof`, or nothing). Where this
//! translation departs from the Java one, the departure is documented at the operator:
//!
//! * **Casts and unknown functions are uninterpreted**, never erased. Java drops every `CAST`,
//!   which equates `CAST(a AS REAL) / b` with `a / b`; here a cast is an uninterpreted function
//!   named by its source and target type, and so is every function the encoding does not
//!   interpret -- strict (NULL in, NULL out) where the frontend's naming guarantees it
//!   (`q_conv_*`, `q_arith_*`, `q_cast_*`, `QCASTn`, and the handful `sqleq-solver` lists), and
//!   otherwise a function over the nullable sorts, which assumes nothing about NULL. An
//!   uninterpreted symbol cannot license a false proof, because the real function is one of its
//!   interpretations; it can only cost a proof, or admit a model Postgres would not. One
//!   conversion is interpreted: an ISO date literal read as a DATE is the day it names.
//! * **`NOT NULL` is a constraint, not a sort.** Java declares a table with the column sorts the
//!   schema gives and maps it back to nullable columns; here every column of every table is
//!   `Nullable`, and a `NOT NULL` column is asserted to hold no null
//!   (`(= (bag.count (tuple null) ((_ table.project i) T)) 0)`), the same shape the key
//!   constraints already take. It spares a `bag.map` at every scan.
//! * **Subqueries.** Calcite rewrites `EXISTS`/`IN` into joins before Java sees them; the IR keeps
//!   them, so `EXISTS`, `IN` (with SQL's three-valued reading) and scalar subqueries are encoded
//!   here, correlated ones included: a column of an enclosing row read inside the subquery is the
//!   enclosing lambda's variable. A scalar subquery is encoded only where its shape bounds it to
//!   one row (`at_most_one_row`): Postgres evaluates an uncorrelated one lazily, so a database on
//!   which it has two rows may still run the query, and a constraint to one row would prove pairs
//!   that differ on such a database.
//! * **`AVG`** is `avg(sum, count)`, an uninterpreted function of the two, as in `sqleq-solver`:
//!   Postgres's `avg` over integers is a `numeric` with its own rounding, which `/` is not.
//!
//! ## What the encoding approximates
//!
//! The IR's `INTEGER`, `DATE`, `TIME` and `TIMESTAMP` are cvc5 integers (unbounded: no overflow,
//! no `infinity`), `REAL` is a cvc5 real (an exact rational: `2.0` and `2.00` are one value,
//! where Postgres prints them apart), `VARCHAR` is a cvc5 string (`=` is identity; code point
//! order only where the frontend emitted a native comparison, which it does under the `C` and
//! `POSIX` collations alone, and an uninterpreted order everywhere else: see `less`), and the
//! opaque `VARBINARY` and `INTERVAL` are uninterpreted sorts whose `=` is identity, which
//! Postgres's is not (`'1 day' = '24 hours'`). A cvc5 string's characters end at U+2FFFF, where
//! SMT-LIB's alphabet does, and Postgres's run to U+10FFFF: a literal stops short of that end,
//! so that no pair spells its way to it (see `string`). A sum over a REAL is the reals' own in
//! the question a model answers, and `numeric`'s, which has `NaN` and the infinities, in the
//! one a proof does (see `solve`). A proof holds under these readings; a model is
//! a database under them, and a query may compute over it a value Postgres has not got (a sum
//! past its integer's range, say). The harness therefore calls a `sat` answer a `model`, not a
//! `counterexample`. What a row of a table holds is not left to these readings. A model with a
//! character the engine's text does not hold (U+0000 in PostgreSQL and in the SQLite dialect, a
//! surrogate anywhere), or
//! with a value its column's declared type does not (`19/4` in a `NUMERIC(2,0)`, a fourth
//! character in a `VARCHAR(3)`, 32768 in a `SMALLINT`: the plan's `limits`), is asked for again
//! with every row held to them (see `solve`): no answer there is a proof, since every database
//! the engine holds meets them, and an answer is a database it does hold. The precision of a
//! PostgreSQL `numeric` is the exception, its column holding `NaN` above every number: it is
//! held in a model and never rested on in a proof.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use cvc5::{Kind, Solver, Sort, Term, TermManager};
use crate::ByDialect;
use crate::ir::{AggCall, Expr, Input, JoinKind, Limit, Reference, Relation, Schema, SortKey, TranslateError, Type};

/// Bag semantics, SQL's own, where a row's multiplicity is how often it occurs; or set semantics,
/// an approximation under which `UNION ALL`, `EXCEPT ALL` and duplicates in general collapse, which
/// the solver finds much easier. See `Cvc5BagsTranslator` and `Cvc5SetsTranslator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Semantics {
    Bags,
    Sets,
}

impl Semantics {
    pub fn parse(s: &str) -> Option<Semantics> {
        match s {
            "bags" | "bag" => Some(Semantics::Bags),
            "sets" | "set" => Some(Semantics::Sets),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Semantics::Bags => "bags",
            Semantics::Sets => "sets",
        }
    }
}

/// How the problem is built and checked.
#[derive(Clone, Debug)]
pub struct Options {
    pub semantics: Semantics,
    /// cvc5's `tlimit-per`, in milliseconds: the budget of the one `check-sat`.
    pub timeout_ms: Option<u64>,
    /// Further `set-option`s, applied after the defaults, so they can override them:
    /// `("bags-deq-decompose", "false")`, say.
    pub cvc5_options: Vec<(String, String)>,
    /// Check every model against the assertions before it is reported: on by default, because a
    /// model is a claim the harness acts on. The encoder makes the check itself, with the value
    /// cvc5 gives each assertion in the model. cvc5's own `check-models` is never set: it reports
    /// a model that fails by aborting the process (#419).
    pub check_models: bool,
    /// Bounded model finding ([`check_bounded`]): the most rows a table the queries read holds.
    /// `None` leaves the tables unbounded, the encoding [`check`] proves under.
    pub bound: Option<u32>,
}

impl Default for Options {
    fn default() -> Options {
        Options { semantics: Semantics::Bags, timeout_ms: None, cvc5_options: Vec::new(), check_models: true, bound: None }
    }
}

/// Why a plan was not encoded: the IR reader's refusal, or a construct this encoding has no faithful
/// term for. `Display` spells the first as `sqleq-solver` does (`correlated`, `unsupported-sort`,
/// `aggregate:ARRAY_AGG`), so the two axes' refusals compare row by row, and the second as
/// `unsupported:<what>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Ir(TranslateError),
    Unsupported(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Ir(e) => write!(f, "{e}"),
            Refusal::Unsupported(what) => write!(f, "unsupported:{what}"),
        }
    }
}

/// A row of the problem that did not get an answer: a refusal, or a cvc5 API call that failed (an
/// option this cvc5 has not got, a sort mismatch the encoding did not foresee).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Refused(Refusal),
    Cvc5(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Refused(r) => write!(f, "NOTRANS {r}"),
            Failure::Cvc5(e) => write!(f, "ERROR {e}"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<TranslateError> for Failure {
    fn from(e: TranslateError) -> Failure {
        Failure::Refused(Refusal::Ir(e))
    }
}

impl From<cvc5::Error> for Failure {
    fn from(e: cvc5::Error) -> Failure {
        Failure::Cvc5(e.message().to_string())
    }
}

fn unsupported(what: impl Into<String>) -> Failure {
    Failure::Refused(Refusal::Unsupported(what.into()))
}

type R<T> = Result<T, Failure>;

/// One table of a model: its rows, each a tuple of column values (`None` is NULL) with the
/// multiplicity cvc5 gave it (always 1 under set semantics).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct TableModel {
    pub name: String,
    pub rows: Vec<(Vec<Option<String>>, u64)>,
}

/// The database a `sat` answer is: the tables the two queries read, as cvc5 valued them, then the
/// tables their `FOREIGN KEY`s reach that hold a row.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Model {
    pub tables: Vec<TableModel>,
    /// What the DDL says of the rows of a table here that the problem did not hold them to
    /// (#462): each constraint the plan says it lacks ([`crate::ir::Schema::left_out`]), and each
    /// one it carries that the encoding passed over, of a table with rows enough here to break it.
    /// Empty when the model breaks no constraint the DDL is known to state. Otherwise the model is
    /// a candidate: the engine may refuse to hold it.
    #[serde(skip)]
    pub left_out: Vec<String>,
}

impl Model {
    /// One line, in the shape sqleq-fuzz prints a counterexample: `emp=[(1,NULL,'x'); (2,3,'y')×2]`.
    pub fn summary(&self) -> String {
        let table = |t: &TableModel| {
            let rows: Vec<String> = t
                .rows
                .iter()
                .map(|(cells, n)| {
                    let cells: Vec<String> = cells.iter().map(|c| c.clone().unwrap_or_else(|| "NULL".into())).collect();
                    let row = format!("({})", cells.join(","));
                    if *n == 1 { row } else { format!("{row}×{n}") }
                })
                .collect();
            format!("{}=[{}]", t.name, rows.join("; "))
        };
        self.tables.iter().map(table).collect::<Vec<_>>().join(" ")
    }
}

/// What tells the two queries of a `sat` answer apart: a database, and the values to bind the
/// parameters to when they run on it. A pair with no parameter is told apart by the database alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Witness {
    #[serde(flatten)]
    pub database: Model,
    /// The parameters the two queries read, in the order of their numbers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Binding>,
    /// Whether the model also values uninterpreted symbols that are no parameters.
    #[serde(skip)]
    pub uninterpreted: bool,
}

/// The value of one parameter in a [`Witness`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Binding {
    /// As the query writes it: `$1`.
    pub name: String,
    /// `None` is NULL.
    pub value: Option<String>,
    /// False where one of the engine's types that the parameter may have does not hold the value: the
    /// plan does not say which it has. The value of an opaque type stands for none of the engine's
    /// and is not checked, and [`Witness::uninterpreted`] is set.
    #[serde(skip)]
    pub fits: bool,
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.name, self.value.as_deref().unwrap_or("NULL"))
    }
}

/// A witness is read as its database wherever the parameters do not matter.
impl std::ops::Deref for Witness {
    type Target = Model;

    fn deref(&self) -> &Model {
        &self.database
    }
}

impl Witness {
    /// Whether nothing makes the model a candidate but a parameter's value, so that [`rebind`] may
    /// find an exact one.
    pub fn rebindable(&self) -> bool {
        !self.uninterpreted && self.left_out.is_empty() && self.parameters.iter().any(|p| !p.fits)
    }

    /// One line, the database as [`Model::summary`] writes it, then the parameters:
    /// `emp=[(1,NULL)]; $1=0, $2=NULL`.
    pub fn summary(&self) -> String {
        if self.parameters.is_empty() {
            return self.database.summary();
        }
        let parameters: Vec<String> = self.parameters.iter().map(Binding::to_string).collect();
        let parts = [self.database.summary(), parameters.join(", ")];
        parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("; ")
    }
}

/// What cvc5 said of a pair it was asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `unsat`: no database the encoding admits distinguishes the two queries.
    Equivalent,
    /// `sat`: `model` is a database, with a value for each parameter, on which the two encodings
    /// differ. `exact` says whether the problem had no uninterpreted symbol in it but its
    /// parameters -- no unknown function, cast or opaque sort -- so that the model is a database
    /// and a binding and nothing more, whether that database breaks no constraint the plan says it
    /// lacks ([`Model::left_out`]), and whether each parameter can be bound to its value
    /// ([`Binding::fits`]). Under an uninterpreted symbol a model also fixes that symbol's values,
    /// which the real function may not take (`cast(1)` need not differ from `1`); with a constraint
    /// left out it may hold a row the engine refuses. Either way it is only a candidate until
    /// something runs the two queries on it.
    Different { model: Witness, exact: bool },
    /// `unknown`, with cvc5's explanation (`TIMEOUT`, `INCOMPLETE`, ...).
    Unknown(String),
    /// The two queries return rows of different sorts, so there is no equality to check: a
    /// different number of columns, or a column that is a string on one side and an integer on
    /// the other. Not a refutation -- the IR's types are sometimes a guard rather than Postgres's
    /// (`SUM` over integers is REAL to it, a `CASE` over booleans and `NULL` INTEGER), and two
    /// queries so typed can agree on every database -- so no model is claimed; the note says how
    /// the shapes differ.
    Incomparable(String),
}

/// Encode `input` under `opts` and ask cvc5.
pub fn check(input: &Input, opts: &Options) -> R<Outcome> {
    solve(input, opts, None, &mut Held::default())
}

/// Look for an exact model of a pair whose model is a candidate for its parameters' values alone
/// ([`Witness::rebindable`]): the question of [`check`], or of [`check_bounded`] under `opts.bound`,
/// with every parameter held to the values any type it may have holds. With the model comes the
/// most rows a table read holds, under a bound: the candidate may have fewer. A parameter may hold
/// other values than those, so `None` says nothing of the pair, and the candidate stands.
pub fn rebind(input: &Input, opts: &Options) -> Option<(Witness, Option<u32>)> {
    if opts.bound.is_some() {
        return match bounded(input, opts, true, &|_| {}) {
            Ok(Bounded::Different { model, exact: true, rows }) => Some((model, Some(rows))),
            _ => None,
        };
    }
    match solve(input, opts, None, &mut Held { parameters: true, ..Held::default() }) {
        Ok(Outcome::Different { model, exact: true }) => Some((model, None)),
        _ => None,
    }
}

/// What the tables of a problem are held to beyond what the plan's types say, each a fact of
/// every database an engine holds (see [`solve`]), and, for [`rebind`], what its parameters are held
/// to, which is no such fact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    /// Every string is over the engine's alphabet ([`Encoder::assert_alphabet`]).
    characters: bool,
    /// Every value is one its column's declared type holds ([`Encoder::assert_limits`]), as far
    /// as that is a fact of every database: all of it but the precision of a PostgreSQL
    /// `numeric(p, s)`, whose column also holds `NaN`, above every number.
    limits: bool,
    /// Every number is within its column's precision too: so is every database of numbers, and
    /// not one with a `NaN`. A model under it is a database; no model under it is no proof
    /// ([`solve`]). Only a PostgreSQL plan is ever held to it apart from `limits`.
    numbers: bool,
    /// Every parameter is one it can be bound to whichever of the engine's types it has
    /// ([`Encoder::assert_parameters`]). That is no fact of the pair, since the parameter has one
    /// type and may hold more: no model under it is no proof ([`rebind`]).
    parameters: bool,
}

/// One of the things [`Held`] holds a table to, as a model's value breaks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Characters,
    Limits,
    Numbers,
}

impl Held {
    fn has(self, hold: Hold) -> bool {
        match hold {
            Hold::Characters => self.characters,
            Hold::Limits => self.limits,
            Hold::Numbers => self.numbers,
        }
    }

    fn add(&mut self, hold: Hold) {
        match hold {
            Hold::Characters => self.characters = true,
            Hold::Limits => self.limits = true,
            Hold::Numbers => self.numbers = true,
        }
    }
}

/// One question, asked again when the answer is a model the engine cannot hold: with `sizes`,
/// the tables at those sizes ([`check_bounded`]). `held` is what the tables are held to from the
/// first question on, and on return also what a model's values made it hold them to.
///
/// cvc5's strings are over an alphabet wider than an engine's text: U+0000 to U+2FFFF, where
/// PostgreSQL's text holds no U+0000 and no engine's a surrogate. A proof over the wider alphabet
/// is a proof. A model is not always a database: where an order asks for the least string above
/// `'a'`, cvc5 answers `'a'` and U+0000, so `s > 'a'` and `s >= 'b'` differed on a row PostgreSQL
/// cannot hold, and so did `s > 'a'` and `s >= 'a' || U+0001`, which no string of PostgreSQL's
/// tells apart (#463). Such a model is not claimed. The problem is asked again with every string
/// of every table held to the engine's alphabet ([`Encoder::assert_alphabet`]), within what is
/// left of the time: `unsat` there is a proof too, since every database is among those it
/// quantifies over, and a model is a database. Only the second question pays for the constraint.
///
/// So it is with what a column's declared type holds (#470). The plan says `REAL` of a
/// `numeric(2,0)` column, and cvc5 answered `credits > 4` against `credits >= 5` with `19/4`,
/// which PostgreSQL stores as 5: the two queries return the same rows of every table the pair
/// can hold. A model with a value off its column's scale, past its precision, longer than its
/// `varchar(n)` or outside its integer type's range is not claimed either, and the problem is
/// asked again with every row held to those limits ([`Encoder::assert_limits`]).
///
/// One limit is no fact of every database. A PostgreSQL `numeric(3,1)` column holds `NaN`, which
/// PostgreSQL orders above every number, so `level >= 100` returns a row of it, and `unsat` under
/// `level < 100` would be a false proof. Every other limit holds of a database with a `NaN` in
/// it (read the `NaN` as a number above all the others, on every scale), so the second question
/// leaves the upper bound of a PostgreSQL precision out, and `unsat` there is a proof. A model
/// of it with a number past its column's precision is no database either: the question is asked
/// once more with the bound in, which is every database of numbers. A model there is a database. `unsat` there
/// says the queries agree on every database without a `NaN`, and is reported as no answer, with
/// the value cvc5 told them apart at. MySQL's `DECIMAL` has no `NaN`, and its precision is
/// asserted with the rest.
///
/// A model that breaks all three is asked about three times more at most.
///
/// A `SUM` or an `AVG` over reals is asked about in two ways. A `numeric` holds `NaN`,
/// `Infinity` and `-Infinity`, which no real is, and their sum is not the reals': with
/// `x < 0 < y`, the sum of `x` and `y` is below `y` for every two reals, and is `NaN`, above
/// every number, when `y` is `NaN` or the two are the two infinities. cvc5, adding reals, proved
/// a filter by that sum redundant, which Postgres does not find it. So the question a proof
/// answers folds such a sum by `numeric:+`, the uninterpreted function the binary operator
/// already is ([`Encoder::arithmetic`]), and it is asked first. `unsat` there is a proof: all
/// the encoding then knows of a `numeric` is its `=`, its order and the numbers the pair spells,
/// and every database with a `NaN` or an infinity is, read with those as numbers above and
/// below all its others, a database of reals on which each of them holds as it does in
/// Postgres. A model there is over that function, a candidate at most, and is not kept: where
/// the first question is not proved, the reals' own is asked, within what is left of the time,
/// since a database of numbers is a database and its sums are the reals'. A model of it is the
/// answer, held to what the engine holds as any other. `unsat` of it is none: the queries agree
/// where every number summed is finite, and that is all that is known, unless the tables are by
/// then held to more than the first question held them to, in which case that one is asked once
/// more, so held. A problem with no such sum is asked once, as it always was, and so is each
/// size of bounded model finding, whose `unsat` is no proof either way: there the sum is the
/// reals' throughout.
fn solve(input: &Input, opts: &Options, sizes: Option<&[u32]>, held: &mut Held) -> R<Outcome> {
    let t0 = std::time::Instant::now();
    let mut asked = false;
    // The value past its column's precision that the last model held: see `Hold::Numbers`.
    let mut past = None;
    // Whether this question folds a sum of reals by `numeric:+`: the one a proof answers.
    let mut numeric_sums = sizes.is_none();
    // What the tables were held to when that question was last not proved, with what cvc5 said
    // of it; and what they were held to when the reals' question was last `unsat`.
    let mut unproved: Option<(Held, String)> = None;
    let mut real_proof: Option<Held> = None;
    loop {
        let mut o = opts.clone();
        if let (true, Some(ms)) = (asked, opts.timeout_ms) {
            let left = ms.saturating_sub(t0.elapsed().as_millis() as u64);
            if left == 0 {
                return Ok(Outcome::Unknown(match real_proof {
                    Some(_) => format!("{REAL_SUM}; no time was left to ask without it"),
                    None => "TIMEOUT".into(),
                }));
            }
            o.timeout_ms = Some(left);
        }
        let mut e = Encoder::new(&o)?;
        e.sizes = sizes.map(<[u32]>::to_vec).unwrap_or_default();
        e.held = *held;
        e.numeric_sums = numeric_sums;
        let answer = e.check(input)?;
        asked = true;
        // Not proved without the reals' arithmetic of a sum: the reals' question is next, for a
        // model. If that one was `unsat` already, held as this one is, no more is known.
        if e.abstracted_sums && !matches!(answer, Outcome::Equivalent | Outcome::Incomparable(_)) {
            let said = match &answer {
                Outcome::Unknown(why) => format!("cvc5 says {why}"),
                _ => "cvc5 has a model".to_string(),
            };
            if real_proof == Some(*held) {
                return Ok(Outcome::Unknown(format!("{REAL_SUM}; asked without it, {said}")));
            }
            unproved = Some((*held, said));
            numeric_sums = false;
            continue;
        }
        match e.unheld.take() {
            Some((hold, what)) if !held.has(hold) => {
                held.add(hold);
                if hold == Hold::Numbers {
                    past = Some(what);
                }
            }
            // No database of numbers tells the queries apart, and one with a `NaN` may.
            None if held.numbers && matches!(answer, Outcome::Equivalent) => {
                let what = past.unwrap_or_default();
                return Ok(Outcome::Unknown(format!(
                    "the queries agree on every database of numbers their columns hold, and cvc5 tells them \
                     apart with {what}: past its precision, where the column holds NaN alone"
                )));
            }
            // `unsat` by the reals' arithmetic of a sum, which `numeric`'s is not: no proof. The
            // other question was not proved, if it was asked of tables held as these are; of
            // tables held to more, it is asked now.
            None if sizes.is_none() && e.real_sums && matches!(answer, Outcome::Equivalent) => match &unproved {
                Some((at, said)) if at == held => {
                    return Ok(Outcome::Unknown(format!("{REAL_SUM}; asked without it, {said}")));
                }
                _ => {
                    real_proof = Some(*held);
                    numeric_sums = true;
                }
            },
            // Held to it already, and the model breaks it all the same: the answer says so.
            _ => return Ok(answer),
        }
    }
}

/// What is known of a pair that is `unsat` only while its sums of `numeric` values are sums of
/// reals: see [`solve`].
const REAL_SUM: &str = "the queries agree where every number summed is finite, and the proof rests on the \
                        arithmetic of the sum, which a NaN or two opposite infinities among the numbers do not obey";

/// What bounded model finding said of a pair: a model with at most `rows` rows in each table the
/// queries read, none up to the bound, or no answer for some sizes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bounded {
    /// `sat` with at most `rows` rows a table read, and none with fewer, but for a model of
    /// [`rebind`]: a candidate may have fewer. As [`Outcome::Different`].
    Different { model: Witness, exact: bool, rows: u32 },
    /// `unsat` for every table read of at most `rows` rows: no database that small distinguishes
    /// the two encodings. Not a proof.
    NoModel { rows: u32 },
    /// `unknown` for some sizes, with cvc5's explanation, and `unsat` for every table of at most
    /// `checked` rows.
    Unknown { why: String, checked: Option<u32> },
    /// The time ran out before the bound, after `unsat` for every table of at most `checked` rows.
    Timeout { checked: Option<u32> },
    /// As [`Outcome::Incomparable`].
    Incomparable(String),
}

/// Bounded model finding: [`check`] with each table the two queries read a bag of exactly so many
/// rows, every size from 0 up to `opts.bound` (1 if unset), the smaller databases first, each
/// check within what is left of `opts.timeout_ms`, until one is `sat`. A model is therefore as
/// small as the encoding allows. The sizes go up a level at a time: at level `k`, every
/// assignment of 0 to `k` rows to the tables with one table at `k`. A check cut off by the time
/// limit, or a limit spent before the next one, ends the search as [`Bounded::Timeout`]. A table
/// only a reference reaches takes the rows the references into it need (`Encoder::size_parents`).
pub fn check_bounded(input: &Input, opts: &Options) -> R<Bounded> {
    check_bounded_with(input, opts, &|_| {})
}

/// [`check_bounded`], telling `ruled_out` each size as it is done: `ruled_out(k)` says that no
/// database with at most `k` rows a table tells the two encodings apart. cvc5 does not always
/// come back at its time limit, and a caller that then stops waiting for the search has this to
/// say how far it got.
pub fn check_bounded_with(input: &Input, opts: &Options, ruled_out: &dyn Fn(u32)) -> R<Bounded> {
    bounded(input, opts, false, ruled_out)
}

/// [`check_bounded_with`], and with `parameters` the search of [`rebind`] ([`Held::parameters`]).
fn bounded(input: &Input, opts: &Options, parameters: bool, ruled_out: &dyn Fn(u32)) -> R<Bounded> {
    let t0 = std::time::Instant::now();
    let n = opts.bound.unwrap_or(1).max(1);
    // The tables the queries read, from an encoding with every table empty: a size is chosen for
    // each of them. The tables a reference reaches from them take their sizes from those
    // (`Encoder::size_parents`), and the rest of the schema is empty.
    let mut probe = Encoder::new(&Options { timeout_ms: None, ..opts.clone() })?;
    probe.sizes = vec![0; input.schemas.len()];
    if let Some(note) = probe.problem(input)? {
        return Ok(Bounded::Incomparable(note));
    }
    let read = probe.queried.clone();
    drop(probe);
    let (mut unknown, mut checked) = (None, None);
    // Once a model of some size held a value its column cannot, the larger sizes are asked with
    // the limits from their first question: an equivalent pair would else pay, at every size up
    // to the bound, for a model that is thrown away. The alphabet is not carried, since its
    // regular expressions cost a question more than a discarded model does.
    let mut limits = false;
    for k in 0..=n {
        let mut level_unknown = false;
        for sizes in level(read.len(), k) {
            let mut o = opts.clone();
            if let Some(ms) = opts.timeout_ms {
                let left = ms.saturating_sub(t0.elapsed().as_millis() as u64);
                if left == 0 {
                    return Ok(Bounded::Timeout { checked });
                }
                o.timeout_ms = Some(left);
            }
            let mut all = vec![0; input.schemas.len()];
            for (t, size) in read.iter().zip(&sizes) {
                all[*t] = *size;
            }
            let mut held = Held { characters: false, limits, numbers: false, parameters };
            let answer = solve(input, &o, Some(&all), &mut held)?;
            limits = held.limits;
            match answer {
                Outcome::Equivalent => {}
                Outcome::Different { model, exact } => return Ok(Bounded::Different { model, exact, rows: k }),
                // cvc5's limit is what was left of the whole budget, so nothing is left after it
                Outcome::Unknown(why) if why == "TIMEOUT" && opts.timeout_ms.is_some() => {
                    return Ok(Bounded::Timeout { checked })
                }
                Outcome::Unknown(why) => {
                    level_unknown = true;
                    unknown = Some(why);
                }
                Outcome::Incomparable(note) => return Ok(Bounded::Incomparable(note)),
            }
        }
        if !level_unknown && unknown.is_none() {
            checked = Some(k);
            ruled_out(k);
        }
    }
    Ok(match unknown {
        Some(why) => Bounded::Unknown { why, checked },
        None => Bounded::NoModel { rows: n },
    })
}

/// The sizes of `tables` tables at level `k`: each 0 to `k`, one of them `k`, fewer rows in all
/// first, and in lexicographic order among those of one total. Level 0 is the one database of
/// empty tables. They are made one at a time, as the search reaches them: a level holds up to
/// `(k+1)^tables` of them, too many to build first for a query over many tables. The ones skipped,
/// with no table at `k`, are the lower levels' sizes, each of which cost a cvc5 call already.
fn level(tables: usize, k: u32) -> impl Iterator<Item = Vec<u32>> {
    let most = tables as u64 * u64::from(k);
    (u64::from(k)..=most)
        .flat_map(move |total| Totals { k, next: pushed_right(tables, k, total) })
        .filter(move |v| v.iter().max().copied().unwrap_or(0) == k)
}

/// Every list of sizes of one length, each 0 to `k`, that add up to one total, in lexicographic
/// order: `next` is the one to yield next.
struct Totals {
    k: u32,
    next: Option<Vec<u32>>,
}

impl Iterator for Totals {
    type Item = Vec<u32>;

    fn next(&mut self) -> Option<Vec<u32>> {
        let cur = self.next.take()?;
        // The one after: the rightmost size below `k` with rows after it takes one of them, and
        // the rest of those rows are pushed right again.
        let mut after: u64 = 0;
        for i in (0..cur.len()).rev() {
            if after > 0 && cur[i] < self.k {
                if let Some(tail) = pushed_right(cur.len() - i - 1, self.k, after - 1) {
                    let mut v = cur.clone();
                    v[i] += 1;
                    v[i + 1..].copy_from_slice(&tail);
                    self.next = Some(v);
                }
                break;
            }
            after += u64::from(cur[i]);
        }
        Some(cur)
    }
}

/// The lexicographically least `n` sizes of at most `k` rows that add up to `total`, every row as
/// far right as it goes; `None` when `total` does not fit.
fn pushed_right(n: usize, k: u32, mut total: u64) -> Option<Vec<u32>> {
    let mut v = vec![0; n];
    for x in v.iter_mut().rev() {
        let take = total.min(u64::from(k));
        *x = take as u32;
        total -= take;
    }
    (total == 0).then_some(v)
}

/// The problem [`check`] would solve, as SMT-LIB text, for re-checking with the `cvc5` binary;
/// under `opts.bound`, the largest one [`check_bounded`] would, every table at the bound.
pub fn smt2(input: &Input, opts: &Options) -> R<String> {
    let mut e = Encoder::new(opts)?;
    if let Some(n) = opts.bound {
        e.sizes = vec![n.max(1); input.schemas.len()];
    }
    e.problem(input)?;
    Ok(e.smt2())
}

/// The sort a value of an IR type has before it is made nullable.
fn kind_name(ty: Type) -> &'static str {
    ty.name()
}

/// A row in scope: the bound tuple variable, and the logical column its first field is.
#[derive(Clone)]
struct Row {
    var: Term,
    base: usize,
    /// Per column of `var`, whether it is never NULL (see [`Relation::never_null`]); shorter or empty where
    /// nothing is known.
    nonnull: Vec<bool>,
}

/// A translated relation: its collection term. Everything else about it -- its arity, its column
/// sorts -- is read off the term's sort.
struct Rel {
    term: Term,
}

struct Encoder {
    tm: TermManager,
    solver: Solver,
    sem: Semantics,
    /// Table constants by schema index, once scanned, with their names.
    tables: Vec<Option<(String, Term)>>,
    /// The tables the two queries scan, by schema index: the others in `tables` are there because a
    /// `FOREIGN KEY` reaches them ([`Encoder::close_references`]).
    queried: Vec<usize>,
    /// Whether [`Encoder::close_references`] is declaring the tables a reference reaches, each of
    /// which bounded model finding bounds by a bag of so many rows ([`Encoder::within_rows`]).
    closing: bool,
    /// Uninterpreted functions and constants by name, and the uninterpreted sorts, as declared.
    funs: HashMap<String, Term>,
    sorts: HashMap<&'static str, Sort>,
    /// Every assertion but the final disequality, with the comment that explains it.
    constraints: Vec<(String, Term)>,
    /// The references (`FOREIGN KEY`s, by schema and position) asserted, once both their tables are
    /// scanned.
    referenced: BTreeSet<(usize, usize)>,
    /// The SMT-LIB preamble: logic and options, as set.
    prologue: Vec<String>,
    /// Declarations in order, as SMT-LIB text.
    declarations: Vec<String>,
    /// The bound variables, one per sort and role (see [`Encoder::var`]).
    vars: Vec<(Sort, &'static str, usize, Term)>,
    /// The two sides, once encoded, and the disequality asserted between them.
    sides: Option<(Term, Term)>,
    /// [`Options::check_models`].
    check_models: bool,
    /// Whether no uninterpreted symbol but the parameters has been declared: see
    /// [`Outcome::Different`].
    exact: bool,
    /// The parameters read, by number: the type the plan gives each, and its carrier.
    parameters: BTreeMap<u32, (Type, Term)>,
    /// The dialect the plan was lowered under: whose strings a table holds ([`Encoder::alphabet`]).
    dialect: crate::Dialect,
    /// What the tables are held to beyond the plan's types: their strings to the engine's
    /// characters ([`Encoder::assert_alphabet`]), their values to what each column's declared
    /// type holds ([`Encoder::assert_limits`]). A question [`solve`] asks again, after a model
    /// with a value the engine cannot hold.
    held: Held,
    /// Under bounded model finding, the row constants of each table of so many rows, by schema
    /// index ([`Encoder::bounded_table`]); empty for every other table.
    row_constants: Vec<Vec<Term>>,
    /// The constraints the plan carries that the encoding passed over, as (schema index, the
    /// fewest rows that can break it, what it is): a model with so many rows of the table may
    /// break one ([`Model::left_out`]).
    skipped: BTreeSet<(usize, u64, String)>,
    /// The first value of the model just read that the engine cannot hold, with which of the two
    /// it breaks: a string, as `U+0000 in t`, or a value past its column's limit, as
    /// `19/4 in column 1 of t, a NUMERIC(2,0)`. And those of the table being read: the characters
    /// the engine's text does not hold ([`Encoder::string_text`]), the cells outside their
    /// column's limit ([`Encoder::cells_of`]).
    unheld: Option<(Hold, String)>,
    unheld_characters: Vec<u32>,
    unheld_values: Vec<(String, usize, Limit)>,
    /// Under bounded model finding, the rows each table holds, by schema index: a table of `n` rows
    /// is `n` row constants ([`Encoder::bounded_table`]). Empty when the tables are unbounded.
    sizes: Vec<u32>,
    /// The rows of the queries enclosing the subquery being translated, innermost last: a column
    /// below the subquery's base is one of theirs (a correlated subquery).
    outer: Vec<Row>,
    /// How many subqueries enclose the one being translated: its variables are named apart from
    /// the enclosing rows', which its lambdas would otherwise capture.
    depth: usize,
    /// Whether a `SUM` over reals is folded by the uninterpreted `numeric:+` and not by the
    /// reals' own addition: the question a proof answers ([`solve`]).
    numeric_sums: bool,
    /// Whether a `SUM` or an `AVG` of this problem was so folded, and whether one added reals by
    /// the reals' own addition, which is not `numeric`'s at `NaN` and the infinities: `unsat` is
    /// then no proof ([`solve`]).
    abstracted_sums: bool,
    real_sums: bool,
}

const LOGIC: &str = "HO_ALL";

/// The last character a string literal may hold ([`Encoder::string`]): U+2FA1F, the end of the
/// last block Unicode assigns in plane 2. Above it the plane is unassigned up to its two
/// noncharacters, and SMT-LIB's alphabet ends with the plane.
const LAST_LITERAL: u32 = 0x2FA1F;
/// How many characters of SMT-LIB's alphabet lie above [`LAST_LITERAL`].
const HEADROOM: u32 = 0x2FFFF - LAST_LITERAL;

impl Encoder {
    fn new(opts: &Options) -> R<Encoder> {
        let tm = TermManager::new();
        let mut solver = Solver::new(&tm);
        let mut prologue = vec![format!("(set-logic {LOGIC})")];
        solver.set_logic(LOGIC)?;
        let mut options: Vec<(String, String)> = vec![
            ("produce-models".into(), "true".into()),
            // Never cvc5's own check, which aborts the process on a model it rejects: the encoder
            // asks for the value of each assertion (`unsatisfied`).
            ("check-models".into(), "false".into()),
            // The settings the Java translator has always run with.
            ("uf-lazy-ll".into(), "true".into()),
            ("fmf-bound".into(), "true".into()),
            ("strings-exp".into(), "true".into()),
        ];
        if let Some(ms) = opts.timeout_ms {
            options.push(("tlimit-per".into(), ms.to_string()));
        }
        options.extend(opts.cvc5_options.iter().cloned());
        for (k, v) in &options {
            solver.set_option(k, v)?;
            prologue.push(format!("(set-option :{k} {v})"));
        }
        Ok(Encoder {
            tm,
            solver,
            sem: opts.semantics,
            tables: Vec::new(),
            queried: Vec::new(),
            closing: false,
            funs: HashMap::new(),
            sorts: HashMap::new(),
            constraints: Vec::new(),
            referenced: BTreeSet::new(),
            prologue,
            declarations: Vec::new(),
            vars: Vec::new(),
            sides: None,
            check_models: opts.check_models,
            exact: true,
            parameters: BTreeMap::new(),
            dialect: crate::Dialect::default(),
            held: Held::default(),
            row_constants: Vec::new(),
            skipped: BTreeSet::new(),
            unheld: None,
            unheld_characters: Vec::new(),
            unheld_values: Vec::new(),
            sizes: Vec::new(),
            outer: Vec::new(),
            depth: 0,
            numeric_sums: false,
            abstracted_sums: false,
            real_sums: false,
        })
    }

    // ── The problem ───────────────────────────────────────────────────────────────────────────────

    /// Encode both sides and assert that they differ, or record that no assertion is needed because
    /// their shapes already differ. Returns that note, when the two shapes differ.
    fn problem(&mut self, input: &Input) -> R<Option<String>> {
        let values = value_types(input)?;
        self.dialect = input.dialect;
        self.tables = vec![None; input.schemas.len()];
        self.row_constants = vec![Vec::new(); input.schemas.len()];
        let q1 = self.rel(&input.queries[0], 0, &input.schemas)?;
        let q2 = self.rel(&input.queries[1], 0, &input.schemas)?;
        self.queried = (0..self.tables.len()).filter(|&i| self.tables[i].is_some()).collect();
        self.close_references(&input.schemas)?;
        let (q1, q2) =
            self.coerce_null_columns(q1.term, &input.queries[0], q2.term, &input.queries[1], &input.schemas)?;
        let (q1, q2) = self.widen(q1, q2)?;
        let (s1, s2) = (q1.sort(), q2.sort());
        if s1 != s2 {
            let (w1, w2) = (self.width(&s1)?, self.width(&s2)?);
            return Ok(Some(if w1 != w2 {
                format!("the two queries return {w1} and {w2} columns")
            } else {
                format!("the two queries' columns differ in sort: {} against {}", self.elem(&s1)?, self.elem(&s2)?)
            }));
        }
        if let Some(note) = temporal_mismatch(input, &values) {
            return Ok(Some(note));
        }
        let q1 = Rel { term: q1 };
        let q2 = Rel { term: q2 };
        let eq = self.tm.mk_term(Kind::Equal, &[q1.term.clone(), q2.term.clone()])?;
        let differ = self.tm.mk_term(Kind::Not, &[eq])?;
        // Once every table is declared.
        if self.held.characters {
            self.assert_alphabet(&input.schemas)?;
        }
        if self.held.limits || self.held.numbers {
            self.assert_limits(&input.schemas)?;
        }
        if self.held.parameters {
            self.assert_parameters()?;
        }
        for (_, c) in &self.constraints {
            self.solver.assert_formula(c.clone())?;
        }
        self.solver.assert_formula(differ)?;
        self.sides = Some((q1.term, q2.term));
        Ok(None)
    }

    fn check(&mut self, input: &Input) -> R<Outcome> {
        if let Some(note) = self.problem(input)? {
            return Ok(Outcome::Incomparable(note));
        }
        let r = self.solver.check_sat()?;
        if r.is_unsat() {
            return Ok(Outcome::Equivalent);
        }
        if r.is_sat() {
            if self.check_models {
                if let Some(broken) = self.unsatisfied()? {
                    return Ok(Outcome::Unknown(format!("cvc5's model does not satisfy the problem: {broken}")));
                }
            }
            let model = self.model(&input.schemas)?;
            // No model is claimed of a database the engine cannot hold. The note stays, for
            // `solve` to ask again.
            if let Some((hold, what)) = &self.unheld {
                return Ok(Outcome::Unknown(match hold {
                    Hold::Characters => {
                        format!("cvc5's model holds a string {} cannot: {what}", engine_name(self.dialect))
                    }
                    Hold::Limits | Hold::Numbers => {
                        format!("cvc5's model holds a value its column cannot: {what}")
                    }
                }));
            }
            let parameters = self.bindings()?;
            let exact = self.exact && model.left_out.is_empty() && parameters.iter().all(|p| p.fits);
            let model = Witness { database: model, parameters, uninterpreted: !self.exact };
            return Ok(Outcome::Different { model, exact });
        }
        Ok(Outcome::Unknown(cvc5::unknown_explanation_to_string(r.unknown_explanation())))
    }

    /// The first assertion that is false in the model cvc5 just gave, by its comment, or `None`
    /// when none is.
    ///
    /// This is cvc5's `check-models` made here (#419). cvc5 can answer `sat` with a model that
    /// does not satisfy what was asserted (seen under bags on `MIN(DISTINCT s)` over strings, and
    /// on `abs` of a `CASE`), and its own check reports that by an internal error that ends the
    /// process, so the row was an `error` with no answer. Asked for the value of the assertion,
    /// it says `false` and goes on; the answer is then that cvc5 does not know.
    ///
    /// As in cvc5's check, only an assertion whose value is the constant `false` rejects the
    /// model. One cvc5 gives no constant for (a quantifier it cannot evaluate), or no value at
    /// all, is one that check could not make either, and the model stands as it did. The two do
    /// not always agree: on the unbounded `abs` of a `CASE` cvc5's check fails and every value
    /// asked for here is `true`. That model is over uninterpreted symbols, so it was a candidate
    /// and no more before this check, and it stays one.
    fn unsatisfied(&mut self) -> R<Option<String>> {
        let Some((a, b)) = self.sides.clone() else {
            return Ok(None);
        };
        let eq = self.tm.mk_term(Kind::Equal, &[a, b])?;
        let differ = self.tm.mk_term(Kind::Not, &[eq])?;
        let asserted = self.constraints.iter().map(|(why, c)| (why.as_str(), c.clone()));
        let asserted: Vec<(String, Term)> =
            asserted.map(|(why, c)| (why.to_string(), c)).chain([("the two queries differ".to_string(), differ)]).collect();
        for (why, assertion) in asserted {
            // As written, and as cvc5's check reads it: with the substitutions cvc5 learned while
            // preprocessing applied first. Either one saying `false` rejects the model.
            let substituted = self.solver.simplify(assertion.clone(), true).ok();
            for term in std::iter::once(assertion).chain(substituted) {
                let Ok(value) = self.solver.get_value(term) else {
                    continue;
                };
                if value.is_boolean_value() && !value.boolean_value()? {
                    return Ok(Some(why));
                }
            }
        }
        Ok(None)
    }

    /// The problem as SMT-LIB: the preamble, every declaration, every assertion with its comment.
    fn smt2(&self) -> String {
        let mut out = self.prologue.clone();
        out.extend(self.declarations.iter().cloned());
        for (comment, c) in &self.constraints {
            out.push(format!("; {comment}"));
            out.push(format!("(assert {c})"));
        }
        match &self.sides {
            Some((a, b)) => {
                out.push("; the two queries differ".into());
                out.push(format!("(assert (not (= {a} {b})))"));
            }
            None => out.push("; the two queries return rows of different shapes".into()),
        }
        out.push("(check-sat)".into());
        out.push("(get-model)".into());
        out.join("\n") + "\n"
    }

    /// The two sides over one row sort where one side's column is NULL in every row and the other's
    /// is of another sort: that side's column is read as the other sort's NULL. Calcite writes an
    /// empty relation of any type as `SELECT NULL AS a, .. WHERE 1 = 0`, whose NULLs the IR types as
    /// integers, and a NULL of one type and a NULL of another are the same cell to a comparison of
    /// rows. Columns differing any other way are left for [`Self::widen`] or the caller.
    fn coerce_null_columns(
        &mut self,
        a: Term,
        ra: &Relation,
        b: Term,
        rb: &Relation,
        schemas: &[Schema],
    ) -> R<(Term, Term)> {
        let (sa, sb) = (self.column_sorts(&a)?, self.column_sorts(&b)?);
        if sa.len() != sb.len() || sa == sb {
            return Ok((a, b));
        }
        let mut fix_a: Vec<(usize, Sort)> = Vec::new();
        let mut fix_b: Vec<(usize, Sort)> = Vec::new();
        for (i, (x, y)) in sa.iter().zip(&sb).enumerate() {
            if x == y {
                continue;
            }
            if always_null(ra, i, schemas) {
                fix_a.push((i, y.clone()));
            } else if always_null(rb, i, schemas) {
                fix_b.push((i, x.clone()));
            }
        }
        let a = self.null_columns(a, &fix_a)?;
        let b = self.null_columns(b, &fix_b)?;
        Ok((a, b))
    }

    /// `table` with each of `columns` replaced by the NULL of the sort given for it: for column 1
    /// read as a string,
    /// `(bag.map (lambda ((t T)) (tuple ((_ tuple.select 0) t) (as nullable.null (Nullable String))))
    /// table)`.
    fn null_columns(&mut self, table: Term, columns: &[(usize, Sort)]) -> R<Term> {
        if columns.is_empty() {
            return Ok(table);
        }
        let elem = self.elem_of(&table)?;
        let n = elem.tuple_length()?;
        let t = self.var(elem, "t")?;
        let mut cells = Vec::with_capacity(n);
        for i in 0..n {
            match columns.iter().find(|(c, _)| *c == i) {
                Some((_, sort)) => cells.push(self.null(sort.clone())?),
                None => cells.push(self.select(t.clone(), i)?),
            }
        }
        let body = self.tm.mk_tuple(&cells)?;
        let f = self.lambda(&[t], body)?;
        Ok(self.tm.mk_term(self.map_kind(), &[f, table])?)
    }

    /// The two sides over one row sort where they differ only in an integer column against a real
    /// one: the integer side is read as reals there (`to_real`, under a map), the way Postgres
    /// compares a `bigint` with a `numeric`. Any other difference is left for the caller to report.
    fn widen(&mut self, a: Term, b: Term) -> R<(Term, Term)> {
        let (sa, sb) = (self.column_sorts(&a)?, self.column_sorts(&b)?);
        if sa.len() != sb.len() || sa == sb {
            return Ok((a, b));
        }
        let real = self.col_sort(Type::Real)?;
        let int = self.col_sort(Type::Integer)?;
        let mut widen_a = Vec::new();
        let mut widen_b = Vec::new();
        for (i, (x, y)) in sa.iter().zip(&sb).enumerate() {
            if x == y {
                continue;
            }
            match (x == &int && y == &real, x == &real && y == &int) {
                (true, _) => widen_a.push(i),
                (_, true) => widen_b.push(i),
                _ => return Ok((a, b)),
            }
        }
        let a = self.widen_columns(a, &widen_a)?;
        let b = self.widen_columns(b, &widen_b)?;
        Ok((a, b))
    }

    fn widen_columns(&mut self, table: Term, columns: &[usize]) -> R<Term> {
        if columns.is_empty() {
            return Ok(table);
        }
        let elem = self.elem_of(&table)?;
        let n = elem.tuple_length()?;
        let t = self.var(elem, "t")?;
        let mut cells = Vec::with_capacity(n);
        for i in 0..n {
            let c = self.select(t.clone(), i)?;
            cells.push(if columns.contains(&i) { self.lift(Kind::ToReal, &[c])? } else { c });
        }
        let body = self.tm.mk_tuple(&cells)?;
        let f = self.lambda(&[t], body)?;
        Ok(self.tm.mk_term(self.map_kind(), &[f, table])?)
    }

    // ── Sorts ─────────────────────────────────────────────────────────────────────────────────────

    /// The sort of a non-null value of `ty`.
    fn base_sort(&mut self, ty: Type) -> Sort {
        match ty {
            Type::Integer | Type::Date | Type::Time | Type::Timestamp => self.tm.integer_sort(),
            Type::Real => self.tm.real_sort(),
            Type::Boolean => self.tm.boolean_sort(),
            Type::Varchar => self.tm.string_sort(),
            Type::Varbinary => self.uninterpreted_sort("Opaque"),
            Type::Interval => self.uninterpreted_sort("Interval"),
        }
    }

    fn uninterpreted_sort(&mut self, name: &'static str) -> Sort {
        if let Some(s) = self.sorts.get(name) {
            return s.clone();
        }
        let s = self.tm.mk_uninterpreted_sort(name);
        self.exact = false;
        self.declarations.push(format!("(declare-sort {name} 0)"));
        self.sorts.insert(name, s.clone());
        s
    }

    /// The sort of a column of `ty`: nullable, whatever the schema says (see the module doc).
    fn col_sort(&mut self, ty: Type) -> R<Sort> {
        let base = self.base_sort(ty);
        Ok(self.tm.mk_nullable_sort(base)?)
    }

    fn row_sort(&mut self, types: &[Type]) -> R<Sort> {
        let sorts: Vec<Sort> = types.iter().map(|t| self.col_sort(*t)).collect::<R<_>>()?;
        Ok(self.tm.mk_tuple_sort(&sorts)?)
    }

    fn table_sort(&mut self, row: Sort) -> R<Sort> {
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_bag_sort(row)?,
            Semantics::Sets => self.tm.mk_set_sort(row)?,
        })
    }

    /// The tuple sort a collection sort holds.
    fn elem(&self, table: &Sort) -> R<Sort> {
        Ok(match self.sem {
            Semantics::Bags => table.bag_element_sort()?,
            Semantics::Sets => table.set_element_sort()?,
        })
    }

    fn width(&self, table: &Sort) -> R<usize> {
        Ok(self.elem(table)?.tuple_length()?)
    }

    fn elem_of(&self, t: &Term) -> R<Sort> {
        self.elem(&t.sort())
    }

    fn column_sorts(&self, t: &Term) -> R<Vec<Sort>> {
        Ok(self.elem_of(t)?.tuple_element_sorts()?)
    }

    // ── The semantics' hooks (Cvc5BagsTranslator / Cvc5SetsTranslator) ──────────────────────────

    fn project_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::TableProject,
            Semantics::Sets => Kind::RelationProject,
        }
    }

    fn product_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::TableProduct,
            Semantics::Sets => Kind::RelationProduct,
        }
    }

    fn aggregate_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::TableAggregate,
            Semantics::Sets => Kind::RelationAggregate,
        }
    }

    fn fold_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagFold,
            Semantics::Sets => Kind::SetFold,
        }
    }

    fn filter_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagFilter,
            Semantics::Sets => Kind::SetFilter,
        }
    }

    fn map_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagMap,
            Semantics::Sets => Kind::SetMap,
        }
    }

    /// Multiset sum: `UNION ALL`, literal `VALUES`, outer-join padding.
    fn union_all_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagUnionDisjoint,
            Semantics::Sets => Kind::SetUnion,
        }
    }

    fn intersection_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagInterMin,
            Semantics::Sets => Kind::SetInter,
        }
    }

    /// Difference that drops a row entirely once it matches: the unmatched rows of an outer join,
    /// and `EXCEPT`.
    fn difference_remove_kind(&self) -> Kind {
        match self.sem {
            Semantics::Bags => Kind::BagDifferenceRemove,
            Semantics::Sets => Kind::SetMinus,
        }
    }

    fn empty_table(&mut self, table_sort: Sort) -> R<Term> {
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_empty_bag(table_sort)?,
            Semantics::Sets => self.tm.mk_empty_set(table_sort)?,
        })
    }

    fn singleton(&mut self, tuple: Term) -> R<Term> {
        Ok(match self.sem {
            Semantics::Bags => {
                let one = self.tm.mk_integer(1);
                self.tm.mk_term(Kind::BagMake, &[tuple, one])?
            }
            Semantics::Sets => self.tm.mk_term(Kind::SetSingleton, &[tuple])?,
        })
    }

    /// Duplicate removal: `bag.setof` caps every multiplicity at one; a set has none to cap.
    fn distinct(&mut self, table: Term) -> R<Term> {
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_term(Kind::BagSetof, &[table])?,
            Semantics::Sets => table,
        })
    }

    fn is_empty(&mut self, table: Term) -> R<Term> {
        let empty = self.empty_table(table.sort())?;
        Ok(self.tm.mk_term(Kind::Equal, &[table, empty])?)
    }

    fn member(&mut self, tuple: Term, table: Term) -> R<Term> {
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_term(Kind::BagMember, &[tuple, table])?,
            Semantics::Sets => self.tm.mk_term(Kind::SetMember, &[tuple, table])?,
        })
    }

    fn choose(&mut self, table: Term) -> R<Term> {
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_term(Kind::BagChoose, &[table])?,
            Semantics::Sets => self.tm.mk_term(Kind::SetChoose, &[table])?,
        })
    }

    fn project(&mut self, indices: &[u32], table: Term) -> R<Term> {
        let op = self.tm.mk_op(self.project_kind(), indices)?;
        Ok(self.tm.mk_term_from_op(op, &[table])?)
    }

    // ── Terms ─────────────────────────────────────────────────────────────────────────────────────

    /// The bound variable of `sort` in the role `prefix` names -- `t` for a row, `x` and `y` for a
    /// fold's row and accumulator, `r` for a subquery's row -- the same one every time. No lambda
    /// body here reads an enclosing lambda's variable (a correlated subquery, which would, is
    /// refused), so a nested lambda over the same sort shadows harmlessly, and two lambdas that
    /// compute the same thing are one term: the two sides of a pair share most of their plan, and
    /// cvc5 does not identify lambdas up to the names of their variables on its own.
    fn var(&mut self, sort: Sort, prefix: &'static str) -> R<Term> {
        let depth = self.depth;
        if let Some((_, _, _, v)) = self.vars.iter().find(|(s, p, d, _)| *s == sort && *p == prefix && *d == depth) {
            return Ok(v.clone());
        }
        // `t__0`: not a table's name (a table `t` and a row variable `t` would be one symbol to a
        // reader of the printed problem, which binds by name), and apart per nesting level
        let name = format!("{prefix}__{depth}");
        let v = self.tm.mk_var(sort.clone(), &name)?;
        self.vars.push((sort, prefix, depth, v.clone()));
        Ok(v)
    }

    /// `(lambda vars body)`. The body is not rewritten here: cvc5 rewrites the assertions, lambda
    /// bodies included, and draws the lemmas of the keys from the rewritten terms, and a body
    /// rewritten before would keep a form that its rules may not match.
    fn lambda(&mut self, vars: &[Term], body: Term) -> R<Term> {
        let list = self.tm.mk_term(Kind::VariableList, vars)?;
        Ok(self.tm.mk_term(Kind::Lambda, &[list, body])?)
    }

    fn select(&mut self, tuple: Term, index: usize) -> R<Term> {
        let sort = tuple.sort();
        let dt = sort.datatype()?;
        let sel = dt.constructor(0)?.selector(index)?.term();
        Ok(self.tm.mk_term(Kind::ApplySelector, &[sel, tuple])?)
    }

    fn some(&mut self, t: Term) -> R<Term> {
        Ok(self.tm.mk_nullable_some(t)?)
    }

    fn val(&mut self, t: Term) -> R<Term> {
        Ok(self.tm.mk_nullable_val(t)?)
    }

    fn is_null(&mut self, t: Term) -> R<Term> {
        Ok(self.tm.mk_nullable_is_null(t)?)
    }

    fn is_some(&mut self, t: Term) -> R<Term> {
        Ok(self.tm.mk_nullable_is_some(t)?)
    }

    fn null(&mut self, nullable_sort: Sort) -> R<Term> {
        Ok(self.tm.mk_nullable_null(nullable_sort)?)
    }

    fn ite(&mut self, c: Term, a: Term, b: Term) -> R<Term> {
        Ok(self.tm.mk_term(Kind::Ite, &[c, a, b])?)
    }

    fn and(&mut self, ts: Vec<Term>) -> R<Term> {
        Ok(match ts.len() {
            0 => self.tm.mk_true(),
            1 => ts.into_iter().next().expect("one"),
            _ => self.tm.mk_term(Kind::And, &ts)?,
        })
    }

    fn or(&mut self, ts: Vec<Term>) -> R<Term> {
        Ok(match ts.len() {
            0 => self.tm.mk_false(),
            1 => ts.into_iter().next().expect("one"),
            _ => self.tm.mk_term(Kind::Or, &ts)?,
        })
    }

    fn not(&mut self, t: Term) -> R<Term> {
        Ok(self.tm.mk_term(Kind::Not, &[t])?)
    }

    /// A nullable boolean read two-valued, as a `WHERE` reads it: only `some(true)` passes.
    fn truth(&mut self, t: Term) -> R<Term> {
        let s = self.is_some(t.clone())?;
        let v = self.val(t)?;
        self.and(vec![s, v])
    }

    /// A nullable boolean that is `some(false)`: what `NOT` turns into a pass,
    /// `(and (nullable.is_some t) (not (nullable.val t)))`.
    fn falsity(&mut self, t: Term) -> R<Term> {
        let s = self.is_some(t.clone())?;
        let v = self.val(t)?;
        let nv = self.not(v)?;
        self.and(vec![s, nv])
    }

    /// The two-valued reading of a condition, with SQL's `AND`, `OR` and `NOT` read as the Boolean
    /// connectives over the truth values of their operands: `a AND b` passes exactly when both do,
    /// `a OR b` when one does, `NOT a` when `a` is false. This is the same predicate as the truth
    /// of the three-valued `ite` encoding, but it leaves a conjunction visible as a conjunction,
    /// which lets the solver's rewriter move one conjunct at a time, such as a `HAVING` condition
    /// on a grouping column below the aggregate. For `a = b AND c`,
    /// `(and (nullable.is_some a) (= a b) (nullable.is_some c) (nullable.val c))`, up to the
    /// flattening of `and`.
    fn condition(&mut self, e: &Expr, row: &Row, schemas: &[Schema]) -> R<Term> {
        match e {
            Expr::Call { operator, operand, .. } if operator == "AND" => {
                let ts = operand.iter().map(|a| self.condition(a, row, schemas)).collect::<R<Vec<_>>>()?;
                self.and(ts)
            }
            Expr::Call { operator, operand, .. } if operator == "OR" => {
                let ts = operand.iter().map(|a| self.condition(a, row, schemas)).collect::<R<Vec<_>>>()?;
                self.or(ts)
            }
            Expr::Call { operator, operand, .. } if operator == "NOT" && operand.len() == 1 => {
                self.negated_condition(&operand[0], row, schemas)
            }
            Expr::Call { operator, operand, .. } if operator == "=" && operand.len() == 2 => {
                // `a = b` holds exactly when `a` is not NULL and equals `b`: the truth of the
                // three-valued comparison, without the `ite` over NULLs, so a join on a column is an
                // equation between the two columns the solver's rewriter can read.
                let a = self.expr(&operand[0], row, schemas)?;
                let b = self.expr(&operand[1], row, schemas)?;
                let (a, b) = self.unify("=", a, b)?;
                let some = self.is_some(a.clone())?;
                let eq = self.tm.mk_term(Kind::Equal, &[a, b])?;
                self.and(vec![some, eq])
            }
            _ => {
                let t = self.expr(e, row, schemas)?;
                self.truth(t)
            }
        }
    }

    /// The two-valued reading of `NOT e`: `e` is false, with De Morgan over `AND` and `OR`; for
    /// `NOT (a OR b)`, `(and (nullable.is_some a) (not (nullable.val a)) (nullable.is_some b)
    /// (not (nullable.val b)))`.
    fn negated_condition(&mut self, e: &Expr, row: &Row, schemas: &[Schema]) -> R<Term> {
        match e {
            Expr::Call { operator, operand, .. } if operator == "AND" => {
                let ts =
                    operand.iter().map(|a| self.negated_condition(a, row, schemas)).collect::<R<Vec<_>>>()?;
                self.or(ts)
            }
            Expr::Call { operator, operand, .. } if operator == "OR" => {
                let ts =
                    operand.iter().map(|a| self.negated_condition(a, row, schemas)).collect::<R<Vec<_>>>()?;
                self.and(ts)
            }
            Expr::Call { operator, operand, .. } if operator == "NOT" && operand.len() == 1 => {
                self.condition(&operand[0], row, schemas)
            }
            _ => {
                let t = self.expr(e, row, schemas)?;
                self.falsity(t)
            }
        }
    }

    /// `op` over the values of nullable `args`, null when any of them is. Not cvc5's own
    /// `nullable.lift`: that wraps `op` in a lambda with fresh bound variables every time, so two
    /// occurrences of one expression are two functions to the bags solver, which relates maps and
    /// filters by the identity of their functions; two sides that compute `a + 5` the same way
    /// then stop being one term. Spelled out as an `ite`, the two are identical.
    fn lift(&mut self, op: Kind, args: &[Term]) -> R<Term> {
        self.strict(args, |enc, vals| Ok(enc.tm.mk_term(op, &vals)?))
    }

    /// `body(values)` over the values of nullable `args`, null when any of them is, for a body
    /// `nullable.lift` cannot express with one kind.
    fn strict(&mut self, args: &[Term], body: impl FnOnce(&mut Encoder, Vec<Term>) -> R<Term>) -> R<Term> {
        let nulls: Vec<Term> = args.iter().map(|a| self.is_null(a.clone())).collect::<R<_>>()?;
        let vals: Vec<Term> = args.iter().map(|a| self.val(a.clone())).collect::<R<_>>()?;
        let value = body(self, vals)?;
        let some = self.some(value)?;
        let null = self.null(some.sort())?;
        let any_null = self.or(nulls)?;
        self.ite(any_null, null, some)
    }

    /// An uninterpreted function `name`, declared on first use.
    fn fun(&mut self, name: &str, domain: &[Sort], codomain: Sort) -> R<Term> {
        if let Some(f) = self.funs.get(name) {
            return Ok(f.clone());
        }
        self.exact = false;
        let f = if domain.is_empty() {
            self.tm.mk_const(codomain.clone(), name)?
        } else {
            self.solver.declare_fun(name, domain, codomain.clone())?
        };
        let args: Vec<String> = domain.iter().map(|s| s.to_string()).collect();
        self.declarations.push(if domain.is_empty() {
            format!("(declare-const {f} {codomain})")
        } else {
            format!("(declare-fun {f} ({}) {codomain})", args.join(" "))
        });
        self.funs.insert(name.to_string(), f.clone());
        Ok(f)
    }

    fn apply(&mut self, f: Term, args: &[Term]) -> R<Term> {
        if args.is_empty() {
            return Ok(f);
        }
        let mut children = vec![f];
        children.extend(args.iter().cloned());
        Ok(self.tm.mk_term(Kind::ApplyUf, &children)?)
    }

    // ── Relations (Cvc5AbstractTranslator.translate(RelNode)) ───────────────────────────────────

    /// `r` as a collection of tuples, its columns numbered from `base` for the expressions over it.
    fn rel(&mut self, r: &Relation, base: usize, schemas: &[Schema]) -> R<Rel> {
        match r {
            Relation::Scan(i) => self.scan(*i, schemas),
            Relation::Distinct(source) => {
                let src = self.rel(source, base, schemas)?;
                Ok(Rel { term: self.distinct(src.term)? })
            }
            Relation::Filter { source, condition } => {
                let src = self.rel(source, base, schemas)?;
                let nonnull = source.never_null_columns(base, schemas);
                self.filter(condition, src.term, base, nonnull, schemas)
            }
            Relation::Project { source, target } => self.projection(source, target, base, schemas),
            Relation::Join { left, right, kind, condition } => self.join(left, right, *kind, condition, base, schemas),
            Relation::Group { source, keys, function } => self.group(source, keys, function, base, schemas),
            // Bare ORDER BY changes no multiplicity; a row slice does, and has no encoding here.
            Relation::Sort { source, offset, limit, keys } => {
                // `LIMIT 0` (or `FETCH NEXT 0 ROWS`) keeps no row, whatever the order
                if matches!(limit, Some(Expr::Literal { value, .. }) if value.trim() == "0") {
                    let src = self.rel(source, base, schemas)?;
                    let sort = src.term.sort();
                    return Ok(Rel { term: self.empty_table(sort)? });
                }
                if offset.is_some() || limit.is_some() {
                    return self.row_slice(source, offset.as_ref(), limit.as_ref(), keys, base, schemas);
                }
                self.rel(source, base, schemas)
            }
            Relation::Values { schema, content } => self.values(schema, content, base, schemas),
            Relation::Union(sides) => {
                let (l, r) = self.sides(sides, base, schemas)?;
                Ok(Rel { term: self.tm.mk_term(self.union_all_kind(), &[l, r])? })
            }
            // `INTERSECT` and `EXCEPT` without `ALL` return distinct rows; the `ALL` forms follow.
            Relation::Intersect(sides) => {
                let (l, r) = self.sides(sides, base, schemas)?;
                let both = self.tm.mk_term(self.intersection_kind(), &[l, r])?;
                Ok(Rel { term: self.distinct(both)? })
            }
            Relation::Except(sides) => {
                let (l, r) = self.sides(sides, base, schemas)?;
                let rest = self.tm.mk_term(self.difference_remove_kind(), &[l, r])?;
                Ok(Rel { term: self.distinct(rest)? })
            }
            // `INTERSECT ALL` keeps the fewer copies of a row, `EXCEPT ALL` the copies the first
            // branch has beyond the second's: multiplicities, which only bags have.
            Relation::IntersectAll(sides) => {
                if self.sem != Semantics::Bags {
                    return Err(unsupported("INTERSECT ALL under set semantics"));
                }
                let (l, r) = self.sides(sides, base, schemas)?;
                Ok(Rel { term: self.tm.mk_term(Kind::BagInterMin, &[l, r])? })
            }
            Relation::ExceptAll(sides) => {
                if self.sem != Semantics::Bags {
                    return Err(unsupported("EXCEPT ALL under set semantics"));
                }
                let (l, r) = self.sides(sides, base, schemas)?;
                Ok(Rel { term: self.tm.mk_term(Kind::BagDifferenceSubtract, &[l, r])? })
            }
        }
    }

    /// A row slice, `OFFSET o LIMIT l` under an `ORDER BY` whose keys contain a key of the rows: no
    /// two rows tie, so every row has its place, the number of rows sorted before it, and the slice
    /// keeps the rows placed in [o, o + l). Under ties the slice would depend on the order the rows
    /// come in, and is refused; so is a slice of a computed size, and one under set semantics. For
    /// `ORDER BY k LIMIT 2` over `rows`, k column 0, ascending and NULLs last,
    /// `(bag.filter (lambda ((x T)) (and (>= (bag.fold (lambda ((z T) (a Int)) (+ a 1)) 0 E) 0)
    /// (< (bag.fold (lambda ((z T) (a Int)) (+ a 1)) 0 E) 2))) rows)` with `E`, the rows before x,
    /// `(bag.filter (lambda ((y T)) (ite (nullable.is_null ((_ tuple.select 0) y)) false (ite
    /// (nullable.is_null ((_ tuple.select 0) x)) true (< (nullable.val ((_ tuple.select 0) y))
    /// (nullable.val ((_ tuple.select 0) x)))))) rows)`.
    fn row_slice(
        &mut self,
        source: &Relation,
        offset: Option<&Expr>,
        limit: Option<&Expr>,
        keys: &[SortKey],
        base: usize,
        schemas: &[Schema],
    ) -> R<Rel> {
        let constant = |e: Option<&Expr>| -> R<Option<i64>> {
            match e {
                None => Ok(None),
                Some(Expr::Literal { value, .. }) => {
                    value.trim().parse::<i64>().map(Some).map_err(|_| TranslateError::UnsupportedSort.into())
                }
                Some(_) => Err(TranslateError::UnsupportedSort.into()),
            }
        };
        let off = constant(offset)?.unwrap_or(0);
        let lim = constant(limit)?;
        let sorted: BTreeSet<usize> = keys.iter().map(|k| k.column as usize).collect();
        let unique = relation_keys(source, base, schemas).iter().any(|k| k.iter().all(|c| sorted.contains(c)));
        if self.sem != Semantics::Bags || !unique {
            return Err(TranslateError::UnsupportedSort.into());
        }
        let rows = self.rel(source, base, schemas)?.term;
        let elem = self.elem_of(&rows)?;
        let x = self.var(elem.clone(), "x")?;
        let y = self.var(elem, "y")?;
        // y sorts before x: lexicographically by the keys, each in its direction and nulls order
        let mut before = self.tm.mk_false();
        for key in keys.iter().rev() {
            let c = key.column as usize;
            let a = self.select(y.clone(), c)?;
            let b = self.select(x.clone(), c)?;
            let a_null = self.is_null(a.clone())?;
            let b_null = self.is_null(b.clone())?;
            let (va, vb) = (self.val(a.clone())?, self.val(b.clone())?);
            let values = if key.descending { self.less(vb, va)? } else { self.less(va, vb)? };
            let b_some = self.not(b_null.clone())?;
            let null_first = if key.nulls_first { b_some } else { self.tm.mk_false() };
            let some_first = if key.nulls_first { self.tm.mk_false() } else { self.tm.mk_true() };
            let rest = self.ite(b_null, some_first, values)?;
            let less = self.ite(a_null, null_first, rest)?;
            let same = self.tm.mk_term(Kind::Equal, &[a, b])?;
            let tie = self.and(vec![same, before])?;
            before = self.or(vec![less, tie])?;
        }
        let p = self.lambda(std::slice::from_ref(&y), before)?;
        let earlier = self.tm.mk_term(self.filter_kind(), &[p, rows.clone()])?;
        // the place: a fold counting the rows before x
        let int = self.tm.integer_sort();
        let z = self.var(self.elem_of(&rows)?, "z")?;
        let a = self.var(int, "a")?;
        let one = self.tm.mk_integer(1);
        let step = self.tm.mk_term(Kind::Add, &[a.clone(), one])?;
        let count = self.lambda(&[z, a], step)?;
        let zero = self.tm.mk_integer(0);
        let place = self.tm.mk_term(Kind::BagFold, &[count, zero, earlier])?;
        let first = self.tm.mk_integer(off);
        let mut kept = vec![self.tm.mk_term(Kind::Geq, &[place.clone(), first])?];
        if let Some(l) = lim {
            // SOUNDNESS: `off + l` wraps in a release build, and a wrapped bound would make
            // `LIMIT 9223372036854775807 OFFSET 1` an empty slice, equal to `WHERE false`. A
            // slice whose end has no i64 is refused instead.
            let end = off
                .checked_add(l)
                .ok_or_else(|| unsupported(format!("a row slice whose bound OFFSET {off} + LIMIT {l} overflows")))?;
            let end = self.tm.mk_integer(end);
            kept.push(self.tm.mk_term(Kind::Lt, &[place, end])?);
        }
        let body = self.and(kept)?;
        let q = self.lambda(&[x], body)?;
        Ok(Rel { term: self.tm.mk_term(self.filter_kind(), &[q, rows])? })
    }

    /// The two branches of a set operation, which cvc5 needs over one tuple sort.
    fn sides(&mut self, sides: &[Box<Relation>; 2], base: usize, schemas: &[Schema]) -> R<(Term, Term)> {
        let l = self.rel(&sides[0], base, schemas)?;
        let r = self.rel(&sides[1], base, schemas)?;
        if l.term.sort() != r.term.sort() {
            return Err(unsupported(format!(
                "set operation over branches of different row sorts: {} against {}",
                self.elem_of(&l.term)?,
                self.elem_of(&r.term)?
            )));
        }
        Ok((l.term, r.term))
    }

    /// A table: a constant of the collection sort, with its `NOT NULL` columns and keys asserted on
    /// the first scan (`Cvc5AbstractTranslator.assertKeys`).
    fn scan(&mut self, i: usize, schemas: &[Schema]) -> R<Rel> {
        if let Some((_, t)) = &self.tables[i] {
            return Ok(Rel { term: t.clone() });
        }
        let s = &schemas[i];
        let row = self.row_sort(&s.types)?;
        let table_sort = self.table_sort(row.clone())?;
        let name = s.name.clone();
        let bound = self.sizes.get(i).copied();
        if let (Some(n), false) = (bound, self.closing) {
            let t = self.bounded_table(i, &name, &row, table_sort, n, s)?;
            self.tables[i] = Some((name.clone(), t.clone()));
            // A bounded table keeps its constraints as an unbounded one does: a bounded model that
            // broke one would be an alarm against a proof that used it.
            self.assert_checks(i, &name, &t, s, schemas);
            self.assert_references(schemas);
            return Ok(Rel { term: t });
        }
        let t = self.tm.mk_const(table_sort.clone(), &name)?;
        self.declarations.push(format!("(declare-const {t} {table_sort})"));
        self.tables[i] = Some((name.clone(), t.clone()));
        // Under bounded model finding, a table a reference reaches is the unbounded one within so
        // many rows, its constraints as below.
        if let Some(n) = bound {
            let within = self.within_rows(&t, &name, &row, n)?;
            self.constraints.push((format!("{name}: at most {n} rows"), within));
        }
        let sorts = row.tuple_element_sorts()?;
        // A NOT NULL column holds no null: the bag of its values has no null in it.
        for (j, nullable) in s.nullable.iter().enumerate().take(s.types.len()) {
            if !nullable {
                let no_null = self.no_null_in(t.clone(), j, &sorts[j])?;
                self.constraints.push((format!("{name}: column {j} is NOT NULL"), no_null));
            }
        }
        // A key: no two rows agree on it. Only the keys Postgres enforces on every row; a `UNIQUE`
        // over a column that may be NULL holds of the rows with no NULL in it alone (`unique`).
        for key in s.enforced_keys() {
            if key.iter().any(|c| *c >= s.types.len()) {
                self.skipped.insert((i, 2, "a key over a column the table does not have".to_string()));
                continue;
            }
            let distinct = self.no_two_rows_agree(&t, key, false)?;
            let cols: Vec<String> = key.iter().map(|c| c.to_string()).collect();
            self.constraints.push((format!("{name}: key ({}): no two rows agree on it", cols.join(", ")), distinct));
        }
        for cols in &s.unique {
            let distinct = self.no_two_rows_agree(&t, cols, true)?;
            let cols: Vec<String> = cols.iter().map(|c| c.to_string()).collect();
            self.constraints.push((
                format!("{name}: unique ({}): no two rows with no NULL in it agree on it", cols.join(", ")),
                distinct,
            ));
        }
        self.assert_checks(i, &name, &t, s, schemas);
        self.assert_references(schemas);
        Ok(Rel { term: t })
    }

    /// No two rows of `t` agree on the columns `cols`; with `non_null`, no two of the rows that hold a
    /// value in every one of them, which is a `UNIQUE` over a column that may be NULL. Under bags,
    /// the values form a set:
    ///   `(= (bag.setof ((_ table.project cols) t)) ((_ table.project cols) t))`,
    /// over `(bag.filter (lambda (x) (and (nullable.is_some x.c) ..)) t)` with `non_null`. Under sets
    /// a row cannot repeat, and two rows that agree on `cols` and differ elsewhere are none:
    ///   `(= (set.filter (lambda (p) (and (= p.c p.(w+c)) .. (not (= p.0 p.w) ..))) (rel.product t t))
    ///       (as set.empty ..))`.
    fn no_two_rows_agree(&mut self, t: &Term, cols: &[usize], non_null: bool) -> R<Term> {
        let filled = |e: &mut Encoder, x: &Term, base: usize| -> R<Vec<Term>> {
            let mut some = Vec::new();
            if non_null {
                for &c in cols {
                    let cell = e.select(x.clone(), base + c)?;
                    some.push(e.is_some(cell)?);
                }
            }
            Ok(some)
        };
        match self.sem {
            Semantics::Bags => {
                let rows = if non_null {
                    let elem = self.elem_of(t)?;
                    let x = self.var(elem, "u")?;
                    let some = filled(self, &x, 0)?;
                    let body = self.and(some)?;
                    let p = self.lambda(&[x], body)?;
                    self.tm.mk_term(self.filter_kind(), &[p, t.clone()])?
                } else {
                    t.clone()
                };
                let idx: Vec<u32> = cols.iter().map(|c| *c as u32).collect();
                let projection = self.project(&idx, rows)?;
                let set = self.distinct(projection.clone())?;
                Ok(self.tm.mk_term(Kind::Equal, &[set, projection])?)
            }
            Semantics::Sets => {
                let width = self.width(&t.sort())?;
                let pairs = self.tm.mk_term(self.product_kind(), &[t.clone(), t.clone()])?;
                let elem = self.elem_of(&pairs)?;
                let x = self.var(elem, "u")?;
                let mut agree = filled(self, &x, 0)?;
                for &c in cols {
                    let (a, b) = (self.select(x.clone(), c)?, self.select(x.clone(), width + c)?);
                    agree.push(self.tm.mk_term(Kind::Equal, &[a, b])?);
                }
                let mut same = Vec::with_capacity(width);
                for c in 0..width {
                    let (a, b) = (self.select(x.clone(), c)?, self.select(x.clone(), width + c)?);
                    same.push(self.tm.mk_term(Kind::Equal, &[a, b])?);
                }
                let same = self.and(same)?;
                agree.push(self.not(same)?);
                let body = self.and(agree)?;
                let p = self.lambda(&[x], body)?;
                let clash = self.tm.mk_term(self.filter_kind(), &[p, pairs])?;
                self.is_empty(clash)
            }
        }
    }

    /// Every table a `FOREIGN KEY` reaches from the tables the queries scan, and from those in turn,
    /// declared as [`Self::scan`] declares a table the queries read, with its `NOT NULL` columns,
    /// keys, `CHECK`s and references (#414). The schema is then encoded honestly: a row of a table
    /// read that refers to a parent has one, whose own constraints it meets, and a model breaks
    /// none of the constraints the plan carries. Every other table may be empty, and an empty table
    /// meets every constraint, so none of them is declared. Under bounded model finding each of
    /// these tables takes the rows its children need at most ([`Self::size_parents`]).
    fn close_references(&mut self, schemas: &[Schema]) -> R<()> {
        let mut order: Vec<usize> = Vec::new();
        let mut queue: std::collections::VecDeque<usize> = self.queried.iter().copied().collect();
        while let Some(j) = queue.pop_front() {
            for r in &schemas[j].references {
                if self.tables[r.table].is_none() && !order.contains(&r.table) {
                    order.push(r.table);
                    queue.push_back(r.table);
                }
            }
        }
        if order.is_empty() {
            return Ok(());
        }
        if !self.sizes.is_empty() {
            self.size_parents(&order, schemas);
        }
        self.closing = true;
        let declared = order.iter().try_for_each(|&p| self.scan(p, schemas).map(drop));
        self.closing = false;
        declared
    }

    /// The rows each of `parents` holds at most under bounded model finding: one for each reference
    /// into it from a row of another table, the tables read at their sizes and the parents at
    /// theirs; a self-reference adds none, since a row may refer to itself. Rows may share a
    /// parent and a parent may hold fewer ([`Self::within_rows`]), so off a cycle of
    /// references a parent holds the rows any database of the read tables' sizes needs, and the
    /// sizes settle in as many rounds as there are parents. On a cycle, and past one, they would
    /// grow without end, and stop at the rows of the tables read times the parents.
    fn size_parents(&mut self, parents: &[usize], schemas: &[Schema]) {
        let rows: u64 = self.queried.iter().map(|&i| u64::from(self.sizes[i])).sum();
        let most = u32::try_from(rows * parents.len() as u64).unwrap_or(u32::MAX);
        let tables: Vec<usize> = self.queried.iter().chain(parents).copied().collect();
        let mut growing = Vec::new();
        for _ in 0..=parents.len() {
            growing.clear();
            for &p in parents {
                let need: u64 = tables
                    .iter()
                    .filter(|&&c| c != p)
                    .map(|&c| {
                        let refs = schemas[c].references.iter().filter(|r| r.table == p).count() as u64;
                        refs * u64::from(self.sizes[c])
                    })
                    .sum();
                let need = u32::try_from(need).unwrap_or(u32::MAX);
                if self.sizes[p] != need {
                    self.sizes[p] = need;
                    growing.push(p);
                }
            }
            if growing.is_empty() {
                return;
            }
        }
        for p in growing {
            self.sizes[p] = most;
        }
    }

    /// A CHECK: no row of `t` meets its violation, the condition of `WHERE NOT (c)`
    /// (`Schema::violations`), since Postgres refused every row on which `c` is false. One the
    /// encoding cannot read is left out, which only widens the instances: so is one in which a
    /// date meets a value of another type the plan types alike ([`expr_value`]), which it would
    /// read in two units as one. Each one left out is noted, for a model that holds a row of the
    /// table ([`Self::skipped`]).
    fn assert_checks(&mut self, i: usize, name: &str, t: &Term, s: &Schema, schemas: &[Schema]) {
        let nonnull: Vec<bool> = s.nullable.iter().map(|n| !n).collect();
        let row: Vec<ValueType> = s.types.iter().map(|ty| ValueType::of(*ty)).collect();
        for (k, v) in s.violations.iter().enumerate() {
            let none = match expr_value(v, &row, schemas) {
                Ok(_) => self.filter(v, t.clone(), 0, nonnull.clone(), schemas).and_then(|r| self.is_empty(r.term)).ok(),
                Err(_) => None,
            };
            match none {
                Some(none) => self.constraints.push((format!("{name}: CHECK {k}: no row breaks it"), none)),
                None => {
                    self.skipped.insert((i, 1, format!("CHECK {k}, which the encoding does not read")));
                }
            }
        }
    }

    /// Each `FOREIGN KEY` (`Schema::references`) both of whose tables are scanned, once. The tables a
    /// reference reaches from those the queries read are scanned too ([`Self::close_references`]),
    /// so every reference of a table in the problem is asserted.
    fn assert_references(&mut self, schemas: &[Schema]) {
        for (j, s) in schemas.iter().enumerate() {
            let Some((child_name, child)) = self.tables.get(j).cloned().flatten() else { continue };
            for (k, r) in s.references.iter().enumerate() {
                if self.referenced.contains(&(j, k)) {
                    continue;
                }
                let Some((parent_name, parent)) = self.tables.get(r.table).cloned().flatten() else { continue };
                self.referenced.insert((j, k));
                let cols = |c: &[usize]| c.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ");
                match self.reference(&child, &parent, r, &s.nullable) {
                    Ok(inclusion) => self.constraints.push((
                        format!(
                            "{child_name}: columns ({}) reference {parent_name} ({}): every non-null value is the parent's",
                            cols(&r.columns),
                            cols(&r.to)
                        ),
                        inclusion,
                    )),
                    Err(_) => {
                        let what = format!(
                            "the FOREIGN KEY from columns ({}) to {parent_name}, which the encoding does not read",
                            cols(&r.columns)
                        );
                        self.skipped.insert((j, 1, what));
                    }
                }
            }
        }
    }

    /// `MATCH SIMPLE`: the values of the referencing columns, on the rows where none is NULL, are
    /// among the values of the referenced columns,
    ///   `(bag.subbag (bag.setof ((_ table.project cols) (bag.filter none-null child)))
    ///                (bag.setof ((_ table.project to) parent)))`,
    /// or `set.subset` of the two under sets. The filter tests only the columns that may be NULL,
    /// and is left out where none may: the `NOT NULL` constraints already say it, and cvc5 is far
    /// slower with a filter it does not need.
    fn reference(&mut self, child: &Term, parent: &Term, r: &Reference, nullable: &[bool]) -> R<Term> {
        let may_be_null: Vec<usize> =
            r.columns.iter().copied().filter(|&c| nullable.get(c).copied().unwrap_or(true)).collect();
        let referencing = if may_be_null.is_empty() {
            child.clone()
        } else {
            let elem = self.elem_of(child)?;
            let x = self.var(elem, "f")?;
            let mut some = Vec::with_capacity(may_be_null.len());
            for c in may_be_null {
                let cell = self.select(x.clone(), c)?;
                some.push(self.is_some(cell)?);
            }
            let body = self.and(some)?;
            let p = self.lambda(&[x], body)?;
            self.tm.mk_term(self.filter_kind(), &[p, child.clone()])?
        };
        let cols: Vec<u32> = r.columns.iter().map(|&c| c as u32).collect();
        let to: Vec<u32> = r.to.iter().map(|&c| c as u32).collect();
        let from = self.project(&cols, referencing)?;
        let into = self.project(&to, parent.clone())?;
        if from.sort() != into.sort() {
            return Err(unsupported("a reference between columns of two sorts"));
        }
        Ok(match self.sem {
            Semantics::Bags => {
                let (a, b) = (self.distinct(from)?, self.distinct(into)?);
                self.tm.mk_term(Kind::BagSubbag, &[a, b])?
            }
            Semantics::Sets => self.tm.mk_term(Kind::SetSubset, &[from, into])?,
        })
    }

    /// A table a reference reaches, within `n` rows under bounded model finding: a subbag of `n` row
    /// constants `T__r1 .. T__rn`,
    ///   `(bag.subbag T (bag.union_disjoint (bag T__r1 1) .. (bag T__rn 1)))`,
    /// or `set.subset` of their union under sets. `T` is otherwise the unbounded table, whose
    /// constraints [`Self::scan`] asserts as for any other: it may be empty, and the row constants
    /// carry none of them.
    fn within_rows(&mut self, t: &Term, name: &str, row: &Sort, n: u32) -> R<Term> {
        let mut rows = self.empty_table(t.sort())?;
        for i in 1..=n {
            let r = self.tm.mk_const(row.clone(), &format!("{name}__r{i}"))?;
            self.declarations.push(format!("(declare-const {r} {row})"));
            let part = self.singleton(r)?;
            rows = if i == 1 {
                part
            } else {
                match self.sem {
                    Semantics::Bags => self.tm.mk_term(Kind::BagUnionDisjoint, &[rows, part])?,
                    Semantics::Sets => self.tm.mk_term(Kind::SetUnion, &[rows, part])?,
                }
            };
        }
        Ok(match self.sem {
            Semantics::Bags => self.tm.mk_term(Kind::BagSubbag, &[t.clone(), rows])?,
            Semantics::Sets => self.tm.mk_term(Kind::SetSubset, &[t.clone(), rows])?,
        })
    }

    /// A table of exactly `n` rows, for bounded model finding: `n` row constants `T__r1 .. T__rn`,
    ///   `(bag.union_disjoint (bag T__r1 1) .. (bag T__rn 1))`,
    /// which may be equal, so a row may repeat. Its constraints hold row by row: a NOT NULL column
    /// holds a value in every row, and no two rows agree on a key. The multiplicities are
    /// constants, which lets the rewriter evaluate the operators over the table: with a symbolic
    /// multiplicity, even one row of `GROUP BY .. HAVING COUNT(*) >= 3` runs out of time.
    ///
    /// A `UNIQUE` over a column that may be NULL (`Schema::unique`) holds of two rows that both
    /// hold a value in each of its columns, as a key holds of any two.
    fn bounded_table(&mut self, index: usize, name: &str, row: &Sort, table_sort: Sort, n: u32, s: &Schema) -> R<Term> {
        let width = s.types.len();
        let keys: Vec<(Vec<usize>, bool)> = s
            .enforced_keys()
            .map(|k| (k.clone(), false))
            .chain(s.unique.iter().map(|u| (u.clone(), true)))
            .filter(|(k, _)| k.iter().all(|c| *c < width))
            .collect();
        let one = self.tm.mk_integer(1);
        let mut rows: Vec<Term> = Vec::new();
        let mut table = self.empty_table(table_sort)?;
        for i in 1..=n {
            let r = self.tm.mk_const(row.clone(), &format!("{name}__r{i}"))?;
            self.declarations.push(format!("(declare-const {r} {row})"));
            let mut c = Vec::new();
            for (j, nullable) in s.nullable.iter().enumerate().take(width) {
                if !nullable {
                    let cell = self.select(r.clone(), j)?;
                    c.push(self.is_some(cell)?);
                }
            }
            for r0 in &rows {
                for (key, non_null) in &keys {
                    let idx: Vec<u32> = key.iter().map(|c| *c as u32).collect();
                    let op = self.tm.mk_op(Kind::TupleProject, &idx)?;
                    let a = self.tm.mk_term_from_op(op.clone(), std::slice::from_ref(&r))?;
                    let b = self.tm.mk_term_from_op(op, std::slice::from_ref(r0))?;
                    let mut same = vec![self.tm.mk_term(Kind::Equal, &[a, b])?];
                    if *non_null {
                        for &k in key {
                            let cell = self.select(r.clone(), k)?;
                            same.push(self.is_some(cell)?);
                        }
                    }
                    let same = self.and(same)?;
                    c.push(self.not(same)?);
                }
            }
            if !c.is_empty() {
                let c = self.and(c)?;
                self.constraints.push((format!("{name}: row {i} of {n}"), c));
            }
            let part = self.tm.mk_term(Kind::BagMake, &[r.clone(), one.clone()])?;
            table = if i == 1 { part } else { self.tm.mk_term(Kind::BagUnionDisjoint, &[table, part])? };
            rows.push(r);
        }
        self.row_constants[index] = rows;
        Ok(table)
    }

    /// The strings the engine's text holds, as a regular expression: every character of cvc5's
    /// alphabet (U+0000 to U+2FFFF) but the surrogates U+D800 to U+DFFF, which are no characters,
    /// and in PostgreSQL but U+0000, which its text cannot hold (`chr(0)` is an error, and so is
    /// the byte in a literal). MySQL's `utf8mb4` holds U+0000. SQLite's text can, and no row of
    /// the SQLite dialect does: a string there is one with no U+0000 in it (`crate::sqlite`,
    /// "Typed rows"), since SQLite's own functions do not agree on where such a string ends.
    ///   `(re.* (re.union (re.range "\u{1}" "\u{d7ff}") (re.range "\u{e000}" "\u{2ffff}")))`
    fn alphabet(&mut self) -> R<Term> {
        let first = self.dialect.pick(ByDialect { postgres: "\\u{1}", mysql: "\\u{0}", sqlite: "\\u{1}" });
        let mut ranges = Vec::with_capacity(2);
        for (lo, hi) in [(first, "\\u{d7ff}"), ("\\u{e000}", "\\u{2ffff}")] {
            let (lo, hi) = (self.tm.mk_string(lo, true), self.tm.mk_string(hi, true));
            ranges.push(self.tm.mk_term(Kind::RegexpRange, &[lo, hi])?);
        }
        let character = self.tm.mk_term(Kind::RegexpUnion, &ranges)?;
        Ok(self.tm.mk_term(Kind::RegexpStar, &[character])?)
    }

    /// Whether the string `s` has a character the engine's text does not hold, said of one row's
    /// value: `(str.contains s "\u{0}")` in PostgreSQL and SQLite, or a surrogate somewhere in it,
    ///   `(str.in_re s (re.++ re.all (re.range "\u{d800}" "\u{dfff}") re.all))`.
    /// The same strings as those outside [`Self::alphabet`]; cvc5 decides this spelling of them
    /// about a row constant where it runs out of time on the other, and the other about the rows
    /// of a table where it runs out of time on this one.
    fn foreign(&mut self, s: Term) -> R<Term> {
        let (lo, hi) = (self.tm.mk_string("\\u{d800}", true), self.tm.mk_string("\\u{dfff}", true));
        let surrogate = self.tm.mk_term(Kind::RegexpRange, &[lo, hi])?;
        let all = self.tm.mk_regexp_all();
        let around = self.tm.mk_term(Kind::RegexpConcat, &[all.clone(), surrogate, all])?;
        let mut any = vec![self.tm.mk_term(Kind::StringInRegexp, &[s.clone(), around])?];
        if self.dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: true }) {
            let nul = self.tm.mk_string("\\u{0}", true);
            any.push(self.tm.mk_term(Kind::StringContains, &[s, nul])?);
        }
        self.or(any)
    }

    /// Every string of every table is one the engine's text holds, for the second question of
    /// [`solve`]. A table of row constants (bounded model finding) takes a fact for each row
    /// ([`Self::foreign`]), and any other table an emptiness, as a `NOT NULL` column does
    /// ([`Self::no_null_in`]), over [`Self::alphabet`]:
    ///   `(= (bag.filter (lambda (t) (or (and (nullable.is_some t.j) (not (str.in_re (nullable.val t.j) A))) ..)) T) empty)`.
    fn assert_alphabet(&mut self, schemas: &[Schema]) -> R<()> {
        let alphabet = self.alphabet()?;
        for (i, s) in schemas.iter().enumerate() {
            let Some((name, t)) = self.tables[i].clone() else { continue };
            let text: Vec<usize> = (0..s.types.len()).filter(|&j| s.types[j] == Type::Varchar).collect();
            if text.is_empty() {
                continue;
            }
            // Whether the row `x` holds a string the engine does not, in one of its text columns.
            let outside = |e: &mut Encoder, x: &Term, ground: bool| -> R<Term> {
                let mut any = Vec::with_capacity(text.len());
                for &j in &text {
                    let cell = e.select(x.clone(), j)?;
                    let some = e.is_some(cell.clone())?;
                    let value = e.val(cell)?;
                    let foreign = if ground {
                        e.foreign(value)?
                    } else {
                        let within = e.tm.mk_term(Kind::StringInRegexp, &[value, alphabet.clone()])?;
                        e.not(within)?
                    };
                    any.push(e.and(vec![some, foreign])?);
                }
                e.or(any)
            };
            let rows = self.row_constants[i].clone();
            let holds = if rows.is_empty() {
                let elem = self.elem_of(&t)?;
                let x = self.var(elem, "a")?;
                let body = outside(self, &x, false)?;
                let p = self.lambda(&[x], body)?;
                let strangers = self.tm.mk_term(self.filter_kind(), &[p, t])?;
                self.is_empty(strangers)?
            } else {
                let mut within = Vec::with_capacity(rows.len());
                for r in &rows {
                    let out = outside(self, r, true)?;
                    within.push(self.not(out)?);
                }
                self.and(within)?
            };
            self.constraints.push((format!("{name}: every string is one {} holds", engine_name(self.dialect)), holds));
        }
        Ok(())
    }

    /// Whether `value`, a column's value that is not NULL, is one a column of that limit holds:
    ///   `(and (is_int (* 100.0 v)) (< (- 1000000.0) v) (< v 1000000.0))` of a `NUMERIC(8,2)`,
    ///   `(<= (str.len v) 8)` of a `VARCHAR(8)`, `(and (<= (- 32768) v) (<= v 32767))` of a
    /// `SMALLINT`.
    /// Asserted of every row by [`Self::assert_limits`], and asked of a model's cell, which is
    /// a constant, so that it simplifies to `true` or `false` ([`Self::cells_of`]).
    ///
    /// Without `precise`, a `NUMERIC`'s upper bound is left out: what is left holds of a
    /// PostgreSQL column with a `NaN` in it, which is above every number, on every scale, and
    /// below none ([`solve`]).
    fn fits(&mut self, value: Term, limit: Limit, precise: bool) -> R<Term> {
        // 10^n as a real, for any n: `1000.0`, or `(/ 1 1000)`.
        let power = |e: &mut Encoder, n: i64| -> R<Term> {
            let digits = format!("1{}", "0".repeat(n.unsigned_abs() as usize));
            let text = if n < 0 { format!("1/{digits}") } else { digits };
            e.tm.mk_real_from_str(&text).map_err(|_| Failure::Cvc5(format!("the real {text}")))
        };
        match limit {
            Limit::Numeric { precision, scale } => {
                let scaled = if scale == 0 {
                    value.clone()
                } else {
                    let unit = power(self, i64::from(scale))?;
                    self.tm.mk_term(Kind::Mult, &[unit, value.clone()])?
                };
                let whole = self.tm.mk_term(Kind::IsInteger, &[scaled])?;
                let bound = power(self, i64::from(precision) - i64::from(scale))?;
                let least = self.tm.mk_term(Kind::Neg, std::slice::from_ref(&bound))?;
                let above = self.tm.mk_term(Kind::Lt, &[least, value.clone()])?;
                if !precise {
                    return self.and(vec![whole, above]);
                }
                let below = self.tm.mk_term(Kind::Lt, &[value, bound])?;
                self.and(vec![whole, above, below])
            }
            Limit::Length(n) => {
                let length = self.tm.mk_term(Kind::StringLength, &[value])?;
                let most = self.integer(&n.to_string())?;
                Ok(self.tm.mk_term(Kind::Leq, &[length, most])?)
            }
            Limit::Bits(bits) => {
                let half = 1i128 << (bits.clamp(1, 64) - 1);
                let (least, most) = (self.integer(&(-half).to_string())?, self.integer(&(half - 1).to_string())?);
                let above = self.tm.mk_term(Kind::Leq, &[least, value.clone()])?;
                let below = self.tm.mk_term(Kind::Leq, &[value, most])?;
                self.and(vec![above, below])
            }
        }
    }

    /// The real constant `text` spells.
    fn real(&mut self, text: &str) -> R<Term> {
        self.tm.mk_real_from_str(text).map_err(|_| Failure::Cvc5(format!("the real {text}")))
    }

    /// The integer constant `text` spells.
    fn integer(&mut self, text: &str) -> R<Term> {
        self.tm.mk_integer_from_str(text).map_err(|_| Failure::Cvc5(format!("the integer {text}")))
    }

    /// Every value of every table is one its column's declared type holds ([`Schema::limits`]),
    /// for a question [`solve`] asks again (#470). As [`Self::assert_alphabet`]: a table of row
    /// constants takes a fact for each row, and any other table an emptiness,
    ///   `(= (bag.filter (lambda (t) (or (and (nullable.is_some t.j) (not F)) ..)) T) empty)`,
    /// with `F` what [`Self::fits`] says of `(nullable.val t.j)`.
    ///
    /// Every database of the pair meets it: the engine rounds a number to its column's scale as
    /// it stores it, and refuses a string longer than its `varchar(n)`, an integer outside its
    /// type's range. So `unsat` under it is a proof. A number with more digits than the precision
    /// is refused too, and MySQL's `DECIMAL` holds nothing else; PostgreSQL's `numeric` holds
    /// `NaN`, above every number, so its precision is asserted only where [`Held::numbers`] says
    /// to, and `unsat` under that is no proof ([`solve`]).
    fn assert_limits(&mut self, schemas: &[Schema]) -> R<()> {
        let precise = self.held.numbers || self.dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: true });
        for (i, s) in schemas.iter().enumerate() {
            let Some((name, t)) = self.tables[i].clone() else { continue };
            let limited: Vec<(usize, Limit)> =
                s.limits.iter().enumerate().filter_map(|(j, l)| l.map(|l| (j, l))).filter(|(j, _)| *j < s.types.len()).collect();
            if limited.is_empty() {
                continue;
            }
            // Whether the row `x` holds a value outside its column's limit.
            let outside = |e: &mut Encoder, x: &Term| -> R<Term> {
                let mut any = Vec::with_capacity(limited.len());
                for &(j, limit) in &limited {
                    let cell = e.select(x.clone(), j)?;
                    let some = e.is_some(cell.clone())?;
                    let value = e.val(cell)?;
                    let fits = e.fits(value, limit, precise)?;
                    let fits = e.not(fits)?;
                    any.push(e.and(vec![some, fits])?);
                }
                e.or(any)
            };
            let rows = self.row_constants[i].clone();
            let holds = if rows.is_empty() {
                let elem = self.elem_of(&t)?;
                let x = self.var(elem, "h")?;
                let body = outside(self, &x)?;
                let p = self.lambda(&[x], body)?;
                let strangers = self.tm.mk_term(self.filter_kind(), &[p, t])?;
                self.is_empty(strangers)?
            } else {
                let mut within = Vec::with_capacity(rows.len());
                for r in &rows {
                    let out = outside(self, r)?;
                    within.push(self.not(out)?);
                }
                self.and(within)?
            };
            self.constraints.push((format!("{name}: every value is one its column's declared type holds"), holds));
        }
        Ok(())
    }

    /// Every parameter is NULL or a value [`parameter_holds`], for [`rebind`]:
    ///   `(or (not (nullable.is_some p)) (and (<= (- 32768) (nullable.val p)) (<= (nullable.val p) 32767)))`.
    fn assert_parameters(&mut self) -> R<()> {
        for (n, (ty, carrier)) in self.parameters.clone() {
            let some = self.is_some(carrier.clone())?;
            let null = self.not(some)?;
            let value = self.val(carrier)?;
            let holds = match parameter_range(ty) {
                Some((least, most)) => {
                    let [least, most] = [least, most].map(|end| end.to_string());
                    let (least, most) = match ty {
                        Type::Real => (self.real(&least)?, self.real(&most)?),
                        _ => (self.integer(&least)?, self.integer(&most)?),
                    };
                    let mut within = vec![
                        self.tm.mk_term(Kind::Leq, &[least, value.clone()])?,
                        self.tm.mk_term(Kind::Leq, &[value.clone(), most])?,
                    ];
                    if ty == Type::Real {
                        within.push(self.tm.mk_term(Kind::IsInteger, &[value])?);
                    }
                    self.and(within)?
                }
                None if ty == Type::Varchar => {
                    let foreign = self.foreign(value)?;
                    self.not(foreign)?
                }
                None => continue,
            };
            let holds = self.or(vec![null, holds])?;
            self.constraints.push((format!("${n}: a value any type it may have holds"), holds));
        }
        Ok(())
    }

    /// `(= (bag.count (tuple null) ((_ table.project j) T)) 0)`, or under sets that the null tuple
    /// is not a member of the projection.
    fn no_null_in(&mut self, table: Term, j: usize, col_sort: &Sort) -> R<Term> {
        let null = self.null(col_sort.clone())?;
        Ok(match self.sem {
            Semantics::Bags => {
                // `(= (bag.filter (lambda t. (= t.j null)) T) empty)`: an emptiness the solver
                // decides with one lemma per row it knows, where a count of a projection would
                // bring the whole map machinery (preimage sums) to every table column
                let elem = self.elem_of(&table)?;
                let t = self.var(elem, "n")?;
                let cell = self.select(t.clone(), j)?;
                let is_null = self.tm.mk_term(Kind::Equal, &[cell, null])?;
                let p = self.lambda(&[t], is_null)?;
                let nulls = self.tm.mk_term(self.filter_kind(), &[p, table])?;
                self.is_empty(nulls)?
            }
            Semantics::Sets => {
                let column = self.project(&[j as u32], table)?;
                let null_row = self.tm.mk_tuple(&[null])?;
                let member = self.member(null_row, column)?;
                self.not(member)?
            }
        })
    }

    fn filter(&mut self, condition: &Expr, table: Term, base: usize, nonnull: Vec<bool>, schemas: &[Schema]) -> R<Rel> {
        let elem = self.elem_of(&table)?;
        let t = self.var(elem, "t")?;
        let row = Row { var: t.clone(), base, nonnull };
        let body = self.condition(condition, &row, schemas)?;
        let p = self.lambda(&[t], body)?;
        Ok(Rel { term: self.tm.mk_term(self.filter_kind(), &[p, table])? })
    }

    /// Column references alone are the cheap `table.project`; anything else maps a lambda.
    fn projection(&mut self, source: &Relation, target: &[Expr], base: usize, schemas: &[Schema]) -> R<Rel> {
        let src = self.rel(source, base, schemas)?;
        let width = self.width(&src.term.sort())?;
        let mut indices = Vec::with_capacity(target.len());
        for e in target {
            match e {
                Expr::Column { index, .. } if (*index as usize) >= base => {
                    let i = *index as usize;
                    if i - base >= width {
                        return Err(TranslateError::ColumnOutOfRange.into());
                    }
                    indices.push((i - base) as u32);
                }
                // an expression, or a column of an enclosing row: a map over the rows
                _ => {
                    indices.clear();
                    break;
                }
            }
        }
        if indices.len() == target.len() && !target.is_empty() {
            return Ok(Rel { term: self.project(&indices, src.term)? });
        }
        let elem = self.elem_of(&src.term)?;
        let t = self.var(elem, "t")?;
        let row = Row { var: t.clone(), base, nonnull: source.never_null_columns(base, schemas) };
        let cells: Vec<Term> = target.iter().map(|e| self.expr(e, &row, schemas)).collect::<R<_>>()?;
        let body = self.tm.mk_tuple(&cells)?;
        let f = self.lambda(&[t], body)?;
        Ok(Rel { term: self.tm.mk_term(self.map_kind(), &[f, src.term])? })
    }

    fn values(&mut self, schema: &[Type], content: &[Vec<Expr>], base: usize, schemas: &[Schema]) -> R<Rel> {
        let row_sort = self.row_sort(schema)?;
        let table_sort = self.table_sort(row_sort.clone())?;
        if content.is_empty() {
            return Ok(Rel { term: self.empty_table(table_sort)? });
        }
        // A `VALUES` row has no row of its own in scope: a cell may read an enclosing row's
        // columns (below `base`), never one at or above it, so the dummy is never read. A cell
        // that tries is refused rather than encoded as a read of an unbound variable.
        let dummy = self.var(row_sort, "v")?;
        let row = Row { var: dummy, base, nonnull: Vec::new() };
        let mut rows = Vec::with_capacity(content.len());
        for cells in content {
            if cells.len() != schema.len() {
                return Err(TranslateError::MalformedShape("values row width".into()).into());
            }
            if let Some(c) = cells.iter().find_map(|e| column_at_or_above(e, base)) {
                return Err(TranslateError::MalformedShape(format!(
                    "a values cell reads column {c}, at or above its scope's base {base}"
                ))
                .into());
            }
            let mut terms = Vec::with_capacity(cells.len());
            for (cell, ty) in cells.iter().zip(schema) {
                let t = self.expr(cell, &row, schemas)?;
                terms.push(self.as_type(t, *ty)?);
            }
            let tuple = self.tm.mk_tuple(&terms)?;
            rows.push(self.singleton(tuple)?);
        }
        let mut union = rows[0].clone();
        for r in &rows[1..] {
            union = self.tm.mk_term(self.union_all_kind(), &[union, r.clone()])?;
        }
        Ok(Rel { term: union })
    }

    fn join(
        &mut self,
        left: &Relation,
        right: &Relation,
        kind: JoinKind,
        condition: &Expr,
        base: usize,
        schemas: &[Schema],
    ) -> R<Rel> {
        let a = self.rel(left, base, schemas)?.term;
        let b = self.rel(right, base, schemas)?.term;
        let mut product = self.tm.mk_term(self.product_kind(), &[a.clone(), b.clone()])?;
        let mut nonnull = left.never_null_columns(base, schemas);
        nonnull.extend(right.never_null_columns(base, schemas));
        if !is_true(condition) {
            product = self.filter(condition, product, base, nonnull.clone(), schemas)?.term;
        }
        Ok(Rel {
            term: match kind {
                JoinKind::Inner => product,
                JoinKind::Left => {
                    let padded = self.unmatched(&a, &b, condition, Side::Left, base, &nonnull, schemas)?;
                    self.tm.mk_term(self.union_all_kind(), &[padded, product])?
                }
                JoinKind::Right => {
                    let padded = self.unmatched(&a, &b, condition, Side::Right, base, &nonnull, schemas)?;
                    self.tm.mk_term(self.union_all_kind(), &[padded, product])?
                }
                JoinKind::Full => {
                    let l = self.unmatched(&a, &b, condition, Side::Left, base, &nonnull, schemas)?;
                    let r = self.unmatched(&a, &b, condition, Side::Right, base, &nonnull, schemas)?;
                    let both = self.tm.mk_term(self.union_all_kind(), &[l, r])?;
                    self.tm.mk_term(self.union_all_kind(), &[both, product])?
                }
            },
        })
    }

    /// The rows of one side that no row of the other joins with, each padded with nulls on the
    /// other side: `(bag.filter (lambda u. (= (bag.filter (lambda v. cond(u, v)) other) empty)) side)`,
    /// mapped onto the padded row. A row matching `k` rows contributes no padded row while an
    /// unmatched one keeps every copy, as with the difference `side - project(matched)`, but the
    /// anti-join is a filter whose predicate the solver can compare with another side's predicate
    /// pointwise, where a difference of two projections asks for the multiplicities of both.
    #[allow(clippy::too_many_arguments)]
    fn unmatched(
        &mut self,
        a: &Term,
        b: &Term,
        condition: &Expr,
        side: Side,
        base: usize,
        nonnull: &[bool],
        schemas: &[Schema],
    ) -> R<Term> {
        let (side_table, other) = match side {
            Side::Left => (a, b),
            Side::Right => (b, a),
        };
        let s_elem = self.elem_of(side_table)?;
        let o_elem = self.elem_of(other)?;
        let n = s_elem.tuple_length()?;
        let m = o_elem.tuple_length()?;
        let u = self.var(s_elem.clone(), "u")?;
        let v = self.var(o_elem.clone(), "v")?;
        // the product row, left columns then right columns, from the two candidates
        let (left_var, left_n, right_var, right_n) = match side {
            Side::Left => (u.clone(), n, v.clone(), m),
            Side::Right => (v.clone(), m, u.clone(), n),
        };
        let mut cells = Vec::with_capacity(left_n + right_n);
        for i in 0..left_n {
            cells.push(self.select(left_var.clone(), i)?);
        }
        for i in 0..right_n {
            cells.push(self.select(right_var.clone(), i)?);
        }
        let row = self.tm.mk_tuple(&cells)?;
        let matches = if is_true(condition) {
            other.clone()
        } else {
            let body = self.condition(condition, &Row { var: row, base, nonnull: nonnull.to_vec() }, schemas)?;
            let p = self.lambda(&[v], body)?;
            self.tm.mk_term(self.filter_kind(), &[p, other.clone()])?
        };
        let none = self.is_empty(matches)?;
        let anti = self.lambda(&[u], none)?;
        let unmatched = self.tm.mk_term(self.filter_kind(), &[anti, side_table.clone()])?;
        // pad: the side's columns in place, nulls for the other side's
        let a_sorts = self.column_sorts(a)?;
        let b_sorts = self.column_sorts(b)?;
        let offset = match side {
            Side::Left => 0,
            Side::Right => a_sorts.len(),
        };
        let t = self.var(s_elem, "t")?;
        let mut padded = Vec::with_capacity(a_sorts.len() + b_sorts.len());
        for (i, sort) in a_sorts.iter().chain(b_sorts.iter()).enumerate() {
            if i >= offset && i < offset + n {
                padded.push(self.select(t.clone(), i - offset)?);
            } else {
                padded.push(self.null(sort.clone())?);
            }
        }
        let body = self.tm.mk_tuple(&padded)?;
        let f = self.lambda(&[t], body)?;
        Ok(self.tm.mk_term(self.map_kind(), &[f, unmatched])?)
    }

    // ── Aggregation (Cvc5AbstractTranslator.translate(LogicalAggregate)) ────────────────────────

    fn group(&mut self, source: &Relation, keys: &[Expr], calls: &[AggCall], base: usize, schemas: &[Schema]) -> R<Rel> {
        let child = self.rel(source, base, schemas)?.term;
        let width = self.width(&child.sort())?;
        let column = |e: &Expr, err: TranslateError| -> R<u32> {
            match e {
                Expr::Column { index, .. } => {
                    let i = *index as usize;
                    if i < base {
                        return Err(TranslateError::Correlated.into());
                    }
                    if i - base >= width {
                        return Err(TranslateError::ColumnOutOfRange.into());
                    }
                    Ok((i - base) as u32)
                }
                _ => Err(err.into()),
            }
        };
        let indices: Vec<u32> = keys.iter().map(|k| column(k, TranslateError::GroupKeyNonRef)).collect::<R<_>>()?;
        if calls.is_empty() {
            // SELECT DISTINCT, or GROUP BY with no aggregate: duplicate removal of a projection.
            let projection = self.project(&indices, child)?;
            return Ok(Rel { term: self.distinct(projection)? });
        }
        // The argument column of each call, or none for COUNT(*). A COUNT of a column that is never
        // NULL counts every row, so it is COUNT(*), one fold for both.
        let mut args: Vec<Option<u32>> = Vec::with_capacity(calls.len());
        // the other columns of a COUNT of several, which counts the rows where none is NULL
        let mut extra: Vec<Vec<u32>> = Vec::with_capacity(calls.len());
        for call in calls {
            if call.operand.len() > 1 && call.operator != "COUNT" {
                return Err(unsupported(format!("multi-argument aggregate {}", call.operator)));
            }
            let cols: Vec<u32> =
                call.operand.iter().map(|e| column(e, TranslateError::AggArgNonRef)).collect::<R<_>>()?;
            let never = cols.iter().all(|c| source.never_null(*c as usize, base, schemas));
            if cols.is_empty() || (call.operator == "COUNT" && !call.distinct && never) {
                args.push(None);
                extra.push(Vec::new());
            } else {
                args.push(Some(cols[0]));
                extra.push(cols[1..].to_vec());
            }
        }
        if calls.iter().any(|c| c.distinct) {
            if args.iter().zip(calls).any(|(a, c)| c.distinct && a.is_none()) {
                return Err(TranslateError::DistinctAggregateUnsupported.into());
            }
            if calls.len() > 1 {
                return self.mixed_distinct(child, &indices, calls, &args, &extra, source, base, schemas);
            }
            // one DISTINCT call: fold over the projection onto (keys, arguments) with duplicates
            // removed, grouped by the keys, which is the plan Calcite writes for it
            let argument = args[0].expect("checked");
            let mut keep = indices.clone();
            keep.push(argument);
            keep.extend(extra[0].iter().copied());
            let projection = self.project(&keep, child)?;
            let dedup = self.distinct(projection)?;
            let nk = indices.len() as u32;
            let mut call = calls[0].clone();
            call.distinct = false;
            let operands: Vec<u32> = std::iter::once(argument).chain(extra[0].iter().copied()).collect();
            let never = operands.iter().all(|c| source.never_null(*c as usize, base, schemas));
            let (arg, ex) = if call.operator == "COUNT" && never {
                (None, Vec::new())
            } else {
                (Some(nk), (nk + 1..nk + operands.len() as u32).collect())
            };
            return Ok(Rel {
                term: self.aggregate_over(dedup, (0..nk).collect(), std::slice::from_ref(&call), vec![arg], &[ex])?,
            });
        }
        Ok(Rel { term: self.aggregate_over(child, indices, calls, args, &extra)? })
    }

    /// A `GROUP BY` with `DISTINCT` calls: `table.aggr` folds over every copy of a row, so each
    /// `DISTINCT` call folds over its own input, the projection onto the keys and its argument with
    /// duplicates removed; the plain calls fold over the rows; the groups of all of them are the
    /// same key values, joined on the keys (equal as values, NULL included, as grouping compares
    /// them). With no key each part is one row and the join is their product. For
    /// `SELECT k, COUNT(DISTINCT c), SUM(a) FROM t GROUP BY k`, the rows of
    /// `(bag.filter (lambda ((p W)) (= ((_ tuple.select 0) p) ((_ tuple.select 2) p)))
    /// (table.product A B))` mapped to `(tuple k count sum)`, with `A` the aggregate of `SUM(a)`
    /// over the rows of `t` by `k`, and `B` that of `COUNT(c)` over
    /// `(bag.setof (bag.map (lambda ((x T)) (tuple ((_ tuple.select 0) x) ((_ tuple.select 1) x))) t))`.
    #[allow(clippy::too_many_arguments)]
    fn mixed_distinct(
        &mut self,
        child: Term,
        indices: &[u32],
        calls: &[AggCall],
        args: &[Option<u32>],
        extra: &[Vec<u32>],
        source: &Relation,
        base: usize,
        schemas: &[Schema],
    ) -> R<Rel> {
        let nk = indices.len();
        let plain: Vec<usize> = (0..calls.len()).filter(|&j| !calls[j].distinct).collect();
        // the first part: the plain calls over the rows, or the distinct keys when there are none
        let first = if plain.is_empty() {
            let projection = self.project(indices, child.clone())?;
            self.distinct(projection)?
        } else {
            let pc: Vec<AggCall> = plain.iter().map(|&j| calls[j].clone()).collect();
            let pa: Vec<Option<u32>> = plain.iter().map(|&j| args[j]).collect();
            let pe: Vec<Vec<u32>> = plain.iter().map(|&j| extra[j].clone()).collect();
            self.aggregate_over(child.clone(), indices.to_vec(), &pc, pa, &pe)?
        };
        // Without GROUP BY the query has its one row even over no rows, and the distinct keys of
        // no columns are no row then: the parts below, folds without keys, are one row each.
        let mut parts = if plain.is_empty() && nk == 0 { Vec::new() } else { vec![first] };
        // where each call's value is: (part, column)
        let mut place: Vec<(usize, usize)> = vec![(0, 0); calls.len()];
        for (n, &j) in plain.iter().enumerate() {
            place[j] = (0, nk + n);
        }
        for j in 0..calls.len() {
            if !calls[j].distinct {
                continue;
            }
            let argument = args[j].expect("checked");
            let mut keep = indices.to_vec();
            keep.push(argument);
            keep.extend(extra[j].iter().copied());
            let projection = self.project(&keep, child.clone())?;
            let dedup = self.distinct(projection)?;
            let mut call = calls[j].clone();
            call.distinct = false;
            // over the deduplicated rows a COUNT of columns that are never NULL counts them all
            let operands: Vec<u32> = std::iter::once(argument).chain(extra[j].iter().copied()).collect();
            let never = operands.iter().all(|c| source.never_null(*c as usize, base, schemas));
            let (arg, ex) = if call.operator == "COUNT" && never {
                (None, Vec::new())
            } else {
                (Some(nk as u32), (nk as u32 + 1..(nk + operands.len()) as u32).collect())
            };
            let part =
                self.aggregate_over(dedup, (0..nk as u32).collect(), std::slice::from_ref(&call), vec![arg], &[ex])?;
            place[j] = (parts.len(), nk);
            parts.push(part);
        }
        // the product of the parts, right-nested, and where each part's columns start in its rows
        let mut widths = Vec::with_capacity(parts.len());
        for p in &parts {
            widths.push(self.width(&p.sort())?);
        }
        let mut product = parts.last().expect("one part").clone();
        for p in parts.iter().rev().skip(1) {
            product = self.tm.mk_term(self.product_kind(), &[p.clone(), product])?;
        }
        let mut offsets = Vec::with_capacity(parts.len());
        let mut at = 0;
        for w in &widths {
            offsets.push(at);
            at += w;
        }
        let elem = self.elem_of(&product)?;
        let t = self.var(elem, "t")?;
        let mut equal = Vec::new();
        for offset in offsets.iter().skip(1) {
            for k in 0..nk {
                let a = self.select(t.clone(), k)?;
                let b = self.select(t.clone(), offset + k)?;
                equal.push(self.tm.mk_term(Kind::Equal, &[a, b])?);
            }
        }
        let joined = if equal.is_empty() {
            product
        } else {
            let body = self.and(equal)?;
            let p = self.lambda(std::slice::from_ref(&t), body)?;
            self.tm.mk_term(self.filter_kind(), &[p, product])?
        };
        let mut cells = Vec::with_capacity(nk + calls.len());
        for k in 0..nk {
            cells.push(self.select(t.clone(), k)?);
        }
        for &(p, c) in &place {
            cells.push(self.select(t.clone(), offsets[p] + c)?);
        }
        let body = self.tm.mk_tuple(&cells)?;
        let f = self.lambda(&[t], body)?;
        Ok(Rel { term: self.tm.mk_term(self.map_kind(), &[f, joined])? })
    }

    /// `GROUP BY` over `child` by the columns `indices`, the calls folding over every row, each
    /// reading column `args[j]` (none for `COUNT(*)`), and `extra[j]` the further columns of a
    /// `COUNT` of several. For `SELECT k, COUNT(*) FROM t GROUP BY k`, k column 0,
    /// `((_ table.aggr 0) (lambda ((x T) (y U)) (tuple ((_ tuple.select 0) x) (nullable.some (+
    /// (nullable.val ((_ tuple.select 1) y)) 1)))) (tuple (as nullable.null (Nullable Int))
    /// (nullable.some 0)) t)`: one row per group, and none for an empty `t`, as SQL's `GROUP BY`.
    fn aggregate_over(
        &mut self,
        child: Term,
        indices: Vec<u32>,
        calls: &[AggCall],
        args: Vec<Option<u32>>,
        extra: &[Vec<u32>],
    ) -> R<Term> {
        let x_sort = self.elem_of(&child)?;
        let x_sorts = x_sort.tuple_element_sorts()?;
        // The accumulator: one slot per key, then the slots of each call (AVG keeps a sum and a
        // count, and is finished off by a map below).
        let mut slot_sorts: Vec<Sort> = indices.iter().map(|i| x_sorts[*i as usize].clone()).collect();
        let mut slots: Vec<Vec<Sort>> = Vec::with_capacity(calls.len());
        // A SUM of integers the IR types as REAL (see the frontend's `numeric` guard) adds them as
        // integers, read as a real once at the end: the same value, which stays visibly an integer.
        let int = self.col_sort(Type::Integer)?;
        let mut int_sums = vec![false; calls.len()];
        for (j, call) in calls.iter().enumerate() {
            if call.operator == "SUM" && call.ty == Type::Real {
                if let Some(i) = args[j] {
                    int_sums[j] = x_sorts[i as usize] == int;
                }
            }
        }
        for (j, call) in calls.iter().enumerate() {
            let out = if int_sums[j] { int.clone() } else { self.col_sort(call.ty)? };
            let s = match call.operator.as_str() {
                "AVG" => {
                    let int = self.col_sort(Type::Integer)?;
                    vec![out, int]
                }
                _ => vec![out],
            };
            slot_sorts.extend(s.iter().cloned());
            slots.push(s);
        }
        // GROUP BY over an empty table has no groups, so SQL answers with no rows, as does
        // table.aggr, whose parts are not empty (cvc5/cvc5#13151).
        let y_sort = self.tm.mk_tuple_sort(&slot_sorts)?;
        let x = self.var(x_sort.clone(), "x")?;
        let y = self.var(y_sort.clone(), "y")?;
        let mut elements = Vec::with_capacity(slot_sorts.len());
        let mut initial = Vec::with_capacity(slot_sorts.len());
        for (k, i) in indices.iter().enumerate() {
            // Never read: the first row of each group overwrites it. It only has to typecheck.
            elements.push(self.select(x.clone(), *i as usize)?);
            initial.push(self.null(slot_sorts[k].clone())?);
        }
        let mut at = indices.len();
        for (j, call) in calls.iter().enumerate() {
            let arg = match args[j] {
                None => None,
                // COUNT reads only whether the argument is null; the others fold it into the slot.
                Some(i) if call.operator == "COUNT" => Some(self.select(x.clone(), i as usize)?),
                Some(i) => {
                    let a = self.select(x.clone(), i as usize)?;
                    Some(self.as_sort(a, &slots[j][0])?)
                }
            };
            let accs: Vec<Term> = (0..slots[j].len()).map(|s| self.select(y.clone(), at + s)).collect::<R<_>>()?;
            if let (Some(first), Some(more)) = (arg.clone(), extra.get(j).filter(|e| !e.is_empty())) {
                // COUNT of several columns: the rows where none of them is NULL
                let mut nulls = vec![self.is_null(first)?];
                for c in more {
                    let a = self.select(x.clone(), *c as usize)?;
                    nulls.push(self.is_null(a)?);
                }
                let any = self.or(nulls)?;
                let acc = accs[0].clone();
                let v = self.val(acc.clone())?;
                let one = self.tm.mk_integer(1);
                let next = self.tm.mk_term(Kind::Add, &[v, one])?;
                let next = self.some(next)?;
                elements.push(self.ite(any, acc, next)?);
                let zero = self.tm.mk_integer(0);
                initial.push(self.some(zero)?);
                at += slots[j].len();
                continue;
            }
            // Integers summed as reals, as an `AVG` over an integer column sums them: every one
            // of them is a number, so the reals' sum is theirs ([`Self::fold_step`]).
            let integers = args[j].is_some_and(|i| x_sorts[i as usize] == int);
            let (e, i) = self.aggregate_step(call, arg, &accs, &slots[j], integers)?;
            elements.extend(e);
            initial.extend(i);
            at += slots[j].len();
        }
        let body = self.tm.mk_tuple(&elements)?;
        let init = self.tm.mk_tuple(&initial)?;
        let f = self.lambda(&[x, y], body)?;
        let mut aggregated = if indices.is_empty() {
            // No GROUP BY: SQL asks for exactly one row even over no rows -- SELECT COUNT(*)
            // FROM empty is 0 -- the fold of all the rows, (bag (bag.fold f i t) 1). table.aggr
            // by no columns has no row for an empty table, as no part.
            let fold = self.tm.mk_term(self.fold_kind(), &[f, init, child.clone()])?;
            self.singleton(fold)?
        } else {
            let op = self.tm.mk_op(self.aggregate_kind(), &indices)?;
            self.tm.mk_term_from_op(op, &[f, init, child.clone()])?
        };
        if slots.iter().any(|s| s.len() > 1) || int_sums.iter().any(|b| *b) {
            aggregated = self.finish_aggregates(aggregated, indices.len(), calls, &slots, &int_sums)?;
        }
        Ok(aggregated)
    }

    /// One call's step of the fold and its seed: how the slots change on a row whose argument is
    /// `arg` (`None` for `COUNT(*)`), with `accs` the running values. SQL aggregates skip null
    /// inputs, and SUM/MIN/MAX over no non-null value are null, so those seed with null and treat a
    /// null accumulator as "nothing seen yet"; COUNT starts at zero and never returns null.
    fn aggregate_step(
        &mut self,
        call: &AggCall,
        arg: Option<Term>,
        accs: &[Term],
        sorts: &[Sort],
        integers: bool,
    ) -> R<(Vec<Term>, Vec<Term>)> {
        let one = self.tm.mk_integer(1);
        let zero = self.tm.mk_integer(0);
        let acc = accs[0].clone();
        match call.operator.as_str() {
            "COUNT" => {
                let v = self.val(acc.clone())?;
                let more = self.tm.mk_term(Kind::Add, &[v.clone(), one])?;
                let more = self.some(more)?;
                let step = match &arg {
                    None => more,
                    Some(a) => {
                        let null = self.is_null(a.clone())?;
                        self.ite(null, acc, more)?
                    }
                };
                let seed = self.some(zero)?;
                Ok((vec![step], vec![seed]))
            }
            "SUM" | "MIN" | "MAX" => {
                let a = arg.ok_or_else(|| unsupported(format!("{} without an argument", call.operator)))?;
                let step = self.fold_step(&call.operator, a, acc, integers)?;
                let seed = self.null(sorts[0].clone())?;
                Ok((vec![step], vec![seed]))
            }
            "SINGLE_VALUE" => {
                // Calcite's: the value of the group's only row, an error on two or more. A run
                // that answers reads one row, which a fold keeping the last value read returns;
                // NULL over no rows, as a scalar subquery over none is.
                let a = arg.ok_or_else(|| unsupported("SINGLE_VALUE without an argument"))?;
                let seed = self.null(sorts[0].clone())?;
                Ok((vec![a], vec![seed]))
            }
            "AVG" => {
                let a = arg.ok_or_else(|| unsupported("AVG without an argument"))?;
                let sum = self.fold_step("SUM", a.clone(), acc, integers)?;
                let count_acc = accs[1].clone();
                let v = self.val(count_acc.clone())?;
                let more = self.tm.mk_term(Kind::Add, &[v, one])?;
                let more = self.some(more)?;
                let null = self.is_null(a)?;
                let count = self.ite(null, count_acc, more)?;
                let sum_seed = self.null(sorts[0].clone())?;
                let count_seed = self.some(zero)?;
                Ok((vec![sum, count], vec![sum_seed, count_seed]))
            }
            other => Err(TranslateError::Aggregate(other.to_string()).into()),
        }
    }

    /// `acc` after a row with argument `arg`: a null row leaves it alone, the first non-null row
    /// seeds it, and a later one combines.
    fn fold_step(&mut self, op: &str, arg: Term, acc: Term, integers: bool) -> R<Term> {
        let va = self.val(arg.clone())?;
        let vb = self.val(acc.clone())?;
        let combined = match op {
            // A sum is arithmetic like the binary operators: over a sort cvc5 has no addition for
            // -- an interval, an amount of money, the result of a function the encoding leaves
            // uninterpreted -- it is refused as they are, and not handed to cvc5 as a term it
            // rejects (#418). `AVG` sums through here too.
            "SUM" => {
                if !self.numeric(&arg)? {
                    return Err(unsupported(format!(
                        "SUM over values of sort {}",
                        arg.sort().nullable_element_sort()?
                    )));
                }
                // Over the reals the sum is the reals' own, which `numeric`'s is at every number
                // and not at `NaN` or the infinities: the question a proof answers has
                // `numeric:+` in its place, as the binary operator is ([`solve`]). Integers read
                // as reals (`integers`) are numbers all, and their sum is the reals' in both.
                let sort = va.sort();
                let numeric = sort.is_real() && !integers;
                let s = if numeric && self.numeric_sums {
                    self.abstracted_sums = true;
                    let f = self.fun("numeric:+", &[sort.clone(), sort.clone()], sort)?;
                    let mut v = vec![va, vb];
                    v.sort();
                    self.apply(f, &v)?
                } else {
                    self.real_sums |= numeric;
                    self.tm.mk_term(Kind::Add, &[va, vb])?
                };
                self.some(s)?
            }
            "MIN" => {
                let less = self.less(va, vb)?;
                self.ite(less, arg.clone(), acc.clone())?
            }
            _ => {
                let less = self.less(vb, va)?;
                self.ite(less, arg.clone(), acc.clone())?
            }
        };
        let acc_null = self.is_null(acc.clone())?;
        let seeded = self.ite(acc_null, arg.clone(), combined)?;
        let arg_null = self.is_null(arg)?;
        self.ite(arg_null, acc, seeded)
    }

    /// `a < b` on two values of one sort, in the sort's own order: integers and reals in theirs,
    /// booleans with FALSE before TRUE, and strings in the database's default collation's order,
    /// which no input states (see `src/collation.rs`), so an uninterpreted strict predicate
    /// `str_lt:default`. The callers -- the `MIN`/`MAX` fold and the row slice -- are operations
    /// the frontend lowers with no collation at all; code point order (`str.<`) belongs only where
    /// the frontend emitted a native comparison, which it does under the `C` and `POSIX`
    /// collations alone ([`Self::compare`]).
    fn less(&mut self, a: Term, b: Term) -> R<Term> {
        let s = a.sort();
        if s.is_integer() || s.is_real() {
            return Ok(self.tm.mk_term(Kind::Lt, &[a, b])?);
        }
        if s.is_string() {
            // SOUNDNESS: under `en_US.utf8` `'a' < 'B'`, under `C` `'B' < 'a'`, and which one the
            // database runs is unknown, so `str.<` would prove `MIN` over `('a'), ('B')` to be
            // `'B'`. The real order is one interpretation of the predicate, so what holds under
            // every interpretation holds under it: a proof can be lost here, never gained.
            let bool = self.tm.boolean_sort();
            let f = self.fun("str_lt:default", &[s.clone(), s], bool)?;
            return self.apply(f, &[a, b]);
        }
        if s.is_boolean() {
            // FALSE < TRUE, as Postgres orders booleans.
            let na = self.not(a)?;
            return self.and(vec![na, b]);
        }
        Err(unsupported(format!("an order on values of sort {s}")))
    }

    /// The row of a `GROUP BY` from its accumulator, where a call kept more than one slot: `AVG`
    /// becomes `avg(sum, count)`, null when the count is zero.
    fn finish_aggregates(
        &mut self,
        aggregated: Term,
        nkeys: usize,
        calls: &[AggCall],
        slots: &[Vec<Sort>],
        int_sums: &[bool],
    ) -> R<Term> {
        let y_sort = self.elem_of(&aggregated)?;
        let y = self.var(y_sort, "y")?;
        let mut cells = Vec::with_capacity(nkeys + calls.len());
        for k in 0..nkeys {
            cells.push(self.select(y.clone(), k)?);
        }
        let mut at = nkeys;
        for (j, call_slots) in slots.iter().take(calls.len()).enumerate() {
            let first = self.select(y.clone(), at)?;
            if int_sums[j] {
                cells.push(self.lift(Kind::ToReal, &[first])?);
            } else if call_slots.len() == 1 {
                cells.push(first);
            } else {
                let count = self.select(y.clone(), at + 1)?;
                let sum_base = call_slots[0].nullable_element_sort()?;
                let int = self.tm.integer_sort();
                let out_base = sum_base.clone();
                let avg = self.fun(&format!("avg:{sum_base}"), &[sum_base.clone(), int], out_base)?;
                let n = self.val(count)?;
                let zero = self.tm.mk_integer(0);
                let none = self.tm.mk_term(Kind::Equal, &[n.clone(), zero])?;
                let s = self.val(first.clone())?;
                let v = self.apply(avg, &[s, n])?;
                let some = self.some(v)?;
                let null = self.null(first.sort())?;
                cells.push(self.ite(none, null, some)?);
            }
            at += call_slots.len();
        }
        let body = self.tm.mk_tuple(&cells)?;
        let f = self.lambda(&[y], body)?;
        Ok(self.tm.mk_term(self.map_kind(), &[f, aggregated])?)
    }

    // ── Expressions (Cvc5AbstractTranslator.translateRowExpr) ───────────────────────────────────

    /// `e` over `row`, as a term of the nullable sort of `e`'s type.
    fn expr(&mut self, e: &Expr, row: &Row, schemas: &[Schema]) -> R<Term> {
        let t = match e {
            Expr::Column { index, .. } => {
                let i = *index as usize;
                if i < row.base {
                    // a column of an enclosing query: a correlated subquery
                    for r in self.outer.iter().rev() {
                        let w = r.var.sort().tuple_length()?;
                        if i >= r.base && i - r.base < w {
                            let (var, at) = (r.var.clone(), i - r.base);
                            return self.select(var, at);
                        }
                    }
                    return Err(TranslateError::Correlated.into());
                }
                let width = row.var.sort().tuple_length()?;
                if i - row.base >= width {
                    return Err(TranslateError::ColumnOutOfRange.into());
                }
                return self.select(row.var.clone(), i - row.base);
            }
            Expr::Literal { value, ty } => self.literal(value, *ty)?,
            Expr::Cast { ty, operand } => {
                let v = self.expr(operand, row, schemas)?;
                if operand.ty() == *ty && matches!(ty, Type::Integer | Type::Boolean | Type::Varchar) {
                    // A cast to the type the value already has changes no value: an integer read as
                    // an integer (an overflow raises, and a run that answers has none), a boolean as
                    // a boolean, text as unbounded text. Calcite writes these around nullable
                    // columns. A length-limited VARCHAR is `q_cast_varchar_N`, never this node.
                    return self.as_type(v, e.ty());
                }
                let name = format!("cast:{}->{}", kind_name(operand.ty()), kind_name(*ty));
                let out = self.base_sort(*ty);
                let base = v.sort().nullable_element_sort()?;
                if base.is_integer() && out.is_real() {
                    // an integer read as a `numeric`: the same value
                    let r = self.lift(Kind::ToReal, &[v])?;
                    return self.as_type(r, e.ty());
                }
                let f = self.fun(&name, std::slice::from_ref(&base), out.clone())?;
                if base.is_real() && out.is_integer() {
                    // `numeric` to an integer rounds, which only a value with a fraction shows: an
                    // integral value is itself, the rest is the uninterpreted cast
                    self.strict(&[v], |enc, vals| {
                        let x = vals[0].clone();
                        let integral = enc.tm.mk_term(Kind::IsInteger, std::slice::from_ref(&x))?;
                        let exact = enc.tm.mk_term(Kind::ToInteger, std::slice::from_ref(&x))?;
                        let other = enc.apply(f, &vals)?;
                        enc.ite(integral, exact, other)
                    })?
                } else {
                    self.strict(&[v], |enc, vals| enc.apply(f, &vals))?
                }
            }
            Expr::Call { operator, ty, operand } => self.call(operator, *ty, operand, row, schemas)?,
            Expr::Subquery { operator, ty: _, operand, query } => self.subquery(operator, operand, query, row, schemas)?,
        };
        self.as_type(t, e.ty())
    }

    fn literal(&mut self, value: &str, ty: Type) -> R<Term> {
        let sort = self.col_sort(ty)?;
        if value == "NULL" {
            return self.null(sort);
        }
        let refuse = || Failure::from(TranslateError::Literal(ty.name().to_string()));
        let v = match ty {
            Type::Integer | Type::Date | Type::Time | Type::Timestamp => {
                self.tm.mk_integer_from_str(value).map_err(|_| refuse())?
            }
            Type::Real => self.tm.mk_real_from_str(value).map_err(|_| refuse())?,
            Type::Boolean => match value.to_ascii_lowercase().as_str() {
                "true" => self.tm.mk_true(),
                "false" => self.tm.mk_false(),
                _ => return Err(refuse()),
            },
            Type::Varchar => self.string(value)?,
            // An opaque literal is a constant of the opaque sort: two spellings may or may not be
            // one value (`'{"a":1}'` and `'{"a": 1}'` as jsonb are), so nothing relates them.
            Type::Varbinary | Type::Interval => {
                let base = self.base_sort(ty);
                let name = format!("lit:{}:{value}", ty.name());
                self.fun(&name, &[], base)?
            }
        };
        self.some(v)
    }

    /// `t` as a term of the nullable sort of `ty`: itself when it already is one, a lifted
    /// `to_real` for an integer read as a real, and a refusal for any other mismatch, which would
    /// be a plan this encoding mistyped. A VARBINARY annotation on a value the encoding computed
    /// from typed operands -- a `COALESCE` over a REAL and an INTEGER, say, which the frontend
    /// types as opaque -- keeps the computed sort: the value is what its operands made it.
    fn as_type(&mut self, t: Term, ty: Type) -> R<Term> {
        let want = self.col_sort(ty)?;
        if ty == Type::Varbinary && !t.sort().nullable_element_sort()?.is_uninterpreted_sort() {
            return Ok(t);
        }
        self.as_sort(t, &want)
    }

    fn as_sort(&mut self, t: Term, want: &Sort) -> R<Term> {
        let have = t.sort();
        if have == *want {
            return Ok(t);
        }
        // `nullable.null` of another sort: a NULL literal the frontend typed by default (INTEGER)
        // where another type is wanted. A null is a null of whatever sort.
        if t.kind() == Kind::ApplyConstructor && t.num_children() == 1 && want.is_nullable() {
            return self.null(want.clone());
        }
        if have.nullable_element_sort()?.is_integer() && want.nullable_element_sort()?.is_real() {
            return self.lift(Kind::ToReal, &[t]);
        }
        Err(unsupported(format!("a value of sort {have} where {want} is expected")))
    }

    /// The sort a `CASE` or `COALESCE` typed `ty` takes: the nullable sort of `ty`, unless `ty` is
    /// the opaque VARBINARY -- the frontend's type for a result it could not type, a `COALESCE`
    /// over a REAL and an INTEGER say -- when it is the branches' own sort, reals if any branch is
    /// real and the rest are integers. A null literal among them has no say (see [`Self::as_sort`]).
    fn result_sort(&mut self, ty: Type, branches: &[Term]) -> R<Sort> {
        if ty != Type::Varbinary {
            return self.col_sort(ty);
        }
        let mut found: Option<Sort> = None;
        let real = self.col_sort(Type::Real)?;
        let int = self.col_sort(Type::Integer)?;
        for b in branches {
            if b.kind() == Kind::ApplyConstructor && b.num_children() == 1 {
                continue;
            }
            let s = b.sort();
            found = Some(match found {
                None => s,
                Some(f) if f == s => f,
                Some(f) if (f == int && s == real) || (f == real && s == int) => real.clone(),
                Some(_) => return self.col_sort(ty),
            });
        }
        match found {
            Some(s) if !s.nullable_element_sort()?.is_uninterpreted_sort() => Ok(s),
            _ => self.col_sort(ty),
        }
    }

    /// Two operands of a comparison over one sort: numerics widened to reals together, and a
    /// typed value beside an opaque one injected into the opaque sort by an uninterpreted function
    /// (the frontend compares the two through a cast it names, and this is that cast's other
    /// half). Anything else is a mismatch this encoding has no reading for.
    fn unify(&mut self, op: &str, a: Term, b: Term) -> R<(Term, Term)> {
        let (a, b) = self.numeric_pair(a, b)?;
        if a.sort() == b.sort() {
            return Ok((a, b));
        }
        let (sa, sb) = (a.sort().nullable_element_sort()?, b.sort().nullable_element_sort()?);
        if sa.is_uninterpreted_sort() && !sb.is_uninterpreted_sort() {
            let b = self.read_in_sort(b, &sa)?;
            return Ok((a, b));
        }
        if sb.is_uninterpreted_sort() && !sa.is_uninterpreted_sort() {
            let a = self.read_in_sort(a, &sb)?;
            return Ok((a, b));
        }
        Err(unsupported(format!("`{op}` between values of sorts {sa} and {sb}")))
    }

    /// `t` read in the uninterpreted sort `into`, through a strict uninterpreted injection.
    fn read_in_sort(&mut self, t: Term, into: &Sort) -> R<Term> {
        let from = t.sort().nullable_element_sort()?;
        let f = self.fun(&format!("as:{from}->{into}"), &[from], into.clone())?;
        self.strict(&[t], |enc, v| enc.apply(f, &v))
    }

    /// Two operands of an arithmetic operator over one numeric sort, or a refusal.
    fn numeric_operands(&mut self, op: &str, a: Term, b: Term) -> R<(Term, Term)> {
        let (a, b) = self.numeric_pair(a, b)?;
        if a.sort() != b.sort() || !self.numeric(&a)? {
            return Err(unsupported(format!(
                "`{op}` between values of sorts {} and {}",
                a.sort().nullable_element_sort()?,
                b.sort().nullable_element_sort()?
            )));
        }
        Ok((a, b))
    }

    /// `a op b` over two numeric operands of one sort ([`Self::numeric_operands`]), for `+`, `-`,
    /// `*` and `/` (or the frontend's `add`, `sub`, `mul`).
    ///
    /// Over the integers it is cvc5's own operator. Over the reals, which stand for Postgres's
    /// `numeric`, it is an uninterpreted function: `numeric` has `NaN`, `Infinity` and `-Infinity`,
    /// which the reals have not, and the reals' arithmetic proves what fails at them. `x * 0 = 0`
    /// (`NaN * 0` is `NaN`), `x - x = 0`, and `x + 1 > x` (`Infinity + 1` is `Infinity`) all hold
    /// of every real. One function per operator over the real sort stands for the `numeric`
    /// operator, whose operands Postgres converts to `numeric` first. The one thing kept is that a
    /// sum and a product commute, which holds at those values too: their two operands are applied
    /// in one order, cvc5's own order of terms. The order of the reals stays cvc5's, since `=` and
    /// `<` on a `numeric` are a total order with `NaN` above every other value.
    fn arithmetic(&mut self, op: &str, a: Term, b: Term) -> R<Term> {
        let sort = a.sort().nullable_element_sort()?;
        if sort.is_integer() {
            return self.lift(arith_kind(op), &[a, b]);
        }
        let (name, commutes) = match op {
            "+" | "add" => ("numeric:+", true),
            "-" | "sub" => ("numeric:-", false),
            "/" => ("numeric:/", false),
            _ => ("numeric:*", true),
        };
        let f = self.fun(name, &[sort.clone(), sort.clone()], sort)?;
        self.strict(&[a, b], |enc, mut v| {
            if commutes {
                v.sort();
            }
            enc.apply(f, &v)
        })
    }

    /// Two numeric operands over one sort: an integer beside a real is read as a real.
    fn numeric_pair(&mut self, a: Term, b: Term) -> R<(Term, Term)> {
        let (sa, sb) = (a.sort().nullable_element_sort()?, b.sort().nullable_element_sort()?);
        if sa.is_integer() && sb.is_real() {
            let a = self.lift(Kind::ToReal, &[a])?;
            return Ok((a, b));
        }
        if sa.is_real() && sb.is_integer() {
            let b = self.lift(Kind::ToReal, &[b])?;
            return Ok((a, b));
        }
        Ok((a, b))
    }

    fn call(&mut self, op: &str, ty: Type, operand: &[Expr], row: &Row, schemas: &[Schema]) -> R<Term> {
        let args: Vec<Term> = operand.iter().map(|e| self.expr(e, row, schemas)).collect::<R<_>>()?;
        let arity = args.len();
        match (op, arity) {
            ("AND", _) => self.short_circuit(&args, Kind::And, false),
            ("OR", _) => self.short_circuit(&args, Kind::Or, true),
            ("NOT", 1) => self.lift(Kind::Not, &args),
            ("=", 2) | ("<>", 2) => {
                let (a, b) = self.unify(op, args[0].clone(), args[1].clone())?;
                let kind = if op == "=" { Kind::Equal } else { Kind::Distinct };
                self.lift(kind, &[a, b])
            }
            ("<", 2) | ("<=", 2) | (">", 2) | (">=", 2) => {
                let (a, b) = self.unify(op, args[0].clone(), args[1].clone())?;
                self.compare(op, a, b)
            }
            // Integer and numeric arithmetic, as the frontend spells it: the operators themselves,
            // or its `q_arith_<op>_<left>_<right>` functions over INTEGER and REAL. Over integers
            // `+`, `-` and `*` are exact in Postgres and here, and `/` and `%` truncate toward
            // zero. Over a `numeric` none of them is cvc5's ([`Self::arithmetic`]): the type has
            // `NaN` and the infinities, and its division rounds to a scale cvc5's rationals do not
            // have.
            ("+", 2) | ("-", 2) | ("*", 2) => {
                let (a, b) = self.numeric_operands(op, args[0].clone(), args[1].clone())?;
                self.arithmetic(op, a, b)
            }
            (_, 2) if numeric_arith(op).is_some_and(|(o, _)| matches!(o, "add" | "sub" | "mul")) => {
                let (a, b) = self.numeric_operands(op, args[0].clone(), args[1].clone())?;
                self.arithmetic(numeric_arith(op).expect("checked").0, a, b)
            }
            ("/", 2) | ("q_arith_div_integer_integer", 2) => {
                let (a, b) = self.numeric_operands(op, args[0].clone(), args[1].clone())?;
                if a.sort().nullable_element_sort()?.is_integer() {
                    // Postgres truncates integer division toward zero; SMT-LIB's `div` floors.
                    self.strict(&[a, b], |enc, v| enc.truncating_division(v[0].clone(), v[1].clone()))
                } else if op == "/" {
                    self.arithmetic(op, a, b)
                } else {
                    self.strict_fun(op, ty, operand, &args)
                }
            }
            ("%", 2) | ("q_arith_mod_integer_integer", 2) => {
                let (a, b) = self.numeric_operands(op, args[0].clone(), args[1].clone())?;
                if !a.sort().nullable_element_sort()?.is_integer() {
                    return self.strict_fun(op, ty, operand, &args);
                }
                self.strict(&[a, b], |enc, v| {
                    let q = enc.truncating_division(v[0].clone(), v[1].clone())?;
                    let qb = enc.tm.mk_term(Kind::Mult, &[q, v[1].clone()])?;
                    Ok(enc.tm.mk_term(Kind::Sub, &[v[0].clone(), qb])?)
                })
            }
            // Negation is arithmetic like the binary operators: over an opaque sort -- a value the
            // frontend could not type, carried as VARBINARY -- it is refused as they are, not handed
            // to cvc5 as a term it rejects.
            ("-", 1) => {
                if !self.numeric(&args[0])? {
                    return Err(unsupported(format!(
                        "unary `-` over a value of sort {}",
                        args[0].sort().nullable_element_sort()?
                    )));
                }
                if args[0].sort().nullable_element_sort()?.is_integer() {
                    return self.lift(Kind::Neg, &args);
                }
                // Over a `numeric`, as the binary operators are: `-x` puts `NaN` below every value
                // in the reals' order, and Postgres keeps it above.
                let real = args[0].sort().nullable_element_sort()?;
                let f = self.fun("numeric:neg", std::slice::from_ref(&real), real.clone())?;
                self.strict(&args, |enc, v| enc.apply(f, &v))
            }
            ("+", 1) => Ok(args[0].clone()),
            ("IS NULL", 1) => {
                let n = self.is_null(args[0].clone())?;
                self.some(n)
            }
            ("IS NOT NULL", 1) => {
                let s = self.is_some(args[0].clone())?;
                self.some(s)
            }
            ("IS TRUE", 1) => {
                let t = self.truth(args[0].clone())?;
                self.some(t)
            }
            ("IS NOT TRUE", 1) => {
                let t = self.truth(args[0].clone())?;
                let n = self.not(t)?;
                self.some(n)
            }
            ("IS DISTINCT FROM", 2) | ("IS NOT DISTINCT FROM", 2) => {
                let (a, b) = self.unify(op, args[0].clone(), args[1].clone())?;
                let (na, nb) = (self.is_null(a.clone())?, self.is_null(b.clone())?);
                let both_null = self.and(vec![na.clone(), nb.clone()])?;
                let one_null = self.or(vec![na, nb])?;
                let (va, vb) = (self.val(a)?, self.val(b)?);
                let differ = self.tm.mk_term(Kind::Distinct, &[va, vb])?;
                let f = self.tm.mk_false();
                let t = self.tm.mk_true();
                let inner = self.ite(one_null, t, differ)?;
                let distinct = self.ite(both_null, f, inner)?;
                let v = if op == "IS DISTINCT FROM" { distinct } else { self.not(distinct)? };
                self.some(v)
            }
            ("CASE", _) => {
                // Calcite's flattened `[cond, then, ..., else]`, always odd. A null condition takes
                // the else branch.
                if arity == 0 || arity.is_multiple_of(2) {
                    return Err(TranslateError::MalformedShape("CASE operand must be [cond, then, ..., else]".into()).into());
                }
                let branches: Vec<Term> = args.iter().skip(1).step_by(2).cloned().chain([args[arity - 1].clone()]).collect();
                let want = self.result_sort(ty, &branches)?;
                let mut result = self.as_sort(args[arity - 1].clone(), &want)?;
                let mut i = arity - 1;
                while i >= 2 {
                    i -= 2;
                    let c = self.truth(args[i].clone())?;
                    let then = self.as_sort(args[i + 1].clone(), &want)?;
                    result = self.ite(c, then, result)?;
                }
                Ok(result)
            }
            ("COALESCE", _) if arity >= 1 => {
                let want = self.result_sort(ty, &args)?;
                let mut result = self.as_sort(args[arity - 1].clone(), &want)?;
                for a in args[..arity - 1].iter().rev() {
                    let a = self.as_sort(a.clone(), &want)?;
                    let s = self.is_some(a.clone())?;
                    result = self.ite(s, a, result)?;
                }
                Ok(result)
            }
            ("NULLIF", 2) => {
                let (a, b) = self.unify(op, args[0].clone(), args[1].clone())?;
                let eq = self.lift(Kind::Equal, &[a.clone(), b])?;
                let equal = self.truth(eq)?;
                let null = self.null(a.sort())?;
                self.ite(equal, null, a)
            }
            // Interpreted only where the frontend typed the call as cvc5 would: a call it types
            // VARBINARY is a function it does not know, and so stays uninterpreted here, named
            // alike on both sides. `UPPER` and `LOWER` are never interpreted: cvc5's `str.to_upper`
            // and `str.to_lower` map ASCII only, where Postgres maps by the collation's locale,
            // which no input states (see `src/collation.rs`); they take the strict uninterpreted
            // path below.
            ("||", 2) if ty == Type::Varchar && self.all_strings(&args)? => self.lift(Kind::StringConcat, &args),
            ("SUBSTRING", 2 | 3) if ty == Type::Varchar && self.all_strings(&args[..1])? && self.all_integers(&args[1..])? => {
                // Postgres counts from 1 and clips: characters a .. a + n - 1 that exist, none for a
                // negative end. cvc5's str.substr counts from 0 and clips the length to the end, so
                // the start is max(a, 1) - 1 and the length (a + n) - max(a, 1); without FOR, the
                // rest of the string.
                self.strict(&args, |enc, v| {
                    let one = enc.tm.mk_integer(1);
                    let below = enc.tm.mk_term(Kind::Lt, &[v[1].clone(), one.clone()])?;
                    let first = enc.tm.mk_term(Kind::Ite, &[below, one.clone(), v[1].clone()])?;
                    let start = enc.tm.mk_term(Kind::Sub, &[first.clone(), one])?;
                    let length = if v.len() == 3 {
                        let end = enc.tm.mk_term(Kind::Add, &[v[1].clone(), v[2].clone()])?;
                        enc.tm.mk_term(Kind::Sub, &[end, first])?
                    } else {
                        enc.tm.mk_term(Kind::StringLength, &[v[0].clone()])?
                    };
                    Ok(enc.tm.mk_term(Kind::StringSubstr, &[v[0].clone(), start, length])?)
                })
            }
            ("ABS", 1) if matches!(ty, Type::Integer | Type::Real) && self.numeric(&args[0])? => self.lift(Kind::Abs, &args),
            // A date literal: the frontend spells `'2019-07-27'` read as a DATE as the conversion of
            // its text, and a DATE is a count of days, so the literal is the day it names, counted
            // from 1970-01-01. Only the ISO form, which every DateStyle reads alike; any other text,
            // and any text that is not a literal, stays the uninterpreted conversion. An ISO literal
            // that names no day (`'0000-01-01'`, `'2019-02-29'`) is one Postgres refuses, and so the
            // query does not run: the pair is refused.
            ("q_conv_varchar_date", 1) if ty == Type::Date => match &operand[0] {
                Expr::Literal { value, ty: Type::Varchar } if iso_day(value).is_some() => match iso_day(value).flatten() {
                    Some(day) => {
                        let day = self.tm.mk_integer(day);
                        self.some(day)
                    }
                    None => Err(unsupported(format!("a date literal Postgres refuses: '{value}'"))),
                },
                _ => self.strict_fun(op, ty, operand, &args),
            },
            ("LIKE", 2) => match (&operand[1], self.all_strings(&args)?) {
                (Expr::Literal { value, ty: Type::Varchar }, true) => {
                    let re = self.like_regex(value)?;
                    self.strict(&args[..1], |enc, v| Ok(enc.tm.mk_term(Kind::StringInRegexp, &[v[0].clone(), re])?))
                }
                _ => self.strict_fun(op, ty, operand, &args),
            },
            _ if strict_function(op) && never_null_on_non_null(op, operand) => self.strict_fun(op, ty, operand, &args),
            _ => self.opaque_fun(op, ty, operand, &args),
        }
    }

    fn all_strings(&self, args: &[Term]) -> R<bool> {
        for a in args {
            if !a.sort().nullable_element_sort()?.is_string() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether every argument is a nullable integer, `(Nullable Int)`.
    fn all_integers(&self, args: &[Term]) -> R<bool> {
        for a in args {
            if !a.sort().nullable_element_sort()?.is_integer() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn numeric(&self, a: &Term) -> R<bool> {
        let s = a.sort().nullable_element_sort()?;
        Ok(s.is_integer() || s.is_real())
    }

    /// `a op b` for an order comparison, by the operands' sort: integers and reals in their order,
    /// strings by code point (`str.<`), booleans with FALSE before TRUE, and an uninterpreted
    /// strict predicate on a sort with no order cvc5 knows. Code point order is right here and
    /// here alone: the frontend emits a native comparison on strings only under the `C` and
    /// `POSIX` collations, which order by code point, and lowers every other string order -- a
    /// comparison under another collation (`q_str_lt`), `MIN`/`MAX`, a row slice -- with no
    /// native operator (see `src/collation.rs`); those take the uninterpreted order of
    /// [`Self::less`].
    fn compare(&mut self, op: &str, a: Term, b: Term) -> R<Term> {
        let s = a.sort().nullable_element_sort()?;
        if s.is_integer() || s.is_real() {
            let kind = match op {
                "<" => Kind::Lt,
                "<=" => Kind::Leq,
                ">" => Kind::Gt,
                _ => Kind::Geq,
            };
            return self.lift(kind, &[a, b]);
        }
        if s.is_string() {
            let (kind, swap) = match op {
                "<" => (Kind::StringLt, false),
                "<=" => (Kind::StringLeq, false),
                ">" => (Kind::StringLt, true),
                _ => (Kind::StringLeq, true),
            };
            return if swap { self.lift(kind, &[b, a]) } else { self.lift(kind, &[a, b]) };
        }
        if s.is_boolean() {
            return self.strict(&[a, b], |enc, v| {
                let (x, y) = (v[0].clone(), v[1].clone());
                match op {
                    "<" => enc.less(x, y),
                    ">" => enc.less(y, x),
                    "<=" => {
                        let l = enc.less(y, x)?;
                        enc.not(l)
                    }
                    _ => {
                        let l = enc.less(x, y)?;
                        enc.not(l)
                    }
                }
            });
        }
        let name = format!("{op}:{s}");
        let bool = self.tm.boolean_sort();
        let f = self.fun(&name, &[s.clone(), s], bool)?;
        self.strict(&[a, b], |enc, v| enc.apply(f, &v))
    }

    /// Postgres's integer division: toward zero. `(div |a| |b|)` is that quotient's magnitude, and
    /// the sign is the operands'. Division by zero is an error in Postgres; here it is whatever
    /// cvc5 makes of `div` by zero, which no interpretation of the pair depends on.
    fn truncating_division(&mut self, a: Term, b: Term) -> R<Term> {
        let zero = self.tm.mk_integer(0);
        let abs_a = self.tm.mk_term(Kind::Abs, std::slice::from_ref(&a))?;
        let abs_b = self.tm.mk_term(Kind::Abs, std::slice::from_ref(&b))?;
        let q = self.tm.mk_term(Kind::IntsDivision, &[abs_a, abs_b])?;
        let neg_q = self.tm.mk_term(Kind::Neg, std::slice::from_ref(&q))?;
        let a_neg = self.tm.mk_term(Kind::Lt, &[a, zero.clone()])?;
        let b_neg = self.tm.mk_term(Kind::Lt, &[b, zero])?;
        let same_sign = self.tm.mk_term(Kind::Equal, &[a_neg, b_neg])?;
        self.ite(same_sign, q, neg_q)
    }

    /// Three-valued `AND`/`OR` over nullable booleans (`Cvc5AbstractTranslator.mkShortCircuit`):
    /// the dominant value -- FALSE for AND, TRUE for OR -- wins however many other operands are
    /// null, so it is tested for first across every operand, and the lift decides the rest.
    fn short_circuit(&mut self, args: &[Term], kind: Kind, dominant: bool) -> R<Term> {
        if args.len() == 1 {
            return Ok(args[0].clone());
        }
        let mut known = Vec::with_capacity(args.len());
        for a in args {
            let s = self.is_some(a.clone())?;
            let v = self.val(a.clone())?;
            let v = if dominant { v } else { self.not(v)? };
            known.push(self.and(vec![s, v])?);
        }
        let is_dominant = self.or(known)?;
        let d = self.tm.mk_boolean(dominant);
        let d = self.some(d)?;
        let lifted = self.lift(kind, args)?;
        self.ite(is_dominant, d, lifted)
    }

    /// `s` as a cvc5 string. cvc5 refuses a character beyond printable ASCII in a plain string, so
    /// every other character, and the backslash, is written as its SMT-LIB escape: `é` as `\u{e9}`.
    /// (`Cvc5AbstractTranslator.mkString` does the same.) SMT-LIB's alphabet ends at U+2FFFF, and
    /// cvc5 keeps a `\u{30000}` as the nine characters of its spelling, which would make the
    /// literal for U+30000 itself and the literal for that spelling one string; a character above
    /// U+2FFFF is refused.
    ///
    /// SOUNDNESS: the bound holds of the database too. No string cvc5 models has a character
    /// above U+2FFFF, and Postgres's run to U+10FFFF, so a literal at the end of the alphabet
    /// lets a proof rest on the end: `s COLLATE "C" >= '\u{2FFFF}'` and `s LIKE '\u{2FFFF}%'` are
    /// one predicate here and two in Postgres, which has `'\u{30000}'`, and cvc5 proved them
    /// one. A literal therefore stops at [`LAST_LITERAL`], and the characters above it are
    /// refused with those above U+2FFFF. Above every character a pair spells the alphabet then
    /// has [`HEADROOM`] more, which the encoding tells apart by their order and their identity
    /// alone, as Postgres does the ones it has there: a proof holds of every database with no
    /// more distinct characters above the pair's own than that, and to rest on there being no
    /// more a proof would have to count them.
    fn string(&mut self, s: &str) -> R<Term> {
        let mut escaped = String::with_capacity(s.len());
        for c in s.chars() {
            if (' '..='~').contains(&c) && c != '\\' {
                escaped.push(c);
            } else if c as u32 > 0x2FFFF {
                return Err(unsupported(format!("a string with the character U+{:X}, beyond SMT-LIB's U+2FFFF", c as u32)));
            } else if c as u32 > LAST_LITERAL {
                return Err(unsupported(format!(
                    "a string with the character U+{:X}, among the last {HEADROOM} of SMT-LIB's alphabet, which \
                     ends at U+2FFFF where the engine's does not",
                    c as u32
                )));
            } else {
                escaped.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
        }
        Ok(self.tm.mk_string(&escaped, true))
    }

    /// `pattern` as a regular expression: `%` any string, `_` any character, a backslash escaping
    /// the next character, as Postgres reads `LIKE` without an `ESCAPE` clause.
    fn like_regex(&mut self, pattern: &str) -> R<Term> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut chars = pattern.chars();
        let flush = |enc: &mut Encoder, literal: &mut String, parts: &mut Vec<Term>| -> R<()> {
            if !literal.is_empty() {
                let s = enc.string(literal)?;
                parts.push(enc.tm.mk_term(Kind::StringToRegexp, &[s])?);
                literal.clear();
            }
            Ok(())
        };
        while let Some(c) = chars.next() {
            match c {
                '%' => {
                    flush(self, &mut literal, &mut parts)?;
                    let any = self.tm.mk_regexp_allchar();
                    parts.push(self.tm.mk_term(Kind::RegexpStar, &[any])?);
                }
                '_' => {
                    flush(self, &mut literal, &mut parts)?;
                    parts.push(self.tm.mk_regexp_allchar());
                }
                '\\' => literal.push(chars.next().unwrap_or('\\')),
                c => literal.push(c),
            }
        }
        flush(self, &mut literal, &mut parts)?;
        Ok(match parts.len() {
            0 => {
                let empty = self.tm.mk_string("", false);
                self.tm.mk_term(Kind::StringToRegexp, &[empty])?
            }
            1 => parts.pop().expect("one"),
            _ => self.tm.mk_term(Kind::RegexpConcat, &parts)?,
        })
    }

    /// A function the encoding does not interpret but knows to be strict: null exactly when an
    /// argument is, and otherwise an uninterpreted function of the argument values, named by its
    /// operand and result types as `sqleq-solver` names it.
    fn strict_fun(&mut self, op: &str, ty: Type, operand: &[Expr], args: &[Term]) -> R<Term> {
        let name = typed_symbol(op, operand, ty);
        let domain: Vec<Sort> = args.iter().map(|a| a.sort().nullable_element_sort()).collect::<Result<_, _>>()?;
        let codomain = self.base_sort(ty);
        let f = self.fun(&name, &domain, codomain)?;
        if args.is_empty() {
            return self.some(f);
        }
        self.strict(args, |enc, v| enc.apply(f, &v))
    }

    /// Any other function: an uninterpreted function over the nullable sorts, so nothing is assumed
    /// about how it treats NULL. Parameter carriers (`QPn`) land here, since a parameter may be
    /// bound to NULL. One is noted as the parameter it is, and leaves the model exact: it stands for
    /// no function with values of its own, so any value of its type is one the caller may bind.
    fn opaque_fun(&mut self, op: &str, ty: Type, operand: &[Expr], args: &[Term]) -> R<Term> {
        let name = format!("opaque:{}", typed_symbol(op, operand, ty));
        let domain: Vec<Sort> = args.iter().map(Term::sort).collect();
        // Clears `exact` for an opaque type, of a parameter too.
        let codomain = self.col_sort(ty)?;
        let exact = self.exact;
        let f = self.fun(&name, &domain, codomain)?;
        let value = self.apply(f, args)?;
        // Under two types it would be two symbols, and one parameter has one value.
        let parameter = parameter_number(op, operand)
            .is_some_and(|n| self.parameters.entry(n).or_insert_with(|| (ty, value.clone())).0 == ty);
        // Undoes for a parameter what `fun` does to `exact`, and nothing else. Set also where `fun` had
        // the symbol already: `QP1(1)` shares the one of the parameter `QP1(0)`.
        self.exact = exact && parameter;
        Ok(value)
    }

    // ── Subqueries ────────────────────────────────────────────────────────────────────────────────

    fn subquery(&mut self, op: &str, operand: &[Expr], query: &Relation, row: &Row, schemas: &[Schema]) -> R<Term> {
        let inner_base = row.base + row.var.sort().tuple_length()?;
        self.outer.push(row.clone());
        self.depth += 1;
        let inner = self.rel(query, inner_base, schemas);
        self.depth -= 1;
        self.outer.pop();
        let inner = inner?.term;
        match op {
            "EXISTS" => {
                let empty = self.is_empty(inner)?;
                let some_row = self.not(empty)?;
                self.some(some_row)
            }
            "IN" => self.in_subquery(operand, inner, query, inner_base, row, schemas),
            "$SCALAR_QUERY" => {
                let sorts = self.column_sorts(&inner)?;
                if sorts.len() != 1 {
                    return Err(TranslateError::ScalarSubqueryArity.into());
                }
                // SOUNDNESS: Postgres raises on a scalar subquery of two rows, but evaluates an
                // uncorrelated one lazily: `COALESCE(u.x, (SELECT t.a FROM t))` runs without error
                // over a `t` of two rows wherever `u.x` is not NULL, so a constraint
                // `(<= (bag.card q) 1)` on the whole database would prove pairs that differ on a
                // database Postgres accepts. Only a subquery whose shape bounds it to one row is
                // encoded; the rest are refused.
                if !at_most_one_row(query) {
                    return Err(unsupported("a scalar subquery that may return more than one row"));
                }
                if self.sem == Semantics::Bags {
                    // The column of the row, or NULL where there is none: a fold that keeps the
                    // value of the row it reads, seeded with NULL. `SINGLE_VALUE`, which Calcite
                    // decorrelates a scalar subquery into, folds its group the same way, so the
                    // two are one term once the solver rewrites the fold over the projection.
                    let elem = self.elem_of(&inner)?;
                    let x = self.var(elem, "x")?;
                    let acc = self.var(sorts[0].clone(), "acc")?;
                    let body = self.select(x.clone(), 0)?;
                    let f = self.lambda(&[x, acc], body)?;
                    let null = self.null(sorts[0].clone())?;
                    return Ok(self.tm.mk_term(Kind::BagFold, &[f, null, inner])?);
                }
                let empty = self.is_empty(inner.clone())?;
                let chosen = self.choose(inner)?;
                let value = self.select(chosen, 0)?;
                let null = self.null(sorts[0].clone())?;
                self.ite(empty, null, value)
            }
            other => Err(TranslateError::Subquery(other.to_string()).into()),
        }
    }

    /// `l IN (subquery)`: TRUE iff some row equals the operand; else UNKNOWN iff some row might --
    /// the operand is null and the subquery has a row, or a row of the subquery is null -- else
    /// FALSE. The reading that makes `NOT IN` reject every row once the subquery holds a null.
    ///
    /// One column only. For `(l1, l2) IN (...)` the rows that might match are those equal to the
    /// operand wherever both are non-null, a filter whose predicate reads the enclosing row: a bag
    /// term under a binder, which the bags solver does not decide. Such a pair is refused.
    fn in_subquery(
        &mut self,
        operand: &[Expr],
        inner: Term,
        query: &Relation,
        inner_base: usize,
        row: &Row,
        schemas: &[Schema],
    ) -> R<Term> {
        let sorts = self.column_sorts(&inner)?;
        if sorts.len() != operand.len() {
            return Err(TranslateError::MalformedShape("IN operand arity does not match subquery width".into()).into());
        }
        if operand.len() != 1 {
            return self.in_subquery_tuple(operand, inner, query, inner_base, row, schemas);
        }
        let l = self.expr(&operand[0], row, schemas)?;
        let l = self.as_sort(l, &sorts[0])?;
        let tuple = self.tm.mk_tuple(std::slice::from_ref(&l))?;
        let operand_never_null = match &operand[0] {
            Expr::Column { index, .. } => {
                (*index as usize).checked_sub(row.base).and_then(|i| row.nonnull.get(i).copied()).unwrap_or(false)
            }
            Expr::Literal { value, .. } => value != "NULL",
            _ => false,
        };
        if operand_never_null && query.never_null(0, inner_base, schemas) {
            // Neither the operand nor a row of the subquery is NULL: IN is TRUE or FALSE.
            let member = self.member(tuple, inner)?;
            return self.some(member);
        }
        // A NULL operand equals no row, not even a NULL one: `NULL IN (SELECT NULL)` is UNKNOWN.
        let member = self.member(tuple, inner.clone())?;
        let l_null = self.is_null(l)?;
        let l_some = self.not(l_null.clone())?;
        let matches = self.and(vec![l_some, member])?;
        let null = self.null(sorts[0].clone())?;
        let null_row = self.tm.mk_tuple(&[null])?;
        let inner_has_null = self.member(null_row, inner.clone())?;
        let empty = self.is_empty(inner)?;
        let some_row = self.not(empty)?;
        let l_null_and_rows = self.and(vec![l_null, some_row])?;
        let possible = self.or(vec![l_null_and_rows, inner_has_null])?;
        let t = self.tm.mk_true();
        let some_true = self.some(t)?;
        let unknown = self.null(some_true.sort())?;
        let f = self.tm.mk_false();
        let some_false = self.some(f)?;
        let rest = self.ite(possible, unknown, some_false)?;
        self.ite(matches, some_true, rest)
    }

    /// `(l1, .., ln) IN (subquery)`: TRUE iff some row equals the operand column by column with no
    /// NULL; UNKNOWN iff not, but some row might -- every column equal or one of the pair NULL;
    /// FALSE otherwise. The rows that might are a filter whose predicate reads the operand, which
    /// the solver now decorrelates. Where neither side can be NULL it is plain membership,
    /// `(nullable.some (>= (bag.count (tuple l1 l2) inner) 1))`.
    fn in_subquery_tuple(
        &mut self,
        operand: &[Expr],
        inner: Term,
        query: &Relation,
        inner_base: usize,
        row: &Row,
        schemas: &[Schema],
    ) -> R<Term> {
        let sorts = self.column_sorts(&inner)?;
        let mut ls = Vec::with_capacity(operand.len());
        for (e, sort) in operand.iter().zip(&sorts) {
            let l = self.expr(e, row, schemas)?;
            ls.push(self.as_sort(l, sort)?);
        }
        let tuple = self.tm.mk_tuple(&ls)?;
        let member = self.member(tuple, inner.clone())?;
        let never = operand.iter().enumerate().all(|(c, e)| {
            let op_never = match e {
                Expr::Column { index, .. } => {
                    (*index as usize).checked_sub(row.base).and_then(|i| row.nonnull.get(i).copied()).unwrap_or(false)
                }
                Expr::Literal { value, .. } => value != "NULL",
                _ => false,
            };
            op_never && query.never_null(c, inner_base, schemas)
        });
        if never {
            return self.some(member);
        }
        let mut somes = Vec::with_capacity(ls.len());
        for l in &ls {
            let n = self.is_null(l.clone())?;
            somes.push(self.not(n)?);
        }
        let all_some = self.and(somes)?;
        let matches = self.and(vec![all_some, member])?;
        // rows that might match
        let elem = self.elem_of(&inner)?;
        self.depth += 1;
        let v = self.var(elem, "w")?;
        self.depth -= 1;
        let mut cols = Vec::with_capacity(ls.len());
        for (k, l) in ls.iter().enumerate() {
            let c = self.select(v.clone(), k)?;
            let ln = self.is_null(l.clone())?;
            let cn = self.is_null(c.clone())?;
            let eq = self.tm.mk_term(Kind::Equal, &[l.clone(), c])?;
            cols.push(self.or(vec![ln, cn, eq])?);
        }
        let body = self.and(cols)?;
        let p = self.lambda(&[v], body)?;
        let maybe = self.tm.mk_term(self.filter_kind(), &[p, inner])?;
        let none = self.is_empty(maybe)?;
        let possible = self.not(none)?;
        let t = self.tm.mk_true();
        let some_true = self.some(t)?;
        let unknown = self.null(some_true.sort())?;
        let f = self.tm.mk_false();
        let some_false = self.some(f)?;
        let rest = self.ite(possible, unknown, some_false)?;
        self.ite(matches, some_true, rest)
    }

    // ── Models ────────────────────────────────────────────────────────────────────────────────────

    /// The tables as the model values them: those the queries read, then those a reference reached
    /// that hold a row ([`Self::close_references`]).
    ///
    /// With them, what the plan lacks of each ([`Model::left_out`]): a constraint is counted
    /// against the model when the table holds rows enough to break it, a row with a multiplicity
    /// of two being two rows.
    fn model(&mut self, schemas: &[Schema]) -> R<Model> {
        let reached = (0..self.tables.len()).filter(|i| !self.queried.contains(i));
        let order: Vec<usize> = self.queried.iter().copied().chain(reached).collect();
        let mut tables = Vec::with_capacity(order.len());
        let mut left_out = Vec::new();
        for i in order {
            let Some((name, t)) = self.tables[i].clone() else { continue };
            let value = self.solver.get_value(t)?;
            let mut rows = Vec::new();
            let limits = schemas.get(i).map(|s| s.limits.clone()).unwrap_or_default();
            self.rows_of(&value, &limits, &mut rows)?;
            if let Some(c) = self.unheld_characters.drain(..).next() {
                self.unheld.get_or_insert((Hold::Characters, format!("U+{c:04X} in {name}")));
            }
            if let Some((text, j, limit)) = self.unheld_values.drain(..).next() {
                let what = format!("{text} in column {j} of {name}, {}", limit_name(limit));
                // Held to its scale already: the number is past its precision, which a PostgreSQL
                // column is not held to with the rest.
                let numeric = matches!(limit, Limit::Numeric { .. });
                let precision_apart = self.dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: false });
                let hold = if self.held.limits && numeric && precision_apart { Hold::Numbers } else { Hold::Limits };
                self.unheld.get_or_insert((hold, what));
            }
            if rows.is_empty() && !self.queried.contains(&i) {
                continue;
            }
            let held: u64 = rows.iter().map(|(_, n)| *n).sum();
            let stated = schemas.get(i).into_iter().flat_map(|s| &s.left_out).map(|l| (l.rows, l.what.clone()));
            let passed = self.skipped.iter().filter(|(j, ..)| *j == i).map(|(_, rows, what)| (*rows, what.clone()));
            // A reference to a table that was not declared is one no assertion holds the rows to.
            let unasserted = schemas.get(i).into_iter().flat_map(|s| s.references.iter().enumerate()).filter_map(|(k, r)| {
                let cols: Vec<String> = r.columns.iter().map(|c| c.to_string()).collect();
                (!self.referenced.contains(&(i, k)))
                    .then(|| (1, format!("the FOREIGN KEY from columns ({}), which was not asserted", cols.join(", "))))
            });
            for (least, what) in stated.chain(passed).chain(unasserted) {
                if held >= least {
                    left_out.push(format!("{name}: {what}"));
                }
            }
            tables.push(TableModel { name, rows });
        }
        Ok(Model { tables, left_out })
    }

    /// The value the model gives each parameter. One its type may not hold makes the model a
    /// candidate ([`Binding::fits`]).
    fn bindings(&mut self) -> R<Vec<Binding>> {
        let mut out = Vec::with_capacity(self.parameters.len());
        for (n, (ty, carrier)) in self.parameters.clone() {
            let cell = self.tm.mk_tuple(&[carrier])?;
            let cell = self.solver.get_value(cell)?;
            let value = self.cells_of(&cell, &[])?.remove(0);
            let characters = std::mem::take(&mut self.unheld_characters);
            let fits = characters.is_empty() && value.as_deref().is_none_or(|v| parameter_holds(ty, v));
            out.push(Binding { name: format!("${n}"), value, fits });
        }
        Ok(out)
    }

    /// Expand a collection value: `bag.empty`, `bag` (a row with a multiplicity) and
    /// `bag.union_disjoint`, or `set.empty`, `set.singleton`, `set.insert` and `set.union` -- the
    /// shapes a value takes. Anything else is not a value, and a bug rather than a limitation.
    fn rows_of(
        &mut self,
        value: &Term,
        limits: &[Option<Limit>],
        rows: &mut Vec<(Vec<Option<String>>, u64)>,
    ) -> R<()> {
        match value.kind() {
            Kind::BagEmpty | Kind::SetEmpty => Ok(()),
            Kind::BagMake => {
                let n = value.child(1)?;
                let n: u64 = n.integer_value()?.parse().map_err(|_| Failure::Cvc5(format!("multiplicity {n} in a model")))?;
                if n > 0 {
                    let cells = self.cells_of(&value.child(0)?, limits)?;
                    rows.push((cells, n));
                }
                Ok(())
            }
            Kind::SetSingleton => {
                let cells = self.cells_of(&value.child(0)?, limits)?;
                rows.push((cells, 1));
                Ok(())
            }
            Kind::BagUnionDisjoint | Kind::SetUnion => {
                for i in 0..value.num_children() {
                    self.rows_of(&value.child(i)?, limits, rows)?;
                }
                Ok(())
            }
            Kind::SetInsert => {
                let n = value.num_children();
                for i in 0..n - 1 {
                    let cells = self.cells_of(&value.child(i)?, limits)?;
                    rows.push((cells, 1));
                }
                self.rows_of(&value.child(n - 1)?, limits, rows)
            }
            k => Err(Failure::Cvc5(format!("a model value of kind {}: {value}", cvc5::kind_to_string(k)))),
        }
    }

    /// The cells of a row of a model, `None` for a NULL. `limits` is what each column's declared
    /// type holds ([`Schema::limits`]): a cell outside its column's is noted for
    /// [`Encoder::check`], which then claims no model. Whether it is outside is asked of cvc5
    /// ([`Self::fits`] of the constant, simplified), so that the check and the assertion
    /// [`Self::assert_limits`] makes are one definition, and no number is read here that cvc5
    /// holds exactly and this would round.
    fn cells_of(&mut self, tuple: &Term, limits: &[Option<Limit>]) -> R<Vec<Option<String>>> {
        let fields = tuple.tuple_value()?;
        let mut out = Vec::with_capacity(fields.len());
        for (j, f) in fields.into_iter().enumerate() {
            let is_some = self.is_some(f.clone())?;
            let is_some = self.solver.simplify(is_some, false)?;
            if !is_some.is_boolean_value() {
                return Err(Failure::Cvc5(format!("a nullable field without a value: {f}")));
            }
            if !is_some.boolean_value()? {
                out.push(None);
                continue;
            }
            let v = self.val(f)?;
            let v = self.solver.simplify(v, false)?;
            let text = if v.is_string_value() { self.string_text(&v)? } else { scalar_text(&v) };
            if let Some(limit) = limits.get(j).copied().flatten() {
                let fits = self.fits(v, limit, true)?;
                let fits = self.solver.simplify(fits, false)?;
                // One cvc5 gives no constant for is not known to fit.
                if !(fits.is_boolean_value() && fits.boolean_value()?) {
                    self.unheld_values.push((text.clone(), j, limit));
                }
            }
            out.push(Some(text));
        }
        Ok(out)
    }

    /// A string of a model as a row is written with it: every one of its characters, as it is,
    /// between two quotes.
    ///
    /// The characters are read off the term as cvc5 prints it ([`string_chars`]). The API's own
    /// accessor hands back an array that ends at its first zero, with no length, so a string with
    /// U+0000 in it -- the character cvc5 takes where a problem asks for the least one -- came
    /// back cut there, and the row written was not the model's (#463). The count is checked
    /// against cvc5's own `str.len` of the value.
    ///
    /// A character the engine's text does not hold ([`held`]) is noted for [`Encoder::check`],
    /// which then claims no model.
    fn string_text(&mut self, v: &Term) -> R<String> {
        let printed = v.to_string();
        let unread = || Failure::Cvc5(format!("a string value that does not read back: {printed}"));
        let chars = string_chars(&printed).ok_or_else(unread)?;
        let len = self.tm.mk_term(Kind::StringLength, std::slice::from_ref(v))?;
        let len = self.solver.simplify(len, false)?;
        if len.integer_value().ok().and_then(|n| n.parse::<usize>().ok()) != Some(chars.len()) {
            return Err(unread());
        }
        let mut text = String::with_capacity(chars.len() + 2);
        text.push('\'');
        for c in chars {
            if !held(c, self.dialect) {
                self.unheld_characters.push(c);
            }
            text.push(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        text.push('\'');
        Ok(text)
    }
}

enum Side {
    Left,
    Right,
}

fn arith_kind(op: &str) -> Kind {
    match op {
        "+" | "add" => Kind::Add,
        "-" | "sub" => Kind::Sub,
        _ => Kind::Mult,
    }
}

/// The frontend's `q_arith_<op>_<left>_<right>` over INTEGER and REAL operands, as `(op, result
/// is real)`; `None` for any other function, a temporal or opaque operand included.
fn numeric_arith(op: &str) -> Option<(&str, bool)> {
    let rest = op.strip_prefix("q_arith_")?;
    let mut parts = rest.splitn(3, '_');
    let (o, l, r) = (parts.next()?, parts.next()?, parts.next()?);
    let numeric = |t: &str| matches!(t, "integer" | "real");
    if !numeric(l) || !numeric(r) || !matches!(o, "add" | "sub" | "mul" | "div" | "mod") {
        return None;
    }
    Some((o, l == "real" || r == "real"))
}

/// The first column at or above `base` that `e` reads: in a `VALUES` cell, which has no row of its
/// own in scope, a read of a row that is not there. Only the operands are walked; a subquery cell
/// never gets this far, since `ir::Relation::parse` refuses one.
fn column_at_or_above(e: &Expr, base: usize) -> Option<u32> {
    match e {
        Expr::Column { index, .. } => ((*index as usize) >= base).then_some(*index),
        Expr::Literal { .. } => None,
        Expr::Cast { operand, .. } => column_at_or_above(operand, base),
        Expr::Call { operand, .. } | Expr::Subquery { operand, .. } => {
            operand.iter().find_map(|o| column_at_or_above(o, base))
        }
    }
}

/// Keys of `rel`'s rows, as sets of its columns no two rows agree on: a table's declared keys, kept by
/// filters and sorts and by a projection that copies their columns, every column after duplicate
/// removal, and a `GROUP BY`'s keys. Conservative: anything else has none known.
fn relation_keys(rel: &Relation, base: usize, schemas: &[Schema]) -> Vec<Vec<usize>> {
    match rel {
        // Only the enforced keys: rows may tie on a nullable unique column, all holding NULL.
        Relation::Scan(i) => schemas.get(*i).map(|s| s.enforced_keys().cloned().collect()).unwrap_or_default(),
        Relation::Filter { source, .. } | Relation::Sort { source, .. } => relation_keys(source, base, schemas),
        Relation::Distinct(source) => {
            let mut keys = relation_keys(source, base, schemas);
            keys.push((0..source.output_types(schemas).len()).collect());
            keys
        }
        Relation::Project { source, target } => {
            let mut keys = Vec::new();
            for key in relation_keys(source, base, schemas) {
                let mut cols = Vec::new();
                for c in &key {
                    let at = target.iter().position(
                        |e| matches!(e, Expr::Column { index, .. } if (*index as usize).checked_sub(base) == Some(*c)),
                    );
                    match at {
                        Some(p) => cols.push(p),
                        None => break,
                    }
                }
                if cols.len() == key.len() {
                    keys.push(cols);
                }
            }
            keys
        }
        Relation::Group { keys, .. } if !keys.is_empty() => vec![(0..keys.len()).collect()],
        _ => Vec::new(),
    }
}

/// Whether `rel` has at most one row on every database, by its shape: an aggregate without
/// `GROUP BY` (exactly one row), a `VALUES` of at most one row, a sort with a literal `LIMIT 0` or
/// `LIMIT 1`, and a projection, filter, duplicate removal or sort without a limit over one of
/// those. A scalar subquery is encoded only over such a relation ([`Encoder::subquery`]).
/// Conservative: a scan, a join, a set operation and any other slice may return more.
fn at_most_one_row(rel: &Relation) -> bool {
    match rel {
        Relation::Group { keys, .. } => keys.is_empty(),
        Relation::Values { content, .. } => content.len() <= 1,
        Relation::Sort { source, limit: None, .. } => at_most_one_row(source),
        Relation::Sort { limit: Some(Expr::Literal { value, .. }), .. } => {
            matches!(value.trim().parse::<i64>(), Ok(0 | 1))
        }
        Relation::Sort { .. } => false,
        Relation::Project { source, .. } | Relation::Filter { source, .. } | Relation::Distinct(source) => {
            at_most_one_row(source)
        }
        Relation::Scan(_)
        | Relation::Join { .. }
        | Relation::Union(_)
        | Relation::Except(_)
        | Relation::Intersect(_)
        | Relation::IntersectAll(_)
        | Relation::ExceptAll(_) => false,
    }
}

/// Whether column `c` of `rel` is NULL in every row: a NULL literal (or a cast of one) in a VALUES
/// or a projection, carried through filters, sorts, duplicate removal, projections that copy it,
/// joins and set operations. Conservative: anything else is not known to be.
fn always_null(rel: &Relation, c: usize, schemas: &[Schema]) -> bool {
    fn null_literal(e: &Expr) -> bool {
        match e {
            Expr::Literal { value, .. } => value == "NULL",
            Expr::Cast { operand, .. } => null_literal(operand),
            Expr::Call { operator, operand, .. } if operator == "CAST" && operand.len() == 1 => {
                null_literal(&operand[0])
            }
            // A strict function is NULL as soon as an argument is: `q_cast_varchar_20(NULL)`.
            Expr::Call { operator, operand, .. } if strict_function(operator) => operand.iter().any(null_literal),
            _ => false,
        }
    }
    match rel {
        Relation::Values { content, .. } => content.iter().all(|row| row.get(c).is_some_and(null_literal)),
        Relation::Filter { source, .. } | Relation::Sort { source, .. } | Relation::Distinct(source) => {
            always_null(source, c, schemas)
        }
        Relation::Project { source, target } => match target.get(c) {
            Some(e) if null_literal(e) => true,
            Some(Expr::Column { index, .. }) => always_null(source, *index as usize, schemas),
            _ => false,
        },
        Relation::Join { left, right, .. } => {
            let w = left.output_types(schemas).len();
            if c < w {
                always_null(left, c, schemas)
            } else {
                always_null(right, c - w, schemas)
            }
        }
        Relation::Union(sides) | Relation::Intersect(sides) | Relation::IntersectAll(sides) => {
            always_null(&sides[0], c, schemas) && always_null(&sides[1], c, schemas)
        }
        Relation::Except(sides) | Relation::ExceptAll(sides) => always_null(&sides[0], c, schemas),
        Relation::Group { source, keys, .. } => match keys.get(c) {
            Some(e) if null_literal(e) => true,
            Some(Expr::Column { index, .. }) => always_null(source, *index as usize, schemas),
            _ => false,
        },
        _ => false,
    }
}

fn is_true(e: &Expr) -> bool {
    matches!(e, Expr::Literal { value, ty: Type::Boolean } if value.eq_ignore_ascii_case("true"))
}

/// Whether `op`, one of the [`strict_function`]s, is also never null on arguments that are not, over
/// `operand`'s types. A name says so only for the types it is such a function for (#321), as
/// `sqleq-solver` reads them: `upper` and `lower` of a string (of a range they are its bounds, null
/// where it has none), `to_char` of a number (of a timestamp it is null for an infinite one and for
/// an empty format), and `substring` with integer positions (with a pattern it is null where
/// nothing matches). A range is a `VARBINARY`, like every other opaque value.
fn never_null_on_non_null(op: &str, operand: &[Expr]) -> bool {
    match op {
        "UPPER" | "LOWER" => operand.iter().all(|e| e.ty() == Type::Varchar),
        "TO_CHAR" => matches!(operand.first().map(Expr::ty), Some(Type::Integer | Type::Real)),
        "SUBSTRING" => operand.iter().skip(1).all(|e| e.ty() == Type::Integer),
        _ => true,
    }
}

/// The functions the encoding does not interpret but knows to be strict: null as soon as an
/// argument is. With [`never_null_on_non_null`] they are null exactly then, as `sqleq-solver`
/// lists them: the frontend's named conversions, casts and temporal operators, and a handful of
/// Postgres functions.
fn strict_function(op: &str) -> bool {
    matches!(
        op,
        "UPPER" | "LOWER" | "ABS" | "SUBSTRING" | "TRIM_BOTH" | "TRIM_LEADING" | "TRIM_TRAILING" | "DATE" | "DATE_TRUNC"
            | "TO_CHAR" | "TO_TIMESTAMP" | "CARDINALITY" | "NLEVEL" | "LIKE" | "||"
    ) || op.strip_prefix("QCAST").is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
        || op.starts_with("q_conv_")
        || op.starts_with("q_arith_")
        || op.starts_with("q_cast_")
        || is_sqlite_string_function(op)
}

/// SQLite's functions of strings, and its casts of a string to a number, as the frontend names
/// them in a pair written in SQLite (`src/sqlite.rs`), but `q_lite_replace`, which returns its first argument where the second is
/// the empty string, whatever the third is: each is null where an argument is and of no other arguments, as
/// `tests/fuzz/sqlite_engine.rs` asks SQLite. `sqleq-solver` holds the same list
/// (`is_null_exactly_on_null_input`).
fn is_sqlite_string_function(op: &str) -> bool {
    matches!(
        op,
        "q_lite_lower"
            | "q_lite_upper"
            | "q_lite_length"
            | "q_lite_instr"
            | "q_lite_substr"
            | "q_lite_trim"
            | "q_lite_ltrim"
            | "q_lite_rtrim"
            | "q_lite_text_int"
            | "q_lite_text_real"
    )
}

/// A column the two queries return at two types of one sort, where one of them is temporal, as a
/// note. INTEGER, DATE, TIME and TIMESTAMP are all `Int`, each a count in its own unit, and an
/// INTEGER is read as a REAL beside one ([`Encoder::widen`]), so the sorts alone would compare the
/// day `DATE '1970-01-02'` is with the integer `1`. Postgres returns each column at its own type,
/// and never returns a date and an integer, or a date and a timestamp, as one column. The types
/// are the values' ([`value_types`]), not the IR's: `COALESCE(tm, tm2)` over two `time` columns,
/// which the IR types VARBINARY, is a time. A column NULL in every row is the NULL of any type
/// ([`Encoder::coerce_null_columns`]), and is left out.
fn temporal_mismatch(input: &Input, values: &[Vec<ValueType>; 2]) -> Option<String> {
    let [a, b] = &input.queries;
    let [va, vb] = values;
    if va.len() != vb.len() {
        return None;
    }
    va.iter().zip(vb).enumerate().find_map(|(i, (x, y))| {
        let (ValueType::Of { ty: x, .. }, ValueType::Of { ty: y, .. }) = (*x, *y) else { return None };
        if x == y || !(temporal(x) || temporal(y)) || always_null(a, i, &input.schemas) || always_null(b, i, &input.schemas)
        {
            return None;
        }
        Some(format!("the two queries' columns differ in type: {} against {} (column {})", x.name(), y.name(), i + 1))
    })
}

fn temporal(t: Type) -> bool {
    matches!(t, Type::Date | Type::Time | Type::Timestamp)
}

/// The type of the value the encoding computes for an expression or a column, where the IR may
/// state less. The frontend types a `COALESCE` or a `NULLIF`, which it lowers as calls, VARBINARY
/// unless its arguments are all of the four builtin types or all dates and timestamps
/// ([`crate::equality::call_type`]): one over `time` columns, say, or a plan written by hand. The
/// encoding gives such a node its operands' sort ([`Encoder::result_sort`], [`Encoder::as_type`]):
/// over times `Int`, which is also an integer's, a date's and a timestamp's, each a count in its
/// own unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueType {
    /// A NULL literal: the NULL of any type.
    Null,
    /// A value of type `ty`; `hidden` where the IR states VARBINARY for it.
    Of { ty: Type, hidden: bool },
}

impl ValueType {
    fn of(ty: Type) -> ValueType {
        ValueType::Of { ty, hidden: false }
    }

    /// The value of an expression the IR types `ty` and the encoding computes as `self`: VARBINARY
    /// keeps the computed value ([`Encoder::as_type`]), any other type is its own, and a computed
    /// value that clashes with it ([`clash`]) is refused.
    fn stated(self, op: &str, ty: Type) -> Result<ValueType, String> {
        match self {
            ValueType::Of { ty: t, .. } if ty == Type::Varbinary && t != Type::Varbinary => {
                Ok(ValueType::Of { ty: t, hidden: true })
            }
            ValueType::Null if ty == Type::Varbinary => Ok(ValueType::Null),
            v => {
                meet(op, ValueType::of(ty), v)?;
                Ok(ValueType::of(ty))
            }
        }
    }
}

/// Two values that meet in one operation -- compared, unified, or made one column -- where the
/// encoding would read a count in one unit as a count in another: one temporal, the other of
/// another type, and either both counted in `Int` or `Real` (an INTEGER, a REAL, a DATE, a TIME, a
/// TIMESTAMP), or the temporal one stated VARBINARY, which the encoding would inject into the
/// opaque sort as it would an integer. A NULL literal meets anything. The frontend never lets two
/// temporal types meet but through a conversion it names; a VARBINARY node is where it loses track.
fn clash(a: ValueType, b: ValueType) -> Option<(Type, Type)> {
    let (ValueType::Of { ty: x, hidden: hx }, ValueType::Of { ty: y, hidden: hy }) = (a, b) else {
        return None;
    };
    let counted = |t: Type| matches!(t, Type::Integer | Type::Real) || temporal(t);
    let hidden = (hx && temporal(x)) || (hy && temporal(y));
    (x != y && (temporal(x) || temporal(y)) && ((counted(x) && counted(y)) || hidden)).then_some((x, y))
}

fn meet(op: &str, a: ValueType, b: ValueType) -> Result<(), String> {
    // A temporal value the plan types VARBINARY is said to be one: the plan may well convert the
    // other operand to VARBINARY, and it is the hidden value the encoding would misread.
    let said = |v: ValueType| match v {
        ValueType::Of { ty, hidden: true } if temporal(ty) => format!("a {} the plan types VARBINARY", ty.name()),
        ValueType::Of { ty, .. } => format!("a {}", ty.name()),
        ValueType::Null => "a NULL".to_string(),
    };
    match clash(a, b) {
        Some(_) => Err(format!("`{op}` between {} and {}, which the encoding would read in one unit", said(a), said(b))),
        None => Ok(()),
    }
}

/// The value of a `CASE`, `COALESCE` or `NULLIF` the IR types `ty`, over its branches' values, as
/// [`Encoder::result_sort`] reads it: `ty`'s own, unless `ty` is VARBINARY, when it is the
/// branches' type -- REAL if one is real and the rest are integers. Branches of two types of which
/// one is temporal are refused: `COALESCE(d, ts)` would take a day and a microsecond for one unit.
fn branches_value(op: &str, ty: Type, branches: &[ValueType]) -> Result<ValueType, String> {
    if ty != Type::Varbinary {
        for b in branches {
            meet(op, ValueType::of(ty), *b)?;
        }
        return Ok(ValueType::of(ty));
    }
    let mut found: Option<Type> = None;
    for b in branches {
        let ValueType::Of { ty: t, .. } = *b else { continue };
        found = Some(match found {
            None => t,
            Some(f) if f == t => f,
            Some(Type::Integer | Type::Real) if matches!(t, Type::Integer | Type::Real) => Type::Real,
            Some(f) if temporal(f) || temporal(t) => {
                return Err(format!("`{op}` over a {} and a {}, which the plan types VARBINARY", f.name(), t.name()))
            }
            Some(_) => Type::Varbinary,
        });
    }
    Ok(match found {
        None => ValueType::Null,
        Some(Type::Varbinary) => ValueType::of(Type::Varbinary),
        Some(t) => ValueType::Of { ty: t, hidden: true },
    })
}

/// The values of the two queries' output columns ([`ValueType`]), or a refusal where two values
/// meet that the encoding would read in two units as one ([`clash`]), or a temporal value the plan
/// types VARBINARY reaches an operation that reads it by that type: arithmetic, a cast, a function.
/// `COALESCE(ts) > COALESCE(DATE '1970-01-02')` in a plan that types both sides VARBINARY is such
/// a meeting: Postgres converts the date to a timestamp, and that plan has no conversion between
/// them. The frontend types both calls and converts the date (#378); what it still types
/// VARBINARY is a call with a temporal argument beside one of another kind, `COALESCE(ts, now())`.
///
/// The test is of values and the sorts that carry them, not of the types Postgres would name: a
/// NULL is the NULL of any type whatever type it states, and only what the encoder computes as
/// arithmetic is read as arithmetic ([`expr_value`]). It also refuses three shapes the frontend
/// never writes, which the encoder would read as a count in another unit: a column reference that
/// states another type than its column has, a `CAST` into or out of a temporal type, and
/// interpreted arithmetic over a temporal operand (#379).
fn value_types(input: &Input) -> R<[Vec<ValueType>; 2]> {
    let [a, b] = &input.queries;
    let va = rel_values(a, &[], &input.schemas).map_err(unsupported)?;
    let vb = rel_values(b, &[], &input.schemas).map_err(unsupported)?;
    Ok([va, vb])
}

/// The values of `r`'s output columns, `outer` being the enclosing rows' (a subquery's
/// expressions read them first, as [`Row::base`] counts).
fn rel_values(r: &Relation, outer: &[ValueType], schemas: &[Schema]) -> Result<Vec<ValueType>, String> {
    let row = |cols: &[ValueType]| -> Vec<ValueType> { outer.iter().chain(cols).copied().collect() };
    Ok(match r {
        Relation::Scan(i) => schemas.get(*i).map(|s| s.types.iter().map(|t| ValueType::of(*t)).collect()).unwrap_or_default(),
        Relation::Distinct(source) | Relation::Sort { source, .. } => rel_values(source, outer, schemas)?,
        Relation::Filter { source, condition } => {
            let cols = rel_values(source, outer, schemas)?;
            expr_value(condition, &row(&cols), schemas)?;
            cols
        }
        Relation::Project { source, target } => {
            let env = row(&rel_values(source, outer, schemas)?);
            target.iter().map(|e| expr_value(e, &env, schemas)).collect::<Result<_, _>>()?
        }
        Relation::Join { left, right, condition, .. } => {
            let mut cols = rel_values(left, outer, schemas)?;
            cols.extend(rel_values(right, outer, schemas)?);
            expr_value(condition, &row(&cols), schemas)?;
            cols
        }
        Relation::Group { source, keys, function } => {
            let env = row(&rel_values(source, outer, schemas)?);
            let mut cols: Vec<ValueType> = keys.iter().map(|k| expr_value(k, &env, schemas)).collect::<Result<_, _>>()?;
            for f in function {
                let args: Vec<ValueType> = f.operand.iter().map(|e| expr_value(e, &env, schemas)).collect::<Result<_, _>>()?;
                // MIN, MAX and SUM fold their argument into a slot of the call's type, COUNT reads no
                // value, and the rest read theirs through an uninterpreted function of its type
                for a in &args {
                    match f.operator.as_str() {
                        "MIN" | "MAX" | "SUM" | "SINGLE_VALUE" | "ANY_VALUE" => meet(&f.operator, ValueType::of(f.ty), *a)?,
                        "COUNT" => {}
                        op => hidden_temporal(op, *a)?,
                    }
                }
                cols.push(ValueType::of(f.ty));
            }
            cols
        }
        Relation::Values { schema, content } => {
            let env = row(&[]);
            let rows: Vec<Vec<ValueType>> = content
                .iter()
                .map(|cells| cells.iter().map(|e| expr_value(e, &env, schemas)).collect::<Result<_, _>>())
                .collect::<Result<_, _>>()?;
            let mut cols = Vec::with_capacity(schema.len());
            for (c, ty) in schema.iter().enumerate() {
                let cells: Vec<ValueType> = rows.iter().filter_map(|r| r.get(c).copied()).collect();
                // a column of no row is of its type, as the encoding's empty table is
                cols.push(if cells.is_empty() { ValueType::of(*ty) } else { branches_value("VALUES", *ty, &cells)? });
            }
            cols
        }
        Relation::Union(sides)
        | Relation::Except(sides)
        | Relation::Intersect(sides)
        | Relation::IntersectAll(sides)
        | Relation::ExceptAll(sides) => {
            let (l, r) = (rel_values(&sides[0], outer, schemas)?, rel_values(&sides[1], outer, schemas)?);
            let mut cols = Vec::with_capacity(l.len());
            for (x, y) in l.iter().zip(&r) {
                cols.push(match (*x, *y) {
                    (ValueType::Null, v) | (v, ValueType::Null) => v,
                    (ValueType::Of { ty: a, hidden: ha }, ValueType::Of { ty: b, hidden: hb }) => {
                        // a set operation's branches meet column by column, whatever the IR says
                        if a != b && (temporal(a) || temporal(b)) {
                            return Err(format!("a set operation over a {} and a {} in one column", a.name(), b.name()));
                        }
                        ValueType::Of { ty: if a == b { a } else { Type::Varbinary }, hidden: ha || hb }
                    }
                });
            }
            cols
        }
    })
}

/// A refusal for a temporal value the plan types VARBINARY, where `op` reads its operand by the
/// type the plan states.
fn hidden_temporal(op: &str, v: ValueType) -> Result<(), String> {
    match v {
        ValueType::Of { ty, hidden: true } if temporal(ty) => {
            Err(format!("`{op}` over a {}, which the plan types VARBINARY", ty.name()))
        }
        _ => Ok(()),
    }
}

/// The value of `e` over a row whose columns' values are `row` ([`rel_values`]).
fn expr_value(e: &Expr, row: &[ValueType], schemas: &[Schema]) -> Result<ValueType, String> {
    match e {
        Expr::Column { index, ty } => match row.get(*index as usize) {
            Some(ValueType::Null) => Ok(ValueType::Null),
            Some(v) if *ty == Type::Varbinary => v.stated("a column", *ty),
            // The encoding reads the slot, whatever type the reference states. The frontend states
            // the slot's own; a plan from elsewhere that states a count in another unit over it
            // would pass every test below as that other type.
            Some(ValueType::Of { ty: slot, .. }) if *slot != *ty && (temporal(*slot) || temporal(*ty)) => {
                Err(format!("a column the plan states {} where it is {}", ty.name(), slot.name()))
            }
            _ => Ok(ValueType::of(*ty)),
        },
        Expr::Literal { value, ty } => Ok(if value == "NULL" { ValueType::Null } else { ValueType::of(*ty) }),
        Expr::Cast { ty, operand } => {
            let v = expr_value(operand, row, schemas)?;
            hidden_temporal("CAST", v)?;
            // The frontend writes a crossing into or out of a temporal type as a conversion it
            // names (`q_conv_date_timestamp`), never as a `CAST`, which the encoding reads as the
            // same count in another unit.
            if let ValueType::Of { ty: from, .. } = v {
                if from != *ty && (temporal(from) || temporal(*ty)) {
                    return Err(format!("`CAST` of a {} to {}, which the encoding does not convert", from.name(), ty.name()));
                }
            }
            Ok(if v == ValueType::Null { ValueType::Null } else { ValueType::of(*ty) })
        }
        Expr::Subquery { operator, ty, operand, query } => {
            let cols = rel_values(query, row, schemas)?;
            match operator.as_str() {
                "IN" => {
                    for (o, c) in operand.iter().zip(&cols) {
                        meet("IN", expr_value(o, row, schemas)?, *c)?;
                    }
                    Ok(ValueType::of(*ty))
                }
                "$SCALAR_QUERY" => cols.first().copied().unwrap_or(ValueType::Null).stated("a scalar subquery", *ty),
                _ => Ok(ValueType::of(*ty)),
            }
        }
        Expr::Call { operator, ty, operand } => {
            let op = operator.as_str();
            let vs: Vec<ValueType> = operand.iter().map(|e| expr_value(e, row, schemas)).collect::<Result<_, _>>()?;
            match op {
                // `[cond, then, ..., else]`: the branches are the thens and the else
                "CASE" => {
                    let branches: Vec<ValueType> = vs.iter().skip(1).step_by(2).copied().chain(vs.last().copied()).collect();
                    branches_value(op, *ty, &branches)
                }
                "COALESCE" => branches_value(op, *ty, &vs),
                "NULLIF" if vs.len() == 2 => {
                    meet(op, vs[0], vs[1])?;
                    branches_value(op, *ty, &vs)
                }
                "=" | "<>" | "<" | "<=" | ">" | ">=" | "IS DISTINCT FROM" | "IS NOT DISTINCT FROM" if vs.len() == 2 => {
                    meet(op, vs[0], vs[1])?;
                    Ok(ValueType::of(*ty))
                }
                "IS NULL" | "IS NOT NULL" | "AND" | "OR" | "NOT" | "IS TRUE" | "IS NOT TRUE" => Ok(ValueType::of(*ty)),
                _ => {
                    for v in &vs {
                        hidden_temporal(op, *v)?;
                    }
                    // What the encoder computes as arithmetic: the operators, and the frontend's
                    // functions over INTEGER and REAL ([`numeric_arith`]). Any other `q_arith_*`,
                    // over a date, an interval or an opaque value, is a function it does not
                    // interpret, whose result is of the type the plan states.
                    let arithmetic = matches!(op, "+" | "-" | "*" | "/" | "%") || numeric_arith(op).is_some();
                    if !arithmetic {
                        return Ok(ValueType::of(*ty));
                    }
                    // The frontend names every operation over a temporal operand
                    // (`q_arith_add_date_integer`). Computed as arithmetic, a day would be a number.
                    let temporal_operand = vs.iter().find_map(|v| match v {
                        ValueType::Of { ty, .. } if temporal(*ty) => Some(*ty),
                        _ => None,
                    });
                    if let Some(t) = temporal_operand {
                        return Err(format!("`{op}` over a {}, which the encoding would compute as a number", t.name()));
                    }
                    if *ty == Type::Varbinary {
                        branches_value(op, *ty, &vs)
                    } else {
                        Ok(ValueType::of(*ty))
                    }
                }
            }
        }
    }
}

/// The day an ISO date `Y-M-D` names (a four-digit year, a month and a day of one or two digits),
/// counted from 1970-01-01, in the proleptic Gregorian calendar Postgres uses. `None` for text of
/// any other form, and `Some(None)` for one of this form that names no day, which Postgres refuses:
/// the year 0, which it has not, `2019-02-29` or `2019-13-01`.
fn iso_day(text: &str) -> Option<Option<i64>> {
    let mut parts = text.split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |p: &str, lo: usize, hi: usize| (lo..=hi).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    if parts.next().is_some() || !digits(y, 4, 4) || !digits(m, 1, 2) || !digits(d, 1, 2) {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days_in_month = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if y < 1 || !(1..=12).contains(&m) || d < 1 || d > days_in_month[(m - 1) as usize] {
        return Some(None);
    }
    // days from civil (Howard Hinnant): the year starts in March, so the leap day ends it
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(Some(era * 146_097 + doe - 719_468))
}

/// The name of an uninterpreted symbol for `op` over `operand`'s IR types, with result type `ty`:
/// Postgres resolves a function by its name and argument types, so the symbol carries them.
fn typed_symbol(op: &str, operand: &[Expr], ty: Type) -> String {
    let args: Vec<&str> = operand.iter().map(|e| e.ty().name()).collect();
    format!("{op}({})->{}", args.join(","), ty.name())
}

/// The `N` of the parameter `$N` that a call is the carrier of: `QPN(0)`, as the frontend writes
/// one (`casts::substitute_params`). The filler's type is part of the symbol, so a `QPN` over another
/// is another function.
fn parameter_number(op: &str, operand: &[Expr]) -> Option<u32> {
    let n = op.strip_prefix("QP")?.parse().ok()?;
    let filler = matches!(operand, [Expr::Literal { value, ty: Type::Integer }] if value == "0");
    (filler && n > 0 && op == format!("QP{n}")).then_some(n)
}

/// The least and the greatest of the whole numbers that a parameter of type `ty` to the plan holds
/// whichever of the engine's types it has. The plan does not say which: `INTEGER` is a `smallint`, an
/// `integer` or a `bigint`, and 40000 is a value of two of them; `REAL` is one of those too where
/// the frontend typed the parameter wider than PostgreSQL does, as in `a + 0 = $1 OR $1 = 0.5`
/// (`crate::param_types`).
///
/// Parameters are lowered for PostgreSQL alone, so the ranges are its own, counted from 1970-01-01:
/// a date in days, a timestamp in microseconds. The plan does not say a time's unit, and 0 to 86400
/// are times in seconds and in any finer one.
fn parameter_range(ty: Type) -> Option<(i64, i64)> {
    match ty {
        Type::Integer | Type::Real => Some((i16::MIN.into(), i16::MAX.into())),
        Type::Date => Some((-2_440_588, 2_145_042_905)),
        Type::Time => Some((0, 86_400)),
        Type::Timestamp => Some((-210_866_803_200_000_000, i64::MAX)),
        _ => None,
    }
}

/// Whether `value`, as [`scalar_text`] writes it, is a whole number in [`parameter_range`], where
/// the type has one.
fn parameter_holds(ty: Type, value: &str) -> bool {
    parameter_range(ty).is_none_or(|(least, most)| value.parse().is_ok_and(|v: i64| (least..=most).contains(&v)))
}

/// The engine a dialect's pairs run on, as a message names it.
fn engine_name(dialect: crate::Dialect) -> &'static str {
    dialect.pick(ByDialect { postgres: "PostgreSQL", mysql: "MySQL", sqlite: "SQLite" })
}

/// Whether the engine's text holds the character `c`: no surrogate, which is no character, and in
/// PostgreSQL and in a row of the SQLite dialect no U+0000. See [`Encoder::alphabet`].
fn held(c: u32, dialect: crate::Dialect) -> bool {
    char::from_u32(c).is_some() && (c != 0 || dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: false }))
}

/// The characters of a string constant as cvc5 prints it: between two quotes, a quote written
/// twice, and a backslash and every character outside printable ASCII as its SMT-LIB escape,
/// `\u{d}` to `\u{ddddd}` in hex. `\udddd`, SMT-LIB's other spelling, is read too; a backslash
/// that begins neither is itself, as SMT-LIB has it. `None` for text of another form.
fn string_chars(printed: &str) -> Option<Vec<u32>> {
    let inner: Vec<char> = printed.strip_prefix('"')?.strip_suffix('"')?.chars().collect();
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        match inner[i] {
            '"' if inner.get(i + 1) == Some(&'"') => {
                out.push(u32::from('"'));
                i += 2;
            }
            '"' => return None,
            '\\' => match escape(&inner[i..]) {
                Some((c, n)) => {
                    out.push(c);
                    i += n;
                }
                None => {
                    out.push(u32::from('\\'));
                    i += 1;
                }
            },
            c => {
                out.push(u32::from(c));
                i += 1;
            }
        }
    }
    Some(out)
}

/// The SMT-LIB escape `text` begins with, and how many characters spell it: `\u{d}` to
/// `\u{ddddd}`, of at most U+2FFFF, or `\udddd`.
fn escape(text: &[char]) -> Option<(u32, usize)> {
    let hex = |digits: &[char]| -> Option<u32> {
        let digits: String = digits.iter().collect();
        digits.chars().all(|c| c.is_ascii_hexdigit()).then(|| u32::from_str_radix(&digits, 16).ok()).flatten()
    };
    if text.get(1) != Some(&'u') {
        return None;
    }
    if text.get(2) == Some(&'{') {
        let n = text[3..].iter().position(|c| *c == '}').filter(|n| (1..=5).contains(n))?;
        let c = hex(&text[3..3 + n]).filter(|c| *c <= 0x2FFFF)?;
        return Some((c, n + 4));
    }
    Some((hex(text.get(2..6)?)?, 6))
}

/// A limit as the DDL would declare it, for a note: `a NUMERIC(8,2)`, `a VARCHAR(8)`, `a 16-bit
/// integer`.
fn limit_name(limit: Limit) -> String {
    match limit {
        Limit::Numeric { precision, scale } => format!("a NUMERIC({precision},{scale})"),
        Limit::Length(n) => format!("a VARCHAR({n})"),
        Limit::Bits(bits) => format!("a {bits}-bit integer"),
    }
}

/// A model scalar as text: integers and reals as cvc5 prints them, booleans as `true`/`false`,
/// and a value of an uninterpreted sort by its name. A string is [`Encoder::string_text`]'s.
fn scalar_text(v: &Term) -> String {
    if v.is_integer_value() {
        return v.integer_value().unwrap_or_else(|_| v.to_string());
    }
    if v.is_real_value() {
        return v.real_value().unwrap_or_else(|_| v.to_string());
    }
    if v.is_boolean_value() {
        return v.boolean_value().map(|b| b.to_string()).unwrap_or_else(|_| v.to_string());
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ends of what a parameter of each type holds whichever of PostgreSQL's types it has, and
    /// the value past each.
    #[test]
    fn a_parameter_holds_what_every_type_it_may_have_does() {
        let ends = [
            (Type::Integer, ["-32768", "32767"], ["-32769", "32768"]),
            (Type::Real, ["-32768", "32767"], ["1/2", "32768"]),
            (Type::Date, ["-2440588", "2145042905"], ["-2440589", "2145042906"]),
            (Type::Time, ["0", "86400"], ["-1", "86401"]),
            (Type::Timestamp, ["-210866803200000000", "9223372036854775807"], ["-210866803200000001", "9223372036854775808"]),
        ];
        for (ty, held, not) in ends {
            for (value, holds) in held.map(|v| (v, true)).into_iter().chain(not.map(|v| (v, false))) {
                assert_eq!(parameter_holds(ty, value), holds, "{} {value}", ty.name());
            }
        }
        assert!(parameter_holds(Type::Boolean, "true") && parameter_holds(Type::Varchar, "'it's'"));
    }

    /// A string constant reads back from cvc5's printing of it, character for character: a quote
    /// written twice, an escape in either spelling, and a backslash that begins none.
    #[test]
    fn a_printed_string_reads_back() {
        let chars = |s: &str| {
            string_chars(s).map(|cs| cs.into_iter().map(|c| format!("{c:X}")).collect::<Vec<_>>().join(" "))
        };
        assert_eq!(chars("\"\"").as_deref(), Some(""));
        assert_eq!(chars("\"a\\u{0}\"").as_deref(), Some("61 0"));
        assert_eq!(chars("\"a\"\"b\"").as_deref(), Some("61 22 62"));
        assert_eq!(chars("\"\\u{5c}u{41}\"").as_deref(), Some("5C 75 7B 34 31 7D"));
        assert_eq!(chars("\"\\u{d800}\\u{2ffff}\"").as_deref(), Some("D800 2FFFF"));
        assert_eq!(chars("\"\\u00e9\\ux\"").as_deref(), Some("E9 5C 75 78"));
        // No escape: beyond U+2FFFF, and no digit.
        assert_eq!(chars("\"\\u{30000}\\u{}\"").as_deref(), Some("5C 75 7B 33 30 30 30 30 7D 5C 75 7B 7D"));
        assert_eq!(chars("a"), None);
        assert_eq!(chars("\"a\"b\""), None);
    }

    /// PostgreSQL's text holds no U+0000 and neither does a row of the SQLite dialect, MySQL's
    /// does, and none holds a surrogate.
    #[test]
    fn the_engines_text_holds_no_surrogate_and_postgres_no_u0000() {
        use crate::Dialect::{MySql, Postgres, Sqlite};
        assert!(!held(0, Postgres) && held(0, MySql) && !held(0, Sqlite));
        assert!(held(1, Sqlite) && !held(0xDC00, Sqlite));
        assert!(held(1, Postgres) && held(0xD7FF, Postgres) && held(0xE000, MySql) && held(0x2FFFF, Postgres));
        assert!(!held(0xD800, Postgres) && !held(0xDFFF, MySql));
    }

    #[test]
    fn refusals_spell_like_sqleq_solver() {
        assert_eq!(Failure::from(TranslateError::Correlated).to_string(), "NOTRANS correlated");
        assert_eq!(unsupported("x").to_string(), "NOTRANS unsupported:x");
    }

    #[test]
    fn a_model_summarizes_like_a_fuzz_counterexample() {
        let m = Model {
            tables: vec![
                TableModel { name: "emp".into(), rows: vec![(vec![Some("1".into()), None], 1), (vec![Some("2".into()), Some("'x'".into())], 3)] },
                TableModel { name: "dept".into(), rows: vec![] },
            ],
            left_out: vec![],
        };
        assert_eq!(m.summary(), "emp=[(1,NULL); (2,'x')×3] dept=[]");
    }

    #[test]
    fn strict_functions_are_the_frontends_named_ones() {
        assert!(strict_function("q_conv_date_timestamp"));
        assert!(strict_function("QCAST3"));
        assert!(!strict_function("QCAST"));
        assert!(!strict_function("POWER"));
        assert!(!strict_function("QP1"));
    }

    /// #321: a name is null exactly on a null argument only over the types it is such a function
    /// for. `upper` of a range, `to_char` of a timestamp and `substring` with a pattern are not.
    #[test]
    fn a_strict_name_is_total_only_over_its_own_operand_types() {
        let col = |ty: Type| Expr::Column { index: 0, ty };
        let lit = |value: &str, ty: Type| Expr::Literal { value: value.into(), ty };
        for op in ["UPPER", "LOWER"] {
            assert!(strict_function(op));
            assert!(never_null_on_non_null(op, &[col(Type::Varchar)]), "{op}");
            assert!(!never_null_on_non_null(op, &[col(Type::Varbinary)]), "{op}");
        }
        let format = lit("YYYY", Type::Varchar);
        assert!(never_null_on_non_null("TO_CHAR", &[col(Type::Integer), format.clone()]));
        assert!(never_null_on_non_null("TO_CHAR", &[col(Type::Real), format.clone()]));
        for ty in [Type::Timestamp, Type::Date, Type::Interval, Type::Varbinary] {
            assert!(!never_null_on_non_null("TO_CHAR", &[col(ty), format.clone()]), "{ty:?}");
        }
        let one = lit("1", Type::Integer);
        assert!(never_null_on_non_null("SUBSTRING", &[col(Type::Varchar), one.clone(), one]));
        assert!(!never_null_on_non_null("SUBSTRING", &[col(Type::Varchar), lit("x", Type::Varchar)]));
        // Every other strict name is such a function over whatever it is given.
        assert!(never_null_on_non_null("ABS", &[col(Type::Varbinary)]));
        assert!(never_null_on_non_null("q_cast_varchar_20", &[col(Type::Varbinary)]));
    }

    #[test]
    fn an_iso_date_is_the_day_it_names() {
        assert_eq!(iso_day("1970-01-01"), Some(Some(0)));
        assert_eq!(iso_day("2019-07-27"), Some(Some(18104)));
        assert_eq!(iso_day("2019-7-5"), iso_day("2019-07-05"));
        assert_eq!(iso_day("2000-02-29"), Some(Some(11016)));
        assert_eq!(iso_day("1969-12-31"), Some(Some(-1)));
        assert_eq!(iso_day("0001-01-01"), Some(Some(-719_162)));
        // the ISO form, but no day: Postgres refuses the literal, and the encoding the pair
        for t in ["2019-02-29", "1900-02-29", "2019-13-01", "2019-00-10", "2019-07-32", "0000-01-01", "0000-12-31"] {
            assert_eq!(iso_day(t), Some(None), "{t}");
        }
        // not the ISO form: left to the uninterpreted conversion
        for t in [" 2019-07-27", "2019-07-27 10:00", "19-07-27", "2019/07/27", "today", "infinity", "+2019-07-27"] {
            assert_eq!(iso_day(t), None, "{t}");
        }
    }

    #[test]
    fn a_level_is_every_size_with_one_table_at_k_fewer_rows_first() {
        // what the sizes were when every one was built first: the lexicographic order, then a
        // stable sort by total
        fn built(tables: usize, k: u32) -> Vec<Vec<u32>> {
            let mut out: Vec<Vec<u32>> = vec![Vec::new()];
            for _ in 0..tables {
                out = out.into_iter().flat_map(|v| (0..=k).map(move |x| [v.clone(), vec![x]].concat())).collect();
            }
            out.retain(|v| v.iter().max().copied().unwrap_or(0) == k);
            out.sort_by_key(|v| v.iter().sum::<u32>());
            out
        }
        for tables in 0..=4 {
            for k in 0..=3 {
                assert_eq!(level(tables, k).collect::<Vec<_>>(), built(tables, k), "{tables} tables, level {k}");
            }
        }
        assert_eq!(level(2, 1).collect::<Vec<_>>(), [[0, 1], [1, 0], [1, 1]]);
        // made as they are reached: the first of a level over many tables comes at once
        assert_eq!(level(40, 1).next(), Some([vec![0; 39], vec![1]].concat()));
        assert_eq!(level(40, 3).take(2).count(), 2);
    }

    #[test]
    fn the_frontends_numeric_arithmetic_is_recognised() {
        assert_eq!(numeric_arith("q_arith_div_integer_integer"), Some(("div", false)));
        assert_eq!(numeric_arith("q_arith_add_real_integer"), Some(("add", true)));
        assert_eq!(numeric_arith("q_arith_add_date_integer"), None);
        assert_eq!(numeric_arith("q_conv_date_timestamp"), None);
    }

    #[test]
    fn symbols_carry_their_types() {
        let e = Expr::Column { index: 0, ty: Type::Integer };
        assert_eq!(typed_symbol("POWER", &[e.clone(), e], Type::Real), "POWER(INTEGER,INTEGER)->REAL");
    }

    #[test]
    fn a_scalar_subquery_is_bounded_to_one_row_by_shape() {
        let scan = || Box::new(Relation::Scan(0));
        let count = AggCall { operator: "COUNT".into(), ty: Type::Integer, distinct: false, operand: vec![] };
        let one = || Box::new(Relation::Group { source: scan(), keys: vec![], function: vec![count.clone()] });
        let lit = |v: &str| Expr::Literal { value: v.into(), ty: Type::Integer };
        let col = Expr::Column { index: 0, ty: Type::Integer };
        let sort = |source: Box<Relation>, offset: Option<Expr>, limit: Option<Expr>| Relation::Sort {
            source,
            offset,
            limit,
            keys: vec![],
        };
        // one row by shape: a scalar aggregate, and what copies or trims its rows
        assert!(at_most_one_row(&one()));
        assert!(at_most_one_row(&Relation::Project { source: one(), target: vec![col.clone()] }));
        assert!(at_most_one_row(&Relation::Filter { source: one(), condition: col.clone() }));
        assert!(at_most_one_row(&Relation::Distinct(one())));
        assert!(at_most_one_row(&sort(one(), Some(lit("2")), None)));
        assert!(at_most_one_row(&sort(scan(), None, Some(lit("1")))));
        assert!(at_most_one_row(&sort(scan(), Some(lit("5")), Some(lit("0")))));
        assert!(at_most_one_row(&Relation::Values { schema: vec![Type::Integer], content: vec![vec![lit("1")]] }));
        assert!(at_most_one_row(&Relation::Values { schema: vec![Type::Integer], content: vec![] }));
        // possibly more: a scan, a keyed group, a wider or computed slice, a set operation
        assert!(!at_most_one_row(&scan()));
        assert!(!at_most_one_row(&Relation::Group { source: scan(), keys: vec![col.clone()], function: vec![count.clone()] }));
        assert!(!at_most_one_row(&sort(scan(), None, Some(lit("2")))));
        assert!(!at_most_one_row(&sort(scan(), None, Some(col.clone()))));
        assert!(!at_most_one_row(&sort(scan(), Some(lit("1")), None)));
        assert!(!at_most_one_row(&Relation::Project { source: scan(), target: vec![col] }));
        assert!(!at_most_one_row(&Relation::Union([one(), one()])));
        assert!(!at_most_one_row(&Relation::Values {
            schema: vec![Type::Integer],
            content: vec![vec![lit("1")], vec![lit("2")]]
        }));
    }
}
