// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Random value generation and SQL literal rendering.
//!
//! Values are drawn from a tiny domain (ints {0,1,2}, doubles {0,1,2}, chars {a,b,c}, a few
//! dates/timestamps/uuids, both booleans, and a few values of each type Postgres names that has one) so equality filters and joins actually collide across the
//! small instances — that collision is what surfaces DISTINCT / LIMIT / filter differences. The
//! values that domain cannot stand for (an infinite date, `NaN`, the empty string) are [`specials`].
//! The ordinary values it leaves out (a negative integer, a fraction, a longer string), and the
//! values of the types it has no domain for (a range, a bit string, an enum, a composite), are
//! [`extended`].

use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::RngExt;

use crate::fuzz::schema::{Column, VType};
use crate::fuzz::typing::Need;

/// A concrete generated value (or SQL NULL).
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Int(i64),
    Dbl(f64),
    Bool(bool),
    Str(String),
    Date(String),
    Ts(String),
    /// Held apart from `Str` so it renders with its cast: DuckDB compares a UUID only against a
    /// UUID inside `IN`/`ANY`/`ALL`, and a bare string literal there is a binder error.
    Uuid(String),
    /// An array value: a param bound as `col = ANY($N)`, or the data of a column the DDL declares
    /// as `text[]`. Never nested — Postgres multi-dimensional arrays are not modelled.
    List(Vec<Val>),
}

/// The uuid domain, shared by column data and by `$N::uuid` params so the two can match.
const UUIDS: [&str; 3] = [
    "00000000-0000-0000-0000-000000000001",
    "00000000-0000-0000-0000-000000000002",
    "00000000-0000-0000-0000-000000000003",
];

/// The JSON document domain, shared by column data and by `$N::json` params so the two can match.
///
/// **One canonical spelling per document, and keys in sorted order.** DuckDB compares JSON
/// *textually*: `'{"a": 1}'::json = '{"a":1}'::json` and `'{"a":1,"b":2}' = '{"b":2,"a":1}'` are
/// both FALSE on 1.5.5. So two spellings of one document in this pool would be two values that
/// compare unequal while denoting the same thing -- which is not merely unselective but unsound
/// against Postgres, whose `jsonb` equality normalises. With a single spelling per document,
/// textual and semantic equality coincide over everything we generate.
///
/// The keys are the `a`/`b`/`c` of [`Need::JsonKey`] and the values live in `randval`'s integer
/// `{0,1,2}` and varchar `{a,b,c}` domains, so an accessor's result can still equal a generated
/// scalar or a bound param -- `j ->> 'k' = $1` selects rows instead of never matching. Each key is
/// absent from two documents, an integer in one and a string in one, which keeps `IS NULL`,
/// `(j ->> 'k')::int` and a plain string comparison all discriminating.
///
/// `{}` is in the pool on purpose: it is the only way `j ->> 'k' IS NULL` holds without the column
/// itself being NULL (a NOT NULL json column would otherwise never satisfy it). A non-object
/// document earns no place beside it -- `'[]'::json ->> 'a'` and `'[1,2]'::json ->> 'a'` are both
/// NULL, the same answer `{}` already gives.
pub const JSONS: [&str; 4] = [
    "{}",
    r#"{"a":1,"b":"b"}"#,
    r#"{"a":"a","c":2}"#,
    r#"{"b":2,"c":"c"}"#,
];

/// The interval domain, shared by `interval` columns and by `$N::interval` params.
pub const INTERVALS: [&str; 3] = ["1 day", "2 hours", "7 days"];

/// The time-of-day domain: midnight, midday and the last second of a day, as in [`TIMESTAMPS`].
pub const TIMES: [&str; 3] = ["00:00:00", "12:00:00", "23:59:59"];

/// The `time with time zone` domain: the same times, at UTC.
pub const TIMETZS: [&str; 3] = ["00:00:00+00", "12:00:00+00", "23:59:59+00"];

/// The `inet` domain: two hosts of one network and a network. Every one is a `cidr` input too.
pub const INETS: [&str; 3] = ["10.0.0.1", "10.0.0.2", "192.168.1.0/24"];

/// The `cidr` domain: two nested networks and the network [`INETS`] also holds, so an `inet`
/// column and a `cidr` one can hold equal values.
pub const CIDRS: [&str; 3] = ["10.0.0.0/8", "10.0.0.0/16", "192.168.1.0/24"];

/// The `macaddr` domain.
pub const MACADDRS: [&str; 3] = ["08:00:2b:01:02:01", "08:00:2b:01:02:02", "08:00:2b:01:02:03"];

/// The `macaddr8` domain: the [`MACADDRS`] addresses widened to eight bytes, as Postgres widens one.
pub const MACADDR8S: [&str; 3] = [
    "08:00:2b:ff:fe:01:02:01",
    "08:00:2b:ff:fe:01:02:02",
    "08:00:2b:ff:fe:01:02:03",
];

/// The `hstore` domain: empty, one key, and that key beside another, with keys and values out of the
/// `a`/`b` and `0`/`1`/`2` the other domains draw from.
pub const HSTORES: [&str; 3] = ["", "a=>1", "a=>1,b=>2"];

/// The transaction-id domain, the integers' `0`, `1` and `2` written as `xid` and `xid8` read them.
pub const XIDS: [&str; 3] = ["0", "1", "2"];

/// The `tid` domain: the first three places of a table's first block, where the first rows a
/// table is given lie, so that `ctid = $1` finds a row of a table that holds any.
pub const TIDS: [&str; 3] = ["(0,1)", "(0,2)", "(0,3)"];

/// The date domain.
pub const DATES: [&str; 3] = ["2020-01-01", "2020-01-02", "2020-01-03"];

/// The timestamp domain: the three days of the date domain, one at midnight -- so a timestamp can
/// equal a date -- and two not, so that a rewrite which drops the time of day (a cast to `date`, a
/// `date_trunc('day', ..)`, a date in a `UNION` with a timestamp) can be told apart: midday, and
/// the last second of a day. A `timestamptz` column takes the same literals, read as instants in the
/// UTC session.
pub const TIMESTAMPS: [&str; 3] = [
    "2020-01-01 00:00:00",
    "2020-01-02 12:00:00",
    "2020-01-03 23:59:59",
];

