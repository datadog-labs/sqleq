// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The table catalog, built from the input's DDL: its `CREATE TABLE`s and what follows them.

use std::collections::HashMap;

use sqlparser::ast::{
    visit_expressions, AlterColumnOperation, AlterTable, AlterTableOperation, ArrayElemTypeDef,
    ColumnDef, ColumnOption, ConstraintCharacteristics, CreateIndex, CreateTable, DataType, DeferrableInitial, Expr,
    ForeignKeyConstraint, FunctionArguments, GeneratedAs, IndexColumn, NullsDistinctOption, ObjectName, ObjectNamePart,
    Query, ReferentialAction, Statement, TableConstraint, UserDefinedTypeRepresentation,
};

use crate::collation::Collation;
use crate::error::{schema, unsupported, Result};
use crate::infer::Ty;
use crate::rejected_ddl::Rejection;
use crate::types::{opaque_identity, with_declared, IDENTITY_OPAQUE};

/// Columns Postgres puts on every table and no DDL ever declares.
///
/// A query is entitled to read these, so a reference to one is neither evidence that the schema is
/// incomplete nor something the resolver may refuse. [`add_system_columns`] reads this list to
/// avoid the second mistake, and it is the list any schema-completeness check must read to avoid
/// the first. One list, because the whole bug this closes was two instruments disagreeing about
/// what a table offers.
///
/// Only the columns present on *every* relation are listed: `oid` is not, since PG12 it exists on
/// system catalogs alone, and treating it as universal would suppress a real finding on a user
/// table.
/// Re-exported under the `internals` feature, which makes this doc "public"; the links
/// below point at private callers on purpose and resolve in the crate's own docs.
#[allow(rustdoc::private_intra_doc_links)]
pub const SYSTEM_COLUMNS: [&str; 6] = ["tableoid", "xmin", "cmin", "xmax", "cmax", "ctid"];

/// A table's columns (name, prover type), per-column nullability, and key column-sets (from UNIQUE /
/// PRIMARY KEY).
///
/// A column's name is the one Postgres stores: an unquoted declaration folded to lower case, a quoted
/// one as written (`dml::fold_ident`). So is the table's own, part by part ([`Table::path`]).
#[derive(Clone)]
pub struct Table {
    /// The table's label: its [`path`][Table::path] joined by `.` and lower-cased, so `s.t` for both
    /// `s.t` and `"S".t`. It is what the IR names the table, and what
    /// [`Catalog::check_case_collisions`] keeps unique. It never finds a table, since it is not the
    /// name Postgres compares: `path` is.
    pub name: String,
    /// The table's name as Postgres identifies it: one entry per part, each folded as Postgres folds
    /// an identifier, an unquoted part to lower case and a quoted one as written ([`rel_path`]). So
    /// `"S".t` is `["S", "t"]`, `s.t` and `"s"."t"` are both `["s", "t"]`, and the one-part `"s.t"` is
    /// `["s.t"]`. Every lookup compares paths, part by part.
    ///
    /// Direction matters for soundness. Two names Postgres tells apart that a lookup takes for one
    /// lower a reference against a table it does not read, keys and all: with `s.t` declared,
    /// `"S".t` would be read as `s.t`. Two names a lookup tells apart that Postgres takes for one
    /// only refuse.
    pub path: Vec<String>,
    pub cols: Vec<(String, String)>,
    /// Parallel to `cols`: each column's type as the DDL spells it, rendered by sqlparser
    /// (`INTERVAL DAY`, `NUMERIC(10,2)`), and empty where no DDL declared the column. The type in
    /// `cols` drops the modifier, and an assignment applies it: the DML reductions read this to
    /// tell an `interval day` column, which keeps only the days of a value stored in it, from a
    /// plain `interval` one ([`dml`][crate::dml]).
    pub declared_types: Vec<String>,
    /// Parallel to `cols`: what the column's declared type holds of the values its type in `cols`
    /// has ([`crate::types::Limit`]): a `numeric(8,2)`'s scale and precision, a `varchar(8)`'s
    /// length, a `smallint`'s range. `None` for a type without one, and where no DDL declared the
    /// column; a table built without DDL to read has none at all.
    ///
    /// Direction matters for soundness, as for [`Table::nullable`]: `sqleq-cvc5` may hold every
    /// row to a limit, so a false one could turn a non-equivalence into a proof, and a missing
    /// one only lets a model stand that the engine does not hold.
    pub limits: Vec<Option<crate::types::Limit>>,
    /// Parallel to `cols`: `false` only where the DDL proves the column cannot be NULL.
    ///
    /// Direction matters for soundness. `NOT NULL` *shrinks* the space of instances the prover
    /// quantifies over, so claiming it falsely could turn a non-equivalence into a `provable`.
    /// Nullable is therefore the default, and this is set `false` only for an explicit `NOT NULL`
    /// (in the `CREATE TABLE` or a later `SET NOT NULL`), a `PRIMARY KEY` (which implies it), a
    /// `SERIAL` or an identity column, unless a later statement drops it. Missing the constraint merely costs
    /// completeness.
    pub nullable: Vec<bool>,
    /// Parallel to `cols`: `true` only where the column is the opaque VARBINARY and its declared
    /// Postgres type has an `=` that is identity ([`opaque_identity`]), as `bytea` and `uuid` do and
    /// `double precision` and `jsonb` do not; its type in `cols` is then [`IDENTITY_OPAQUE`]. Emitted
    /// in the schema for `sqleq-solver`, which then reads `=` on the column as identity.
    ///
    /// Direction matters for soundness, as for [`Table::nullable`]: a false `true` licenses
    /// substituting values that `=` calls equal and a cast tells apart, while a false `false`
    /// merely costs proofs. So it is `false` for a catalog built without DDL to read.
    pub opaque_identity: Vec<bool>,
    /// Column sets the DDL declares unique: every `PRIMARY KEY` and `UNIQUE` constraint, and every
    /// `CREATE UNIQUE INDEX` over the whole table, that holds at every statement (see
    /// [`enforced_per_statement`]). A `DEFERRABLE` one does not, so it is not here.
    pub keys: Vec<Vec<usize>>,
    /// The columns of the table's `PRIMARY KEY`, when it has one that holds at every statement;
    /// empty otherwise. Of all the keys, the only one Postgres reads a functional dependence off: it
    /// accepts `SELECT id, name FROM t GROUP BY id` when `id` is the primary key, and rejects it when
    /// `id` is only `UNIQUE`, or has a unique index (`lower::key_determines`).
    pub primary_key: Vec<usize>,
    /// Whether a trigger, or a rule other than `ON SELECT`, names the table. A DML statement on it
    /// may then store other rows than it writes (a `BEFORE` trigger rewrites or skips them), write
    /// other tables (an `AFTER` trigger), or be another statement altogether (a `DO INSTEAD` rule),
    /// none of which the DML reductions model, so they refuse it (`dml::reduce`). A query only
    /// reading the table is what it says.
    ///
    /// Direction matters for soundness: a false `false` licenses a proof, so a statement that may name
    /// the table (a trigger on a bare name two schemas declare) sets it on each, and nothing clears
    /// it but the table's own `DROP`. A trigger on a table that holds rows of this one, or whose
    /// rows this one holds, sets it too ([`Elsewhere`], issue #540): a partition's, a partitioned
    /// table's, one of a table that inherits or is inherited from.
    pub has_trigger: bool,
    /// Parallel to `cols`: `true` only where the DDL proves the stored value is a function of the
    /// row as written, rather than of the row's *position* in the statement.
    ///
    /// Read by the `INSERT` reduction and by nothing else. `T := T ⊎ S` compares the rows as
    /// *written*, which is an iff only when the row as *stored* is recoverable from them: a
    /// `nextval()` default is a function of position, so
    /// `INSERT INTO t (name) VALUES ('x'),('y')` and `VALUES ('y'),('x')` are equal as source bags
    /// and leave different tables. Columns the statement names are written explicitly and so are
    /// never consulted; only an *omitted* column has to be checked.
    ///
    /// Direction matters for soundness, the opposite way round from [`Table::nullable`]. A false
    /// `false` costs a refusal; a false `true` licenses a proof. So this is `true` only for a
    /// column with no default, a literal default, or one of the statement-stable clock functions
    /// (see `column_default`), or one whose domain's default is one of those — and `false` for a
    /// catalog built without DDL to read.
    pub row_determined: Vec<bool>,
    /// Parallel to `cols`: the value an `INSERT` that omits the column stores in it, where the
    /// DDL fixes one ([`Omitted`]). [`Table::row_determined`] says only that the value is the same
    /// for every row of a statement; this says which value. Read where the two `INSERT`s of a
    /// pair list different columns, so that one writes a column the other leaves to its default,
    /// and where a `VALUES` cell is the keyword `DEFAULT` (`dml::insert_pair`).
    ///
    /// The direction that matters is [`Table::row_determined`]'s: a value given here is compared
    /// with what the other side writes, so one that is not what Postgres stores licenses a proof.
    /// Anything not read off the column's own declaration is [`Omitted::Unknown`].
    pub omitted: Vec<Omitted>,
    /// How many of `cols` the DDL declared. The rest are the system columns
    /// [`add_system_columns`] appended, and the split matters because `cols` means two things:
    ///
    /// * *width* — a system column occupies a de-Bruijn level like any other, so the offset
    ///   arithmetic, the level→binding lookup, `try_resolve` and the emitted schema must all count
    ///   `cols.len()`, or an index runs past the end of the row;
    /// * *visibility* — `SELECT *`, `t.*` and a derived table's output shape must expand to the
    ///   declared prefix only, because Postgres does not return `ctid` for a `*`.
    ///
    /// Equal to `cols.len()` on every catalog until `add_system_columns` runs.
    pub n_declared: usize,
    /// Parallel to `cols`: each column's declared collation, [`Collation::Default`] where the DDL
    /// names none. A column under a collation the IR cannot carry has the type
    /// [`COLLATED`][crate::collation::COLLATED] instead; see [`crate::collation`].
    pub collations: Vec<Collation>,
    /// The expressions of the table's `CHECK` constraints that Postgres holds every row to, as the
    /// DDL writes them. Postgres refuses a row whose `CHECK` is false, and takes one where it is
    /// NULL. Not a `CHECK` added `NOT VALID`, which rows before it may break, nor `NOT ENFORCED`,
    /// nor any on a table another inherits from, whose scans read rows a `NO INHERIT` one does not
    /// hold.
    ///
    /// Direction matters for soundness, as for [`Table::nullable`]: a `CHECK` here that Postgres does
    /// not enforce shrinks the instances a prover quantifies over. Read by the frontend only to
    /// lower each into a condition no row meets (`lib::attach_constraints`).
    pub checks: Vec<sqlparser::ast::Expr>,
    /// The table's `FOREIGN KEY` constraints that hold after every statement: not `DEFERRABLE`, not
    /// `NOT VALID`, not `NOT ENFORCED`, and only to a parent that still has a key on exactly the
    /// referenced columns (dropping that key `CASCADE`s to the reference). None on a table another
    /// inherits from, whose scans read its children's rows, which no reference holds.
    pub references: Vec<Reference>,
    /// What the DDL says of the table's rows, kept here or not ([`Stated`]).
    pub stated: Stated,
    /// What the DDL shows of the `ctid` of the table's rows ([`Ctid`]).
    pub ctid: Ctid,
}

/// What the DDL shows of `ctid`, the place Postgres keeps a row of a table at: a block of the
/// table's heap and a place in the block. Read where a pair names the column
/// ([`add_system_columns`]), and by nothing else.
///
/// Direction matters for soundness, as for [`Table::nullable`]: each variant says more than the
/// one before it, and saying more than Postgres holds licenses a proof. So it is
/// [`Ctid::Unknown`] wherever no `CREATE TABLE` with the table's columns was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ctid {
    /// Nothing. The relation may be a view, which has no such system column and may have a
    /// column of that name and of any type; or it holds the rows of an array, which have none.
    #[default]
    Unknown,
    /// The DDL creates the table with the columns it lists, so its `ctid` is the system column:
    /// a `tid`, whose `=` is identity ([`opaque_identity`]), and never NULL. No user column can
    /// take the name (`column name "ctid" conflicts with a system column name`).
    ///
    /// Two rows of one scan may still share a `ctid`: a scan of a partitioned table reads each
    /// partition's heap, and one of a table another inherits from reads that table's heap too,
    /// and a place in one heap is a place in the other. Checked on Postgres 17 and 18:
    ///
    /// ```sql
    /// CREATE TABLE p (id int, a int) PARTITION BY LIST (a);
    /// CREATE TABLE p1 PARTITION OF p FOR VALUES IN (1);
    /// CREATE TABLE p2 PARTITION OF p FOR VALUES IN (2);
    /// INSERT INTO p VALUES (10, 1), (20, 2);            -- both rows at (0,1)
    /// DELETE FROM p WHERE a = 1;                                          -- deletes one row
    /// DELETE FROM p WHERE ctid IN (SELECT ctid FROM p WHERE a = 1);       -- deletes both
    /// ```
    Tid,
    /// And a scan of the table reads one heap: the DDL shows it neither partitioned nor a table
    /// another inherits from, by the reading that keeps a table its declared keys
    /// (`Building::finish`). A visible row has one place in its heap and no two share one, so
    /// `ctid` is a key of the table, as a `PRIMARY KEY` is.
    ///
    /// What makes it one a prover may read is that every scan of a statement reads the rows as
    /// they were before it: the subqueries of a `DELETE` or an `UPDATE`, a `WITH` binding and
    /// the `FROM` list all see the row the statement is about at the place it had. The one read
    /// that sees the row after it is written is `RETURNING`, and `dml::stamped` refuses a
    /// `ctid` there.
    Key,
}

/// What a `UNIQUE NULLS NOT DISTINCT` holds a table to beyond the plain `UNIQUE` it is read as.
const NULLS_NOT_DISTINCT: &str = "a UNIQUE NULLS NOT DISTINCT, which takes two NULLs for one value";

/// What the DDL says of a table's rows, counted where each statement is read, whether or not the
/// reader keeps it as a premise (#462). [`Table::checks`], [`Table::references`] and
/// [`Table::keys`] hold only what holds at every statement and is of a shape a prover can read: a
/// `DEFERRABLE` key is in none of them, nor is anything after a statement the reader does not follow.
/// The engine holds a database to all of it all the same, so a database made of rows that a
/// counted constraint was not asked of may be one the engine refuses. What is counted and not
/// carried is what a plan says it lacks (`lib::attach_constraints`, `ir::Schema::left_out`).
///
/// Direction matters, the other way round from [`Table::nullable`]: counting a constraint the
/// engine does not enforce costs a model its claim, and missing one lets a model claim a
/// database the engine refuses. So it counts whatever may be enforced. Not `NOT ENFORCED`, which
/// is not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stated {
    /// The `CHECK`s the engine holds every row to, `NOT VALID` ones included: a database loaded
    /// anew holds no row from before one.
    pub checks: usize,
    /// The `FOREIGN KEY`s, `DEFERRABLE` and `NOT VALID` ones included.
    pub references: usize,
    /// The column sets of every `PRIMARY KEY`, `UNIQUE` and unique index over the whole table and
    /// over plain columns, a `DEFERRABLE` one included.
    pub unique: Vec<Vec<usize>>,
    /// Everything else that holds the rows to something, in words, with the fewest rows of the
    /// table that can break it: a unique index over part of the table or over an expression (2),
    /// a column of a domain with a constraint, a generated column, a trigger (1).
    pub other: Vec<(String, u64)>,
    /// The generated columns the DDL shows, each with the columns its expression names
    /// ([`generated_from`]). Postgres computes one anew from the row whenever the row is written,
    /// so a value an `UPDATE` or an `INSERT` stores in a column named here is read again
    /// ([`Table::generated_reading`]).
    pub generated: Vec<(usize, Vec<usize>)>,
    /// Whether a row of the table may have a generated column this DDL does not show: one of a
    /// table that inherits from it, which may add columns of its own, or of a partition, which may
    /// give a generated column of the partitioned table an expression of its own.
    pub generated_unseen: bool,
    /// The columns whose change a foreign key follows into another table: the ones a
    /// `FOREIGN KEY … ON UPDATE CASCADE`, `SET NULL` or `SET DEFAULT` references ([`Elsewhere`]).
    /// Postgres takes such a key to have changed when its bytes have, so an `UPDATE` that stores
    /// `2.00` over `2.0` writes the other table's rows, and that table is not compared
    /// ([`Table::followed_on_update`]).
    pub followed: Vec<usize>,
    /// Whether a row of the table is put in a partition by more than the values of its columns:
    /// the table is partitioned, and a partition key of the DDL is an expression, which may print
    /// a column as `(n::text)` does ([`Elsewhere`], [`Table::routed_reading`]).
    pub routed: bool,
    /// Whether the table is partitioned: each of its rows is one of a partition, and it holds none
    /// of its own, so `ONLY` of it reads no row (`read_inheritance_markers` in the crate root).
    pub partitioned: bool,
    /// Whether a foreign key with an action may tie the table's rows to another table's: the
    /// table, or one that holds rows of it, is at either end of a `FOREIGN KEY` that says
    /// `CASCADE`, `SET NULL` or `SET DEFAULT`, `ON DELETE` or `ON UPDATE` ([`Elsewhere`]). A write
    /// to the referenced table then writes the referring one's rows. Read where one statement
    /// writes two tables (`dml`, "Several statements that write").
    pub acted: bool,
}

/// A `FOREIGN KEY`: a row of the table whose `cols` are all non-NULL has, in the table at index
/// `table` of the catalog, a row whose `to` columns hold the same values (`MATCH SIMPLE`, the
/// default; `MATCH FULL` holds a row to more, so this holds of it too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub cols: Vec<usize>,
    pub table: usize,
    pub to: Vec<usize>,
}

/// What an `INSERT` that omits a column stores in it ([`Table::omitted`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Omitted {
    /// NULL: the column has no default of its own, and its type is no domain that could give it
    /// one.
    Null,
    /// The column's own default, where the same expression written out in the row stores the same
    /// value (`stated_default`): a number, a boolean or NULL, a string read as a type whose input
    /// reads nothing but the string, or a clock function. Postgres stores either through the
    /// assignment cast to the column's type.
    Value(Box<Expr>),
    /// Not known here: a default that is not the same for every row (a sequence, a generator), one
    /// Postgres read when the DDL ran (`'now'` for a timestamp column is the time the table was
    /// made), an identity or a generated column, a domain's default, or a catalog built without
    /// DDL.
    Unknown,
}

impl Table {
    /// The generated column that reads column `k` of a row once the row is written, in words for a
    /// refusal, or `None` where the DDL shows none ([`Stated::generated`]) and none may be hidden
    /// ([`Stated::generated_unseen`]).
    ///
    /// Read where an `UPDATE` or an `INSERT` stores a value of a type whose `=` is not identity
    /// (`dml::refuse_observed_stores`): the stored rows are compared by `=`, and a generated column
    /// such as `n::text` is not a function of what `=` compares. Direction matters: a column
    /// missed here is one whose `2.0` and `2.00` a proof calls one row while the table prints two.
    pub fn generated_reading(&self, k: usize) -> Option<String> {
        if let Some((g, _)) = self.stated.generated.iter().find(|(_, from)| from.contains(&k)) {
            return Some(format!("the generated column {}", self.cols[*g].0));
        }
        self.stated
            .generated_unseen
            .then(|| "a generated column of a table that inherits from this one, or of a partition of it,".to_string())
    }

    /// Whether a foreign key follows column `k` into another table when an `UPDATE` stores a new
    /// value in it ([`Stated::followed`]). Read with [`Table::generated_reading`], and for the
    /// same reason: what the other table then holds depends on the value as it is spelled, and
    /// that table is not compared.
    pub fn followed_on_update(&self, k: usize) -> bool {
        self.stated.followed.contains(&k)
    }

    /// The partition key that reads a row once it is written, in words for a refusal, or `None`
    /// where the rows go to their partitions by the values of plain columns, or to none
    /// ([`Stated::routed`]). Read with [`Table::generated_reading`]: a key such as `(n::text)`
    /// puts `2.0` and `2.00` in two partitions, and the rows are compared as the one table's.
    pub fn routed_reading(&self) -> Option<String> {
        self.stated
            .routed
            .then(|| "a partition key that is an expression, of the table or of a partition of it,".to_string())
    }

    /// The keys a prover may be told about: those whose every column is `NOT NULL`.
    ///
    /// A key tells a prover that two rows agreeing on its columns are the same row. Postgres allows
    /// any number of rows whose `UNIQUE` columns hold a NULL, so a key with a nullable column is a
    /// premise Postgres does not grant: with a nullable unique `u`, `SELECT u` would be
    /// `SELECT DISTINCT u`, and on two NULL rows it is not. Such a key is dropped, not weakened, which
    /// costs only proofs. A `PRIMARY KEY`'s columns are `NOT NULL` by definition, so it always stays.
    pub fn not_null_keys(&self) -> impl Iterator<Item = &Vec<usize>> {
        self.keys
            .iter()
            .filter(|k| !k.is_empty() && k.iter().all(|&i| !self.nullable.get(i).copied().unwrap_or(true)))
    }
}

/// All tables declared by the input's `CREATE TABLE`s, in declaration order (the scan index).
#[derive(Clone)]
pub struct Catalog {
    pub tables: Vec<Table>,
    /// The relations the DDL creates whose columns are not read: views, a table created without a
    /// column list, and a table a later statement changed past what the reader follows. Each is
    /// named by its path, as a table is: every part, qualifier included, folded as Postgres folds an
    /// identifier.
    ///
    /// A query over one is refused, and the name still takes its place in resolving a reference, so
    /// that `FROM t` with a view `t` and a table `s.t` is not read as `s.t`.
    pub unread: Vec<Vec<String>>,
    /// The row types the DDL declares (`RowTypes`): what a cast's target is asked against.
    pub row_types: RowTypes,
    /// Why the DDL is not read at all, if it is not: its first statement that drops, renames or
    /// moves something, or runs code (`unsupported_ddl`). The tables are still what `build` made
    /// of the DDL, for a caller that only reports on it; a pair over such a catalog is refused
    /// ([`Catalog::check_supported`]).
    pub unsupported: Option<String>,
    /// The qualified names the DDL itself gave a table it declared bare: `["s", "t"]` where it
    /// creates `t` and then indexes, alters or references `s.t`. Such a DDL runs only where a bare
    /// name lands in `s`, and there a query's bare `t` is `s.t` too, so a pair that reads `t` on one
    /// side and `s.t` on the other reads one table ([`Catalog::also_named`]). Each path is folded
    /// as a table's is. Empty for a catalog built without DDL to read, and for a DDL that sets a
    /// search path anywhere.
    pub also: Vec<Vec<String>>,
    /// The functions the DDL creates or alters that no call of is read as a function of its
    /// arguments ([`UnreadFunction`]). Empty for a catalog built without DDL to read.
    pub unread_functions: Vec<UnreadFunction>,
}

