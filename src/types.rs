// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Type mapping and coercion helpers.
//!
//! The prover's `DataType` is one of INTEGER / REAL / BOOLEAN / VARCHAR or a `Custom(name)` (e.g.
//! VARBINARY, geometry types). We render types as the uppercase strings the prover deserializes.
//!
//! # Temporal types
//!
//! DATE, TIME, TIMESTAMP, TIMESTAMPTZ and INTERVAL are kept apart. A DATE is a count of days, a
//! TIMESTAMP a count of microseconds, and reading both as one integer is what let `ts < d + 1` prove
//! equivalent to `ts <= d`: over integers `x < y + 1` is `x <= y`, but `d + 1` is the next *day*.
//!
//! The rule that keeps this sound: a comparison of two values of the same temporal type stays
//! native, and every *operation* on a temporal value is an uninterpreted function.
//!
//! Comparisons are exact. The values of one temporal type, `-infinity` and `infinity` included, form
//! a bounded total order, so they embed order-preservingly into the integers a prover reads them as.
//! For INTERVAL that order is one of classes, not of values: Postgres compares two intervals after
//! normalizing a month to 30 days and a day to 24 hours, so `'1 day' = '24 hours'` holds of two
//! values that print differently, and an operation that tells them apart is [`crate::equality`]'s.
//!
//! Arithmetic is not exact on those integers, because of the infinities: Postgres leaves `infinity`
//! unchanged under `date + integer`, so `'infinity'::date + 1 = 'infinity'`, and it raises an error
//! for `infinity - date`. Read as integer addition, `d + 1 > d` would hold for every `d` and it does
//! not; nor does `d >= $1 AND d < $1 + 1` mean `d = $1`. So `date ± integer`, `date - date` and all
//! interval arithmetic are [`make_arith`]'s `q_arith_*` functions, and every crossing between two
//! types -- an implicit promotion, an explicit cast, a literal cast -- is a [`convert`] call. Each is
//! an uninterpreted function named after its operands' types: a prover that knows nothing about it
//! can only fail to prove through it, and one that knows its Postgres meaning, infinities included,
//! can interpret the name.
//!
//! # Types a prover's arithmetic or equality would misread
//!
//! A type is mapped onto an IR type only where the IR type's operations are Postgres's. Both provers
//! read REAL as exact rational arithmetic and every type's `=` as equality, so:
//!
//! * `numeric` is REAL: its `+`, `-` and `*` are exact on finite values (it also has `NaN` and
//!   `±Infinity`, where `x * 0` is not `0`: `docs/SOUNDNESS.md`). Its division rounds to a finite scale
//!   (`1 / 3.0 * 3.0` is `0.99…990`), so `/` over REAL is the uninterpreted `q_arith_div_real_real`
//!   ([`make_arith`]). REAL carries no scale, so an operation that shows it -- a cast to text, or a
//!   division, whose scale follows its operands' -- is [`crate::equality`]'s.
//! * `real`, `double precision` and the other floats are opaque (VARBINARY, named `VARBINARY:float`
//!   inside the frontend: [`COARSE_OPAQUE`]): float addition is not associative, and arithmetic over
//!   any opaque operand is an uninterpreted `q_arith_*` function.
//! * `citext` and the blank-padded `char(n)` are [`UNFAITHFUL`]: their `=` ignores case or trailing
//!   spaces, so two values it calls equal can still be told apart, and a value of either is refused
//!   wherever it reaches the plan ([`refuse_unfaithful`]). So are `box`, `circle`, `lseg` and
//!   `line`, whose `=` compares within a tolerance and is not transitive.
//! * Integer types are matched by name, so `int4range` and `point` are not integers. Nor is `oid`:
//!   it is unsigned, and an integer beside it is read as an `oid`, so a negative one wraps
//!   (`(-1)::oid` is `4294967295`, and `o > -1` holds for no `o`). It is opaque with an identity
//!   `=` ([`Scalar::Oid`]), and a cast to or from it is a named conversion, never the identity.
//! * A type no reader names keeps its own name (`numrange`), or is VARBINARY under raw DDL, and so
//!   is the result of a function nobody declared. Its `=` is not taken to be identity
//!   ([`coarse_class`]) unless it is on the [`opaque_identity`] list; a domain is its base type
//!   ([`crate::catalog::Domains`]).
//!
//! A string literal compared with, or combined with, a value of another type is read at that type,
//! as Postgres resolves an untyped literal: `a = '01'` over an INTEGER `a` compares with `1`
//! ([`coerce_cmp`]). Casting the column to text instead would compare `'1'` with `'01'` as strings.
//!
//! # Constants
//!
//! A constant is a nullary operator whose name is its value: the provers parse the name by the
//! node's type. Where that reading would say more than the value, the constant is spelled otherwise:
//!
//! * The nullary `NULL` is SQL NULL. Both provers check the name before the type -- QED for any
//!   spelling that lowercases to `null`, `sqleq-solver` for `NULL` -- so no string literal is a
//!   nullary node with that text: [`string_literal`] spells it as a concatenation.
//! * QED parses a REAL constant as an `f32`, and builds its value from the `f32`'s numerator and
//!   denominator as `i32`s. A decimal that is not exactly such an `f32` would be rounded, or would
//!   panic the prover, so [`number_literal`] emits only the exact ones as constants.
//! * QED evaluates a `CAST` over a constant by parsing the constant's text as the target type, so
//!   `CAST('0.1' AS REAL)` is the same rounded `f32`, and `CAST(c AS VARCHAR)` is the text `c` is
//!   spelled with. So a numeric constant is spelled the way Postgres prints it, and [`cast_to`] and
//!   [`lower_cast`] give a string constant QED would misread as a REAL an uninterpreted conversion
//!   instead.

use serde_json::{json, Value};
use sqlparser::ast::DataType;

use crate::ByDialect;
use crate::error::{unsupported, Result};

/// The temporal types this module keeps apart, as the type strings the rest of the frontend uses.
pub const TEMPORAL: &[&str] = &["DATE", "TIME", "TIMESTAMP", "TIMESTAMPTZ", "INTERVAL"];

/// Whether `t` is one of the [`TEMPORAL`] types.
pub fn is_temporal(t: &str) -> bool {
    TEMPORAL.contains(&t)
}

/// The prefix of an opaque type whose `=` is not identity: `VARBINARY:float` is VARBINARY to the
/// provers, and to the frontend a value of a type whose `=` calls two values equal that a function
/// can still tell apart ([`crate::equality`]). The part after the colon names what the value may be,
/// as [`coarse_class`] returns it: `float`, `numeric`, `interval`, `jsonb`, one of those with `[]`,
/// or the class of a value whose type the frontend does not know ([`UNKNOWN_CLASS`], or a type's own
/// name).
pub const COARSE_OPAQUE: &str = "VARBINARY:";

/// The frontend's name for an opaque value whose `=` is known to be identity: a column of a type on
/// the [`opaque_identity`] list (`bytea`, `uuid`, `int[]`) or of one with no `=` at all
/// ([`NO_EQUALITY`]), a cast to one, an array built of values whose `=` is identity, and the calls
/// `crate::equality::call_type` knows to return one. VARBINARY to the provers, as a
/// [`COARSE_OPAQUE`] name is.
///
/// Plain VARBINARY is the other kind: a value of a type the frontend does not know, such as the
/// result of a function nobody declared or a column of a type no reader names. Its `=` is not taken
/// to be identity ([`coarse_class`]), because identity is what has to be established: `round(i, 1)`
/// is a `numeric` and `sqrt(i)` a float, and nothing in the IR says so.
pub const IDENTITY_OPAQUE: &str = "VARBINARY=";

/// The class [`coarse_class`] gives plain VARBINARY, a value of a type the frontend does not know.
pub const UNKNOWN_CLASS: &str = "opaque";

/// The types whose `=` the IR's own reading of them makes identity, as Postgres's is: the integers,
/// text under a deterministic collation, `boolean`, and the temporal types but INTERVAL.
const IDENTITY_TYPES: [&str; 7] = ["INTEGER", "VARCHAR", "BOOLEAN", "DATE", "TIME", "TIMESTAMP", "TIMESTAMPTZ"];

/// The core types Postgres gives no `=` at all, so that no two of their values are ever one class:
/// `DISTINCT`, `GROUP BY`, `UNION`, `IN` and a join over one fail (checked on Postgres 17), as does
/// an array of one's `=`. Reading a value of one as itself, as the IR does, is faithful. Upper-cased,
/// as a declared `CREATE TABLE` keeps their names.
const NO_EQUALITY: [&str; 4] = ["JSON", "XML", "POINT", "POLYGON"];

/// Whether the type name `name`, or the element type of an array named so, is one of the
/// [`NO_EQUALITY`] types.
fn no_equality(name: &str) -> bool {
    let canon = name.replace(['"', '`'], "").to_uppercase();
    let elem = canon.split('[').next().unwrap_or(&canon).trim();
    let elem = elem.strip_suffix(" ARRAY").unwrap_or(elem).trim();
    NO_EQUALITY.contains(&elem)
}

/// Whether the frontend knows `t`'s `=` to be identity: one of the IR's [`IDENTITY_TYPES`], an
/// [`IDENTITY_OPAQUE`] value, or a type that keeps its own name and is on the [`opaque_identity`]
/// list (`uuid` in a declared `CREATE TABLE`) or has no `=` ([`NO_EQUALITY`]).
pub fn is_identity(t: &str) -> bool {
    let t = untag(t);
    IDENTITY_TYPES.contains(&t) || t == IDENTITY_OPAQUE || (!is_opaque(t) && (opaque_identity(t) || no_equality(t)))
}

/// What a value of type `t` is, among the types whose `=` is not known to be identity: `numeric` for
/// REAL, `interval`, `jsonb`, the class a [`COARSE_OPAQUE`] name carries, [`UNKNOWN_CLASS`] for plain
/// VARBINARY, and its own name for a type the frontend does not know (`NUMRANGE`, an extension's
/// type). `None` for a type whose `=` is identity ([`is_identity`]).
///
/// An allowlist, so that identity is the case to establish and not the default: a wrong `None` lets
/// [`crate::equality`] pass an operation that tells two equal values apart, and a wrong class only
/// costs proofs. Also `None` for an [`UNFAITHFUL`] type, whose `=` is not identity either, but which
/// is refused wherever it reaches a plan ([`refuse_unfaithful`], which runs first).
pub fn coarse_class(t: &str) -> Option<&str> {
    let t = untag(t);
    match t {
        "REAL" => Some("numeric"),
        "INTERVAL" => Some("interval"),
        "JSONB" => Some("jsonb"),
        "VARBINARY" => Some(UNKNOWN_CLASS),
        _ if is_identity(t) || UNFAITHFUL.iter().any(|(n, _)| *n == t) => None,
        _ => Some(t.strip_prefix(COARSE_OPAQUE).unwrap_or(t)),
    }
}

/// Whether `class`, as [`coarse_class`] returns it, is one the frontend knows the operations of:
/// `numeric`, `float`, `interval` or `jsonb`, or an array of one. The others are values of types it
/// does not know, of which it knows only that `=` is an equivalence relation.
pub fn known_class(class: &str) -> bool {
    matches!(class.trim_end_matches("[]"), "numeric" | "float" | "interval" | "jsonb")
}

/// Whether `t` is VARBINARY to the provers: VARBINARY itself, [`IDENTITY_OPAQUE`] or a
/// [`COARSE_OPAQUE`] name.
pub fn is_opaque(t: &str) -> bool {
    let t = untag(t);
    t == "VARBINARY" || t == IDENTITY_OPAQUE || t.starts_with(COARSE_OPAQUE)
}

/// `t` as a part of a function's name (`q_arith_add_varbinary_integer`): an [`IDENTITY_OPAQUE`] or a
/// [`COARSE_OPAQUE`] name is VARBINARY there as everywhere the provers look, so it names the same
/// function it always did.
pub fn name_part(t: &str) -> &str {
    let t = untag(t);
    if is_opaque(t) {
        "VARBINARY"
    } else {
        t
    }
}

/// The opaque type a type name maps to: a [`COARSE_OPAQUE`] name for a float, for `jsonb`, and for an
/// array of `numeric`, of a float, of `interval` or of `jsonb`, whose `=` compares the elements with
/// theirs; [`IDENTITY_OPAQUE`] for a type on the [`opaque_identity`] list, or one with no `=`
/// ([`NO_EQUALITY`]); VARBINARY, whose `=` is not known, for any other. Upper or lower case, with or
/// without a typmod.
pub fn opaque_name(name: &str) -> &'static str {
    let up = name.replace(['"', '`'], "").to_uppercase();
    let up = up.trim();
    let element = if let Some(i) = up.find('[') {
        Some(&up[..i])
    } else if let Some(rest) = up.strip_prefix("ARRAY<").or_else(|| up.strip_prefix("ARRAY(")) {
        Some(rest.trim_end_matches(['>', ')']))
    } else {
        up.find(" ARRAY").map(|i| &up[..i])
    };
    let class = |t: &str| -> Option<&'static str> {
        let t = t.trim();
        if t == "JSONB" {
            return Some("jsonb");
        }
        if temporal_class(t) == Some(Some("INTERVAL")) {
            return Some("interval");
        }
        match scalar_class(t) {
            Some(Scalar::Numeric) => Some("numeric"),
            Some(Scalar::Float) => Some("float"),
            _ => None,
        }
    };
    match element {
        Some(e) => match class(e) {
            Some("numeric") => "VARBINARY:numeric[]",
            Some("float") => "VARBINARY:float[]",
            Some("interval") => "VARBINARY:interval[]",
            Some("jsonb") => "VARBINARY:jsonb[]",
            _ if opaque_identity(name) || no_equality(name) => IDENTITY_OPAQUE,
            _ => "VARBINARY",
        },
        None => match class(up) {
            Some("float") => "VARBINARY:float",
            Some("jsonb") => "VARBINARY:jsonb",
            _ if opaque_identity(name) || no_equality(name) => IDENTITY_OPAQUE,
            _ => "VARBINARY",
        },
    }
}

/// The spelling a type leaves the frontend with. Four differ: TIMESTAMPTZ is emitted as TIMESTAMP,
/// and an [`UNFAITHFUL`] type, an [`IDENTITY_OPAQUE`] one and a [`COARSE_OPAQUE`] one as VARBINARY.
///
/// QED reads DATE, TIME and TIMESTAMP as its integer sort, which keeps their order and their
/// arithmetic, and any other name as an uninterpreted sort with equality only. A TIMESTAMPTZ is an
/// instant in microseconds, so the integer sort is exact for it too, and emitting it under a name QED
/// does not know would cost every range predicate over one. The two types still never meet in the
/// IR: every crossing between them is a conversion named `q_conv_timestamp_timestamptz` or the
/// reverse, so the time zone that separates them lives in that name, not in the type annotation.
pub fn emitted_type_name(t: &str) -> &str {
    let t = untag(t);
    if t == "TIMESTAMPTZ" {
        "TIMESTAMP"
    } else if is_opaque(t) {
        "VARBINARY"
    } else if UNFAITHFUL.iter().any(|(n, _)| *n == t) {
        // A schema's column that no query reads, or a value in a pair whose two plans are one
        // ([`refuse_unfaithful`]): opaque, under the name both provers accept for that.
        "VARBINARY"
    } else {
        t
    }
}

