// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! An inferred parameter is never narrower than the one Postgres binds.
//!
//! A client that sends `$N` without a type leaves it to Postgres, which types it at its **first
//! use**, in the order it analyses the statement, from the operand it meets there: in
//! `n + 0 = $1 AND $1 > 0`, over a `numeric` `n`, `$1` is a `numeric`, and `$1 > 0` then compares two
//! numerics. Type inference ([`crate::infer`]) does not follow that order: it ranks its evidence by
//! confidence, and it reads no type off an expression, an aggregate or a subquery. So there it
//! types `$1` from the literal, an integer, and a prover that quantifies `qp1` over the integers
//! finds no value strictly between `0` and `1`: QED proved `n + 0 = $1 AND $1 > 0 AND $1 < 1`
//! equivalent to `false` (issue #122).
//!
//! An inferred type that is wider than Postgres's is harmless where every operation reads the
//! parameter as the number it is: `REAL` where Postgres says integer quantifies over more values.
//! The operations that do not are the next section's. A narrower one is not. So a lowered query
//! in which an inferred INTEGER parameter is an operand of an operation that gives all its
//! operands one type (a comparison, `IS [NOT] DISTINCT FROM`, arithmetic, `CASE`, `coalesce` and
//! its kin) next to a `numeric` or float operand, or is cast to one, is refused: if that operand is
//! the parameter's first use, Postgres typed it as a `numeric` or a float. Where an integer use
//! comes first, the integer is right, but the order is not one the frontend follows, so it refuses
//! then too: `$1 < 1 AND n * 2 = $1` is the price.
//!
//! One function reads an untyped parameter as a text rather than at its company's type:
//! `substring(s from $1)` is Postgres's regular-expression form, `substring(text, text)`, since an
//! unknown argument resolves to the string category where a candidate accepts one, and only
//! `substring(s from $1::integer)` is the position form. So an inferred INTEGER parameter that is
//! the position or the length of a `SUBSTRING` is refused as well, whatever its other uses.
//!
//! # The plan has one type for the pair, and Postgres one for each statement
//!
//! The two statements of a pair can meet `$N` first at two different uses, and type it two ways
//! (#583). The plan types it once. So each inferred parameter is asked what classes of number,
//! integer, `numeric` or float, Postgres may type it as ([`company`]): the class the plan gives
//! it, which some use said, and the class of each number beside it in an operation that gives
//! its operands one type. One of two classes is typed by the order of its uses, and
//! [`refuse_order_read`] then refuses what reads the two differently:
//!
//! * **A division.** `n < $1 AND $1 / 2 > a` makes `$1` a `numeric` and `$1 / 2 > a AND n < $1` an
//!   integer, whose `/` truncates: `3 / 2` is `1` in one statement and `1.5` in the other, and the
//!   plan divides numerics in both. A division of such a parameter is refused unless one of its
//!   operands is of another type than an integer whatever the parameter is: a column, or
//!   arithmetic over one. An integer is still one through arithmetic, a `CASE`, `coalesce` and its
//!   kin, `abs`, `sum`, `max` and `min`, so `($1 + 1) / 2` is refused too ([`Under`]).
//! * **A function over the parameter's value.** Postgres has `sqrt` for a `double precision` and for
//!   a `numeric`, and `sqrt(2)` is `1.4142135623730951` as one and `1.414213562373095` as the
//!   other, which `=` tells apart. So a value that is an integer wherever such a parameter is one
//!   is refused as an argument of any function but those that give the same number for an integer
//!   and the equal `numeric` ([`SAME_NUMBER`]).
//! * **A float and another class**, whatever reads it. `0.2 + 0.1` is `0.30000000000000004` as a
//!   float and `0.3` as a `numeric`, and a float compares a `numeric` literal as the float nearest
//!   to it, so there is no operation to single out.
//!
//! And whatever its other uses, **a function over the parameter itself**: an untyped argument of a
//! function with several candidates for numbers is a `double precision`, so `sqrt($1)`, `abs($1)`
//! and `round($1)` type `$1` so where they are its first use, whatever the plan says it is. A
//! parameter inferred as an integer or a `numeric` is refused as an argument of a function, as it
//! stands, unless Postgres has one candidate for the function and it reads an integer there
//! ([`INTEGER_ARGUMENT`]).
//!
//! The plan spells `a::numeric / $1` and `a / $1` alike, a conversion of `a` under the division.
//! Beside a parameter they are two things: the cast makes `$1` a `numeric` wherever it comes, and
//! the bare column an integer. The lowering marks a cast the query wrote
//! ([`crate::types::WRITTEN`]) and the check reads a marked cast at the type it names, and every
//! other conversion as the operand under it ([`promoted`]).
//!
//! # Two Postgres types can be one type to the plan, or none
//!
//! The classes are the plan's, and coarser than Postgres's types (#584). A `real` and a `double
//! precision` are one opaque class; a parameter is a `date` or a `timestamp` for the whole pair,
//! converted where it meets the other; a cast to a float that an inferring catalog made a function
//! has no class. Postgres converts between the two types of each such pair by itself, so both
//! statements run and each reads the parameter as the type it met first: `0.1` as a `real` is
//! above `0.1` as a `double precision`, and `'2024-01-02 12:00'` as a `date` has no time of day.
//! So the check also reads the type of each value beside a parameter as finely as the frontend
//! can tell what Postgres has there ([`Kind`]), and refuses a parameter that meets two of them
//! Postgres converts between and does not read alike ([`two_types`]). Two types it converts
//! between none of, a `timestamp` and an `interval`, are not refused: the statement that typed
//! the parameter as the one fails where it meets the other. And a parameter the query casts is
//! not asked: the cast rewrite refused the pair unless every use of it states the cast's type.
//!
//! Only parameters whose type inference gave are checked. A `declare` line that types `QP<n>` stands
//! for a client that declared the parameter's type, which Postgres takes as given.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::error::{unsupported, Result};
use crate::types::{coarse_class, declared_of, is_opaque, opaque_identity, ty_of, untag, IDENTITY_OPAQUE, WRITTEN};