/// A function the DDL creates or alters that a call of is not read as a function of its
/// arguments, which is how a call of any function the frontend does not know is read.
///
/// PostgreSQL reads a function by its declaration, and the DDL holds it. A `CREATE FUNCTION` that
/// says neither `IMMUTABLE` nor `STABLE` creates a volatile function: two calls of it with the
/// same arguments need not agree, and in a statement that writes it sees the rows written so
/// far. One that `RETURNS SETOF` or `RETURNS TABLE` returns a row for each value, in a select
/// list too. An aggregate returns one value for many rows. A plan that reads any of them as a
/// function of its arguments states another query (#591):
///
/// ```sql
/// CREATE FUNCTION r() RETURNS double precision LANGUAGE sql AS 'SELECT random()';
/// SELECT r() = r() FROM t;      -- false, of almost every row
/// SELECT true FROM t;
/// ```
///
/// So a call of one is refused, by its name. The name is the last part of the function's, kept
/// as written and compared without the case and without the schema or the arguments
/// (`lower::declared_unread`): one `f` among overloaded ones that is such a function makes every
/// `f` one. That can only refuse more.
///
/// A function is on the list when a statement of the DDL, one a `ROLLBACK` undid included,
///
/// * creates it and does not say `IMMUTABLE` or `STABLE`, or says that it returns a set;
/// * creates it as an aggregate;
/// * alters it, which may change either;
/// * creates it and is not read by the frontend's parser, so that nothing says which it is.
///
/// A function the DDL creates `IMMUTABLE` or `STABLE`, returning one value, is a function of its
/// arguments within a statement, and is read as one: PostgreSQL itself takes the declaration at
/// its word. A function no statement of the DDL creates stays a name like any other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadFunction {
    /// The last part of the function's name, as the DDL writes it.
    pub name: String,
    /// What the DDL does to it, as the refusal of a call says it: `creates as an aggregate`.
    pub why: &'static str,
}

/// The functions `ddl` creates or alters that no call of is read as a function of its arguments
/// ([`UnreadFunction`]), and whether it has such a statement whose function's name is not
/// readable: then no call can be told from a call of it.
fn unread_functions(ddl: &[Ddl]) -> (Vec<UnreadFunction>, bool) {
    use crate::rejected_ddl::FunctionDdl;
    use sqlparser::ast::{DataType, FunctionBehavior, FunctionReturnType};
    const VOLATILE: &str = "creates as a volatile function (it says neither IMMUTABLE nor STABLE)";
    const SET: &str = "creates as a function that returns a set of rows";
    // A statement read by its words: the function it names, or `Err` where the name is not readable.
    let by_text = |sql: &str, parsed: bool| {
        let (kind, name) = crate::rejected_ddl::function(sql)?;
        let why = match kind {
            FunctionDdl::Create if parsed => "creates in a statement that is not looked into",
            FunctionDdl::Create => "creates in a statement the frontend's parser does not read",
            FunctionDdl::CreateAggregate => "creates as an aggregate",
            FunctionDdl::Alter => "alters",
        };
        Some(name.map(|name| UnreadFunction { name, why }).ok_or(()))
    };
    let (mut found, mut unnamed) = (Vec::new(), false);
    for d in ddl {
        let read = match d {
            Ddl::Parsed(Statement::CreateFunction(f)) => {
                let set = matches!(
                    &f.return_type,
                    Some(FunctionReturnType::SetOf(_) | FunctionReturnType::DataType(DataType::Table(_)))
                );
                let fixed = matches!(f.behavior, Some(FunctionBehavior::Immutable | FunctionBehavior::Stable));
                let why = match (set, fixed) {
                    (true, _) => SET,
                    (false, false) => VOLATILE,
                    (false, true) => continue,
                };
                let name = f.name.0.last().and_then(|p| p.as_ident());
                Some(name.map(|id| UnreadFunction { name: id.value.clone(), why }).ok_or(()))
            }
            // What a DDL is mostly made of, and a pair file's own two statements: none of them
            // is a statement about a function, and their text is not rendered to ask.
            Ddl::Parsed(
                Statement::CreateTable(_)
                | Statement::CreateIndex(_)
                | Statement::CreateView(_)
                | Statement::AlterTable(_)
                | Statement::Query(_)
                | Statement::Insert(_)
                | Statement::Update { .. }
                | Statement::Delete(_),
            ) => None,
            Ddl::Parsed(other) => by_text(&other.to_string(), true),
            Ddl::Rejected(sql) => by_text(sql, false),
        };
        match read {
            Some(Ok(function)) => found.push(function),
            Some(Err(())) => unnamed = true,
            None => {}
        }
    }
    (found, unnamed)
}

/// A function declared by the `declare ... function` DSL: its return type, and whether it is an
/// aggregate (`declare aggregate function`) rather than a per-row scalar.
#[derive(Clone, Debug)]
pub struct FnDecl {
    pub ret: String,
    pub aggregate: bool,
}

impl Catalog {
    /// Index of the table a path names: the one whose path is the same, part by part.
    ///
    /// A path is a name's parts, each folded as Postgres folds an identifier: an unquoted part to
    /// lower case, a quoted one as written (`rel_path`). So `["S", "t"]`, which `"S".t` names, does
    /// not find `s.t`, and `["T"]` does not find `t`: Postgres reads another relation by each.
    pub fn find(&self, path: &[String]) -> Option<usize> {
        self.tables.iter().position(|t| t.path == path)
    }

    /// Declare a table no DDL declares, for rows that are an array's (`unnest::rows`): a column
    /// `ordinality`, a `bigint` that is the table's key, and one column of each of `types`, in
    /// order. `name` is an identifier that needs no quotes. The columns' names are returned,
    /// `ordinality` first. Declaring a name again with the same `untied` is the table it already
    /// is; with another it is an error, since two relations would then be one table.
    ///
    /// Each type is read as a `CREATE TABLE` reads a column's, so the table is typed as one the
    /// DDL declares with those columns would be. It is for a type Postgres predefines, written
    /// so that it is that type whatever the DDL declares: this reads no domain of the DDL.
    ///
    /// `untied` goes with the table as something the plan does not hold its rows to, however few
    /// they are ([`Stated::other`]): a model that reads the table is then a candidate.
    pub(crate) fn declare_rows(
        &mut self,
        name: &str,
        types: &[String],
        untied: &str,
    ) -> std::result::Result<Vec<String>, String> {
        let columns = Self::rows_columns(types.len());
        if self.find(&[name.to_string()]).is_some() {
            return match self.declared_rows(name, untied) == Some(types.len()) {
                true => Ok(columns),
                false => Err(format!("{name} is already another table")),
            };
        }
        let declared: Vec<String> = columns[1..].iter().zip(types).map(|(c, t)| format!("{c} {t}")).collect();
        let text = format!("CREATE TABLE {name} ({} BIGINT PRIMARY KEY, {})", columns[0], declared.join(", "));
        let parsed = crate::parse::sql(&crate::DIALECT, &text).map_err(|e| e.to_string())?;
        let mut made = scan_ddl(&parsed);
        let (Some(mut table), true) = (made.tables.pop(), made.tables.is_empty()) else {
            return Err(format!("no one table of {text}"));
        };
        if table.path != [name] || table.cols.len() != columns.len() {
            return Err(format!("not the table of {text}"));
        }
        table.stated.other.push((untied.to_string(), 0));
        // No heap holds an array's rows: Postgres finds no `ctid` on a function's.
        table.ctid = Ctid::Unknown;
        self.tables.push(table);
        Ok(columns)
    }

    /// The names of the columns of a table [`Catalog::declare_rows`] declares for `arrays` arrays:
    /// the position, then each array's elements.
    pub(crate) fn rows_columns(arrays: usize) -> Vec<String> {
        std::iter::once("ordinality".to_string()).chain((1..=arrays).map(|j| format!("__sqleq_e{j}"))).collect()
    }

    /// How many arrays the table `name` holds the rows of, where [`Catalog::declare_rows`] has
    /// declared it with this `untied`; `None` where it has not.
    pub(crate) fn declared_rows(&self, name: &str, untied: &str) -> Option<usize> {
        let t = &self.tables[self.find(&[name.to_string()])?];
        t.stated.other.iter().any(|(what, _)| what == untied).then(|| t.cols.len().saturating_sub(1))
    }

    pub fn find_name(&self, name: &ObjectName) -> Option<usize> {
        rel_path(name).and_then(|p| self.find(&p))
    }

    /// Whether the DDL creates a relation of the name a reference spells, its columns read or not,
    /// compared as [`Catalog::find`] compares.
    pub fn declares(&self, name: &ObjectName) -> bool {
        rel_path(name).is_some_and(|p| self.paths().any(|q| q == p.as_slice()))
    }

    /// Every relation's path: the tables', at their index, then the unread ones'.
    fn paths(&self) -> impl Iterator<Item = &[String]> + Clone {
        self.tables.iter().map(|t| t.path.as_slice()).chain(self.unread.iter().map(Vec::as_slice))
    }

    /// The table a reference names: the one declared under that path, else the one its last part
    /// names as a bare name ([`Catalog::resolve_bare`]). Nothing if that is a relation whose columns
    /// are not read, or for a name with a part that is not an identifier.
    pub fn resolve(&self, name: &ObjectName) -> Option<usize> {
        resolve(self.paths(), &rel_path(name)?).filter(|&i| i < self.tables.len())
    }

    /// The table a bare name names, given folded as Postgres folds it (`dml::fold_ident`): the one
    /// declared bare, else `public`'s, else the one table of that name declared under any schema.
    /// The last step takes the input's DDL as the tables its queries read, which assumes the
    /// session's search path finds that table. Two schemas declaring the name, and no bare or
    /// `public` table of it, resolve to nothing, and so does a name whose relation's columns are not
    /// read. Every comparison is of whole folded parts, so `"T"` finds no `t`, the schema `"PUBLIC"`
    /// is not `public`, and a one-part `"s.t"` is no table named `t`.
    pub fn resolve_bare(&self, bare: &str) -> Option<usize> {
        resolve_bare(self.paths(), bare).filter(|&i| i < self.tables.len())
    }

    /// Whether the DDL says a reference `qualifier.bare` and a reference `bare` are one table: it
    /// declares that table bare, declares no other relation of the name (a table in another
    /// schema, a view), and itself names the table through that qualifier and no other
    /// ([`Catalog::also`]). `bare` and `qualifier` are folded as Postgres folds an identifier.
    ///
    /// Direction matters for soundness. Reading two tables as one would prove a pair over two
    /// tables equivalent. So the DDL's own statement is required: a qualifier only the queries
    /// write is not enough, since nothing says which schema a bare name lands in.
    pub fn also_named(&self, bare: &str, qualifier: &[String]) -> bool {
        let mut of_name = self.paths().filter(|p| p.last().is_some_and(|l| l == bare));
        let (Some(only), None) = (of_name.next(), of_name.next()) else { return false };
        // A DDL that names its `t` through two schemas runs nowhere, and says nothing.
        let mut given = self.also.iter().filter_map(|a| a.split_last()).filter(|(l, _)| *l == bare);
        let (Some((_, given)), None) = (given.next(), given.next()) else { return false };
        only.len() == 1 && self.find(only).is_some() && given == qualifier
    }

    /// Refuse a catalog in which two tables, or two columns of one table, have names that differ
    /// only in case.
    ///
    /// Tables are found by their paths, which keep a quoted part's case, so `"T"` and `t` are two
    /// tables here as in Postgres. They are refused all the same, compared by their lower-cased
    /// labels (`Table::name`), because the label is what the IR names a table by, and a backend
    /// that keys tables by it, or compares it up to case, would read the two as one. The label joins
    /// the parts with `.`, so a one-part `"s.t"` and `s.t` are refused the same way.
    ///
    /// A column keeps a quoted name's case, and name resolution and type inference both tell `"S"`
    /// from `s`. Two columns of one table that differ only in case are refused all the same: that
    /// is no longer what keeps them apart, and lifting it is a completeness change of its own, as
    /// lifting the tables' check is.
    ///
    /// A catalog synthesized by type inference is not checked here: type inference refuses a pair
    /// that names two tables up to case, under both inferred catalogs (`infer::infer`), and a
    /// synthesized table may hold two such columns, since the pair's own references, compared
    /// exactly, are what named them.
    pub fn check_case_collisions(&self) -> Result<()> {
        let mut tables = std::collections::HashSet::new();
        for t in &self.tables {
            if !tables.insert(t.name.as_str()) {
                return Err(unsupported(format!("two tables named {} up to case", t.name)));
            }
            let mut cols = std::collections::HashSet::new();
            if let Some((c, _)) = t.cols.iter().find(|(c, _)| !cols.insert(c.to_lowercase())) {
                return Err(unsupported(format!("two columns of {} named {c} up to case", t.name)));
            }
        }
        Ok(())
    }

    /// Refuse a pair over a DDL that is not read ([`Catalog::unsupported`]), whichever tables the
    /// pair reads: what such a statement did to the others is not followed either.
    pub fn check_supported(&self) -> Result<()> {
        match &self.unsupported {
            Some(why) => Err(unsupported(why.clone())),
            None => Ok(()),
        }
    }
}

/// [`Catalog::resolve`] over relations' `paths`: the position of the one `path` names.
fn resolve<'a>(paths: impl Iterator<Item = &'a [String]> + Clone, path: &[String]) -> Option<usize> {
    match paths.clone().position(|p| p == path) {
        Some(i) => Some(i),
        None => resolve_bare(paths, path.last()?),
    }
}

/// [`Catalog::resolve_bare`] over relations' `paths`.
fn resolve_bare<'a>(paths: impl Iterator<Item = &'a [String]> + Clone, bare: &str) -> Option<usize> {
    let exact = |want: &[&str]| paths.clone().position(|p| p.iter().map(String::as_str).eq(want.iter().copied()));
    exact(&[bare]).or_else(|| exact(&["public", bare])).or_else(|| {
        let mut named =
            paths.clone().enumerate().filter(|(_, p)| p.len() > 1 && p.last().is_some_and(|l| l == bare));
        match (named.next(), named.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    })
}

/// A relation's name as Postgres identifies it: each part folded as Postgres folds an identifier,
/// an unquoted part to lower case and a quoted one as written (`dml::fold_ident`). So `"S".t` is
/// `["S", "t"]` and `S.t` is `["s", "t"]`.
///
/// Kept as parts, never joined, so that the one-part `"s.t"` and the two-part `s.t` stay two names.
/// `None` for a name with a part that is not an identifier (a dialect's identifier-generating
/// function), whose spelling, and so whose folding, is not read.
pub fn rel_path(n: &ObjectName) -> Option<Vec<String>> {
    n.0.iter().map(|p| p.as_ident().map(crate::dml::fold_ident)).collect()
}

/// A path's label ([`Table::name`]): its parts joined by `.` and lower-cased.
pub fn label(path: &[String]) -> String {
    path.join(".").to_lowercase()
}

/// A path as a message shows it: each part spelled so that it folds back to itself, quoted unless it
/// is already lower case, so `"S".t` and a declared `"T"` read as what they are. A path of lower-case
/// parts shows as its label.
pub fn display_path(path: &[String]) -> String {
    path.iter().map(|p| crate::dml::spelled(p).to_string()).collect::<Vec<_>>().join(".")
}

/// A reference's name as a message shows it: its path ([`display_path`]), or its dotted spelling
/// ([`obj_name`]) when a part is not an identifier.
pub fn display_name(n: &ObjectName) -> String {
    rel_path(n).map_or_else(|| obj_name(n), |p| display_path(&p))
}

/// Render a (possibly qualified) object name as a dotted string.
pub fn obj_name(n: &ObjectName) -> String {
    n.0.iter()
        .filter_map(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The columns of a key over `parts`, by their index in `cols`: every part a plain column of the
/// table, with no operator class and no `COLLATE`. Anything else is no key at all.
///
/// Not a key over the parts that are plain columns: a unique index on `(a, lower(b))` says nothing
/// about `a` alone, and one on `(s text_pattern_ops)` compares `s` by another `=` than the column's.
/// A `COLLATE` is an expression (`Expr::Collate`) here, so it is no plain column either, and a
/// sort order or a `NULLS FIRST` changes no `=`.
fn key_columns(parts: &[IndexColumn], cols: &[(String, String)]) -> Option<Vec<usize>> {
    if parts.is_empty() {
        return None;
    }
    parts
        .iter()
        .map(|ic| {
            let name = match &ic.column.expr {
                Expr::Identifier(id) if ic.operator_class.is_none() => crate::dml::fold_ident(id),
                Expr::CompoundIdentifier(p) if ic.operator_class.is_none() => crate::dml::fold_ident(p.last()?),
                _ => return None,
            };
            cols.iter().position(|(c, _)| *c == name)
        })
        .collect()
}

/// The columns of an index whose every part is a column, with or without an operator class or a
/// collation: the indexes Postgres may tie a foreign key to. `None` for one with an expression.
fn index_columns(parts: &[IndexColumn], cols: &[(String, String)]) -> Option<Vec<usize>> {
    if parts.is_empty() {
        return None;
    }
    parts
        .iter()
        .map(|ic| {
            let mut e = &ic.column.expr;
            if let Expr::Collate { expr, .. } = e {
                e = expr;
            }
            let name = match e {
                Expr::Identifier(id) => crate::dml::fold_ident(id),
                Expr::CompoundIdentifier(p) => crate::dml::fold_ident(p.last()?),
                _ => return None,
            };
            cols.iter().position(|(c, _)| *c == name)
        })
        .collect()
}

/// Whether a `PRIMARY KEY` or `UNIQUE` constraint with these characteristics holds after every
/// statement, which is what a key told to a prover claims: no state a query can observe has two
/// rows agreeing on it.
///
/// Only the default, `NOT DEFERRABLE`, does. A `DEFERRABLE` constraint is checked when the
/// transaction commits if it is `INITIALLY DEFERRED` (which implies `DEFERRABLE`), or once a
/// transaction runs `SET CONSTRAINTS ... DEFERRED` if it is `INITIALLY IMMEDIATE`; until then a
/// query sees the duplicates. `NOT ENFORCED` is not accepted on a key by Postgres, and a constraint
/// that says it is not enforced is no premise either. The `NOT NULL` a `PRIMARY KEY` implies is a
/// separate constraint, enforced at once whatever the key's deferrability, so it is kept.
///
/// `sqleq-lean` reads keys with the same test (through `internals`): Postgres never takes a
/// deferrable constraint as an `ON CONFLICT` arbiter, so its witness model must not either.
pub fn enforced_per_statement(c: Option<&ConstraintCharacteristics>) -> bool {
    c.is_none_or(|c| {
        c.deferrable != Some(true)
            && c.initially != Some(DeferrableInitial::Deferred)
            && c.enforced != Some(false)
    })
}

/// Parse a `declare scalar|aggregate function NAME(args) returns TYPE;` DSL line into
/// `(uppercased name, declaration)`.
///
/// The keywords are found in an ASCII-lowercased copy of the line, which has the line's byte offsets,
/// so an offset found in one slices the other. A full Unicode lowercasing does not: `İ` grows from two
/// bytes to three and the Kelvin sign shrinks from three to one, and every offset after one of them
/// would land in the wrong place, or inside a character. The keywords are ASCII, as SQL's are.
pub fn parse_declare(line: &str) -> Option<(String, FnDecl)> {
    let low = line.to_ascii_lowercase();
    let fn_kw = low.find("function")?;
    let after_fn = fn_kw + "function".len();
    let rest = &line[after_fn..];
    let name: String =
        rest.trim_start().chars().take_while(|c| *c != '(' && !c.is_whitespace()).collect();
    // The last `returns` standing as a word: one inside the name, an argument or the type is not
    // the keyword.
    let word = |i: usize| {
        let before = low[..i].chars().next_back().is_some_and(|c| c.is_whitespace() || c == ')');
        let after = low[i + "returns".len()..].chars().next().is_some_and(char::is_whitespace);
        before && after
    };
    let ret_kw = low[after_fn..]
        .match_indices("returns")
        .map(|(i, _)| i + after_fn)
        .filter(|&i| word(i))
        .last()?
        + "returns".len();
    let ret: String = line[ret_kw..].trim().trim_end_matches(';').trim().to_uppercase();
    if name.is_empty() || ret.is_empty() {
        return None;
    }
    // `declare aggregate function ...` vs `declare scalar function ...`. The distinction is
    // load-bearing: an aggregate lowered as a scalar becomes a per-row function over the input,
    // which silently changes the row count.
    let aggregate = low[..fn_kw].contains("aggregate");
    let ret = crate::types::normalize_type_name(&ret);
    Some((name.to_uppercase(), FnDecl { ret, aggregate }))
}

/// The domains a DDL creates (`CREATE DOMAIN d AS numeric`), each by the name a column's type spells
/// it with, as the type it is over; `None` for a name read as no domain.
///
/// A domain's `=`, its operators and its casts are its base type's: Postgres resolves an operator over
/// a domain value as over the base type, so a domain over `numeric` is a `numeric` to every operation,
/// `2.0 = 2.00` and `CAST(x AS TEXT)` included. So both readers of a `CREATE TABLE` type a column of
/// one as its base type ([`Domains::resolve`]). What a domain adds, a `CHECK` or a `NOT NULL`, only
/// narrows the values the column holds, and reading the column as the base type quantifies over more
/// instances than Postgres has, which costs proofs and never makes one.
///
/// Not read as a domain, so that a column of it keeps the domain's name, a type the frontend does not
/// know: a name created twice, a domain with a `COLLATE` (under which its `=` need not be its base
/// type's), a name Postgres predefines a type under ([`PG_CATALOG_TYPES`]), which it resolves to
/// `pg_catalog`'s type first, and a name something else of the DDL makes a type under
/// ([`Domains::resolve`]).
///
/// A domain's `DEFAULT` is what a column of it with no default of its own stores when an `INSERT`
/// omits it, so a `nextval()` there is the `INSERT` reduction's business as much as a column's
/// ([`Table::row_determined`]). That is read off every creation of the name, any of whose defaults,
/// or its base's, may be the one a column takes ([`Domains::volatile_default`]).
pub struct Domains {
    bases: HashMap<String, Option<DataType>>,
    /// Every creation of each name: the type it is over, and whether it has a default that is not
    /// the same for every row of a statement.
    creations: HashMap<String, Vec<(DataType, bool)>>,
    /// Names a statement the reader could not parse may have given another default (`ALTER DOMAIN`).
    altered: Vec<String>,
    /// Whether such a statement's name was not readable, so any domain's default may have changed.
    any_altered: bool,
    /// The names any creation of which states a constraint.
    constrained: Vec<String>,
    /// The name each domain is created under, by its key: see [`Domains::known`].
    names: HashMap<String, Vec<ObjectName>>,
    /// The keys something that is no domain the reader has makes a type under: a `CREATE TYPE`, a
    /// table or a view (whose rows are of a type of its name), a domain the parser rejects.
    others: Vec<String>,
    /// Whether a statement the parser rejected may make a type under a name that was not read.
    any_other: bool,
}

/// The types Postgres 17 predefines in `pg_catalog`, but arrays: the names a domain of the same name
/// does not shadow ([`Domains`]).
pub(crate) const PG_CATALOG_TYPES: [&str; 80] = [
    "aclitem", "bit", "bool", "box", "bpchar", "bytea", "char", "cid", "cidr", "circle", "date", "datemultirange",
    "daterange", "float4", "float8", "gtsvector", "inet", "int2", "int4", "int4multirange", "int4range", "int8",
    "int8multirange", "int8range", "interval", "json", "jsonb", "jsonpath", "line", "lseg", "macaddr", "macaddr8",
    "money", "name", "numeric", "nummultirange", "numrange", "oid", "path", "pg_brin_bloom_summary",
    "pg_brin_minmax_multi_summary", "pg_dependencies", "pg_lsn", "pg_mcv_list", "pg_ndistinct", "pg_node_tree",
    "pg_snapshot", "point", "polygon", "refcursor", "regclass", "regcollation", "regconfig", "regdictionary",
    "regnamespace", "regoper", "regoperator", "regproc", "regprocedure", "regrole", "regtype", "text", "tid", "time",
    "timestamp", "timestamptz", "timetz", "tsmultirange", "tsquery", "tsrange", "tstzmultirange", "tstzrange",
    "tsvector", "txid_snapshot", "uuid", "varbit", "varchar", "xid", "xid8", "xml",
];

/// The domains of `information_schema` (Postgres 17 and 18): each over a scalar, where every other
/// type of that schema is a view's or a table's row type.
const INFORMATION_SCHEMA_DOMAINS: [&str; 5] =
    ["cardinal_number", "character_data", "sql_identifier", "time_stamp", "yes_or_no"];

/// The key a type's name is looked up under: its last part, lower-cased, as a table's is.
fn domain_key(name: &ObjectName) -> String {
    obj_name(name).rsplit('.').next().unwrap_or_default().to_lowercase()
}

/// The row types a DDL declares, each by the key a column's type or a cast's target spells it with
/// ([`domain_key`]): a composite type (`CREATE TYPE pt AS (x int, y int)`), every table and view,
/// whose rows have a type of the relation's own name, and a domain over any of them, or over a
/// domain over one.
///
/// A value of one is a row, and a row's null tests are not a scalar's
/// ([`crate::types::RECORD`]). So a column declared as one, or as an array of one, is typed `RECORD`
/// where it would be an opaque value of a type the frontend does not know, and a cast to one is
/// refused (`lower::row_typed_cast`).
///
/// Read off the whole DDL, as the domains are, and on the side that refuses more: a name two
/// schemas declare, one of them as a row type, is one, and so is a domain any creation of which
/// is over one. That holds for a domain [`Domains::resolve`] does not follow to its base, which
/// keeps the domain's name: one created twice, or under a name Postgres predefines a type under.
/// A `CREATE TYPE` the parser rejected is read off its words, `CREATE TYPE name AS (`, and a
/// `CREATE DOMAIN` it rejected (as it does one with `NOT NULL`) is over a row type where its text
/// names one.
///
/// A name Postgres predefines a type under ([`PG_CATALOG_TYPES`]) is that type where it is written
/// with no schema or through `pg_catalog`, whatever the DDL declares: Postgres looks a bare name
/// up in `pg_catalog` first, so beside `CREATE TABLE point (…)` a column written `point` is still
/// the geometric type. Written through another schema (`public.point`) it is the table's row
/// type (#549), as it is to the Lean axis's reader (`lean::schema::Schema::row_type`).
#[derive(Clone, Debug, Default)]
pub struct RowTypes {
    /// The keys of the row types, a name Postgres predefines a type under among them.
    keys: Vec<String>,
    /// Whether a `CREATE DOMAIN` whose name the reader could not read names a row type: any name
    /// may then be that domain's.
    any: bool,
}

impl RowTypes {
    fn of(ddl: &[Ddl]) -> RowTypes {
        let mut rows = RowTypes::default();
        for d in ddl {
            match d {
                Ddl::Parsed(Statement::CreateType {
                    name,
                    representation: Some(UserDefinedTypeRepresentation::Composite { .. }),
                }) => rows.keys.push(domain_key(name)),
                Ddl::Parsed(Statement::CreateTable(ct)) => rows.keys.push(domain_key(&ct.name)),
                Ddl::Parsed(Statement::CreateView(v)) => rows.keys.push(domain_key(&v.name)),
                Ddl::Parsed(_) => {}
                Ddl::Rejected(sql) => {
                    rows.keys.extend(rejected_row_type(sql));
                    rows.keys.extend(crate::rejected_ddl::read(sql).into_iter().filter_map(|r| match r {
                        Rejection::Created(name) | Rejection::CreatedTemp(name) => Some(domain_key(&name)),
                        _ => None,
                    }));
                }
            }
        }
        rows.keys.retain(|k| !k.is_empty());
        // The domains over them, whatever the order of the DDL: a domain can be over a domain.
        loop {
            let before = (rows.keys.len(), rows.any);
            for d in ddl {
                match d {
                    Ddl::Parsed(Statement::CreateDomain(dom)) if rows.names(&dom.data_type) => {
                        rows.add(domain_key(&dom.name));
                    }
                    Ddl::Parsed(_) => {}
                    Ddl::Rejected(sql) => {
                        for r in crate::rejected_ddl::read(sql) {
                            match r {
                                Rejection::CreatedDomain(name) if rows.named_in(sql) => rows.add(domain_key(&name)),
                                Rejection::AnyDomain if rows.named_in(sql) => rows.any = true,
                                _ => {}
                            }
                        }
                    }
                }
            }
            if before == (rows.keys.len(), rows.any) {
                break;
            }
        }
        rows.keys.sort();
        rows.keys.dedup();
        rows
    }

    fn add(&mut self, key: String) {
        if !key.is_empty() && !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }

    /// Whether a type whose last name is `key`, lower-cased, written through `schema` (as
    /// Postgres folds it) or through none, is a row type.
    fn has(&self, key: &str, schema: Option<&str>) -> bool {
        let catalog = matches!(schema, None | Some("pg_catalog"));
        if catalog && PG_CATALOG_TYPES.contains(&key) {
            return false;
        }
        // Every relation of the system catalogs has a row type (`pg_class`): what `pg_catalog`
        // holds under a `pg_` name and predefines no type under, and all of `information_schema`
        // but its five domains.
        if catalog && key.starts_with("pg_") {
            return true;
        }
        if schema == Some("information_schema") {
            return !INFORMATION_SCHEMA_DOMAINS.contains(&key);
        }
        self.any || self.keys.iter().any(|k| k == key)
    }

    /// Whether `dt`, a column's declared type or a cast's target, is a row type or an array of one.
    pub fn names(&self, dt: &DataType) -> bool {
        match dt {
            DataType::Custom(name, modifiers) => {
                let schema = name.0.len().checked_sub(2).and_then(|i| name.0[i].as_ident()).map(crate::dml::fold_ident);
                modifiers.is_empty() && self.has(&domain_key(name), schema.as_deref())
            }
            DataType::Array(
                ArrayElemTypeDef::SquareBracket(elem, _)
                | ArrayElemTypeDef::AngleBracket(elem)
                | ArrayElemTypeDef::Parenthesis(elem),
            ) => self.names(elem),
            _ => false,
        }
    }

    /// The same for a type spelled as text, as a declared function's return type is: its last part
    /// and the schema before it, unquoted and in lower case, an array's element included.
    pub fn names_spelled(&self, spelled: &str) -> bool {
        let elem = spelled.trim().trim_end_matches("[]").trim();
        let mut parts = elem.rsplit('.').map(|p| p.trim().trim_matches('"').to_lowercase());
        let last = parts.next().unwrap_or_default();
        self.has(&last, parts.next().as_deref())
    }

    /// Whether the text of a statement the parser rejected names a row type: any of its words, a
    /// dotted name read as a type's is ([`RowTypes::names_spelled`]). A word that is no type's
    /// name and is spelled as a row type's (`VALUE` beside a table `value`) counts, which refuses
    /// more.
    fn named_in(&self, sql: &str) -> bool {
        sql.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '"')))
            .filter(|w| !w.is_empty())
            .any(|w| self.names_spelled(w))
    }
}