/// Apply [`emitted_type_name`] to every type position of an emitted input: each expression's
/// `type`, each schema's `types`, each `VALUES` block's `schema` and the type in each `sort`
/// collation entry (`[position, type, direction]`). Literals are left alone.
pub fn rename_emitted_types(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match (k.as_str(), &mut *x) {
                    ("type", Value::String(s)) => *s = emitted_type_name(s).to_string(),
                    ("collation", Value::Array(entries)) => {
                        for e in entries.iter_mut() {
                            if let Some(Value::String(s)) = e.get_mut(1) {
                                *s = emitted_type_name(s).to_string();
                            }
                        }
                    }
                    ("types" | "schema", Value::Array(a)) if a.iter().all(Value::is_string) => {
                        for t in a.iter_mut() {
                            if let Value::String(s) = t {
                                *s = emitted_type_name(s).to_string();
                            }
                        }
                    }
                    _ => rename_emitted_types(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(rename_emitted_types),
        _ => {}
    }
}

/// Classify an upper-cased type spelling as one of the [`TEMPORAL`] types.
///
/// `Some(None)` is a temporal type we do not model: `TIME WITH TIME ZONE` carries an offset that
/// makes it neither a TIME nor a TIMESTAMP, and it stays opaque (VARBINARY). `None` means the name
/// is not temporal at all. A precision qualifier (`TIMESTAMP(3)`) does not change the class; the
/// callers that care about it, the casts, read it off the spelling themselves.
pub fn temporal_class(upper: &str) -> Option<Option<&'static str>> {
    let s = upper.trim();
    let tz = s.contains("WITH TIME ZONE");
    if s == "DATE" {
        Some(Some("DATE"))
    } else if s.starts_with("TIMESTAMPTZ") || (s.starts_with("TIMESTAMP") && tz) {
        Some(Some("TIMESTAMPTZ"))
    } else if s.starts_with("TIMESTAMP") || s == "DATETIME" || s.starts_with("DATETIME(")
        || s == "SMALLDATETIME"
    {
        Some(Some("TIMESTAMP"))
    } else if s.starts_with("TIMETZ") || (s.starts_with("TIME") && tz) {
        Some(None)
    } else if s == "TIME" || s.starts_with("TIME(") || s.starts_with("TIME WITHOUT") {
        Some(Some("TIME"))
    } else if s.starts_with("INTERVAL") {
        Some(Some("INTERVAL"))
    } else {
        None
    }
}

/// The sqlparser `DataType` a temporal type string names, for the casts the frontend inserts itself
/// (the assignment casts of an `UPDATE`). `None` for anything else.
pub fn temporal_data_type(t: &str) -> Option<DataType> {
    use sqlparser::ast::TimezoneInfo;
    Some(match t {
        "DATE" => DataType::Date,
        "TIME" => DataType::Time(None, TimezoneInfo::None),
        "TIMESTAMP" => DataType::Timestamp(None, TimezoneInfo::None),
        "TIMESTAMPTZ" => DataType::Timestamp(None, TimezoneInfo::WithTimeZone),
        "INTERVAL" => DataType::Interval { fields: None, precision: None },
        _ => return None,
    })
}

/// The scalar classes a type name can be read as, by [`scalar_class`]. Anything else is opaque.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scalar {
    Int,
    /// `numeric`: exact, so the IR's REAL.
    Numeric,
    /// `real`, `double precision` and the other floats: rounded, so opaque.
    Float,
    Str,
    Bool,
    Binary,
    /// `oid`: an unsigned 32-bit number. Its `=` is identity, but it is not the integers' type:
    /// Postgres reads an integer beside one as an `oid`, and a negative integer wraps (`(-1)::oid`
    /// is `4294967295`), so `o > -1` is false for every `o`. Opaque, with an identity `=`, as a
    /// binary type is; its order and its casts are uninterpreted.
    Oid,
}

/// Classify a type's name by exact spelling: upper-cased, unquoted, without its typmod. `None` is a
/// name this crate gives no meaning to, which every caller reads as opaque.
///
/// One table for both type readers, [`map_type`] for casts and `infer::map_type_name` for columns
/// (`catalog`, for a pair file and raw DDL alike) and inference, so the two cannot disagree about a
/// name. It is
/// an allowlist rather than substring tests: `INT4RANGE` and `POINT` contain `INT` and are not
/// integers, and `CITEXT` contains `TEXT` and does not compare like text.
pub fn scalar_class(name: &str) -> Option<Scalar> {
    if name.trim().eq_ignore_ascii_case("\"char\"") {
        return None;
    }
    let canon = name.replace(['"', '`'], "").to_uppercase();
    let base = canon.split('(').next().unwrap_or(&canon).trim();
    Some(match base {
        "INT" | "INTEGER" | "INT2" | "INT4" | "INT8" | "SMALLINT" | "BIGINT" | "TINYINT" | "MEDIUMINT"
        | "SERIAL" | "SERIAL2" | "SERIAL4" | "SERIAL8" | "SMALLSERIAL" | "BIGSERIAL" => Scalar::Int,
        "OID" => Scalar::Oid,
        "NUMERIC" | "DECIMAL" | "DEC" => Scalar::Numeric,
        "REAL" | "FLOAT" | "FLOAT4" | "FLOAT8" | "DOUBLE" | "DOUBLE PRECISION" => Scalar::Float,
        "TEXT" | "VARCHAR" | "CHARACTER VARYING" | "CHAR VARYING" | "NCHAR VARYING"
        | "NATIONAL CHARACTER VARYING" | "NATIONAL CHAR VARYING" | "NVARCHAR" | "STRING" | "CLOB" => {
            Scalar::Str
        }
        "BOOL" | "BOOLEAN" => Scalar::Bool,
        "BYTEA" | "BLOB" | "BINARY" | "VARBINARY" => Scalar::Binary,
        _ => return None,
    })
}

/// What a column's declared type holds of the values the IR's type has: the IR says `REAL`,
/// `VARCHAR` or `INTEGER` of a column and nothing of its scale, its length or its width (#470).
///
/// No proof needs one: what holds of every real holds of those a `numeric(2,0)` stores. A model
/// does. cvc5 took `19/4` for a `numeric(2,0)` column, which PostgreSQL stores as 5, and
/// `credits > 4` and `credits >= 5` then differed on a row no table of the pair holds. The plan
/// carries the limit for `sqleq-cvc5` (`lib::attach_constraints`), which claims no model with a
/// value outside it.
///
/// Direction matters for soundness. `sqleq-cvc5` may assert a limit of every row, and a proof
/// then rests on it, so one narrower than the engine's would prove a pair that differs. A limit
/// is therefore read off a type known exactly ([`limit_of`]); any other type has none, which
/// costs a model its claim and nothing else.
///
/// A limit says which numbers, strings and integers a column holds. A PostgreSQL `numeric(p, s)`
/// column holds one thing more, `NaN`, which PostgreSQL orders above every number: the precision
/// is a bound on its numbers and not on its values, and `sqleq-cvc5` rests no proof on it there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// `NUMERIC(precision, scale)`: the whole multiples of `10^-scale` that are below
    /// `10^(precision - scale)` in absolute value. PostgreSQL rounds a value to the scale as it
    /// stores it, and refuses one that then has more digits; so does MySQL under its default
    /// `sql_mode`. The scale may be negative, or above the precision (PostgreSQL 15), and the
    /// same rule holds.
    Numeric { precision: u64, scale: i64 },
    /// `VARCHAR(n)`: at most so many characters. A longer string is refused where it is stored,
    /// or cut to that length when what is over is spaces.
    Length(u64),
    /// A two's complement integer of so many bits: from `-2^(bits-1)` to `2^(bits-1) - 1`.
    Bits(u8),
}

/// The [`Limit`] of a column declared as `dt` in PostgreSQL, a domain already followed to its base
/// (`catalog::Domains::resolve`). `None` for a type without one (`text`, a bare `numeric`) and
/// for every spelling PostgreSQL does not read as written here: an integer with a display width,
/// a length with a unit, a precision outside 1 to 1000.
///
/// MySQL's integers are not read here. Its reader writes each of them as `INT`
/// (`mysql::column_type`), whatever its width, so their limits come from `mysql::stored`.
pub fn limit_of(dt: &DataType) -> Option<Limit> {
    use sqlparser::ast::{CharacterLength, ExactNumberInfo};
    match dt {
        DataType::Numeric(info) | DataType::Decimal(info) | DataType::Dec(info) => {
            let (precision, scale) = match *info {
                ExactNumberInfo::None => return None,
                ExactNumberInfo::Precision(p) => (p, 0),
                ExactNumberInfo::PrecisionAndScale(p, s) => (p, s),
            };
            ((1..=1000).contains(&precision) && (-1000..=1000).contains(&scale)).then_some(Limit::Numeric { precision, scale })
        }
        DataType::Varchar(length) | DataType::CharacterVarying(length) | DataType::CharVarying(length) => match length {
            Some(CharacterLength::IntegerLength { length, unit: None }) if *length >= 1 => Some(Limit::Length(*length)),
            _ => None,
        },
        DataType::SmallInt(None) | DataType::Int2(None) => Some(Limit::Bits(16)),
        DataType::Int(None) | DataType::Integer(None) | DataType::Int4(None) => Some(Limit::Bits(32)),
        DataType::BigInt(None) | DataType::Int8(None) => Some(Limit::Bits(64)),
        // `serial` is no type of the parser's: an integer column with a sequence for its default.
        DataType::Custom(name, modifiers) if modifiers.is_empty() => match name.0.as_slice() {
            [part] => match part.as_ident().filter(|i| i.quote_style.is_none())?.value.to_ascii_uppercase().as_str() {
                "SMALLSERIAL" | "SERIAL2" => Some(Limit::Bits(16)),
                "SERIAL" | "SERIAL4" => Some(Limit::Bits(32)),
                "BIGSERIAL" | "SERIAL8" => Some(Limit::Bits(64)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// The types whose `=` is not equality on what a query can observe, with the reason. Each is its own
/// name in the catalog and in the lowering, and [`refuse_unfaithful`] refuses any plan that carries a
/// value of one.
///
/// No IR type models them. VARCHAR would compare `'A'` and `'a'`, or `'a'` and `'a '`, as different
/// strings. An opaque type would make their `=` the prover's equality, which substitutes equals for
/// equals: from `t.c = u.c` it concludes `t.c::text = u.c::text`, and over citext `'a'` and `'A'`
/// are equal while their text is not. An array of either compares its elements the same way.
///
/// Four of the geometric types are here for a stronger reason: their `=` is not an equivalence
/// relation, so no reading of their values as classes is faithful, and refusing the operations that
/// tell two equal values apart ([`crate::equality`]) would not help. `box` and `circle` compare
/// areas, `lseg` its endpoints and `line` its coefficients, each within a tolerance of `1e-6`, so
/// `a = b` and `b = c` do not make `a = c`: boxes of area 1, 1.0000009 and 1.0000018 are such a
/// chain (checked on Postgres 17). A prover reads `=` as an equivalence on every type, and would
/// prove `a = b AND b = c` the same predicate as `a = b AND b = c AND a = c`. (`path`'s `=`, which
/// compares the number of points, is an equivalence; `point` and `polygon` have no `=`.)
///
/// And a row value ([`RECORD`]) is here for its null tests, which are not a scalar's (#323). `r IS
/// NULL` holds of a row where every field is NULL, and `r IS NOT NULL` where none is, so over a row
/// with one NULL field both are false: neither is the negation of the other, and `count(r)`,
/// `COALESCE(r, s)` and `r IS NOT DISTINCT FROM NULL` read the value as present all the same. A
/// prover reads each of those as it does for a scalar. A plan that carries a row is refused where
/// the two queries are one plan too ([`refuse_unfaithful`]).
pub const UNFAITHFUL: &[(&str, &str)] = &[
    ("CITEXT", "citext compares case-insensitively"),
    ("BPCHAR", "char(n) compares ignoring trailing spaces"),
    ("BOX", "box compares areas within a tolerance"),
    ("CIRCLE", "circle compares areas within a tolerance"),
    ("LSEG", "lseg compares endpoints within a tolerance"),
    ("LINE", "line compares coefficients within a tolerance"),
    // A column under a collation the IR cannot carry (`crate::collation`), whose own refusal, with
    // its own message, runs first.
    (crate::collation::COLLATED, "its collation may compare different strings as equal"),
    (RECORD, "a row is NULL where every field is and NOT NULL where none is"),
];

/// The type of a row value: a column of a composite type the DDL creates, or of a table's own row
/// type, an array of one, a cast to one, and the result of a function that returns a row
/// ([`RECORD_RESULTS`]). One of the [`UNFAITHFUL`] types. A row a query writes out, `ROW(a, b)`, is
/// a tuple to the lowering, which reads it in a comparison with another row and nowhere else.
///
/// A row type is one the pair's DDL says is one. A type no DDL declares is a name like any other,
/// and so is every type where the catalog is inferred from the queries, with no DDL read.
pub const RECORD: &str = "RECORD";

/// The core Postgres functions that return a row and not a set of them, by their unqualified,
/// upper-cased names: every function `pg_proc` lists with a composite or `record` result on
/// Postgres 17 and no `proretset` (the set-returning ones are `lower::SET_RETURNING_FUNCTIONS`'s).
/// No name returns a row in one overload and a scalar in another. With them, the three that return
/// the row type they are given: `json_populate_record`, `jsonb_populate_record` and `hstore`'s
/// `populate_record`.
const RECORD_RESULTS: [&str; 34] = [
    "JSONB_POPULATE_RECORD", "JSONB_TO_RECORD", "JSON_POPULATE_RECORD", "JSON_TO_RECORD", "PG_BACKUP_STOP",
    "PG_CONTROL_CHECKPOINT", "PG_CONTROL_INIT", "PG_CONTROL_RECOVERY", "PG_CONTROL_SYSTEM",
    "PG_COPY_LOGICAL_REPLICATION_SLOT", "PG_COPY_PHYSICAL_REPLICATION_SLOT",
    "PG_CREATE_LOGICAL_REPLICATION_SLOT", "PG_CREATE_PHYSICAL_REPLICATION_SLOT", "PG_GET_OBJECT_ADDRESS",
    "PG_GET_WAL_SUMMARIZER_STATE", "PG_IDENTIFY_OBJECT", "PG_IDENTIFY_OBJECT_AS_ADDRESS", "PG_INPUT_ERROR_INFO",
    "PG_LAST_COMMITTED_XACT", "PG_REPLICATION_SLOT_ADVANCE", "PG_SEQUENCE_PARAMETERS", "PG_SPLIT_WALFILE_NAME",
    "PG_STAT_FILE", "PG_STAT_GET_ARCHIVER", "PG_STAT_GET_BACKEND_SUBXACT", "PG_STAT_GET_REPLICATION_SLOT",
    "PG_STAT_GET_SUBSCRIPTION_STATS", "PG_STAT_GET_WAL", "PG_STAT_GET_WAL_RECEIVER", "PG_WALFILE_NAME_OFFSET",
    "PG_XACT_COMMIT_TIMESTAMP_ORIGIN", "POPULATE_RECORD", "RECORD_IN", "RECORD_RECV",
];

/// The core Postgres functions that return a value of one of the geometric [`UNFAITHFUL`] types, with
/// the type: every function `pg_proc` lists with such a result on Postgres 17, by its unqualified,
/// upper-cased name. Each name returns that type in every one of its overloads (`box(point, point)`,
/// `box(circle)`), so the name decides.
///
/// A call nobody declared is otherwise opaque (`lower::UNDECLARED_RET`), and an opaque value's `=` is
/// read as an equivalence relation, which is what these types' `=` is not. A function a user defines
/// that returns one is a name like any other, as a volatile one is.
const GEOMETRIC_RESULTS: [(&str, &str); 25] = [
    ("BOX", "BOX"),
    ("BOX_IN", "BOX"),
    ("BOX_RECV", "BOX"),
    ("BOUND_BOX", "BOX"),
    ("BOX_ADD", "BOX"),
    ("BOX_SUB", "BOX"),
    ("BOX_MUL", "BOX"),
    ("BOX_DIV", "BOX"),
    ("BOX_INTERSECT", "BOX"),
    ("GIST_BOX_UNION", "BOX"),
    ("SPG_POLY_QUAD_COMPRESS", "BOX"),
    ("CIRCLE", "CIRCLE"),
    ("CIRCLE_IN", "CIRCLE"),
    ("CIRCLE_RECV", "CIRCLE"),
    ("CIRCLE_ADD_PT", "CIRCLE"),
    ("CIRCLE_SUB_PT", "CIRCLE"),
    ("CIRCLE_MUL_PT", "CIRCLE"),
    ("CIRCLE_DIV_PT", "CIRCLE"),
    ("LSEG", "LSEG"),
    ("LSEG_IN", "LSEG"),
    ("LSEG_RECV", "LSEG"),
    ("DIAGONAL", "LSEG"),
    ("LINE", "LINE"),
    ("LINE_IN", "LINE"),
    ("LINE_RECV", "LINE"),
];

/// The [`UNFAITHFUL`] type a call to the function `name` returns, if it is one of the
/// [`GEOMETRIC_RESULTS`] or of the [`RECORD_RESULTS`]. `name` as the IR spells a call, upper-cased; a
/// qualified name is matched on its last part, since `pg_catalog.box` is `box`.
pub fn unfaithful_result(name: &str) -> Option<&'static str> {
    let bare = name.rsplit('.').next().unwrap_or(name);
    if RECORD_RESULTS.contains(&bare) {
        return Some(RECORD);
    }
    GEOMETRIC_RESULTS.iter().find(|(n, _)| *n == bare).map(|(_, t)| *t)
}

/// The [`UNFAITHFUL`] type a type name denotes, an array of one included, or `None`.
///
/// The quoted `"char"` is not `char`: it is Postgres's one-byte type, whose `=` is equality, and it
/// is left opaque, like every other name [`scalar_class`] does not know. (It reads a literal by its
/// first byte, so `x = 'ab'` is `x = 'a'`, which is why it is not text either.)
pub fn unfaithful_type(name: &str) -> Option<&'static str> {
    if name.trim().trim_end_matches("[]").eq_ignore_ascii_case("\"char\"") {
        return None;
    }
    let canon = name.replace(['"', '`'], "").to_uppercase();
    let elem = canon.split(['(', '[']).next().unwrap_or(&canon).trim();
    let elem = elem.strip_suffix(" ARRAY").unwrap_or(elem).trim();
    match elem {
        "CITEXT" => Some("CITEXT"),
        "CHAR" | "CHARACTER" | "BPCHAR" | "NCHAR" | "NATIONAL CHAR" | "NATIONAL CHARACTER" => Some("BPCHAR"),
        "BOX" => Some("BOX"),
        "CIRCLE" => Some("CIRCLE"),
        "LSEG" => Some("LSEG"),
        "LINE" => Some("LINE"),
        // The pseudo-type a row with no declared type has: `x::record`.
        "RECORD" => Some(RECORD),
        _ => None,
    }
}

/// Refuse a lowered pair whose plans read a value of an [`UNFAITHFUL`] type. Read off the `type` of
/// every expression, so it reaches every way such a value enters a plan: a column, a cast, a function
/// declared to return one. A column of that type that neither query reads appears only in the
/// schema, where it costs nothing.
///
/// Except where the two queries are `one_plan`. Every node of a plan carries its type, and a literal
/// its spelling, so a plan read with citext's own `=` still says what the query computes, and two
/// queries with one plan compute the same thing however that is read. The provers' misreading cannot
/// matter to a proof that a plan equals itself. Two equal lowered plans are not enough for that
/// where the lowering dropped a subquery's `ORDER BY`: a `DISTINCT` above it keeps whichever of `'a'`
/// and `'A'` that order hands it first, and a cast to text tells the two apart. `crate::emit` says
/// when they are one plan, and [`crate::equality`] gives the example.
///
/// The types whose `=` is coarser than identity in a way some IR type can still carry -- `numeric`,
/// the floats, `interval`, `jsonb`, and any other whose `=` is not known to be identity -- are
/// [`crate::equality`]'s.
///
/// A row ([`RECORD`]) is refused whatever `one_plan` says. What the provers misread of it is its
/// null tests and not its `=`, and the lowering itself reads a null test as a scalar's: nothing
/// says that two queries it lowers to one plan test a row alike.
pub fn refuse_unfaithful(input: &Value, one_plan: bool) -> Result<()> {
    fn walk(v: &Value, refused: &dyn Fn(&str) -> bool) -> Option<crate::error::FrontendError> {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(t)) = m.get("type") {
                    if refused(t) {
                        return Some(unfaithful_refusal(t));
                    }
                }
                m.values().find_map(|x| walk(x, refused))
            }
            Value::Array(a) => a.iter().find_map(|x| walk(x, refused)),
            _ => None,
        }
    }
    let Some(queries) = input.get("queries") else { return Ok(()) };
    if let Some(e) = walk(queries, &|t| t == RECORD) {
        return Err(e);
    }
    if one_plan {
        return Ok(());
    }
    walk(queries, &|t| UNFAITHFUL.iter().any(|(n, _)| *n == t)).map_or(Ok(()), Err)
}

