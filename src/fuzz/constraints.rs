// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Rows that a table's own constraints let in, for the constraint trials.
//!
//! The generated domains are small and fixed ([`crate::fuzz::gen`]), and each column is drawn on
//! its own. So a table takes no drawn row at all where a `CHECK` holds a `NOT NULL` column to
//! values outside them (`state IN ('on', 'off')`, `level >= 10`), and seldom one where its rows
//! must name a row of another table by a key of several columns. The pair is then compared with
//! that table empty on every trial. The constraint trials of the PostgreSQL, the MySQL and the
//! SQLite engines draw for such tables, with what is read here:
//!
//! - [`checks`]: the constants the `CHECK`s of the DDL hold each column against, and on which
//!   side of each the rows are ([`How`]). [`values`] are the values drawn from them, and
//!   [`room`] says which of the pair's own literals a column so held may still take.
//! - [`refer`]: a row's foreign keys ([`Fk`]), filled from rows the engine accepted into the
//!   tables they reference, all the columns of a key together.
//!
//! Nothing here decides whether a row is valid. The engine does, and a row it rejects is left
//! out, as in any other trial: what is read off a `CHECK` only says where to draw.

use std::collections::BTreeMap;

use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::RngExt;
use sqlparser::ast::{
    AlterTableOperation, BinaryOperator, ColumnOption, Expr, InTarget, ObjectName, ObjectNamePart, Statement,
    TableConstraint,
};
use sqlparser::dialect::PostgreSqlDialect;

use crate::fuzz::gather::{kind, Kind};
use crate::fuzz::gen::Val;
use crate::fuzz::literals::{self, Lit, Side};
use crate::fuzz::schema::VType;

/// How often a cell that may be NULL is, in a column a `CHECK` holds, and how often a foreign
/// key that may be NULL is left so. A `CHECK` passes a NULL and a foreign key with one names no
/// row, so both are rows the engine takes.
const NULL_SHARE: f64 = 0.2;

/// How a `CHECK` holds a column against a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// `c = k`, `c IN (k, …)`: the constant itself.
    Is,
    /// `c >= k`, and the lower end of a `BETWEEN`.
    From,
    /// `c > k`.
    Above,
    /// `c <= k`, and the upper end of a `BETWEEN`.
    To,
    /// `c < k`.
    Below,
    /// Anywhere else (`c <> k`, under an `OR`, a `NOT` or a function): which side the rows are
    /// on is not read.
    Near,
}

impl How {
    /// The same comparison with its operands the other way round.
    fn turned(self) -> How {
        match self {
            How::From => How::To,
            How::Above => How::Below,
            How::To => How::From,
            How::Below => How::Above,
            same => same,
        }
    }

    /// The values drawn for a constant `k`, as steps from it: on the side the `CHECK` accepts.
    fn steps(self) -> &'static [i64] {
        match self {
            How::Is => &[0],
            How::From => &[0, 1, 2, 3],
            How::Above => &[1, 2, 3, 4],
            How::To => &[0, -1, -2, -3],
            How::Below => &[-1, -2, -3, -4],
            How::Near => &[-1, 0, 1],
        }
    }

    /// Whether the rows are on one side of the constant.
    fn sided(self) -> bool {
        matches!(self, How::From | How::Above | How::To | How::Below)
    }
}

/// A constant a `CHECK` holds a column against, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub lit: Lit,
    pub how: How,
}

/// What the `CHECK`s of each table hold each of its columns against: by the table's bare
/// lower-cased name, then by the column's.
pub type Checks = BTreeMap<String, BTreeMap<String, Vec<Held>>>;