/// The key of the composite type a statement the parser rejected creates, read off its words:
/// `CREATE TYPE name AS (`. An enum, a range and a shell type are not row types.
fn rejected_row_type(sql: &str) -> Option<String> {
    let mut words = sql.split_whitespace();
    if !(words.next()?.eq_ignore_ascii_case("create") && words.next()?.eq_ignore_ascii_case("type")) {
        return None;
    }
    let rest = words.collect::<Vec<_>>().join(" ");
    let (name, after) = match rest.split_once(|c: char| c.is_whitespace()) {
        Some((n, a)) => (n, a.trim_start()),
        None => return None,
    };
    let body = after.strip_prefix("AS").or_else(|| after.strip_prefix("as")).or_else(|| after.strip_prefix("As"))?;
    if !body.trim_start().starts_with('(') {
        return None;
    }
    let last = name.rsplit('.').next().unwrap_or(name).trim_matches('"').to_lowercase();
    Some(last)
}

impl Domains {
    /// The domains `statements` create.
    pub fn of<'a>(statements: impl IntoIterator<Item = &'a Statement>) -> Domains {
        let mut bases: HashMap<String, Option<DataType>> = HashMap::new();
        let mut creations: HashMap<String, Vec<(DataType, bool)>> = HashMap::new();
        let mut constrained = Vec::new();
        let mut names: HashMap<String, Vec<ObjectName>> = HashMap::new();
        let mut others = Vec::new();
        for st in statements {
            let d = match st {
                Statement::CreateDomain(d) => d,
                Statement::CreateType { name, .. } => {
                    others.push(domain_key(name));
                    continue;
                }
                Statement::CreateTable(ct) => {
                    others.push(domain_key(&ct.name));
                    continue;
                }
                Statement::CreateView(v) => {
                    others.push(domain_key(&v.name));
                    continue;
                }
                _ => continue,
            };
            let key = domain_key(&d.name);
            names.entry(key.clone()).or_default().push(d.name.clone());
            let volatile = d.default.as_ref().is_some_and(|e| !stable_default(e));
            creations.entry(key.clone()).or_default().push((d.data_type.clone(), volatile));
            if !d.constraints.is_empty() {
                constrained.push(key.clone());
            }
            let usable = d.collation.is_none() && !PG_CATALOG_TYPES.contains(&key.as_str());
            let base = usable.then(|| d.data_type.clone());
            bases.entry(key).and_modify(|b| *b = None).or_insert(base);
        }
        Domains { bases, creations, altered: Vec::new(), any_altered: false, constrained, names, others, any_other: false }
    }

    /// A statement the parser rejected: what it may make a type under ([`Domains::known`]).
    /// `CREATE TYPE` and `CREATE DOMAIN` by their words, and a relation by what the reader of
    /// rejected statements says it creates (`rejected_ddl::read`), whose rows are of a type of
    /// its name.
    fn rejected(&mut self, sql: &str) {
        let mut words = sql.split_whitespace();
        if !words.next().is_some_and(|w| w.eq_ignore_ascii_case("create")) {
            return;
        }
        let kind = words.next().unwrap_or_default().to_ascii_lowercase();
        if kind == "type" || kind == "domain" {
            let name = words.next().unwrap_or_default();
            let last = name.rsplit('.').next().unwrap_or(name);
            let last = last.split('(').next().unwrap_or(last).trim_end_matches(';').trim_matches('"');
            match last.is_empty() {
                true => self.any_other = true,
                false => self.others.push(last.to_lowercase()),
            }
            return;
        }
        for r in crate::rejected_ddl::read(sql) {
            match r {
                Rejection::Created(n) | Rejection::CreatedTemp(n) => self.others.push(domain_key(&n)),
                Rejection::AnyTable => self.any_other = true,
                _ => {}
            }
        }
    }

    /// The type a column declared as `dt` holds, where that is known exactly: `dt` itself where it
    /// names no domain the reader follows, and the type a domain is over only where the name can
    /// be no other type's. `None` is a name [`Domains::resolve`] follows to a domain and that the
    /// engine may resolve to something else.
    ///
    /// [`Domains::resolve`] goes by the last part of a name, lower-cased, which is right on the
    /// side it serves: a column read as its domain's base type is refused or approximated as that
    /// type is. What a type *holds* is asserted of every row (`types::Limit`), so the name has to
    /// be the domain and nothing else (#470): `CREATE DOMAIN s1.status AS varchar(1)` beside
    /// `CREATE TYPE status AS ENUM ('active')` made a column `status` a string of one character,
    /// and `a = 'active'` was proved to return no row. So the domain is created once, under one
    /// unqualified name, the column spells it the same way after folding, and nothing else of the
    /// DDL makes a type of that name in any schema: with one type of the name in the whole DDL,
    /// the search path finds that one or none. A bare `serial` is never a domain: PostgreSQL
    /// reads it as an integer with a sequence before it looks a type up.
    pub fn known<'a>(&'a self, mut dt: &'a DataType) -> Option<&'a DataType> {
        for _ in 0..=self.bases.len() {
            let DataType::Custom(name, modifiers) = dt else { return Some(dt) };
            if crate::types::limit_of(dt).is_some() {
                return Some(dt);
            }
            let key = domain_key(name);
            let Some(Some(base)) = self.bases.get(&key).filter(|_| modifiers.is_empty()) else { return Some(dt) };
            let one = |n: &ObjectName| match n.0.as_slice() {
                [part] => part.as_ident().map(crate::dml::fold_ident),
                _ => None,
            };
            let made = match self.names.get(&key).map(Vec::as_slice) {
                Some([made]) => one(made),
                _ => None,
            };
            if made.is_none() || made != one(name) || self.any_other || self.others.contains(&key) {
                return None;
            }
            dt = base;
        }
        None
    }

    /// Whether a column declared as `dt` may be held to a constraint of a domain: one it names
    /// that states one, or that a statement the reader could not parse may have given one
    /// (`ALTER DOMAIN`, and a `CREATE DOMAIN` the parser rejects, as it does one with `NOT NULL`:
    /// `Rejection::CreatedDomain`), followed through a domain over a domain and through every
    /// creation of a name ([`Stated::other`]).
    pub fn constrains(&self, dt: &DataType) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut todo = vec![dt];
        while let Some(dt) = todo.pop() {
            let DataType::Custom(name, _) = dt else { continue };
            let key = domain_key(name);
            if seen.contains(&key) {
                continue;
            }
            if self.any_altered || self.altered.contains(&key) || self.constrained.contains(&key) {
                return true;
            }
            todo.extend(self.creations.get(&key).into_iter().flatten().map(|(base, _)| base));
            seen.push(key);
        }
        false
    }

    /// Whether a column declared as `dt`, with no default of its own, may take one from its type:
    /// `dt` names a domain the DDL creates, or one a statement the reader could not parse may have
    /// created or altered. Which default that is, is not read ([`Omitted::Unknown`]).
    pub fn may_default(&self, dt: &DataType) -> bool {
        let DataType::Custom(name, _) = dt else { return false };
        let key = domain_key(name);
        self.any_altered
            || self.creations.contains_key(&key)
            || self.altered.contains(&key)
            || self.constrained.contains(&key)
    }

    /// Whether a column declared as `dt`, with no default of its own, may take a default that is not
    /// the same for every row of a statement: one of a domain it names, followed through a domain
    /// over a domain and through every creation of a name.
    pub fn volatile_default(&self, dt: &DataType) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut todo = vec![dt];
        while let Some(dt) = todo.pop() {
            let DataType::Custom(name, _) = dt else { continue };
            let key = domain_key(name);
            if seen.contains(&key) {
                continue;
            }
            let Some(made) = self.creations.get(&key) else { continue };
            if self.any_altered || self.altered.contains(&key) || made.iter().any(|(_, v)| *v) {
                return true;
            }
            todo.extend(made.iter().map(|(base, _)| base));
            seen.push(key);
        }
        false
    }

    /// The type a column declared as `dt` holds: `dt`, or the type the domain it names is over,
    /// followed through a domain over a domain.
    ///
    /// A name is looked up by its last part, so it is followed only where that part is the
    /// domain's alone. Where something else of the DDL makes a type under it in any schema, a
    /// `CREATE TYPE`, a table or a view, the column may be of that type, and keeps its name:
    /// beside `CREATE DOMAIN s1.d AS integer`, a column `s2.d` of the range `s2.d` was an
    /// integer, whose `=` is identity where a `numeric` range's is not (#550).
    pub fn resolve<'a>(&'a self, mut dt: &'a DataType) -> &'a DataType {
        // A domain over itself is not one Postgres creates; the bound keeps such an input finite,
        // and leaves its column the domain's name.
        for _ in 0..=self.bases.len() {
            let DataType::Custom(name, modifiers) = dt else { break };
            let key = domain_key(name);
            if self.any_other || self.others.contains(&key) {
                break;
            }
            match self.bases.get(&key) {
                Some(Some(base)) if modifiers.is_empty() => dt = base,
                _ => break,
            }
        }
        dt
    }
}

/// Build the catalog from the input's `CREATE TABLE`s.
///
/// Split from [`collect_queries`], which used to be the same pass, because the DML reduction sits
/// between them: it needs the target table's full column list (see [`dml`][crate::dml]), so the
/// catalog has to exist while the tree still holds `DELETE`/`UPDATE` statements rather than the two
/// queries they reduce to.
pub fn scan_ddl(statements: &[Statement]) -> Catalog {
    build(&statements.iter().map(Ddl::Parsed).collect::<Vec<_>>())
}

/// The IR type of a column declared as `dt`, whatever the input: a pair file's `CREATE TABLE` and raw
/// DDL read a type one way (issue #93), through `pgddl::map_pg_type`, and a type nothing classifies
/// is opaque ([`crate::types::opaque_name`]), with its `=` read as identity only where
/// [`opaque_identity`] lists it. An opaque one carries `dt` ([`crate::types::with_declared`]), so
/// that a value coerced into it is converted as a `dt`.
///
/// A pair file used to keep the name of a type nothing classifies (`UUID`, `JSONB`), which reached
/// the provers as a sort of its own: `sqleq-solver` refused it as an unknown type, where the same
/// table in raw DDL was translated.
fn column_type(dt: &DataType) -> String {
    let rendered = dt.to_string();
    let ty = crate::pgddl::map_pg_type(&rendered)
        .map(str::to_string)
        .unwrap_or_else(|| crate::types::opaque_name(&rendered).to_string());
    crate::types::with_declared(ty, &rendered)
}