/// The operations whose operands Postgres resolves to one type, so that an untyped parameter among
/// them takes the type of the others: the comparisons, `IS [NOT] DISTINCT FROM` among them, which
/// Postgres resolves through `=` (#566), the arithmetic operators (integer division and modulo are
/// their own functions), `CASE`, and the calls that take their arguments' common type.
const ONE_TYPE: &[&str] = &[
    "=", "<>", "!=", "<", "<=", ">", ">=", "IS DISTINCT FROM", "IS NOT DISTINCT FROM", "+", "-", "*", "/", "%",
    "CASE", "COALESCE", "NULLIF", "GREATEST", "LEAST",
];

/// Refuse a lowered pair in which a parameter typed by inference as an integer meets a `numeric` or
/// float value it would take its type from at its first use. `inferred` names the `QP<n>` functions
/// whose type inference gave.
pub fn refuse_narrowed(input: &Value, inferred: &BTreeSet<String>) -> Result<()> {
    if inferred.is_empty() {
        return Ok(());
    }
    for q in input["queries"].as_array().into_iter().flatten() {
        walk(q, inferred)?;
    }
    Ok(())
}

fn walk(v: &Value, inferred: &BTreeSet<String>) -> Result<()> {
    match v {
        Value::Object(m) => {
            if let Some(operand) = m.get("operand").and_then(Value::as_array) {
                let op = m.get("operator").and_then(Value::as_str).unwrap_or("");
                if ONE_TYPE.contains(&op) || op.starts_with("q_arith_") {
                    if let Some(p) = operand.iter().find_map(|o| narrow_param(o, inferred)) {
                        if let Some(class) = operand.iter().find_map(wide_class) {
                            return Err(refusal(&p, class));
                        }
                    }
                } else if op == "SUBSTRING" {
                    // The position form only: `lower` refuses every other argument type, and the
                    // parameter here is typed INTEGER. Postgres types it as a text if this is its
                    // first use, and takes the regular-expression form.
                    if let Some(p) = operand.iter().skip(1).find_map(|o| narrow_param(o, inferred)) {
                        return Err(unsupported(format!(
                            "{p}, inferred as an integer, is the position or length of a SUBSTRING: Postgres \
                             types an untyped parameter there as a text, and takes the regular-expression \
                             form of substring"
                        )));
                    }
                } else if op == "CAST" || op.starts_with("q_cast_") {
                    // A coercion into an opaque type is a named cast (`types::cast_into`), and so is a
                    // cast to a qualified or opaque target: each is a `CAST` the IR spells by name.
                    if let Some(p) = operand.first().and_then(|o| narrow_param(o, inferred)) {
                        if let Some(class) = wide_class(v) {
                            return Err(refusal(&p, class));
                        }
                    }
                }
            }
            m.values().try_for_each(|x| walk(x, inferred))
        }
        Value::Array(a) => a.iter().try_for_each(|x| walk(x, inferred)),
        _ => Ok(()),
    }
}

/// The `$N` a node stands for, if it is a parameter inference typed as an integer.
fn narrow_param(v: &Value, inferred: &BTreeSet<String>) -> Option<String> {
    let name = v.get("operator")?.as_str()?;
    let n = name.strip_prefix("QP").filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))?;
    (inferred.contains(name) && ty_of(v) == "INTEGER").then(|| format!("${n}"))
}

/// The class of a value of a `numeric` or float type: one a parameter would take at its first use.
fn wide_class(v: &Value) -> Option<&'static str> {
    match coarse_class(&ty_of(v)) {
        Some("numeric") => Some("numeric"),
        Some("float") => Some("float"),
        _ => None,
    }
}