/// The refusal for a value of the [`UNFAITHFUL`] type `name`.
pub fn unfaithful_refusal(name: &str) -> crate::error::FrontendError {
    let why = UNFAITHFUL.iter().find(|(n, _)| *n == name).map_or("", |(_, w)| w);
    if name == RECORD {
        return unsupported(format!("a row value: {why}, which no prover's null test does"));
    }
    unsupported(format!("a value of type {}: {why}, which no prover's equality does", name.to_lowercase()))
}

/// Map a sqlparser `DataType` to the prover's type string: a cast's target. A column's type is read
/// by the catalog instead, as raw DDL reads it, which makes a type it does not classify opaque.
/// Classifies on the rendered type name so it stays robust across sqlparser versions, by exact name
/// ([`scalar_class`]). Temporal types keep
/// their own names (see the module docs); BINARY/BLOB/BYTEA and arrays become opaque: an array of
/// values whose `=` is identity and a binary type [`IDENTITY_OPAQUE`], floats and arrays whose
/// elements' `=` is not identity a [`COARSE_OPAQUE`] name, any other array VARBINARY
/// ([`opaque_name`]); the [`UNFAITHFUL`] types keep their own names; unknown types pass through
/// uppercased, and [`coarse_class`] reads their `=` as not identity unless [`opaque_identity`] lists
/// them.
pub fn map_type(dt: &DataType) -> String {
    let s = format!("{dt}").to_uppercase();
    let base = s.split('(').next().unwrap_or(&s).trim();
    // Before the array test: an array of these compares its elements their way.
    if let Some(t) = unfaithful_type(&s) {
        return t.into();
    }
    // An array is opaque whatever its element type, and is tested first because every arm below
    // reads only the element's spelling: `int[]` would be an INTEGER and `timestamp[]` a
    // TIMESTAMP, and a scalar reading of an array value lets `||` and `= ANY` be modelled as
    // their scalar forms.
    //
    // Opaque does not mean that `=` is identity: an array of `numeric` compares its elements with
    // `numeric`'s `=`, so it keeps that in its name ([`opaque_name`]).
    if s.contains('[') || s.starts_with("ARRAY") || s.split_whitespace().any(|w| w == "ARRAY") {
        return opaque_name(&s).into();
    }
    if let Some(t) = temporal_class(&s) {
        return t.unwrap_or("VARBINARY").into();
    }
    match scalar_class(base) {
        Some(Scalar::Int) => "INTEGER",
        Some(Scalar::Numeric) => "REAL",
        // `-0 = 0` holds, and the two print differently: see [`crate::equality`].
        Some(Scalar::Float) => opaque_name(base),
        Some(Scalar::Binary | Scalar::Oid) => IDENTITY_OPAQUE,
        Some(Scalar::Str) => "VARCHAR",
        Some(Scalar::Bool) => "BOOLEAN",
        None => base,
    }
    .to_string()
}

/// Normalise a type name written in the `declare ... function ... returns T` DSL.
///
/// The DSL names the IR's types, so `REAL`, and `DOUBLE`, the spelling the preprocessor wrote for
/// it, are the IR's exact REAL, and `VARBINARY` is the opaque type, whose `=` is not known to be
/// identity: it says nothing about which Postgres type the function returns, and `bytea` is read the
/// same way. Postgres's other names read as they do in a `CREATE TABLE` ([`map_type`]): `float8` is
/// opaque (`VARBINARY:float`), and `char` and `citext` are [`UNFAITHFUL`].
pub fn normalize_type_name(t: &str) -> String {
    let up = t.to_uppercase();
    if let Some(class) = temporal_class(&up) {
        return class.unwrap_or("VARBINARY").to_string();
    }
    if matches!(up.as_str(), "REAL" | "DOUBLE") {
        return "REAL".into();
    }
    if let Some(u) = unfaithful_type(&up) {
        return u.into();
    }
    match scalar_class(&up) {
        Some(Scalar::Int) => "INTEGER",
        Some(Scalar::Numeric) => "REAL",
        Some(Scalar::Float) => opaque_name(&up),
        Some(Scalar::Binary | Scalar::Oid) => "VARBINARY",
        Some(Scalar::Str) => "VARCHAR",
        Some(Scalar::Bool) => "BOOLEAN",
        None => return up,
    }
    .to_string()
}

/// Whether Postgres's `=` on the type `name` is identity: two values it calls equal are the same
/// value, so their text, their length and every function of them agree.
///
/// Read for the columns emitted as the opaque VARBINARY, which stands for types of both kinds. The
/// emitted schema lists those columns (`opaque_identity`), and `sqleq-solver` reads `=` on them as
/// identity, which lets it put one side of an equality in place of the other and deduplicate by
/// value; on every other opaque column it compares through a key and refuses to deduplicate. The
/// frontend reads the list too: a value of a type on it is [`IDENTITY_OPAQUE`] or keeps its own name,
/// and [`crate::equality`] lets an operation that observes more than its class read it. A wrong
/// `true` is a false-proof channel and a wrong `false` only costs proofs, so this is an allowlist,
/// each entry checked on Postgres 17:
///
/// * `bytea`; `uuid`, whose input is case-insensitive and whose braces and hyphens are optional,
///   and whose output is canonical; `money`, a count of cents (`'1.5'` and `'1.50'` both print
///   `$1.50`); `name`; `oid`, an unsigned number whose output is its decimal digits (`'01'::oid`
///   and `' 1'::oid` both print `1`); `tid`, a block number and a place in the block, which `=`
///   compares as the two numbers they are (`'(00,01)'` and `'(0, 1)'` both print `(0,1)`; on
///   Postgres 18 too), the type of every table's `ctid` ([`crate::catalog::Ctid`]);
/// * the discrete ranges `int4range`, `int8range` and `daterange`, which are canonicalized
///   (`int4range(1, 2, '[]')` is `[1,3)`);
/// * an array of any type with an identity `=`, the integers, strings, `boolean`, `date`, `time`,
///   `timestamp` and `timestamptz` included. Array `=` compares the dimensions, the lower bounds
///   and the elements with their type's `=` (`'[0:1]={1,2}'::int[] = '{1,2}'` is false), and takes
///   two NULL elements as equal.
///
/// A string is identity under a deterministic collation, which is how the IR's VARCHAR reads it
/// too, and a `timestamptz` prints in the session's `TimeZone`, the same way for two equal values.
/// Not identity, so never listed: `real` and `double precision` (`0 = -0`), `numeric` (`2.0 =
/// 2.00`), `interval` (`'1 day' = '24 hours'`), `jsonb` (`{"a": 1.0} = {"a": 1.00}`), `numrange`
/// (`[1.0,2.0)` and `[1.00,2.00)`), `box` (whose `=` compares areas), the [`UNFAITHFUL`] types, and
/// arrays of any of them; nor a name this crate does not know, such as an enum, a domain (over
/// whatever its author chose) or an extension's type.
pub fn opaque_identity(name: &str) -> bool {
    if unfaithful_type(name).is_some() {
        return false;
    }
    let canon = name.replace(['"', '`'], "").to_uppercase();
    // `t[]`, `t[3]`, `t[][]`, `t ARRAY` and `t ARRAY[3]` are arrays of `t`, and the element decides.
    let elem = canon.split('[').next().unwrap_or(&canon).trim();
    let elem = elem.strip_suffix(" ARRAY").unwrap_or(elem).trim();
    let array = elem.len() < canon.trim().len();
    let base = elem.split('(').next().unwrap_or(elem).trim();
    let named = matches!(base, "BYTEA" | "UUID" | "MONEY" | "NAME" | "TID" | "INT4RANGE" | "INT8RANGE" | "DATERANGE");
    if named || matches!(scalar_class(elem), Some(Scalar::Binary | Scalar::Oid)) {
        return true;
    }
    // A scalar of these is not opaque, so only its array is asked about.
    array
        && (matches!(scalar_class(elem), Some(Scalar::Int | Scalar::Str | Scalar::Bool))
            || matches!(temporal_class(elem), Some(Some("DATE" | "TIME" | "TIMESTAMP" | "TIMESTAMPTZ"))))
}

/// The `type` annotation of a lowered expression Value (defaults to INTEGER if absent), without the
/// declared type an opaque column's annotation carries ([`untag`]).
pub fn ty_of(v: &Value) -> String {
    untag(raw_ty_of(v)).to_string()
}

/// The `type` annotation of a lowered expression Value as written, with its declared-type tag.
fn raw_ty_of(v: &Value) -> &str {
    v.get("type").and_then(|t| t.as_str()).unwrap_or("INTEGER")
}

/// The separator between an opaque type and the declared type a column of it has.
///
/// `VARBINARY=@uuid` is VARBINARY to the provers, [`IDENTITY_OPAQUE`] to the frontend's reading of
/// it, and a value of a `uuid` column to a coercion into it ([`cast_into`]). Every opaque name is
/// one sort to the provers, so the declared type is the only thing that keeps a literal read as a
/// `uuid` apart from the same literal read as a `name`.
const DECLARED: char = '@';

/// The declared type an opaque value's type carries ([`DECLARED`]), as Postgres folds it: that of
/// the column it is, or that a coercion gave it.
pub fn declared_of(v: &Value) -> Option<&str> {
    raw_ty_of(v).split_once(DECLARED).map(|(_, declared)| declared)
}

/// `t` without the declared type an opaque column's type carries ([`DECLARED`]).
pub fn untag(t: &str) -> &str {
    t.split_once(DECLARED).map_or(t, |(base, _)| base)
}

/// The type of a column declared as `declared` and mapped to `ty`: an opaque `ty` carries the
/// declared type, so that a coercion into it is named after it ([`cast_into`]). Any other type is
/// returned as it is.
///
/// Spelled as Postgres folds it: lower case outside double quotes, a quoted name as written, runs of
/// white space as one space. `DOUBLE PRECISION` and `double precision` are one type, and `"MyType"`
/// and `mytype` are two. Two spellings of one type that fold apart (`float8` and `double precision`)
/// only keep their coercions apart, which costs a proof and never makes one.
pub fn with_declared(ty: String, declared: &str) -> String {
    if !is_opaque(&ty) {
        return ty;
    }
    with_tag(ty, &fold_type_name(declared))
}

/// A type name as Postgres folds it: lower case outside double quotes, a quoted name as written,
/// runs of white space as one space.
pub(crate) fn fold_type_name(declared: &str) -> String {
    let mut canon = String::new();
    let (mut quoted, mut space) = (false, false);
    for c in declared.trim().chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && c.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            canon.push(' ');
            space = false;
        }
        if quoted || c == '"' {
            canon.push(c);
        } else {
            canon.extend(c.to_lowercase());
        }
    }
    canon
}

/// A folded type spelling without what makes it an array, and whether anything did: its trailing
/// `[..]` groups, or the SQL-standard `T ARRAY` and `T ARRAY[n]`, which Postgres reads as `T[]`.
pub(crate) fn array_element(folded: &str) -> (&str, bool) {
    let mut elem = folded.trim_end();
    let mut array = false;
    while elem.ends_with(']') {
        let Some(open) = elem.rfind('[') else { break };
        elem = elem[..open].trim_end();
        array = true;
    }
    if let Some(of) = elem.strip_suffix(" array") {
        elem = of.trim_end();
        array = true;
    }
    (elem, array)
}