/// The bare lower-cased name of a table.
fn bare(name: &ObjectName) -> String {
    name.0
        .last()
        .and_then(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The constants the `CHECK`s of `stmts` hold each column against: those of a `CREATE TABLE`,
/// on a column or on the table, and those an `ALTER TABLE` adds.
///
/// A `CHECK` is read as a conjunction of comparisons of a column with a literal, of `BETWEEN`s
/// and of `IN` lists, each of which says which side of its constants the rows are on. Whatever
/// else a conjunct is, its constants are taken as [`literals::harvest_wide`] finds them, with
/// no side ([`How::Near`]). A `CHECK` that is dropped later, or not enforced, is read all the
/// same: it only moves where the values are drawn.
pub fn checks<'a>(stmts: impl IntoIterator<Item = &'a Statement>) -> Checks {
    let mut out = Checks::new();
    for st in stmts {
        match st {
            Statement::CreateTable(t) => {
                let held = out.entry(bare(&t.name)).or_default();
                for c in &t.columns {
                    for o in &c.options {
                        if let ColumnOption::Check(check) = &o.option {
                            read(&check.expr, held);
                        }
                    }
                }
                for c in &t.constraints {
                    if let TableConstraint::Check(check) = c {
                        read(&check.expr, held);
                    }
                }
            }
            Statement::AlterTable(t) => {
                for op in &t.operations {
                    if let AlterTableOperation::AddConstraint { constraint: TableConstraint::Check(check), .. } = op {
                        read(&check.expr, out.entry(bare(&t.name)).or_default());
                    }
                }
            }
            _ => {}
        }
    }
    out.retain(|_, held| !held.is_empty());
    out
}

/// The statements of a PostgreSQL DDL that the parser reads, one by one, for [`checks`] alone:
/// a statement it does not read gives none, and Postgres runs the text as the pair wrote it
/// either way. Nothing is parsed where the text has no `CHECK` in it.
pub fn read_postgres(ddl: &str) -> Vec<Statement> {
    if !ddl.to_ascii_lowercase().contains("check") {
        return Vec::new();
    }
    let Ok(chunks) = crate::fuzz::lex::split_statements(ddl) else {
        return Vec::new();
    };
    let read = |chunk: &str| {
        let mut parsed = crate::parse::sql(&PostgreSqlDialect {}, chunk).ok()?;
        crate::depth::check(&mut parsed).ok()?;
        Some(parsed)
    };
    chunks.into_iter().filter_map(read).flatten().collect()
}

fn hold(out: &mut BTreeMap<String, Vec<Held>>, column: String, lit: Lit, how: How) {
    let held = out.entry(column).or_default();
    let h = Held { lit, how };
    if !held.contains(&h) {
        held.push(h);
    }
}

/// One `CHECK`, or one conjunct of it.
fn read(e: &Expr, out: &mut BTreeMap<String, Vec<Held>>) {
    match e {
        Expr::Nested(inner) => return read(inner, out),
        Expr::BinaryOp { left, op: BinaryOperator::And, right } => {
            read(left, out);
            return read(right, out);
        }
        Expr::BinaryOp { left, op, right } => {
            let how = match op {
                BinaryOperator::Eq => Some(How::Is),
                BinaryOperator::GtEq => Some(How::From),
                BinaryOperator::Gt => Some(How::Above),
                BinaryOperator::LtEq => Some(How::To),
                BinaryOperator::Lt => Some(How::Below),
                _ => None,
            };
            if let Some(how) = how {
                if let (Some(c), Some(l)) = (literals::column(left), literals::literal(right)) {
                    return hold(out, c, l, how);
                }
                if let (Some(c), Some(l)) = (literals::column(right), literals::literal(left)) {
                    return hold(out, c, l, how.turned());
                }
            }
        }
        Expr::Between { expr, negated: false, low, high } => {
            if let (Some(c), Some(lo), Some(hi)) =
                (literals::column(expr), literals::literal(low), literals::literal(high))
            {
                hold(out, c.clone(), lo, How::From);
                return hold(out, c, hi, How::To);
            }
        }
        Expr::In { expr, target: InTarget::List(list), negated: false, .. } => {
            let listed: Option<Vec<Lit>> = list.iter().map(literals::literal).collect();
            if let (Some(c), Some(listed)) = (literals::column(expr), listed) {
                for l in listed {
                    hold(out, c.clone(), l, How::Is);
                }
                return;
            }
        }
        _ => {}
    }
    for (c, sides) in literals::harvest_wide_expr(e) {
        for side in sides {
            if let Side::Lit(l) = side {
                hold(out, c.clone(), l, How::Near);
            }
        }
    }
}

/// The range the sided constants leave: the greatest of the lower ends and the least of the
/// upper ones, each with whether it is itself outside.
#[derive(Clone, Copy, Debug)]
struct Range<T> {
    lower: Option<(T, bool)>,
    upper: Option<(T, bool)>,
}

impl<T: Copy + PartialOrd> Range<T> {
    fn of(held: &[(T, How)]) -> Range<T> {
        let mut range = Range { lower: None, upper: None };
        for &(k, how) in held {
            match how {
                How::From | How::Above => {
                    let end = (k, how == How::Above);
                    if range.lower.is_none_or(|(l, open)| k > l || (k == l && end.1 && !open)) {
                        range.lower = Some(end);
                    }
                }
                How::To | How::Below => {
                    let end = (k, how == How::Below);
                    if range.upper.is_none_or(|(u, open)| k < u || (k == u && end.1 && !open)) {
                        range.upper = Some(end);
                    }
                }
                How::Is | How::Near => {}
            }
        }
        range
    }

    fn holds(&self, v: T) -> bool {
        self.lower.is_none_or(|(l, open)| if open { v > l } else { v >= l })
            && self.upper.is_none_or(|(u, open)| if open { v < u } else { v <= u })
    }
}

/// The values drawn for constants held as `held` says: each constant's steps, and of those on
/// one side of theirs only the ones within the range all such constants leave. So `c > 0 AND
/// c < 3` gives 1 and 2, and not the 3 and 4 that `c > 0` alone would.
fn spread<T: Copy + PartialOrd>(held: &[(T, How)], step: impl Fn(T, i64) -> T) -> Vec<T> {
    let range = Range::of(held);
    let mut out: Vec<T> = Vec::new();
    for &(k, how) in held {
        for &d in how.steps() {
            let v = step(k, d);
            if (!how.sided() || range.holds(v)) && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

fn text(lit: &Lit) -> &str {
    match lit {
        Lit::Number(t) | Lit::Text(t) => t.trim(),
    }
}

/// A constant as a number, where it is one.
fn number(lit: &Lit) -> Option<f64> {
    text(lit).parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A constant as the whole number that holds an integer column the same way: `c > 1.5` is
/// `c > 1`, and `c >= 1.5` is `c >= 2`.
fn whole(h: &Held) -> Vec<(i128, How)> {
    if let Ok(k) = text(&h.lit).parse::<i128>() {
        return vec![(k, h.how)];
    }
    let Some(x) = number(&h.lit).filter(|x| x.abs() < 9.0e18) else {
        return Vec::new();
    };
    let (below, above) = (x.floor() as i128, x.ceil() as i128);
    match h.how {
        How::Is if below == above => vec![(below, How::Is)],
        How::Is => Vec::new(),
        How::From => vec![(above, How::From)],
        How::Above => vec![(below, How::Above)],
        How::To => vec![(below, How::To)],
        How::Below => vec![(above, How::Below)],
        How::Near if below == above => vec![(below, How::Near)],
        How::Near => vec![(below, How::Near), (above, How::Near)],
    }
}

/// A constant as a day, and the time it goes on with, where it starts with a date.
fn day(lit: &Lit) -> Option<(i64, &str)> {
    let t = text(lit);
    let (date, rest) = match t.char_indices().nth(10) {
        Some((at, c)) if c == ' ' || c == 'T' => t.split_at(at),
        Some(_) => return None,
        None => (t, ""),
    };
    literals::days(date).map(|d| (d, rest))
}

/// The constants that say what the column holds: those of a list (`c IN (…)`, `c = k`), where
/// there is one, since the column then holds nothing else; every constant otherwise.
fn saying(held: &[Held]) -> Vec<&Held> {
    let listed: Vec<&Held> = held.iter().filter(|h| h.how == How::Is).collect();
    if listed.is_empty() {
        held.iter().collect()
    } else {
        listed
    }
}

/// The values a column of domain `vt`, of the type `ty` (as [`literals::values`] reads one),
/// draws from the constants its `CHECK`s hold it against.
///
/// A number or a date gives the values on the side of it the `CHECK` accepts ([`How`]):
/// `level >= 10` gives 10 to 13, `yr < 2100` gives 2096 to 2099, and a constant with no side
/// its two neighbours and itself. A string gives itself. Where the column is held to a list,
/// the list is all it draws. A boolean, a json or an array column draws none, and nor does a
/// string column held against a number.
pub fn values(vt: VType, ty: &str, held: &[Held]) -> Vec<Val> {
    let held = saying(held);
    let mut out: Vec<Val> = Vec::new();
    let mut push = |v: Val| {
        if !out.contains(&v) {
            out.push(v);
        }
    };
    match vt {
        VType::Integer => {
            let max = match kind(ty) {
                Kind::Int(max) => max as i128,
                _ => i64::MAX as i128,
            };
            let constants: Vec<(i128, How)> = held.iter().flat_map(|h| whole(h)).collect();
            for v in spread(&constants, |k, d| k + d as i128) {
                // An integer type's range is one wider below than above.
                if (-max - 1..=max).contains(&v) {
                    push(Val::Int(v as i64));
                }
            }
        }
        VType::Double | VType::Decimal(..) => {
            let constants: Vec<(f64, How)> = held.iter().filter_map(|h| Some((number(&h.lit)?, h.how))).collect();
            for v in spread(&constants, |x, d| x + d as f64) {
                push(Val::Dbl(v + 0.0));
            }
        }
        VType::Date => {
            let constants: Vec<(i64, How)> = held.iter().filter_map(|h| Some((day(&h.lit)?.0, h.how))).collect();
            for v in spread(&constants, |k, d| k + d) {
                push(Val::Date(literals::date(v)));
            }
        }
        VType::Timestamp | VType::TimestampTz => {
            for h in &held {
                match day(&h.lit) {
                    // Whole days either way: the time the constant goes on with is kept.
                    Some((d, rest)) => {
                        for &step in h.how.steps() {
                            push(Val::Ts(format!("{}{rest}", literals::date(d + step))));
                        }
                    }
                    None if matches!(h.lit, Lit::Text(_)) => push(Val::Ts(text(&h.lit).to_string())),
                    None => {}
                }
            }
        }
        VType::Boolean | VType::Json => {}
        VType::Varchar => {
            for h in held.iter().filter(|h| matches!(h.lit, Lit::Text(_))) {
                push(Val::Str(text(&h.lit).to_string()));
            }
        }
        VType::Uuid => {
            for h in &held {
                push(Val::Uuid(text(&h.lit).to_string()));
            }
        }
        _ => {
            for h in &held {
                push(Val::Str(text(&h.lit).to_string()));
            }
        }
    }
    out
}

/// Which values beside [`values`] a column held as `held` says may still take: see [`room`].
#[derive(Clone, Copy, Debug)]
pub struct Room {
    range: Range<f64>,
    listed: bool,
}

impl Room {
    /// Whether the column may take a value that measures `x` ([`measure`]), or one with no
    /// measure: none where it is held to a list, and a number or a day only within the range
    /// its sided constants leave.
    pub fn takes(&self, x: Option<f64>) -> bool {
        !self.listed && x.is_none_or(|x| self.range.holds(x))
    }
}

/// What the constants a column of domain `vt` is held against leave room for, among the
/// literals the pair itself compares the column with: a query that asks for `yr = 2009` is told
/// from another only on a row that holds it, and `yr > 1701 AND yr < 2100` has room for one.
pub fn room(vt: VType, held: &[Held]) -> Room {
    let sided: Vec<(f64, How)> = match vt {
        VType::Integer => {
            held.iter().flat_map(whole).map(|(k, how)| (k as f64, how)).collect()
        }
        VType::Double | VType::Decimal(..) => {
            held.iter().filter_map(|h| Some((number(&h.lit)?, h.how))).collect()
        }
        VType::Date => held.iter().filter_map(|h| Some((day(&h.lit)?.0 as f64, h.how))).collect(),
        _ => Vec::new(),
    };
    Room { range: Range::of(&sided), listed: held.iter().any(|h| h.how == How::Is) }
}

/// What [`Room::takes`] measures a value of a column of domain `vt` by: a number, or the day of
/// a date. `None` for any other, which no range is read for.
pub fn measure(vt: VType, v: &Val) -> Option<f64> {
    match (vt, v) {
        (VType::Integer | VType::Double | VType::Decimal(..), Val::Int(i)) => Some(*i as f64),
        (VType::Integer | VType::Double | VType::Decimal(..), Val::Dbl(d)) => Some(*d),
        (VType::Integer | VType::Double | VType::Decimal(..), Val::Str(s)) => s.trim().parse().ok(),
        (VType::Date, Val::Date(s) | Val::Str(s)) => literals::days(s).map(|d| d as f64),
        _ => None,
    }
}

/// What a constraint trial draws one column from.
#[derive(Clone, Debug)]
pub struct Pool<V> {
    /// The values of its `CHECK`s and, as far as those leave room, of the pair's literals.
    pub values: Vec<V>,
    /// Whether a `CHECK` holds the column.
    pub held: bool,
}

impl<V> Default for Pool<V> {
    fn default() -> Self {
        Pool { values: Vec::new(), held: false }
    }
}

impl<V: Clone + PartialEq> Pool<V> {
    /// The pool of a column: `checked` are the values of its `CHECK`s ([`values`]), `literals`
    /// the pair's own for it, and `takes` whether the `CHECK`s leave room for one of those
    /// ([`Room::takes`]). A column no `CHECK` holds keeps the pair's literals alone.
    pub fn new(held: bool, checked: Vec<V>, literals: &[V], takes: impl Fn(&V) -> bool) -> Pool<V> {
        let mut values = checked;
        for v in literals {
            if (!held || takes(v)) && !values.contains(v) {
                values.push(v.clone());
            }
        }
        // A `CHECK` that gave no value (a length, a pattern) holds the column to nothing here.
        Pool { held: held && !values.is_empty(), values }
    }

    /// A cell of the column, or `None` where it is drawn as in an ordinary trial.
    ///
    /// A column a `CHECK` holds takes one of the pool's values in every cell that is not NULL:
    /// a value of the small domains would only have its row rejected. Any other takes one in
    /// about half its cells, as in a literal trial.
    pub fn cell(&self, nullable: bool, null: &V, rng: &mut StdRng) -> Option<V> {
        if self.values.is_empty() {
            return None;
        }
        if self.held {
            if nullable && rng.random_bool(NULL_SHARE) {
                return Some(null.clone());
            }
            return self.values.choose(rng).cloned();
        }
        if rng.random_bool(0.5) {
            self.values.choose(rng).cloned()
        } else {
            None
        }
    }
}

/// A foreign key as the engine holds it: the columns of its table, by position, and in step
/// with them the columns of the table it references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fk {
    pub cols: Vec<usize>,
    /// The referenced table's place among the pair's tables, which may be the table's own.
    pub parent: usize,
    pub to: Vec<usize>,
}

/// Fill the foreign keys of `row`, a row drawn for the table at `own`, from rows of the tables
/// they reference.
///
/// - **`kept`** holds, per table, the rows the engine accepted in this trial: a referenced
///   table is loaded before the tables that reference it, so these are rows that are there.
/// - **A key copies one row's columns together**, so a key of several columns names a row as
///   surely as a key of one.
/// - **Two keys over a column** (`enrol.course` in a key to `course` and in one to `sitting`)
///   agree where a row lets them: the later key takes a row that holds what the earlier one
///   gave the column, if the referenced table has one.
/// - **A key with a column that may be NULL** is left NULL there one time in five.
/// - **A key to the table itself** copies a row drawn before this one (`earlier`), or the row's
///   own columns where there is none.
/// - **A referenced table with no row** leaves the key as it was drawn.
#[allow(clippy::too_many_arguments)]
pub fn refer<V: Clone + PartialEq>(
    row: &mut [V],
    fks: &[Fk],
    own: usize,
    kept: &[Vec<Vec<V>>],
    earlier: &[Vec<V>],
    nullable: &[bool],
    null: &V,
    rng: &mut StdRng,
) {
    // The columns an earlier key has filled.
    let mut filled: Vec<usize> = Vec::new();
    for fk in fks {
        let free: Vec<usize> =
            fk.cols.iter().copied().filter(|c| nullable[*c] && !filled.contains(c)).collect();
        if !free.is_empty() && rng.random_bool(NULL_SHARE) {
            for c in free {
                row[c] = null.clone();
            }
            continue;
        }
        let rows: &[Vec<V>] = if fk.parent == own { earlier } else { &kept[fk.parent] };
        if rows.is_empty() {
            if fk.parent == own {
                for (c, t) in fk.cols.iter().zip(&fk.to) {
                    row[*c] = row[*t].clone();
                }
                filled.extend(&fk.cols);
            }
            continue;
        }
        let agrees =
            |r: &&Vec<V>| fk.cols.iter().zip(&fk.to).all(|(c, t)| !filled.contains(c) || r[*t] == row[*c]);
        let agreeing: Vec<&Vec<V>> = rows.iter().filter(agrees).collect();
        let chosen: &Vec<V> = match agreeing.choose(rng) {
            Some(r) => r,
            None => &rows[rng.random_range(0..rows.len())],
        };
        for (c, t) in fk.cols.iter().zip(&fk.to) {
            row[*c] = chosen[*t].clone();
        }
        filled.extend(&fk.cols);
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;

    fn read_checks(ddl: &str) -> Checks {
        checks(&read_postgres(ddl))
    }

    fn n(s: &str) -> Lit {
        Lit::Number(s.into())
    }
    fn t(s: &str) -> Lit {
        Lit::Text(s.into())
    }
    fn held(lit: Lit, how: How) -> Held {
        Held { lit, how }
    }

    #[test]
    fn a_check_is_read_as_a_conjunction_with_a_side_for_each_constant() {
        let found = read_checks(
            "CREATE TABLE s (
               term varchar(6) CHECK (term IN ('Fall', 'Spring')),
               yr numeric(4,0) CHECK (yr > 1701 AND yr < 2100),
               seats int, grade int, kind text, note text,
               CHECK (seats BETWEEN 1 AND 500),
               CONSTRAINT g CHECK ((0 <= grade) AND (grade::int <> 7)),
               CHECK (kind = 'a' OR seats > 40),
               CHECK (length(note) > 3)
             );
             CREATE TABLE u (v int);
             ALTER TABLE u ADD CONSTRAINT big CHECK (v >= 100);",
        );
        let s = &found["s"];
        assert_eq!(s["term"], [held(t("Fall"), How::Is), held(t("Spring"), How::Is)]);
        assert_eq!(s["yr"], [held(n("1701"), How::Above), held(n("2100"), How::Below)]);
        // The BETWEEN's two ends, then the constant the OR holds it against, with no side.
        assert_eq!(s["seats"], [held(n("1"), How::From), held(n("500"), How::To), held(n("40"), How::Near)]);
        // A constant on the left turns the comparison round; `<>` has no side.
        assert_eq!(s["grade"], [held(n("0"), How::From), held(n("7"), How::Near)]);
        assert_eq!(s["kind"], [held(t("a"), How::Near)]);
        assert_eq!(s["note"], [held(n("3"), How::Near)]);
        assert_eq!(found["u"]["v"], [held(n("100"), How::From)]);
        // A table with no CHECK is not there, and nor is a DDL with none read at all.
        assert!(read_checks("CREATE TABLE t (a int PRIMARY KEY)").is_empty());
    }

    #[test]
    fn a_held_column_draws_on_the_side_its_check_accepts() {
        let ints = |vs: &[i64]| vs.iter().map(|v| Val::Int(*v)).collect::<Vec<_>>();
        let dbls = |vs: &[f64]| vs.iter().map(|v| Val::Dbl(*v)).collect::<Vec<_>>();
        assert_eq!(values(VType::Integer, "integer", &[held(n("10"), How::From)]), ints(&[10, 11, 12, 13]));
        assert_eq!(values(VType::Integer, "integer", &[held(n("10"), How::Above)]), ints(&[11, 12, 13, 14]));
        assert_eq!(values(VType::Integer, "integer", &[held(n("10"), How::Below)]), ints(&[9, 8, 7, 6]));
        assert_eq!(values(VType::Integer, "integer", &[held(n("10"), How::Near)]), ints(&[9, 10, 11]));
        // Two ends: what both accept.
        let both = [held(n("0"), How::Above), held(n("3"), How::Below)];
        assert_eq!(values(VType::Integer, "integer", &both), ints(&[1, 2]));
        let year = [held(n("1701"), How::Above), held(n("2100"), How::Below)];
        assert_eq!(
            values(VType::Decimal(4, 0), "numeric(4,0)", &year),
            dbls(&[1702.0, 1703.0, 1704.0, 1705.0, 2099.0, 2098.0, 2097.0, 2096.0])
        );
        // A fraction holds an integer column as the whole number next to it does.
        assert_eq!(values(VType::Integer, "integer", &[held(n("1.5"), How::Above)]), ints(&[2, 3, 4, 5]));
        assert_eq!(values(VType::Integer, "integer", &[held(n("1.5"), How::From)]), ints(&[2, 3, 4, 5]));
        // Never past the type's range.
        assert_eq!(values(VType::Integer, "smallint", &[held(n("32766"), How::From)]), ints(&[32766, 32767]));
        // A list is all the column holds, whatever else it is held against.
        let listed = [held(t("on"), How::Is), held(t("off"), How::Is), held(t("x"), How::Near)];
        assert_eq!(values(VType::Varchar, "text", &listed), [Val::Str("on".into()), Val::Str("off".into())]);
        assert_eq!(
            values(VType::Date, "date", &[held(t("2020-03-01"), How::Below)]),
            ["2020-02-29", "2020-02-28", "2020-02-27", "2020-02-26"].map(|d| Val::Date(d.into()))
        );
        assert_eq!(
            values(VType::Timestamp, "timestamp", &[held(t("2020-03-01 12:00:00"), How::From)])[..2],
            ["2020-03-01 12:00:00", "2020-03-02 12:00:00"].map(|d| Val::Ts(d.into()))
        );
        // A string column held against a number, and a boolean, draw none.
        assert!(values(VType::Varchar, "text", &[held(n("3"), How::Near)]).is_empty());
        assert!(values(VType::Boolean, "boolean", &[held(t("true"), How::Is)]).is_empty());
    }

    #[test]
    fn a_held_column_keeps_the_literals_its_check_has_room_for() {
        let year = [held(n("1701"), How::Above), held(n("2100"), How::Below)];
        let room_of = room(VType::Decimal(4, 0), &year);
        let takes = |v: &Val| room_of.takes(measure(VType::Decimal(4, 0), v));
        let literals = [Val::Str("2009".into()), Val::Str("1701".into()), Val::Dbl(2100.0), Val::Int(2099)];
        let pool = Pool::new(true, vec![Val::Dbl(1702.0)], &literals, takes);
        assert_eq!(pool.values, [Val::Dbl(1702.0), Val::Str("2009".into()), Val::Int(2099)]);
        assert!(pool.held);
        // A list has room for nothing else.
        let listed = room(VType::Varchar, &[held(t("on"), How::Is)]);
        assert!(!listed.takes(None));
        // A column no CHECK holds keeps every literal, and is drawn from them as a literal trial
        // draws it.
        let free = Pool::new(false, Vec::new(), &literals, |_| false);
        assert_eq!(free.values.len(), 4);
        assert!(!free.held);
        // A CHECK that gave no value holds the column to nothing.
        assert!(!Pool::<Val>::new(true, Vec::new(), &[], |_| true).held);
    }

    #[test]
    fn a_held_cell_is_always_of_the_pool_or_null() {
        let pool = Pool { values: vec![Val::Int(10), Val::Int(11)], held: true };
        let mut rng = StdRng::seed_from_u64(7);
        let mut nulls = 0;
        for _ in 0..200 {
            match pool.cell(true, &Val::Null, &mut rng) {
                Some(Val::Null) => nulls += 1,
                Some(v) => assert!(pool.values.contains(&v)),
                None => panic!("a held column drew from the small domains"),
            }
            assert!(matches!(pool.cell(false, &Val::Null, &mut rng), Some(Val::Int(_))));
        }
        assert!((10..80).contains(&nulls), "{nulls} NULLs of 200");
        assert_eq!(Pool::<Val>::default().cell(true, &Val::Null, &mut rng), None);
    }

    #[test]
    fn a_row_takes_every_column_of_a_key_from_one_kept_row() {
        // Table 0 is referenced by table 1 on two columns, and table 1 by itself on one.
        let kept = vec![vec![vec![Val::Int(7), Val::Str("x".into())], vec![Val::Int(8), Val::Str("y".into())]], vec![]];
        let fks = [Fk { cols: vec![1, 2], parent: 0, to: vec![0, 1] }];
        let mut rng = StdRng::seed_from_u64(1);
        for _ in 0..50 {
            let mut row = vec![Val::Int(0), Val::Int(0), Val::Str("a".into())];
            refer(&mut row, &fks, 1, &kept, &[], &[false, false, false], &Val::Null, &mut rng);
            assert!(kept[0].iter().any(|p| p[0] == row[1] && p[1] == row[2]), "{row:?}");
        }
        // A key that may be NULL is NULL some of the time, in the columns that may be.
        let mut nulls = 0;
        for _ in 0..200 {
            let mut row = vec![Val::Int(0), Val::Int(0), Val::Str("a".into())];
            refer(&mut row, &fks, 1, &kept, &[], &[false, true, false], &Val::Null, &mut rng);
            nulls += usize::from(row[1] == Val::Null);
        }
        assert!((10..80).contains(&nulls), "{nulls} NULL keys of 200");
        // A second key over a column the first filled takes a row that agrees with it.
        let kept = vec![
            vec![vec![Val::Int(7)], vec![Val::Int(8)]],
            vec![vec![Val::Int(8), Val::Str("p".into())], vec![Val::Int(7), Val::Str("q".into())]],
            vec![],
        ];
        let fks = [
            Fk { cols: vec![0], parent: 0, to: vec![0] },
            Fk { cols: vec![0, 1], parent: 1, to: vec![0, 1] },
        ];
        for _ in 0..50 {
            let mut row = vec![Val::Int(0), Val::Str("a".into())];
            refer(&mut row, &fks, 2, &kept, &[], &[false, false], &Val::Null, &mut rng);
            assert!(kept[1].contains(&row), "{row:?}");
        }
        // A key to the table itself: the row's own key where no row came before, else an earlier row's.
        let fks = [Fk { cols: vec![1], parent: 0, to: vec![0] }];
        let mut first = vec![Val::Int(5), Val::Int(0)];
        refer(&mut first, &fks, 0, &[vec![]], &[], &[false, false], &Val::Null, &mut rng);
        assert_eq!(first, [Val::Int(5), Val::Int(5)]);
        let mut second = vec![Val::Int(6), Val::Int(0)];
        refer(&mut second, &fks, 0, &[vec![]], std::slice::from_ref(&first), &[false, false], &Val::Null, &mut rng);
        assert_eq!(second, [Val::Int(6), Val::Int(5)]);
        // A referenced table with no row leaves the key as drawn.
        let fks = [Fk { cols: vec![0], parent: 0, to: vec![0] }];
        let mut orphan = vec![Val::Int(1)];
        refer(&mut orphan, &fks, 1, &[vec![], vec![]], &[], &[false], &Val::Null, &mut rng);
        assert_eq!(orphan, [Val::Int(1)]);
    }
}