fn refusal(param: &str, class: &str) -> crate::error::FrontendError {
    unsupported(format!(
        "{param}, inferred as an integer, meets a {class} value: Postgres types an untyped parameter \
         at its first use, which may be this one, as a {class}"
    ))
}

/// What a number of the plan is in a statement where Postgres typed the parameters under it as
/// integers. A number is a value the plan types as an integer, a `numeric` or an opaque type, a
/// float's among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Under {
    /// An integer: one of the plan's, or one the plan converts.
    Integer,
    /// What the plan says it is, whatever the parameters are.
    Fixed,
    /// What the parameter under it is: an integer where Postgres typed that one as an integer.
    Follows,
}

/// The operations that give a value of the type their operands have in common, so that one over
/// integers is an integer: arithmetic, `CASE`, and the calls that take their arguments' common type.
const KEEPS_TYPE: &[&str] = &["+", "-", "*", "/", "%", "CASE", "COALESCE", "GREATEST", "LEAST"];

/// The tests that give their operands one type as a comparison does, beside [`ONE_TYPE`].
const TESTS: &[&str] = &["IN", "NOT IN", "BETWEEN", "NOT BETWEEN"];

/// The functions that give the same number for an integer and for the `numeric` equal to it.
/// Postgres has `ABS` and `MOD` for both; `ROUND`, `CEIL`, `FLOOR`, `TRUNC` and `SIGN` read an
/// integer as a `double precision`, which holds it exactly, as the `numeric` does.
const SAME_NUMBER: &[&str] = &["ABS", "MOD", "ROUND", "CEIL", "CEILING", "FLOOR", "TRUNC", "SIGN"];

/// The functions Postgres has one candidate for, with the positions it reads an integer at: an
/// untyped parameter there is an integer whichever use comes first (`pg_proc`, 17 and 18).
const INTEGER_ARGUMENT: &[(&str, &[usize])] = &[
    ("LEFT", &[1]),
    ("RIGHT", &[1]),
    ("REPEAT", &[1]),
    ("LPAD", &[1]),
    ("RPAD", &[1]),
    ("SUBSTR", &[1, 2]),
    ("CHR", &[0]),
    ("SPLIT_PART", &[2]),
    ("ARRAY_LENGTH", &[1]),
    ("ARRAY_LOWER", &[1]),
    ("ARRAY_UPPER", &[1]),
];

/// Refuse a lowered pair in which a parameter whose type inference gave is read by an operation
/// that computes another value for another of the types Postgres may have given it (#583), or
/// meets two types Postgres converts between and the plan need not tell apart (#584): see the
/// module docs. `inferred` names the `QP<n>` functions whose type inference gave, and `casts`
/// says what the cast rewrite knows of the pair.
pub fn refuse_order_read(input: &Value, inferred: &BTreeSet<String>, casts: &Casts) -> Result<()> {
    if inferred.is_empty() {
        return Ok(());
    }
    let queries = || input["queries"].as_array().into_iter().flatten();
    let mut met = BTreeMap::new();
    queries().for_each(|q| company(q, inferred, &mut met));
    let first_use = "Postgres types an untyped parameter at its first use";
    // A float in one statement and another number in the other: nothing reads the two alike.
    for (name, classes) in &met {
        let other = [INTEGER, NUMERIC].into_iter().find(|c| classes.contains(c));
        if let Some(other) = other.filter(|_| classes.contains(FLOAT)) {
            let p = name.replace("QP", "$");
            return Err(unsupported(format!(
                "{p} meets a float and {other}: {first_use}, as a float where that is beside the float, and a \
                 float is compared and computed with as {other} is not"
            )));
        }
    }
    // Two types Postgres tells apart and converts between by itself, which the plan may type alike:
    // two floats, two of a date and the timestamps, a cast an inferring catalog made a function.
    let mut kinds = BTreeMap::new();
    queries().for_each(|q| kinds_met(q, inferred, casts, &mut kinds));
    // A parameter the query casts is the cast's type in both statements: `casts::rewrite_casts`
    // refused the pair unless every use of it states that type, a cast or not.
    for (name, kinds) in kinds.iter().filter(|(name, _)| !casts.over.contains(*name)) {
        if let Some((one, other)) = two_types(kinds) {
            let p = name.replace("QP", "$");
            return Err(unsupported(format!(
                "{p} meets {one} and {other}: {first_use}, as {one} in a statement where that use comes \
                 first and as {other} where the other does, and it converts between the two where they meet"
            )));
        }
    }
    let typed_two_ways = met.iter().filter(|(_, classes)| classes.len() > 1);
    let two_ways: BTreeSet<&str> = typed_two_ways.map(|(p, _)| p.as_str()).collect();
    queries().try_for_each(|q| order_read(q, inferred, &two_ways))
}