/// Whether a folded, unqualified name can only be a type the input's DDL creates: one unquoted
/// identifier that Postgres predefines no type under and that this crate reads as no class.
pub(crate) fn user_type_name(t: &str) -> bool {
    unquoted_identifier(t)
        && !crate::catalog::PG_CATALOG_TYPES.contains(&t)
        && scalar_class(t).is_none()
        && temporal_class(&t.to_uppercase()).is_none()
        && unfaithful_type(t).is_none()
}

/// Whether `t` is a name Postgres reads the same with and without double quotes around it: lower
/// case, starting with a letter or `_`, and made of letters, digits, `_` and `$`.
fn unquoted_identifier(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$')
}

/// The spelling of a cast's target that names the function the cast is: two targets get one
/// spelling only where Postgres reads them as one type computing one thing, since two casts under
/// one name are one function to a prover, and one plan to the frontend.
///
/// * **Case is folded outside double quotes** and white space squeezed ([`fold_type_name`]), so
///   `VARCHAR(8)` is `varchar(8)`, and `"Mood"` and `mood` stay two types.
/// * **A quoted name loses its quotes only where the unquoted word names the same type**: a name
///   in lower case that is a type of the pair's own ([`user_type_name`]), or one Postgres predefines
///   under that very name (`"uuid"`, `"varchar"`, `"timestamp"`). `"bit"` and `"char"` keep theirs:
///   the grammar reads the unquoted `bit` as `bit(1)` and the unquoted `char` as `character(1)`,
///   while `"bit"` is the type with no length and `"char"` a one-byte type of its own. So does any
///   name the grammar reads as a class of its own unquoted (`"int"`, `"float"`), which quoted is
///   whatever type the pair's DDL creates under it.
/// * **An unquoted `bit` with no length is written `bit(1)`**, as itself or as an array's element,
///   which is what it is: `x::bit` truncates to one bit, and `x::bit(1)` is the same cast.
/// * **An unquoted `char`, `character` or `nchar` with no length is written `char(1)`**, likewise
///   ([`bare_char`]): `x::char` keeps the first character, and is the cast `x::char(1)` is. The
///   type with no length is `bpchar`, which keeps the string, and the two were one cast (#327).
///
/// A spelling with a doubled quote in it (`"a""b"`) is left as folded.
pub(crate) fn cast_target_spelling(spelled: &str) -> String {
    let folded = fold_type_name(spelled);
    let mut canon = String::with_capacity(folded.len());
    if folded.contains("\"\"") {
        canon.push_str(&folded);
    } else {
        // The parts between quotes are at the odd positions.
        for (i, part) in folded.split('"').enumerate() {
            let alike = unquoted_identifier(part)
                && !matches!(part, "bit" | "char")
                && !bare_char(part)
                && (user_type_name(part) || crate::catalog::PG_CATALOG_TYPES.contains(&part));
            match i % 2 {
                1 if !alike => {
                    canon.push('"');
                    canon.push_str(part);
                    canon.push('"');
                }
                _ => canon.push_str(part),
            }
        }
    }
    let (elem, _) = array_element(&canon);
    if elem == "bit" {
        return format!("bit(1){}", &canon[elem.len()..]);
    }
    if bare_char(elem) {
        return format!("char(1){}", &canon[elem.len()..]);
    }
    canon
}

/// Whether a folded type spelling, an array's element or a type of its own, is one Postgres's
/// grammar reads as `character(1)`: an unquoted `char`, `character` or `nchar`, or the two-word
/// `national` forms, with no length. Postgres gives the type with no length one name only,
/// `bpchar`, and a cast to that keeps the whole string where a cast to these keeps one character.
pub(crate) fn bare_char(elem: &str) -> bool {
    matches!(elem, "char" | "character" | "nchar" | "national char" | "national character")
}

/// `ty` carrying `tag`, as it is: the declared type it stands for where a coercion into it is named
/// ([`opaque_cast_name`]). Not folded, so two tags are one only when they are written alike.
pub fn with_tag(ty: String, tag: &str) -> String {
    if is_opaque(&ty) {
        format!("{ty}{DECLARED}{tag}")
    } else {
        ty
    }
}

/// The function a coercion into `like`'s opaque type is, named after what decides the value it
/// computes beside the value coerced: the declared type of a column, spelled as an explicit cast to
/// that type is named ([`cast_name`]); or, for any other value, the value itself with every column
/// in it replaced by its type.
///
/// Every opaque type is VARBINARY to the provers, so a coercion named after the IR type alone would
/// be one function for a `uuid` and a `name` target, and `u = 'x' AND n = 'x'` would make `u` and
/// `n` one value, though `'x'::uuid` and `'x'::name` print differently and have no `=` between them.
/// A column's tag names its type; any other value's type is decided by its operators and the types
/// of what they apply to, which the shape keeps. Two values with one key are of one type, so the
/// coercion is one function exactly where Postgres's is.
fn opaque_cast_name(like: &Value) -> String {
    // `cast_name` writes every character but a letter or a digit as `_`, which is one-to-one over
    // the spellings of a type without `_` or a quote (`double precision`, `text[]`, `int4range`),
    // and keeps the name the explicit cast has. Over any other tag it is not: `"MyType"` and
    // `mytype`, or a type named `double_precision`, would share one, so such a tag is written out.
    if like.get("column").is_some() {
        if let Some((_, declared)) = raw_ty_of(like).split_once(DECLARED) {
            if !declared.contains(['_', '"']) {
                return cast_name(declared);
            }
            return escaped_cast_name(&Value::String(declared.to_string()));
        }
    }
    fn columns_to_types(v: &mut Value) {
        match v {
            Value::Object(m) if m.contains_key("column") => {
                *v = Value::String(raw_ty_of(v).to_string());
            }
            Value::Object(m) => m.values_mut().for_each(columns_to_types),
            Value::Array(a) => a.iter_mut().for_each(columns_to_types),
            _ => {}
        }
    }
    let mut shape = like.clone();
    columns_to_types(&mut shape);
    // A cast the query wrote is the value the unwritten one is, and the name is read by a prover.
    forget_written(&mut shape);
    escaped_cast_name(&shape)
}

/// A cast function named after `key` exactly: `q_cast__` and `key`'s JSON, every character but a
/// letter or a digit written as `_<hex>_`. One name per key, and none of the frontend's type names
/// spelled out in the IR. An explicit cast's name never has two underscores in a row
/// ([`cast_name`]), so `q_cast__` is never one of theirs.
fn escaped_cast_name(key: &Value) -> String {
    let mut name = String::from("q_cast__");
    for c in key.to_string().chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else {
            name.push_str(&format!("_{:x}_", c as u32));
        }
    }
    name
}

/// The arguments of a call that returns one of its arguments (`COALESCE`, `NULLIF`, `GREATEST`,
/// `LEAST`), its literals read at its type `ret` when that is opaque, as Postgres reads them
/// ([`cast_into`], beside the first argument of an opaque type).
///
/// The lowering does not coerce a call's arguments, and a literal left as written would be the
/// same text in `coalesce(u, 'x')` over a `uuid` and in `coalesce(n, 'x')` over a `name`, though
/// Postgres returns `'x'::uuid` from one and `'x'::name` from the other. Only literals: an argument
/// of another type than the opaque one is an error in Postgres, and with no opaque argument the
/// call keeps the IR it had.
pub fn coerce_literal_args(operand: Vec<Value>, ret: &str) -> Vec<Value> {
    let Some(like) = operand.iter().find(|v| is_opaque(&ty_of(v))).cloned() else {
        return operand;
    };
    if !is_opaque(ret) {
        return operand;
    }
    let literal = |v: &Value| {
        !is_null_lit(v)
            && v.get("operand").and_then(Value::as_array).is_some_and(|a| a.is_empty())
            && v.get("operator").is_some_and(Value::is_string)
    };
    operand.into_iter().map(|v| if literal(&v) { cast_into(v, ret, &like) } else { v }).collect()
}

/// The arguments of the call `name`, one that returns one of them (`COALESCE`, `NULLIF`, `GREATEST`,
/// `LEAST`; [`crate::equality::returns_an_argument`]), brought to the call's type `ret`, as Postgres
/// brings them to the one type it resolves for the call. Over a builtin type each is cast to it
/// ([`cast_to`], which reads a string literal as the type says: `'00'` beside an INTEGER is the
/// integer 0, not a string the provers would keep apart from `'0'`); over a date, a timestamp or a
/// timestamptz ([`on_temporal_chain`]) each is converted to it, as a comparison's operand is
/// (`COALESCE(ts, tz)` reads `ts` through `q_conv_timestamp_timestamptz`); over an opaque one the
/// literals are converted as a comparison with the opaque argument converts them
/// ([`coerce_literal_args`]).
///
/// `NULLIF` is typed as its first argument ([`crate::equality::call_type`]), and its second is cast
/// to that type only where the cast loses nothing: a string literal, a bare NULL, or a value whose
/// common type with the first ([`common_type`]) is the first's, as an INTEGER beside a `numeric`.
/// Postgres compares the two as `=` would, at their common type, and returns the first argument as
/// that `=` read it: `NULLIF(i, 1.5)` over an INTEGER `i` compares two numerics and is a numeric,
/// `NULLIF(i, 1.5::integer)` compares two integers. Cast to INTEGER, `1.5` would be `2`, and the
/// two would be one plan. So a second argument of a wider type than the first's is refused, as is
/// one of another type than the first's, which Postgres rejects. The same holds among the temporal
/// types: `NULLIF(ts, tz)` compares two timestamptz and returns the timestamp it was given, so it
/// is refused, and `NULLIF(tz, ts)` converts its second argument.
///
/// A parameter nothing typed is untyped as a string literal is: Postgres resolves it to the first
/// argument's type (`NULLIF(SUM(b), $1)` prepares with `$1` a `bigint`), so it takes that type
/// ([`is_untyped_param`], and of plain VARBINARY) and nothing is refused. It is relabelled, not
/// cast: a `CAST` of the opaque parameter would be a conversion, and there is none. A parameter that
/// carries a type, an explicit `$1::numeric` or a declared one included, is a typed value and is
/// checked as one.
pub fn coerce_select_args(name: &str, operand: Vec<Value>, ret: &str) -> Result<Vec<Value>> {
    if is_builtin(ret) || on_temporal_chain(ret) {
        if name == "NULLIF" {
            // Plain VARBINARY only: a parameter declared of an opaque type (`float8`) has that type.
            let untyped_param = |v: &Value| is_untyped_param(v) && ty_of(v) == "VARBINARY";
            let untyped = |v: &Value| is_string_literal(v) || is_bare_null(v) || untyped_param(v);
            if let Some(v) = operand.iter().skip(1).find(|v| !untyped(v) && common_type(ret, &ty_of(v)) != ret) {
                return Err(unsupported(format!(
                    "NULLIF of a value of type {ret} against one of type {}, which Postgres compares at their \
                     common type",
                    ty_of(v)
                )));
            }
            return Ok(operand
                .into_iter()
                .enumerate()
                .map(|(i, mut v)| {
                    if i > 0 && untyped_param(&v) {
                        v["type"] = json!(ret);
                        return v;
                    }
                    cast_to(v, ret)
                })
                .collect());
        }
        return Ok(operand.into_iter().map(|v| cast_to(v, ret)).collect());
    }
    Ok(coerce_literal_args(operand, ret))
}

/// Whether `v` is a parameter the inference left untyped, which it types opaque. Postgres types such a
/// parameter from where it is used, so in a set operation's or a `VALUES` list's column it takes the
/// column's type, as a NULL does, and as `NULLIF`'s second argument it takes the first's
/// ([`coerce_select_args`]). Inference gives a parameter one type for the
/// whole pair, so an opaque one is untyped everywhere it occurs; and were one occurrence of it given
/// another type than another, the two would only be read as two independent values, which a proof
/// over every value covers.
pub(crate) fn is_untyped_param(v: &Value) -> bool {
    v.get("operator").and_then(Value::as_str).and_then(|o| o.strip_prefix("QP")).is_some_and(|d| {
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
    }) && is_opaque(&ty_of(v))
}

/// [`cast_to`] `ct`, where `ct` is the type `like` gave the comparison or the expression `v` is
/// coerced for. A coercion of a value that is not opaque into an opaque `ct` is the cast function
/// [`opaque_cast_name`]`(like)`, not a `CAST`: the provers read every opaque type as one sort, and a
/// `CAST` into it would be one function for every opaque type.
pub fn cast_into(v: Value, ct: &str, like: &Value) -> Value {
    let from = ty_of(&v);
    if !is_opaque(ct) || is_opaque(&from) || is_null_lit(&v) || is_temporal(&from) {
        return cast_to(v, ct);
    }
    json!({ "operator": opaque_cast_name(like), "operand": [v], "type": ct })
}

pub fn is_num(t: &str) -> bool {
    t == "INTEGER" || t == "REAL"
}

pub fn is_builtin(t: &str) -> bool {
    matches!(t, "INTEGER" | "REAL" | "BOOLEAN" | "VARCHAR")
}

/// Common type for a comparison's two operands. A non-builtin (opaque) type such as VARBINARY wins
/// (we cast the other side to it, as Calcite does); otherwise REAL > VARCHAR > INTEGER.
///
/// Where the two meet at an opaque type, its name says what is known of the result's `=`
/// ([`coarse_class`]): VARBINARY to the provers, so nothing they read changes, and to
/// [`crate::equality`] a value that may still be the `numeric` it was. A `CASE` with a `numeric`
/// branch and an opaque one may yield the `numeric`, so a class the frontend knows the operations of
/// wins ([`known_class`]), then a type it does not know; the result is [`IDENTITY_OPAQUE`] only where
/// both sides' `=` is identity.
pub fn common_type(a: &str, b: &str) -> String {
    let t = common_type_of_names(a, b);
    if !is_opaque(&t) {
        return t;
    }
    let classes: Vec<&str> = [t.as_str(), a, b].into_iter().filter_map(coarse_class).collect();
    match classes.iter().find(|c| known_class(c)).or_else(|| classes.first()) {
        Some(class) => opaque_of_class(class),
        None => IDENTITY_OPAQUE.to_string(),
    }
}

/// The opaque name of a value of the class `class`, as [`coarse_class`] returns it: plain VARBINARY
/// for [`UNKNOWN_CLASS`], a [`COARSE_OPAQUE`] name for any other.
pub fn opaque_of_class(class: &str) -> String {
    if class == UNKNOWN_CLASS {
        "VARBINARY".to_string()
    } else {
        format!("{COARSE_OPAQUE}{class}")
    }
}

// Same reasoning as `map_type`: the opaque-wins arms are separate because they answer
// different questions about which side is opaque.
#[allow(clippy::if_same_then_else)]
fn common_type_of_names(a: &str, b: &str) -> String {
    if a == b {
        a.into()
    } else if is_temporal(a) || is_temporal(b) {
        temporal_common(a, b)
    } else if !is_builtin(a) {
        a.into()
    } else if !is_builtin(b) {
        b.into()
    } else if a == "REAL" || b == "REAL" {
        "REAL".into()
    } else if a == "VARCHAR" || b == "VARCHAR" {
        "VARCHAR".into()
    } else {
        "INTEGER".into()
    }
}

