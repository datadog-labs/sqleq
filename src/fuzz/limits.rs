// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `LIMIT`, `OFFSET` and `FETCH`: which of them can cut rows, and whether the rows they keep are
//! determined.
//!
//! A cut over rows whose order leaves ties keeps an arbitrary choice among the tied rows, so two
//! runs of the *same* query can return different bags. `test_pair` then trusts only a
//! difference in cardinality, which no tie-break can change -- so long as nothing above the cut can
//! tell which rows it kept. A level above that filters them, joins on them, groups or deduplicates
//! them, or tests membership in them can turn the choice into a difference in cardinality as well,
//! so a cut under one leaves nothing to compare and makes the pair `NONDET-SKIP` ([`Cut::counted`]),
//! as a `DISTINCT ON` there does ([`Choice::Unbounded`]). Two things narrow the rule back down:
//!
//! * a count that is a bare `$N` and nothing else is bound so that it cuts nothing -- a large
//!   `LIMIT`, an `OFFSET` of 0 -- and a literal `OFFSET 0`, `LIMIT ALL` or `LIMIT NULL` cuts nothing
//!   either;
//! * a cut whose `ORDER BY` is a *total* order on the rows it orders keeps a determined set of rows,
//!   so the bag it returns is a function of the instance and can be compared whole ([`Cut::total`]);
//!   and so is the bag of a cut whose tied rows are the same row in everything the level returns,
//!   whichever of them it keeps ([`is_determined`]).
//!
//! Everything is read off the Postgres parse, so `LIMIT (1)`, `FETCH FIRST ROW ONLY` and
//! `LIMIT ($1)` are seen for what they are. A statement that does not parse is scanned for the
//! keywords instead and every cut in it is taken to be nondeterministic.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use sqlparser::ast::{
    BinaryOperator, Distinct, Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments,
    GroupByExpr, Ident, JoinConstraint, JoinOperator, LimitClause, NamedWindowExpr, ObjectName,
    ObjectNamePart, OrderByKind, Query, Select, SelectItem, SelectItemQualifiedWildcardKind,
    SetExpr, SetOperator, SetQuantifier, Statement, TableFactor, Value, Visit, Visitor,
    WindowFrameUnits, WindowSpec, WindowType,
};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::keywords::Keyword;
use sqlparser::tokenizer::Token;

use crate::fuzz::lex::significant;
use crate::fuzz::schema::{resolve, Column, Schema, Table, VType};

/// Which clause a `$N` count belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Count {
    /// `LIMIT $N` or `FETCH FIRST $N ROWS`: cuts nothing when bound large.
    Limit,
    /// `OFFSET $N`: cuts nothing when bound to 0.
    Offset,
}

/// One query level that carries a `LIMIT`, `OFFSET` or `FETCH`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cut {
    /// The counts at this level that are a bare `$N` (parentheses allowed), with their clause.
    pub params: Vec<(u32, Count)>,
    /// A count that cuts whatever is bound: any literal or expression other than `0`, `ALL` or
    /// `NULL`, and `FETCH FIRST ROW ONLY`, whose count is an implicit 1.
    pub fixed: bool,
    /// Whether the rows any count keeps at this level are determined: its `ORDER BY` is a total
    /// order on its rows ([`is_total`]), or the rows that tie under it are one row to everything
    /// that reads the level ([`is_determined`]).
    pub total: bool,
    /// Whether the levels above this one see no more of its rows than how many there are, so the
    /// choice among tied rows can change which rows the statement returns but not how many: it sits
    /// at the top of the statement, or under an `EXISTS`, behind levels that read its rows only in
    /// their select lists (`counted_queries` lists them). Under a `WHERE` or a join condition that
    /// reads them, a `GROUP BY` or an `IN`, the choice decides the cardinality too (issue #124).
    pub counted: bool,
}

/// The cuts in `sql`, one per query level that has one, subqueries and CTEs included.
pub fn cuts(sql: &str, schema: &Schema) -> Vec<Cut> {
    let Ok(stmts) = crate::parse::sql(&PostgreSqlDialect {}, sql) else {
        return unparsed(sql);
    };
    cuts_parsed(&stmts, schema, Equality::Typed)
}

/// [`cuts`] of statements already parsed, by whichever dialect's parser, with what an equality
/// says about its operands on the engine that will run them ([`Equality`]).
pub fn cuts_parsed(stmts: &[Statement], schema: &Schema, eq: Equality) -> Vec<Cut> {
    let mut ctes = CteNames::default();
    for st in stmts {
        let _ = Statement::visit(st, &mut ctes);
    }
    let mut finder = Finder {
        schema,
        ctes: ctes.0,
        counted: counted_queries(stmts),
        eq,
        out: Vec::new(),
    };
    for st in stmts {
        let _ = Statement::visit(st, &mut finder);
    }
    finder.out
}

/// What `x = y` being true says about `x` and `y`, which [`is_total`]'s closure rests on, and
/// which is the engine's to say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Equality {
    /// Postgres and DuckDB: `=` holds between two values of one type family, or the statement does
    /// not run. So two rows that agree on `x` agree on `y`, and a column equal to a constant has
    /// one value.
    #[default]
    Typed,
    /// MySQL: `=` converts its operands until they compare, a string against a number as numbers,
    /// so `'1' = 1`, `'1.0' = 1` and `'01' = 1` all hold. Two rows that agree on a number say
    /// nothing of a string equal to it, and a string column equal to a number has many values.
    /// An equality is used only where it compares without converting a string: two columns of
    /// one family (numbers, strings, dates, timestamps, times), a number column and a number, a
    /// string or a temporal column and a quoted string. Strings are taken to compare by identity,
    /// which is so under the binary collation the MySQL engine requires of every column it loads
    /// ([`crate::fuzz`]'s `my` module).
    Coercing,
    /// SQLite, over rows that hold in each column a value of the kind the column declares (the
    /// `lite` module's typed rows): `=` compares two values of one kind as they are, and converts
    /// a string to a number only where the other operand is a column of numbers and the string
    /// reads as one. So an integer or a float column equal to anything is one number, and so is
    /// a column declared a date, whose strings do not read as numbers: such a column is pinned by
    /// whatever it is held equal to, a column of an outer query among them. A string column is
    /// one value where it is held equal to a literal, which is compared as a string; equal to a
    /// column of numbers it is any string that reads as that number (`'1'`, `'01'`, `'1.0'`), and
    /// a column of an outer query may be one. Between two columns an equality is used as
    /// [`Equality::Coercing`] uses it, within one family. Strings compare by identity, which is
    /// so under `BINARY`, the one collation the engine runs.
    Affinity,
}

/// The families [`Equality::Coercing`] compares within.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    Number,
    Text,
    Date,
    Timestamp,
    Time,
}

pub(super) fn family(vt: VType) -> Option<Family> {
    match vt {
        VType::Integer | VType::Double | VType::Decimal(..) => Some(Family::Number),
        VType::Varchar => Some(Family::Text),
        VType::Date => Some(Family::Date),
        VType::Timestamp => Some(Family::Timestamp),
        VType::Time => Some(Family::Time),
        _ => None,
    }
}

impl Equality {
    /// Whether `x = y` between two columns makes either one determine the other.
    fn joins(self, x: &Column, y: &Column) -> bool {
        match self {
            Equality::Typed => true,
            Equality::Coercing | Equality::Affinity => {
                !x.array && !y.array && family(x.vt).is_some() && family(x.vt) == family(y.vt)
            }
        }
    }

    /// Whether `x = constant` leaves `x` one value. `constant` is one [`is_constant`] accepts.
    fn pins(self, x: &Column, constant: &Expr) -> bool {
        match self {
            Equality::Typed => true,
            Equality::Coercing => match (family(x.vt), strip(constant)) {
                (Some(_), _) if x.array => false,
                (Some(Family::Number), Expr::Value(v)) => matches!(v.value, Value::Number(..)),
                (Some(_), Expr::Value(v)) => matches!(
                    v.value,
                    Value::SingleQuotedString(_) | Value::DoubleQuotedString(_)
                ),
                // An outer column, whose type is not read here.
                _ => false,
            },
            Equality::Affinity => match (family(x.vt), strip(constant)) {
                (Some(_), _) if x.array => false,
                (Some(Family::Text), Expr::Value(v)) => matches!(
                    v.value,
                    Value::Number(..) | Value::SingleQuotedString(_) | Value::DoubleQuotedString(_)
                ),
                // An outer column, which may be one of numbers.
                (Some(Family::Text), _) => false,
                (Some(Family::Number | Family::Date | Family::Timestamp), _) => true,
                _ => false,
            },
        }
    }

    /// Whether a select item with no alias has a name an `ORDER BY` can sort by ([`named`]):
    /// Postgres derives one. MySQL and SQLite call such an item by its text, which is no bare
    /// name unless the item is a column, and then it is the column either way.
    fn names_items(self) -> bool {
        match self {
            Equality::Typed => true,
            Equality::Coercing | Equality::Affinity => false,
        }
    }

    /// Whether an `ORDER BY` name is an alias that differs from it by case alone: MySQL and
    /// SQLite compare the two without case.
    fn aliases_without_case(self) -> bool {
        match self {
            Equality::Typed => false,
            Equality::Coercing | Equality::Affinity => true,
        }
    }
}

/// A statement the parser rejected: any `LIMIT`/`OFFSET`/`FETCH` keyword is one cut that cuts, is
/// not known to be ordered, and may sit anywhere, which leaves nothing to compare -- sound whatever
/// the clause turns out to say.
fn unparsed(sql: &str) -> Vec<Cut> {
    let has = significant(sql)
        .map(|toks| {
            toks.iter().any(|t| {
                matches!(&t.token, Token::Word(w)
                    if w.quote_style.is_none()
                        && matches!(w.keyword, Keyword::LIMIT | Keyword::OFFSET | Keyword::FETCH))
            })
        })
        .unwrap_or_else(|| {
            let l = sql.to_lowercase();
            l.contains("limit") || l.contains("offset") || l.contains("fetch")
        });
    if has {
        vec![Cut {
            params: Vec::new(),
            fixed: true,
            total: false,
            counted: false,
        }]
    } else {
        Vec::new()
    }
}

/// The queries whose number of rows fixes the statement's, or an `EXISTS`'s answer, whichever rows
/// they are, by address, which is what the visitor sees: however such a query settles its ties, the
/// cardinality of the result is a function of how many rows it returns, and an `EXISTS` reads
/// nothing but whether it returns one.
///
/// The descent starts at the statement's own query, at an `INSERT`'s source when no `ON CONFLICT`
/// can turn a row away, and at every `EXISTS` subquery, and passes down through
///
/// * parentheses, and both branches of a `UNION ALL`;
/// * a subquery in the `FROM` of a `SELECT` that nothing at that level reads to decide which rows
///   it returns ([`passed_on`]): a select list over it, or a join whose conditions read none of its
///   columns, which pairs every row it returns with the same rows of the other side;
/// * an `ORDER BY`, but not a cut: it stops at a query with a `LIMIT`, `OFFSET` or `FETCH` of its
///   own, since a query below one is not handed on whole.
///
/// It goes nowhere else: not under a `WHERE` or a join condition that reads the subquery, a `GROUP
/// BY`, `DISTINCT` or `UNION`, into an `IN`, `ANY` or scalar subquery, a CTE, or an `UPDATE` or
/// `DELETE`. Leaving a query out only makes a cut in it skip the pair, so every approximation here
/// is a sound one. It is the walk [`top_selects`] makes for `DISTINCT ON`, widened by the `FROM`
/// subqueries and the `EXISTS`.
fn counted_queries(stmts: &[Statement]) -> HashSet<usize> {
    let mut out = HashSet::new();
    for st in stmts {
        match st {
            Statement::Query(q) => counted_query(q, &mut out),
            Statement::Insert(ins) if ins.on.is_none() => {
                if let Some(src) = &ins.source {
                    counted_query(src, &mut out);
                }
            }
            _ => {}
        }
        let _ = Statement::visit(st, &mut ExistsRoots(&mut out));
    }
    out
}

/// Every `EXISTS` subquery is a root of [`counted_queries`]'s descent.
struct ExistsRoots<'a>(&'a mut HashSet<usize>);

impl Visitor for ExistsRoots<'_> {
    type Break = ();
    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if let Expr::Exists { subquery, .. } = e {
            counted_query(subquery, self.0);
        }
        ControlFlow::Continue(())
    }
}

fn counted_query(q: &Query, out: &mut HashSet<usize>) {
    out.insert(q as *const Query as usize);
    let own = clauses(q);
    if own.fixed || !own.params.is_empty() {
        return;
    }
    counted_body(&q.body, out);
}

fn counted_body(body: &SetExpr, out: &mut HashSet<usize>) {
    match body {
        SetExpr::Query(q) => counted_query(q, out),
        SetExpr::SetOperation {
            op: SetOperator::Union,
            set_quantifier: SetQuantifier::All,
            left,
            right,
        } => {
            counted_body(left, out);
            counted_body(right, out);
        }
        SetExpr::Select(sel) => {
            for q in passed_on(sel) {
                counted_query(q, out);
            }
        }
        _ => {}
    }
}