/// What the cast rewrite ([`crate::casts`]) knows of the pair's types and the plan does not say.
#[derive(Default)]
pub struct Casts {
    /// The target of each cast the rewrite made a function, by the function's name (`QCAST<k>`), as
    /// Postgres reads the spelling: the type the result is of.
    pub targets: BTreeMap<String, String>,
    /// The parameters (`QP<n>`) some cast of the pair is over.
    pub over: BTreeSet<String>,
}

/// The type of a value beside a parameter, as finely as the frontend can tell what Postgres types
/// it as: what the parameter is if that use is its first. The plan's own types are coarser. Its
/// floats are one opaque class, a cast an inferring catalog made a function is of no class at all,
/// and a parameter is of one type in every comparison, converted where the other operand is of
/// another (#584).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// One of the integer types. They read a number alike but for the range each holds, and a
    /// value out of range is an error.
    Integer,
    Numeric,
    Real,
    Double,
    /// A float whose width nothing says: the result of a function.
    Float,
    Date,
    Timestamp,
    TimestampTz,
    /// A type the frontend has a name for and knows no conversion of.
    Named(String),
    /// A value whose type nothing names: what an operation the frontend does not know gives.
    Unnamed(String),
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kind::Integer => f.write_str(INTEGER),
            Kind::Numeric => f.write_str(NUMERIC),
            Kind::Real => f.write_str("a real"),
            Kind::Double => f.write_str("a double precision"),
            Kind::Float => f.write_str("a float of a width the plan does not say"),
            Kind::Date => f.write_str("a date"),
            Kind::Timestamp => f.write_str("a timestamp"),
            Kind::TimestampTz => f.write_str("a timestamp with time zone"),
            Kind::Named(t) => write!(f, "a value of type {t}"),
            Kind::Unnamed(op) => write!(f, "a value of a type the plan does not name ({op})"),
        }
    }
}

impl Kind {
    fn is_float(&self) -> bool {
        matches!(self, Kind::Real | Kind::Double | Kind::Float)
    }

    fn is_number(&self) -> bool {
        self.is_float() || matches!(self, Kind::Integer | Kind::Numeric)
    }

    fn is_time(&self) -> bool {
        matches!(self, Kind::Date | Kind::Timestamp | Kind::TimestampTz)
    }
}

/// Two of `kinds` that Postgres converts between by itself and does not read alike, so that a
/// parameter is one of them by the order of its uses and the statement runs whichever it is: two
/// floats, or a float and another number (a float rounds, and a `real` as a `double precision`
/// does not); two of `date`, `timestamp` and `timestamptz` (the one drops the time of day, the
/// other the zone). An integer and a `numeric` are such a pair too, and one whose every operation
/// but a division and a function reads the two alike, which is what the rest of
/// [`refuse_order_read`] refuses. A value of a type nothing names may be of any of these, so it is
/// another type beside each, and beside another such value.
///
/// Two types of two families are no such pair. Postgres converts between none of them, so the
/// statement that types the parameter as the one fails where it meets the other.
fn two_types(kinds: &BTreeSet<Kind>) -> Option<(&Kind, &Kind)> {
    let other_than = |one: &Kind, keep: fn(&Kind) -> bool| kinds.iter().find(|k| *k != one && keep(k));
    if let Some(float) = kinds.iter().find(|k| k.is_float()) {
        if let Some(other) = other_than(float, Kind::is_number) {
            return Some((float, other));
        }
    }
    if let Some(time) = kinds.iter().find(|k| k.is_time()) {
        if let Some(other) = other_than(time, Kind::is_time) {
            return Some((time, other));
        }
    }
    let unnamed = kinds.iter().find(|k| matches!(k, Kind::Unnamed(_)))?;
    let convertible = |k: &Kind| k.is_number() || k.is_time() || matches!(k, Kind::Unnamed(_));
    other_than(unnamed, convertible).map(|other| (other, unnamed))
}

/// The [`Kind`]s each inferred parameter meets, over one query: its own type where the plan has a
/// type of its own for it, and each value beside it in an operation that gives its operands one
/// type, as [`company`] finds them.
fn kinds_met(v: &Value, inferred: &BTreeSet<String>, casts: &Casts, met: &mut BTreeMap<String, BTreeSet<Kind>>) {
    match v {
        Value::Object(m) => {
            if let Some(name) = inferred_param(v, inferred) {
                // An opaque parameter was typed by a use, which is one of those below or none this
                // check reads; its type says no more than that.
                let own = (!is_opaque(&ty_of(v))).then(|| kind_of(v, inferred, casts));
                met.entry(name.to_string()).or_default().extend(own);
            }
            let op = m.get("operator").and_then(Value::as_str).unwrap_or("");
            let operand = m.get("operand").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            // `x = ANY($1)` makes `$1` an array of what `x` is, so two of them are read as two
            // comparisons are.
            let quantified = op.ends_with(" ANY") || op.ends_with(" ALL");
            if ONE_TYPE.contains(&op) || TESTS.contains(&op) || op.starts_with("q_arith_") || quantified {
                for (i, p) in operand.iter().enumerate() {
                    let Some(name) = inferred_param(promoted(p), inferred) else { continue };
                    let others = operand.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| promoted(o));
                    let typed = others.filter(|o| inferred_param(o, inferred).is_none());
                    met.entry(name.to_string()).or_default().extend(typed.map(|o| kind_of(o, inferred, casts)));
                }
            }
            m.values().for_each(|x| kinds_met(x, inferred, casts, met));
        }
        Value::Array(a) => a.iter().for_each(|x| kinds_met(x, inferred, casts, met)),
        _ => {}
    }
}

