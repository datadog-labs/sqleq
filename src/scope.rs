// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Name resolution scope and de-Bruijn indexing.
//!
//! The prover references columns by an absolute *variable level* (de-Bruijn index) into the
//! flattened row scope, not by name — and the numbering is absolute across query nesting (the prover
//! evaluates a subquery with the outer row variables already in scope). So every binding carries its
//! absolute column `offset`: in a correlated subquery the outer row occupies `[0, outer_width)` and
//! the subquery's own columns `[outer_width, ...)`.
//!
//! Names are stored and looked up as Postgres identifies them: an unquoted identifier folds to lower
//! case and a quoted one keeps its case (see [`crate::dml::fold_ident`]), so `A`, `a` and `"a"` are one
//! name and `"A"` is another. Every name a [`Binding`] holds, and every name a caller passes to
//! [`Scope::try_resolve`], is already in that form.

use crate::ByDialect;
use crate::error::{unsupported, Result};

/// The name of an output column whose Postgres name this frontend does not know: an unaliased
/// select-list item it cannot name the way Postgres's `FigureColname` would (a `CASE`, a cast of an
/// expression, a scalar subquery, ...), or a column of `VALUES`.
///
/// It starts with a NUL, the one character no SQL identifier can contain, so no reference spells it
/// (Postgres rejects a NUL anywhere in a query). [`Scope::try_resolve`] never matches such a column
/// in any case: whatever name Postgres gave it is unknown here, so a reference that misses every named
/// column of its binding may have meant it, and is refused rather than resolved further out.
pub fn unnamed(idx: usize) -> String {
    format!("\u{0}col{idx}")
}

/// Whether `name` is an [`unnamed`] placeholder.
pub fn is_unnamed(name: &str) -> bool {
    name.starts_with('\u{0}')
}

/// The binding name of a derived table that has no alias (Postgres 16 and later accept one).
///
/// No qualifier can name such a table, so its name must be one no reference spells: it starts with a
/// NUL, as [`unnamed`] does, and [`Scope::try_resolve`] therefore never matches a qualifier to it. A
/// bare column still resolves into it.
pub fn nameless() -> String {
    "\u{0}nameless".to_string()
}

/// Whether `name`, as the SQLite dialect folds it, may be the text SQLite names a computed column
/// after: anything but a plain word (ASCII letters, digits and `_`, not beginning with a digit),
/// which only a name in quotes is, and `null`, the text of a NULL written out.
pub fn spells_a_text(name: &str) -> bool {
    let mut chars = name.chars();
    let word = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    !word || name.eq_ignore_ascii_case("null")
}

/// What a binding is called in a message: its alias, or "an unnamed subquery" for a [`nameless`] one.
fn shown_alias(alias: &str) -> &str {
    if alias.starts_with('\u{0}') { "an unnamed subquery" } else { alias }
}

/// One relation instance in a FROM clause (a base table or a derived subquery), with its absolute
/// column offset in the row scope and its output columns `(name, type)`.
#[derive(Clone)]
pub struct Binding {
    pub alias: String,
    pub cols: Vec<(String, String)>,
    pub offset: usize,
    /// Catalog index of the table this binding scans, or `None` for a derived table.
    ///
    /// Needed to reach the declared keys of the *instance* a column came from, which is what makes
    /// the GROUP BY functional-dependence rule safe under self-joins: two aliases of one table are
    /// two bindings, so a key grouped on one of them says nothing about a column read from the
    /// other. Matching on the table's name instead would conflate them.
    pub table: Option<usize>,
    /// How many of `cols` are visible to `*` — the declared prefix. See [`crate::catalog::Table`]'s
    /// field of the same name: the trailing entries are Postgres system columns, which occupy a
    /// de-Bruijn level like any other column but are not part of any relation's output shape.
    ///
    /// Equal to `cols.len()` for a derived table, whose columns *are* its output.
    pub n_declared: usize,
}