/// Whether `v` is a string literal: a nullary VARCHAR constant other than `NULL`. That is how the
/// lowering writes one, and how both provers read one.
///
/// Every caller asks in order to read the literal as Postgres does, at the type of what it meets.
/// To MySQL and to SQLite a string literal is a string, so in those dialects nothing is one here:
/// it is typed VARCHAR like any other string, and a conversion the database would make shows in
/// the plan ([`crate::mysql`], [`crate::sqlite`]).
pub(crate) fn is_string_literal(v: &Value) -> bool {
    crate::dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false })
        && ty_of(v) == "VARCHAR"
        && !is_null_lit(v)
        && v.get("operand").and_then(|o| o.as_array()).is_some_and(|a| a.is_empty())
        && v.get("operator").is_some_and(Value::is_string)
}

/// [`common_type`] of two operands, where a string literal takes the other operand's type, as
/// Postgres resolves an `unknown` literal: in `a = '01'` over an INTEGER `a`, `'01'` is read as an
/// integer, not `a` as text. [`common_type`] alone would rank VARCHAR above INTEGER and BOOLEAN and
/// compare `a::text` with `'01'` as strings, so `a = '1' AND NOT a = '01'` would reduce to `a = '1'`.
/// For every other type of `a` the two rules already agree.
fn common_type_of(l: &Value, r: &Value) -> String {
    match (is_string_literal(l), is_string_literal(r)) {
        (true, false) => ty_of(r),
        (false, true) => ty_of(l),
        _ => common_type(&ty_of(l), &ty_of(r)),
    }
}

/// A string literal read as a value of `ty`, where `ty` is INTEGER or BOOLEAN; `None` otherwise.
///
/// Postgres reads such a literal with the type's input function, before the query runs. Where the
/// text is one the reading below understands, the literal becomes that constant: `' +01 '` is the
/// integer `1` and `'yes'` is `TRUE`. Any other text -- one Postgres rejects, which fails the query
/// before it reads a row, or one only Postgres's fuller syntax accepts, such as `'0x1F'` -- stays a
/// `CAST` of the literal, which neither prover reads as a number: each parses a cast constant with a
/// grammar narrower than the one here, so nothing reaching it gets a value.
fn read_literal(v: &Value, ty: &str) -> Option<Value> {
    if !is_string_literal(v) || !matches!(ty, "INTEGER" | "BOOLEAN") {
        return None;
    }
    let text = v["operator"].as_str().unwrap_or_default();
    let constant = match ty {
        "INTEGER" => pg_integer(text).map(|n| n.to_string()),
        _ => pg_boolean(text).map(|b| if b { "TRUE" } else { "FALSE" }.to_string()),
    };
    Some(match constant {
        Some(c) => json!({ "operator": c, "operand": [], "type": ty }),
        None => json!({ "operator": "CAST", "operand": [v], "type": ty }),
    })
}

/// The whitespace Postgres's input functions skip around a value, as far as this reading accepts it.
/// Narrower than C's `isspace`, which they use; narrower only costs a constant.
fn pg_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The integer Postgres's `int8in` reads from `s`, for the decimal subset of its syntax: optional
/// surrounding whitespace, an optional sign and decimal digits. `None` for anything else, Postgres's
/// own extensions (`0x1F`, `1_000`) included, and for a value past `i64`.
fn pg_integer(s: &str) -> Option<i64> {
    let t = s.trim_matches(pg_space);
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<i64>().ok()
}

/// The boolean Postgres's `boolin` reads from `s`: after surrounding whitespace, case-insensitively,
/// a non-empty prefix of `true`, `false`, `yes` or `no`, at least two letters of `on` or `off`, or
/// `1` or `0`. `None` for anything else, which Postgres rejects.
fn pg_boolean(s: &str) -> Option<bool> {
    let t = s.trim_matches(pg_space).to_ascii_lowercase();
    let prefix_of = |word: &str| !t.is_empty() && word.starts_with(t.as_str());
    match t.as_bytes().first()? {
        b't' if prefix_of("true") => Some(true),
        b'f' if prefix_of("false") => Some(false),
        b'y' if prefix_of("yes") => Some(true),
        b'n' if prefix_of("no") => Some(false),
        b'o' if t.len() >= 2 && prefix_of("on") => Some(true),
        b'o' if t.len() >= 2 && prefix_of("off") => Some(false),
        b'1' if t.len() == 1 => Some(true),
        b'0' if t.len() == 1 => Some(false),
        _ => None,
    }
}

/// Position on Postgres's implicit-promotion chain among temporal types: DATE -> TIMESTAMP ->
/// TIMESTAMPTZ. TIME and INTERVAL are not on it; Postgres has no implicit cast between them and the
/// other three.
fn temporal_rank(t: &str) -> Option<u8> {
    match t {
        "DATE" => Some(0),
        "TIMESTAMP" => Some(1),
        "TIMESTAMPTZ" => Some(2),
        _ => None,
    }
}

/// Whether `t` is on Postgres's implicit-promotion chain among temporal types ([`temporal_rank`]): a
/// DATE, a TIMESTAMP or a TIMESTAMPTZ. Any two of them have a common type, the higher one, and a
/// value of the lower is converted to it by a [`convert`] call.
pub fn on_temporal_chain(t: &str) -> bool {
    temporal_rank(t).is_some()
}

/// [`common_type`] when at least one side is temporal.
///
/// Two types on the promotion chain meet at the higher one, as in Postgres (`d < ts` compares
/// `d::timestamp` with `ts`). A temporal type against a builtin wins: the builtin side is a string
/// literal, which Postgres reads as a value of the temporal type, or a NULL, which [`cast_to`]
/// relabels, or something Postgres would reject. Anything else -- TIME against a DATE, an INTERVAL
/// against a TIMESTAMP, a temporal type against an opaque one -- has no implicit cast in Postgres, and
/// the two sides meet at the opaque type, each through its own conversion. The result is never wrong
/// in the direction that matters: every crossing it asks for becomes a [`convert`] call.
fn temporal_common(a: &str, b: &str) -> String {
    match (temporal_rank(a), temporal_rank(b)) {
        (Some(x), Some(y)) => if x >= y { a } else { b }.into(),
        _ => {
            let (t, o) = if is_temporal(a) { (a, b) } else { (b, a) };
            if is_temporal(o) {
                "VARBINARY".into()
            } else if is_builtin(o) {
                t.into()
            } else {
                o.into()
            }
        }
    }
}

/// The name of the conversion from type `from` to type `to`: `q_conv_<from>_<to>`, lower-cased, with
/// the target's qualifier appended when it has one. `timestamp(0)` rounds away the fractional
/// seconds, so it is a different function from `timestamp`, and its name has to say so.
pub fn conv_name(from: &str, to: &str, qualifier: Option<&str>) -> String {
    let base = format!("q_conv_{}_{}", name_part(from).to_lowercase(), name_part(to).to_lowercase());
    match qualifier {
        Some(q) => format!("{base}_{q}"),
        None => base,
    }
}

/// Convert `v` to the type `to` across a temporal boundary: an application of the uninterpreted
/// function [`conv_name`]`(ty_of(v), to)`, never a `CAST`.
///
/// Not a `CAST` because provers downstream erase one. QED drops a cast between two types it
/// reads as the same sort, and it reads DATE, TIME and TIMESTAMP all as its integer sort; the
/// original SQLSolver, which sqleq-solver is ported from, drops every cast. An unknown function name survives both, and it is keyed on the source
/// type as well as the target: a date's and a timestamp's conversion to text are different functions
/// even where the two values are the same integer. A NULL is relabelled rather than converted, for
/// the reason [`cast_to`] gives.
///
/// This is the conversion nothing in the query wrote, the one a comparison or a `CASE` makes of its
/// operand. In the MySQL dialect it is named apart, `q_my_conv_<from>_<to>`: MySQL converts there
/// too, by rules of its own (a string beside a `DATE` column is read as a date in a comparison,
/// and the `DATE` as a string in a `COALESCE`), so it is not the function a typed literal's
/// `q_conv_varchar_date` is, and [`crate::mysql::check_plan`] refuses it. In the SQLite dialect
/// it is named apart as well, `q_lite_conv_<from>_<to>`: no column of a typed row holds a date
/// that is not a string, so nothing SQLite computes is that conversion, and
/// [`crate::sqlite::check_plan`] refuses it.
pub fn convert(v: Value, to: &str) -> Value {
    let implicit = match crate::dialect::current() {
        crate::Dialect::Postgres => None,
        crate::Dialect::MySql => Some(crate::mysql::IMPLICIT),
        crate::Dialect::Sqlite => Some(crate::sqlite::IMPLICIT),
    };
    if let Some(implicit) = implicit.filter(|_| !is_null_lit(&v)) {
        let name = format!("{implicit}{}_{}", name_part(&ty_of(&v)).to_lowercase(), name_part(to).to_lowercase());
        return json!({ "operator": name, "operand": [v], "type": to });
    }
    convert_qualified(v, to, None)
}

fn convert_qualified(mut v: Value, to: &str, qualifier: Option<&str>) -> Value {
    if is_null_lit(&v) {
        v["type"] = json!(to);
        return v;
    }
    json!({ "operator": conv_name(&ty_of(&v), to, qualifier), "operand": [v], "type": to })
}

/// The qualifier of an explicit temporal cast target, as a name-safe suffix: the precision of
/// `TIMESTAMP(3)` (`p3`), or the fields of `INTERVAL DAY TO SECOND`. `None` for an unqualified target.
fn cast_qualifier(spelled: &str) -> Option<String> {
    if let (Some(i), Some(j)) = (spelled.find('('), spelled.find(')')) {
        let digits: String = spelled[i + 1..j].chars().filter(|c| c.is_ascii_digit()).collect();
        return Some(format!("p{digits}"));
    }
    let rest = spelled.strip_prefix("INTERVAL")?.trim();
    (!rest.is_empty()).then(|| {
        rest.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
    })
}

/// The key a conversion the query wrote carries until the plan is emitted ([`written`]).
pub const WRITTEN: &str = "written";

/// Mark `cast`, a conversion to a `numeric` or to an opaque type, or one to or from a date or a
/// time, as one the query wrote: the plan has a conversion of its own of each kind, and a
/// parameter beside it takes its type from which of the two it is.
///
/// The plan spells `a::numeric / 2.0` and `a / 2.0` as one term, a `CAST` of `a` under the
/// division, and to a prover they are one. They are not one to the typing of a parameter beside
/// them: `a::numeric / $1` makes an untyped `$1` a `numeric`, and `a / $1` an integer, whose
/// division truncates. [`crate::param_types::refuse_order_read`] reads the mark for that, and
/// [`forget_written`] takes it off before the plan is emitted, and wherever a term is read as
/// text: the name of a coercion spelled from the value beside it ([`opaque_cast_name`]) and the
/// plans a lock clause is compared by. A conversion with no mark is read as one the query did not
/// write, which is the reading that refuses more.
///
/// Until then a marked cast is not equal to the unmarked one, so `SELECT a::numeric / 2.0 ...
/// GROUP BY a / 2.0`, which Postgres accepts as one expression, is refused as ungrouped.
fn written(mut cast: Value) -> Value {
    let ty = ty_of(&cast);
    // Only where the pair can have a parameter, which the mark is read beside: the other dialects
    // read none, and they match the casts they read by shape.
    let postgres = matches!(crate::dialect::current(), crate::Dialect::Postgres);
    let conversion = cast.get("operator").and_then(Value::as_str).is_some_and(|op| op.starts_with("q_conv_"));
    if postgres && (ty == "REAL" || is_opaque(&ty) || conversion) {
        cast[WRITTEN] = json!(true);
    }
    cast
}

/// Take every [`WRITTEN`] mark off `v`.
pub fn forget_written(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove(WRITTEN);
            m.values_mut().for_each(forget_written);
        }
        Value::Array(a) => a.iter_mut().for_each(forget_written),
        _ => {}
    }
}

/// Lower an explicit `CAST(v AS dt)`.
///
/// A cast that touches no temporal type lowers to a `CAST` node as it always has. One that does is a
/// [`convert`] call -- including a literal's, so `'2024-01-01'::date` and `'2024-01-01'::timestamp`
/// are two different terms -- except a cast to the operand's own type with no qualifier, which is the
/// identity and is dropped.
///
/// The qualifier is read off the target as Postgres reads it ([`cast_target_spelling`]), so a bare
/// `char` has the length it has, one: `d::char` over a date is the first character of its text,
/// and `d::bpchar` all of it.
pub fn lower_cast(v: Value, dt: &DataType) -> Value {
    let target = map_type(dt);
    let from = ty_of(&v);
    if !is_temporal(&target) && !is_temporal(&from) {
        if let Some(name) = named_cast(dt, &target) {
            return written(json!({ "operator": name, "operand": [v], "type": target }));
        }
        return written(cast_node(v, &target));
    }
    let qualifier = cast_qualifier(&cast_target_spelling(&format!("{dt}")).to_uppercase());
    if from == target && qualifier.is_none() {
        return v;
    }
    written(convert_qualified(v, &target, qualifier.as_deref()))
}

/// The function a non-temporal cast lowers to where a bare `CAST` would say too little, named after
/// the target's full spelling (`varchar(2)` -> `q_cast_varchar_2`, `int[]` -> `q_cast_int_array`);
/// `None` where a `CAST` to the IR type is exact.
///
/// A `CAST` between equal IR types is the identity to a prover, and two kinds of target map to an IR
/// type that does not say what the cast computes:
///
/// * a qualified one. A typmod is a computation the IR type does not carry: `varchar(2)` truncates
///   and `numeric(10,2)` rounds, yet both map to the type an unqualified target maps to. A bare
///   `char` is one: the grammar reads it as `character(1)`, which truncates to one character;
/// * an opaque one. VARBINARY carries every array type and the binary ones, so `ys::int[]` over a
///   `text[]` would read as `ys`, while it parses each element;
/// * one of the [`UNFAITHFUL`] types. Each carries its arrays under its own name
///   ([`unfaithful_type`]), so `s::bpchar[]`, which parses `s` as an array, would be the cast
///   `s::bpchar` is, which keeps the string (#327).
///
/// The spelling is the target's as Postgres reads it ([`cast_target_spelling`]), and it is that
/// spelling that says whether the target is qualified. [`cast_name`] is
/// not one-to-one over a quote, so `cs::"bit"[]`, which leaves each element as it is, would be the
/// `q_cast_bit_array` that `cs::bit[]` is, which truncates each to one bit. A spelling that keeps a
/// quote is written out in full instead, as a column's declared type is ([`opaque_cast_name`]).
fn named_cast(dt: &DataType, target: &str) -> Option<String> {
    let spelled = cast_target_spelling(&format!("{dt}"));
    let unfaithful = UNFAITHFUL.iter().any(|(t, _)| *t == target);
    (spelled.contains('(') || is_opaque(target) || unfaithful).then(|| {
        if spelled.contains('"') {
            escaped_cast_name(&Value::String(spelled))
        } else {
            cast_name(&spelled)
        }
    })
}