/// The [`Kind`] of `v`, a value that is no conversion the plan made ([`promoted`]).
fn kind_of(v: &Value, inferred: &BTreeSet<String>, casts: &Casts) -> Kind {
    let ty = ty_of(v);
    let op = v.get("operator").and_then(Value::as_str).unwrap_or("");
    let operand = v.get("operand").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    // `date(x)` is a cast to `date` written as a call, whatever the plan types its result as.
    if op == "DATE" && operand.len() == 1 {
        return Kind::Date;
    }
    match ty.as_str() {
        "INTEGER" => return Kind::Integer,
        "REAL" => return Kind::Numeric,
        "DATE" => return Kind::Date,
        "TIMESTAMP" => return Kind::Timestamp,
        "TIMESTAMPTZ" => return Kind::TimestampTz,
        _ if !is_opaque(&ty) => return Kind::Named(ty),
        _ => {}
    }
    // An opaque value. What names its type: the column's declaration, or the cast it is.
    let named = declared_of(v).or_else(|| casts.targets.get(op).map(String::as_str));
    let named = named.or_else(|| op.strip_prefix("q_cast_").filter(|_| is_written(v) && !op.starts_with("q_cast__")));
    if let Some(name) = named {
        return float_width(name).unwrap_or_else(|| Kind::Named(name.to_string()));
    }
    if wide_class(v) != Some("float") {
        return match coarse_class(&ty).filter(|c| crate::types::known_class(c)) {
            Some(class) => Kind::Named(class.to_string()),
            None => Kind::Unnamed(if v.get("column").is_some() { "a column".to_string() } else { op.to_string() }),
        };
    }
    // A float nothing names. Arithmetic is a `real` over two of them and a `double precision`
    // over anything else, and the smallest, the largest and the sum of a float are of its width.
    let of = || operand.iter().map(promoted).filter(|o| inferred_param(o, inferred).is_none());
    let kinds: BTreeSet<Kind> = of().map(|o| kind_of(o, inferred, casts)).collect();
    let arithmetic = ["+", "-", "*", "/", "%"].contains(&op) || op.starts_with("q_arith_");
    let numbers = !kinds.is_empty() && kinds.iter().all(|k| k.is_number() && *k != Kind::Float);
    match op {
        "AVG" => Kind::Double,
        _ if !arithmetic && !matches!(op, "MIN" | "MAX" | "SUM") => Kind::Float,
        _ if kinds.contains(&Kind::Double) => Kind::Double,
        _ if numbers && kinds.iter().all(|k| *k == Kind::Real) => Kind::Real,
        // A `real` and an integer or a `numeric`: Postgres computes with both as `double precision`.
        _ if numbers && arithmetic => Kind::Double,
        _ => Kind::Float,
    }
}

/// `Real` or `Double` for the name of a float type, as Postgres folds it or a cast is named after
/// it; `None` for any other name.
fn float_width(name: &str) -> Option<Kind> {
    let name = name.to_lowercase().replace('_', " ");
    let (base, precision) = match name.split_once('(') {
        Some((base, rest)) => (base.trim(), rest.trim_end_matches(')').trim().parse::<u32>().ok()),
        None => (name.trim(), None),
    };
    match base {
        "real" | "float4" => Some(Kind::Real),
        "double precision" | "float8" | "double" => Some(Kind::Double),
        // `float(p)` is a `real` up to 24 binary digits, and `float` a `double precision`.
        "float" => Some(if precision.is_some_and(|p| p <= 24) { Kind::Real } else { Kind::Double }),
        _ => None,
    }
}

/// The classes of number a value is of, as [`refuse_order_read`] names them in a refusal.
const INTEGER: &str = "an integer";
const NUMERIC: &str = "a numeric";
const FLOAT: &str = "a float";