/// A resolution scope. `binds[0..inner_count]` are this query's own FROM bindings; `binds[inner_count..]`
/// are enclosing-query bindings, present only so correlated references resolve. Inner bindings come
/// first so name lookup shadows correctly.
pub struct Scope {
    pub binds: Vec<Binding>,
    pub inner_count: usize,
    /// Where this query's own row starts in the level numbering — the total width of the enclosing
    /// context, i.e. `outer_width(outer)`.
    ///
    /// `Binding::offset` already accounts for it, so a *column* reference never needs it. It is
    /// needed for the indices we mint against a binder the frontend introduces itself rather than
    /// one that came from a FROM item: the pre-aggregation projection, the group output, and the
    /// projection under `SELECT DISTINCT`. The prover evaluates those in `subst ++ source_scope`,
    /// where `subst` is the enclosing row — so the *n*th column of such a binder is level
    /// `base + n`, and writing plain `n` reaches an enclosing column instead. Zero at the top
    /// level, which is why that mistake stays invisible until the query is a subquery.
    pub base: usize,
    /// Column names (folded, see the module docs) that a `JOIN ... USING` merged into a single
    /// output column.
    ///
    /// `USING` does two things: it adds the equalities, and it collapses each named pair into one
    /// output column. We model only the first. The second is why these names are tracked: a bare
    /// `*` over a `USING` join has one column where the `ON` form has two, and under an outer join
    /// an unqualified reference to a merged name is the *outer* side's value (or, for `FULL`, a
    /// coalesce of both) rather than whichever binding happens to come first. Both are refused
    /// rather than silently lowered as the `ON` form, which would equate two different queries.
    pub merged: Vec<String>,
    /// Whether any merged name is unsafe to reach unqualified — true once a non-`INNER` join uses
    /// `USING`. Under an inner join the merged column equals both sides (the equality holds and
    /// excludes NULLs), so resolving to either is faithful, when the two are of one type
    /// ([`Scope::retyped`]).
    pub merged_outer: bool,
    /// The merged names whose two sides may not be one value of one type (#385): an `integer`
    /// beside a `numeric`, a `date` beside a `timestamp`, a `numeric(10,2)` beside a `numeric`.
    /// Postgres gives the merged column the two sides' common type, so `k / 2` over an `integer` `k`
    /// merged with a `numeric` one is a numeric division, not the left side's integer one. An
    /// unqualified reference to one is refused, under any join; a qualified one names its side.
    pub retyped: Vec<String>,
    /// The merged names a `RIGHT` or `FULL` join merged. Each is a coalesce of its two sides, which
    /// no one binding holds; after a `LEFT` join the merged column is the left side's, which is the
    /// first binding with that name. A further `USING` over one of these is refused.
    pub coalesced: Vec<String>,
}

impl Scope {
    /// An empty scope (e.g. for VALUES, whose expressions are constants).
    pub fn empty() -> Self {
        Scope {
            binds: Vec::new(),
            inner_count: 0,
            base: 0,
            merged: Vec::new(),
            merged_outer: false,
            retyped: Vec::new(),
            coalesced: Vec::new(),
        }
    }

    /// The binding an absolute column level falls in, and the level's index within it.
    ///
    /// Searches every binding, inner and outer alike: a correlated reference resolves to an
    /// enclosing binding, and a key grouped on that same binding determines it just as it would in
    /// the local case.
    pub fn binding_of(&self, level: usize) -> Option<(&Binding, usize)> {
        self.binds
            .iter()
            .find(|b| level >= b.offset && level < b.offset + b.cols.len())
            .map(|b| (b, level - b.offset))
    }

    /// Whether this reference reaches a `USING`-merged column whose value we do not model.
    pub fn merged_conflict(&self, qual: Option<&str>, col: &str) -> bool {
        self.merged_outer && qual.is_none() && self.merged.iter().any(|m| m == col)
    }

    /// Whether this reference reaches, unqualified, a `USING`-merged column whose two sides may
    /// not be one value of one type ([`Scope::retyped`]).
    pub fn retyped_conflict(&self, qual: Option<&str>, col: &str) -> bool {
        qual.is_none() && self.retyped.iter().any(|m| m == col)
    }

    /// This query's own bindings (excluding enclosing/correlation bindings).
    pub fn inner(&self) -> &[Binding] {
        &self.binds[..self.inner_count]
    }

    /// This scope cut back to its first `n` own bindings; enclosing bindings are kept, so
    /// correlation still resolves.
    ///
    /// A join's `ON` condition is the one place where less than the whole FROM clause is in scope.
    /// The prover evaluates it in `subst ++ left ++ right`, so for the left-deep chain we emit that
    /// is the bindings up to and including this join and no more. Two things go wrong when the
    /// condition is lowered against the finished scope instead: a reference to a table further right
    /// resolves (SQL says it should not) to an index past the end of the join's row, and — the way
    /// this was found — a *subquery* in the condition numbers its own columns after the whole FROM
    /// clause rather than after this join, putting every one of them out of range.
    ///
    /// `merged`/`merged_outer` are carried over whole rather than recomputed for the prefix. They
    /// only ever cause refusals, so the worst a stale entry does is refuse a `USING` name one join
    /// too early.
    pub fn prefix(&self, n: usize) -> Scope {
        let mut binds: Vec<Binding> = self.binds[..n].to_vec();
        binds.extend(self.binds[self.inner_count..].iter().cloned());
        Scope {
            binds,
            inner_count: n,
            base: self.base,
            merged: self.merged.clone(),
            merged_outer: self.merged_outer,
            retyped: self.retyped.clone(),
            coalesced: self.coalesced.clone(),
        }
    }