/// The subqueries in a `SELECT` level's `FROM` whose number of rows fixes the level's, whichever
/// rows they are.
///
/// The level must not choose among its rows by anything: no `WHERE` that reads the subquery, no
/// `GROUP BY`, `HAVING` or `DISTINCT`, and no set-returning function in its select list, which can
/// return several rows for one. An aggregate with no `GROUP BY` returns one row however many it is
/// handed, so it needs no test. A subquery then qualifies when nothing else at the level reads its
/// columns: no join condition, and no other `FROM` entry that can see it (a `LATERAL` subquery, a
/// function, a join nested in parentheses). A join whose condition does not read the subquery pairs
/// each of its rows with one set of rows of the other side, and an outer join adds a row for each
/// that pairs with nothing, so the count is a function of how many rows the subquery returns -- for
/// a `LATERAL` one, of how many it returns for each row it is evaluated for. A join `USING` columns
/// or `NATURAL` reads columns by name, and stops every subquery at its level.
fn passed_on(sel: &Select) -> Vec<&Query> {
    let mut srf = HasSetReturning::default();
    for item in &sel.projection {
        let _ = item.visit(&mut srf);
    }
    let plain = !srf.0
        && sel.distinct.is_none()
        && sel.top.is_none()
        && sel.prewhere.is_none()
        && sel.lateral_views.is_empty()
        && sel.connect_by.is_empty()
        && matches!(&sel.group_by, GroupByExpr::Expressions(e, m) if e.is_empty() && m.is_empty())
        && sel.having.is_none()
        && sel.qualify.is_none();
    if !plain {
        return Vec::new();
    }
    let mut entries: Vec<&TableFactor> = Vec::new();
    let mut conditions: Vec<&Expr> = sel.selection.iter().collect();
    for twj in &sel.from {
        entries.push(&twj.relation);
        for j in &twj.joins {
            let constraint = match &j.join_operator {
                JoinOperator::Join(c)
                | JoinOperator::Inner(c)
                | JoinOperator::Left(c)
                | JoinOperator::LeftOuter(c)
                | JoinOperator::Right(c)
                | JoinOperator::RightOuter(c)
                | JoinOperator::FullOuter(c)
                | JoinOperator::CrossJoin(c) => c,
                _ => return Vec::new(),
            };
            match constraint {
                JoinConstraint::On(e) => conditions.push(e),
                JoinConstraint::None => {}
                JoinConstraint::Using(_) | JoinConstraint::UsingAlias(..) | JoinConstraint::Natural => {
                    return Vec::new()
                }
            }
            entries.push(&j.relation);
        }
    }
    let mut out = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let TableFactor::Derived {
            subquery,
            alias,
            sample: None,
            ..
        } = entry
        else {
            continue;
        };
        let mut reads = ReadsSubquery {
            alias: alias.as_ref().map(|a| a.name.value.to_lowercase()),
            columns: match alias {
                Some(a) if !a.columns.is_empty() => Some(
                    a.columns
                        .iter()
                        .map(|c| c.name.value.to_lowercase())
                        .collect(),
                ),
                _ => output_columns(&subquery.body),
            },
            hit: false,
        };
        for e in &conditions {
            let _ = e.visit(&mut reads);
        }
        for (k, other) in entries.iter().enumerate() {
            // A plain table, or a subquery that is not `LATERAL`, cannot see another entry.
            let blind = matches!(
                other,
                TableFactor::Table { args: None, .. } | TableFactor::Derived { lateral: false, .. }
            );
            if k != i && !blind {
                let _ = other.visit(&mut reads);
            }
        }
        if !reads.hit {
            out.push(&**subquery);
        }
    }
    out
}

/// The names of the columns a query body returns, lowercased; `None` where one is not a bare name
/// or an alias, or a `*` stands in the select list.
fn output_columns(body: &SetExpr) -> Option<HashSet<String>> {
    match body {
        SetExpr::Select(sel) => sel
            .projection
            .iter()
            .map(|item| match item {
                SelectItem::ExprWithAlias { alias, .. } => Some(alias.value.to_lowercase()),
                SelectItem::UnnamedExpr(Expr::Identifier(id)) => Some(id.value.to_lowercase()),
                SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => {
                    parts.last().map(|id| id.value.to_lowercase())
                }
                _ => None,
            })
            .collect(),
        SetExpr::Query(q) => output_columns(&q.body),
        SetExpr::SetOperation { left, .. } => output_columns(left),
        _ => None,
    }
}

/// Whether anything visited may read a `FROM` subquery's columns: a name qualified by its alias, the
/// alias itself (a whole-row reference), or a bare name it returns -- any bare name, when the names
/// it returns are not known.
struct ReadsSubquery {
    alias: Option<String>,
    columns: Option<HashSet<String>>,
    hit: bool,
}

impl ReadsSubquery {
    fn names_it(&self, id: &sqlparser::ast::Ident) -> bool {
        self.alias.as_deref() == Some(id.value.to_lowercase().as_str())
    }
}

impl Visitor for ReadsSubquery {
    type Break = ();

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        let hit = match e {
            Expr::Identifier(id) => {
                self.names_it(id)
                    || self
                        .columns
                        .as_ref()
                        .is_none_or(|c| c.contains(&id.value.to_lowercase()))
            }
            Expr::CompoundIdentifier(parts) => parts.iter().any(|p| self.names_it(p)),
            Expr::QualifiedWildcard(name, _) => name.0.iter().any(|p| {
                matches!(p, ObjectNamePart::Identifier(id) if self.names_it(id))
            }),
            Expr::Function(f) => match &f.args {
                FunctionArguments::List(list) => list.args.iter().any(|a| {
                    let arg = match a {
                        FunctionArg::Unnamed(arg)
                        | FunctionArg::Named { arg, .. }
                        | FunctionArg::ExprNamed { arg, .. } => arg,
                    };
                    matches!(arg, FunctionArgExpr::QualifiedWildcard(name)
                        if name.0.iter().any(|p| {
                            matches!(p, ObjectNamePart::Identifier(id) if self.names_it(id))
                        }))
                }),
                _ => false,
            },
            _ => false,
        };
        if hit {
            self.hit = true;
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
}

/// Every CTE name declared anywhere in the statement: a `FROM` entry spelled like one may be the CTE
/// rather than the table, and only a table's keys are known.
#[derive(Default)]
struct CteNames(HashSet<String>);

impl Visitor for CteNames {
    type Break = ();
    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        if let Some(w) = &q.with {
            for cte in &w.cte_tables {
                self.0.insert(cte.alias.name.value.to_lowercase());
            }
        }
        ControlFlow::Continue(())
    }
}

struct Finder<'a> {
    schema: &'a Schema,
    ctes: HashSet<String>,
    /// [`counted_queries`].
    counted: HashSet<usize>,
    eq: Equality,
    out: Vec<Cut>,
}

/// What a count expression says about the rows it can cut.
enum CountExpr {
    Param(u32),
    /// `0`, `NULL`: nothing is cut.
    Nothing,
    Other,
}

fn count_of(e: &Expr) -> CountExpr {
    match e {
        Expr::Nested(inner) => count_of(inner),
        Expr::Value(v) => match &v.value {
            Value::Placeholder(p) => match p.strip_prefix('$').and_then(|d| d.parse().ok()) {
                Some(n) => CountExpr::Param(n),
                None => CountExpr::Other,
            },
            Value::Null => CountExpr::Nothing,
            Value::Number(n, _) if n.parse::<f64>().is_ok_and(|x| x == 0.0) => CountExpr::Nothing,
            _ => CountExpr::Other,
        },
        _ => CountExpr::Other,
    }
}

/// The counts of `q`'s own `LIMIT`, `OFFSET` and `FETCH`: [`Cut::params`] and [`Cut::fixed`], the
/// rest left at its default.
fn clauses(q: &Query) -> Cut {
    let mut cut = Cut::default();
    let add = |e: &Expr, kind: Count, cut: &mut Cut| match count_of(e) {
        CountExpr::Param(n) => cut.params.push((n, kind)),
        CountExpr::Nothing => {}
        CountExpr::Other => cut.fixed = true,
    };
    match &q.limit_clause {
        Some(LimitClause::LimitOffset { limit, offset, .. }) => {
            if let Some(l) = limit {
                add(l, Count::Limit, &mut cut);
            }
            if let Some(o) = offset {
                add(&o.value, Count::Offset, &mut cut);
            }
        }
        Some(LimitClause::OffsetCommaLimit { offset, limit }) => {
            add(limit, Count::Limit, &mut cut);
            add(offset, Count::Offset, &mut cut);
        }
        None => {}
    }
    if let Some(f) = &q.fetch {
        match &f.quantity {
            Some(e) => add(e, Count::Limit, &mut cut),
            None => cut.fixed = true, // `FETCH FIRST ROW ONLY` keeps one row
        }
    }
    cut
}

impl Visitor for Finder<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        let mut cut = clauses(q);
        if cut.fixed || !cut.params.is_empty() {
            cut.total = is_determined_under(q, self.schema, &self.ctes, self.eq);
            cut.counted = self.counted.contains(&(q as *const Query as usize));
            self.out.push(cut);
        }
        ControlFlow::Continue(())
    }
}

/// Functions that can return several rows from the select list. One of them in the projection
/// multiplies a source row into rows that share every `ORDER BY` value, so the order is not total
/// however keyed the tables are. The list holds Postgres's and DuckDB's, for both engines.
const SET_RETURNING: &[&str] = &[
    "unnest",
    "generate_series",
    "generate_subscripts",
    "range",
    "json_array_elements",
    "json_array_elements_text",
    "jsonb_array_elements",
    "jsonb_array_elements_text",
    "json_object_keys",
    "jsonb_object_keys",
    "json_each",
    "json_each_text",
    "jsonb_each",
    "jsonb_each_text",
    "json_to_recordset",
    "jsonb_to_recordset",
    "json_populate_recordset",
    "jsonb_populate_recordset",
    "jsonb_path_query",
    "regexp_matches",
    "regexp_split_to_table",
    "string_to_table",
];

#[derive(Default)]
struct HasSetReturning(bool);

impl Visitor for HasSetReturning {
    type Break = ();
    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if let Expr::Function(f) = e {
            let name = f
                .name
                .0
                .last()
                .and_then(|p| match p {
                    ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
                    _ => None,
                })
                .unwrap_or_default();
            if SET_RETURNING.contains(&name.as_str()) {
                self.0 = true;
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }
}

/// One table in a `FROM` clause: the name it is visible under, and its declaration.
struct Inst<'a> {
    name: String,
    table: &'a Table,
}

/// A column of an instance: (instance index, column index).
type Col = (usize, usize);

/// Whether `q`'s `ORDER BY` is a total order on its rows: no two of them can tie.
///
/// A static, deliberately narrow check. The level must be a plain `SELECT` (no set operation, no
/// `DISTINCT ON`, no set-returning function in its projection) over base tables joined by inner or
/// cross joins, every one of them declared in the DDL. Then a row is one combination of one row of
/// each table, and two rows that agree on every `ORDER BY` value are the same row if those values
/// *determine* a row of every table. That is computed as a closure, starting from the `ORDER BY`
/// columns (an output alias or position counts as the column it names) and from the columns an
/// equality conjunct pins to a constant, a parameter or an outer column:
///
/// * an equality conjunct `x = y` between two columns, in `WHERE` or an inner join's `ON`/`USING`,
///   makes either one determine the other;
/// * a UNIQUE or PRIMARY KEY whose columns are all determined and cannot be NULL on these rows --
///   declared NOT NULL, or held by an equality or `IS NOT NULL` conjunct, which no NULL satisfies --
///   determines that table's row, and with it every column of the table.
///
/// The order is total when every table's row is determined -- or, for a `GROUP BY` level, when every
/// grouping column is, since a group is identified by those. Every rule only ever adds columns a
/// conjunct or a key really fixes, so an answer of `true` is a proof; anything outside the narrow
/// shape answers `false`, which keeps the cardinality-only comparison.
pub fn is_total(q: &Query, schema: &Schema, ctes: &HashSet<String>) -> bool {
    is_total_under(q, schema, ctes, Equality::Typed)
}

/// [`is_total`], with what an equality says about its operands ([`Equality`]).
fn is_total_under(q: &Query, schema: &Schema, ctes: &HashSet<String>, eq: Equality) -> bool {
    let Some(OrderByKind::Expressions(items)) = q.order_by.as_ref().map(|o| &o.kind) else {
        return false;
    };
    let SetExpr::Select(sel) = &*q.body else {
        return false;
    };
    if matches!(sel.distinct, Some(Distinct::On(_))) {
        return false;
    }
    closure(sel, schema, ctes, eq, |insts| {
        items
            .iter()
            .filter_map(|item| order_column(&item.expr, sel, insts, eq))
            .collect()
    })
    .is_some_and(|c| c.total(sel))
}

/// Whether the rows a cut at `q` keeps are determined, as a bag of the rows the level returns:
/// [`Cut::total`].
///
/// They are when the `ORDER BY` is a total order ([`is_total`]). They also are when it is not,
/// or when there is none, as long as the rows that tie cannot be told apart in what the level
/// returns (issue #415). The closure of [`is_total`] is taken from the same seeds: the `ORDER BY`
/// columns, none of them where there is no `ORDER BY` and every row ties with every other, and
/// the columns a conjunct pins. Two rows that tie agree on every column in it. So when the select
/// list reads no other column (`indistinct`, which also wants no `GROUP BY`, no `HAVING` and no
/// subquery there) and calls no window function, which would number the tied rows apart, the
/// tied rows are one output row. The level's rows in order are then one sequence of output rows
/// however the ties fall, and a count cuts that sequence at the same place:
///
/// ```sql
/// SELECT ts FROM t WHERE k = $1 ORDER BY k, ts LIMIT 1   -- the least ts, whichever row has it
/// SELECT 1 FROM t WHERE k = $1 LIMIT 1                   -- 1, if any row has that k
/// ```
///
/// "Agree" is "are equal", and two equal values are one value in the result only because no
/// column is given two values that are equal and not the same (the generator's domains: no `A`
/// beside `a` in a `citext`, one spelling of a number), which is what [`choices`] rests on too.
/// That is said of a column, and of nothing computed: `coalesce(a, b)` ties on `a` from one
/// `citext` column and `A` from the other, and `s::citext` on two strings of one column. So a
/// select item the `ORDER BY` sorts by is asked what it reads like any other, and `SELECT
/// lower(s) AS l FROM t ORDER BY l LIMIT 1` is not taken for determined, though its tied rows are
/// equal in `l`.
pub fn is_determined(q: &Query, schema: &Schema, ctes: &HashSet<String>) -> bool {
    is_determined_under(q, schema, ctes, Equality::Typed)
}