/// The classes of number Postgres may type each inferred parameter as, over the two queries: the
/// class the plan gives it, which is what some use of it said, and the class of each number it
/// meets as an operand of an operation that gives its operands one type ([`ONE_TYPE`], [`TESTS`],
/// arithmetic the plan names). Any of those uses may be the first in one of the statements. A
/// parameter of two classes is typed by the order of its uses.
fn company(v: &Value, inferred: &BTreeSet<String>, met: &mut BTreeMap<String, BTreeSet<&'static str>>) {
    match v {
        Value::Object(m) => {
            if let Some(name) = inferred_param(v, inferred) {
                met.entry(name.to_string()).or_default().extend(type_class(v));
            }
            let op = m.get("operator").and_then(Value::as_str).unwrap_or("");
            let operand = m.get("operand").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            if ONE_TYPE.contains(&op) || TESTS.contains(&op) || op.starts_with("q_arith_") {
                for (i, p) in operand.iter().enumerate() {
                    let Some(name) = inferred_param(promoted(p), inferred) else { continue };
                    let others = operand.iter().enumerate().filter(|(j, _)| *j != i);
                    let classes = others.filter_map(|(_, o)| number_class(o, inferred));
                    met.entry(name.to_string()).or_default().extend(classes);
                }
            }
            m.values().for_each(|x| company(x, inferred, met));
        }
        Value::Array(a) => a.iter().for_each(|x| company(x, inferred, met)),
        _ => {}
    }
}

/// The class of the number `v` is to Postgres, where the query has it: under the conversions the
/// plan made of it ([`promoted`]), so the integer `a` in `a / $1`, which the plan divides as a
/// `numeric`, and the `numeric` in `a::numeric / $1`. `None` for a value that is no number, and for
/// an inferred parameter, which types nothing.
fn number_class(v: &Value, inferred: &BTreeSet<String>) -> Option<&'static str> {
    let bare = promoted(v);
    if inferred_param(bare, inferred).is_some() {
        return None;
    }
    type_class(bare).or_else(|| type_class(v))
}

/// The class of number the plan types `v` as: `None` for a value of an opaque type that names no
/// float, which may be no number.
fn type_class(v: &Value) -> Option<&'static str> {
    match (ty_of(v).as_str(), wide_class(v)) {
        ("INTEGER", _) => Some(INTEGER),
        (_, Some("numeric")) => Some(NUMERIC),
        (_, Some("float")) => Some(FLOAT),
        _ => None,
    }
}

/// `v` under the conversions the plan made of it and the query did not write
/// ([`crate::types::WRITTEN`]): what the query has there. A conversion that lost its mark is read
/// as the plan's, and its operand as what Postgres typed the parameter beside it from, which is
/// the reading that finds more classes.
fn promoted(v: &Value) -> &Value {
    let op = v.get("operator").and_then(Value::as_str).unwrap_or("");
    match v.get("operand").and_then(Value::as_array).map(Vec::as_slice) {
        Some([inner]) if is_conversion(op) && !is_written(v) => promoted(inner),
        _ => v,
    }
}

/// Whether `v` is a conversion the query wrote: a value of the type it names, whatever is under it.
fn is_written(v: &Value) -> bool {
    v.get(WRITTEN).and_then(Value::as_bool) == Some(true)
}

/// Whether the plan types `v` as an integer, a `numeric` or an opaque type.
fn is_number(v: &Value) -> bool {
    let ty = ty_of(v);
    ty == "INTEGER" || wide_class(v).is_some() || is_opaque(&ty)
}

/// Whether `op` is a conversion the plan spells between two types ([`crate::types`]).
fn is_conversion(op: &str) -> bool {
    op == "CAST" || op.starts_with("q_cast_") || op.starts_with("q_conv_")
}

/// The name of the parameter `v` is, if it is one whose type inference gave.
fn inferred_param<'a>(v: &'a Value, inferred: &BTreeSet<String>) -> Option<&'a str> {
    let name = v.get("operator")?.as_str()?;
    (param_number(v).is_some() && inferred.contains(name)).then_some(name)
}

fn order_read(v: &Value, inferred: &BTreeSet<String>, two_ways: &BTreeSet<&str>) -> Result<()> {
    match v {
        Value::Object(m) => {
            if let (Some(op), Some(operand)) =
                (m.get("operator").and_then(Value::as_str), m.get("operand").and_then(Value::as_array))
            {
                if param_number(v).is_none() {
                    read_by(op, operand, inferred, two_ways)?;
                }
            }
            m.values().try_for_each(|x| order_read(x, inferred, two_ways))
        }
        Value::Array(a) => a.iter().try_for_each(|x| order_read(x, inferred, two_ways)),
        _ => Ok(()),
    }
}