    /// Total column width of an enclosing context (the base offset for a nested query's bindings).
    pub fn outer_width(outer: &[Binding]) -> usize {
        outer.iter().map(|b| b.cols.len()).sum()
    }

    /// Resolve a column reference to its absolute de-Bruijn index and type, the way Postgres does.
    /// `qual` and `col` are folded names (see the module docs).
    ///
    /// * A qualified `q.c` names the nearest binding called `q` — this query's own bindings first,
    ///   then the enclosing ones, innermost first — and reads `c` there. If that binding has no
    ///   column `c`, Postgres raises an error; it does not go on to a farther binding that is also
    ///   called `q`, and neither does this.
    /// * A bare `c` is the first of this query's own bindings that has a column `c`, and only when
    ///   none has, the first enclosing binding that does (correlation).
    ///
    /// `Ok(None)` when nothing resolves it, a qualified name whose nearest binding lacks the column
    /// included; the caller then refuses it rather than silently rebinding (a soundness rule).
    ///
    /// `Err` when the name misses every named column of a binding that also has an [`unnamed`]
    /// column, and that binding is the one Postgres reads (a qualified name) or is searched before
    /// the one the name would land on (a bare name). Postgres may have given the unnamed column
    /// exactly this name, and then the reference reads it. Enclosing bindings are searched as one
    /// list, without telling their levels apart, so an unnamed column anywhere before the match
    /// refuses, even at the match's own level, where Postgres would have read the match or raised an
    /// ambiguity. That is the conservative side.
    pub fn try_resolve(&self, qual: Option<&str>, col: &str) -> Result<Option<(usize, String)>> {
        if crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: true }) {
            self.one_reading(qual, col)?;
        }
        if crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true }) && qual.is_none() {
            self.no_text_name(col)?;
        }
        let find = |b: &Binding| b.cols.iter().position(|(n, _)| !is_unnamed(n) && n == col);
        let has_unnamed = |b: &Binding| b.cols.iter().any(|(n, _)| is_unnamed(n));
        let unknown = |b: &Binding| {
            let shown = qual.map(|q| format!("{q}.")).unwrap_or_default();
            unsupported(format!(
                "column {shown}{col} missed by {}, which has a column whose name is not known",
                shown_alias(&b.alias)
            ))
        };
        let hit = |b: &Binding, i: usize| Some((b.offset + i, b.cols[i].1.clone()));
        if let Some(q) = qual {
            let Some(b) = self.binds.iter().find(|b| b.alias == q) else { return Ok(None) };
            return match find(b) {
                Some(i) => Ok(hit(b, i)),
                None if has_unnamed(b) => Err(unknown(b)),
                None => Ok(None),
            };
        }
        let (inner, outer) = self.binds.split_at(self.inner_count);
        if let Some((b, i)) = inner.iter().find_map(|b| find(b).map(|i| (b, i))) {
            return Ok(hit(b, i));
        }
        if let Some(b) = inner.iter().find(|b| has_unnamed(b)) {
            return Err(unknown(b));
        }
        for b in outer {
            if let Some(i) = find(b) {
                return Ok(hit(b, i));
            }
            if has_unnamed(b) {
                return Err(unknown(b));
            }
        }
        Ok(None)
    }

    /// In the SQLite dialect: refuse the bare name `col` where it may be the text of a column that
    /// a derived table or a `WITH` query computes with no alias, and SQLite would read it there.
    ///
    /// SQLite names such a column after its text as written: the column of `(SELECT k - 0 FROM a)`
    /// is `k - 0`, that of `(SELECT COUNT(k) FROM a)` is `COUNT(k)`, and `[k - 0]` or
    /// `"count(k)"` reads it, through a `*` too. The reader gives the item a name nothing spells
    /// ([`crate::mysql::NO_NAME`]) and does not keep the text, so the name would miss it here and
    /// be read farther out, off a query around that has a column of that very name. A name in
    /// quotes with a blank or a sign in it, one that begins with a digit, and `null` may be such a
    /// text ([`spells_a_text`]); a plain word is the text of nothing but a column, which is named
    /// after itself.
    ///
    /// So such a name is refused where a binding with such a column is searched before the one
    /// the name lands on, or beside it: one of this query's own, or, where none of this query's
    /// own has the name, an enclosing one. Enclosing bindings are one list here, as in
    /// [`Scope::try_resolve`], which is the conservative side.
    fn no_text_name(&self, col: &str) -> Result<()> {
        if !spells_a_text(col) {
            return Ok(());
        }
        let text_named = |b: &&Binding| b.cols.iter().any(|(n, _)| n == crate::mysql::NO_NAME);
        let (inner, outer) = self.binds.split_at(self.inner_count);
        let here = inner.iter().any(|b| b.cols.iter().any(|(n, _)| n == col));
        let Some(b) = inner.iter().find(text_named).or_else(|| if here { None } else { outer.iter().find(text_named) }) else {
            return Ok(());
        };
        Err(unsupported(format!(
            "in the SQLite dialect, the name {col} where {} has a column with no alias: SQLite names such a column \
             after its text, which this name may be; give the column an alias",
            shown_alias(&b.alias)
        )))
    }

    /// In the MySQL dialect and in the SQLite dialect: refuse the name `col` where more than one
    /// column in reach answers to it, which [`Scope::try_resolve`] settles by taking the first.
    ///
    /// Postgres rejects a bare name two tables of one query have, wherever it stands, so a pair read
    /// as Postgres holds none and the first match is the only one. MySQL rejects it in `WHERE`, in
    /// `ON` and in the select list, and elsewhere reads it off the select list: in
    /// `SELECT u.a FROM t JOIN u ... GROUP BY ... HAVING a > 0` the `a` is `u.a`, the select item,
    /// though `t` has an `a` and comes first. So in that dialect the first match is not the answer.
    /// Nor is it for a derived table with two columns of one name, which MySQL does not accept.
    /// SQLite rejects a bare name two tables of one query have, and where it does not (a name the
    /// select list has as an alias, a derived table with two columns of one name) it reads by rules
    /// of its own, so there too the first match is not relied on.
    ///
    /// The bindings of the queries around are one list here, so a bare name that two of them have is
    /// refused though they may be of two queries, where the nearer one is read by both dialects.
    fn one_reading(&self, qual: Option<&str>, col: &str) -> Result<()> {
        let count = |b: &Binding| b.cols.iter().filter(|(n, _)| n == col).count();
        let sqlite = crate::dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true });
        let twice = |b: &Binding| {
            let why = if sqlite {
                "in the SQLite dialect, the column {col} of {table}, which has two columns of that name: which of \
                 them SQLite reads is not read here"
            } else {
                "in the MySQL dialect, the column {col} of {table}, which has two columns of that name: MySQL does \
                 not accept such a derived table"
            };
            unsupported(why.replace("{col}", col).replace("{table}", shown_alias(&b.alias)))
        };
        if let Some(q) = qual {
            return match self.binds.iter().find(|b| b.alias == q) {
                Some(b) if count(b) > 1 => Err(twice(b)),
                _ => Ok(()),
            };
        }
        let (inner, outer) = self.binds.split_at(self.inner_count);
        for level in [inner, outer] {
            let mut with = level.iter().filter(|b| count(b) > 0);
            match (with.next(), with.next()) {
                (None, _) => continue,
                (Some(b), None) if count(b) > 1 => return Err(twice(b)),
                (Some(_), None) => return Ok(()),
                (Some(a), Some(b)) => {
                    let (database, reads) = if sqlite {
                        ("SQLite", "SQLite rejects the name, or reads it off the select list")
                    } else {
                        ("MySQL", "MySQL rejects the name, or reads it off the select list or the GROUP BY keys")
                    };
                    return Err(unsupported(format!(
                        "in the {database} dialect, the column {col} without its table, where {} and {} both have \
                         one: {reads}",
                        shown_alias(&a.alias),
                        shown_alias(&b.alias)
                    )))
                }
            }
        }
        Ok(())
    }

    /// Whether any inner binding carries columns `*` must not expand to — the system columns
    /// [`crate::catalog::add_system_columns`] appended.
    ///
    /// False for every pair that names no system column, which is what keeps the
    /// `SELECT *`-is-the-scan shortcut in [`crate::lower`] byte-identical for the rest of the corpus.
    pub fn hides_columns(&self) -> bool {
        self.inner().iter().any(|b| b.n_declared != b.cols.len())
    }

    /// This query's own output columns `(name, type)` — inner bindings only (correlated outer
    /// columns are not part of `SELECT *`), and each binding's declared prefix only (a system
    /// column is readable by name but is not part of the shape a derived table exposes).
    pub fn out_cols(&self) -> Vec<(String, String)> {
        self.inner().iter().flat_map(|b| b.cols[..b.n_declared].iter().cloned()).collect()
    }
}