/// The name of the cast function to the type spelled `spelled`: `q_cast_` and the spelling, lower
/// case, with `[]` as `array` and every other character that is not a letter or a digit as `_`.
fn cast_name(spelled: &str) -> String {
    let spelled = spelled.to_lowercase().replace("[]", " array");
    let safe: String = spelled.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("q_cast_{}", safe.split('_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_"))
}

/// Whether two column types are two *different temporal types*. Where a relation-shaped construct
/// (a set operation, a `VALUES` list) would pair such columns without any comparison to hang a
/// conversion on, the values of two units would share one column.
///
/// A temporal type against a non-temporal one is not a mismatch here. That pairing is exactly what
/// the INTEGER a temporal type used to be met in the same place -- an untyped parameter in a `UNION`
/// branch is opaque, and a NULL is an INTEGER -- and the prover reads it the same way now as then.
pub fn temporal_mismatch(a: &str, b: &str) -> bool {
    a != b && is_temporal(a) && is_temporal(b)
}

/// Whether a column whose type a construct takes from its first branch or row, `first` (a set
/// operation, a `VALUES` list), would hold under it a value of type `other` whose `=` is not identity
/// while `first`'s is, or one of a class the frontend knows the operations of ([`known_class`]) while
/// `first` is of a type it does not know. A read of the column would take the value for one whose `=`
/// is identity, so [`crate::equality`] would let through an operation that tells two equal values
/// apart, or for one that is not a float, so `sum` over it would not be refused as adding in
/// floating point.
///
/// A value of a type the frontend does not know under a column of a date, time or timestamp type, or
/// of `boolean`, hides nothing. Postgres gives the column one type for all its branches or rows, of
/// the first one's category, and fails the query otherwise; in these two categories every type's `=`
/// is identity (`timetz`'s too), so whatever the value is, it is one of those, an untyped parameter
/// or literal included.
pub fn hides_coarse(first: &str, other: &str) -> bool {
    match (coarse_class(first), coarse_class(other)) {
        (None, Some(o)) => known_class(o) || !matches!(first, "DATE" | "TIME" | "TIMESTAMP" | "TIMESTAMPTZ" | "BOOLEAN"),
        (Some(f), Some(o)) => !known_class(f) && known_class(o),
        _ => false,
    }
}

/// Coerce the left operand of `x IN (subquery)` to the type of the subquery's column, which is
/// what Postgres does when that column is the higher type (`d IN (SELECT ts ..)` compares
/// `d::timestamp`, `i IN (SELECT a / 2.0 ..)` compares `i::numeric`). `Err` names the pair when the
/// conversion would have to go on the subquery's side instead, which the lowering cannot reach from
/// here.
///
/// Every pair of types, not only temporal ones: the QED prover equates the operand with the
/// subquery's column and asserts that the two have one sort, so any mismatch left here panics it. A
/// `NULL` is relabelled and a string literal read at the column's type, as in a comparison.
///
/// `column` stands for the subquery's column in naming a conversion into an opaque type
/// ([`cast_into`]): the subquery itself and the column's position in it, since its type is decided
/// by them and the IR type does not say which opaque type it is.
pub fn coerce_in_operand(x: Value, col_ty: &str, column: &Value) -> std::result::Result<Value, String> {
    let xt = ty_of(&x);
    if xt == col_ty || (is_opaque(&xt) && is_opaque(col_ty)) {
        return Ok(x);
    }
    if is_null_lit(&x) || is_string_literal(&x) {
        return Ok(cast_into(x, col_ty, column));
    }
    // Compared as the provers read the two types: a `numeric` operand against an opaque column
    // meets it at VARBINARY, under the name that says what it was ([`common_type`]).
    let ct = common_type(&xt, col_ty);
    if name_part(&ct) == name_part(col_ty) {
        Ok(cast_into(x, &ct, column))
    } else {
        Err(format!("{xt} compared with a subquery column of type {col_ty}"))
    }
}

/// Whether `v` is the nullary `NULL` constant.
///
/// The name alone decides it, and that is sound only because nothing else is ever a nullary node
/// named `NULL`: [`string_literal`] does not emit the string `'NULL'` as one. The type cannot decide
/// it, since a NULL is relabelled to whatever type it is coerced to.
pub(crate) fn is_null_lit(v: &Value) -> bool {
    v.get("operator").and_then(|o| o.as_str()) == Some("NULL")
        && v.get("operand").and_then(|o| o.as_array()).is_some_and(|a| a.is_empty())
}

/// Whether `v` is a NULL the input wrote bare, with no type of its own: the lowering spells such a
/// NULL INTEGER ([`lower_value`](crate::lower)), and keeps it a nullary `NULL`. A NULL the input gave
/// a type, `NULL::numeric` or `NULL::integer` alike, is a `CAST` over that constant
/// ([`lower_cast`]), not a nullary `NULL`, and votes for its type as a value of that type would; so
/// does the NULL that stands for a typed column (`__sqleq_null_of` in `lower`), which is typed as
/// the column is. Only a NULL a coercion relabelled ([`cast_to`]) is a nullary `NULL` of another
/// type, and the resolutions that ask here run before any.
pub(crate) fn is_bare_null(v: &Value) -> bool {
    is_null_lit(v) && ty_of(v) == "INTEGER"
}

/// The NULL that stands for a value of type `t` the frontend itself writes, as opposed to one the
/// input wrote. A NULL of type INTEGER is spelled as the input's own `NULL::integer` is, a `CAST`
/// over the nullary constant, so that [`is_bare_null`] does not take it for an untyped NULL and a
/// string literal beside it does not decide the type of its call. Of any other type it is the
/// nullary `NULL` relabelled, which is what [`cast_to`] makes of one: a `CAST` of the INTEGER NULL
/// would stop testing as null.
pub(crate) fn typed_null(t: &str) -> Value {
    let nullary = json!({ "operator": "NULL", "operand": [], "type": t });
    if t == "INTEGER" {
        return json!({ "operator": "CAST", "operand": [nullary], "type": "INTEGER" });
    }
    nullary
}

/// Wrap `v` in a CAST to `ct` unless it already has that type. A crossing that involves a temporal
/// type is a [`convert`] call instead; see the module docs. A string literal cast to INTEGER or
/// BOOLEAN is read as one ([`read_literal`]).
pub fn cast_to(mut v: Value, ct: &str) -> Value {
    // Two names for VARBINARY are one type to the provers ([`COARSE_OPAQUE`]), and a cast between
    // them would be a node neither reads.
    if ty_of(&v) == ct || (is_opaque(&ty_of(&v)) && is_opaque(ct)) {
        return v;
    }
    if is_temporal(&ty_of(&v)) || is_temporal(ct) {
        return convert(v, ct);
    }
    if let Some(read) = read_literal(&v, ct) {
        return read;
    }
    // NULL is a *typed nullary constant* to the prover (`Op("NULL", [], ty)`), and it recognises a
    // value as null by comparing against the constant of that same type. Casting instead of
    // relabelling would produce `CAST(NULL_INTEGER AS REAL)`, which the prover evaluates to
    // `int_to_real(NULL_INTEGER)` — a term that is no longer *equal* to `NULL_REAL`, so it stops
    // testing as null. Relabelling is both correct (the null of type `ct` is what was meant) and
    // what keeps `IS NULL` and the aggregates' null-skipping working through a CASE branch.
    if is_null_lit(&v) {
        v["type"] = json!(ct);
        return v;
    }
    cast_node(v, ct)
}

/// Coerce two comparison operands to a common type so the prover doesn't hit a z3 sort mismatch.
/// Numeric mismatches (INTEGER vs REAL) are left for the prover's own promotion. Sound: the same
/// cast is applied deterministically on both queries, and CAST is a faithful uninterpreted coercion.
/// A string literal takes the other operand's type ([`common_type_of`]).
pub fn coerce_cmp(l: Value, r: Value) -> (Value, Value) {
    let (a, b) = (ty_of(&l), ty_of(&r));
    if a == b || (is_num(&a) && is_num(&b)) {
        return (l, r);
    }
    // To MySQL a date written out in a string, compared with a date, is that date.
    if let Some(r) = crate::mysql::compared_date(&r, &a) {
        return (l, r);
    }
    if let Some(l) = crate::mysql::compared_date(&l, &b) {
        return (l, r);
    }
    let ct = common_type_of(&l, &r);
    let lc = cast_into(l.clone(), &ct, &r);
    (lc, cast_into(r, &ct, &l))
}

/// Build a comparison/equality operator (BOOLEAN result) with operand type coercion.
pub fn make_cmp(opstr: &str, l: Value, r: Value) -> Value {
    let (l, r) = coerce_cmp(l, r);
    json!({ "operator": opstr, "operand": [l, r], "type": "BOOLEAN" })
}

/// Build an arithmetic / concatenation operator with operand type coercion.
///
/// `num_ty` is the numeric result type the operator would have on numbers (INTEGER, REAL, VARCHAR
/// for `||`). An operand of a temporal type takes Postgres's own operator table instead
/// ([`temporal_arith`]).
///
/// Two rows of the numeric table are not native either, because the provers would read them as
/// exact arithmetic that Postgres does not compute, and each is an uninterpreted
/// `q_arith_<op>_<left>_<right>` function, deterministic, so both queries get the same one:
///
/// * any operator but `||` over an opaque operand, with the opaque type as its result. A float is
///   opaque, and float addition is not associative: `(0.1 + 0.2) + 0.3` is `0.6000000000000001`
///   and `0.1 + (0.2 + 0.3)` is `0.6`. So is a range, whose `+` is union. A native `+` would let a
///   prover reassociate or cancel them, and one typed INTEGER over an opaque operand is ill-sorted.
/// * `/` over a REAL operand, which is `numeric` division. It rounds to a finite scale, so
///   `x / 3.0 * 3.0` is not `x`. Both operands are converted to REAL first, as Postgres does, so
///   `a / 2.0` and `a::numeric / 2.0` are one term.
///
/// A string literal operand of anything but `||` against an INTEGER is read as an integer, as in a
/// comparison: `a + '1'` adds the integer `1`. ([`common_type`] would make it text, and every other
/// type already wins over a literal there.)
///
/// Integer `/` and `%` are never native either ([`integer_arith`]).
pub fn make_arith(opstr: &str, l: Value, r: Value, num_ty: &str) -> Value {
    // MySQL's `/`, `DIV` and `%`, over the operands as written.
    if let Some(call) = crate::mysql::arith(opstr, &l, &r) {
        return call;
    }
    // SQLite's arithmetic, which is NULL of a zero divisor and a float past 64 bits.
    if let Some(call) = crate::sqlite::arith(opstr, &l, &r) {
        return call;
    }
    let int = |v: &Value| opstr != "||" && ty_of(v) == "INTEGER";
    let (l, r) = match (is_string_literal(&l), is_string_literal(&r)) {
        (true, false) if int(&r) => (cast_to(l, "INTEGER"), r),
        (false, true) if int(&l) => (l, cast_to(r, "INTEGER")),
        _ => (l, r),
    };
    let (a, b) = (ty_of(&l), ty_of(&r));
    if is_temporal(&a) || is_temporal(&b) {
        return temporal_arith(opstr, l, r);
    }
    if opstr != "||" && !(is_builtin(&a) && is_builtin(&b)) {
        let ct = common_type(&a, &b);
        let ty = if is_builtin(&ct) { num_ty } else { &ct };
        return json!({ "operator": arith_symbol(opstr, &a, &b), "operand": [l, r], "type": ty });
    }
    if opstr == "/" && is_num(&a) && is_num(&b) && (a == "REAL" || b == "REAL") {
        return json!({
            "operator": arith_symbol("/", "REAL", "REAL"),
            "operand": [cast_to(l, "REAL"), cast_to(r, "REAL")],
            "type": "REAL"
        });
    }
    // `||` is text concatenation only over text and the other builtin scalars, and there it is
    // strict. Over anything opaque it may be something else: array `||` is not strict
    // (`'{a}' || NULL` is `{a}`), so the native operator, which provers read as strict text
    // concatenation, would make `(a || $1) IS NULL` mean `a IS NULL OR $1 IS NULL`. Such an `||` is
    // a function named after both operand types.
    if opstr == "||" && !(is_builtin(&a) && is_builtin(&b)) {
        return json!({
            "operator": format!(
                "q_op_concat_{}_{}",
                name_part(&a).to_lowercase(),
                name_part(&b).to_lowercase()
            ),
            "operand": [l, r],
            "type": "VARBINARY"
        });
    }
    if a == b || (is_num(&a) && is_num(&b)) {
        return integer_arith(opstr, l, r, num_ty);
    }
    let ct = common_type(&a, &b);
    let ty = if is_builtin(&ct) { num_ty } else { &ct };
    let lc = cast_into(l.clone(), &ct, &r);
    integer_arith(opstr, lc, cast_into(r, &ct, &l), ty)
}

/// `l op r` of result type `ty`: the native operator, except an INTEGER `/` or `%`.
///
/// Those two are the uninterpreted functions `q_arith_div_<l>_<r>` and `q_arith_mod_<l>_<r>`, named
/// like [`temporal_arith`]'s, because a prover's integer division is not Postgres's. Postgres
/// truncates toward zero and gives `%` the sign of the dividend: `-7 / 2` is `-3` and `-7 % 2` is
/// `-1`. QED reads an INTEGER `/` as z3's `div`, which SMT-LIB defines as Euclidean division
/// (`-7 div 2` is `-4`), and has a z3 `mod` ready for `%`, which is never negative. A function is
/// sound whatever the prover knows about division: the real operator is one of its interpretations.
fn integer_arith(op: &str, l: Value, r: Value, ty: &str) -> Value {
    let name = match op {
        "/" if ty == "INTEGER" => "div",
        "%" if ty == "INTEGER" => "mod",
        _ => return json!({ "operator": op, "operand": [l, r], "type": ty }),
    };
    let operator = format!("q_arith_{name}_{}_{}", ty_of(&l).to_lowercase(), ty_of(&r).to_lowercase());
    json!({ "operator": operator, "operand": [l, r], "type": ty })
}

/// [`make_arith`] with a temporal operand: Postgres's operator table, split by whether the result
/// is linear in one unit.
///
/// Only `||` stays native: it converts its temporal side to text and concatenates.
///
/// Every other row is an uninterpreted function named after the operator and both operand types,
/// `q_arith_<op>_<left>_<right>`, with the result type Postgres gives it. That includes
/// `date ± integer` and `date - date`, which look like arithmetic on counts of days and are not:
/// Postgres leaves `infinity` unchanged under `+`, so `'infinity'::date + 1 = 'infinity'`, and raises
/// an error for `infinity - date`. It includes all interval arithmetic: an interval may count months,
/// and months have no fixed length, so `ts + iv - iv` is not `ts` (2024-01-31 plus a month, minus a
/// month, is 2024-01-29). And it includes rows Postgres rejects, such as `timestamp + integer`, which
/// come out as a function nothing else uses. A function is sound for all of these: it is
/// deterministic and both queries get the same one.
fn temporal_arith(op: &str, l: Value, r: Value) -> Value {
    let (a, b) = (ty_of(&l), ty_of(&r));
    let native = |ty: &str, l: Value, r: Value| json!({ "operator": op, "operand": [l, r], "type": ty });
    match (op, a.as_str(), b.as_str()) {
        ("||", ..) => native("VARCHAR", cast_to(l, "VARCHAR"), cast_to(r, "VARCHAR")),
        _ => {
            let ty = temporal_arith_type(op, &a, &b);
            json!({ "operator": arith_symbol(op, &a, &b), "operand": [l, r], "type": ty })
        }
    }
}

/// `q_arith_<op>_<left>_<right>`: the uninterpreted function an arithmetic operator over the types
/// `a` and `b` becomes, with each type's name reduced to lower-case letters, digits and `_`.
fn arith_symbol(op: &str, a: &str, b: &str) -> String {
    let name = match op {
        "+" => "add",
        "-" => "sub",
        "*" => "mul",
        "/" => "div",
        "%" => "mod",
        other => other,
    };
    let safe = |t: &str| -> String {
        name_part(t).to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
    };
    format!("q_arith_{name}_{}_{}", safe(a), safe(b))
}

/// The result type Postgres gives a temporal operator that [`temporal_arith`] leaves uninterpreted,
/// or VARBINARY for a combination Postgres rejects.
fn temporal_arith_type(op: &str, a: &str, b: &str) -> &'static str {
    let ts = |t: &str| matches!(t, "TIMESTAMP" | "TIMESTAMPTZ");
    let num = |t: &str| is_num(t);
    match (op, a, b) {
        ("+" | "-", "TIMESTAMP", "INTERVAL") | ("+", "INTERVAL", "TIMESTAMP") => "TIMESTAMP",
        ("+" | "-", "TIMESTAMPTZ", "INTERVAL") | ("+", "INTERVAL", "TIMESTAMPTZ") => "TIMESTAMPTZ",
        ("+" | "-", "DATE", "INTEGER") | ("+", "INTEGER", "DATE") => "DATE",
        ("-", "DATE", "DATE") => "INTEGER",
        ("+" | "-", "DATE", "INTERVAL") | ("+", "INTERVAL", "DATE") => "TIMESTAMP",
        ("+", "DATE", "TIME") | ("+", "TIME", "DATE") => "TIMESTAMP",
        ("-", x, y) if ts(x) && x == y => "INTERVAL",
        ("-", "TIME", "TIME") => "INTERVAL",
        ("+" | "-", "TIME", "INTERVAL") | ("+", "INTERVAL", "TIME") => "TIME",
        ("+" | "-", "INTERVAL", "INTERVAL") => "INTERVAL",
        ("*", "INTERVAL", x) | ("*", x, "INTERVAL") if num(x) => "INTERVAL",
        ("/", "INTERVAL", x) if num(x) => "INTERVAL",
        _ => "VARBINARY",
    }
}

/// Build a `CASE` from the prover's flat `cond, result, .., else` operand list, coercing every
/// result branch to one common type.
///
/// SQL already requires the branches of a `CASE` to share a type, and the prover requires it too:
/// the node's z3 sort comes from the branches, so a `CASE` mixing sorts is ill-formed. Where our
/// inferred branch types disagree (again, usually an opaque placeholder against a builtin) we pick
/// the common type and cast each branch to it rather than letting the first branch's type stand in
/// for all of them.
///
/// The operand count is forced odd. The prover reads the two `CASE` forms off the parity — odd is
/// the searched form `[cond, body]*, else`, **even is the simple form** `input, [val, body]*, else`
/// — so handing it an even list does not mean "searched CASE with no ELSE", it silently reinterprets
/// operand 0 as a scrutinee. An absent ELSE is `NULL`, and that is what gets appended.
pub fn make_case(mut ops: Vec<Value>) -> Value {
    if ops.len().is_multiple_of(2) {
        ops.push(json!({ "operator": "NULL", "operand": [], "type": "INTEGER" }));
    }
    let n = ops.len();
    // Layout is `[cond, result]*, else`: results sit at the odd indices, the ELSE at the end.
    let mut res: Vec<usize> = (1..n).step_by(2).collect();
    if n % 2 == 1 {
        res.push(n - 1);
    }
    // A string literal branch takes the type of the others, as in a comparison ([`common_type_of`]),
    // unless every other branch is a literal or a NULL, where Postgres makes the CASE text. A bare
    // NULL has no type of its own in Postgres either ([`is_bare_null`]): it takes the others', so
    // `CASE WHEN c THEN FALSE ELSE NULL END` is a boolean. A NULL of another type was cast to it,
    // and votes for it as a value of that type would.
    let typed: Vec<usize> =
        res.iter().copied().filter(|&i| !is_string_literal(&ops[i]) && !is_bare_null(&ops[i])).collect();
    let voters = if typed.is_empty() { res.clone() } else { typed };
    let ct = voters
        .iter()
        .map(|&i| ty_of(&ops[i]))
        .reduce(|a, b| common_type(&a, &b))
        .unwrap_or_else(|| "INTEGER".to_string());
    // A branch coerced into an opaque type is converted as the branch that gave it that type would
    // be compared ([`cast_into`]).
    let like = voters.iter().find(|&&i| is_opaque(&ty_of(&ops[i]))).or(voters.first()).map(|&i| ops[i].clone());
    for &i in &res {
        let v = ops[i].take();
        ops[i] = match &like {
            Some(l) => cast_into(v, &ct, l),
            None => cast_to(v, &ct),
        };
    }
    // Conditions are predicates and must be boolean-sorted.
    for i in (0..n.saturating_sub(1)).step_by(2) {
        ops[i] = coerce_bool(ops[i].take());
    }
    json!({ "operator": "CASE", "operand": ops, "type": ct })
}

/// Operators whose result sort the prover derives from their operands. Relabelling one of these
/// without touching its operands would leave the node ill-sorted, so [`coerce_bool`] casts instead.
fn is_structural(op: &str) -> bool {
    matches!(op, "CASE" | "CAST" | "+" | "-" | "*" | "/" | "%" | "||")
}

/// Logical negation. Over one of the six native comparisons it is that comparison's negator over the
/// same operands instead: `NOT (a = b)` is `a <> b`, `NOT (a < b)` is `a >= b`, `NOT (a <= b)` is
/// `a > b`, and each of the other three the other way round.
///
/// Each is the negator Postgres declares for the comparison (`pg_operator.oprnegate`), and the two
/// agree under three-valued logic: on two non-NULL operands one is true exactly where the other is
/// false, and on a NULL operand both are NULL. So they agree in a select list as well as in a
/// `WHERE`. A prover that reads the six as one order and its equality loses nothing by it, and one
/// that gives each its own predicate, as `sqleq-solver` gives `<>` one that it never relates to
/// `=`, can then prove `NOT (a = 1)` equal to `a <> 1`, since the two are one term.
///
/// Only where the comparison is its operands' type's own ([`negator_holds`]). Everything else stays
/// a `NOT`, and that includes every predicate that is not one of the six: `q_str_lt` and `q_str_le`
/// (an order of strings under a collation the frontend does not know, [`crate::collation`]),
/// `IS DISTINCT FROM`, which is never NULL, `LIKE`, `IN`, and the quantified `= ANY` and `<> ALL`.
pub fn not_bool(v: Value) -> Value {
    match negated_comparison(&v) {
        Some(c) => c,
        None => json!({ "operator": "NOT", "operand": [v], "type": "BOOLEAN" }),
    }
}

/// `v`'s negator, as [`not_bool`] puts it for `NOT v`: `None` unless `v` is one of the six native
/// comparisons, over two operands whose types [`negator_holds`] admits.
fn negated_comparison(v: &Value) -> Option<Value> {
    let negator = match v.get("operator")?.as_str()? {
        "=" => "<>",
        "<>" => "=",
        "<" => ">=",
        ">=" => "<",
        "<=" => ">",
        ">" => "<=",
        _ => return None,
    };
    let [l, r] = v.get("operand")?.as_array()?.as_slice() else { return None };
    // The type an operand is annotated with, not [`ty_of`]'s INTEGER for one that has none.
    let (a, b) = (l.get("type")?.as_str()?, r.get("type")?.as_str()?);
    negator_holds(a, b).then(|| json!({ "operator": negator, "operand": [l, r], "type": "BOOLEAN" }))
}

/// Whether a native comparison between operands of the types `a` and `b`, as [`make_cmp`] leaves
/// them, is an operator of one total order and its equality, so that [`not_bool`] may put its
/// negator for `NOT` over it: an order of the type's values, or of the classes its `=` makes, under
/// which `<>` is the negation of `=`, `>=` of `<` and `>` of `<=`. An allowlist, each entry checked
/// on Postgres 17 over `NULL` and the values at the ends of its order:
///
/// * INTEGER and REAL, in any mix: the integer types and `numeric`. An integer is compared with a
///   `numeric` as a `numeric`. `numeric` orders `NaN` and the infinities with the numbers (`NaN`
///   above `Infinity`, and equal to itself), and its `=` is the order's equality, though not
///   identity: `2.0 = 2.00`.
/// * VARCHAR against VARCHAR: text. Its `=` and `<>` are negators under every collation. An order
///   comparison of two strings is native only under `C` or `POSIX` ([`crate::collation::compare`]),
///   whose order is that of the bytes, and is `q_str_lt` or `q_str_le` under any other.
/// * BOOLEAN against BOOLEAN, ordered `false < true`.
/// * DATE, TIME, TIMESTAMP, TIMESTAMPTZ and INTERVAL, each against itself: the bounded total orders
///   the module docs describe, `-infinity` and `infinity` included, and for INTERVAL an order of
///   classes (`'1 day' = '24 hours'`). Two different temporal types meet in a comparison only
///   through a [`convert`] call on one side, so they are never its two operands.
///
/// Not an operand of a type the IR does not model: an opaque one (VARBINARY, whatever the frontend
/// calls it), or one that keeps its own name, such as `uuid`, an enum or a range. Their operators are
/// declarations the frontend does not read, and some are not one another's negators: `point` has no
/// `=`, and its `<>` negates `~=`; `path` has `=`, `<`, `<=`, `>` and `>=`, no `<>`, and names no
/// negator for any of them. A float is opaque too, though its order would do: Postgres orders `NaN`
/// above every other float, and calls it equal to itself. Nor an [`UNFAITHFUL`] type.
fn negator_holds(a: &str, b: &str) -> bool {
    (is_num(a) && is_num(b))
        || (a == b && matches!(a, "VARCHAR" | "BOOLEAN" | "DATE" | "TIME" | "TIMESTAMP" | "TIMESTAMPTZ" | "INTERVAL"))
}

/// In a predicate position the prover requires a BOOLEAN-typed expression (it panics otherwise).
/// A leaf operator/function used as a predicate (e.g. an undeclared `ST_DWITHIN(...)`) whose inferred
/// type isn't boolean is retyped BOOLEAN here — semantically correct (it *is* a predicate) and sound
/// (a shared uninterpreted boolean symbol, used identically on both sides). Column refs are left
/// alone (the prover types them from the schema and ignores the annotation).
pub fn coerce_bool(mut v: Value) -> Value {
    if ty_of(&v) == "BOOLEAN" {
        return v;
    }
    match v.get("operator").and_then(|o| o.as_str()) {
        // Relabelling a structural operator would contradict its own operands, so coerce it with an
        // explicit CAST — the same faithful uninterpreted coercion [`coerce_cmp`] uses.
        Some(op) if is_structural(op) => cast_to(v, "BOOLEAN"),
        Some(_) => {
            v["type"] = json!("BOOLEAN");
            v
        }
        None => v,
    }
}

/// A numeric literal as a constant: `INTEGER` when Postgres types it `integer` or `bigint`, `REAL`
/// (Postgres's `numeric`) otherwise.
///
/// Postgres types a literal with no `.` and no exponent as an integer while it fits `bigint`, and
/// every other one, `1e-5` and `9223372036854775808` included, as `numeric`. The emitted text is the
/// one Postgres prints: no `_` separators, no leading zeros, and as many fraction digits as the
/// literal's scale (`.5` is `0.5`, `1.50e1` is `15.0`, `1e1` is `10`, `1_000` is `1000`).
///
/// A `numeric` value QED cannot read exactly (see [`qed_reads_exactly`]) is not a constant at all:
/// it is `q_numeric('<text>')`, one uninterpreted function applied to the literal's text. A prover
/// knows nothing of `q_numeric` but that it is a function, so the literal's real value is one of the
/// readings it has to prove the pair under: a proof holds for the literal, and only arithmetic on it
/// is lost.
///
/// `Err` names a literal this cannot read: one not in Postgres's numeric grammar, or one whose
/// exponent is past ±1000.
pub fn number_literal(text: &str) -> std::result::Result<Value, String> {
    let n = Numeral::parse(text).ok_or_else(|| format!("numeric literal {text}"))?;
    if !n.numeric {
        if let Ok(i) = n.text.parse::<i64>() {
            return Ok(json!({ "operator": i.to_string(), "operand": [], "type": "INTEGER" }));
        }
    }
    if qed_reads_exactly(&n.int, &n.frac) {
        return Ok(json!({ "operator": n.text, "operand": [], "type": "REAL" }));
    }
    let text = json!({ "operator": n.text, "operand": [], "type": "VARCHAR" });
    Ok(json!({ "operator": "q_numeric", "operand": [text], "type": "REAL" }))
}

/// A string literal as a constant.
///
/// A string whose text lowercases to `null` is the one exception, because a nullary node with that
/// name is SQL NULL to the provers (see the module docs). It is emitted as its first
/// character concatenated with the rest: `'null'` is `'n' || 'ull'`, which is the same string in
/// any reading of `||`, and spelled with two constants neither of which is `null`. Only the
/// spelling changes, so `'null'` and `'NULL'` stay two different strings.
pub fn string_literal(s: &str) -> Value {
    let constant = |t: &str| json!({ "operator": t, "operand": [], "type": "VARCHAR" });
    if s.to_lowercase() != "null" {
        return constant(s);
    }
    let first = s.chars().next().map_or(0, char::len_utf8);
    let (head, tail) = s.split_at(first);
    json!({ "operator": "||", "operand": [constant(head), constant(tail)], "type": "VARCHAR" })
}

/// A numeric literal's text, read the way Postgres reads it.
struct Numeral {
    /// Postgres types it `numeric` rather than as an integer: it has a `.` or an exponent.
    numeric: bool,
    /// The digits before the point, without leading zeros (`"0"` if none are left).
    int: String,
    /// The digits after the point, as many as the literal's scale.
    frac: String,
    /// `int`, and `.` and `frac` if the scale is not zero: the text Postgres prints.
    text: String,
}

impl Numeral {
    /// `None` unless `text` is `digits [. digits] [e [+-] digits]` with at least one mantissa digit,
    /// after the `_` digit separators Postgres 16 admits are dropped.
    fn parse(text: &str) -> Option<Numeral> {
        let text: String = text.chars().filter(|&c| c != '_').collect();
        let (mantissa, exp) = match text.find(['e', 'E']) {
            Some(i) => (&text[..i], Some(&text[i + 1..])),
            None => (text.as_str(), None),
        };
        let numeric = mantissa.contains('.') || exp.is_some();
        let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if int.len() + frac.len() == 0 || !digits(int) || !digits(frac) {
            return None;
        }
        let exp: i64 = match exp {
            None => 0,
            Some(e) => {
                let body = e.strip_prefix(['+', '-']).unwrap_or(e);
                if body.is_empty() || !digits(body) {
                    return None;
                }
                e.parse().ok().filter(|x: &i64| x.abs() <= 1000)?
            }
        };
        // The value is `all * 10^shift`, and the scale is the number of fraction digits that leaves.
        let all = format!("{int}{frac}");
        let shift = exp - frac.len() as i64;
        let (int, frac) = if shift >= 0 {
            (format!("{all}{}", "0".repeat(shift as usize)), String::new())
        } else {
            let scale = (-shift) as usize;
            let padded = format!("{}{all}", "0".repeat((scale + 1).saturating_sub(all.len())));
            let (i, f) = padded.split_at(padded.len() - scale);
            (i.to_string(), f.to_string())
        };
        let int = match int.trim_start_matches('0') {
            "" => "0".to_string(),
            rest => rest.to_string(),
        };
        let text = if frac.is_empty() { int.clone() } else { format!("{int}.{frac}") };
        Some(Numeral { numeric, int, frac, text })
    }
}

/// Whether QED reads the decimal `int.frac` as exactly that value.
///
/// QED parses a REAL constant with `str::parse::<f32>()`, takes the `f32`'s exact value as a reduced
/// fraction `p/q`, and builds the z3 real from `p` and `q` converted to `i32` -- unwrapped, so a part
/// that does not fit panics the prover. A decimal survives that exactly when it *is* such an `f32`:
/// reduced, its denominator is a power of two no larger than `2^30`, its numerator fits an `i32`, and
/// the numerator's odd part fits the `f32`'s 24-bit significand. `sqleq-solver` reads a REAL constant
/// through `f64`, which is exact on every `f32`.
fn qed_reads_exactly(int: &str, frac: &str) -> bool {
    // `int.frac` is `d / 10^m`. Drop the factors of ten the digits share with the denominator.
    let digits = format!("{int}{frac}");
    let digits = digits.trim_start_matches('0');
    let mut m = frac.len() as u32;
    let Ok(mut d) = (if digits.is_empty() { Ok(0) } else { digits.parse::<u128>() }) else {
        return false;
    };
    if d == 0 {
        return true;
    }
    while m > 0 && d % 10 == 0 {
        d /= 10;
        m -= 1;
    }
    // What is left of `10^m = 2^m * 5^m` must cancel against `d` down to a power of two, and `d` is
    // then odd (it is a multiple of 5 and not of 10), so the fraction is reduced.
    let p = if m == 0 {
        d
    } else {
        match 5u128.checked_pow(m) {
            Some(f) if m <= 30 && d % f == 0 => d / f,
            _ => return false,
        }
    };
    let odd = p >> p.trailing_zeros();
    p <= i32::MAX as u128 && odd < 1 << 24
}

/// `CAST(v AS target)`, unless QED would read it as a value Postgres's cast does not compute.
///
/// QED evaluates a `CAST` whose operand is a constant by parsing the constant's text as the target
/// type. Text to REAL goes through the `f32` reading [`qed_reads_exactly`] describes, so
/// `'20000000.5'` would be `20000000`, and `'0.00001'` would panic the prover. Such a cast is the
/// uninterpreted conversion `q_conv_varchar_real` instead, which is what QED makes of a cast whose
/// text it cannot parse. The other crossings parse to what Postgres computes (text to INTEGER as an
/// `i64`, to BOOLEAN as `true`/`false`, a number to text as the spelling Postgres prints, which
/// [`number_literal`] emits), or fail to parse and are left uninterpreted.
fn cast_node(v: Value, target: &str) -> Value {
    let nullary = v.get("operand").and_then(Value::as_array).is_some_and(|a| a.is_empty());
    if target == "REAL" && nullary && ty_of(&v) == "VARCHAR" {
        let text = v.get("operator").and_then(Value::as_str).unwrap_or_default();
        let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
        let exact = Numeral::parse(unsigned).is_some_and(|n| !unsigned.contains('_') && qed_reads_exactly(&n.int, &n.frac));
        if !exact && !is_null_lit(&v) {
            return json!({ "operator": conv_name("VARCHAR", "REAL", None), "operand": [v], "type": "REAL" });
        }
    }
    json!({ "operator": "CAST", "operand": [v], "type": target })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(i: u64, ty: &str) -> Value {
        json!({ "column": i, "type": ty })
    }

    /// `l op r` as `make_cmp` builds it once the operands already share a type.
    fn plain(op: &str, l: Value, r: Value) -> Value {
        json!({ "operator": op, "operand": [l, r], "type": "BOOLEAN" })
    }

    #[test]
    fn a_cast_target_is_spelled_as_postgres_reads_it() {
        for (spelled, read) in [
            // An unquoted `bit` with no length is `bit(1)`; the quoted one has none.
            ("BIT", "bit(1)"),
            ("bit", "bit(1)"),
            ("BIT[]", "bit(1)[]"),
            ("BIT ARRAY", "bit(1) array"),
            ("BIT(3)", "bit(3)"),
            ("BIT VARYING", "bit varying"),
            ("\"bit\"", "\"bit\""),
            ("\"bit\"[]", "\"bit\"[]"),
            ("pg_catalog.bit", "pg_catalog.bit"),
            // An unquoted `char`, `character` or `nchar` with no length is `character(1)`. The
            // type with no length is `bpchar`.
            ("CHAR", "char(1)"),
            ("character", "char(1)"),
            ("NCHAR", "char(1)"),
            ("CHAR[]", "char(1)[]"),
            ("CHARACTER ARRAY", "char(1) array"),
            ("CHAR(3)", "char(3)"),
            ("CHARACTER(3)", "character(3)"),
            ("BPCHAR", "bpchar"),
            ("CHARACTER VARYING", "character varying"),
            ("CHAR VARYING", "char varying"),
            // `"char"` is a type of its own, and so is whatever a pair creates under a word the
            // grammar reads as a class.
            ("\"char\"", "\"char\""),
            ("\"char\"[]", "\"char\"[]"),
            ("\"int\"", "\"int\""),
            ("\"character\"", "\"character\""),
            ("\"nchar\"", "\"nchar\""),
            // A quoted name is the unquoted one where it is spelled as Postgres folds it.
            ("\"Mood\"", "\"Mood\""),
            ("\"mood\"", "mood"),
            ("MOOD", "mood"),
            ("public.\"mood\"", "public.mood"),
            ("\"My Schema\".\"mood\"[]", "\"My Schema\".mood[]"),
            ("\"uuid\"", "uuid"),
            ("\"timestamp\"", "timestamp"),
            ("\"varchar\"(8)", "varchar(8)"),
            ("DOUBLE  PRECISION", "double precision"),
            ("\"a\"\"b\"", "\"a\"\"b\""),
        ] {
            assert_eq!(cast_target_spelling(spelled), read, "{spelled}");
        }
    }

    #[test]
    fn a_named_cast_keeps_the_quotes_postgres_reads() {
        use sqlparser::parser::Parser;
        let name = |ty: &str| {
            let dt = Parser::new(&crate::DIALECT).try_with_sql(ty).unwrap().parse_data_type().unwrap();
            named_cast(&dt, &map_type(&dt)).unwrap_or_else(|| panic!("{ty} is a plain CAST"))
        };
        assert_eq!(name("int[]"), "q_cast_int_array");
        assert_eq!(name("varchar(2)"), "q_cast_varchar_2");
        // `cs::bit[]` truncates each element to one bit and `cs::"bit"[]` leaves each as it is.
        assert_eq!(name("bit[]"), "q_cast_bit_1_array");
        assert_eq!(name("bit(1)[]"), "q_cast_bit_1_array");
        assert_ne!(name("\"bit\"[]"), name("bit[]"));
        assert_ne!(name("\"Mood\"[]"), name("mood[]"));
        assert_eq!(name("\"mood\"[]"), name("mood[]"));
        assert_eq!(name("\"uuid\"[]"), "q_cast_uuid_array");
    }

    /// Issue #327. A bare `char` is `character(1)`, which keeps one character, and `bpchar` is the
    /// type with no length, which keeps them all. Both are BPCHAR to the IR, so a `CAST` to the IR
    /// type made the two one cast, and the identity over a `char(n)` column.
    #[test]
    fn a_cast_to_a_bare_char_is_the_cast_to_char_1() {
        use sqlparser::parser::Parser;
        let dt = |ty: &str| Parser::new(&crate::DIALECT).try_with_sql(ty).unwrap().parse_data_type().unwrap();
        let op = |v: Value, ty: &str| lower_cast(v, &dt(ty))["operator"].as_str().unwrap().to_string();
        for from in ["VARCHAR", "BPCHAR", "INTEGER"] {
            for bare in ["char", "CHAR", "character", "nchar", "char(1)"] {
                assert_eq!(op(col(0, from), bare), "q_cast_char_1", "{from} to {bare}");
            }
            assert_eq!(op(col(0, from), "bpchar"), "q_cast_bpchar", "{from} to bpchar");
            assert_eq!(op(col(0, from), "char[]"), "q_cast_char_1_array");
            assert_eq!(op(col(0, from), "char(1)[]"), "q_cast_char_1_array");
            // An array of one of these types has the type's own name in the IR, and is another cast.
            assert_eq!(op(col(0, from), "bpchar[]"), "q_cast_bpchar_array");
            assert_eq!(op(col(0, from), "citext"), "q_cast_citext");
            assert_eq!(op(col(0, from), "citext[]"), "q_cast_citext_array");
            assert_eq!(op(col(0, from), "box[]"), "q_cast_box_array");
        }
        // Over a date the conversion carries the length, as it does one that is written.
        assert_eq!(op(col(0, "DATE"), "char"), "q_conv_date_bpchar_p1");
        assert_eq!(op(col(0, "DATE"), "char(1)"), "q_conv_date_bpchar_p1");
        assert_eq!(op(col(0, "DATE"), "bpchar"), "q_conv_date_bpchar");
        assert_eq!(op(col(0, "TIMESTAMP"), "nchar"), "q_conv_timestamp_bpchar_p1");
    }

    #[test]
    fn a_truncated_timestamp_is_compared_as_it_stands() {
        // `x::date = e` is not restated as a range on `x`: at `x = e = 'infinity'` the truncation
        // holds and `x < (e + 1)::timestamp` does not, since `'infinity'::date + 1` is `infinity`.
        let t = convert(col(0, "TIMESTAMP"), "DATE");
        assert_eq!(make_cmp("=", t.clone(), col(1, "DATE")), plain("=", t, col(1, "DATE")));
    }

    #[test]
    fn date_arithmetic_is_a_function_not_integer_addition() {
        let one = json!({ "operator": "1", "operand": [], "type": "INTEGER" });
        let add = make_arith("+", col(0, "DATE"), one.clone(), "INTEGER");
        assert_eq!((add["operator"].as_str(), add["type"].as_str()), (Some("q_arith_add_date_integer"), Some("DATE")));
        let rev = make_arith("+", one, col(0, "DATE"), "INTEGER");
        assert_eq!((rev["operator"].as_str(), rev["type"].as_str()), (Some("q_arith_add_integer_date"), Some("DATE")));
        let diff = make_arith("-", col(0, "DATE"), col(1, "DATE"), "INTEGER");
        assert_eq!((diff["operator"].as_str(), diff["type"].as_str()), (Some("q_arith_sub_date_date"), Some("INTEGER")));
        // Concatenation is still native, over the converted text.
        let cat = make_arith("||", col(0, "DATE"), col(2, "VARCHAR"), "VARCHAR");
        assert_eq!(cat["operator"], "||");
    }

    #[test]
    fn crossings_are_conversions_and_the_same_type_is_not() {
        assert_eq!(cast_to(col(0, "DATE"), "DATE"), col(0, "DATE"));
        let c = cast_to(col(0, "DATE"), "TIMESTAMP");
        assert_eq!(c["operator"], "q_conv_date_timestamp");
        assert_eq!(c["type"], "TIMESTAMP");
        // A NULL is relabelled, not converted.
        let null = json!({ "operator": "NULL", "operand": [], "type": "INTEGER" });
        assert_eq!(cast_to(null, "DATE")["operator"], "NULL");
        // The promotion chain, and the off-chain meet at the opaque type.
        assert_eq!(common_type("DATE", "TIMESTAMP"), "TIMESTAMP");
        assert_eq!(common_type("TIMESTAMPTZ", "DATE"), "TIMESTAMPTZ");
        assert_eq!(common_type("TIME", "DATE"), "VARBINARY");
        assert_eq!(common_type("VARCHAR", "DATE"), "DATE");
    }

    fn not(v: Value) -> Value {
        json!({ "operator": "NOT", "operand": [v], "type": "BOOLEAN" })
    }

    #[test]
    fn not_over_a_comparison_is_its_negator() {
        let pairs = [("=", "<>"), ("<>", "="), ("<", ">="), (">=", "<"), ("<=", ">"), (">", "<=")];
        for (op, negator) in pairs {
            let (l, r) = (col(0, "INTEGER"), col(1, "INTEGER"));
            assert_eq!(not_bool(plain(op, l.clone(), r.clone())), plain(negator, l.clone(), r.clone()));
            // Twice is the comparison itself.
            assert_eq!(not_bool(not_bool(plain(op, l.clone(), r.clone()))), plain(op, l, r));
        }
        // A NULL operand is relabelled to the other's type, and stays an operand.
        let null = json!({ "operator": "NULL", "operand": [], "type": "INTEGER" });
        assert_eq!(not_bool(plain("=", col(0, "INTEGER"), null.clone())), plain("<>", col(0, "INTEGER"), null));
    }

    #[test]
    fn the_negator_is_put_over_each_type_whose_order_is_its_own() {
        let one = json!({ "operator": "1", "operand": [], "type": "INTEGER" });
        // An integer against a `numeric`, which `make_cmp` leaves to the provers' promotion.
        assert_eq!(not_bool(plain("<", col(0, "REAL"), one.clone())), plain(">=", col(0, "REAL"), one));
        for ty in ["REAL", "VARCHAR", "BOOLEAN", "DATE", "TIME", "TIMESTAMP", "TIMESTAMPTZ", "INTERVAL"] {
            for (op, negator) in [("=", "<>"), ("<=", ">")] {
                let (l, r) = (col(0, ty), col(1, ty));
                assert_eq!(not_bool(plain(op, l.clone(), r.clone())), plain(negator, l, r), "{ty}");
            }
        }
    }

    #[test]
    fn not_over_anything_else_stays_a_not() {
        let kept = |v: Value| assert_eq!(not_bool(v.clone()), not(v));
        let s = |i| col(i, "VARCHAR");
        // An order of strings under a collation the frontend does not know.
        kept(json!({ "operator": "q_str_lt", "operand": [s(0), s(1)], "type": "BOOLEAN" }));
        kept(json!({ "operator": "q_str_le", "operand": [s(0), s(1), string_literal("en_US.utf8")], "type": "BOOLEAN" }));
        // Opaque operands, a float's among them, and types that keep their own names.
        for ty in ["VARBINARY", "VARBINARY:float", "VARBINARY:jsonb", IDENTITY_OPAQUE, "UUID", "NUMRANGE", "CITEXT", "BPCHAR"] {
            kept(plain("=", col(0, ty), col(1, ty)));
            kept(plain("<", col(0, ty), col(1, ty)));
        }
        // Two different types, and an operand with no type annotation.
        kept(plain("=", col(0, "DATE"), col(1, "TIMESTAMP")));
        kept(plain("=", col(0, "VARCHAR"), col(1, "INTEGER")));
        kept(plain("<", json!({ "column": 0 }), col(1, "INTEGER")));
        // Predicates that are not one of the six comparisons.
        let (a, b) = (col(0, "INTEGER"), col(1, "INTEGER"));
        kept(plain("IS DISTINCT FROM", a.clone(), b.clone()));
        kept(plain("IS NOT DISTINCT FROM", a.clone(), b.clone()));
        kept(plain("LIKE", s(0), s(1)));
        kept(plain("= ANY", a.clone(), col(1, "VARBINARY")));
        kept(json!({ "operator": "IN", "operand": [a.clone()], "query": { "scan": 0 }, "type": "BOOLEAN" }));
        kept(json!({ "operator": "IS NULL", "operand": [a.clone()], "type": "BOOLEAN" }));
        kept(json!({ "operator": "AND", "operand": [plain("=", a.clone(), b.clone()), plain("<", a, b)], "type": "BOOLEAN" }));
    }
    /// A limit is read off a type PostgreSQL holds a column to exactly, and off nothing else: one
    /// narrower than the engine's would be a false fact for sqleq-cvc5 to rest a proof on (#470).
    #[test]
    fn a_limit_is_read_off_a_type_known_exactly() {
        use sqlparser::dialect::PostgreSqlDialect;
        let limit = |ty: &str| {
            let sql = format!("CREATE TABLE t (c {ty})");
            let parsed = crate::parse::sql(&PostgreSqlDialect {}, &sql).unwrap_or_else(|e| panic!("{ty}: {e}"));
            let sqlparser::ast::Statement::CreateTable(ct) = &parsed[0] else { panic!("{ty}") };
            limit_of(&ct.columns[0].data_type)
        };
        assert_eq!(limit("NUMERIC(8,2)"), Some(Limit::Numeric { precision: 8, scale: 2 }));
        assert_eq!(limit("DECIMAL(5)"), Some(Limit::Numeric { precision: 5, scale: 0 }));
        assert_eq!(limit("VARCHAR(8)"), Some(Limit::Length(8)));
        assert_eq!(limit("SMALLINT"), Some(Limit::Bits(16)));
        assert_eq!(limit("serial"), Some(Limit::Bits(32)));
        assert_eq!(limit("BIGSERIAL"), Some(Limit::Bits(64)));
        // No limit: a type without one, a spelling that is not PostgreSQL's, a type of the user's.
        for ty in ["NUMERIC", "TEXT", "VARCHAR", "INT(11)", "TINYINT", "MEDIUMINT", "\"serial\"", "s.serial", "NVARCHAR(8)"] {
            assert_eq!(limit(ty), None, "{ty}");
        }
        for ty in ["NUMERIC(1001,0)", "NUMERIC(0)", "NUMERIC(5,1001)"] {
            assert_eq!(limit(ty), None, "{ty}");
        }
    }
}