/// The refusals of [`refuse_order_read`] for one operation `op` over `operand`.
fn read_by(op: &str, operand: &[Value], inferred: &BTreeSet<String>, two_ways: &BTreeSet<&str>) -> Result<()> {
    let under: Vec<Option<Under>> = operand.iter().map(|o| under(o, two_ways)).collect();
    // The parameter under the first operand that is an integer where its parameter is.
    let follows = || {
        let found = operand.iter().zip(&under).find(|(_, u)| **u == Some(Under::Follows));
        found.and_then(|(o, _)| param_under(o, two_ways))
    };
    let first_use = "Postgres types an untyped parameter at its first use";
    if is_division(op) {
        // An integer division where every operand is an integer, which each of these may be.
        let integers = under.iter().all(|u| matches!(u, Some(Under::Integer | Under::Follows)));
        return match follows().filter(|_| integers) {
            Some(p) => Err(unsupported(format!(
                "{p} is divided, and no operand of the division is of another type than an integer whatever \
                 {p} is: {first_use}, as an integer where that is beside one, and an integer division truncates"
            ))),
            None => Ok(()),
        };
    }
    if not_a_call(op) {
        return Ok(());
    }
    if !SAME_NUMBER.contains(&op) {
        if let Some(p) = follows() {
            return Err(unsupported(format!(
                "{p} is under an argument of {op}, and is an integer or not by the order of its uses: \
                 {first_use}, and {op} of an integer need not be {op} of the equal number of another type"
            )));
        }
    }
    // The parameter as it stands, an argument: this may be its first use.
    let integer_at = INTEGER_ARGUMENT.iter().find(|(name, _)| *name == op).map_or(&[][..], |(_, at)| *at);
    for (i, o) in operand.iter().enumerate() {
        let Some(n) = param_number(o).filter(|_| inferred_param(o, inferred).is_some()) else {
            continue;
        };
        let class = match type_class(o) {
            Some(INTEGER) if !integer_at.contains(&i) => INTEGER,
            Some(NUMERIC) => NUMERIC,
            _ => continue,
        };
        return Err(unsupported(format!(
            "${n}, inferred as {class}, is an argument of {op}: {first_use}, which may be this one, as {op} \
             reads an untyped argument"
        )));
    }
    Ok(())
}

/// Whether `op` divides: the operator, or the function a division of two integers, of two numerics
/// or of an opaque value is ([`crate::types`]).
fn is_division(op: &str) -> bool {
    op == "/" || op.starts_with("q_arith_div_")
}

/// Whether `op` is no function called by its name: a comparison, arithmetic, a choice among its
/// operands, a conversion, a row or an array of them, an aggregate. Each computes the same thing
/// over an integer and over the number of another type equal to it, a division aside
/// ([`is_division`]), and types an untyped operand from the others, as [`refuse_narrowed`] reads
/// it, or not at all: Postgres has no one `sum` or `avg` of an untyped argument, `max` and `min`
/// of one are a `text`'s, which no number is compared with, and `count` types nothing.
fn not_a_call(op: &str) -> bool {
    const AGGREGATES: &[&str] = &["SUM", "MAX", "MIN", "AVG", "COUNT"];
    const NAMED: &[&str] = &["q_arith_", "q_row_", "q_array_", "q_exact_", "QCAST", "DISTINCT_ON#"];
    ONE_TYPE.contains(&op)
        || TESTS.contains(&op)
        || AGGREGATES.contains(&op)
        || matches!(op, "IS NULL" | "IS NOT NULL")
        || is_conversion(op)
        || op.ends_with(" ANY")
        || op.ends_with(" ALL")
        || NAMED.iter().any(|p| op.starts_with(p))
}

/// [`Under`] of `v`, or `None` if `v` is no number. `two_ways` names the parameters the order of
/// their uses types ([`company`]): every other is what the plan says in both statements.
fn under(v: &Value, two_ways: &BTreeSet<&str>) -> Option<Under> {
    if ty_of(v) == "INTEGER" {
        return Some(Under::Integer);
    }
    if !is_number(v) {
        return None;
    }
    let op = v.get("operator").and_then(Value::as_str).unwrap_or("");
    if param_number(v).is_some() {
        return Some(if two_ways.contains(op) { Under::Follows } else { Under::Fixed });
    }
    let operand = v.get("operand").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let of = |o: Option<&Value>| o.and_then(|o| under(o, two_ways));
    // A conversion the plan made, of an integer or of a value that may be one: the integer, in
    // the statement that has one. One the query wrote is of the type it names in both.
    if is_conversion(op) {
        return Some(match of(operand.first()) {
            Some(u @ (Under::Integer | Under::Follows)) if !is_written(v) => u,
            _ => Under::Fixed,
        });
    }
    if v.get("column").is_some() || param_under(v, two_ways).is_none() {
        return Some(Under::Fixed);
    }
    let fixed = operand.iter().any(|o| under(o, two_ways) == Some(Under::Fixed));
    Some(match op {
        _ if KEEPS_TYPE.contains(&op) || op.starts_with("q_arith_") => {
            if fixed {
                Under::Fixed
            } else {
                Under::Follows
            }
        }
        // The first argument's type, and the one argument's.
        "NULLIF" | "ABS" | "SUM" | "MAX" | "MIN" => match of(operand.first()) {
            Some(Under::Fixed) => Under::Fixed,
            _ => Under::Follows,
        },
        "AVG" => Under::Fixed,
        // A call, a subquery: not known to be of the plan's type where the parameter is not.
        _ => Under::Follows,
    })
}