/// [`is_determined`], with what an equality says about its operands ([`Equality`]).
pub(super) fn is_determined_under(q: &Query, schema: &Schema, ctes: &HashSet<String>, eq: Equality) -> bool {
    let order_by: Vec<Expr> = match q.order_by.as_ref().map(|o| &o.kind) {
        Some(OrderByKind::Expressions(items)) => items.iter().map(|i| i.expr.clone()).collect(),
        Some(OrderByKind::All(_)) => return false,
        None => Vec::new(),
    };
    let SetExpr::Select(sel) = &*q.body else {
        return false;
    };
    if matches!(sel.distinct, Some(Distinct::On(_))) {
        return false;
    }
    closure(sel, schema, ctes, eq, |insts| {
        order_by.iter().filter_map(|e| order_column(e, sel, insts, eq)).collect()
    })
    .is_some_and(|c| {
        c.total(sel) || (level_windows(sel, &order_by).is_empty() && indistinct(sel, &c))
    })
}

/// The columns of one `SELECT` level that two of its rows agree on once they agree on some `seeds`,
/// and the tables whose row that determines: [`is_total`]'s closure, described there.
struct Closure<'a> {
    insts: Vec<Inst<'a>>,
    known: HashSet<Col>,
    whole: HashSet<usize>,
}

impl Closure<'_> {
    /// Whether two rows that agree on the seeds are one row: every table's row is determined, or,
    /// at a `GROUP BY` level, every grouping column is.
    fn total(&self, sel: &Select) -> bool {
        match &sel.group_by {
            GroupByExpr::Expressions(exprs, mods) if !exprs.is_empty() => {
                mods.is_empty()
                    && exprs.iter().all(|e| {
                        column(e, &self.insts).is_some_and(|c| self.known.contains(&c))
                    })
            }
            GroupByExpr::Expressions(..) => self.whole.len() == self.insts.len(),
            GroupByExpr::All(_) => false,
        }
    }
}

/// What two rows of one `SELECT` level agree on once they agree on some columns of it: the
/// closure of [`is_total`], for an engine's own rule about a choice among rows (SQLite's column
/// outside a `GROUP BY`, in the `lite` module). Only the SQLite engine has such a rule, so this
/// and what follows it are compiled with that engine, and for the tests here.
#[cfg(any(test, feature = "sqlite"))]
pub(super) struct Agreed<'a>(Closure<'a>);

#[cfg(any(test, feature = "sqlite"))]
impl Agreed<'_> {
    /// Whether two such rows agree on the column `e` names; `None` where `e` names no one column
    /// of the level's tables.
    pub(super) fn on(&self, e: &Expr) -> Option<bool> {
        column(e, &self.0.insts).map(|c| self.0.known.contains(&c))
    }

    /// Whether two such rows are the same row of every table of the level, and so agree on every
    /// column it has.
    pub(super) fn whole(&self) -> bool {
        self.0.whole.len() == self.0.insts.len()
    }
}

/// [`Agreed`] for the rows of `sel` that agree on the columns `seeds` name, those of them that
/// are columns of its tables; `None` outside the shape [`is_total`] reads.
#[cfg(any(test, feature = "sqlite"))]
pub(super) fn agreed<'a>(
    sel: &'a Select,
    schema: &'a Schema,
    ctes: &HashSet<String>,
    eq: Equality,
    seeds: &[&Expr],
) -> Option<Agreed<'a>> {
    closure(sel, schema, ctes, eq, |insts| seeds.iter().filter_map(|e| column(e, insts)).collect()).map(Agreed)
}

/// Every CTE name the statements declare, lower-cased: what [`agreed`] and
/// [`is_determined_under`] take a `FROM` entry spelled like one for.
#[cfg(any(test, feature = "sqlite"))]
pub(super) fn cte_names(stmts: &[Statement]) -> HashSet<String> {
    let mut ctes = CteNames::default();
    for st in stmts {
        let _ = Statement::visit(st, &mut ctes);
    }
    ctes.0
}

/// [`is_total`]'s closure over `sel`, from the columns `seeds` picks out of its `FROM` tables; `None`
/// outside the shape described there.
fn closure<'a>(
    sel: &'a Select,
    schema: &'a Schema,
    ctes: &HashSet<String>,
    eq: Equality,
    seeds: impl FnOnce(&[Inst<'a>]) -> Vec<Col>,
) -> Option<Closure<'a>> {
    let mut srf = HasSetReturning::default();
    for item in &sel.projection {
        let _ = item.visit(&mut srf);
    }
    if srf.0 {
        return None;
    }
    let (insts, mut conjuncts, usings) = from_clause(sel, schema, ctes)?;
    if let Some(w) = &sel.selection {
        split_and(w, &mut conjuncts);
    }

    // An equality that holds says both operands are not NULL on every engine; what else it says
    // is `eq`'s to tell.
    let col = |(i, j): Col| &insts[i].table.cols[j];
    let mut known: HashSet<Col> = HashSet::new();
    let mut nonnull: HashSet<Col> = usings.iter().flat_map(|(x, y)| [*x, *y]).collect();
    let mut edges: Vec<(Col, Col)> =
        usings.into_iter().filter(|(x, y)| eq.joins(col(*x), col(*y))).collect();
    for c in &conjuncts {
        match strip(c) {
            Expr::BinaryOp {
                left,
                op: BinaryOperator::Eq,
                right,
            } => match (column(left, &insts), column(right, &insts)) {
                (Some(x), Some(y)) => {
                    if eq.joins(col(x), col(y)) {
                        edges.push((x, y));
                    }
                    nonnull.extend([x, y]);
                }
                (Some(x), None) if is_constant(right, &insts) => {
                    if eq.pins(col(x), right) {
                        known.insert(x);
                    }
                    nonnull.insert(x);
                }
                (None, Some(y)) if is_constant(left, &insts) => {
                    if eq.pins(col(y), left) {
                        known.insert(y);
                    }
                    nonnull.insert(y);
                }
                _ => {}
            },
            Expr::IsNotNull(e) => {
                if let Some(x) = column(e, &insts) {
                    nonnull.insert(x);
                }
            }
            _ => {}
        }
    }
    known.extend(seeds(&insts));

    // The closure. Each pass adds at least one column or stops, so it terminates.
    let mut whole: HashSet<usize> = HashSet::new();
    loop {
        let before = (known.len(), whole.len());
        for (x, y) in &edges {
            if known.contains(x) {
                known.insert(*y);
            }
            if known.contains(y) {
                known.insert(*x);
            }
        }
        for (i, inst) in insts.iter().enumerate() {
            if whole.contains(&i) {
                continue;
            }
            let keyed = inst.table.keys.iter().any(|key| {
                !key.is_empty()
                    && key.iter().all(|name| {
                        inst.table
                            .cols
                            .iter()
                            .position(|c| &c.name == name)
                            .is_some_and(|j| {
                                known.contains(&(i, j))
                                    && (inst.table.cols[j].notnull || nonnull.contains(&(i, j)))
                            })
                    })
            });
            if keyed {
                whole.insert(i);
                known.extend((0..inst.table.cols.len()).map(|j| (i, j)));
            }
        }
        if (known.len(), whole.len()) == before {
            break;
        }
    }
    Some(Closure {
        insts,
        known,
        whole,
    })
}

/// What an arbitrary choice among tied rows leaves determined in a statement's result.
///
/// Two constructs other than a cut keep such a choice: `DISTINCT ON`, which keeps the first row of
/// each key in an `ORDER BY` that may leave several first, and an order-sensitive window function
/// (`row_number`, `lag`, a `ROWS` frame, ...), which numbers or reads tied rows in some order. Postgres
/// makes the choice by physical order, so a pair whose two sides read the rows in different orders
/// -- one through a sorted derived table, say -- makes it differently on the two sides, and DuckDB
/// does too. `docs/SOUNDNESS.md` ("A row slice is taken as deterministic") reads such a choice as the
/// same choice on both sides, so a difference that rests on it is not a counterexample.
///
/// Ordered by how much is left, so the larger of two sides' answers is the pair's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Choice {
    /// No such choice, or every one is determined ([`choices`] says when).
    Determined,
    /// A `DISTINCT ON` at the top level -- the statement's own query, or a branch of a `UNION ALL`
    /// that is -- whose row per key is not determined. Which row is kept is open; how many rows there
    /// are is not, since it is the number of keys.
    Cardinality,
    /// A choice whose effect on the result nothing bounds: a `DISTINCT ON` below the top level, whose
    /// row decides what the levels above it keep, or an order-sensitive window function.
    Unbounded,
}

/// The arbitrary choices among tied rows in `sql`: see [`Choice`].
///
/// A choice is **determined** when the rows it chooses among cannot be told apart in the result.
/// Two rows of a `SELECT` level that agree on the choice's keys -- a `DISTINCT ON`'s key and `ORDER
/// BY` columns, or a window's `PARTITION BY` and `ORDER BY` columns -- agree on every column the
/// [`is_total`] closure reaches from those keys. That settles it when
///
/// * the closure determines a row of every table (or, at a `GROUP BY` level, every grouping
///   column), so no two rows tie at all -- the [`is_total`] test; or
/// * at a level with no `GROUP BY`, `HAVING` or cut of its own, every column the level's select list
///   reads is in the closure (a `*` reads every column of its tables), and so is every column a
///   window function's arguments read: the tied rows then put the same values into the result,
///   whichever comes first. For windows this needs one order-sensitive window specification per
///   level, since two that order ties independently can pair their values up differently, and no
///   window function at all beside a `DISTINCT ON`, whose kept row would then carry one.
///
/// A statement that does not parse is scanned for `DISTINCT ON` and `OVER` instead, and either makes
/// it [`Choice::Unbounded`].
pub fn choices(sql: &str, schema: &Schema) -> Choice {
    let Ok(stmts) = crate::parse::sql(&PostgreSqlDialect {}, sql) else {
        return unparsed_choices(sql);
    };
    choices_parsed(&stmts, schema, Equality::Typed)
}

/// [`choices`] of statements already parsed, by whichever dialect's parser, with what an equality
/// says about its operands on the engine that will run them ([`Equality`]).
pub fn choices_parsed(stmts: &[Statement], schema: &Schema, eq: Equality) -> Choice {
    let mut ctes = CteNames::default();
    let mut top: HashSet<usize> = HashSet::new();
    for st in stmts {
        let _ = Statement::visit(st, &mut ctes);
        if let Statement::Query(q) = st {
            top_selects(&q.body, &mut top);
        }
    }
    let mut finder = Choices {
        schema,
        ctes: ctes.0,
        top,
        levels: HashMap::new(),
        eq,
        out: Choice::Determined,
    };
    for st in stmts {
        let _ = Statement::visit(st, &mut finder);
    }
    finder.out
}

/// [`choices`] for a statement the parser rejected.
fn unparsed_choices(sql: &str) -> Choice {
    let words: Vec<Keyword> = match significant(sql) {
        Some(toks) => toks
            .iter()
            .filter_map(|t| match &t.token {
                Token::Word(w) if w.quote_style.is_none() => Some(w.keyword),
                _ => None,
            })
            .collect(),
        None => {
            let l = sql.to_lowercase();
            return if l.contains("over") || l.contains("distinct") {
                Choice::Unbounded
            } else {
                Choice::Determined
            };
        }
    };
    let distinct_on = words
        .windows(2)
        .any(|w| w[0] == Keyword::DISTINCT && w[1] == Keyword::ON);
    if distinct_on || words.contains(&Keyword::OVER) {
        Choice::Unbounded
    } else {
        Choice::Determined
    }
}

/// The `SELECT`s whose row count is the statement's, or adds up to it: the query's own body, through
/// parentheses and the branches of a `UNION ALL`. Keyed by address, which is what the visitor sees.
fn top_selects(body: &SetExpr, out: &mut HashSet<usize>) {
    match body {
        SetExpr::Select(sel) => {
            out.insert(&**sel as *const Select as usize);
        }
        SetExpr::Query(q) => top_selects(&q.body, out),
        SetExpr::SetOperation {
            op: SetOperator::Union,
            set_quantifier: SetQuantifier::All,
            left,
            right,
        } => {
            top_selects(left, out);
            top_selects(right, out);
        }
        _ => {}
    }
}

/// What a `SELECT` level's own query adds to it: its `ORDER BY`, and whether it cuts rows.
struct Level {
    order_by: Vec<Expr>,
    cut: bool,
}

struct Choices<'a> {
    schema: &'a Schema,
    ctes: HashSet<String>,
    top: HashSet<usize>,
    /// The level of each `SELECT` that is a query's body, by the `SELECT`'s address.
    levels: HashMap<usize, Level>,
    eq: Equality,
    out: Choice,
}