/// The instants the Postgres engine's clock reads, one per trial in turn: before every generated
/// date and timestamp, among them, and after them. Against the first and the last, a comparison
/// with the clock holds for every generated row or for none, so a side that drops or keeps one is
/// told apart; against the middle one, which is a generated timestamp and whose date is a generated
/// date, `<` and `<=` differ, and so do windows of a generated interval. The middle one is read off
/// the domain, so it moves with it.
pub fn clocks() -> [String; 3] {
    [
        "1970-01-01 00:00:00+00".to_string(),
        format!("{}+00", TIMESTAMPS[TIMESTAMPS.len() / 2]),
        "2100-01-01 00:00:00+00".to_string(),
    ]
}

/// The special values of a type: the ones no small domain of ordinary values stands for, because
/// arithmetic and comparisons treat them as no ordinary value is treated.
///
/// * A date or a timestamp: `infinity` and `-infinity`. `'infinity'::date + 1` is `infinity`, so
///   `d + 1 > d` fails there, and a cast of an infinite timestamp to a date is no one-day range.
/// * A `numeric` or a float: `NaN`, and `Infinity` and `-Infinity` where the type holds them.
///   `NaN * 0` is `NaN`, and `Infinity + 1` is not above `Infinity`. A `numeric(p, s)` holds `NaN`
///   and no infinity; a bare `numeric` and the floats hold all three.
/// * A string: the empty string, which `length(c) = 0` and `c = ''` tell from every other.
///
/// `pg_type` is the type as Postgres names it (`format_type`), for a column; a parameter has no
/// typmod and passes `None`. A type the generator only stands in for (`money` drawn as a number,
/// `inet` as a string) has none.
///
/// These are drawn on the Postgres engine alone, in trials of their own after every other
/// (`pg::run_pair`), so the trials before them draw exactly what they drew without. They are not
/// in the domains above: the middle clock is read off [`TIMESTAMPS`], and a clock is never infinite.
pub fn specials(vt: VType, pg_type: Option<&str>) -> Vec<Val> {
    use crate::fuzz::gather::{kind, Kind};
    let kind = pg_type.map(kind);
    let strs = |vs: &[&str]| vs.iter().map(|v| Val::Str((*v).to_string())).collect();
    match vt {
        VType::Date => vec![Val::Date("infinity".into()), Val::Date("-infinity".into())],
        VType::Timestamp | VType::TimestampTz => vec![Val::Ts("infinity".into()), Val::Ts("-infinity".into())],
        VType::Double | VType::Decimal(..) => match kind {
            Some(Kind::Numeric(Some(_))) => strs(&["NaN"]),
            Some(Kind::Numeric(None) | Kind::Float4 | Kind::Float8) | None => strs(&["NaN", "Infinity", "-Infinity"]),
            Some(_) => Vec::new(),
        },
        VType::Varchar => match kind {
            Some(Kind::Str(_)) | None => strs(&[""]),
            Some(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// A type as the catalog describes it, as far as [`extended`] reads it. A domain is the type it is
/// over, and an array column is read by its element type.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A base type: its name as Postgres gives it (`format_type`), typmod included, and the
    /// generator's domain for it, if it has one.
    Base(String, Option<VType>),
    /// A bit-string type, by its name: `bit(4)`, `bit varying(8)`, `bit varying`.
    Bits(String),
    /// A range type, by its subtype.
    Range(Box<Shape>),
    /// A multirange type, by the subtype of its range type.
    Multirange(Box<Shape>),
    /// An enum type, by its labels in their order.
    Enum(Vec<String>),
    /// A composite type, by its fields in their order.
    Composite(Vec<Shape>),
}

/// The longest `bit(n)` a value is written for.
const BITS_LIMIT: usize = 4096;

/// The extended values of a type: the ordinary values the small domains leave out, and the values
/// of a type the generator has no domain for, a column of which Postgres rejects every value drawn
/// for.
///
/// * An integer: `-1`, `-2`, `10` and `-10`. `abs(a)` is `a` on `0`, `1` and `2`, and `10` has
///   two digits and is below `2` as text. Small values on purpose: a large one that sets a row
///   count or the length of a string has a statement return gigabytes.
/// * A `numeric` or a float: `-1`, `0.5`, `-0.5` and `1.5`, which `round(x)` and a cast to an
///   integer change. Each is a binary fraction, so a sum of floats is exact in whatever order it
///   is taken. A `numeric(p, 0)` holds no fraction, and takes `-1` alone.
/// * A string: `ab`, `ba`, `abc` and `A`, which `left(c, 1)`, `length(c) = 1` and `lower(c)` tell
///   from one lower-case character. A `citext` takes no `A`, which is `a` to it.
/// * A range: `[lo,hi)`, `[lo,)`, `(,hi)`, `empty` and `(,)`, over two ordinary values of its
///   subtype, where that is an integer, a number, a date or a timestamp. `upper(r)` is NULL for
///   three of them.
/// * A multirange: `{}`, `{[lo,hi)}` and `{[lo,lo],[hi,)}`, over the same two values.
/// * `bit(n)`: `n` zeros, `n` ones, and `1010…` to that length. `bit varying`: the empty string,
///   `1` and `10`, as far as its length admits.
/// * An enum: its labels, the first eight.
/// * A composite: a row of the first ordinary value of each field, that row with its first field
///   NULL, and the row with every field NULL. `c IS NOT NULL` is not `NOT (c IS NULL)` on the
///   second. None where a field's type has no ordinary domain.
///
/// A value of a range, a multirange, a bit-string, an enum or a composite type is its text
/// (`Val::Str`), which Postgres reads as the column's type. These are the candidates by the type's
/// shape alone: the ones a typmod or a domain's check refuses (`ab` in a `varchar(1)`) are for the
/// caller to leave out, which `pg::run_pair` asks the server about.
///
/// Like [`specials`], they are drawn on the Postgres engine alone, in trials of their own after
/// every other (`pg::run_pair`), and are in none of the domains above.
pub fn extended(shape: &Shape) -> Vec<Val> {
    let texts = |vs: Vec<String>| {
        let mut out: Vec<Val> = Vec::new();
        for v in vs.into_iter().map(Val::Str) {
            if !out.contains(&v) {
                out.push(v);
            }
        }
        out
    };
    match shape {
        Shape::Base(name, _) => extended_scalars(name),
        Shape::Bits(name) => {
            let (base, len) = match name.split_once('(') {
                Some((base, len)) => (base.trim(), len.trim_end_matches(')').trim().parse::<usize>().ok()),
                None => (name.trim(), None),
            };
            match (base, len) {
                ("bit", Some(n)) if (1..=BITS_LIMIT).contains(&n) => {
                    texts(vec!["0".repeat(n), "1".repeat(n), "10".repeat(n.div_ceil(2))[..n].to_string()])
                }
                ("bit varying", limit) => texts(
                    ["", "1", "10"]
                        .iter()
                        .filter(|v| limit.is_none_or(|n| v.len() <= n))
                        .map(|v| (*v).to_string())
                        .collect(),
                ),
                _ => Vec::new(),
            }
        }
        Shape::Range(subtype) => match bounds(subtype) {
            Some((lo, hi)) => texts(vec![
                format!("[{lo},{hi})"),
                format!("[{lo},)"),
                format!("(,{hi})"),
                "empty".to_string(),
                "(,)".to_string(),
            ]),
            None => Vec::new(),
        },
        Shape::Multirange(subtype) => match bounds(subtype) {
            Some((lo, hi)) => texts(vec![
                "{}".to_string(),
                format!("{{[{lo},{hi})}}"),
                format!("{{[{lo},{lo}],[{hi},)}}"),
            ]),
            None => Vec::new(),
        },
        Shape::Enum(labels) => texts(labels.iter().take(8).cloned().collect()),
        Shape::Composite(fields) => {
            let firsts: Option<Vec<String>> = fields
                .iter()
                .map(|f| match f {
                    Shape::Base(_, Some(vt)) => Some(quoted(first_text(*vt))),
                    _ => None,
                })
                .collect();
            let Some(firsts) = firsts else {
                return Vec::new();
            };
            let row = |fields: &[String]| format!("({})", fields.join(","));
            let mut first_null = firsts.clone();
            if let Some(f) = first_null.first_mut() {
                f.clear();
            }
            let nulls = vec![String::new(); firsts.len()];
            texts(vec![row(&firsts), row(&first_null), row(&nulls)])
        }
    }
}

/// [`extended`] for a number or a string type by its name alone, as written or as Postgres names
/// it, and nothing for any other type. All a parameter can take, whose type is known by its name.
pub fn extended_scalars(pg_type: &str) -> Vec<Val> {
    use crate::fuzz::gather::{kind, Kind};
    let name = pg_type.trim();
    // An extension's type is named with its schema where that schema is not on the path.
    let name = name.strip_prefix("public.").unwrap_or(name);
    match kind(name) {
        Kind::Int(_) => [-1, -2, 10, -10].map(Val::Int).to_vec(),
        Kind::Numeric(Some(0)) => vec![Val::Dbl(-1.0)],
        Kind::Numeric(_) | Kind::Float4 | Kind::Float8 => [-1.0, 0.5, -0.5, 1.5].map(Val::Dbl).to_vec(),
        Kind::Str(_) => {
            // To a `citext`, `A` is the `a` of the ordinary domain, and which of two equal values a
            // `DISTINCT` or a `min` keeps is not the statement's to say.
            let citext = name.trim_end_matches("[]").trim().eq_ignore_ascii_case("citext");
            let upper: &[&str] = if citext { &[] } else { &["A"] };
            ["ab", "ba", "abc"].iter().chain(upper).map(|v| Val::Str((*v).to_string())).collect()
        }
        Kind::Ts | Kind::Tstz | Kind::Other => Vec::new(),
    }
}

/// Two ordinary values of a range's subtype as text, the lower first, or nothing for a subtype no
/// range is written over here.
fn bounds(subtype: &Shape) -> Option<(String, String)> {
    let Shape::Base(_, Some(vt)) = subtype else {
        return None;
    };
    let ends = |vs: &[&str]| Some((quoted(vs[0]), quoted(vs[vs.len() - 1])));
    match vt {
        VType::Integer | VType::Double | VType::Decimal(..) => ends(&["0", "2"]),
        VType::Date => ends(&DATES),
        VType::Timestamp | VType::TimestampTz => ends(&TIMESTAMPS),
        _ => None,
    }
}

/// The first value [`randval`] lists for a domain, as the text Postgres reads.
fn first_text(vt: VType) -> &'static str {
    match vt {
        VType::Integer => "0",
        VType::Double | VType::Decimal(..) => "0.0",
        VType::Boolean => "true",
        VType::Date => DATES[0],
        VType::Timestamp | VType::TimestampTz => TIMESTAMPS[0],
        VType::Varchar => "a",
        VType::Uuid => UUIDS[0],
        VType::Json => JSONS[0],
        VType::Interval => INTERVALS[0],
        VType::Time => TIMES[0],
        VType::TimeTz => TIMETZS[0],
        VType::Inet => INETS[0],
        VType::Cidr => CIDRS[0],
        VType::MacAddr => MACADDRS[0],
        VType::MacAddr8 => MACADDR8S[0],
        VType::Hstore => HSTORES[0],
        VType::Xid => XIDS[0],
        VType::Tid => TIDS[0],
    }
}

/// A value's text as a field of a record or a bound of a range: in double quotes where it is empty
/// or holds a character either syntax reads as its own, or a space, which both take as part of the
/// value.
fn quoted(text: &str) -> String {
    let plain = !text.is_empty() && !text.chars().any(|c| c.is_whitespace() || "(),[]\"\\".contains(c));
    if plain {
        text.to_string()
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Generate a value for a column of type `vt`. Nullable columns are NULL with probability 0.3.
pub fn randval(vt: VType, nullable: bool, rng: &mut StdRng) -> Val {
    if nullable && rng.random_bool(0.3) {
        return Val::Null;
    }
    match vt {
        VType::Integer => Val::Int(*[0i64, 1, 2].choose(rng).unwrap()),
        // A `numeric` column draws from the same pool; its DuckDB DECIMAL stores each value exactly.
        VType::Double | VType::Decimal(..) => Val::Dbl(*[0.0f64, 1.0, 2.0].choose(rng).unwrap()),
        VType::Boolean => Val::Bool(*[true, false].choose(rng).unwrap()),
        VType::Date => Val::Date((*DATES.choose(rng).unwrap()).to_string()),
        VType::Timestamp | VType::TimestampTz => {
            Val::Ts((*TIMESTAMPS.choose(rng).unwrap()).to_string())
        }
        VType::Varchar => Val::Str((*["a", "b", "c"].choose(rng).unwrap()).to_string()),
        VType::Uuid => Val::Uuid((*UUIDS.choose(rng).unwrap()).to_string()),
        // A plain string: DuckDB casts a VARCHAR literal to JSON implicitly, on insert and in a
        // comparison alike, so no `Val` variant of its own is needed the way `Uuid` needs one.
        VType::Json => Val::Str((*JSONS.choose(rng).unwrap()).to_string()),
        // The spellings an `interval` cast is drawn from, which DuckDB reads into its INTERVAL.
        VType::Interval => Val::Str((*INTERVALS.choose(rng).unwrap()).to_string()),
        VType::Time => Val::Str((*TIMES.choose(rng).unwrap()).to_string()),
        VType::TimeTz => Val::Str((*TIMETZS.choose(rng).unwrap()).to_string()),
        VType::Inet => Val::Str((*INETS.choose(rng).unwrap()).to_string()),
        VType::Cidr => Val::Str((*CIDRS.choose(rng).unwrap()).to_string()),
        VType::MacAddr => Val::Str((*MACADDRS.choose(rng).unwrap()).to_string()),
        VType::MacAddr8 => Val::Str((*MACADDR8S.choose(rng).unwrap()).to_string()),
        VType::Hstore => Val::Str((*HSTORES.choose(rng).unwrap()).to_string()),
        VType::Xid => Val::Str((*XIDS.choose(rng).unwrap()).to_string()),
        VType::Tid => Val::Str((*TIDS.choose(rng).unwrap()).to_string()),
    }
}

/// The `n`th value past the small domain of `vt`, counting from 0, for the types a key is
/// declared over: `3`, `4`, ... for a number, `d`, `e`, ..., `z`, `aa`, ... for a string, the days
/// after the date domain for a date, midnight of those days for a timestamp, and the next of the
/// uuids. `None` for any other type. What a further round gives a row that repeats an earlier one
/// on a key ([`crate::fuzz::schema::Table::widen`]): each `n` is another value, and none is one
/// [`randval`] draws.
pub fn beyond(vt: VType, n: usize) -> Option<Val> {
    let past = 3 + n as i64;
    let day = || {
        let first = crate::fuzz::literals::days(DATES[0])?;
        Some(crate::fuzz::literals::date(first + past))
    };
    match vt {
        VType::Integer => Some(Val::Int(past)),
        VType::Double | VType::Decimal(..) => Some(Val::Dbl(past as f64)),
        VType::Varchar => {
            // Bijective base 26: `a` to `z`, then `aa`.
            let (mut k, mut letters) = (past + 1, Vec::new());
            while k > 0 {
                k -= 1;
                letters.push(b'a' + (k % 26) as u8);
                k /= 26;
            }
            letters.reverse();
            Some(Val::Str(String::from_utf8(letters).ok()?))
        }
        VType::Date => day().map(Val::Date),
        VType::Timestamp | VType::TimestampTz => day().map(|d| Val::Ts(format!("{d} 00:00:00"))),
        VType::Uuid => Some(Val::Uuid(format!("00000000-0000-0000-0000-{:012x}", past + 1))),
        _ => None,
    }
}

/// Generate a value for a column, wrapping it in a list when the DDL declares the column an array.
///
/// **No NULL among the elements**, which is load-bearing rather than incidental: DuckDB reports
/// `[NULL] @> [NULL]` and `['a', NULL] <@ ['a', NULL]` as TRUE, while Postgres defines containment
/// through `=`, so a NULL element never matches and both are FALSE. A counterexample resting on
/// that divergence would be a DuckDB artifact wearing the costume of one. Excluding NULL elements
/// makes the divergence unreachable instead of arguing about it. The array *as a whole* is still
/// NULL at the usual rate for a nullable column — verified to agree (`NULL::VARCHAR[] && ['a']` is
/// NULL in both).
///
/// Width 1-3 for the same reason [`crate::fuzz::pair`] draws array params that way: wide enough that the
/// generated arrays actually overlap across the small instances, narrow enough that an overlap
/// predicate stays selective and can still tell the two sides apart.
pub fn randval_col(c: &Column, rng: &mut StdRng) -> Val {
    if !c.array {
        return randval(c.vt, !c.notnull, rng);
    }
    if !c.notnull && rng.random_bool(0.3) {
        return Val::Null;
    }
    let k = rng.random_range(1..=3);
    Val::List((0..k).map(|_| randval(c.vt, false, rng)).collect())
}

/// Generate a value for a column in an extended trial, from `pool`, the extended values of its
/// type ([`extended`]), or of its element type where the column is an array.
///
/// A column with none is drawn as in any other trial ([`randval_col`]), and one with some takes
/// one of them in about half its cells and is drawn so in the others. Where the type has no
/// ordinary domain (`only`), every cell takes one, but for the NULL a nullable column holds at the
/// usual rate: whatever [`randval_col`] draws for such a column, Postgres rejects. An array holds
/// one to three of them and no NULL, as an array of ordinary values does.
pub fn randval_extended(c: &Column, pool: &[Val], only: bool, rng: &mut StdRng) -> Val {
    if pool.is_empty() {
        return randval_col(c, rng);
    }
    if only {
        if !c.notnull && rng.random_bool(0.3) {
            return Val::Null;
        }
    } else if !rng.random_bool(0.5) {
        return randval_col(c, rng);
    }
    if !c.array {
        return pool.choose(rng).unwrap().clone();
    }
    let k = rng.random_range(1..=3);
    Val::List((0..k).map(|_| pool.choose(rng).unwrap().clone()).collect())
}

/// What an explicit `$N::type` cast requires. Postgres types with no `VType` analogue are generated
/// as strings that survive the cast (`'1 day'::interval`), which is why they are separate variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastTarget {
    V(VType),
    Interval,
    Json,
}

/// Classify a raw SQL cast type name. `None` for shapes we will not guess at (arrays, structs, and
/// user-defined/enum types) — guessing there would only trade one bind error for another.
pub fn cast_target(ty: &str) -> Option<CastTarget> {
    let lowered = ty.to_lowercase();
    let t = lowered.trim().trim_matches('"');
    // `int ARRAY` / `int ARRAY[4]` are the SQL-standard spellings of `int[]`; the leading word alone
    // would read them as `int`.
    let array_word = t.split_whitespace().any(|w| w == "array" || w.starts_with("array["));
    if t.ends_with("[]") || array_word || t.contains("record") || t.contains("struct") {
        return None;
    }
    let base = t
        .split(|c: char| c == '(' || c.is_whitespace())
        .next()
        .unwrap_or(t);
    // Order matters: `interval` would otherwise be caught by the `int` test, and `timestamp` by
    // the `time` one.
    Some(if base.contains("interval") {
        CastTarget::Interval
    } else if base.contains("uuid") {
        // A real generation domain of its own, so a uuid *column* can satisfy a uuid cast.
        CastTarget::V(VType::Uuid)
    } else if base.contains("json") {
        CastTarget::Json
    } else if base.contains("bool") {
        CastTarget::V(VType::Boolean)
    } else if base == "date" {
        CastTarget::V(VType::Date)
    } else if base == "timestamptz" || (base == "timestamp" && t.contains("with time zone")) {
        CastTarget::V(VType::TimestampTz)
    } else if base.starts_with("timestamp") || base == "datetime" {
        CastTarget::V(VType::Timestamp)
    } else if base.starts_with("time") {
        CastTarget::V(VType::Time)
    } else if base.contains("int") || base.contains("serial") {
        CastTarget::V(VType::Integer)
    } else if ["numeric", "decimal", "real", "double", "float", "money"].contains(&base) {
        CastTarget::V(VType::Double)
    } else if [
        "text",
        "varchar",
        "char",
        "bpchar",
        "character",
        "citext",
        "name",
    ]
    .contains(&base)
    {
        CastTarget::V(VType::Varchar)
    } else {
        return None;
    })
}

/// The element type named by an array cast (`uuid[]` -> `uuid`). `cast_target` deliberately refuses
/// `[]`-suffixed names, so an array-valued param has to be classified by its element type instead.
pub fn array_element_type(ty: &str) -> String {
    ty.replace(['[', ']'], " ").trim().to_string()
}

/// Generate a value that satisfies an explicit cast target.
pub fn randval_cast(ct: CastTarget, rng: &mut StdRng) -> Val {
    let pick = |xs: &[&str], rng: &mut StdRng| Val::Str((*xs.choose(rng).unwrap()).to_string());
    match ct {
        CastTarget::V(v) => randval(v, false, rng),
        CastTarget::Interval => pick(&INTERVALS, rng),
        // The same pool the column data is drawn from, which is the whole point of sharing it:
        // `j = $1::json` can only ever match if the param is spelled exactly as the column is.
        CastTarget::Json => pick(&JSONS, rng),
    }
}

/// A value satisfying a syntactic [`Need`].
///
/// The five string domains are closed sets rather than free text, because DuckDB checks the *content*
/// of these strings and not merely their type: an unknown time zone or an unrecognised date field is a
/// hard error, so `'c'` would trade the mistyped-parameter error for an invalid-value one. A pattern
/// and a JSON key are unconstrained in principle, but a random single character would match nothing —
/// these domains are chosen so the predicate can still select rows and thus still discriminate.
pub fn randval_need(need: Need, rng: &mut StdRng) -> Val {
    let pick = |xs: &[&str], rng: &mut StdRng| Val::Str((*xs.choose(rng).unwrap()).to_string());
    match need {
        Need::Type(ct) => randval_cast(ct, rng),
        Need::TimeZone => pick(&["UTC", "America/New_York", "Europe/Berlin"], rng),
        Need::DateField => pick(&["day", "month", "year", "hour"], rng),
        Need::JsonKey => pick(&["a", "b", "c"], rng),
        Need::LikePattern => pick(&["%", "%a%", "a%"], rng),
        Need::Fraction => Val::Dbl(*[0.0, 0.25, 0.5, 0.75, 1.0].choose(rng).unwrap()),
        // Regex wildcards, not LIKE ones: `%` here is a literal per-cent and would match nothing.
        Need::Regex => pick(&[".*", "a", "^a"], rng),
        // Half canonical, half not, and every element a legal integer literal so the `::int4` side
        // always binds. The domain is deliberately coordinated with `randval`'s integer domain
        // above: each non-canonical spelling names a value an integer column actually takes, since
        // a witness whose numeric value no column ever holds would never match a row and would
        // find nothing. Keeping the canonical spellings in play matters too -- a domain that only
        // ever disagreed would refute every pair it touched and so would hide a bug in this very
        // rule.
        Need::NumericString => pick(&["0", "1", "2", "00", "01", "02"], rng),
    }
}

/// A pattern for a `LIKE` parameter that is matched against a column: one with a wildcard in it.
///
/// A parameter compared with a column is drawn from the values that column holds, which is what
/// lets `c = $1` select a row. Under `c LIKE $1` such a value holds no wildcard, so the match is an
/// equality on every trial, and a pair whose two sides read the pattern differently is never told
/// apart. These are the patterns that tell them apart: every row (`%`), every row of one character
/// (`_`), and a value the column holds as a prefix, as a suffix and as a part.
///
/// A closed set, as [`randval_need`]'s are. Nothing is escaped and no backslash is added, so a
/// pattern raises no error the value it is built from would not. Where the column holds no string,
/// the patterns of [`Need::LikePattern`].
pub fn like_pattern(present: &[Val], rng: &mut StdRng) -> Val {
    let strings: Vec<&str> = present
        .iter()
        .filter_map(|v| match v {
            Val::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let Some(v) = strings.choose(rng) else {
        return randval_need(Need::LikePattern, rng);
    };
    Val::Str(match rng.random_range(0..5) {
        0 => "%".to_string(),
        1 => "_".to_string(),
        2 => format!("{v}%"),
        3 => format!("%{v}"),
        _ => format!("%{v}%"),
    })
}

/// Render a value as a SQL literal.
pub fn lit(v: &Val) -> String {
    match v {
        Val::Null => "NULL".to_string(),
        Val::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Val::Int(i) => i.to_string(),
        // `{:?}` keeps the decimal point (1.0 -> "1.0") so the literal stays a floating value.
        Val::Dbl(d) => format!("{d:?}"),
        Val::Date(s) => format!("DATE '{s}'"),
        Val::Ts(s) => format!("TIMESTAMP '{s}'"),
        Val::Str(s) => format!("'{}'", s.replace('\'', "''")),
        // The cast is load-bearing: `uuid_col = ANY(['...'])` is a binder error (UUID vs VARCHAR),
        // and it is exactly the shape this type exists to make runnable.
        Val::Uuid(s) => format!("'{s}'::UUID"),
        // DuckDB's list literal, which it accepts for `= ANY(...)` / `<> ALL(...)` with the same
        // semantics as Postgres (verified against `IN`/`NOT IN`, including NULL elements).
        Val::List(vs) => format!("[{}]", vs.iter().map(lit).collect::<Vec<_>>().join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;

    /// What a further round gives a repeated key: for each type a key is declared over, values
    /// that are all different, and none of them one the small domain holds.
    #[test]
    fn the_values_past_a_domain_are_new_ones() {
        let mut rng = StdRng::seed_from_u64(0);
        let keyed = [
            VType::Integer,
            VType::Double,
            VType::Decimal(10, 2),
            VType::Varchar,
            VType::Date,
            VType::Timestamp,
            VType::TimestampTz,
            VType::Uuid,
        ];
        for vt in keyed {
            let small: Vec<Val> = (0..200).map(|_| randval(vt, false, &mut rng)).collect();
            let mut seen: Vec<Val> = Vec::new();
            for n in 0..60 {
                let v = beyond(vt, n).unwrap_or_else(|| panic!("{vt:?} has no value {n} past its domain"));
                assert!(!small.contains(&v), "{vt:?}: {v:?} is in the small domain");
                assert!(!seen.contains(&v), "{vt:?}: {v:?} twice");
                seen.push(v);
            }
        }
        assert_eq!(beyond(VType::Integer, 0), Some(Val::Int(3)));
        assert_eq!(beyond(VType::Varchar, 0), Some(Val::Str("d".to_string())));
        assert_eq!(beyond(VType::Varchar, 22), Some(Val::Str("z".to_string())));
        assert_eq!(beyond(VType::Varchar, 23), Some(Val::Str("aa".to_string())));
        assert_eq!(beyond(VType::Date, 0), Some(Val::Date("2020-01-04".to_string())));
        assert_eq!(beyond(VType::Date, 28), Some(Val::Date("2020-02-01".to_string())));
        assert_eq!(beyond(VType::Timestamp, 0), Some(Val::Ts("2020-01-04 00:00:00".to_string())));
        // A type with two values, or whose values are documents, has none.
        assert_eq!(beyond(VType::Boolean, 0), None);
        assert_eq!(beyond(VType::Json, 0), None);
    }

    /// The load-bearing property of [`randval_col`]: no NULL *element*. DuckDB and Postgres disagree
    /// on containment with a NULL element (`[NULL] @> [NULL]` is TRUE in DuckDB, FALSE in Postgres,
    /// which defines containment through `=`), so a counterexample resting on one would be a claim
    /// about DuckDB rather than about the rewrite. The array as a whole may still be NULL.
    #[test]
    fn special_values_follow_the_type() {
        let texts = |vs: Vec<Val>| -> Vec<String> {
            vs.into_iter()
                .map(|v| match v {
                    Val::Str(s) | Val::Date(s) | Val::Ts(s) => s,
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(texts(specials(VType::Date, Some("date"))), ["infinity", "-infinity"]);
        assert_eq!(texts(specials(VType::Timestamp, Some("timestamp without time zone"))), ["infinity", "-infinity"]);
        assert_eq!(texts(specials(VType::TimestampTz, None)), ["infinity", "-infinity"]);
        // A numeric with a typmod holds NaN and no infinity; a bare one and the floats hold all three.
        assert_eq!(texts(specials(VType::Decimal(38, 18), Some("numeric(10,2)"))), ["NaN"]);
        assert_eq!(texts(specials(VType::Decimal(38, 18), Some("numeric(10)"))), ["NaN"]);
        assert_eq!(texts(specials(VType::Decimal(38, 18), Some("numeric"))), ["NaN", "Infinity", "-Infinity"]);
        assert_eq!(texts(specials(VType::Double, Some("double precision"))), ["NaN", "Infinity", "-Infinity"]);
        assert_eq!(texts(specials(VType::Double, Some("real"))), ["NaN", "Infinity", "-Infinity"]);
        // A parameter has no typmod.
        assert_eq!(texts(specials(VType::Decimal(38, 18), None)), ["NaN", "Infinity", "-Infinity"]);
        // `money` is drawn as a number and has none of them.
        assert!(specials(VType::Double, Some("money")).is_empty());
        assert_eq!(texts(specials(VType::Varchar, Some("character varying(20)"))), [""]);
        assert_eq!(texts(specials(VType::Varchar, Some("text"))), [""]);
        // A type only drawn as a string is not one: the empty string is no `inet`.
        assert!(specials(VType::Varchar, Some("inet")).is_empty());
        assert!(specials(VType::Integer, Some("integer")).is_empty());
        assert!(specials(VType::Boolean, None).is_empty());
        assert!(specials(VType::Uuid, Some("uuid")).is_empty());
    }

    #[test]
    fn extended_values_follow_the_type() {
        // Each value as the Postgres engine writes it.
        let text = |v: Val| match v {
            Val::Str(s) => s,
            Val::Int(i) => i.to_string(),
            Val::Dbl(d) => format!("{d:?}"),
            other => panic!("{other:?}"),
        };
        let texts = |shape: &Shape| -> Vec<String> { extended(shape).into_iter().map(text).collect() };
        let base = |name: &str, vt: VType| Shape::Base(name.to_string(), Some(vt));
        let numeric = VType::Decimal(38, 18);

        // An integer: negative values and values of two digits, the same whatever its width.
        for ty in ["integer", "smallint", "bigint"] {
            assert_eq!(texts(&base(ty, VType::Integer)), ["-1", "-2", "10", "-10"], "{ty}");
        }
        // A number: a negative value and fractions, where the type holds a fraction.
        for ty in ["numeric", "numeric(10,2)"] {
            assert_eq!(texts(&base(ty, numeric)), ["-1.0", "0.5", "-0.5", "1.5"], "{ty}");
        }
        assert_eq!(texts(&base("numeric(10,0)", numeric)), ["-1.0"]);
        for ty in ["real", "double precision"] {
            assert_eq!(texts(&base(ty, VType::Double)), ["-1.0", "0.5", "-0.5", "1.5"], "{ty}");
        }
        // A string: longer than one character, and in upper case. Whether a `character(1)` holds
        // the longer ones is the server's to say.
        for ty in ["text", "character varying(20)", "character(1)", "name"] {
            assert_eq!(texts(&base(ty, VType::Varchar)), ["ab", "ba", "abc", "A"], "{ty}");
        }
        // To a `citext`, `A` is `a`.
        for ty in ["citext", "public.citext"] {
            assert_eq!(texts(&base(ty, VType::Varchar)), ["ab", "ba", "abc"], "{ty}");
        }
        // A type only drawn as a number or a string has none, and nor has any other.
        for (ty, vt) in [
            ("money", VType::Double),
            ("oid", VType::Integer),
            ("inet", VType::Inet),
            ("boolean", VType::Boolean),
            ("uuid", VType::Uuid),
            ("date", VType::Date),
            ("timestamp without time zone", VType::Timestamp),
            ("jsonb", VType::Json),
        ] {
            assert!(extended(&base(ty, vt)).is_empty(), "{ty}");
        }
        assert!(extended(&Shape::Base("point".to_string(), None)).is_empty());

        // A range, over two ordinary values of its subtype.
        let range = |name: &str, vt: VType| Shape::Range(Box::new(base(name, vt)));
        for (ty, vt) in [("integer", VType::Integer), ("bigint", VType::Integer), ("numeric", numeric)] {
            assert_eq!(texts(&range(ty, vt)), ["[0,2)", "[0,)", "(,2)", "empty", "(,)"], "{ty}");
        }
        assert_eq!(
            texts(&range("date", VType::Date)),
            ["[2020-01-01,2020-01-03)", "[2020-01-01,)", "(,2020-01-03)", "empty", "(,)"]
        );
        for (ty, vt) in [
            ("timestamp without time zone", VType::Timestamp),
            ("timestamp with time zone", VType::TimestampTz),
        ] {
            assert_eq!(
                texts(&range(ty, vt)),
                [
                    r#"["2020-01-01 00:00:00","2020-01-03 23:59:59")"#,
                    r#"["2020-01-01 00:00:00",)"#,
                    r#"(,"2020-01-03 23:59:59")"#,
                    "empty",
                    "(,)"
                ],
                "{ty}"
            );
        }
        // No range is written over any other subtype, or over one with no domain.
        assert!(extended(&range("text", VType::Varchar)).is_empty());
        assert!(extended(&Shape::Range(Box::new(Shape::Base("point".to_string(), None)))).is_empty());
        // A multirange, over the same two values.
        let multirange = |name: &str, vt: VType| Shape::Multirange(Box::new(base(name, vt)));
        assert_eq!(texts(&multirange("integer", VType::Integer)), ["{}", "{[0,2)}", "{[0,0],[2,)}"]);
        assert_eq!(
            texts(&multirange("date", VType::Date)),
            ["{}", "{[2020-01-01,2020-01-03)}", "{[2020-01-01,2020-01-01],[2020-01-03,)}"]
        );
        assert!(extended(&multirange("text", VType::Varchar)).is_empty());

        // A bit string of the length the type fixes, or up to the one it allows.
        let bits = |name: &str| texts(&Shape::Bits(name.to_string()));
        assert_eq!(bits("bit(4)"), ["0000", "1111", "1010"]);
        assert_eq!(bits("bit(3)"), ["000", "111", "101"]);
        assert_eq!(bits("bit(1)"), ["0", "1"]);
        assert_eq!(bits("bit varying(5)"), ["", "1", "10"]);
        assert_eq!(bits("bit varying(1)"), ["", "1"]);
        assert_eq!(bits("bit varying"), ["", "1", "10"]);
        assert!(bits("bit(100000)").is_empty());
        assert!(bits("bit").is_empty());

        // An enum: its labels, eight at most.
        let labels = |n: usize| Shape::Enum((0..n).map(|i| format!("l{i}")).collect());
        assert_eq!(texts(&Shape::Enum(vec!["sad".to_string(), "ok".to_string()])), ["sad", "ok"]);
        assert_eq!(texts(&labels(12)), ["l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7"]);
        assert!(extended(&labels(0)).is_empty());

        // A composite: every field set, the first NULL, every one NULL.
        let int = base("integer", VType::Integer);
        assert_eq!(texts(&Shape::Composite(vec![int.clone(), int.clone()])), ["(0,0)", "(,0)", "(,)"]);
        assert_eq!(texts(&Shape::Composite(vec![int.clone()])), ["(0)", "()"]);
        // A field's text is quoted where the record syntax needs it: a space, an empty string.
        assert_eq!(
            texts(&Shape::Composite(vec![
                base("text", VType::Varchar),
                base("timestamp without time zone", VType::Timestamp),
                base("hstore", VType::Hstore),
                base("numeric(10,2)", numeric),
            ])),
            [r#"(a,"2020-01-01 00:00:00","",0.0)"#, r#"(,"2020-01-01 00:00:00","",0.0)"#, "(,,,)"]
        );
        // None where a field has no ordinary domain.
        assert!(extended(&Shape::Composite(vec![int.clone(), Shape::Base("point".to_string(), None)])).is_empty());
        assert!(extended(&Shape::Composite(vec![int.clone(), labels(2)])).is_empty());
        assert!(extended(&Shape::Composite(vec![Shape::Composite(vec![int])])).is_empty());

        // By its name alone, as written or as Postgres names it: a number or a string type.
        let scalars = |ty: &str| -> Vec<String> { extended_scalars(ty).into_iter().map(text).collect() };
        for ty in ["INT", "integer[]", "int8", "smallint"] {
            assert_eq!(scalars(ty), ["-1", "-2", "10", "-10"], "{ty}");
        }
        assert_eq!(scalars("numeric(10, 2)"), ["-1.0", "0.5", "-0.5", "1.5"]);
        assert_eq!(scalars("float8"), ["-1.0", "0.5", "-0.5", "1.5"]);
        assert_eq!(scalars("varchar(8)"), ["ab", "ba", "abc", "A"]);
        assert_eq!(scalars("citext[]"), ["ab", "ba", "abc"]);
        for ty in ["bit(4)", "int4range", "date", "timestamptz", "boolean", "money", "mood"] {
            assert!(extended_scalars(ty).is_empty(), "{ty}");
        }
    }

    #[test]
    fn an_extended_trial_draws_a_column_from_its_extended_values() {
        let column = |vt: VType, notnull: bool, array: bool| Column {
            name: "c".into(),
            vt,
            notnull,
            array,
            sequenced: false,
        };
        let pool = [Val::Int(-1), Val::Int(-2)];
        let mut rng = StdRng::seed_from_u64(7);
        let draws = |c: &Column, pool: &[Val], only: bool, rng: &mut StdRng| -> Vec<Val> {
            (0..400).map(|_| randval_extended(c, pool, only, rng)).collect()
        };
        let ordinary = |v: &Val| matches!(v, Val::Int(0..=2));

        // A column with an ordinary domain takes its extended values beside the ordinary ones.
        let seen = draws(&column(VType::Integer, false, false), &pool, false, &mut rng);
        assert!(seen.iter().any(|v| pool.contains(v)) && seen.iter().any(ordinary) && seen.contains(&Val::Null));
        assert!(seen.iter().all(|v| pool.contains(v) || ordinary(v) || *v == Val::Null));
        // One without takes nothing else, but for the NULL it admits.
        let seen = draws(&column(VType::Integer, false, false), &pool, true, &mut rng);
        assert!(seen.iter().any(|v| pool.contains(v)) && seen.contains(&Val::Null));
        assert!(seen.iter().all(|v| pool.contains(v) || *v == Val::Null));
        let seen = draws(&column(VType::Integer, true, false), &pool, true, &mut rng);
        assert!(seen.iter().all(|v| pool.contains(v)));
        // An array holds one to three of them, and no NULL.
        let seen = draws(&column(VType::Integer, true, true), &pool, true, &mut rng);
        for v in &seen {
            let Val::List(elems) = v else { panic!("{v:?}") };
            assert!((1..=3).contains(&elems.len()) && elems.iter().all(|e| pool.contains(e)), "{elems:?}");
        }
        // A column with no extended values is drawn as in any other trial, draw for draw.
        let c = column(VType::Integer, false, false);
        let (mut one, mut other) = (StdRng::seed_from_u64(3), StdRng::seed_from_u64(3));
        for _ in 0..50 {
            assert_eq!(randval_extended(&c, &[], false, &mut one), randval_col(&c, &mut other));
        }
    }

    #[test]
    fn generated_arrays_never_contain_a_null_element() {
        let c = Column {
            name: "tags".into(),
            vt: VType::Varchar,
            notnull: false,
            array: true,
            sequenced: false,
        };
        let mut rng = StdRng::seed_from_u64(7);
        let mut saw_list = 0;
        let mut saw_null = 0;
        for _ in 0..500 {
            match randval_col(&c, &mut rng) {
                Val::List(elems) => {
                    saw_list += 1;
                    assert!(
                        !elems.is_empty(),
                        "empty list makes overlap predicates vacuous"
                    );
                    assert!(elems.len() <= 3, "{elems:?}");
                    assert!(
                        elems.iter().all(|e| *e != Val::Null),
                        "NULL element: {elems:?}"
                    );
                }
                Val::Null => saw_null += 1,
                other => panic!("array column generated a scalar: {other:?}"),
            }
        }
        assert!(
            saw_list > 0 && saw_null > 0,
            "lists {saw_list}, nulls {saw_null}"
        );

        // NOT NULL removes the whole-value NULL, not just the elements.
        let c = Column { notnull: true, ..c };
        for _ in 0..200 {
            let v = randval_col(&c, &mut rng);
            assert!(
                matches!(v, Val::List(_)),
                "NOT NULL array column produced {v:?}"
            );
        }

        // A scalar column is untouched by the new path.
        let c = Column {
            name: "n".into(),
            vt: VType::Integer,
            notnull: true,
            array: false,
            sequenced: false,
        };
        assert!(matches!(randval_col(&c, &mut rng), Val::Int(_)));
    }

    /// Issue #520. A pattern for a column's `LIKE` parameter has a wildcard in it, and is `%`, `_`,
    /// or a string the column holds with `%` before it, after it or both. A value that is no
    /// string is not made one, and a column that holds none takes the need's own patterns.
    #[test]
    fn a_like_pattern_is_a_wildcard_or_a_held_string_beside_one() {
        use std::collections::HashSet;

        let mut rng = StdRng::seed_from_u64(7);
        let present = [Val::Str("ab".into()), Val::Int(3), Val::Null, Val::Str("c".into())];
        let mut seen = HashSet::new();
        for _ in 0..400 {
            let Val::Str(p) = like_pattern(&present, &mut rng) else {
                panic!("a pattern is a string");
            };
            seen.insert(p);
        }
        let want: HashSet<String> = ["%", "_", "ab%", "%ab", "%ab%", "c%", "%c", "%c%"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(seen, want);

        let mut seen = HashSet::new();
        for _ in 0..200 {
            seen.insert(lit(&like_pattern(&[Val::Int(3), Val::Null], &mut rng)));
            seen.insert(lit(&like_pattern(&[], &mut rng)));
        }
        let want: HashSet<String> = ["'%'", "'%a%'", "'a%'"].iter().map(|s| s.to_string()).collect();
        assert_eq!(seen, want);
    }
}