/// The number of the parameter `v` is, if it is one.
fn param_number(v: &Value) -> Option<&str> {
    v.get("operator")?.as_str()?.strip_prefix("QP").filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// The `$N` of a parameter of `two_ways` under `v`.
fn param_under(v: &Value, two_ways: &BTreeSet<&str>) -> Option<String> {
    match v {
        Value::Object(m) => {
            let name = m.get("operator").and_then(Value::as_str).unwrap_or("");
            match param_number(v) {
                Some(n) if two_ways.contains(name) => Some(format!("${n}")),
                _ => m.values().find_map(|x| param_under(x, two_ways)),
            }
        }
        Value::Array(a) => a.iter().find_map(|x| param_under(x, two_ways)),
        _ => None,
    }
}

/// The comparisons that decide a value's type from the column it meets, and that `sqleq-solver`
/// reads as identity when both operands' `=` is: an untyped parameter here takes the column's type.
const EQUALITIES: &[&str] = &["=", "<>", "IS DISTINCT FROM", "IS NOT DISTINCT FROM"];

/// The parameters whose `=` is identity: those a lowered pair compares with columns of one opaque
/// type whose `=` is identity, and with no other column. Read on the queries as lowered, before
/// [`crate::types::rename_emitted_types`] erases the declared type a column's type carries.
///
/// Type inference merges every opaque type into one, so a parameter compared with a `uuid` column
/// is declared plain VARBINARY, an opaque value whose `=` `sqleq-solver` does not take to be
/// identity, and `fact.version = $1` against `version.id = $1` is compared through a key that no
/// substitution can see through. But Postgres reads an untyped parameter compared with a column at
/// that column's type, and a second use at a type with no `=` against it is an error, which no
/// running query has. So a parameter that every column comparison sets against a column of the same
/// type, one whose `=` is identity ([`opaque_identity`], the rule the catalog vouches for columns
/// by: a `uuid`, a `bytea`), holds a value of that type, and its `=` is identity too. One
/// comparison with a column of another type, or of one whose `=` is not identity (`jsonb`, a float,
/// an unvouched opaque), leaves the parameter out. The two queries are read together, as inference
/// reads them, since one `$N` is one value in both.
pub fn identity_params(input: &Value) -> BTreeSet<String> {
    let mut met: BTreeMap<String, Option<String>> = BTreeMap::new();
    for q in input["queries"].as_array().into_iter().flatten() {
        meet(q, &mut met);
    }
    met.into_iter().filter_map(|(p, ty)| ty.map(|_| p)).collect()
}

/// Records, per parameter, the declared type of every column a comparison sets it against: `None`
/// once two disagree or one is not an opaque type whose `=` is identity.
fn meet(v: &Value, met: &mut BTreeMap<String, Option<String>>) {
    match v {
        Value::Object(m) => {
            let op = m.get("operator").and_then(Value::as_str).unwrap_or("");
            if let Some([a, b]) = m.get("operand").and_then(Value::as_array).map(Vec::as_slice) {
                if EQUALITIES.contains(&op) {
                    for (p, c) in [(a, b), (b, a)] {
                        if let (Some(name), true) = (carrier(p), c.get("column").is_some()) {
                            let ty = identity_type(c);
                            let seen = met.entry(name).or_insert_with(|| ty.clone());
                            if *seen != ty {
                                *seen = None;
                            }
                        }
                    }
                }
            }
            m.values().for_each(|x| meet(x, met));
        }
        Value::Array(a) => a.iter().for_each(|x| meet(x, met)),
        _ => {}
    }
}

/// The `QP<n>` a node is, if it is a bare parameter carrier of an opaque type.
fn carrier(v: &Value) -> Option<String> {
    let name = v.get("operator")?.as_str()?;
    let n = name.strip_prefix("QP")?;
    let opaque = ty_of(v).starts_with("VARBINARY");
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && opaque).then(|| name.to_string())
}

/// The declared type of a column node whose type is the opaque one with an identity `=`, as the
/// catalog vouches for a column ([`IDENTITY_OPAQUE`] carrying a type [`opaque_identity`] lists).
fn identity_type(column: &Value) -> Option<String> {
    let raw = column.get("type")?.as_str()?;
    let (_, declared) = raw.split_once('@')?;
    (untag(raw) == IDENTITY_OPAQUE && opaque_identity(declared)).then(|| declared.to_string())
}