/// One statement of a DDL, in the order the input gives them: parsed, or the text of one the parser
/// rejected. Only raw DDL has a rejected one (`pgddl::parse_reporting`); a pair file is parsed whole.
#[derive(Clone, Copy)]
pub enum Ddl<'a> {
    Parsed(&'a Statement),
    Rejected(&'a str),
}

/// What a statement does to the transaction it runs in, as [`in_effect`] follows it.
enum Transaction {
    /// `BEGIN` or `START TRANSACTION`.
    Begin,
    /// `COMMIT` or `END`, and whether it says `AND CHAIN`, which opens the next transaction.
    Commit { chain: bool },
    /// `ROLLBACK` or `ABORT`, likewise.
    Rollback { chain: bool },
    /// `SAVEPOINT`, `RELEASE` and `ROLLBACK TO` of a name, folded as Postgres folds an identifier.
    Savepoint(String),
    Release(String),
    RollbackTo(String),
    /// A transaction statement that is not followed: a two-phase one, or one the parser rejected
    /// whose effect its first words do not give.
    Unfollowed,
}

/// The transaction statement `d` is, if it is one.
fn transaction(d: &Ddl) -> Option<Transaction> {
    use crate::dml::fold_ident;
    use Transaction as T;
    match d {
        Ddl::Parsed(st) => match st {
            Statement::StartTransaction { .. } => Some(T::Begin),
            Statement::Commit { chain, .. } => Some(T::Commit { chain: *chain }),
            Statement::Rollback { chain, savepoint: None } => Some(T::Rollback { chain: *chain }),
            Statement::Rollback { savepoint: Some(s), .. } => Some(T::RollbackTo(fold_ident(s))),
            Statement::Savepoint { name } => Some(T::Savepoint(fold_ident(name))),
            Statement::ReleaseSavepoint { name } => Some(T::Release(fold_ident(name))),
            _ => None,
        },
        // Only its head is read. A `BEGIN` with a mode the parser does not know still opens a
        // transaction; whether any other one ends it, and how, is not read off two words.
        Ddl::Rejected(sql) => {
            let [first, second] = crate::rejected_ddl::head(sql);
            match (first.as_deref(), second.as_deref()) {
                (Some("PREPARE"), Some("TRANSACTION")) => Some(T::Unfollowed),
                (Some("BEGIN"), _) | (Some("START"), Some("TRANSACTION")) => Some(T::Begin),
                (Some("COMMIT" | "END" | "ROLLBACK" | "ABORT" | "SAVEPOINT" | "RELEASE"), _) => Some(T::Unfollowed),
                _ => None,
            }
        }
    }
}

/// The statements of a DDL that are in effect when it ends, by position: all but the ones a
/// `ROLLBACK` undid, and but the transaction statements themselves. The catalog reads these and no
/// others, so that a constraint added in a transaction that was rolled back is not one the table
/// has (`BEGIN; ALTER TABLE t ADD PRIMARY KEY (id); ROLLBACK;`).
///
/// A transaction is followed as Postgres runs it, each statement its own where none is open:
/// `BEGIN` or `START TRANSACTION` opens one, `SAVEPOINT s` marks a point in it, `ROLLBACK TO s`
/// undoes what follows the last point of that name and keeps the point, `RELEASE s` forgets it and
/// the ones after it, `ROLLBACK` or `ABORT` undoes the transaction, and `COMMIT` or `END` keeps it.
/// `AND CHAIN` opens the next. Outside a transaction, a `ROLLBACK` undoes nothing and a `SAVEPOINT`
/// marks nothing, and a transaction the DDL leaves open is in effect for the session that ran it.
///
/// The `bool` says the DDL is not followed, and then no relation of it may be read: on a
/// transaction statement that is not followed ([`Transaction::Unfollowed`]), on a `ROLLBACK TO`
/// or a `RELEASE` of a savepoint the transaction does not have (which Postgres answers by
/// aborting it), and where what a `ROLLBACK` undoes holds a query or a data-modifying statement.
/// In a pair file that statement may be one of the pair, which then ran before the `ROLLBACK`,
/// against what it undid.
pub(crate) fn in_effect(ddl: &[Ddl]) -> (Vec<usize>, bool) {
    // The open transaction's points: its `BEGIN` first, then its savepoints, each with how many
    // statements were in effect when it was made.
    let mut points: Vec<(Option<String>, usize)> = Vec::new();
    let mut kept: Vec<usize> = Vec::new();
    let mut unfollowed = false;
    let reads_or_writes = |i: &usize| {
        matches!(
            ddl[*i],
            Ddl::Parsed(
                Statement::Query(_)
                    | Statement::Insert(_)
                    | Statement::Update(_)
                    | Statement::Delete(_)
                    | Statement::Merge(_)
            )
        )
    };
    for (i, d) in ddl.iter().enumerate() {
        let Some(t) = transaction(d) else {
            kept.push(i);
            continue;
        };
        let named = |name: &String| points.iter().rposition(|(n, _)| n.as_ref() == Some(name));
        let undoes = matches!(t, Transaction::Rollback { .. });
        match t {
            Transaction::Begin => {
                if points.is_empty() {
                    points.push((None, kept.len()));
                }
            }
            Transaction::Savepoint(name) => {
                if !points.is_empty() {
                    points.push((Some(name), kept.len()));
                }
            }
            Transaction::Release(name) => match named(&name) {
                Some(p) => points.truncate(p),
                None => unfollowed |= !points.is_empty(),
            },
            Transaction::RollbackTo(name) => match named(&name) {
                Some(p) => {
                    unfollowed |= kept[points[p].1..].iter().any(reads_or_writes);
                    kept.truncate(points[p].1);
                    points.truncate(p + 1);
                }
                None => unfollowed |= !points.is_empty(),
            },
            Transaction::Rollback { chain } | Transaction::Commit { chain } => {
                if let Some(&(_, began)) = points.first() {
                    if undoes {
                        unfollowed |= kept[began..].iter().any(reads_or_writes);
                        kept.truncate(began);
                    }
                    points.clear();
                    if chain {
                        points.push((None, kept.len()));
                    }
                }
            }
            Transaction::Unfollowed => unfollowed = true,
        }
    }
    (kept, unfollowed)
}

/// Build the catalog from a DDL's statements, for both inputs: the pair file's (through
/// [`scan_ddl`]) and raw DDL's (through `pgddl::parse_reporting`).
///
/// * A table is keyed on its name as declared, qualifier included, lower-cased. A reference finds it
///   by that name, or by its bare name ([`Catalog::resolve`]).
/// * A table whose columns are not all in its `CREATE TABLE` (`()`, `AS SELECT`, `LIKE`, `PARTITION
///   OF`, `INHERITS`) is not read, and neither is a view: each is [unread][Catalog::unread], and a
///   query over it is refused rather than lowered over the wrong columns. So is the table a
///   `SELECT … INTO name` among the statements makes.
/// * A temporary relation (`TEMP`, or made under `pg_temp`, or a view over one) is found by its
///   bare name, as Postgres finds it before any other. Where it meets another relation of that
///   name, neither is read.
/// * A column's declared type is kept with its domain resolved, which is what an assignment to it
///   converts to (`dml::Store`).
/// * Two spellings of one key (a column's `UNIQUE` also named in a table constraint) are one key.
///
/// **A DDL that drops, renames or moves what it declared is not read** ([`unsupported_ddl`]), nor
/// one with a statement that runs code or an `ALTER TABLE IF EXISTS`: the catalog has no table and
/// says why ([`Catalog::unsupported`]), and a pair over it is refused. So what follows is read only
/// of a DDL that declares and adds.
///
/// **What follows a `CREATE TABLE` is read in order**, each statement finding its table as a query's
/// reference does ([`Catalog::resolve`]), so that a later statement undoes an earlier one:
///
/// * `ALTER TABLE` adds a `PRIMARY KEY` or a `UNIQUE` key, sets or drops a `NOT NULL` or a default,
///   and makes a column an identity column. Any other operation it reads, one that changes the
///   columns (`ADD COLUMN`, `TYPE`) included, leaves the table unread. An `ALTER TABLE` whose table
///   does not resolve (a bare name two schemas declare) leaves each table of that name unread,
///   unless it only adds facts.
/// * The key declarations of one `CREATE TABLE` over the same columns are one key, named as
///   Postgres names the one constraint it makes of them (`fold_declared_keys`).
/// * `CREATE UNIQUE INDEX` adds a key over plain columns, unless it is partial or `IF NOT EXISTS`.
///   An `ALTER INDEX` the parser rejects takes the key of the index it names away.
/// * A table another inherits from keeps no key and no `NOT NULL`: a scan of it reads the other
///   table's rows, which neither binds. `ALTER TABLE … INHERIT` is read wherever it is written:
///   beside the statement's other operations, and on a table that does not resolve or is unread.
/// * A key added to a partitioned table alone (`ALTER TABLE ONLY`) is not read: the partitions,
///   whose rows the table reads, need not have it.
/// * A table attached as a partition is read as it was declared, with its bound among what the
///   plan lacks, until a statement alters the partitioned table in a way that may lose a fact
///   (a column's type, a `NOT NULL` dropped, a default, a column added): the partition's columns
///   change with it, and the partition is then unread ([`Builder::attached`]).
/// * A table a trigger or rule names is marked ([`Table::has_trigger`]), and no DML on it is reduced;
///   a rule `ON SELECT` makes it a view, unread. `DROP TRIGGER`, `DISABLE TRIGGER` and `DROP RULE`
///   are not followed: the mark stays. So is a table tied to the named one by `INHERITS`,
///   `PARTITION OF` or `ATTACH PARTITION`, once every statement is read ([`Elsewhere`]).
/// * A statement raw DDL's parser rejected is read off its head, and only ever as a loss of facts
///   about what it names (`rejected_ddl`).
///
/// The DDL is taken as what the database ran, every statement in it having succeeded. A statement
/// Postgres would refuse, such as a second `PRIMARY KEY`, is read as if it had taken effect. A
/// statement a `ROLLBACK` undid is not read at all (`in_effect`).
pub fn build(ddl: &[Ddl]) -> Catalog {
    // Asked of every statement, one a `ROLLBACK` undid included: the reader does not say which
    // of them Postgres ran before it refuses the DDL for one.
    // The functions the DDL creates, of every statement too: a function a `ROLLBACK` undid is
    // one no query calls, and naming it costs nothing.
    let (unread_functions, unnamed_function) = unread_functions(ddl);
    let unsupported = ddl.iter().find_map(unsupported_ddl).or_else(|| {
        unnamed_function.then(|| {
            "a statement that creates or alters a function whose name is not readable: any function a query calls \
             may be the one, and what it returns is not known"
                .to_string()
        })
    });
    if let Some(why) = unsupported {
        return Catalog {
            tables: Vec::new(),
            unread: Vec::new(),
            row_types: Default::default(),
            unsupported: Some(why),
            also: Vec::new(),
            unread_functions,
        };
    }
    // A transaction statement, or one the parser rejected, is not one the reader follows whole.
    let modelled = ddl.iter().all(|d| matches!(d, Ddl::Parsed(st) if modelled(st)) && transaction(d).is_none());
    // Before anything is read, the order-free readers of domains, collations and row types
    // included: only what no `ROLLBACK` undid.
    let (kept, unfollowed) = in_effect(ddl);
    let ddl: Vec<Ddl> = kept.into_iter().map(|i| ddl[i]).collect();
    let ddl = ddl.as_slice();
    let parsed: Vec<&Statement> = ddl
        .iter()
        .filter_map(|d| match d {
            Ddl::Parsed(st) => Some(*st),
            Ddl::Rejected(_) => None,
        })
        .collect();
    let rejected: Vec<Vec<Rejection>> = ddl
        .iter()
        .map(|d| match d {
            Ddl::Rejected(sql) => crate::rejected_ddl::read(sql),
            Ddl::Parsed(_) => Vec::new(),
        })
        .collect();
    // A domain's default is looked up when a row is inserted, so it is the last one the DDL gives
    // that counts, wherever the domain's columns are declared: domains are read off the whole DDL.
    let mut domains = Domains::of(parsed.iter().copied());
    for r in rejected.iter().flatten() {
        match r {
            Rejection::Domain(n) => domains.altered.push(domain_key(n)),
            Rejection::AnyDomain => domains.any_altered = true,
            Rejection::CreatedDomain(n) => domains.constrained.push(domain_key(n)),
            _ => {}
        }
    }
    for d in ddl {
        if let Ddl::Rejected(sql) = d {
            domains.rejected(sql);
        }
    }
    let created = crate::collation::created(parsed.iter().copied());
    let rows = RowTypes::of(ddl);
    let mut b = Builder {
        rels: Vec::new(),
        created,
        domains,
        rows,
        clashed: Vec::new(),
        also: Vec::new(),
        attached: Vec::new(),
        search_path: false,
        search_path_at: 0,
        unsupported: None,
        next_id: 0,
        next_key: 0,
        modelled,
        unplaced: false,
    };
    for (d, losses) in ddl.iter().zip(rejected) {
        match d {
            Ddl::Parsed(st) => b.statement(st),
            Ddl::Rejected(_) => losses.into_iter().for_each(|r| b.rejected(r)),
        }
    }
    // A transaction the reader could not follow may have undone any of it.
    if unfollowed {
        b.unread_all();
    }
    // Refused for what a statement met (`Builder::if_not_exists`).
    let unsupported = b.unsupported.take();
    let mut catalog = Catalog { unsupported, unread_functions, ..b.finish() };
    Elsewhere::of(ddl).mark(&mut catalog.tables);
    catalog
}

/// What the DDL says happens outside the rows of the table a statement names, when it writes
/// them: in another table, through a foreign key; in which partition a row lands; and in a table
/// that holds the same rows, where a trigger may be. The first two read the value a statement
/// stores as it is spelled, where the rows are compared by `=` (`dml`, "A stored value read
/// again").
///
/// * **A foreign key's action on update.** Postgres takes a referenced key to have changed when
///   its bytes have. So an `UPDATE` that stores `2.00` over `2.0` runs the action, and one that
///   stores `2.0` does not: `ON UPDATE SET NULL` and `SET DEFAULT` then leave the referring rows
///   with another key, and `ON UPDATE CASCADE` writes the new key into them as it is spelled,
///   where a generated column or a trigger may read it. `NO ACTION` and `RESTRICT` write nothing.
/// * **A partition key that is an expression.** `PARTITION BY LIST ((n::text))` puts `2.0` and
///   `2.00` in two partitions. A key of plain columns goes by their values.
/// * **A trigger or a rule on a relative** (issue #540). A statement on a partitioned table writes
///   its partitions' rows and runs their triggers, one on a table runs those of the tables that
///   inherit from it, and one on a partition runs the partitioned table's, which every partition
///   gets. The reader marks the table a trigger names ([`Table::has_trigger`]), and the tables
///   tied to that one are marked here.
///
/// Read off the whole DDL in no order and by last names alone, whatever became of a key or of a
/// table later: a key or an expression counted here that Postgres does not have costs a proof,
/// and one missed lets `2.0` and `2.00` be stored as one value. So what a statement says where
/// this does not look, or in a statement the parser rejected, counts for every table.
#[derive(Default)]
struct Elsewhere {
    /// Each key with such an action: the referenced table's last name, folded, and the columns
    /// referenced, folded; none where the key names the table alone, which is its primary key.
    keys: Vec<(String, Vec<String>)>,
    /// A statement says such an action where [`Elsewhere::of`] did not find a key.
    keys_unseen: bool,
    /// The last names, folded, of the tables at either end of a key with an action of either
    /// kind, `ON DELETE` or `ON UPDATE` ([`Stated::acted`]).
    acting: Vec<String>,
    /// How many such actions the keys read so far state, for the count below.
    actions: usize,
    /// A statement says an action of either kind where [`Elsewhere::of`] did not find a key, or
    /// a key names a table this cannot read: any two tables may be tied.
    acting_unseen: bool,
    /// Each pair of tables of which one holds rows of the other, by their last names: a table
    /// and one that inherits from it, a partitioned table and a partition. A key that references
    /// a table is followed from every table these pairs tie to it ([`Elsewhere::relatives`]),
    /// since a statement on one of them may write the referenced one's rows.
    family: Vec<(String, String)>,
    /// A statement the parser rejected makes such a pair, or one names a table this cannot read:
    /// any two tables may be one.
    family_unseen: bool,
    /// The last names of the partitioned tables.
    partitioned: Vec<String>,
    /// Some partition key in the DDL is more than plain columns, or is in a rejected statement.
    /// Whose partition it is a key of is not followed: it counts for every partitioned table.
    key_expression: bool,
    /// The last names of the tables a trigger or a rule names.
    triggered: Vec<String>,
    /// A trigger or a rule names a table this cannot read: it may be any table's relative.
    triggered_unseen: bool,
}

impl Elsewhere {
    fn of(ddl: &[Ddl]) -> Elsewhere {
        let mut found = Elsewhere::default();
        for d in ddl {
            let st = match d {
                Ddl::Parsed(st) => *st,
                Ddl::Rejected(sql) => {
                    // In any case, with any space or comment between the words; `INHERIT` finds
                    // `INHERITS` too. Text that does not tokenize may say any of it.
                    let words = crate::rejected_ddl::words(sql);
                    let says = |phrase: &str| words.as_ref().is_none_or(|w| w.contains(phrase));
                    found.keys_unseen |= says("ON UPDATE CASCADE") || says("ON UPDATE SET");
                    found.acting_unseen |= says("ON UPDATE CASCADE")
                        || says("ON UPDATE SET")
                        || says("ON DELETE CASCADE")
                        || says("ON DELETE SET");
                    found.key_expression |= says("PARTITION BY");
                    found.family_unseen |= says("PARTITION OF") || says("ATTACH PARTITION") || says("INHERIT");
                    found.read(crate::rejected_ddl::read(sql));
                    continue;
                }
            };
            let (before, acted) = (found.keys.len(), found.actions);
            let column = |from: &ObjectName, c: &ColumnDef, found: &mut Elsewhere| {
                for o in &c.options {
                    if let ColumnOption::ForeignKey(f) = &o.option {
                        found.key(from, f);
                    }
                }
            };
            // The statement as the parser prints it, where it may state a key: looked through
            // below for one the walk did not reach.
            let text = match st {
                Statement::CreateTable(ct) => {
                    ct.columns.iter().for_each(|c| column(&ct.name, c, &mut found));
                    for con in &ct.constraints {
                        if let TableConstraint::ForeignKey(f) = con {
                            found.key(&ct.name, f);
                        }
                    }
                    if let Some(key) = &ct.partition_by {
                        found.partitioned.extend(last_name(&ct.name));
                        found.key_expression |= !plain_columns(key);
                    }
                    for parent in ct.inherits.iter().flatten().chain(&ct.partition_of) {
                        found.related(&ct.name, parent);
                    }
                    Some(st.to_string())
                }
                Statement::AlterTable(at) => {
                    for op in &at.operations {
                        match op {
                            AlterTableOperation::AddConstraint { constraint: TableConstraint::ForeignKey(f), .. } => {
                                found.key(&at.name, f)
                            }
                            AlterTableOperation::AddColumn { column_def, .. } => {
                                column(&at.name, column_def, &mut found)
                            }
                            AlterTableOperation::Inherit { parent } => found.related(&at.name, parent),
                            AlterTableOperation::AttachPartitionOf { partition, .. } => {
                                found.related(&at.name, partition)
                            }
                            _ => {}
                        }
                    }
                    Some(st.to_string())
                }
                Statement::CreateTrigger(tr) => {
                    found.read(vec![Rejection::Trigger(tr.table_name.clone())]);
                    None
                }
                // The reader's own arms, which state no key, name no trigger and tie no tables.
                Statement::CreateView(_) | Statement::CreateIndex(_) => None,
                // Any other statement the reader takes as one the parser rejected
                // (`Builder::read_as_rejected`), a rule among them.
                other => {
                    let text = other.to_string();
                    found.read(crate::rejected_ddl::read(&text));
                    Some(text)
                }
            };
            // A key the walk above did not reach, in a statement or a clause it does not know.
            // The parser prints an action in upper case, so no other case is one.
            if let Some(text) = text {
                let said = text.matches("ON UPDATE CASCADE").count() + text.matches("ON UPDATE SET ").count();
                found.keys_unseen |= said > found.keys.len() - before;
                let deleted = text.matches("ON DELETE CASCADE").count() + text.matches("ON DELETE SET ").count();
                found.acting_unseen |= said + deleted > found.actions - acted;
            }
        }
        found
    }

    /// Read one key of the table `from`.
    fn key(&mut self, from: &ObjectName, f: &ForeignKeyConstraint) {
        use ReferentialAction::{Cascade, SetDefault, SetNull};
        let acts = |a: &Option<ReferentialAction>| matches!(a, Some(Cascade | SetNull | SetDefault));
        let actions = usize::from(acts(&f.on_delete)) + usize::from(acts(&f.on_update));
        if actions > 0 {
            self.actions += actions;
            match (last_name(from), last_name(&f.foreign_table)) {
                (Some(from), Some(to)) => self.acting.extend([from, to]),
                _ => self.acting_unseen = true,
            }
        }
        if !acts(&f.on_update) {
            return;
        }
        let cols = f.referred_columns.iter().map(crate::dml::fold_ident).collect();
        match last_name(&f.foreign_table) {
            Some(name) => self.keys.push((name, cols)),
            None => self.keys_unseen = true,
        }
    }

    /// What a statement is read as having done (`rejected_ddl::read`), where it is one the parser
    /// rejected or one of a kind this has no arm for: the tables a trigger or a rule names, and
    /// the tables it ties. An `INHERIT` read that way names the parent alone.
    fn read(&mut self, read: Vec<Rejection>) {
        for r in read {
            match r {
                Rejection::Trigger(name) => match last_name(&name) {
                    Some(name) => self.triggered.push(name),
                    None => self.triggered_unseen = true,
                },
                Rejection::AnyTrigger => self.triggered_unseen = true,
                Rejection::Attached(parent, partition) => self.related(&parent, &partition),
                Rejection::Inherited(_) => self.family_unseen = true,
                _ => {}
            }
        }
    }

    /// One of `a` and `b` holds rows of the other.
    fn related(&mut self, a: &ObjectName, b: &ObjectName) {
        match (last_name(a), last_name(b)) {
            (Some(a), Some(b)) => self.family.push((a, b)),
            _ => self.family_unseen = true,
        }
    }

    /// The tables [`Elsewhere::family`] ties to `name`, itself included: those it inherits from
    /// or is a partition of, those that inherit from it or are its partitions, and theirs.
    fn relatives<'a>(&'a self, name: &'a String) -> Vec<&'a String> {
        let mut seen = vec![name];
        let mut todo = vec![name];
        while let Some(at) = todo.pop() {
            for (a, b) in &self.family {
                for (from, to) in [(a, b), (b, a)] {
                    if from == at && !seen.contains(&to) {
                        seen.push(to);
                        todo.push(to);
                    }
                }
            }
        }
        seen
    }

    fn mark(&self, tables: &mut [Table]) {
        // The columns a key references where it names a table alone: that table's primary key,
        // where one table has that name and this reader has its primary key.
        let primary = |to: &String| -> Option<Vec<String>> {
            let mut named = tables.iter().filter(|t| t.path.last() == Some(to));
            let (t, None) = (named.next()?, named.next()) else { return None };
            (!t.primary_key.is_empty()).then(|| t.primary_key.iter().map(|&k| t.cols[k].0.clone()).collect())
        };
        let keys: Vec<(&String, Option<Vec<String>>)> = self
            .keys
            .iter()
            .map(|(to, cols)| (to, if cols.is_empty() { primary(to) } else { Some(cols.clone()) }))
            .collect();
        for t in tables {
            let name = t.path.last();
            let relatives = name.map(|n| self.relatives(n)).unwrap_or_default();
            let all = || (0..t.cols.len()).collect::<Vec<_>>();
            let mut followed: Vec<usize> = if self.keys_unseen { all() } else { Vec::new() };
            for (to, cols) in &keys {
                let own = name == Some(*to);
                if !own && !self.family_unseen && !relatives.contains(to) {
                    continue;
                }
                let at = |c: &String| t.cols.iter().position(|(d, _)| d == c);
                match cols {
                    // The table's own key names its columns. One of a relative's names the
                    // columns the two share, and a column this table lacks is none it stores.
                    Some(cols) if !own => followed.extend(cols.iter().filter_map(at)),
                    Some(cols) if cols.iter().all(|c| at(c).is_some()) => followed.extend(cols.iter().filter_map(at)),
                    _ => followed = all(),
                }
            }
            followed.sort_unstable();
            followed.dedup();
            t.stated.followed = followed;
            t.stated.acted = self.acting_unseen
                || relatives.iter().any(|r| self.acting.contains(r))
                || (self.family_unseen && !self.acting.is_empty());
            t.stated.routed = self.key_expression && name.is_some_and(|n| self.partitioned.contains(n));
            // `relatives` starts with the table itself, which the reader has marked.
            let on_a_relative = relatives.iter().skip(1).any(|r| self.triggered.contains(r))
                || (self.triggered_unseen && relatives.len() > 1)
                || (self.family_unseen && (self.triggered_unseen || !self.triggered.is_empty()));
            if on_a_relative && !t.has_trigger {
                t.has_trigger = true;
                let what = "a trigger or a rule on a table that holds rows of it, which may refuse a row or store another";
                t.stated.other.push((what.to_string(), 1));
            }
        }
    }
}

/// Whether a `PARTITION BY` key, which the parser reads as a call (`RANGE (a, b)`), is one of
/// plain columns: rows then go to their partitions by those columns' values. An expression, a
/// `COLLATE`, and whatever else it may be are taken to read more of a row than its values.
fn plain_columns(key: &Expr) -> bool {
    use sqlparser::ast::{FunctionArg, FunctionArgExpr};
    let Expr::Function(f) = key else { return false };
    let FunctionArguments::List(list) = &f.args else { return false };
    let plain = |a: &FunctionArg| matches!(a, FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::Identifier(_))));
    f.over.is_none()
        && f.filter.is_none()
        && f.within_group.is_empty()
        && matches!(f.parameters, FunctionArguments::None)
        && list.duplicate_treatment.is_none()
        && list.clauses.is_empty()
        && !list.args.is_empty()
        && list.args.iter().all(plain)
}