impl Visitor for Choices<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        if let SetExpr::Select(sel) = &*q.body {
            let order_by = match q.order_by.as_ref().map(|o| &o.kind) {
                Some(OrderByKind::Expressions(items)) => {
                    items.iter().map(|i| i.expr.clone()).collect()
                }
                _ => Vec::new(),
            };
            let cut = q.limit_clause.is_some() || q.fetch.is_some();
            self.levels
                .insert(&**sel as *const Select as usize, Level { order_by, cut });
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, sel: &Select) -> ControlFlow<()> {
        let at = sel as *const Select as usize;
        let level = self.levels.get(&at);
        let order_by: &[Expr] = level.map(|l| l.order_by.as_slice()).unwrap_or(&[]);
        let cut = level.is_some_and(|l| l.cut);
        let windows = level_windows(sel, order_by);

        // Order-sensitive window functions, by the specification they order ties under.
        let mut specs: Vec<Option<WindowSpec>> = Vec::new();
        for f in &windows {
            if order_sensitive(f) {
                let spec = window_spec(f, sel);
                if !specs.contains(&spec) {
                    specs.push(spec);
                }
            }
        }
        for spec in &specs {
            let determined = spec.as_ref().is_some_and(|spec| {
                let seeds = |insts: &[Inst]| -> Vec<Col> {
                    spec.partition_by
                        .iter()
                        .chain(spec.order_by.iter().map(|o| &o.expr))
                        .filter_map(|e| column(e, insts))
                        .collect()
                };
                closure(sel, self.schema, &self.ctes, self.eq, seeds).is_some_and(|c| {
                    c.total(sel) || (specs.len() == 1 && !cut && indistinct(sel, &c))
                })
            });
            if !determined {
                self.out = Choice::Unbounded;
            }
        }

        if let Some(Distinct::On(keys)) = &sel.distinct {
            let seeds = |insts: &[Inst]| -> Vec<Col> {
                keys.iter()
                    .chain(order_by)
                    .filter_map(|e| order_column(e, sel, insts, self.eq))
                    .collect()
            };
            let determined = closure(sel, self.schema, &self.ctes, self.eq, seeds).is_some_and(|c| {
                c.total(sel) || (windows.is_empty() && !cut && indistinct(sel, &c))
            });
            if !determined {
                let choice = if self.top.contains(&at) {
                    Choice::Cardinality
                } else {
                    Choice::Unbounded
                };
                self.out = self.out.max(choice);
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether, at a level with no `GROUP BY` or `HAVING`, every column its select list reads -- window
/// arguments and specifications included -- is one the closure says the tied rows agree on. A name
/// the level's tables do not settle, or a subquery, answers `false`.
fn indistinct(sel: &Select, c: &Closure) -> bool {
    let grouped = !matches!(&sel.group_by, GroupByExpr::Expressions(e, m) if e.is_empty() && m.is_empty());
    if grouped || sel.having.is_some() {
        return false;
    }
    let all_of = |i: usize| (0..c.insts[i].table.cols.len()).all(|j| c.known.contains(&(i, j)));
    for item in &sel.projection {
        let ok = match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => {
                let mut reads = Reads {
                    insts: &c.insts,
                    cols: Vec::new(),
                    unsettled: false,
                };
                let _ = e.visit(&mut reads);
                !reads.unsettled && reads.cols.iter().all(|col| c.known.contains(col))
            }
            SelectItem::Wildcard(_) => (0..c.insts.len()).all(all_of),
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), _) => {
                let qual = parts_of(n);
                match c
                    .insts
                    .iter()
                    .position(|i| qual.last() == Some(&i.name))
                {
                    Some(i) => all_of(i),
                    None => false,
                }
            }
            SelectItem::QualifiedWildcard(..) | SelectItem::ExprWithAliases { .. } => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

/// The columns an expression reads, and whether it reads anything else: a name the tables do not
/// settle, or a subquery.
struct Reads<'a, 'b> {
    insts: &'b [Inst<'a>],
    cols: Vec<Col>,
    unsettled: bool,
}

impl Visitor for Reads<'_, '_> {
    type Break = ();

    fn pre_visit_query(&mut self, _q: &Query) -> ControlFlow<()> {
        self.unsettled = true;
        ControlFlow::Break(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if let Expr::Identifier(_) | Expr::CompoundIdentifier(_) = e {
            match column(e, self.insts) {
                Some(col) => self.cols.push(col),
                None => {
                    self.unsettled = true;
                    return ControlFlow::Break(());
                }
            }
        }
        ControlFlow::Continue(())
    }
}

/// The window function calls a level makes itself, in its select list and its `ORDER BY`, and not
/// in a subquery.
fn level_windows(sel: &Select, order_by: &[Expr]) -> Vec<Function> {
    let mut found = LevelWindows {
        depth: 0,
        found: Vec::new(),
    };
    for item in &sel.projection {
        let _ = item.visit(&mut found);
    }
    for e in order_by {
        let _ = e.visit(&mut found);
    }
    found.found
}

struct LevelWindows {
    depth: usize,
    found: Vec<Function>,
}

impl Visitor for LevelWindows {
    type Break = ();

    fn pre_visit_query(&mut self, _q: &Query) -> ControlFlow<()> {
        self.depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _q: &Query) -> ControlFlow<()> {
        self.depth -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if let Expr::Function(f) = e {
            if self.depth == 0 && f.over.is_some() {
                self.found.push(f.clone());
            }
        }
        ControlFlow::Continue(())
    }
}

/// The specification a window call orders its rows by, a named window looked up in the level's
/// `WINDOW` clause; `None` where it cannot be read (a window defined in terms of another).
fn window_spec(f: &Function, sel: &Select) -> Option<WindowSpec> {
    match f.over.as_ref()? {
        WindowType::WindowSpec(spec) if spec.window_name.is_none() => Some(spec.clone()),
        WindowType::WindowSpec(_) => None,
        WindowType::NamedWindow(name) => sel.named_window.iter().find_map(|d| match &d.1 {
            NamedWindowExpr::WindowSpec(spec)
                if d.0.value.to_lowercase() == name.value.to_lowercase()
                    && spec.window_name.is_none() =>
            {
                Some(spec.clone())
            }
            _ => None,
        }),
    }
}

/// Aggregates whose value over a window frame depends only on which rows the frame holds, so ties
/// matter to them only when the frame is counted in rows. (`array_agg`'s element order does not
/// matter either, since lists are compared sorted.)
const FRAME_AGGREGATES: &[&str] = &[
    "count", "sum", "avg", "min", "max", "bool_and", "bool_or", "every", "bit_and", "bit_or",
    "stddev", "stddev_pop", "stddev_samp", "variance", "var_pop", "var_samp", "array_agg",
];

/// Whether a window call's value on a row can depend on the order among rows its window ties:
/// `row_number`, `ntile`, `lag`, `lead`, `first_value`, `last_value`, `nth_value`, an aggregate over
/// a `ROWS` frame, and any function not known to be otherwise. `rank`, `dense_rank`, `percent_rank`
/// and `cume_dist` give tied rows one value, and an aggregate over a `RANGE` or `GROUPS` frame (the
/// default is `RANGE`) takes in tied rows together.
fn order_sensitive(f: &Function) -> bool {
    let name = f
        .name
        .0
        .last()
        .and_then(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
            _ => None,
        })
        .unwrap_or_default();
    match name.as_str() {
        "rank" | "dense_rank" | "percent_rank" | "cume_dist" => false,
        n if FRAME_AGGREGATES.contains(&n) => {
            let frame = match &f.over {
                Some(WindowType::WindowSpec(spec)) => spec.window_frame.as_ref(),
                // A named window's frame is not read here: assume the worst.
                _ => return true,
            };
            frame.is_some_and(|fr| fr.units == WindowFrameUnits::Rows)
        }
        _ => true,
    }
}

/// The tables of a `FROM` clause, the conjuncts its inner joins' `ON` clauses state, and the column
/// equalities their `USING` lists state; `None` if it holds anything but base tables under inner or
/// cross joins.
#[allow(clippy::type_complexity)]
fn from_clause<'a>(
    sel: &'a Select,
    schema: &'a Schema,
    ctes: &HashSet<String>,
) -> Option<(Vec<Inst<'a>>, Vec<&'a Expr>, Vec<(Col, Col)>)> {
    let mut insts: Vec<Inst> = Vec::new();
    let mut conjuncts: Vec<&Expr> = Vec::new();
    let mut usings: Vec<(usize, String)> = Vec::new();
    for twj in &sel.from {
        insts.push(instance(&twj.relation, schema, ctes)?);
        for j in &twj.joins {
            let constraint = match &j.join_operator {
                JoinOperator::Join(c) | JoinOperator::Inner(c) | JoinOperator::CrossJoin(c) => c,
                _ => return None,
            };
            insts.push(instance(&j.relation, schema, ctes)?);
            match constraint {
                JoinConstraint::On(e) => split_and(e, &mut conjuncts),
                JoinConstraint::Using(cols) => {
                    for c in cols {
                        let name = c.0.last().and_then(|p| match p {
                            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
                            _ => None,
                        })?;
                        usings.push((insts.len() - 1, name));
                    }
                }
                JoinConstraint::None => {}
                JoinConstraint::Natural | JoinConstraint::UsingAlias(..) => return None,
            }
        }
    }
    let mut names: HashSet<&str> = HashSet::new();
    if !insts.iter().all(|i| names.insert(i.name.as_str())) {
        return None; // the same name twice is a query Postgres rejects; do not reason about it
    }
    // `USING (c)` is `left.c = right.c`, for the one earlier table that has `c`; where none or
    // several do, the equality is not used, which only leaves the closure smaller.
    let col_of = |i: usize, name: &str| insts[i].table.cols.iter().position(|c| c.name == name);
    let mut eqs: Vec<(Col, Col)> = Vec::new();
    for (right, name) in usings {
        let lefts: Vec<Col> = (0..right)
            .filter_map(|i| col_of(i, &name).map(|j| (i, j)))
            .collect();
        if let ([left], Some(j)) = (lefts.as_slice(), col_of(right, &name)) {
            eqs.push((*left, (right, j)));
        }
    }
    Some((insts, conjuncts, eqs))
}

/// A `FROM` entry, if it is a table the DDL declares and not a CTE, a function or a subquery.
fn instance<'a>(f: &TableFactor, schema: &'a Schema, ctes: &HashSet<String>) -> Option<Inst<'a>> {
    let TableFactor::Table {
        name,
        alias,
        args: None,
        sample: None,
        ..
    } = f
    else {
        return None;
    };
    let parts = parts_of(name);
    if parts.len() == 1 && ctes.contains(&parts[0]) {
        return None;
    }
    let key = resolve(schema, &parts)?;
    let table = &schema[key];
    if alias.as_ref().is_some_and(|a| !a.columns.is_empty()) {
        return None; // renamed columns: the names below would not be the table's
    }
    let name = match alias {
        Some(a) => a.name.value.to_lowercase(),
        None => parts.last()?.clone(),
    };
    Some(Inst { name, table })
}

fn parts_of(n: &ObjectName) -> Vec<String> {
    n.0.iter()
        .filter_map(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
            _ => None,
        })
        .collect()
}

fn strip(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(inner) => strip(inner),
        e => e,
    }
}

fn split_and<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match strip(e) {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            split_and(left, out);
            split_and(right, out);
        }
        e => out.push(e),
    }
}

/// The column `e` names among `insts`: a qualified name through its qualifier, an unqualified one
/// only if exactly one table has it.
fn column(e: &Expr, insts: &[Inst]) -> Option<Col> {
    let find = |i: usize, name: &str| {
        insts[i]
            .table
            .cols
            .iter()
            .position(|c| c.name == name)
            .map(|j| (i, j))
    };
    match strip(e) {
        Expr::Identifier(id) => {
            let name = id.value.to_lowercase();
            let hits: Vec<Col> = (0..insts.len()).filter_map(|i| find(i, &name)).collect();
            (hits.len() == 1).then(|| hits[0])
        }
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            let name = parts[parts.len() - 1].value.to_lowercase();
            let qual = parts[parts.len() - 2].value.to_lowercase();
            let i = insts.iter().position(|inst| inst.name == qual)?;
            find(i, &name)
        }
        _ => None,
    }
}

/// Whether `e` is the same value on every row of this level: a non-NULL literal, a placeholder, or
/// a column qualified by a name that is not a table here (an outer reference, fixed for each
/// evaluation of a correlated subquery).
fn is_constant(e: &Expr, insts: &[Inst]) -> bool {
    match strip(e) {
        Expr::Value(v) => !matches!(v.value, Value::Null),
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            let qual = parts[parts.len() - 2].value.to_lowercase();
            !insts.iter().any(|i| i.name == qual)
        }
        _ => false,
    }
}

/// The column an `ORDER BY` item sorts by, or `None` where it is not one column of the `FROM`
/// tables. A bare name is an output column before it is an input one ([`named`]), and a number
/// is a position in the select list ([`positioned`]); anything else is read against the tables.
fn order_column(e: &Expr, sel: &Select, insts: &[Inst], eq: Equality) -> Option<Col> {
    match strip(e) {
        Expr::Identifier(id) => match named(id, sel, eq) {
            Named::Input => column(e, insts),
            Named::Item(item) => column(item, insts),
            Named::Unsettled => None,
        },
        Expr::Value(_) => column(positioned(e, sel)?, insts),
        _ => column(e, insts),
    }
}

/// The select item at the position an `ORDER BY` number gives. A `*` stands for as many output
/// columns as its tables have, so a position at or after one is not read.
fn positioned<'a>(e: &Expr, sel: &'a Select) -> Option<&'a Expr> {
    let Expr::Value(v) = strip(e) else {
        return None;
    };
    let Value::Number(n, _) = &v.value else {
        return None;
    };
    let at = n.parse::<usize>().ok()?.checked_sub(1)?;
    let mut found = None;
    for (i, item) in sel.projection.iter().enumerate().take(at + 1) {
        match item {
            SelectItem::UnnamedExpr(x) | SelectItem::ExprWithAlias { expr: x, .. } => found = Some((i, x)),
            _ => return None,
        }
    }
    found.filter(|(i, _)| *i == at).map(|(_, x)| x)
}

/// What a bare name in an `ORDER BY` is, among the select items.
enum Named<'a> {
    /// No output column has the name: it is an input column's, if it is anything.
    Input,
    /// This one item.
    Item(&'a Expr),
    /// Two items have the name, or one may have it: its name is not read here, or is the name but
    /// for its case.
    Unsettled,
}

/// The output column a bare `ORDER BY` name is, by the engine's rule for output names.
///
/// * Postgres ([`Equality::Typed`]): an alias, compared as Postgres compares names, an unquoted
///   one folded to lower case and a quoted one as written, so `ORDER BY A` is not the alias
///   `"A"`. An item with no alias has the name Postgres derives for it ([`output_name`]): `SELECT
///   x::text FROM t ORDER BY x` sorts by the text, not by the column.
/// * MySQL ([`Equality::Coercing`]) and SQLite ([`Equality::Affinity`]): an alias, compared
///   without case. An item with no alias is named by its text there, which is no bare name.
///
/// A name that differs from an output name only by case is settled by neither rule for every
/// engine this runs under (DuckDB compares names without case), and is left unsettled.
fn named<'a>(id: &Ident, sel: &'a Select, eq: Equality) -> Named<'a> {
    let folded = |id: &Ident| match id.quote_style {
        Some(_) => id.value.clone(),
        None => id.value.to_lowercase(),
    };
    let mut hit = None;
    for item in &sel.projection {
        let (expr, name) = match item {
            SelectItem::ExprWithAlias { expr, alias } => (expr, OutputName::Is(alias.clone())),
            SelectItem::UnnamedExpr(expr) if eq.names_items() => (expr, output_name(expr)),
            // A `*` returns input columns under their own names.
            _ => continue,
        };
        let name = match name {
            OutputName::Is(name) => name,
            OutputName::Nameless => continue,
            OutputName::Unread => return Named::Unsettled,
        };
        let loosely = name.value.to_lowercase() == id.value.to_lowercase();
        if folded(&name) == folded(id) || (loosely && eq.aliases_without_case()) {
            if hit.is_some() {
                return Named::Unsettled;
            }
            hit = Some(expr);
        } else if loosely {
            return Named::Unsettled;
        }
    }
    hit.map_or(Named::Input, Named::Item)
}

/// The name of a select item that has no alias.
enum OutputName {
    Is(Ident),
    /// Postgres's `?column?`, which no bare name is.
    Nameless,
    /// One this module does not derive.
    Unread,
}

/// The name Postgres gives a select item with no alias (`FigureColname`), for the items whose
/// name could be a column's: a column's own name, through parentheses, a cast or a `COLLATE`; a
/// function's name; `case`, or the name of its `ELSE`; and no name for the result of an operator,
/// a test or a literal. Everything else is unread.
fn output_name(e: &Expr) -> OutputName {
    let word = |w: &str| OutputName::Is(Ident::new(w));
    match e {
        Expr::Identifier(id) => OutputName::Is(id.clone()),
        Expr::CompoundIdentifier(parts) => parts.last().map_or(OutputName::Unread, |id| OutputName::Is(id.clone())),
        Expr::Nested(inner) => output_name(inner),
        // A cast of something with no name of its own is named after the type.
        Expr::Cast { expr, .. } | Expr::Collate { expr, .. } => match output_name(expr) {
            OutputName::Is(name) => OutputName::Is(name),
            _ => OutputName::Unread,
        },
        Expr::Function(f) => match f.name.0.last() {
            Some(ObjectNamePart::Identifier(id)) => OutputName::Is(id.clone()),
            _ => OutputName::Unread,
        },
        Expr::Case { else_result, .. } => match else_result.as_deref().map(output_name) {
            Some(OutputName::Is(name)) => OutputName::Is(name),
            Some(OutputName::Unread) => OutputName::Unread,
            Some(OutputName::Nameless) | None => word("case"),
        },
        Expr::Exists { .. } => word("exists"),
        Expr::Value(_)
        | Expr::BinaryOp { .. }
        | Expr::UnaryOp { .. }
        | Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::IsTrue(_)
        | Expr::IsNotTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsNotFalse(_)
        | Expr::IsDistinctFrom(..)
        | Expr::IsNotDistinctFrom(..)
        | Expr::In { .. }
        | Expr::Between { .. }
        | Expr::Like { .. }
        | Expr::ILike { .. } => OutputName::Nameless,
        _ => OutputName::Unread,
    }
}

/// Whether `sql` has a query level that PostgreSQL 16 and 17 compute wrongly (issue #433), so that
/// what the server returns there is no evidence about the statement.
///
/// Those versions take a grouping column that the level's conditions hold to one value (`WHERE a
/// = 7`, a join's `ON t.a = 7`, `a IN (7)`, `a = $1`) for that value in every row the level
/// returns. Under `CUBE`, `ROLLUP` or `GROUPING SETS` it is NULL in the rows of the sets that
/// leave it out, and whatever reads those rows by value at the same level is planned as though
/// the column were constant: `DISTINCT` and `DISTINCT ON` drop the NULL row or keep the wrong
/// one, an `ORDER BY` loses the key, so a count under it keeps other rows, and a window function
/// partitions and orders without it. PostgreSQL 18 marks the column as nulled by the grouping
/// and returns the rows the standard says.
///
/// Which condition pins a column is the planner's to find (an equality with a constant, with a
/// parameter, through another equality, inside a subquery or a view it pulls up), so no attempt
/// is made to repeat it. A level is taken for misread when all three hold:
///
/// 1. its `GROUP BY` has a `CUBE`, a `ROLLUP` or a `GROUPING SETS`;
/// 2. something at that level reads the grouped rows by value: `DISTINCT` or `DISTINCT ON`, a
///    window function, or an `ORDER BY` beside a `LIMIT`, an `OFFSET` or a `FETCH` (an `ORDER BY`
///    alone changes no set of rows, which is all the comparison reads);
/// 3. something there can hold a column to one value: a `WHERE`, a join with a condition, or a
///    `FROM` entry that is not a table the DDL declares, since a filter inside a subquery, a CTE
///    or a view is pulled up to the level that reads it.
///
/// Each of the shapes replayed on 16.15, 17.11 and 18.7 that came out differently meets all
/// three. The ones that came out alike and still meet them are the margin: a `WHERE` that pins
/// nothing or another column, a range, a join on two grouped columns. Without the third, a
/// `DISTINCT` over grouping sets with nothing filtered is compared as before; a `HAVING` pins
/// nothing, because those versions keep it above the grouping when there are grouping sets; and
/// a reader one level up, over a derived table that groups, sees plain columns.
///
/// A statement the parser does not read is taken for misread as soon as it spells one of the
/// three words.
pub fn grouping_sets_misread(sql: &str, schema: &Schema) -> bool {
    grouping_sets_read(sql, schema, false)
}

/// Whether `sql` has a query level whose rows PostgreSQL 16 and 17 return in an order that is not
/// the statement's, for the reason of [`grouping_sets_misread`]: a level with grouping sets,
/// something that can hold a column to one value, and an `ORDER BY`, with or without a count
/// beside it. Those versions drop the pinned column from the sort, so `ORDER BY a NULLS FIRST, b`
/// over `WHERE a = 7 GROUP BY CUBE (a, b)` comes back sorted by `b` alone, the NULLs of `a` among
/// the rest. The rows are the statement's, and are compared; their order is not read.
///
/// Every level [`grouping_sets_misread`] names is one of these.
pub fn grouping_sets_missorted(sql: &str, schema: &Schema) -> bool {
    grouping_sets_read(sql, schema, true)
}

/// [`grouping_sets_misread`], and with `sorted` [`grouping_sets_missorted`]: an `ORDER BY` alone
/// then reads the grouped rows by value too.
fn grouping_sets_read(sql: &str, schema: &Schema, sorted: bool) -> bool {
    let Ok(stmts) = crate::parse::sql(&PostgreSqlDialect {}, sql) else {
        return significant(sql).map_or_else(
            || {
                let l = sql.to_lowercase();
                l.contains("cube") || l.contains("rollup") || l.contains("grouping")
            },
            |toks| {
                toks.iter().any(|t| {
                    matches!(&t.token, Token::Word(w)
                        if w.quote_style.is_none()
                            && matches!(w.keyword, Keyword::CUBE | Keyword::ROLLUP | Keyword::GROUPING))
                })
            },
        );
    };
    let mut ctes = CteNames::default();
    for st in &stmts {
        let _ = Statement::visit(st, &mut ctes);
    }
    let mut finder = Misread {
        schema,
        ctes: ctes.0,
        sorted,
    };
    stmts.iter().any(|st| Statement::visit(st, &mut finder).is_break())
}

struct Misread<'a> {
    schema: &'a Schema,
    ctes: HashSet<String>,
    /// Whether an `ORDER BY` with no count beside it is a reader too: where the order of the
    /// rows is what is read ([`grouping_sets_missorted`]).
    sorted: bool,
}

impl Misread<'_> {
    /// Whether a condition of this level, or of something its `FROM` reads that is not a declared
    /// table, can hold a column to one value.
    fn can_pin(&self, sel: &Select) -> bool {
        let unconditional = |op: &JoinOperator| {
            matches!(
                op,
                JoinOperator::CrossJoin(JoinConstraint::None)
                    | JoinOperator::Join(JoinConstraint::None)
                    | JoinOperator::Inner(JoinConstraint::None)
            )
        };
        sel.selection.is_some()
            || sel.from.iter().any(|twj| {
                instance(&twj.relation, self.schema, &self.ctes).is_none()
                    || twj.joins.iter().any(|j| {
                        !unconditional(&j.join_operator) || instance(&j.relation, self.schema, &self.ctes).is_none()
                    })
            })
    }
}

/// Whether the level's `GROUP BY` has grouping sets: a `CUBE`, a `ROLLUP` or a `GROUPING SETS`
/// among its items, however the parser hands them over.
fn has_grouping_sets(sel: &Select) -> bool {
    let (GroupByExpr::Expressions(_, mods) | GroupByExpr::All(mods)) = &sel.group_by;
    if !mods.is_empty() {
        return true;
    }
    let GroupByExpr::Expressions(items, _) = &sel.group_by else {
        return false;
    };
    items.iter().any(|e| match strip(e) {
        Expr::Cube(_) | Expr::Rollup(_) | Expr::GroupingSets(_) => true,
        Expr::Function(f) => f.name.0.last().is_some_and(|p| {
            matches!(p, ObjectNamePart::Identifier(id)
                if id.quote_style.is_none() && matches!(id.value.to_lowercase().as_str(), "cube" | "rollup"))
        }),
        _ => false,
    })
}