/// Whether `schema`, a path's part, is the session's temporary schema: `pg_temp`, or the
/// `pg_temp_<n>` that name stands for.
fn temp_schema(schema: &str) -> bool {
    schema == "pg_temp"
        || schema.strip_prefix("pg_temp_").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The path a `CREATE` of `name` makes a relation at, and whether the relation is temporary: one
/// its statement says is (`temporary`), or one it puts under the temporary schema. Postgres finds
/// a temporary relation by its bare name before any other, so its path is the bare name, and that
/// is also where a later statement about `pg_temp.name` finds it ([`resolve`]). `None` for a name
/// with a part that is not an identifier.
fn created_at(name: &ObjectName, temporary: bool) -> Option<(Vec<String>, bool)> {
    let mut path = rel_path(name)?;
    let n = path.len();
    if n > 1 && temp_schema(&path[n - 2]) {
        return Some((path.split_off(n - 1), true));
    }
    Some((path, temporary))
}

/// A relation the DDL creates, while [`build`] reads it: its path ([`Table::path`]), and its table,
/// if its columns are read.
struct Rel {
    path: Vec<String>,
    table: Option<Building>,
    /// A temporary relation ([`created_at`]): Postgres keeps it beside a relation of its name
    /// that is not, and reads it in that one's place.
    temp: bool,
    /// Never reused, so a reference to the relation finds it wherever `rels` moves it: a name
    /// read again replaces an unread relation of that name ([`Builder::create_table`]).
    id: usize,
}

/// A table while [`build`] reads the statements about it: a [`Table`] whose nullability, keys and
/// row-determined columns are worked out from what follows only at the end.
struct Building {
    /// Every field but `nullable`, `keys` and `row_determined`, which [`Building::finish`] fills.
    table: Table,
    /// Parallel to `cols`: a `NOT NULL` of the column's own. A primary key's columns are `NOT NULL`
    /// too, for as long as it stands.
    not_null: Vec<bool>,
    /// Parallel to `cols`: what an `INSERT` that omits the column stores.
    defaults: Vec<ColumnDefault>,
    /// Parallel to `cols`: whether the column's domain may give it a default that is not the same for
    /// every row of a statement ([`Domains::volatile_default`]).
    domain_default: Vec<bool>,
    /// Parallel to `cols`: whether the column's type names a domain, which may give it a default
    /// of any kind ([`Domains::may_default`]).
    domain_may_default: Vec<bool>,
    keys: Vec<Key>,
    /// The `CHECK`s [`Table::checks`] keeps.
    checks: Vec<sqlparser::ast::Expr>,
    /// The `FOREIGN KEY`s that may become [`Table::references`].
    references: Vec<PendingReference>,
    /// `PARTITION BY`: its rows are its partitions'.
    partitioned: bool,
    /// Another table inherits from it, so a scan of it reads that table's rows too.
    inherited: bool,
}

/// What an `INSERT` that omits a column stores in it.
#[derive(Clone, PartialEq, Debug)]
enum ColumnDefault {
    /// No default of the column's own: NULL, or its domain's default.
    Absent,
    /// A default of its own. A `SERIAL` is a `nextval()` default.
    Own {
        /// Whether it is the same for every row of a statement ([`stable_default`]).
        stable: bool,
        /// Its expression, where that expression written in a row stores what the default stores
        /// ([`stated_default`]).
        stated: Option<Box<Expr>>,
    },
    /// An identity column, or a generated one.
    Generated,
}

/// A `FOREIGN KEY` while [`build`] reads the DDL: the parent, its columns and the key on them are
/// read when the statement that declares it is, as Postgres reads them; at the end, only whether
/// the parent still has that key.
struct PendingReference {
    cols: Vec<usize>,
    parent: Parent,
    /// The parent's columns, as Postgres folds their names; empty for its primary key, until the
    /// statement is read and they are the primary key's at that point.
    to: Vec<String>,
}

enum Parent {
    /// As the statement names it, until [`Builder::resolve_references`] reads it.
    Named(ObjectName),
    /// The [`Rel::id`] it names, and the [`Key::seq`] of the keys it holds only while all are there
    /// ([`Building::referenced`]).
    Rel { id: usize, keys: Vec<u64> },
}

/// A `PRIMARY KEY` or `UNIQUE` constraint, or a unique index.
struct Key {
    cols: Vec<usize>,
    /// The constraint's or the index's name, folded as Postgres folds an identifier
    /// ([`key_name`]); `None` for an unnamed one, whose name Postgres generates.
    name: Option<String>,
    primary: bool,
    /// Whether it holds after every statement ([`enforced_per_statement`]). A deferrable primary key
    /// is no key, and its columns are `NOT NULL` all the same.
    enforced: bool,
    /// A unique index's, rather than a constraint's. An unnamed one's name is the one Postgres
    /// generated, which the reader does not work out, so any `ALTER INDEX` the parser rejects may
    /// be of it ([`Builder::drop_index`]).
    index: bool,
    /// The key among every key of the DDL ([`Builder::number_keys`]), so that a foreign key tied to
    /// it knows when it is gone. 0 until numbered.
    seq: u64,
    /// Whether the provers read it as a key ([`Table::keys`]). A unique index under an operator
    /// class or a collation, or made `IF NOT EXISTS`, is no key to them, but Postgres may tie a
    /// foreign key to it, so it is kept for that.
    prover: bool,
}

/// The keys one `CREATE TABLE` declares, as Postgres makes them. Declarations that would be the
/// same index are one constraint there, not two (`transformIndexConstraints`): `CONSTRAINT u UNIQUE
/// (k), PRIMARY KEY (k)` is a single primary key, named `u`. Read as two keys, a later `DROP
/// CONSTRAINT u` would leave the table the other one, which Postgres never made.
///
/// A primary key is kept in preference to the others, and each other declaration is folded into
/// the first kept one over the same columns in the same order with the same enforcement
/// ([`Key::enforced`]). The folded key is a primary key if any of them is. It has the kept
/// declaration's name if that is a primary key's, else the first name among them. That is
/// Postgres's rule over what this reader has of a declaration. Postgres also tells two apart by an
/// `INCLUDE`, by `NULLS NOT DISTINCT` and by `INITIALLY DEFERRED`, so this folds some that it
/// keeps apart: the reader then has one key where Postgres has two, which only loses the other.
/// The keys of an `ALTER TABLE` are not folded, with each other or with the table's: Postgres
/// makes an index for each.
///
/// The first `column_level` of `keys` are column constraints and the rest table constraints,
/// which the parser gives after every column wherever they were written. So where the name would
/// be the first of several and they are of both kinds, which is first is not known, and the key
/// is left unnamed. The name matters only to a statement about the index of that name, and a
/// DDL that drops or renames a constraint is not read at all ([`unsupported_ddl`]).
fn fold_declared_keys(keys: Vec<Key>, column_level: usize) -> Vec<Key> {
    struct Folded {
        key: Key,
        /// The key is a primary key that brought its own name: no other is taken.
        named_primary: bool,
        /// Whether a column constraint, and a table constraint, among its other declarations is named.
        named: [bool; 2],
    }
    let mut declared: Vec<(Key, bool)> = keys.into_iter().enumerate().map(|(i, k)| (k, i < column_level)).collect();
    // Stable: the primary keys first, the rest as given.
    declared.sort_by_key(|(k, _)| !k.primary);
    let mut folded: Vec<Folded> = Vec::new();
    for (k, column) in declared {
        let named = k.name.is_some() && !k.primary;
        match folded.iter_mut().find(|f| f.key.cols == k.cols && f.key.enforced == k.enforced) {
            Some(f) => {
                f.key.primary |= k.primary;
                if named && !f.named_primary {
                    f.named[usize::from(column)] = true;
                    if f.key.name.is_none() {
                        f.key.name = k.name;
                    }
                }
            }
            None => folded.push(Folded {
                named_primary: k.primary && k.name.is_some(),
                named: [named && !column, named && column],
                key: k,
            }),
        }
    }
    folded
        .into_iter()
        .map(|f| match f.named {
            [true, true] if !f.named_primary => Key { name: None, ..f.key },
            _ => f.key,
        })
        .collect()
}

struct Builder {
    rels: Vec<Rel>,
    created: crate::collation::Created,
    domains: Domains,
    rows: RowTypes,
    /// The paths at which two relations have met that Postgres keeps apart: a temporary one and
    /// one that is not, or two tables. Which of the two a later statement about the name is
    /// about, and which a query reads, is the session's to say (the temporary one, in the session
    /// that made it). So nothing at such a path is read ([`Builder::finish`]).
    clashed: Vec<Vec<String>>,
    /// The qualified names the DDL gave a table it declared bare ([`Catalog::also`]).
    also: Vec<Vec<String>>,
    /// Each `ATTACH PARTITION` so far, as (the partitioned relation, the partition), by their
    /// places in `rels`. A statement that alters a partitioned table alters its partitions with
    /// it: their columns' types, their `NOT NULL`s, their defaults, their constraints. This
    /// reader follows no statement from a table to its partitions, so a partition is no longer
    /// read once such a statement comes ([`Builder::unread_partitions`]). A partition kept the
    /// `varchar(2)` its parent was altered away from, and what a `varchar(2)` holds was asserted
    /// of it (#470); it kept a `NOT NULL` its parent dropped likewise.
    attached: Vec<(usize, usize)>,
    /// The DDL has set a search path (`Rejection::SearchPath`). Postgres then looks a bare name up
    /// along that path, which this reader does not follow: so from that statement on, a name that
    /// more than one relation answers to is no relation's ([`Builder::resolve`],
    /// [`Builder::finish`]). A name only one relation has is that relation, whatever the path.
    search_path: bool,
    /// [`Builder::next_id`] when the DDL last set a search path, so that a relation with a later
    /// [`Rel::id`] was created under the path that stands now.
    search_path_at: usize,
    /// Why the DDL is not read, where reading it showed so (`Catalog::unsupported`): a `CREATE
    /// TABLE IF NOT EXISTS` whose outcome the reader cannot tell ([`Builder::if_not_exists`]).
    unsupported: Option<String>,
    /// The next [`Rel::id`].
    next_id: usize,
    /// The last [`Key::seq`] given.
    next_key: u64,
    /// Every statement so far is one whose whole effect on a table's `CHECK`s and `FOREIGN KEY`s
    /// this reader follows ([`modelled`]). Once one is not, no table keeps a `CHECK` or a reference
    /// ([`Builder::finish`]). Postgres has many statements that can undo one -- a trigger, a rule,
    /// row security, a partition, a setting, a domain, a transaction -- and this reader models none
    /// of them: it reads a DDL of only the statements it follows whole, and carries no `CHECK` and no
    /// reference from any other.
    modelled: bool,
    /// Whether a statement stated a constraint or a unique index of a table the reader could not
    /// place: it may hold the rows of any table to something ([`Stated::other`]).
    unplaced: bool,
}

impl Builder {
    fn paths(&self) -> impl Iterator<Item = &[String]> + Clone {
        self.rels.iter().map(|r| r.path.as_slice())
    }

    /// The relation `name` names, as a query's reference would find it: by path, so a statement
    /// about `"T"` does not touch a declared `t`.
    ///
    /// Once the DDL has set a search path ([`Builder::search_path`]), a name several relations
    /// answer to is not resolved, unless it is written with its schema as one of them is
    /// declared: which of them Postgres means is the path's to say.
    fn resolve(&self, name: &ObjectName) -> Option<usize> {
        let path = rel_path(name)?;
        if self.search_path && !(path.len() > 1 && self.paths().any(|p| p == path.as_slice())) {
            let last = path.last()?;
            if self.rels.iter().filter(|r| r.path.last() == Some(last)).count() > 1 {
                return None;
            }
        }
        resolve(self.paths(), &path)
    }

    /// Records that a statement named relation `i`, which the DDL declared bare, by the qualified
    /// `name` ([`Catalog::also`]). Not for a system schema, whose relations are the catalog's, nor
    /// once the DDL has set a search path, which decides what a qualified and a bare name mean
    /// from then on and which this reader does not follow ([`Builder::finish`] drops what was
    /// recorded before one, too).
    fn named_as(&mut self, i: usize, name: &ObjectName) {
        let Some(path) = rel_path(name) else { return };
        if path.len() < 2 || self.search_path || crate::normalize::system_relation(name) {
            return;
        }
        let declared = &self.rels[i].path;
        if declared.len() == 1 && declared.last() == path.last() && !self.also.contains(&path) {
            self.also.push(path);
        }
    }

    /// The relations a statement about `name` may have touched: the one it resolves to, else each of
    /// that bare name, when two schemas declare it and neither is the bare or `public` one. The bare
    /// name is folded, as Postgres compares it, and a name whose last part is not an identifier may
    /// have touched any relation.
    fn targets(&self, name: &ObjectName) -> Vec<usize> {
        if let Some(i) = self.resolve(name) {
            return vec![i];
        }
        let last = name.0.last().and_then(|p| p.as_ident()).map(crate::dml::fold_ident);
        (0..self.rels.len())
            .filter(|&i| last.is_none() || self.rels[i].path.last() == last.as_ref())
            .collect()
    }

    /// Every relation left unread: what a statement about a name the reader cannot fold may have
    /// changed. The Postgres parser gives every name part as an identifier, so this is never reached
    /// on its output.
    fn unread_all(&mut self) {
        (0..self.rels.len()).for_each(|i| self.unread(i));
    }

    /// The table at `i`, if its columns are read.
    fn table(&mut self, i: usize) -> Option<&mut Building> {
        self.rels[i].table.as_mut()
    }

    fn unread(&mut self, i: usize) {
        self.rels[i].table = None;
    }

    /// The partitions attached to the relation at `i`, and theirs, are no longer read: a
    /// statement has altered `i` in a way that may have altered them ([`Builder::attached`]).
    fn unread_partitions(&mut self, i: usize) {
        let mut seen = vec![i];
        let mut todo = vec![i];
        while let Some(parent) = todo.pop() {
            for (p, c) in self.attached.clone() {
                if p == parent && !seen.contains(&c) {
                    seen.push(c);
                    todo.push(c);
                    self.unread(c);
                }
            }
        }
    }

    /// Every table whose columns are read.
    fn tables(&mut self) -> impl Iterator<Item = &mut Building> {
        self.rels.iter_mut().filter_map(|r| r.table.as_mut())
    }

    fn statement(&mut self, st: &Statement) {
        match st {
            Statement::CreateTable(ct) => self.create_table(ct),
            Statement::CreateView(v) => self.create_unread(&v.name, v.temporary || self.reads_temporary(&v.query)),
            Statement::CreateIndex(ci) => self.create_index(ci),
            Statement::CreateTrigger(tr) => self.triggered(&tr.table_name),
            Statement::AlterTable(at) => self.alter_table(at),
            // Any other statement is read as one the parser rejected is ([`Builder::read_as_rejected`]).
            other => self.read_as_rejected(other),
        }
        self.number_keys();
    }

    /// What a statement, or an `ALTER TABLE` operation, that this reader has no arm for may have done:
    /// read off its words as a statement the parser rejected is (`rejected_ddl`), and so only ever as
    /// a loss of facts about what it names.
    ///
    /// Every statement that can change a relation either has an arm here or, under the parser this
    /// reader was written against, failed to parse and was read that way. Reading the rest the same
    /// way keeps a parser upgrade from turning a statement it has newly learned to parse into one
    /// that is ignored: `CREATE RULE … DO INSTEAD` is a trigger on its table, `CREATE FOREIGN TABLE`
    /// a relation whose columns are not known, and `ALTER TABLE c INHERIT p` a parent `p` whose
    /// scans now read `c`'s rows. For a statement the reader already ignored, the words name nothing
    /// it loses facts about: the heads that do are the ones with arms.
    fn read_as_rejected(&mut self, st: &impl std::fmt::Display) {
        crate::rejected_ddl::read(&st.to_string()).into_iter().for_each(|r| self.rejected(r));
    }

    fn is_clashed(&self, path: &[String]) -> bool {
        self.clashed.iter().any(|p| p == path)
    }

    /// Two relations have met at `path` ([`Builder::clashed`]).
    fn clash(&mut self, path: &[String]) {
        if !self.is_clashed(path) {
            self.clashed.push(path.to_vec());
        }
    }

    /// Whether `query` reads a temporary relation. A view over one is temporary itself, whatever
    /// its statement says: Postgres makes it so.
    fn reads_temporary(&self, query: &Query) -> bool {
        let mut temp = false;
        let _ = sqlparser::ast::visit_relations(query, |n| {
            temp |= self.resolve(n).is_some_and(|i| self.rels[i].temp);
            std::ops::ControlFlow::<()>::Continue(())
        });
        temp
    }

    /// A relation named `name` whose columns are not known, a temporary one where its statement
    /// says so (`temporary`) or puts it under the temporary schema. One already of that exact name
    /// is unread too: it is the one Postgres refused to create twice, or the one `OR REPLACE`
    /// replaced, or, where the two differ in persistence, one that now stands beside this one
    /// ([`Builder::clashed`]).
    fn create_unread(&mut self, name: &ObjectName, temporary: bool) {
        let Some((path, temp)) = created_at(name, temporary) else { return self.unread_all() };
        match self.rels.iter().position(|r| r.path == path) {
            Some(i) => {
                if self.rels[i].temp != temp {
                    self.clash(&path);
                }
                self.unread(i)
            }
            None => {
                let id = self.new_id();
                self.rels.push(Rel { path, table: None, temp, id })
            }
        }
    }

    /// #369. A `CREATE TABLE IF NOT EXISTS` of a table at `path` makes nothing where a relation
    /// stands at the place the table would go, and for a bare name that place is the search path's
    /// to say. The reader compares names as they are written: `public.p` and `p` are two names to
    /// it and one place to Postgres, and a bare `p` before and after `SET search_path` is one name
    /// and may be two places. So where a relation of the same persistence has the table's last
    /// name, the reader knows what Postgres did in two cases only: the same name with no search
    /// path set since, which is the same place, and two names each written with a schema, which
    /// are two. In any other the DDL is not read ([`Builder::unsupported`]): taking the statement
    /// for skipped, or for run, would keep a key of the table Postgres does not have.
    fn if_not_exists(&mut self, path: &[String], temp: bool) {
        let unknown = self.rels.iter().find(|r| {
            r.temp == temp
                && r.path.last() == path.last()
                && if r.path == path {
                    path.len() == 1 && self.search_path && r.id <= self.search_path_at
                } else {
                    !(r.path.len() == path.len() && path.len() > 1)
                }
        });
        if let Some(r) = unknown {
            let (new, old) = (display_path(path), display_path(&r.path));
            let which = if r.path == path {
                format!("the {old} declared before the search path was set")
            } else {
                format!("the declared {old}")
            };
            self.unsupported.get_or_insert(format!(
                "CREATE TABLE IF NOT EXISTS {new} in the DDL: whether Postgres finds {which} by that name, \
                 and so makes no table, is not read"
            ));
        }
    }

    fn create_table(&mut self, ct: &CreateTable) {
        let Some((path, temp)) = created_at(&ct.name, ct.temporary) else { return self.unread_all() };
        // `IF NOT EXISTS` makes nothing where a relation of the name is, and Postgres looks for one
        // where the new table would go: among the temporary relations, for a temporary table.
        if ct.if_not_exists {
            self.if_not_exists(&path, temp);
            if self.rels.iter().any(|r| r.path == path && r.temp == temp) {
                return;
            }
        }
        for parent in ct.inherits.iter().flatten() {
            self.inherited_from(parent);
        }
        // Columns the statement does not list: a `LIKE` (which sqlparser reads, after a column, as a
        // column named `LIKE`; unquoted, the word is reserved and names no column), an `INHERITS`
        // parent's, a partition's parent's, or a query's.
        let like = ct.columns.iter().any(|c| c.name.quote_style.is_none() && c.name.value.eq_ignore_ascii_case("like"));
        let complete = !ct.columns.is_empty()
            && !like
            && ct.like.is_none()
            && ct.inherits.is_none()
            && ct.partition_of.is_none()
            && ct.query.is_none();
        if !complete || self.is_clashed(&path) {
            return self.create_unread(&ct.name, ct.temporary);
        }
        let table = self.read_create_table(ct, path.clone());
        // What stands at the path already is another relation: one of the other persistence, which
        // Postgres keeps beside this table, or a table, which it would have refused to make again.
        if self.rels.iter().any(|r| r.path == path && (r.temp != temp || r.table.is_some())) {
            self.clash(&path);
        }
        // A name read again replaces an unread one. A table declared twice is kept twice, so that
        // `Catalog::check_case_collisions` refuses it.
        self.rels.retain(|r| r.path != path || r.table.is_some());
        let id = self.new_id();
        self.rels.push(Rel { path, table: Some(table), temp, id });
        self.resolve_references();
    }

    /// Number the keys made since the last call ([`Key::seq`]).
    fn number_keys(&mut self) {
        let mut next = self.next_key;
        for t in self.rels.iter_mut().filter_map(|r| r.table.as_mut()) {
            for k in t.keys.iter_mut().filter(|k| k.seq == 0) {
                next += 1;
                k.seq = next;
            }
        }
        self.next_key = next;
    }

    fn new_id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    /// The parent of each `FOREIGN KEY` the statement just read declared, resolved as Postgres
    /// resolves it when it runs the statement: the relation, its columns (its primary key's when the
    /// reference names none) and a key that holds at every statement on exactly those columns. A
    /// reference that finds no such key is one Postgres refused, and none.
    fn resolve_references(&mut self) {
        self.number_keys();
        let mut resolved = Vec::new();
        let mut named = Vec::new();
        for (i, r) in self.rels.iter().enumerate() {
            for (k, pending) in r.table.iter().flat_map(|t| t.references.iter().enumerate()) {
                if let Parent::Named(name) = &pending.parent {
                    named.extend(self.resolve(name).map(|j| (j, name.clone())));
                    let found = self.resolve(name).and_then(|j| {
                        let (to, keys) = self.rels[j].table.as_ref()?.referenced(&pending.to)?;
                        Some((Parent::Rel { id: self.rels[j].id, keys }, to))
                    });
                    resolved.push((i, k, found));
                }
            }
        }
        for (j, name) in named {
            self.named_as(j, &name);
        }
        for (i, k, found) in resolved.into_iter().rev() {
            let Some(t) = self.rels[i].table.as_mut() else { continue };
            match found {
                Some((parent, to)) => {
                    t.references[k].parent = parent;
                    t.references[k].to = to;
                }
                None => {
                    t.references.remove(k);
                }
            }
        }
    }

    fn read_create_table(&self, ct: &CreateTable, path: Vec<String>) -> Building {
        let mut b = Building {
            table: Table {
                name: label(&path),
                path,
                cols: Vec::new(),
                declared_types: Vec::new(),
                limits: Vec::new(),
                nullable: Vec::new(),
                opaque_identity: Vec::new(),
                keys: Vec::new(),
                primary_key: Vec::new(),
                has_trigger: false,
                row_determined: Vec::new(),
                omitted: Vec::new(),
                n_declared: ct.columns.len(),
                collations: Vec::new(),
                checks: Vec::new(),
                references: Vec::new(),
                stated: Stated::default(),
                ctid: Ctid::Unknown,
            },
            not_null: Vec::new(),
            defaults: Vec::new(),
            domain_default: Vec::new(),
            domain_may_default: Vec::new(),
            keys: Vec::new(),
            checks: Vec::new(),
            references: Vec::new(),
            partitioned: ct.partition_by.is_some(),
            inherited: false,
        };
        for c in &ct.columns {
            let cname = crate::dml::fold_ident(&c.name);
            let data_type = self.domains.resolve(&c.data_type);
            let rendered = data_type.to_string();
            // A row type of the DDL's own, or an array of one, is a row and not a value of a type
            // the frontend does not know ([`RowTypes`]): asked of the type as it is written too,
            // which may be a row type under a domain's name.
            let ty = match self.rows.names(&c.data_type) || self.rows.names(data_type) {
                true => crate::types::RECORD.to_string(),
                false => column_type(data_type),
            };
            let (cty, collation) = crate::collation::column(&c.options, ty, &self.created);
            let idx = b.table.cols.len();
            // A collated column is `COLLATED`, never identity, and an opaque name that records a
            // coarse `=` (`types::COARSE_OPAQUE`) is not `IDENTITY_OPAQUE` either. The list
            // `sqleq-solver` reads is `opaque_identity`'s alone: `IDENTITY_OPAQUE` also names a type
            // with no `=`.
            b.table.opaque_identity.push(crate::types::untag(&cty) == IDENTITY_OPAQUE && opaque_identity(&rendered));
            b.table.cols.push((cname.clone(), cty));
            b.table.declared_types.push(rendered);
            // What the type holds, where the type is known exactly. Where a name is followed to a
            // domain that it may not be, the column is held to something the plan cannot say.
            match self.domains.known(&c.data_type) {
                Some(known) => b.table.limits.push(crate::types::limit_of(known)),
                None => {
                    b.table.limits.push(None);
                    let what = format!("column {cname} is of a type that may be a domain's or another's: what it holds");
                    b.table.stated.other.push((what, 1));
                }
            }
            b.table.collations.push(collation);
            b.not_null.push(implies_not_null(c));
            b.defaults.push(column_default(c, &b.table.declared_types[idx]));
            b.domain_default.push(self.domains.volatile_default(&c.data_type));
            b.domain_may_default.push(self.domains.may_default(&c.data_type));
            if self.domains.constrains(&c.data_type) {
                let what = format!("column {} is of a domain that may hold it to a constraint", b.table.cols[idx].0);
                b.table.stated.other.push((what, 1));
            }
            for opt in &c.options {
                let name = opt.name.as_ref().map(key_name);
                // What the engine holds the rows to, whatever of it is kept below ([`Stated`]).
                match &opt.option {
                    ColumnOption::Unique(u) => {
                        b.table.stated.unique.push(vec![idx]);
                        if u.nulls_distinct == NullsDistinctOption::NotDistinct {
                            b.table.stated.other.push((NULLS_NOT_DISTINCT.to_string(), 2));
                        }
                    }
                    ColumnOption::PrimaryKey(_) => b.table.stated.unique.push(vec![idx]),
                    ColumnOption::Check(c) if c.enforced != Some(false) => b.table.stated.checks += 1,
                    ColumnOption::ForeignKey(f) if f.characteristics.is_none_or(|c| c.enforced != Some(false)) => {
                        b.table.stated.references += 1
                    }
                    ColumnOption::Generated { generation_expr: Some(e), .. } => {
                        let what = format!("column {} is generated from the row's other columns", b.table.cols[idx].0);
                        b.table.stated.other.push((what, 1));
                        b.table.stated.generated.push((idx, generated_from(e, &ct.columns)));
                    }
                    _ => {}
                }
                match &opt.option {
                    ColumnOption::Unique(u) => b.keys.push(Key {
                        cols: vec![idx],
                        name,
                        primary: false,
                        enforced: enforced_per_statement(u.characteristics.as_ref()),
                        index: false,
                        seq: 0,
                        prover: true,
                    }),
                    // `PRIMARY KEY` is a key *and* implies `NOT NULL`; the second holds even when
                    // the first is deferrable.
                    ColumnOption::PrimaryKey(pk) => b.keys.push(Key {
                        cols: vec![idx],
                        name,
                        primary: true,
                        enforced: enforced_per_statement(pk.characteristics.as_ref()),
                        index: false,
                        seq: 0,
                        prover: true,
                    }),
                    ColumnOption::NotNull => b.not_null[idx] = true,
                    ColumnOption::Check(c) if c.enforced != Some(false) => b.checks.push((*c.expr).clone()),
                    ColumnOption::ForeignKey(f) if enforced_per_statement(f.characteristics.as_ref()) => {
                        b.references.push(PendingReference {
                            cols: vec![idx],
                            parent: Parent::Named(f.foreign_table.clone()),
                            to: f.referred_columns.iter().map(crate::dml::fold_ident).collect(),
                        })
                    }
                    _ => {}
                }
            }
        }
        // The keys so far are the columns' own; the table constraints' follow.
        let column_level = b.keys.len();
        for con in &ct.constraints {
            b.add_constraint(con, false);
        }
        b.keys = fold_declared_keys(std::mem::take(&mut b.keys), column_level);
        b
    }

    /// `CREATE UNIQUE INDEX`: a key by the rule a constraint's takes ([`key_columns`]), when the
    /// index is unique over the whole table. A partial one (`WHERE`) is unique only over the rows it
    /// covers, and its `INCLUDE` columns are carried, not compared. `IF NOT EXISTS` gives no key: a
    /// relation of that name, which the reader need not know of, may already be there, and then
    /// Postgres creates nothing. A non-unique index is nothing here.
    fn create_index(&mut self, ci: &CreateIndex) {
        // Whatever the index is, the statement names its table.
        if let Some(i) = self.resolve(&ci.table_name) {
            self.named_as(i, &ci.table_name);
        }
        if !ci.unique {
            return;
        }
        // What the index holds the rows to, kept as a key below or not ([`Stated`]).
        match self.resolve(&ci.table_name) {
            Some(i) => {
                if let Some(t) = self.table(i) {
                    let stated = &mut t.table.stated;
                    match key_columns(&ci.columns, &t.table.cols).filter(|_| ci.predicate.is_none()) {
                        Some(cols) => stated.unique.push(cols),
                        None if ci.predicate.is_some() => {
                            stated.other.push(("a unique index over part of the table (WHERE)".to_string(), 2))
                        }
                        None => stated.other.push((
                            "a unique index over something else than the table's columns, each by its own ="
                                .to_string(),
                            2,
                        )),
                    }
                    if ci.nulls_distinct == Some(false) {
                        let what = "a unique index NULLS NOT DISTINCT, which takes two NULLs for one value";
                        stated.other.push((what.to_string(), 2));
                    }
                }
            }
            None => self.unplaced = true,
        }
        // A partial index is unique only over the rows it covers, and Postgres ties no foreign key
        // to one.
        if ci.predicate.is_some() {
            return;
        }
        let name = ci.name.as_ref().and_then(last_name);
        let Some(i) = self.resolve(&ci.table_name) else {
            // A unique index on a table the reader cannot place, which Postgres may have tied a
            // foreign key of any of them to.
            self.modelled = false;
            return;
        };
        let Some(t) = self.table(i) else { return };
        // A key to the provers only over plain columns, and only when surely made; any index over
        // columns, with an operator class or a collation, is one Postgres may tie a foreign key to.
        // An expression index is neither.
        let key = key_columns(&ci.columns, &t.table.cols).filter(|_| !ci.if_not_exists);
        if let Some(cols) = key.clone().or_else(|| index_columns(&ci.columns, &t.table.cols)) {
            let prover = key.is_some();
            t.keys.push(Key { cols, name, primary: false, enforced: true, index: true, seq: 0, prover });
        }
    }

    /// `parent` is a table another inherits from: each table the name may be keeps no key and no
    /// `NOT NULL` from here on.
    fn inherited_from(&mut self, parent: &ObjectName) {
        for i in self.targets(parent) {
            if let Some(t) = self.table(i) {
                t.inherited = true;
            }
        }
    }

    /// Every key named as `name`'s last part is gone: a statement the reader cannot follow may have
    /// been about the index of that name. Nothing for a name whose last part is not readable.
    fn drop_keys_named(&mut self, name: &ObjectName) {
        if let Some(name) = last_name(name) {
            self.tables().for_each(|t| t.drop_keys(|k| k.name.as_ref() == Some(&name)));
        }
    }

    fn alter_table(&mut self, at: &AlterTable) {
        use AlterTableOperation as Op;
        // `INHERIT` is about the parent, whose scans read the altered table's rows from then on.
        // So it is read first and on its own: whether the altered table resolves, whether its
        // columns are still read, and whatever the statement's other operations are.
        for op in &at.operations {
            if let Op::Inherit { parent } = op {
                self.inherited_from(parent);
            }
        }
        // So is `ATTACH PARTITION` about the partition, whether or not the altered table is still
        // read: its rows are within its bound from then on, and the statements that alter the
        // partitioned table alter it ([`Builder::attached`]).
        let attaches = |op: &Op| matches!(op, Op::AttachPartitionOf { .. } | Op::DetachPartitionOf { .. });
        if !at.operations.iter().all(|op| only_adds_facts(op) || attaches(op)) {
            for parent in self.targets(&at.name) {
                self.unread_partitions(parent);
            }
        }
        // Where the altered table does not resolve, the statement is read as a rejected one
        // below, which says the same of the partition.
        if self.resolve(&at.name).is_some() {
            for op in &at.operations {
                if let Op::AttachPartitionOf { partition, .. } = op {
                    self.rejected(Rejection::Constrained(partition.clone()));
                    self.rejected(Rejection::Attached(at.name.clone(), partition.clone()));
                }
            }
        }
        if let Some(i) = self.resolve(&at.name) {
            self.named_as(i, &at.name);
        }
        let Some(i) = self.resolve(&at.name) else {
            // Not one the reader follows: it may have been about any relation of the name.
            self.modelled = false;
            // A constraint of a table the reader cannot place may be one of any of them.
            self.unplaced |= at.operations.iter().any(|op| {
                matches!(op, Op::AddConstraint { .. } | Op::AlterColumn { op: AlterColumnOperation::SetNotNull, .. })
            });
            if !at.operations.iter().all(only_adds_facts) {
                for i in self.targets(&at.name) {
                    self.unread(i);
                }
                self.read_as_rejected(at);
            }
            return;
        };
        // Set by an operation with no arm below, which may have changed more than this table.
        let mut unmodeled = false;
        for op in &at.operations {
            // Nothing else is read of a table whose columns are not: it has no fact left to lose.
            let Some(t) = self.table(i) else { continue };
            match op {
                // A key added to a partitioned table alone is not on its partitions.
                Op::AddConstraint { constraint, not_valid } if !(at.only && t.partitioned) => {
                    t.add_constraint(constraint, *not_valid)
                }
                // Of the partitioned table alone, whose rows are counted as held to more than is
                // read as it is ([`Building::finish`]).
                Op::AddConstraint { .. } => {}
                Op::AlterColumn { column_name, op } => {
                    let name = crate::dml::fold_ident(column_name);
                    let Some(c) = t.table.cols.iter().position(|(n, _)| *n == name) else {
                        // A column the reader does not have: the table is not what it read.
                        self.unread(i);
                        continue;
                    };
                    match op {
                        AlterColumnOperation::SetNotNull => t.not_null[c] = true,
                        AlterColumnOperation::DropNotNull => t.not_null[c] = false,
                        // Postgres refuses both on an identity or a generated column, which keeps
                        // what it had.
                        AlterColumnOperation::SetDefault { value } if t.defaults[c] != ColumnDefault::Generated => {
                            t.defaults[c] = own_default(value, &t.table.declared_types[c])
                        }
                        AlterColumnOperation::DropDefault if t.defaults[c] != ColumnDefault::Generated => {
                            t.defaults[c] = ColumnDefault::Absent
                        }
                        AlterColumnOperation::SetDefault { .. } | AlterColumnOperation::DropDefault => {}
                        // Postgres takes `ADD GENERATED … AS IDENTITY` only on a `NOT NULL` column.
                        AlterColumnOperation::AddGenerated { .. } => {
                            t.defaults[c] = ColumnDefault::Generated;
                            t.not_null[c] = true;
                        }
                        AlterColumnOperation::SetDataType { .. } => self.unread(i),
                        // A foreign table's column options: not a column this reader models.
                        AlterColumnOperation::GenericOptions { .. } => {
                            self.unread(i);
                            unmodeled = true;
                        }
                    }
                }
                op if changes_nothing_read(op) => {}
                // Read above. The partitioned table's rows are its partitions' from here on.
                Op::AttachPartitionOf { .. } => self.unread(i),
                _ => {
                    self.unread(i);
                    unmodeled = true;
                }
            }
        }
        if unmodeled {
            self.read_as_rejected(at);
        }
        self.resolve_references();
    }

    /// An `ALTER INDEX` of `name` the parser rejected: the key of that name goes from whichever table
    /// has it, and so does every unnamed index's, whose generated name it may be. An index's name is its schema's, so the
    /// bare name is compared, which can only drop more keys than the database did.
    fn drop_index(&mut self, name: &ObjectName) {
        let name = last_name(name);
        for t in self.tables() {
            t.drop_keys(|k| k.name == name || (k.index && k.name.is_none()));
        }
    }

    /// A trigger or rule on `name`: each table it may name.
    fn triggered(&mut self, name: &ObjectName) {
        for i in self.targets(name) {
            if let Some(t) = self.table(i) {
                t.table.has_trigger = true;
            }
        }
    }

    /// A loss of facts read off a statement the parser rejected, or one read as such.
    fn rejected(&mut self, r: Rejection) {
        self.modelled = false;
        match r {
            Rejection::Created(n) => self.create_unread(&n, false),
            Rejection::CreatedTemp(n) => self.create_unread(&n, true),
            Rejection::Altered(n) => {
                let targets = self.targets(&n);
                // No relation of the name: the statement may have been about an index, which
                // `ALTER TABLE` also takes.
                if targets.is_empty() {
                    self.drop_keys_named(&n);
                }
                for i in targets {
                    self.unread_partitions(i);
                    self.unread(i);
                }
            }
            Rejection::Attached(parent, partition) => {
                for p in self.targets(&parent) {
                    for c in self.targets(&partition) {
                        if p != c && !self.attached.contains(&(p, c)) {
                            self.attached.push((p, c));
                        }
                    }
                }
            }
            Rejection::Default(n, col) => {
                let col = crate::dml::fold_ident(&col);
                for i in self.targets(&n) {
                    // A partitioned table's default is its partitions' columns' too.
                    self.unread_partitions(i);
                    let Some(t) = self.table(i) else { continue };
                    match t.table.cols.iter().position(|(c, _)| *c == col) {
                        Some(c) => t.defaults[c] = ColumnDefault::Own { stable: false, stated: None },
                        None => self.unread(i),
                    }
                }
            }
            Rejection::Inherited(n) => self.inherited_from(&n),
            Rejection::Trigger(n) => self.triggered(&n),
            Rejection::AnyTrigger => self.tables().for_each(|t| t.table.has_trigger = true),
            Rejection::Index(n) => self.drop_index(&n),
            Rejection::IndexOn(n, unique) => {
                if let Some(i) = self.resolve(&n) {
                    self.named_as(i, &n);
                }
                if unique {
                    let what = "a unique index whose statement is not read";
                    match self.resolve(&n).and_then(|i| self.table(i)) {
                        Some(t) => t.table.stated.other.push((what.to_string(), 2)),
                        None => self.unplaced = true,
                    }
                }
            }
            Rejection::AnyTable => (0..self.rels.len()).for_each(|i| self.unread(i)),
            // A constraint's index is dropped only with the constraint.
            Rejection::AnyIndex => self.tables().for_each(|t| t.drop_keys(|k| k.index)),
            Rejection::Constrained(n) => {
                let what = "a constraint of a statement that is not read";
                match self.resolve(&n).and_then(|i| self.table(i)) {
                    Some(t) => t.table.stated.other.push((what.to_string(), 1)),
                    None => self.unplaced = true,
                }
            }
            Rejection::ConstrainedAny => self.unplaced = true,
            Rejection::Domain(_) | Rejection::AnyDomain | Rejection::CreatedDomain(_) => {}
            Rejection::SearchPath => {
                self.search_path = true;
                self.search_path_at = self.next_id;
            }
        }
    }

    fn finish(mut self) -> Catalog {
        // Nothing is read at a path where two relations met ([`Builder::clashed`]). Two tables
        // that both still stand there are left as they are: `Catalog::check_case_collisions`
        // refuses them, as it always has two tables of one name.
        for path in std::mem::take(&mut self.clashed) {
            let tables = self.rels.iter().filter(|r| r.path == path && r.table.is_some()).count();
            if tables < 2 {
                self.rels.iter_mut().filter(|r| r.path == path).for_each(|r| r.table = None);
            }
        }
        // After a search path was set, a bare name that several relations answer to names none of
        // them to a query either: the bare path is declared, and not read. Each is still read by
        // its schema, as declared.
        if self.search_path {
            let mut answering: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for last in self.rels.iter().filter_map(|r| r.path.last()) {
                *answering.entry(last.clone()).or_default() += 1;
            }
            for bare in answering.into_iter().filter(|(_, n)| *n > 1).map(|(name, _)| vec![name]) {
                match self.rels.iter_mut().find(|r| r.path == bare) {
                    Some(r) => r.table = None,
                    None => {
                        let id = self.new_id();
                        self.rels.push(Rel { path: bare, table: None, temp: false, id })
                    }
                }
            }
        }
        // The index each read table takes in the catalog, by its relation's id, and what a reference
        // to it reads: its columns and its keys.
        let mut index = HashMap::new();
        for r in self.rels.iter().filter(|r| r.table.is_some()) {
            index.insert(r.id, index.len());
        }
        let parents: HashMap<usize, ParentFacts> = self
            .rels
            .iter()
            .filter_map(|r| {
                let t = r.table.as_ref()?;
                let cols = t.table.cols.iter().map(|(n, _)| n.clone()).collect();
                let keys = t.keys.iter().filter(|k| k.enforced).map(|k| k.seq).collect();
                Some((r.id, ParentFacts { cols, keys }))
            })
            .collect();
        let mut tables = Vec::new();
        let mut unread = Vec::new();
        for r in self.rels {
            match r.table {
                Some(t) => {
                    let references = if t.inherited || !self.modelled {
                        Vec::new()
                    } else {
                        t.references.iter().filter_map(|p| resolve_reference(p, &index, &parents)).collect()
                    };
                    let mut table = t.finish();
                    table.references = references;
                    if !self.modelled {
                        table.checks.clear();
                    }
                    if self.unplaced {
                        let what = "a constraint or a unique index of a table the reader could not place";
                        table.stated.other.push((what.to_string(), 1));
                    }
                    tables.push(table)
                }
                None => unread.push(r.path),
            }
        }
        // A search path set anywhere in the DDL, after the statement that named the table too,
        // leaves no reading of where a bare name lands.
        let also = if self.search_path { Vec::new() } else { self.also };
        Catalog { tables, unread, row_types: self.rows, unsupported: None, also, unread_functions: Vec::new() }
    }
}

/// What a `FOREIGN KEY` reads of its parent: see [`Builder::finish`].
struct ParentFacts {
    cols: Vec<String>,
    /// The [`Key::seq`] of each key it has at the end.
    keys: Vec<u64>,
}

/// A [`PendingReference`] as a [`Reference`]: to a parent the DDL still has, read, that still has
/// every key Postgres may have tied the reference to ([`Building::referenced`]), over as many of
/// its columns as the reference has of its own. Postgres ties a reference to a key's index, so a
/// key the reader stops reading (an `ALTER INDEX` the parser rejects) takes the reference with it.
fn resolve_reference(p: &PendingReference, index: &HashMap<usize, usize>, parents: &HashMap<usize, ParentFacts>) -> Option<Reference> {
    let Parent::Rel { id, keys: ref tied } = p.parent else { return None };
    let table = *index.get(&id)?;
    let parent = parents.get(&id).filter(|f| tied.iter().all(|k| f.keys.contains(k)))?;
    let to: Vec<usize> = p.to.iter().map(|n| parent.cols.iter().position(|c| c == n)).collect::<Option<_>>()?;
    if to.is_empty() || to.len() != p.cols.len() {
        return None;
    }
    Some(Reference { cols: p.cols.clone(), table, to })
}

impl Building {
    /// A table constraint, from the `CREATE TABLE` or an `ALTER TABLE … ADD`. A `CHECK` or a
    /// `FOREIGN KEY` added `NOT VALID` holds only of the rows written after it, so it is kept by
    /// name alone.
    fn add_constraint(&mut self, con: &TableConstraint, not_valid: bool) {
        self.state(con);
        let lower = |n: &Option<sqlparser::ast::Ident>| n.as_ref().map(key_name);
        let (name, parts, primary, enforced) = match con {
            TableConstraint::Unique(uc) => {
                (lower(&uc.name), &uc.columns, false, enforced_per_statement(uc.characteristics.as_ref()))
            }
            TableConstraint::PrimaryKey(pk) => {
                (lower(&pk.name), &pk.columns, true, enforced_per_statement(pk.characteristics.as_ref()))
            }
            // The index becomes the constraint, under the constraint's name; a primary key makes its
            // columns `NOT NULL`. Postgres takes no partial or expression index here, and an index
            // the reader took no key from gives none.
            TableConstraint::PrimaryKeyUsingIndex(c) | TableConstraint::UniqueUsingIndex(c) => {
                let index = Some(key_name(&c.index_name));
                let primary = matches!(con, TableConstraint::PrimaryKeyUsingIndex(_));
                // An index the reader took no key from gives no key here either.
                if let Some(k) = self.keys.iter_mut().find(|k| k.index && k.name == index) {
                    k.name = lower(&c.name).or(index);
                    k.index = false;
                    k.primary |= primary;
                    k.enforced &= enforced_per_statement(c.characteristics.as_ref());
                }
                return;
            }
            TableConstraint::Check(c) => {
                if !not_valid && c.enforced != Some(false) {
                    self.checks.push((*c.expr).clone());
                }
                return;
            }
            TableConstraint::ForeignKey(f) => {
                let names: Vec<String> = f.columns.iter().map(crate::dml::fold_ident).collect();
                let cols: Option<Vec<usize>> =
                    names.iter().map(|n| self.table.cols.iter().position(|(c, _)| c == n)).collect();
                if let Some(cols) = cols.filter(|_| !not_valid && enforced_per_statement(f.characteristics.as_ref())) {
                    self.references.push(PendingReference {
                        cols,
                        parent: Parent::Named(f.foreign_table.clone()),
                        to: f.referred_columns.iter().map(crate::dml::fold_ident).collect(),
                    });
                }
                return;
            }
            _ => return,
        };
        if let Some(cols) = key_columns(parts, &self.table.cols) {
            self.keys.push(Key { cols, name, primary, enforced, index: false, seq: 0, prover: true });
        }
    }

    /// Count what a table constraint holds the rows to ([`Stated`]), kept or not. A constraint
    /// made of an index adds nothing to the index, which was counted when it was made.
    fn state(&mut self, con: &TableConstraint) {
        let enforced = |c: &Option<ConstraintCharacteristics>| c.is_none_or(|c| c.enforced != Some(false));
        // The index was counted where its own statement was read. A primary key made of it also
        // holds its columns to `NOT NULL`, which goes unread with an index the reader took no key
        // from ([`Building::add_constraint`]).
        if let TableConstraint::PrimaryKeyUsingIndex(c) = con {
            let index = Some(key_name(&c.index_name));
            if !self.keys.iter().any(|k| k.index && k.name == index) {
                let what = "a PRIMARY KEY made of an index the reader took no key from: its columns hold no NULL";
                self.table.stated.other.push((what.to_string(), 1));
            }
            return;
        }
        let stated = &mut self.table.stated;
        let (parts, nulls_distinct) = match con {
            TableConstraint::Unique(uc) => (&uc.columns, &uc.nulls_distinct),
            TableConstraint::PrimaryKey(pk) => (&pk.columns, &NullsDistinctOption::None),
            TableConstraint::Check(c) => {
                if c.enforced != Some(false) {
                    stated.checks += 1;
                }
                return;
            }
            TableConstraint::ForeignKey(f) => {
                if enforced(&f.characteristics) {
                    stated.references += 1;
                }
                return;
            }
            // `EXCLUDE USING gist (a WITH =)` is a uniqueness by another name, and with another
            // operator it still holds two rows apart.
            TableConstraint::Exclude(_) => {
                stated.other.push(("an EXCLUDE constraint, which no two of its rows may meet".to_string(), 2));
                return;
            }
            _ => return,
        };
        match key_columns(parts, &self.table.cols) {
            Some(cols) => stated.unique.push(cols),
            None => stated.other.push((
                "a UNIQUE over something else than the table's columns, each by its own =".to_string(),
                2,
            )),
        }
        if *nulls_distinct == NullsDistinctOption::NotDistinct {
            stated.other.push((NULLS_NOT_DISTINCT.to_string(), 2));
        }
    }

    /// Drop the keys `gone` picks: the one place a key leaves a table, so that a foreign key tied
    /// to it goes too ([`resolve_reference`]).
    fn drop_keys(&mut self, gone: impl Fn(&Key) -> bool) {
        self.keys.retain(|k| !gone(k));
    }

    /// What a `FOREIGN KEY` to this table refers to when it is made: with no columns named (`to`
    /// empty), the primary key; else a key on exactly the columns `to` names, in any order, that
    /// holds at every statement. The columns by name, and the [`Key::seq`] of the keys the
    /// reference holds only while all of them are there: every key on those columns. Postgres ties
    /// it to one of them, the index made first, and which that is the reader does not work out --
    /// within one statement Postgres orders them by rules of its own -- so the reference goes with
    /// any of them, which can only lose it where Postgres kept it. `None` when there is no such key,
    /// a reference Postgres refuses.
    fn referenced(&self, to: &[String]) -> Option<(Vec<String>, Vec<u64>)> {
        if to.is_empty() {
            let primary = self.keys.iter().find(|k| k.primary && k.enforced)?;
            return Some((primary.cols.iter().map(|&c| self.table.cols[c].0.clone()).collect(), vec![primary.seq]));
        }
        let mut set: Vec<usize> =
            to.iter().map(|n| self.table.cols.iter().position(|(c, _)| c == n)).collect::<Option<_>>()?;
        set.sort_unstable();
        set.dedup();
        if set.len() != to.len() {
            return None;
        }
        let tied: Vec<u64> = self
            .keys
            .iter()
            .filter(|k| {
                let mut c = k.cols.clone();
                c.sort_unstable();
                k.enforced && c == set
            })
            .map(|k| k.seq)
            .collect();
        (!tied.is_empty()).then(|| (to.to_vec(), tied))
    }

    fn finish(self) -> Table {
        let Building {
            mut table,
            not_null,
            defaults,
            domain_default,
            domain_may_default,
            mut keys,
            inherited,
            checks,
            partitioned,
            ..
        } = self;
        // What holds the rows to something and is no constraint of the table's own ([`Stated`]).
        if inherited {
            let what = "another table inherits from it: its rows are that table's too, and none of its own \
                        constraints is read";
            table.stated.other.push((what.to_string(), 1));
        }
        if partitioned {
            let what = "it is partitioned: each of its rows is one of a partition, within that partition's bounds";
            table.stated.other.push((what.to_string(), 1));
            table.stated.partitioned = true;
        }
        if table.has_trigger {
            let what = "a trigger or a rule on it, which may refuse a row or store another";
            table.stated.other.push((what.to_string(), 1));
        }
        // A child table has the columns its own statement adds, and a partition may compute a
        // generated column by another expression than the partitioned table's. A column of the
        // partitioned table that is not generated is not generated in a partition either.
        table.stated.generated_unseen = inherited || (partitioned && !table.stated.generated.is_empty());
        // The keys the provers read; the rest were kept for the foreign keys tied to them.
        keys.retain(|k| k.prover);
        // A table another inherits from is read with its children's rows, which a `NO INHERIT`
        // `CHECK` does not hold.
        table.checks = if inherited { Vec::new() } else { checks };
        let in_primary = |i: usize| keys.iter().any(|k| k.primary && k.cols.contains(&i));
        table.nullable = (0..table.cols.len()).map(|i| inherited || !(not_null[i] || in_primary(i))).collect();
        table.row_determined = defaults
            .iter()
            .zip(&domain_default)
            .map(|(d, from_domain)| match d {
                ColumnDefault::Absent => !from_domain,
                ColumnDefault::Own { stable, .. } => *stable,
                ColumnDefault::Generated => false,
            })
            .collect();
        table.omitted = defaults
            .into_iter()
            .zip(domain_may_default)
            .map(|(d, from_domain)| match d {
                ColumnDefault::Absent if !from_domain => Omitted::Null,
                ColumnDefault::Own { stated: Some(e), .. } => Omitted::Value(e),
                ColumnDefault::Absent | ColumnDefault::Own { .. } | ColumnDefault::Generated => Omitted::Unknown,
            })
            .collect();
        // Two spellings of one key are one key. Order-preserving, so the emitted schema is stable.
        let mut unique: Vec<Vec<usize>> = Vec::new();
        for k in keys.iter().filter(|k| k.enforced && !inherited) {
            let mut sorted = k.cols.clone();
            sorted.sort_unstable();
            if !unique.iter().any(|u| {
                let mut u = u.clone();
                u.sort_unstable();
                u == sorted
            }) {
                unique.push(k.cols.clone());
            }
        }
        table.keys = unique;
        table.primary_key = keys
            .iter()
            .find(|k| k.primary && k.enforced && !inherited)
            .map(|k| k.cols.clone())
            .unwrap_or_default();
        // One heap, where the table keeps its declared keys and is not its partitions' rows.
        table.ctid = if inherited || partitioned { Ctid::Tid } else { Ctid::Key };
        table
    }
}

/// A constraint's or an index's name as Postgres compares it: an unquoted one folded to lower case, a
/// quoted one as written, so `"Ix"` and `ix` are two indexes. Lower-casing both would make them one,
/// and an `ADD CONSTRAINT … USING INDEX "Ix"` could take `ix`'s key.
fn key_name(id: &sqlparser::ast::Ident) -> String {
    crate::dml::fold_ident(id)
}

/// The last part of a name, as [`key_name`] folds it: an index's name as [`Key`] keeps it.
fn last_name(n: &ObjectName) -> Option<String> {
    n.0.last().and_then(|p| p.as_ident()).map(key_name)
}

/// Why a DDL that holds the statement `d` is not read, if it is not ([`Catalog::unsupported`]).
///
/// The reader follows a DDL that declares and adds: `CREATE`, `ALTER TABLE … ADD CONSTRAINT`, the
/// operations that set a fact or change nothing it reads. It does not follow one that takes back
/// or moves what an earlier statement declared, and such a DDL is refused whole, whichever tables
/// a pair reads:
///
/// * every `DROP`, of any kind of object, with or without `IF EXISTS` or `CASCADE`;
/// * an `ALTER TABLE` that drops a constraint or a column, renames the table, a column or a
///   constraint, or moves the table to another schema;
/// * an `ALTER` of any other kind of object that renames it, moves it or drops a part of it;
/// * an `ALTER TABLE IF EXISTS`, which Postgres runs or skips by a lookup the reader does not make
///   (#368);
/// * `DO` and `CALL`, which run code that may do any of these.
///
/// Following them is where the reader was wrong: a constraint name a cascade had dropped and a
/// later statement reused (#374), an index's key renamed by a constraint's rename (#371), a
/// schema dropped with its tables. Refusing costs the pairs over such a DDL and no other: a
/// schema dump has none of these, unless it was asked to clean first (`pg_dump --clean`).
///
/// `ALTER TABLE … ALTER COLUMN … DROP NOT NULL` and `DROP DEFAULT` drop a fact and no object, and
/// are read. A parsed `ALTER TABLE` is asked by its operations. Any other statement is asked by
/// its words (`rejected_ddl::unsupported`), as one the parser rejected is, so that a statement
/// the parser learns to read is not one this stops asking.
pub fn unsupported_ddl(d: &Ddl) -> Option<String> {
    use AlterTableOperation as Op;
    // A name Postgres cuts may be another name to it (#370), whatever the statement does.
    let text = match d {
        Ddl::Rejected(sql) => sql.to_string(),
        Ddl::Parsed(st) => st.to_string(),
    };
    if let Some(why) = crate::lower::long_identifier(&text) {
        return Some(why);
    }
    match d {
        Ddl::Rejected(sql) => crate::rejected_ddl::unsupported(sql),
        // What a DDL is made of, and a pair file's own two statements.
        Ddl::Parsed(
            Statement::CreateTable(_)
            | Statement::CreateIndex(_)
            | Statement::CreateView(_)
            | Statement::Query(_)
            | Statement::Insert(_)
            | Statement::Update { .. }
            | Statement::Delete(_),
        ) => None,
        Ddl::Parsed(Statement::AlterTable(at)) => {
            let changes = at.operations.iter().find_map(|op| match op {
                Op::DropConstraint { .. } => Some("DROP CONSTRAINT".to_string()),
                Op::DropColumn { .. } => Some("DROP COLUMN".to_string()),
                Op::DropPrimaryKey { .. } => Some("DROP PRIMARY KEY".to_string()),
                Op::DropForeignKey { .. } => Some("DROP FOREIGN KEY".to_string()),
                Op::DropIndex { .. } => Some("DROP INDEX".to_string()),
                Op::RenameTable { .. } => Some("RENAME TO".to_string()),
                Op::RenameColumn { .. } => Some("RENAME COLUMN".to_string()),
                Op::RenameConstraint { .. } => Some("RENAME CONSTRAINT".to_string()),
                // Any other operation by its first words, so that one the parser learns to read
                // (`SET SCHEMA`, which it rejects today) is asked as the rejected statement was.
                // `ALTER COLUMN … DROP NOT NULL` starts with `ALTER`.
                other => {
                    let text = other.to_string().to_ascii_uppercase();
                    let mut words = text.split_whitespace();
                    match (words.next(), words.next()) {
                        (Some(w @ ("DROP" | "RENAME" | "SWAP" | "CHANGE")), _) => Some(w.to_string()),
                        (Some("SET"), Some("SCHEMA")) => Some("SET SCHEMA".to_string()),
                        _ => None,
                    }
                }
            });
            match changes {
                Some(op) => Some(crate::rejected_ddl::changes_what_was_declared(&format!("ALTER TABLE ... {op}"))),
                None if at.if_exists => {
                    Some(crate::rejected_ddl::runs_only_where_its_table_exists("ALTER TABLE IF EXISTS"))
                }
                None => None,
            }
        }
        Ddl::Parsed(other) => crate::rejected_ddl::unsupported(&other.to_string()),
    }
}

/// Whether `st` is a statement whose whole effect on a table's `CHECK`s and `FOREIGN KEY`s
/// [`build`] follows ([`Builder::modelled`]): a `CREATE TABLE` of a permanent table that lists its
/// columns, with its column and table constraints; `CREATE INDEX`; an `ALTER TABLE` that adds or
/// validates constraints; and a query or a DML statement, which a pair file's two are. A
/// statement of these that names no relation the reader has is caught where it is read. A DDL
/// with a statement that drops or renames is not read at all ([`unsupported_ddl`]).
///
/// The first three are followed whole only when what they run is known ([`calls_only_known`]):
/// a `CHECK`, a `DEFAULT`, a generated column and an index expression run when a row is written,
/// and a call there can do what a statement does (#375).
///
/// ```sql
/// CREATE TABLE customers (id INTEGER PRIMARY KEY);
/// CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id));
/// -- the reference is carried. Add any other statement, and it is not:
/// CREATE RULE keep AS ON DELETE TO orders WHERE old.id > 0 DO INSTEAD NOTHING;
/// ```
pub fn modelled(st: &Statement) -> bool {
    let shape = modelled_shape(st);
    shape && (!matches!(st, Statement::CreateTable(_) | Statement::CreateIndex(_) | Statement::AlterTable(_)) || calls_only_known(st))
}

/// The functions a `CHECK` may call and still be one a prover is given (`lib::immutable_check`):
/// ones Postgres marks `IMMUTABLE`, whose value is the same on every call.
pub(crate) const IMMUTABLE_FUNCTIONS: [&str; 24] = [
    "abs", "length", "char_length", "character_length", "octet_length", "lower", "upper", "btrim", "ltrim", "rtrim",
    "coalesce", "nullif", "greatest", "least", "round", "floor", "ceil", "ceiling", "mod", "sign", "position", "strpos",
    "substr", "replace",
];

/// The other functions a statement the reader follows whole may call ([`calls_only_known`]): the
/// built-ins a `DEFAULT` commonly calls, each of which changes no setting and writes no row. They
/// read the clock, the session's user and schema, a sequence or a random source, which is why they
/// are not [`IMMUTABLE_FUNCTIONS`], but whatever they return the constraints still hold of the row.
const SETTING_FREE_FUNCTIONS: [&str; 38] = [
    "now", "clock_timestamp", "statement_timestamp", "transaction_timestamp", "timeofday", "current_timestamp",
    "current_date", "current_time", "localtime", "localtimestamp", "current_user", "session_user", "user",
    "current_role", "current_schema", "current_catalog", "timezone", "date_part", "date_trunc", "age", "to_char",
    "to_timestamp", "to_date", "make_date", "make_timestamp", "make_interval", "nextval", "currval", "random",
    "gen_random_uuid", "uuid_generate_v1", "uuid_generate_v1mc", "uuid_generate_v4", "md5", "concat", "concat_ws",
    "json_build_object", "jsonb_build_object",
];

/// Whether every expression of `st` runs only what the reader knows (#375): no call but of a
/// function of [`IMMUTABLE_FUNCTIONS`] or [`SETTING_FREE_FUNCTIONS`], unqualified or in
/// `pg_catalog`, its name compared as Postgres folds it (so a quoted `"LOWER"` is a function of
/// the user's); no subquery; no operator of the user's. A call of `set_config` in a `CHECK` or a
/// `DEFAULT` turns off the triggers that check a reference for the rest of the session, so the
/// row it writes need not meet it.
fn calls_only_known(st: &Statement) -> bool {
    use sqlparser::ast::{BinaryOperator, InTarget};
    use std::ops::ControlFlow;
    visit_expressions(st, |e| match e {
        Expr::Subquery(_)
        | Expr::Exists { .. }
        | Expr::In { target: InTarget::Subquery(_) | InTarget::Table { .. }, .. }
        | Expr::BinaryOp { op: BinaryOperator::Custom(_) | BinaryOperator::PGCustomBinaryOperator(_), .. } => {
            ControlFlow::Break(())
        }
        Expr::Function(f) if !known_function(&f.name) => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    })
    .is_continue()
}

/// Whether `name` is a function of [`IMMUTABLE_FUNCTIONS`] or [`SETTING_FREE_FUNCTIONS`],
/// unqualified or in `pg_catalog`, its parts folded as Postgres folds them.
fn known_function(name: &ObjectName) -> bool {
    let parts: Option<Vec<String>> = name.0.iter().map(|p| p.as_ident().map(crate::dml::fold_ident)).collect();
    let known = |n: &str| IMMUTABLE_FUNCTIONS.contains(&n) || SETTING_FREE_FUNCTIONS.contains(&n);
    match parts.as_deref() {
        Some([n]) => known(n),
        Some([s, n]) => s == "pg_catalog" && known(n),
        _ => false,
    }
}

/// [`modelled`], by the statement's kind and form alone.
fn modelled_shape(st: &Statement) -> bool {
    use AlterTableOperation as Op;
    match st {
        Statement::CreateTable(ct) => {
            let like = ct.columns.iter().any(|c| c.name.quote_style.is_none() && c.name.value.eq_ignore_ascii_case("like"));
            let temp = created_at(&ct.name, ct.temporary).is_none_or(|(_, temp)| temp);
            !temp
                && !like
                && !ct.columns.is_empty()
                && ct.query.is_none()
                && ct.like.is_none()
                && ct.clone.is_none()
                && ct.inherits.is_none()
                && ct.partition_by.is_none()
                && ct.partition_of.is_none()
        }
        Statement::CreateIndex(_) => true,
        Statement::AlterTable(at) => {
            !at.only
                && at.operations.iter().all(|op| matches!(op, Op::AddConstraint { .. } | Op::ValidateConstraint { .. }))
        }
        // A pair file's two queries come with its DDL, and a row they write meets every constraint.
        Statement::Query(_) | Statement::Insert(_) | Statement::Update { .. } | Statement::Delete(_) => true,
        _ => false,
    }
}

/// An `ALTER TABLE` operation that cannot lose a fact the catalog holds: an added constraint or
/// `NOT NULL`, and what [`changes_nothing_read`] lists.
fn only_adds_facts(op: &AlterTableOperation) -> bool {
    matches!(
        op,
        AlterTableOperation::AddConstraint { .. }
            | AlterTableOperation::AlterColumn { op: AlterColumnOperation::SetNotNull, .. }
    ) || changes_nothing_read(op)
}

/// The columns, by their place among `columns`, that the generation expression `e` names. Every
/// column where it names something that is none of them, or reads one in a way this does not
/// follow (a qualified name, a subquery): Postgres takes neither in a generation expression, so
/// nothing is known of a statement that has one.
fn generated_from(e: &Expr, columns: &[ColumnDef]) -> Vec<usize> {
    use std::ops::ControlFlow;
    let mut named = Vec::new();
    let all = visit_expressions(e, |x| {
        let place = match x {
            Expr::Identifier(c) => {
                let c = crate::dml::fold_ident(c);
                columns.iter().position(|d| crate::dml::fold_ident(&d.name) == c)
            }
            Expr::CompoundIdentifier(_)
            | Expr::QualifiedWildcard(..)
            | Expr::Wildcard(_)
            | Expr::Subquery(_)
            | Expr::Exists { .. } => None,
            _ => return ControlFlow::Continue(()),
        };
        match place {
            Some(k) => {
                named.push(k);
                ControlFlow::Continue(())
            }
            None => ControlFlow::Break(()),
        }
    })
    .is_break();
    if all {
        return (0..columns.len()).collect();
    }
    named.sort_unstable();
    named.dedup();
    named
}

/// An `ALTER TABLE` operation that changes nothing the catalog reads: ownership, constraint
/// validation, triggers, rules, row security, replication and logging.
fn changes_nothing_read(op: &AlterTableOperation) -> bool {
    use AlterTableOperation as Op;
    matches!(
        op,
        Op::OwnerTo { .. }
            | Op::ValidateConstraint { .. }
            | Op::EnableTrigger { .. }
            | Op::DisableTrigger { .. }
            | Op::EnableAlwaysTrigger { .. }
            | Op::EnableReplicaTrigger { .. }
            | Op::EnableRule { .. }
            | Op::DisableRule { .. }
            | Op::EnableAlwaysRule { .. }
            | Op::EnableReplicaRule { .. }
            | Op::EnableRowLevelSecurity
            | Op::DisableRowLevelSecurity
            | Op::ForceRowLevelSecurity
            | Op::NoForceRowLevelSecurity
            | Op::ReplicaIdentity { .. }
            | Op::SetLogged
            | Op::SetUnlogged
    )
}

/// Whether a column's declaration makes it `NOT NULL` without saying so: a `SERIAL`, which is
/// shorthand for `integer NOT NULL DEFAULT nextval(…)`, or an identity column. A stored generated
/// column is not, and neither is a `DEFAULT nextval(…)` alone.
///
/// The `SERIAL` test is Postgres's, not [`column_default`]'s looser one, since claiming a `NOT NULL`
/// is the unsound direction: the type is one unqualified name, folded as an identifier, so `SERIAL`
/// and `"serial"` are one and a quoted `"SERIAL"` names some other type.
fn implies_not_null(c: &ColumnDef) -> bool {
    let serial = match &c.data_type {
        DataType::Custom(name, modifiers) if modifiers.is_empty() => match name.0.as_slice() {
            [ObjectNamePart::Identifier(id)] => matches!(
                crate::dml::fold_ident(id).as_str(),
                "serial" | "serial2" | "serial4" | "serial8" | "smallserial" | "bigserial"
            ),
            _ => false,
        },
        _ => false,
    };
    serial
        || c.options.iter().any(|o| {
            matches!(
                o.option,
                ColumnOption::Generated {
                    generated_as: GeneratedAs::Always | GeneratedAs::ByDefault,
                    generation_expr: None,
                    ..
                }
            )
        })
}

/// What an `INSERT` that omits the column stores, by its own declaration.
///
/// See [`Table::row_determined`] for what reads it and why the direction of the answer is the
/// soundness question: anything not recognised here as the same for every row is not.
fn column_default(c: &ColumnDef, declared: &str) -> ColumnDefault {
    // `GENERATED ... AS IDENTITY` is a sequence. `GENERATED ... AS (expr) STORED` really is a
    // function of the row, but nothing in the corpus needs the distinction and refusing both keeps
    // the rule one line long.
    if c.options.iter().any(|o| matches!(o.option, ColumnOption::Generated { .. })) {
        return ColumnDefault::Generated;
    }
    // `SERIAL` and friends are sugar for a `nextval()` default, and sqlparser keeps them as a custom
    // type name rather than desugaring them, so the type has to be read as well as the options.
    // Postgres reads the name quoted or not (`"serial"` is one), so the quotes are dropped.
    let ty = c.data_type.to_string().replace('"', "").to_lowercase();
    if matches!(ty.as_str(), "serial" | "serial2" | "serial4" | "serial8" | "smallserial" | "bigserial") {
        return ColumnDefault::Own { stable: false, stated: None };
    }
    match c.options.iter().find_map(|o| match &o.option {
        ColumnOption::Default(e) => Some(e),
        _ => None,
    }) {
        Some(e) => own_default(e, declared),
        None => ColumnDefault::Absent,
    }
}

/// The default `e` of a column whose type the DDL spells `declared`.
fn own_default(e: &Expr, declared: &str) -> ColumnDefault {
    ColumnDefault::Own { stable: stable_default(e), stated: stated_default(e, declared).then(|| Box::new(e.clone())) }
}

/// A `DEFAULT` expression that takes the same value for every row of one statement.
fn stable_default(e: &Expr) -> bool {
    match e {
        Expr::Value(_) => true,
        // A cast or a sign over a literal is still a literal; neither reads the row.
        Expr::UnaryOp { expr, .. } | Expr::Cast { expr, .. } => stable_default(expr),
        // The clock functions take one value per statement, and the pipeline already treats such a
        // value as a constant shared by both sides -- that is what makes `reflexive` sound on a
        // query containing `now()`. Anything else that is called per row -- `nextval`,
        // `gen_random_uuid`, `random` -- is a function of position rather than of the row.
        Expr::Function(f) => {
            let no_args = match &f.args {
                FunctionArguments::None => true,
                FunctionArguments::List(l) => l.args.is_empty(),
                FunctionArguments::Subquery(_) => false,
            };
            no_args
                && matches!(
                    obj_name(&f.name).to_lowercase().as_str(),
                    "now"
                        | "current_timestamp"
                        | "current_date"
                        | "current_time"
                        | "localtimestamp"
                        | "localtime"
                        | "transaction_timestamp"
                        | "statement_timestamp"
                )
        }
        _ => false,
    }
}

/// A `DEFAULT` expression that, written in a row of an `INSERT` in the default's place, stores the
/// value the default stores ([`Omitted::Value`]). `declared` is the column's type as the DDL
/// spells it.
///
/// More than [`stable_default`] asks, because Postgres reads part of a default when the DDL runs
/// and the rest when a row is stored. A string literal is read as the type it is coerced to --
/// the type a cast over it names, and without one the column's -- by that type's input function,
/// when the statement is parsed: the `CREATE TABLE` for a default, the `INSERT` for a cell. So
/// `DEFAULT 'now'` for a timestamp column is the time the table was made, `'today'` for a date
/// column the day it was made, and a time without a zone is read in the zone of the session that
/// made the table. Such a string is the same value in both places only where the input reads
/// nothing but the string ([`input_reads_the_string_alone`]). Everything else of the expression is
/// evaluated when the row is stored, in both places: a number, a boolean and NULL are themselves,
/// a cast of a value that has a type is a function call, a clock function reads the statement's
/// clock, and the assignment to the column's type is applied to the result.
fn stated_default(e: &Expr, declared: &str) -> bool {
    use sqlparser::ast::{UnaryOperator, Value};
    let plain = input_reads_the_string_alone;
    let string = |v: &Value| {
        matches!(v, Value::SingleQuotedString(_) | Value::DollarQuotedString(_) | Value::EscapedStringLiteral(_))
    };
    // A literal that is a value of a type as written, or a sign over one.
    fn typed(e: &Expr) -> bool {
        match e {
            Expr::Value(v) => matches!(v.value, Value::Number(..) | Value::Boolean(_) | Value::Null),
            Expr::UnaryOp { op: UnaryOperator::Plus | UnaryOperator::Minus, expr } => typed(expr),
            _ => false,
        }
    }
    match e {
        Expr::Value(v) if string(&v.value) => plain(declared),
        Expr::Cast { expr, data_type, .. } => match &**expr {
            Expr::Value(v) if string(&v.value) => plain(&data_type.to_string()),
            // The cast of a typed value is evaluated with the row, whatever its target.
            inner => stated_default(inner, declared),
        },
        Expr::Function(_) => stable_default(e),
        _ => typed(e),
    }
}

/// Whether the input function of the type spelled `ty` reads nothing but the string it is given:
/// no clock, no setting of the session, no name of the catalog. An allowlist, because the direction
/// that matters is the other one: an integer, a numeric, a float, a string, a boolean, `json`,
/// `jsonb` and `uuid`, and an array of one of them, whose input reads each element as its type does.
/// A date or a time of any kind is not one (`'now'`, `'today'`, a time zone, `DateStyle`), nor is a
/// range or a row over one, `money` (the locale), or a type that names an object (`regclass`).
fn input_reads_the_string_alone(ty: &str) -> bool {
    use crate::types::{scalar_class, Scalar};
    let name = crate::infer::canon_type_name(ty);
    let element = name.trim_end_matches("[]").trim_end();
    match scalar_class(element) {
        Some(Scalar::Int | Scalar::Numeric | Scalar::Float | Scalar::Str | Scalar::Bool) => true,
        Some(Scalar::Binary | Scalar::Oid) => false,
        None => matches!(element, "json" | "jsonb" | "uuid"),
    }
}

/// Append the Postgres system columns the queries actually name to every table in the catalog.
///
/// A schema check that reads [`SYSTEM_COLUMNS`] treats a table as having `ctid` whether or not the
/// DDL says so. Without this the resolver did not, so real pairs refused on `unresolved column
/// ctid` against a schema that had, in the same binary, just been certified complete. That
/// asymmetry between two instruments reading one catalog is what this closes.
///
/// Appending to *every* table rather than to the one the reference belongs to is deliberate. It
/// needs no attribution pass, so it behaves the same in all three [`crate::CatalogSource`] modes,
/// and the extra column is unobservable: nothing constrains it, and `n_declared` keeps it out of
/// `*`. A pair that names no system column gets a byte-identical catalog.
///
/// Every choice below takes the conservative direction, for the reason [`crate::infer`]'s
/// `build_inferred` states: nullability and keys both *shrink* the space of instances the prover
/// quantifies over, so inventing either could turn a non-equivalence into a proof. A system column
/// is nullable, no key, and of the opaque sort that supports equality and nothing else, which costs
/// completeness and cannot cost soundness.
///
/// `ctid` is more than that where the DDL shows it ([`Ctid`]). On a table the DDL creates it is a
/// `tid` and never NULL, so `ctid::text` is a function of it and `ctid IN (...)` is never unknown
/// for want of a value. On one whose scans read one heap it is a key as well: `DELETE FROM t
/// WHERE ctid IN (SELECT ctid FROM t WHERE p)` deletes the rows `DELETE FROM t WHERE p` does,
/// and a join of the table to itself on `ctid` is the table. The other five are left as they
/// were: `xmin` and its kin are a transaction's and a command's numbers, of which the plan says
/// nothing, and `tableoid` names an object.
pub fn add_system_columns(cat: &mut Catalog, queries: &[Query]) {
    let mut named = [false; SYSTEM_COLUMNS.len()];
    for q in queries {
        let _ = visit_expressions(q, |e| {
            let ident = match e {
                Expr::Identifier(id) => Some(&id.value),
                Expr::CompoundIdentifier(parts) => parts.last().map(|p| &p.value),
                _ => None,
            };
            if let Some(n) = ident {
                if let Some(i) = SYSTEM_COLUMNS.iter().position(|s| n.eq_ignore_ascii_case(s)) {
                    named[i] = true;
                }
            }
            std::ops::ControlFlow::<()>::Continue(())
        });
    }
    // In `SYSTEM_COLUMNS` order, not the order the queries happened to mention them: the emitted
    // schema is compared byte-for-byte across runs, and column order must not depend on query text.
    for t in &mut cat.tables {
        for (i, s) in SYSTEM_COLUMNS.iter().enumerate() {
            // `!named[i]`: only what the pair reads, so an untouched pair keeps its exact catalog.
            // The second test is for a synthesized catalog, which can already hold the name.
            if !named[i] || t.cols.iter().any(|(c, _)| c == s) {
                continue;
            }
            // The place of a row of a table the DDL creates, and the key of one heap's rows.
            let tid = *s == "ctid" && t.ctid != Ctid::Unknown;
            if tid && t.ctid == Ctid::Key {
                t.keys.push(vec![t.cols.len()]);
            }
            let ty = if tid { with_declared(IDENTITY_OPAQUE.to_string(), "tid") } else { Ty::Opaque.sql().to_string() };
            t.cols.push((s.to_string(), ty));
            t.declared_types.push(String::new());
            t.limits.push(None);
            t.nullable.push(!tid);
            t.opaque_identity.push(tid);
            // A system column is never written, so no `INSERT` can omit it; the value is the
            // conservative one either way.
            t.row_determined.push(false);
            t.omitted.push(Omitted::Unknown);
            t.collations.push(Collation::Default);
        }
    }
}

/// #373. Beside `--ddl` the schema is the schema file's, and the pair file holds the pair: its
/// last two statements. A statement before them is one a database ran between the schema file and
/// the pair, and the reader does not read it, so such a pair file is refused, where it used to be
/// dropped without a word: `ALTER TABLE p DROP CONSTRAINT p_pkey` there left `p` its key. One kind
/// is still passed over: a `CREATE TABLE` of a permanent table that lists its own columns, at a
/// name the schema file declares (`schema`), which the schema file's declaration stands for. A
/// query or a DML statement is left to the count of the pair's statements, which refuses a third
/// ([`collect_queries`]).
pub fn check_pair_file_beside_ddl(statements: &[Statement], schema: &Catalog) -> Result<()> {
    let before = statements.len().saturating_sub(2);
    for st in &statements[..before] {
        let stood_for = match st {
            Statement::Query(_)
            | Statement::Insert(_)
            | Statement::Update { .. }
            | Statement::Delete(_)
            | Statement::Merge(_) => true,
            Statement::CreateTable(ct) => {
                let like = ct.columns.iter().any(|c| c.name.quote_style.is_none() && c.name.value.eq_ignore_ascii_case("like"));
                let permanent = created_at(&ct.name, ct.temporary).is_some_and(|(_, temp)| !temp);
                let declared = rel_path(&ct.name).is_some_and(|p| schema.find(&p).is_some() || schema.unread.contains(&p));
                permanent
                    && declared
                    && !like
                    && !ct.columns.is_empty()
                    && ct.query.is_none()
                    && ct.like.is_none()
                    && ct.clone.is_none()
                    && ct.inherits.is_none()
                    && ct.partition_of.is_none()
            }
            _ => false,
        };
        if !stood_for {
            // The statement's kind: its first word, its modifiers, and the word after them
            // (`CREATE TEMPORARY TABLE`, `ALTER TABLE`, `INSERT INTO`).
            const MODIFIERS: [&str; 10] =
                ["TEMP", "TEMPORARY", "UNIQUE", "UNLOGGED", "MATERIALIZED", "OR", "REPLACE", "GLOBAL", "LOCAL", "FOREIGN"];
            let text = st.to_string().to_ascii_uppercase();
            let mut words = text.split_whitespace();
            let mut head: Vec<&str> = words.next().into_iter().collect();
            for w in words {
                head.push(w);
                if !MODIFIERS.contains(&w) {
                    break;
                }
            }
            return Err(unsupported(format!(
                "{} in the pair file beside --ddl: the schema is the schema file's, and a statement before \
                 the pair's two is not read",
                head.join(" ")
            )));
        }
    }
    Ok(())
}

/// Collect the (exactly two) queries the input is a pair of.
///
/// Anything that is not a query is dropped here rather than refused by name: by the time this runs the
/// DML reduction has already turned every `DELETE`/`UPDATE` pair into a pair of queries and refused
/// the shapes it cannot, so what is left to drop is the `CREATE TABLE`s. A `MERGE` has no reduction;
/// Postgres runs it, so it is refused by name rather than counted as a missing query.
pub fn collect_queries(statements: Vec<Statement>) -> Result<Vec<Query>> {
    if statements.iter().any(|st| matches!(st, Statement::Merge(_))) {
        return Err(unsupported("MERGE"));
    }
    let queries: Vec<Query> = statements
        .into_iter()
        .filter_map(|st| match st {
            Statement::Query(q) => Some(*q),
            _ => None,
        })
        .collect();
    if queries.len() != 2 {
        return Err(schema(format!("expected 2 queries, got {}", queries.len())));
    }
    Ok(queries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlparser::parser::Parser;

    fn cat(ddl: &str) -> Catalog {
        crate::pgddl::parse_provided_schema(ddl)
    }

    /// A relation's name as a query spells it.
    fn name(sql: &str) -> ObjectName {
        Parser::new(&crate::DIALECT).try_with_sql(sql).unwrap().parse_object_name(false).unwrap()
    }

    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    /// What an `INSERT` that omits a column stores in it is given only where the default written
    /// in the row would store the same: a string that a date or a time type reads is read when
    /// the DDL runs (`'now'` is the time the table was made), so it is not.
    #[test]
    fn an_omitted_columns_value_is_given_where_the_row_would_store_the_same() {
        let omitted = |column: &str| {
            let c = cat(&format!("CREATE TABLE t (id INTEGER, a {column});"));
            let t = c.tables.iter().find(|t| t.name == "t").expect("t is read");
            (t.omitted[1].clone(), t.row_determined[1])
        };
        for column in [
            "INTEGER DEFAULT 7",
            "INTEGER DEFAULT -7",
            "INTEGER DEFAULT '7'",
            "NUMERIC(8,2) DEFAULT 7.555",
            "TEXT DEFAULT 'now'",
            "VARCHAR(8) DEFAULT 'x'::text",
            "BOOLEAN DEFAULT true",
            "TEXT DEFAULT NULL",
            "TEXT DEFAULT 7",
            "JSONB DEFAULT '{}'::jsonb",
            "JSONB DEFAULT '{}'",
            "TEXT[] DEFAULT '{}'",
            "UUID DEFAULT '00000000-0000-0000-0000-000000000000'",
            "DOUBLE PRECISION DEFAULT '0.5'",
            "TIMESTAMPTZ DEFAULT now()",
            "DATE DEFAULT CURRENT_DATE",
            "DATE DEFAULT now()::date",
            "TIMESTAMPTZ DEFAULT NULL::timestamptz",
        ] {
            let (value, row_determined) = omitted(column);
            assert!(matches!(value, Omitted::Value(_)), "{column}: {value:?}");
            assert!(row_determined, "{column}");
        }
        // The same for every row of a statement, and not what the row would store.
        for column in [
            "TIMESTAMPTZ DEFAULT 'now'",
            "TIMESTAMP DEFAULT '2020-01-01 00:00:00'",
            "DATE DEFAULT 'today'",
            "DATE DEFAULT '2020-01-01'::date",
            "TEXT DEFAULT 'now'::timestamptz",
            "TIMESTAMPTZ[] DEFAULT '{now}'",
            "INTERVAL DEFAULT '1 day'",
            "TEXT DEFAULT -'7'",
            "BYTEA DEFAULT 'x'",
            "CHAR(3) DEFAULT 'x'",
        ] {
            let (value, row_determined) = omitted(column);
            assert_eq!(value, Omitted::Unknown, "{column}");
            assert!(row_determined, "{column}");
        }
        // Not the same for every row.
        for column in ["SERIAL", "UUID DEFAULT gen_random_uuid()", "INTEGER GENERATED ALWAYS AS IDENTITY"] {
            assert_eq!(omitted(column), (Omitted::Unknown, false), "{column}");
        }
        assert_eq!(omitted("INTEGER"), (Omitted::Null, true));
        // A later statement sets, or drops, the default.
        let altered = |alter: &str| {
            let c = cat(&format!("CREATE TABLE t (id INTEGER, a DATE DEFAULT now());\nALTER TABLE t ALTER COLUMN a {alter};"));
            c.tables.iter().find(|t| t.name == "t").expect("t is read").omitted[1].clone()
        };
        assert_eq!(altered("SET DEFAULT 'today'"), Omitted::Unknown);
        assert!(matches!(altered("SET DEFAULT CURRENT_DATE"), Omitted::Value(_)));
        assert_eq!(altered("DROP DEFAULT"), Omitted::Null);
    }

    /// An `ALTER TABLE` operation [`unsupported_ddl`] has no arm for is asked by its first words.
    /// Postgres has no `SWAP WITH`, so no DDL reaches this today: it stands for an operation the
    /// parser learns to read, as `SET SCHEMA` would be.
    #[test]
    fn an_alter_table_operation_with_no_arm_is_asked_by_its_first_words() {
        let ask = |dialect: &dyn sqlparser::dialect::Dialect, sql: &str| {
            let st = crate::parse::sql(dialect, sql).unwrap().remove(0);
            unsupported_ddl(&Ddl::Parsed(&st))
        };
        let why = ask(&sqlparser::dialect::SnowflakeDialect {}, "ALTER TABLE t SWAP WITH u").expect("a swap is a rename");
        assert!(why.starts_with("ALTER TABLE ... SWAP in the DDL"), "{why}");
        // What starts with another word is not a drop, whatever it names.
        for kept in [
            "ALTER TABLE t ALTER COLUMN a DROP NOT NULL",
            "ALTER TABLE t ADD COLUMN rename integer",
            "ALTER TABLE t OWNER TO drop_owner",
        ] {
            assert_eq!(ask(&crate::DIALECT, kept), None, "{kept}");
        }
    }

    /// Each part folds as Postgres folds an identifier, and stays a part: the one-part `"s.t"` is not
    /// the two-part `s.t` (#203).
    #[test]
    fn a_path_folds_each_part() {
        assert_eq!(rel_path(&name(r#""S".t"#)), Some(path(&["S", "t"])));
        assert_eq!(rel_path(&name("S.T")), Some(path(&["s", "t"])));
        assert_eq!(rel_path(&name(r#""s"."t""#)), Some(path(&["s", "t"])));
        assert_eq!(rel_path(&name(r#""s.t""#)), Some(path(&["s.t"])));
        assert_eq!(label(&path(&["S", "t"])), "s.t");
        assert_eq!(display_path(&path(&["S", "t"])), r#""S".t"#);
        assert_eq!(display_path(&path(&["s", "t"])), "s.t");
    }

    /// A reference finds the table Postgres reads by it and no other: `"S".t` is not a declared
    /// `s.t`, nor `t` a declared `"T"` (#203).
    #[test]
    fn a_reference_finds_its_table_by_folded_parts() {
        let c = cat(r#"create table "s"."t" (a int); create table "T" (a int);"#);
        assert_eq!(c.find_name(&name("s.t")), Some(0));
        assert_eq!(c.find_name(&name("S.t")), Some(0), "an unquoted S folds to s");
        assert_eq!(c.find_name(&name(r#""s"."t""#)), Some(0));
        assert_eq!(c.find_name(&name(r#""S".t"#)), None);
        assert_eq!(c.find_name(&name(r#""T""#)), Some(1));
        assert_eq!(c.find_name(&name("t")), None);
        assert_eq!(c.find_name(&name("T")), None, "an unquoted T folds to t");
        assert!(c.declares(&name(r#""T""#)));
        assert!(!c.declares(&name("t")));
        assert!(!c.declares(&name(r#""S".t"#)));
    }

    /// A bare name resolves by whole folded parts: `"T"` is no `t`, the schema `"PUBLIC"` is not
    /// `public`, and the one-part `"s.t"` is no table named `t`.
    #[test]
    fn a_bare_name_resolves_by_whole_folded_parts() {
        let c = cat(r#"create table "s.t" (a int); create table x.v (a int);"#);
        assert_eq!(c.resolve_bare("t"), None, r#"the one-part "s.t" ends in .t but is not named t"#);
        assert_eq!(c.resolve_bare("s.t"), Some(0));
        assert_eq!(c.resolve_bare("v"), Some(1), "the one table named v, under any schema");
        assert_eq!(c.resolve_bare("V"), None);
        let c = cat(r#"create table "PUBLIC".u (a int); create table y.u (a int);"#);
        assert_eq!(c.resolve_bare("u"), None, r#""PUBLIC" is not public, so two schemas declare u"#);
        let c = cat("create table public.u (a int); create table y.u (a int);");
        assert_eq!(c.resolve_bare("u"), Some(0));
    }

    /// The qualified name the DDL gives a table it declared bare is recorded, once, and answers for
    /// that qualifier alone (#91). A table declared under a schema is found as written or through
    /// the bare fallback, and records nothing; nor does a name in a system schema.
    #[test]
    fn the_qualified_name_the_ddl_gives_a_bare_table_is_recorded() {
        let c = cat("create table t (a int); create index i on s.t (a); create index j on S.t (a);");
        assert_eq!(c.also, vec![path(&["s", "t"])]);
        assert!(c.also_named("t", &path(&["s"])));
        assert!(!c.also_named("t", &path(&["other"])));
        assert!(!c.also_named("t", &path(&["S"])), r#"the schema "S" is not s"#);
        assert!(!c.also_named("t", &path(&["db", "s"])));
        assert!(!c.also_named("T", &path(&["s"])));
        assert!(!c.also_named("u", &path(&["s"])));
        let c = cat("create table t (a int); create index i on db.s.t (a);");
        assert!(c.also_named("t", &path(&["db", "s"])));
        assert!(!c.also_named("t", &path(&["s"])));
        // An index the parser rejects names its table all the same, and gives no key.
        let c = cat("create table t (a int not null); create unique index i on only s.t using btree (a);");
        assert!(c.also_named("t", &path(&["s"])));
        assert!(c.tables[0].keys.is_empty());
        for ddl in [
            "create table t (a int); create index i on t (a);",
            "create table t (a int); create index i on pg_catalog.t (a);",
            "create table s.t (a int); create index i on s.t (a); create index j on x.t (a);",
            "create table public.t (a int); create index i on s.t (a);",
            r#"create table "T" (a int); create index i on s.t (a);"#,
        ] {
            assert!(cat(ddl).also.is_empty(), "{ddl}");
        }
        // So does a second qualifier: the table is in one schema.
        let c = cat("create table t (a int); create index i on s.t (a); create index j on s2.t (a);");
        assert_eq!(c.also, vec![path(&["s", "t"]), path(&["s2", "t"])]);
        assert!(!c.also_named("t", &path(&["s"])) && !c.also_named("t", &path(&["s2"])));
        // A second relation of the name, declared before or after, takes the answer back.
        let c = cat("create table t (a int); create index i on s.t (a); create table x.t (a int);");
        assert_eq!(c.also, vec![path(&["s", "t"])]);
        assert!(!c.also_named("t", &path(&["s"])));
    }

    /// A statement about `"T"` does not touch a declared `t`: neither a key `ALTER TABLE` adds nor a
    /// unique index is `t`'s (#203). An unquoted `T` is `t`.
    #[test]
    fn a_statement_about_a_quoted_name_leaves_the_folded_table_alone() {
        for ddl in [
            r#"create table t (a int not null); alter table "T" add primary key (a);"#,
            r#"create table t (a int not null); create unique index ix on "T" (a);"#,
        ] {
            assert!(cat(ddl).tables[0].keys.is_empty(), "{ddl}");
        }
        let c = cat("create table t (a int not null); alter table T add primary key (a);");
        assert_eq!(c.tables[0].keys, vec![vec![0]]);
    }

    /// A DDL with a rename is not read: its catalog has no table, and says why. A pair over it is
    /// refused (`Catalog::check_supported`).
    #[test]
    fn a_refused_ddl_has_no_table() {
        let c = cat(r#"create table s.t (a int primary key); alter table s.t rename to "U";"#);
        assert!(c.tables.is_empty() && c.unread.is_empty(), "{:?}", c.tables.iter().map(|t| &t.name).collect::<Vec<_>>());
        assert!(c.unsupported.as_deref().is_some_and(|why| why.contains("RENAME TO")), "{:?}", c.unsupported);
        assert!(c.check_supported().is_err());
    }

    /// Two tables whose labels are one are refused, though their paths are two.
    #[test]
    fn tables_one_up_to_case_are_refused() {
        for ddl in [
            r#"create table t (a int); create table "T" (a int);"#,
            r#"create table "s.t" (a int); create table s.t (a int);"#,
        ] {
            assert!(cat(ddl).check_case_collisions().is_err(), "{ddl}");
        }
        assert!(cat(r#"create table "T" (a int); create table s."T" (a int);"#).check_case_collisions().is_ok());
    }
}