impl Visitor for Misread<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        // Parentheses make no level: Postgres hands the `ORDER BY` and the count written after
        // `(SELECT …)` to the `SELECT` inside.
        let (mut keys, mut ordered, mut cut) = (Vec::new(), false, false);
        let mut level = q;
        let sel = loop {
            if let Some(order) = &level.order_by {
                ordered = true;
                if let OrderByKind::Expressions(items) = &order.kind {
                    keys.extend(items.iter().map(|i| i.expr.clone()));
                }
            }
            cut |= level.limit_clause.is_some() || level.fetch.is_some();
            match &*level.body {
                SetExpr::Select(sel) => break sel,
                SetExpr::Query(inner) => level = inner,
                _ => return ControlFlow::Continue(()),
            }
        };
        let read_by_value = sel.distinct.as_ref().is_some_and(|d| !matches!(d, Distinct::All))
            || (ordered && (cut || self.sorted))
            || !level_windows(sel, &keys).is_empty();
        if has_grouping_sets(sel) && read_by_value && self.can_pin(sel) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::schema::parse_schema;

    fn total(sql: &str, ddl: &str) -> Vec<bool> {
        cuts(sql, &parse_schema(ddl)).iter().map(|c| c.total).collect()
    }

    const TU: &str = "create table t (id int primary key, x int not null unique, n int, \
                      w int unique); create table u (id int primary key, y int not null unique)";

    /// Issue #433: each shape here was replayed on PostgreSQL 16.15, 17.11 and 18.7.
    #[test]
    fn a_level_postgres_17_misreads_is_one_with_grouping_sets_a_reader_and_a_pin() {
        let schema = parse_schema("create table t (a int, b int); create table w (a int);");
        let misread = |sql: &str| grouping_sets_misread(sql, &schema);
        // 17 returns other rows than 18.
        for sql in [
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY CUBE (a) ORDER BY 1",
            "SELECT DISTINCT a, count(*) FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY ROLLUP (a)",
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY GROUPING SETS ((a), ())",
            "SELECT DISTINCT b FROM t WHERE b = 1 GROUP BY CUBE (a, b)",
            "SELECT DISTINCT b FROM t WHERE b = 1 GROUP BY a, ROLLUP (b)",
            "SELECT DISTINCT t.a FROM t JOIN w ON t.a = 7 GROUP BY CUBE (t.a)",
            "SELECT DISTINCT a FROM t WHERE a IN (7) GROUP BY CUBE (a)",
            "SELECT DISTINCT a FROM t WHERE a = $1 GROUP BY CUBE (a)",
            "SELECT DISTINCT ON (a) a, b FROM t WHERE a = 7 GROUP BY CUBE (a, b) ORDER BY a NULLS FIRST, b NULLS FIRST",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) ORDER BY a NULLS FIRST LIMIT 1",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) ORDER BY a OFFSET 1",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) ORDER BY a FETCH FIRST 1 ROW ONLY",
            "(SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) ORDER BY a LIMIT 1",
            "SELECT a, row_number() OVER (ORDER BY a NULLS FIRST) FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a, count(*) OVER (PARTITION BY a) FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a, count(*) OVER win FROM t WHERE a = 7 GROUP BY CUBE (a) WINDOW win AS (PARTITION BY a)",
            // In a subquery, a CTE and a data-changing statement's source.
            "SELECT 1 FROM w WHERE EXISTS (SELECT DISTINCT a FROM t WHERE a = w.a GROUP BY CUBE (a))",
            "WITH c AS (SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY CUBE (a)) SELECT a FROM c",
            "INSERT INTO w SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
        ] {
            assert!(misread(sql), "{sql}");
        }
        // 17 returns 18's rows, and the level is within the margin all the same: a filter that
        // pins nothing or a column of no grouping set, a join on two grouped columns, a `FROM`
        // entry that is not a declared table.
        for sql in [
            "SELECT DISTINCT a FROM t WHERE a IS NOT NULL GROUP BY CUBE (a)",
            "SELECT DISTINCT a FROM t WHERE a > 6 AND a < 8 GROUP BY CUBE (a)",
            "SELECT DISTINCT a FROM t WHERE b = 1 GROUP BY CUBE (a)",
            "SELECT DISTINCT t.a, w.a FROM t JOIN w ON t.a = w.a GROUP BY GROUPING SETS ((t.a), (w.a))",
            "SELECT DISTINCT a FROM (SELECT 7 AS a FROM t) s GROUP BY CUBE (a)",
            "WITH c AS (SELECT a FROM t WHERE a = 7) SELECT DISTINCT a FROM c GROUP BY CUBE (a)",
        ] {
            assert!(misread(sql), "{sql}");
        }
        // 17 returns 18's rows, or the same rows in another order, and the level is compared.
        for sql in [
            // Nothing can pin a column.
            "SELECT DISTINCT a FROM t GROUP BY CUBE (a)",
            "SELECT DISTINCT a, b FROM t GROUP BY ROLLUP (a, b) ORDER BY 1, 2",
            "SELECT DISTINCT t.a FROM t CROSS JOIN w GROUP BY CUBE (t.a)",
            "SELECT DISTINCT t.a FROM t, w GROUP BY CUBE (t.a)",
            "SELECT a FROM t GROUP BY CUBE (a) HAVING a = 7 OR a IS NULL ORDER BY a NULLS FIRST LIMIT 1",
            // Nothing reads the grouped rows by value at their level.
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a, b, count(*) FROM t WHERE a = 7 GROUP BY CUBE (a, b) ORDER BY a NULLS FIRST, b NULLS FIRST",
            "SELECT a, count(DISTINCT b) FROM t WHERE a = 7 GROUP BY ROLLUP (a) ORDER BY 1 NULLS FIRST",
            "SELECT a, count(*) FROM t WHERE a = 7 GROUP BY CUBE (a) HAVING a IS NULL",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) LIMIT 5",
            // The reader is a level up, or a set operation.
            "SELECT DISTINCT a FROM (SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) s",
            "SELECT a FROM (SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) s GROUP BY a",
            "SELECT a FROM (SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) s ORDER BY a NULLS FIRST LIMIT 1",
            "SELECT count(DISTINCT a), count(*) FROM (SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) s",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) UNION SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) UNION SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) \
             ORDER BY 1 LIMIT 1",
            // No grouping sets.
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY a",
            "SELECT DISTINCT a FROM t WHERE a = 7",
            "SELECT a, row_number() OVER (ORDER BY a) FROM t WHERE a = 7 GROUP BY a, b ORDER BY a LIMIT 1",
        ] {
            assert!(!misread(sql), "{sql}");
        }
        // What the parser does not read is not compared once it spells grouping sets.
        assert!(misread("SELECT DISTINCT a FROM t GROUP BY CUBE (a) ???"));
        assert!(!misread("SELECT DISTINCT a FROM t GROUP BY a ???"));
        assert!(!misread(r#"SELECT DISTINCT "cube" FROM t ???"#));
    }

    /// The same defect, where all it changes is the order the rows come in: an `ORDER BY` with no
    /// count beside it. Replayed on PostgreSQL 17.11.
    #[test]
    fn a_level_postgres_17_sorts_wrongly_is_one_with_grouping_sets_an_order_by_and_a_pin() {
        let schema = parse_schema("create table t (a int, b int); create table w (a int);");
        let missorted = |sql: &str| grouping_sets_missorted(sql, &schema);
        let misread = |sql: &str| grouping_sets_misread(sql, &schema);
        for sql in [
            "SELECT a, b, count(*) FROM t WHERE a = 7 GROUP BY CUBE (a, b) ORDER BY a NULLS FIRST, b NULLS FIRST",
            "SELECT a, count(DISTINCT b) FROM t WHERE a = 7 GROUP BY ROLLUP (a) ORDER BY 1 NULLS FIRST",
            "(SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) ORDER BY a",
        ] {
            assert!(missorted(sql), "{sql}");
            assert!(!misread(sql), "{sql}");
        }
        // Whatever returns other rows returns them in no order to read.
        for sql in [
            "SELECT DISTINCT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a) ORDER BY a NULLS FIRST LIMIT 1",
        ] {
            assert!(missorted(sql) && misread(sql), "{sql}");
        }
        // Nothing pins a column, nothing sorts the level, or it has no grouping sets.
        for sql in [
            "SELECT a, b FROM t GROUP BY ROLLUP (a, b) ORDER BY 1, 2",
            "SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)",
            "SELECT a FROM (SELECT a FROM t WHERE a = 7 GROUP BY CUBE (a)) s ORDER BY a",
            "SELECT a, count(*) FROM t WHERE a = 7 GROUP BY a ORDER BY a",
        ] {
            assert!(!missorted(sql), "{sql}");
        }
    }

    #[test]
    fn every_spelling_of_a_cut_is_found() {
        let s = parse_schema(TU);
        for sql in [
            "SELECT id FROM t ORDER BY n LIMIT 1",
            "SELECT id FROM t ORDER BY n LIMIT (1)",
            "SELECT id FROM t ORDER BY n FETCH FIRST ROW ONLY",
            "SELECT id FROM t ORDER BY n FETCH NEXT 2 ROWS ONLY",
            "SELECT id FROM t ORDER BY n OFFSET 1",
            "SELECT id FROM t ORDER BY n LIMIT $1 + 1",
        ] {
            let c = cuts(sql, &s);
            assert_eq!(c.len(), 1, "{sql}");
            assert!(c[0].fixed && c[0].params.is_empty(), "{sql}: {c:?}");
        }
        for (sql, want) in [
            ("SELECT id FROM t LIMIT $1", vec![(1, Count::Limit)]),
            ("SELECT id FROM t LIMIT ($1)", vec![(1, Count::Limit)]),
            ("SELECT id FROM t OFFSET $2", vec![(2, Count::Offset)]),
            (
                "SELECT id FROM t LIMIT $1 OFFSET $2",
                vec![(1, Count::Limit), (2, Count::Offset)],
            ),
            ("SELECT id FROM t FETCH FIRST $3 ROWS ONLY", vec![(3, Count::Limit)]),
        ] {
            let c = cuts(sql, &s);
            assert_eq!(c.len(), 1, "{sql}");
            assert!(!c[0].fixed, "{sql}");
            assert_eq!(c[0].params, want, "{sql}");
        }
        // Clauses that cut nothing.
        for sql in [
            "SELECT id FROM t OFFSET 0",
            "SELECT id FROM t LIMIT ALL",
            "SELECT id FROM t LIMIT NULL",
            "SELECT id FROM t",
        ] {
            assert!(cuts(sql, &s).is_empty(), "{sql}: {:?}", cuts(sql, &s));
        }
        // Subqueries each carry their own.
        assert_eq!(
            cuts(
                "SELECT id FROM t WHERE id IN (SELECT id FROM u ORDER BY id LIMIT 1) LIMIT 2",
                &s
            )
            .len(),
            2
        );
    }

    #[test]
    fn a_key_in_the_order_by_is_total() {
        assert_eq!(total("SELECT n FROM t ORDER BY id LIMIT 1", TU), [true]);
        assert_eq!(total("SELECT n FROM t ORDER BY n, x LIMIT 1", TU), [true]);
        assert_eq!(total("SELECT id AS k FROM t ORDER BY k LIMIT 1", TU), [true]);
        assert_eq!(total("SELECT n, id FROM t ORDER BY 2 LIMIT 1", TU), [true]);
        assert_eq!(total("SELECT n FROM t AS a ORDER BY a.id LIMIT 1", TU), [true]);
        // The join from the issue: x and y are unique and NOT NULL, so t.id determines the u row.
        assert_eq!(
            total(
                "SELECT t.id, u.id FROM t JOIN u ON t.x = u.y ORDER BY t.id LIMIT 1",
                TU
            ),
            [true]
        );
        // A nullable unique key held by an equality: no NULL satisfies it.
        assert_eq!(
            total("SELECT n FROM t WHERE w = $1 ORDER BY n LIMIT 1", TU),
            [true]
        );
        assert_eq!(
            total("SELECT n FROM t WHERE w IS NOT NULL ORDER BY w LIMIT 1", TU),
            [true]
        );
    }

    /// A bare name in an ORDER BY is an output column before it is an input one, by Postgres's
    /// rule for which, and a number is a position among the columns returned.
    #[test]
    fn an_order_by_name_is_the_output_column_postgres_reads() {
        // `id` is the key, `n` is not: the cut is determined when the key is what is sorted by.
        for (sql, determined) in [
            ("SELECT w, id AS k FROM t ORDER BY k LIMIT 1", true),
            // An unquoted name is folded, a quoted one is not: `K` is not the alias "K", and
            // Postgres then looks for an input column `k`. Which a name that differs by case
            // alone means is another engine's to say otherwise, so it is no key here.
            ("SELECT w, id AS \"K\" FROM t ORDER BY K LIMIT 1", false),
            ("SELECT w, id AS \"K\" FROM t ORDER BY \"K\" LIMIT 1", true),
            ("SELECT w, n AS id FROM t ORDER BY id LIMIT 1", false),
            // An item with no alias is named after its column, through a cast too, so `id` here
            // is the text and not the key.
            ("SELECT w, id::text FROM t ORDER BY id LIMIT 1", false),
            ("SELECT w, (id) FROM t ORDER BY id LIMIT 1", true),
            ("SELECT w, t.id FROM t ORDER BY id LIMIT 1", true),
            // A function is named after itself, an operator's result has no name.
            ("SELECT w, abs(n) FROM t ORDER BY id LIMIT 1", true),
            ("SELECT w, n + 1 FROM t ORDER BY id LIMIT 1", true),
            ("SELECT w, CASE WHEN n > 0 THEN n END FROM t ORDER BY id LIMIT 1", true),
            ("SELECT w, CASE WHEN n > 0 THEN 1 ELSE n END AS id FROM t ORDER BY id LIMIT 1", false),
            // One whose name is not derived here may be the name.
            ("SELECT w, ARRAY[n] FROM t ORDER BY id LIMIT 1", false),
            // Two output columns of the name.
            ("SELECT id, n AS id FROM t ORDER BY id LIMIT 1", false),
            // A position counts the columns returned, and a `*` is several.
            ("SELECT w, id FROM t ORDER BY 2 LIMIT 1", true),
            ("SELECT t.*, id FROM t ORDER BY 2 LIMIT 1", false),
            ("SELECT id, t.* FROM t ORDER BY 1 LIMIT 1", true),
            ("SELECT w FROM t ORDER BY 2 LIMIT 1", false),
        ] {
            assert_eq!(total(sql, TU), [determined], "{sql}");
        }
        // MySQL compares names without case, and names an item with no alias by its text.
        let schema = parse_schema(TU);
        let mysql = |sql: &str| -> Vec<bool> {
            let stmts = crate::parse::sql(&PostgreSqlDialect {}, sql).unwrap();
            cuts_parsed(&stmts, &schema, Equality::Coercing).iter().map(|c| c.total).collect()
        };
        assert_eq!(mysql("SELECT w, id AS \"K\" FROM t ORDER BY K LIMIT 1"), [true]);
        assert_eq!(mysql("SELECT w, CAST(id AS char) FROM t ORDER BY id LIMIT 1"), [true]);
    }

    #[test]
    fn anything_short_of_a_key_is_not() {
        for sql in [
            "SELECT id FROM t ORDER BY n LIMIT 1",
            // A nullable unique column: two NULLs tie.
            "SELECT n FROM t ORDER BY w LIMIT 1",
            // Only one side of a join keyed, with nothing tying the other to it.
            "SELECT t.id, u.id FROM t, u ORDER BY t.id LIMIT 1",
            "SELECT t.id FROM t LEFT JOIN u ON t.x = u.y ORDER BY t.id LIMIT 1",
            // A set-returning function repeats the key.
            "SELECT id, unnest(ARRAY[1, 2]) FROM t ORDER BY id LIMIT 1",
            "SELECT DISTINCT ON (n) n, id FROM t ORDER BY n, id LIMIT 1",
            "SELECT id FROM t UNION SELECT id FROM u ORDER BY id LIMIT 1",
            "SELECT id FROM (SELECT id FROM t) s ORDER BY id LIMIT 1",
            // A CTE named like a table is the CTE, whose keys are unknown.
            "WITH t AS (SELECT 1 AS id) SELECT id FROM t ORDER BY id LIMIT 1",
            // An expression is not a column, even over one.
            "SELECT n FROM t ORDER BY id + 0 LIMIT 1",
            "SELECT n FROM t LIMIT 1",
        ] {
            assert_eq!(total(sql, TU), [false], "{sql}");
        }
    }

    /// Issue #415: the order need not be total where the rows that tie are one row to whatever
    /// reads the level.
    #[test]
    fn a_cut_whose_tied_rows_return_alike_is_determined() {
        for sql in [
            // The first row of a sorted column is its least value, whichever row holds it.
            "SELECT n FROM t ORDER BY n LIMIT 1",
            "SELECT n FROM t ORDER BY n DESC NULLS LAST LIMIT 2 OFFSET 1",
            "SELECT n AS m FROM t ORDER BY m FETCH FIRST ROW ONLY",
            "SELECT n + 1, 'k' FROM t ORDER BY n LIMIT 1",
            "SELECT DISTINCT n FROM t ORDER BY n LIMIT 1",
            // A key the select list does not read, after the column or ahead of it: the rows that
            // tie on both are alike in what is read, though the first is no longer the least `n`.
            "SELECT n FROM t ORDER BY n, w LIMIT 1",
            "SELECT n FROM t ORDER BY w, n LIMIT 1",
            // A pinned column is one value in every row, sorted by or not.
            "SELECT n, w FROM t WHERE w = $1 ORDER BY n LIMIT 1",
            "SELECT w FROM t WHERE w = 3 ORDER BY n LIMIT 1",
            // One side of a cross join read, the other only multiplying it.
            "SELECT t.id FROM t, u ORDER BY t.id LIMIT 1",
            "SELECT u.y FROM t JOIN u ON t.x = u.y ORDER BY t.x LIMIT 1",
            // No ORDER BY: every row ties, and every row is the same row.
            "SELECT 1 FROM t WHERE n = $1 LIMIT 1",
            "SELECT n FROM t WHERE n = $1 LIMIT 1",
            "SELECT count(*) FROM t LIMIT 1",
            // No ORDER BY, and at most one row to keep.
            "SELECT n FROM t WHERE id = $1 LIMIT 1",
            "SELECT n, count(*) FROM t WHERE n = 1 GROUP BY n LIMIT 1",
        ] {
            assert_eq!(total(sql, TU), [true], "{sql}");
        }
        for sql in [
            // A column the tied rows differ on.
            "SELECT n, w FROM t ORDER BY n LIMIT 1",
            "SELECT * FROM t ORDER BY n LIMIT 1",
            "SELECT t.* FROM t ORDER BY n LIMIT 1",
            "SELECT n FROM t LIMIT 1",
            "SELECT n FROM t WHERE w > 1 LIMIT 1",
            // A window function numbers the tied rows apart.
            "SELECT n, row_number() OVER (ORDER BY n) FROM t ORDER BY n LIMIT 1",
            "SELECT n FROM t ORDER BY n, row_number() OVER (ORDER BY n) LIMIT 1",
            // A subquery in the select list may read the row.
            "SELECT n, (SELECT count(*) FROM u WHERE u.id = t.id) FROM t ORDER BY n LIMIT 1",
            // A group is a row of its own: the grouping columns say which, not the sort key.
            "SELECT count(*) FROM t GROUP BY n ORDER BY 1 LIMIT 1",
            "SELECT max(w) FROM t GROUP BY n HAVING max(w) > 0 LIMIT 1",
            // Outside the closure's shape.
            "SELECT s.n FROM (SELECT n FROM t) s ORDER BY s.n LIMIT 1",
            "SELECT n FROM t UNION ALL SELECT n FROM t ORDER BY n LIMIT 1",
            "SELECT DISTINCT ON (n) n FROM t ORDER BY n LIMIT 1",
            "SELECT n, unnest(ARRAY[1, 2]) FROM t ORDER BY n LIMIT 1",
        ] {
            assert_eq!(total(sql, TU), [false], "{sql}");
        }
        // A column the ORDER BY sorts by through the select list is that column: by its alias
        // (above), by its position.
        assert_eq!(total("SELECT n FROM t ORDER BY 1 LIMIT 1", TU), [true]);
        // A computed item the ORDER BY sorts by is not a column, by its alias, by its position
        // or by the name Postgres derives for it: its tied rows are equal in it, which for a
        // computed value is not yet being the same value.
        for sql in [
            "SELECT n + 1 AS m FROM t ORDER BY m LIMIT 1",
            "SELECT n + 1 FROM t ORDER BY 1 LIMIT 1",
            "SELECT n::text FROM t ORDER BY n LIMIT 1",
            "SELECT abs(n) FROM t ORDER BY abs LIMIT 1",
            "SELECT n + 1 AS m, n FROM t ORDER BY m LIMIT 1",
            "SELECT n::text, n AS z FROM t ORDER BY n LIMIT 1",
            "SELECT n + 1 FROM t ORDER BY n + 1 LIMIT 1",
        ] {
            assert_eq!(total(sql, TU), [false], "{sql}");
        }
        // The total order is the narrower test, and the one the name says.
        let schema = parse_schema(TU);
        let of = |sql: &str| -> (bool, bool) {
            let stmts = crate::parse::sql(&PostgreSqlDialect {}, sql).unwrap();
            let Statement::Query(q) = &stmts[0] else {
                panic!("{sql}");
            };
            (is_total(q, &schema, &HashSet::new()), is_determined(q, &schema, &HashSet::new()))
        };
        assert_eq!(of("SELECT n FROM t ORDER BY n LIMIT 1"), (false, true));
        assert_eq!(of("SELECT n FROM t ORDER BY id LIMIT 1"), (true, true));
        assert_eq!(of("SELECT w FROM t ORDER BY n LIMIT 1"), (false, false));
    }

    /// MySQL's `=` converts its operands, so a string equal to a number is one of many strings
    /// (`'1'`, `'01'`, `'1.0'`): such an equality fixes no column there.
    #[test]
    fn an_equality_that_converts_a_string_fixes_nothing() {
        let schema = parse_schema(
            "create table t (id int primary key, s text not null unique, k int not null unique, \
             n int, d date not null unique); \
             create table u (id int primary key, s text not null unique, k int not null unique)",
        );
        let total = |sql: &str, eq: Equality| -> Vec<bool> {
            let stmts = crate::parse::sql(&PostgreSqlDialect {}, sql).unwrap();
            cuts_parsed(&stmts, &schema, eq).iter().map(|c| c.total).collect()
        };
        // Each reads a column its sort key does not hold, so only a key makes the cut determined.
        for (sql, coercing) in [
            // A string key held to a number, and a number key to a string.
            ("SELECT id FROM t WHERE s = 1 ORDER BY n LIMIT 1", false),
            ("SELECT id FROM t WHERE 1 = s ORDER BY n LIMIT 1", false),
            ("SELECT id FROM t WHERE k = '1' ORDER BY n LIMIT 1", false),
            // Held to a constant of its own kind, a key is one row.
            ("SELECT id FROM t WHERE s = 'a' ORDER BY n LIMIT 1", true),
            ("SELECT id FROM t WHERE k = 1 ORDER BY n LIMIT 1", true),
            ("SELECT id FROM t WHERE d = '2020-01-01' ORDER BY n LIMIT 1", true),
            // A join of a number to a string: t's row does not say which row of u.
            ("SELECT u.id FROM t JOIN u ON t.k = u.s ORDER BY t.id LIMIT 1", false),
            ("SELECT u.id FROM t, u WHERE u.s = t.k ORDER BY t.id LIMIT 1", false),
            ("SELECT u.id FROM t JOIN u ON t.d = u.s ORDER BY t.id LIMIT 1", false),
            // Of two strings, or of two numbers, it does.
            ("SELECT u.id FROM t JOIN u ON t.s = u.s ORDER BY t.id LIMIT 1", true),
            ("SELECT u.id FROM t JOIN u USING (k) ORDER BY t.id LIMIT 1", true),
        ] {
            assert_eq!(total(sql, Equality::Typed), [true], "{sql}");
            assert_eq!(total(sql, Equality::Coercing), [coercing], "{sql}");
        }
        // A choice among tied rows is read by the same closure.
        let choice = |sql: &str, eq: Equality| {
            let stmts = crate::parse::sql(&PostgreSqlDialect {}, sql).unwrap();
            choices_parsed(&stmts, &schema, eq)
        };
        let ranked = "SELECT id, row_number() OVER (ORDER BY n) FROM t WHERE s = 1";
        assert_eq!(choice(ranked, Equality::Typed), Choice::Determined);
        assert_eq!(choice(ranked, Equality::Coercing), Choice::Unbounded);
    }

    /// SQLite's `=` converts by the affinity of the columns it compares, over rows that hold in
    /// each column a value of its declared kind: a number against a string column is compared as
    /// its text, and a string against a number column as the number it reads as, so either holds
    /// the column to one value. Two columns of two kinds are another matter: the string column
    /// may hold `'1'`, `'01'` or `'1.0'` against the number 1.
    #[test]
    fn an_equality_by_affinity_fixes_a_column_and_not_a_string_beside_a_number() {
        let schema = parse_schema(
            "create table t (id int primary key, s text not null unique, k int not null unique, \
             n int, d date not null unique, f float8 not null unique); \
             create table u (id int primary key, s text not null unique, k int not null unique)",
        );
        let total = |sql: &str, eq: Equality| -> Vec<bool> {
            let stmts = crate::parse::sql(&PostgreSqlDialect {}, sql).unwrap();
            cuts_parsed(&stmts, &schema, eq).iter().map(|c| c.total).collect()
        };
        // Each reads a column its sort key does not hold, so only a key makes the cut determined.
        for (sql, affinity, coercing) in [
            // A string key held to a number is the number's text; a number key held to a string
            // is the number the string reads as.
            ("SELECT id FROM t WHERE s = 1 ORDER BY n LIMIT 1", true, false),
            ("SELECT id FROM t WHERE 1 = s ORDER BY n LIMIT 1", true, false),
            ("SELECT id FROM t WHERE k = '1' ORDER BY n LIMIT 1", true, false),
            ("SELECT id FROM t WHERE f = '1' ORDER BY n LIMIT 1", true, false),
            ("SELECT id FROM t WHERE s = 'a' ORDER BY n LIMIT 1", true, true),
            ("SELECT id FROM t WHERE k = 1 ORDER BY n LIMIT 1", true, true),
            ("SELECT id FROM t WHERE f = 1 ORDER BY n LIMIT 1", true, true),
            ("SELECT id FROM t WHERE d = '2020-01-01' ORDER BY n LIMIT 1", true, true),
            // A join of a number to a string: t's row does not say which row of u.
            ("SELECT u.id FROM t JOIN u ON t.k = u.s ORDER BY t.id LIMIT 1", false, false),
            ("SELECT u.id FROM t, u WHERE u.s = t.k ORDER BY t.id LIMIT 1", false, false),
            ("SELECT u.id FROM t JOIN u ON t.d = u.s ORDER BY t.id LIMIT 1", false, false),
            // Of two strings, or of two numbers, an integer and a float among them, it does.
            ("SELECT u.id FROM t JOIN u ON t.s = u.s ORDER BY t.id LIMIT 1", true, true),
            ("SELECT u.id FROM t JOIN u ON t.f = u.k ORDER BY t.id LIMIT 1", true, true),
            ("SELECT u.id FROM t JOIN u USING (k) ORDER BY t.id LIMIT 1", true, true),
            // A column of an outer query: a number column is one number against it, whatever
            // it holds, and a string column is any string that reads as its number.
            ("SELECT id FROM t WHERE EXISTS (SELECT u.id FROM u WHERE u.k = t.n LIMIT 1)", true, false),
            ("SELECT id FROM t WHERE EXISTS (SELECT u.id FROM u WHERE u.k = t.s LIMIT 1)", true, false),
            ("SELECT id FROM t WHERE EXISTS (SELECT u.id FROM u WHERE u.s = t.n LIMIT 1)", false, false),
            ("SELECT id FROM t WHERE EXISTS (SELECT u.id FROM u WHERE u.s = t.s LIMIT 1)", false, false),
        ] {
            assert_eq!(total(sql, Equality::Typed), [true], "{sql}");
            assert_eq!(total(sql, Equality::Affinity), [affinity], "{sql}");
            assert_eq!(total(sql, Equality::Coercing), [coercing], "{sql}");
        }
        // Names are compared without case, and an item with no alias has no name to sort by.
        let sqlite = |sql: &str| -> Vec<bool> { total(sql, Equality::Affinity) };
        assert_eq!(sqlite("SELECT n, id AS \"K\" FROM t ORDER BY K LIMIT 1"), [true]);
        assert_eq!(sqlite("SELECT n, CAST(id AS text) FROM t ORDER BY id LIMIT 1"), [true]);
        // What two rows of a level agree on, once they agree on some columns of it.
        let stmts = crate::parse::sql(&PostgreSqlDialect {}, "SELECT * FROM t JOIN u ON u.k = t.k WHERE t.n = 3").unwrap();
        let Statement::Query(q) = &stmts[0] else { panic!() };
        let SetExpr::Select(sel) = &*q.body else { panic!() };
        let column = |name: &str| crate::parse::sql(&PostgreSqlDialect {}, &format!("SELECT {name}")).ok().and_then(|st| match &st[0] {
            Statement::Query(q) => match &*q.body {
                SetExpr::Select(sel) => match &sel.projection[0] {
                    SelectItem::UnnamedExpr(e) => Some(e.clone()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }).unwrap();
        let ctes = HashSet::new();
        let none = agreed(sel, &schema, &ctes, Equality::Affinity, &[]).unwrap();
        assert_eq!(none.on(&column("t.n")), Some(true));
        assert_eq!(none.on(&column("t.id")), Some(false));
        assert_eq!(none.on(&column("id")), None);
        assert_eq!(none.on(&column("x.id")), None);
        assert!(!none.whole());
        let seed = column("u.id");
        let keyed = agreed(sel, &schema, &ctes, Equality::Affinity, &[&seed]).unwrap();
        assert_eq!(keyed.on(&column("u.s")), Some(true));
        assert_eq!(keyed.on(&column("t.s")), Some(true));
        assert!(keyed.whole());
        let stmts = crate::parse::sql(&PostgreSqlDialect {}, "SELECT * FROM t LEFT JOIN u ON u.k = t.k").unwrap();
        let Statement::Query(q) = &stmts[0] else { panic!() };
        let SetExpr::Select(sel) = &*q.body else { panic!() };
        assert!(agreed(sel, &schema, &ctes, Equality::Affinity, &[]).is_none());
        assert_eq!(
            cte_names(&crate::parse::sql(&PostgreSqlDialect {}, "WITH a AS (SELECT 1), B AS (SELECT 2) SELECT * FROM a").unwrap()),
            HashSet::from(["a".to_string(), "b".to_string()])
        );
    }

    #[test]
    fn a_grouped_level_is_total_on_its_grouping_columns() {
        assert_eq!(
            total("SELECT n, count(*) FROM t GROUP BY n ORDER BY n LIMIT 1", TU),
            [true]
        );
        assert_eq!(
            total("SELECT n, count(*) FROM t GROUP BY n ORDER BY 2 LIMIT 1", TU),
            [false]
        );
    }

    #[test]
    fn an_unparsed_statement_with_a_cut_is_never_total() {
        let c = cuts("SELECT id FROM t ORDER BY id LIMIT 1 ;;; nonsense (", &parse_schema(TU));
        assert_eq!(
            c,
            vec![Cut {
                params: vec![],
                fixed: true,
                total: false,
                counted: false
            }]
        );
    }

    /// The arbitrary choices among tied rows other than a cut (issue #89).
    mod choices {
        use super::super::{choices, Choice};
        use crate::fuzz::schema::parse_schema;

        const T: &str = "create table t (id int primary key, g int, v int, w int not null unique)";

        fn c(sql: &str) -> Choice {
            choices(sql, &parse_schema(T))
        }

        #[test]
        fn a_choice_the_result_cannot_see_is_determined() {
            for sql in [
                // A key in the order, or only what the tied rows agree on in the select list.
                "SELECT DISTINCT ON (g) g, v FROM t ORDER BY g, id",
                "SELECT DISTINCT ON (g) g FROM t",
                "SELECT DISTINCT ON (g, v) g, v FROM t ORDER BY g, v",
                "SELECT DISTINCT ON (1) g FROM t",
                "SELECT DISTINCT ON (g) g, count(*) FROM t GROUP BY g ORDER BY g",
                "SELECT id, row_number() OVER (ORDER BY id) FROM t",
                "SELECT id, lag(v) OVER (PARTITION BY g ORDER BY w) FROM t",
                "SELECT g, row_number() OVER (ORDER BY g) FROM t",
                "SELECT g, row_number() OVER w FROM t WINDOW w AS (ORDER BY g)",
                // Tied rows get one value.
                "SELECT g, v, rank() OVER (ORDER BY g) FROM t",
                "SELECT v, sum(v) OVER (ORDER BY g) FROM t",
                "SELECT g, count(*) FROM t GROUP BY g",
                // One row, or rows the select list cannot tell apart.
                "SELECT row_number() OVER ()",
                "SELECT row_number() OVER () FROM t",
            ] {
                assert_eq!(c(sql), Choice::Determined, "{sql}");
            }
        }

        #[test]
        fn a_top_level_distinct_on_leaves_its_cardinality() {
            for sql in [
                "SELECT DISTINCT ON (g) g, v FROM t ORDER BY g",
                "SELECT DISTINCT ON (g) g, v FROM t ORDER BY g LIMIT 2",
                "SELECT DISTINCT ON (g) g, v FROM (SELECT * FROM t) s ORDER BY g",
                "SELECT DISTINCT ON (g) g, v FROM t UNION ALL SELECT g, v FROM t",
                "WITH c AS (SELECT 1) SELECT DISTINCT ON (g) g, v FROM t",
                "(SELECT DISTINCT ON (g) g, v FROM t ORDER BY g LIMIT 1)",
            ] {
                assert_eq!(c(sql), Choice::Cardinality, "{sql}");
            }
        }

        #[test]
        fn any_other_open_choice_leaves_nothing() {
            for sql in [
                "SELECT * FROM (SELECT DISTINCT ON (g) g, v FROM t ORDER BY g) s WHERE v > 0",
                "SELECT id FROM t WHERE id IN (SELECT DISTINCT ON (g) id FROM t)",
                "SELECT DISTINCT ON (g) g, v FROM t UNION SELECT g, v FROM t",
                "WITH c AS (SELECT DISTINCT ON (g) g, v FROM t) SELECT * FROM c",
                "DELETE FROM t WHERE id IN (SELECT DISTINCT ON (g) id FROM t)",
                "SELECT DISTINCT ON (g) g, row_number() OVER () FROM t",
                "SELECT id, row_number() OVER (ORDER BY g) FROM t",
                "SELECT g, lag(v) OVER (ORDER BY g) FROM t",
                "SELECT v, sum(v) OVER (ORDER BY g ROWS UNBOUNDED PRECEDING) FROM t",
                "SELECT g, row_number() OVER (ORDER BY g), ntile(2) OVER (ORDER BY g DESC) FROM t",
                "SELECT g, row_number() OVER (ORDER BY g) FROM t ORDER BY v LIMIT 1",
                "SELECT g, row_number() OVER w FROM t WINDOW w AS (v2), v2 AS (ORDER BY g)",
                "SELECT * FROM (SELECT v, row_number() OVER () AS rn FROM t) s WHERE rn = 1",
                "this is not sql, but it has an OVER (",
            ] {
                assert_eq!(c(sql), Choice::Unbounded, "{sql}");
            }
        }
    }

    /// A cut whose tied rows a level above can tell apart (issue #124).
    mod nested_cuts {
        use super::super::cuts;
        use crate::fuzz::schema::parse_schema;

        const T: &str = "create table t (id int primary key, g int, v int); \
                         create table u (id int primary key, x int)";

        /// Whether each open cut in `sql` is counted, in the order the visitor finds them. Each
        /// cut here returns a column its tied rows differ on: one that returned only its sort key,
        /// or only constants, would be determined and not open at all.
        fn counted(sql: &str) -> Vec<bool> {
            cuts(sql, &parse_schema(T))
                .iter()
                .filter(|c| !c.total)
                .map(|c| c.counted)
                .collect()
        }

        #[test]
        fn a_cut_only_whose_count_reaches_the_result_is_counted() {
            for sql in [
                "SELECT id FROM t ORDER BY g LIMIT 1",
                "SELECT id FROM t ORDER BY g LIMIT $1",
                "SELECT id FROM t WHERE v = 1 ORDER BY g FETCH FIRST ROW ONLY",
                "(SELECT id FROM t ORDER BY g LIMIT 1)",
                "SELECT id FROM t UNION ALL (SELECT id FROM t ORDER BY g LIMIT 1)",
                "WITH c AS (SELECT 1) SELECT id FROM t ORDER BY g LIMIT 1",
                // A select list over the cut, sorted or not, keeps each of its rows.
                "SELECT id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s",
                "SELECT id, v + 1 FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s ORDER BY v",
                "SELECT * FROM (SELECT * FROM (SELECT * FROM t ORDER BY g LIMIT 2) a) b",
                "SELECT id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s UNION ALL SELECT id FROM u",
                // A join that reads none of its columns makes a number of rows that only the number
                // the cut keeps decides, for each row a `LATERAL` cut is evaluated for.
                "SELECT s.id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, u",
                "SELECT s.id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s JOIN u ON u.x = 1",
                "SELECT s.id FROM u LEFT JOIN (SELECT id FROM t ORDER BY g LIMIT 1) AS s ON u.x > 0",
                "SELECT * FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, u WHERE u.x = 1",
                "SELECT u.id, l.id FROM u CROSS JOIN LATERAL \
                 (SELECT id FROM t WHERE t.g = u.x ORDER BY v DESC LIMIT 1) AS l",
                "SELECT u.id, l.id FROM u LEFT JOIN LATERAL \
                 (SELECT id FROM t WHERE t.g = u.x ORDER BY v DESC LIMIT 1) AS l ON true WHERE u.x = $1",
                "SELECT i.k, l.w FROM unnest($1::int[]) AS i(k) CROSS JOIN LATERAL \
                 (SELECT id AS w FROM t WHERE t.g = i.k ORDER BY v DESC LIMIT 1) AS l",
                // One row whatever it is handed.
                "SELECT count(*) FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s",
                // `EXISTS` reads only whether there is a row.
                "SELECT id FROM u WHERE EXISTS (SELECT id FROM t WHERE t.g = u.x LIMIT 1)",
                "DELETE FROM u WHERE NOT EXISTS (SELECT id FROM t WHERE t.g = u.x ORDER BY v LIMIT 1)",
                // An `INSERT` without `ON CONFLICT` writes each row of its source.
                "INSERT INTO u SELECT id, g FROM t ORDER BY g LIMIT 1",
            ] {
                assert_eq!(counted(sql), [true], "{sql}");
            }
        }

        #[test]
        fn a_cut_under_a_level_that_can_tell_its_rows_apart_is_not() {
            for sql in [
                // The issue's pair, and its neighbours.
                "SELECT id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s WHERE v = 1",
                "SELECT id FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s WHERE v = 1",
                "SELECT id FROM t WHERE id IN (SELECT id FROM t ORDER BY g LIMIT 1)",
                "SELECT id FROM t WHERE id = ANY (SELECT id FROM t ORDER BY g LIMIT 1)",
                "SELECT (SELECT v FROM t ORDER BY g LIMIT 1)",
                "SELECT s.id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s JOIN u ON u.id = s.id",
                "SELECT s.id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s JOIN u USING (id)",
                "SELECT s.id FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s NATURAL JOIN u",
                "SELECT l.v FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, \
                 LATERAL (SELECT x AS v FROM u WHERE u.id = s.id) AS l",
                "SELECT e FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, unnest(ARRAY[s.v]) AS e",
                "SELECT 1 FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, u WHERE row(s.*) IS NOT NULL",
                // A bare name the subquery returns, or one it may return.
                "SELECT k FROM (SELECT id AS k FROM t ORDER BY g LIMIT 1) AS s, u WHERE k = u.x",
                "SELECT 1 FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s, u WHERE x = 1",
                "SELECT u.id FROM u LEFT JOIN LATERAL \
                 (SELECT id AS v FROM t WHERE t.g = u.x ORDER BY t.v LIMIT 1) AS l ON true WHERE v IS NULL",
                "SELECT v, count(*) FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s GROUP BY v",
                "SELECT count(*) FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s HAVING max(v) = 1",
                "SELECT DISTINCT v FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s",
                "SELECT unnest(ARRAY[v, v]) FROM (SELECT * FROM t ORDER BY g LIMIT 1) AS s",
                "(SELECT id FROM t ORDER BY g LIMIT 1) UNION (SELECT id FROM u)",
                "(SELECT id FROM t ORDER BY g LIMIT 1) EXCEPT (SELECT id FROM u)",
                // A CTE is not followed to where it is read.
                "WITH c AS (SELECT * FROM t ORDER BY g LIMIT 1) SELECT * FROM c",
                // Writes that the kept rows choose.
                "DELETE FROM t WHERE id IN (SELECT id FROM t ORDER BY g LIMIT 1)",
                "UPDATE t SET v = 0 WHERE id IN (SELECT id FROM t ORDER BY g LIMIT 1)",
                "INSERT INTO u SELECT id, g FROM t ORDER BY g LIMIT 1 ON CONFLICT DO NOTHING",
                // Under an `EXISTS`, but behind a filter.
                "SELECT 1 WHERE EXISTS (SELECT 1 FROM (SELECT * FROM t ORDER BY g LIMIT 1) s WHERE v = 1)",
                // Unparsed: the cut may be anywhere.
                "SELECT id FROM t ORDER BY g LIMIT 1 ;;; nonsense (",
            ] {
                assert_eq!(counted(sql), [false], "{sql}");
            }
        }

        #[test]
        fn each_cut_is_placed_on_its_own() {
            assert_eq!(
                counted("(SELECT id FROM t ORDER BY g LIMIT 1) UNION ALL (SELECT id FROM u LIMIT 1)"),
                [true, true]
            );
            // A slice above a cut keeps only some of its rows.
            assert_eq!(
                counted("SELECT * FROM (SELECT * FROM t ORDER BY g LIMIT 3) AS s ORDER BY v LIMIT 1"),
                [true, false]
            );
            // The outer cut is at the top; the inner one is under the outer one's filter.
            assert_eq!(
                counted(
                    "SELECT id FROM (SELECT * FROM t ORDER BY g LIMIT 2) AS s WHERE v = 1 \
                     ORDER BY id LIMIT 1"
                ),
                [true, false]
            );
            // A total cut is determined wherever it is, and so is not an open one.
            assert_eq!(
                counted("SELECT id FROM (SELECT * FROM t ORDER BY id LIMIT 1) AS s WHERE v = 1"),
                Vec::<bool>::new()
            );
        }
    }
}
