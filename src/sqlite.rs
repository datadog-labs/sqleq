// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The SQLite dialect: a pair written for SQLite 3.55, read as SQLite reads it or refused.
//!
//! Like [`crate::mysql`], this module has no lowering of its own. `read` admits the text through
//! a list of what it knows SQLite and the parser to read alike, and rewrites it into the tree the
//! one lowering reads as PostgreSQL; `check_plan` then walks the finished plan and refuses every
//! operation that SQLite does not compute as the plan says. Whatever is on neither list is
//! refused, by name (CONTRIBUTING, rule 1).
//!
//! # Typed rows
//!
//! SQLite stores a value of any class in any column. A proof in this dialect is about the
//! databases whose values are of the kind their column declares, or NULL ([`Kind`], by
//! [`kind_of`]):
//!
//! | declared type | a row holds | in the plan |
//! |---|---|---|
//! | a name with `INT` in it | a 64-bit integer | `INTEGER`, of 64 bits |
//! | `REAL`, `FLOAT`, `DOUBLE` | a float | the opaque type of PostgreSQL's `float8` |
//! | `TEXT`, `VARCHAR(n)`, `CHAR(n)` | a string of any length | `VARCHAR`, of no length |
//! | `DATE`, `DATETIME`, `TIMESTAMP` | a string that does not read as a number | `VARCHAR`, marked as declared a date |
//!
//! A table with a column of any other type is refused. `sqleq-fuzz --engine sqlite` draws its rows
//! by the same table, so a counterexample it finds is a database the proof is about.
//!
//! A column declared a date has `NUMERIC` affinity: SQLite compares it with a string that reads as
//! a number as with the number. So such a column is of a kind of its own here (`Of::Date`): a
//! string like any other to a function, and to a comparison what its affinity makes of the other
//! side.
//!
//! # What is read
//!
//! `CREATE TABLE` with columns of the types above, `NOT NULL`, `PRIMARY KEY`, `UNIQUE` and
//! `FOREIGN KEY`, `CREATE INDEX` over columns of such a table, and a pair of `SELECT` statements
//! over: one table, a chain of `JOIN ... ON`, `LEFT JOIN ... ON` and `CROSS JOIN`, or tables with
//! a comma between them; derived tables with an alias and non-recursive `WITH`; `WHERE`,
//! `GROUP BY`, `HAVING`, `DISTINCT`; `UNION`, `UNION ALL`, `INTERSECT` and `EXCEPT` written as
//! SQLite groups them; `IN` and `EXISTS`, and a subquery used as a value where it is an aggregate
//! over all its rows; comparisons between two values of one kind, and of two where the kinds and
//! the affinities say what SQLite makes of them (below); `AND`, `OR`, `NOT`, `IS [NOT] NULL`,
//! `BETWEEN`, `IN` over a list, `CASE`, `COALESCE` and `NULLIF` over one kind;
//! `COUNT`, `MIN`, `MAX`, and `SUM` and `AVG` of integers; a column outside the `GROUP BY` where
//! the keys make it one value in each group (`lower::determined`), which with no `GROUP BY` is
//! its `MIN` where it is a column of a table in the `FROM`; `ORDER BY`, with a NULL first in an
//! ascending order as SQLite has it; and `LIMIT n`, `LIMIT n OFFSET m` and `LIMIT m, n` with
//! their counts written out (`slice`), which keep the rows that order puts first, where the
//! order says which rows those are (`settled`).
//!
//! And SQLite's own spellings of these: `==`; `IIF`, a `CASE`; `IFNULL`, a `COALESCE` of two; a
//! name in double quotes that names nothing, a string (`quoted_strings`); and `VIRTUAL` and
//! `MATCH` where SQLite's grammar takes the word for a name (`guard`).
//!
//! # Numbers
//!
//! SQLite computes with integers of 64 bits and with floats, and what it computes is in the plan
//! under names of this dialect's own (`arith`, `negation`, `call`), each a function to
//! every prover and nothing more:
//!
//! * `+`, `-`, `*` and the negative of integers are the integer where 64 bits hold it, and past
//!   them a float. `/` cuts towards zero, `%` takes the sign of the dividend, and both are NULL of
//!   a zero divisor.
//! * Beside a float an integer is made one, and the operation is of two floats. An integer
//!   written out is the float written out, so `x * 100` and `x * 100.0` are one plan.
//! * `CAST(x AS REAL)`, `x * 1.0` and `ROUND(x)` of an integer are the float of it, and
//!   `CAST(x AS INTEGER)` the integer of a float. `AVG` of integers is the float of their sum over
//!   their count. `ROUND` of a float is a function of its own for each number of digits.
//! * A condition where a value stands is the integer 1 or 0, or NULL, and a number where a
//!   condition stands is true where it is not 0 (`mysql::as_integer`, `mysql::as_condition`):
//!   MySQL reads the two alike.
//!
//! A result of integer arithmetic is a whole number that SQLite holds as an integer or as a
//! float (`Of::Whole`). To a comparison the two are one number; to arithmetic they are not, so
//! arithmetic over such a result reads the arithmetic that made it (`member`), and what would
//! read the result by its value and compute with it is refused: a `/` or `%` of one, a `SUM` or
//! `AVG` of one, arithmetic over a column, a `CASE` or a call that returns one.
//!
//! # Strings
//!
//! SQLite's functions of strings are in the plan under names of this dialect's own as well
//! (`string_call`), each read where every argument that is to be a string is one:
//!
//! * `x LIKE 'pattern'` ignores the case of the ASCII letters and has no escape. It is the
//!   `LIKE` that tells case apart, of SQLite's `LOWER` of the value and of the pattern written
//!   in lower case, so patterns that differ in case alone are one plan.
//! * `LOWER`, `UPPER`, `LENGTH`, `INSTR`, `REPLACE`, `TRIM`, `LTRIM` and `RTRIM` are functions
//!   of their arguments; `||` of two strings is the provers' own.
//! * `SUBSTR`, also spelled `SUBSTRING`, is the provers' own where its start and its length are
//!   written out and neither is negative, where SQLite and PostgreSQL take the same characters,
//!   and a function of this dialect's from or for any other whole number.
//! * `CAST(x AS INTEGER)` and `CAST(x AS REAL)` of a string are the number it begins with, an
//!   integer or a float as the cast says.
//!
//! Each but `REPLACE` is NULL where an argument is and of no other arguments, which
//! `sqleq-solver` and `sqleq-cvc5` are told by name
//! (`solver::translate::is_sqlite_string_function`).
//!
//! # Dates
//!
//! SQLite has no type of dates. A column declared `DATE` or `DATETIME` holds a string, and the
//! date and time functions read strings (`date_call`):
//!
//! * `STRFTIME`, `DATE`, `TIME`, `DATETIME` and `JULIANDAY` are functions of their arguments: a
//!   time value, the modifiers after it and, of `STRFTIME`, the format before it. Each returns a
//!   string, `JULIANDAY` a float, and NULL of a NULL argument and of a string that is no time
//!   value, no modifier or no format, so the provers are told nothing of where one is NULL.
//! * `DATE(x)` of a time value alone is `STRFTIME` of it under `%Y-%m-%d`, and one plan with it.
//!   `TIME(x)` and `DATETIME(x)` are functions of their own: of the time value `subsec` they
//!   write the fraction of the second, which no format of theirs does.
//! * Arithmetic over `STRFTIME` under a format written out that writes digits alone (`%Y`, `%m`,
//!   `%d`, `%H`, `%M`, `%S`, `%j`, `%W`, `%w`) reads the integer the digits spell, which is the
//!   cast of the string to an integer: `STRFTIME('%Y', a) - STRFTIME('%Y', b)` is one plan with
//!   the difference of the two casts (`arithmetic_operand`). Not `%J` and not `%s`, which write a
//!   fraction of some arguments.
//!
//! A function of its arguments is what each of them is at one moment on one machine. SQLite
//! reads the clock where a time value is `now`, `subsec` or `subsecond` and where there is none,
//! and the time zone of the machine for the modifiers `localtime` and `utc`. A query that calls a
//! date function and writes one of those words out anywhere is refused (`clock_word`), with
//! `CURRENT_DATE`, `CURRENT_TIME` and `CURRENT_TIMESTAMP`. A query may still compute the word and
//! a column may hold it, and a proof says of the two queries only what holds at one moment on one
//! machine.
//!
//! # Two kinds in one comparison
//!
//! SQLite converts before it compares, by affinity: a column has the affinity of its declared
//! type, and a value that is computed or written out has none. Where one side is a column of
//! numbers or of dates and the other is not, a string on the other side is read as the number it
//! spells, where the whole of it spells one. Where one side is a column of strings and the other
//! has no affinity, a number there is written out as text. Then every number is below every
//! string, two numbers compare as numbers and two strings byte by byte.
//!
//! Over typed rows the two kinds and the two affinities say what that comes to (`settle`), and
//! the plan holds it in place of the comparison the lowering wrote, which is PostgreSQL's
//! (`check_plan`):
//!
//! * a comparison of two values of one kind, where the side SQLite converts is written out:
//!   `text_col = 1` is `text_col = '1'`, `int_col = ' 7 '` is `int_col = 7`, `int_col > '2.5'`
//!   and `int_col > 2.5` are `int_col > 2`, and `int_col = '2.5'` holds in no row;
//! * what holds wherever neither side is NULL, or nowhere, written `x = x` or `x <> x`, where one
//!   side stays a number and the other a string: `SUBSTR(text_col, 1, 4) = 2014` and
//!   `STRFTIME('%Y', date_col) > 2010`, where neither side is a column; `int_col < 'abc'`; a date
//!   column against any number, and against a string that spells one (`date_col >= '2020'`);
//! * the comparison of two strings the lowering wrote, of a date and a string: a string of a date
//!   column spells no number, so `=` and `<>` are of the two strings whatever SQLite converts, and
//!   so is an order where the date is computed or the string is written out and spells no number.
//!
//! `BETWEEN`, `IN` over a list of values written out and the `CASE` of a value compare as `<=`
//! and `=` do, and are read as the comparisons they are.
//!
//! What the rows decide is refused: a column of numbers against a string that is read or
//! computed, a number in one row and a string in the next; a column of strings against a number
//! that is computed, whose text the plan cannot write; an order of a date column and such a
//! string. So is what the dialect does not read exactly: a string that spells a number with an
//! exponent or in more digits than a number written out may have (`reads_as`); a float against a
//! column of strings that is below 0.001 or written in more than `TEXT_DIGITS` digits, since
//! SQLite 3.55 writes 17 digits of some such floats (`float_text`); and an integer against a
//! float that is not written out, which SQLite compares as the two numbers they are.
//!
//! The plan does not say everywhere whether a value is a column. A `CAST`, a column of a set
//! operation and `MIN` or `MAX` (which may stand for the first row of a sorted column) have an
//! affinity the audit does not follow (`Affinity::Unknown`), and a comparison of two kinds over
//! one is refused. Where the reader itself drops what tells a column from a value (a float times
//! `1.0` read as the float, a `CAST` of a number written out read as the number and one of a
//! float to REAL read as the float, a value read as a condition, an `IN` list with a member that
//! is not written out), every comparison of two kinds in the pair is refused (`unsettle`). The
//! float under such a `CAST` may be a column with no affinity, one of a derived table that
//! computes its value, where the `CAST` has the affinity of a float.
//!
//! # What is not, and why
//!
//! * **A primary key may hold NULL.** SQLite enforces `NOT NULL` on a `PRIMARY KEY` column only
//!   where it says so, or where the column is the table's `INTEGER PRIMARY KEY`, its row id. Any
//!   other primary key reaches the catalog as `UNIQUE`.
//! * **A column outside the `GROUP BY` whose rows differ in a group.** SQLite returns it from a
//!   row of its choice, and from a row that holds the extremum beside one `MIN` or `MAX`. The
//!   lowering reads the column only where the keys make it one value, and refuses the rest.
//! * **Two kinds outside a comparison, and in one the rows decide.** A `CASE`, a `COALESCE`, a
//!   `NULLIF`, an `IN` over a subquery or a set operation over values of two kinds returns or
//!   compares either, as it is, which the plan does not say. A comparison of two kinds is read
//!   where the kinds and the affinities settle it (above), and refused where the rows do, where
//!   both sides are written out (`'1' = 1`), and where the plan has lost which side is a column.
//! * **A number where a string is read.** `||`, `LIKE` and the functions of strings take a
//!   number as the text SQLite writes it as, which is not in the plan.
//! * **`||` beside arithmetic, outside parentheses.** SQLite ranks `||` above `*`, and the
//!   parser beside it.
//! * **A `LIKE` pattern that is no string written out, or one with a backslash, `ESCAPE`,
//!   `GLOB`, `REGEXP` and `MATCH`.** A backslash is itself to SQLite and an escape to the `LIKE`
//!   the provers read.
//! * **A `CAST` to a string or to `NUMERIC`, every function not named above.**
//! * **Arithmetic over a string.** SQLite reads the number the string begins with, an integer or
//!   a float by what it spells, where a `CAST` says which. A string of digits that `STRFTIME`
//!   writes is the one string read, as its integer; `ABS` and `ROUND` make a float of any string.
//! * **The clock, and a number as a time value.** `'now'`, `'localtime'`, `'utc'` and `'subsec'`
//!   written in a query that calls a date function, a date function with no time value, and
//!   `CURRENT_DATE` and its kin. To a date function a number is a day of the Julian calendar, or
//!   seconds, which is not read. `UNIXEPOCH` and `TIMEDIFF` are not read either.
//! * **A sum of floats**, which is the order SQLite met the rows in: `SUM` and `AVG` of a float
//!   column, and of what integer arithmetic computes, a float past 64 bits.
//! * **A condition as an operand of a comparison, outside parentheses.** SQLite ranks `=`, `<>`,
//!   `IS` and `IN` below `<`, so `a = b < c` is `a = (b < c)` to it. `TRUE` and `FALSE`, the
//!   integers 1 and 0, and `+` before a value are not read either.
//! * **A subquery used as a value that may return several rows.** SQLite takes the first, where
//!   PostgreSQL raises an error, so no proof says which. One cut to a row by `LIMIT 1` is read.
//! * **A `LIMIT` or an `OFFSET` that is no whole number written out.** SQLite takes a negative
//!   count for no bound, a whole float or a string that reads as a number for that number, and
//!   fails on the rest once the query runs. `LIMIT ALL` and an `OFFSET` with no `LIMIT` it does
//!   not have.
//! * **A `LIMIT` that a tie can change.** Of the rows that tie where a `LIMIT` cuts, SQLite keeps
//!   the ones it reads first, and it reads the rows of a join in the order the join is written
//!   in or in another: `a JOIN b … ORDER BY x LIMIT 1` and `b JOIN a … ORDER BY x LIMIT 1` return
//!   two rows over the same tables. The plan's slice is a function of its rows, which would
//!   prove those two equal, so a slice is read only where the plan says no tie can change what
//!   it keeps (`settled`), and that is asked of a slice the two queries end in alike as well,
//!   which the frontend drops before lowering (`keeping_slices`). Two queries that are one
//!   statement spelled twice are one program to SQLite, and are read whatever they leave to a
//!   tie (`one_statement`).
//! * **`USING` and `NATURAL`, `RIGHT` and `FULL` joins, `VALUES`, windows.**
//! * **A name SQLite may read otherwise.** A select alias named in `WHERE`, `ON`, `HAVING` or
//!   inside a key of `GROUP BY` or `ORDER BY` is the select item to SQLite where no table of the
//!   query has a column of that name; a word of SQLite's own ([`KEYWORDS`]) outside quotes may be
//!   a keyword where the parser read a name (`a ISNULL`). Both are refused. A name in double
//!   quotes that names nothing is a string to SQLite: it is read as one only where its text is
//!   written nowhere else in the pair, and is otherwise left a name, an unknown column to the
//!   lowering, which refuses it.
//! * **`CHECK`** is left out of the tables, which only widens the databases a proof is about
//!   (`left_out`).

use core::ops::ControlFlow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};
use sqlparser::ast::helpers::attached_token::AttachedToken;
use sqlparser::ast::{
    visit_expressions, visit_expressions_mut, BinaryOperator, CaseWhen, CastKind, ColumnDef, ColumnOption,
    ColumnOptionDef, CreateIndex, CreateTable, Cte, DataType, Distinct, DuplicateTreatment, Expr,
    ForeignKeyConstraint, Function, FunctionArg, FunctionArgExpr, FunctionArgumentList, FunctionArguments,
    GroupByExpr, Ident, InTarget, IndexColumn, Join, JoinConstraint, JoinOperator, LimitClause, NullsDistinctOption,
    ObjectName, ObjectNamePart, Offset, OffsetRows, OrderBy, OrderByExpr,
    OrderByKind, OrderByOptions, OrderBySort, PrimaryKeyConstraint, Query, Select, SelectFlavor, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, SetOperator, SetQuantifier, Statement, TableAlias, TableConstraint,
    TableFactor, TableWithJoins, UnaryOperator, UniqueConstraint, Value as SqlValue, Visit, Visitor,
    WildcardAdditionalOptions, With,
};
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Token, TokenWithSpan, Tokenizer, Whitespace};

use crate::error::{unsupported, FrontendError, Result};
use crate::ir::{self, AggCall, JoinKind, Relation, Type};

/// The words SQLite 3.55.0 gives a meaning of its own somewhere in a statement, in upper case and
/// sorted: what `sqlite3_keyword_name` lists, which `tests/fuzz/sqlite_engine.rs` holds this list
/// against. A name spelled as one of them is read only in quotes: where the parser took the word
/// for a name, SQLite may have taken it for the keyword (`a ISNULL`, `t INDEXED BY i`).
pub const KEYWORDS: &[&str] = &[
    "ABORT", "ACTION", "ADD", "AFTER", "ALL", "ALTER", "ALWAYS", "ANALYZE", "AND", "AS", "ASC", "ATTACH",
    "AUTOINCREMENT", "BEFORE", "BEGIN", "BETWEEN", "BY", "CASCADE", "CASE", "CAST", "CHECK", "COLLATE", "COLUMN",
    "COMMIT", "CONFLICT", "CONSTRAINT", "CREATE", "CROSS", "CURRENT", "CURRENT_DATE", "CURRENT_TIME",
    "CURRENT_TIMESTAMP", "DATABASE", "DEFAULT", "DEFERRABLE", "DEFERRED", "DELETE", "DESC", "DETACH", "DISTINCT", "DO",
    "DROP", "EACH", "ELSE", "END", "ESCAPE", "EXCEPT", "EXCLUDE", "EXCLUSIVE", "EXISTS", "EXPLAIN", "FAIL", "FILTER",
    "FIRST", "FOLLOWING", "FOR", "FOREIGN", "FROM", "FULL", "GENERATED", "GLOB", "GROUP", "GROUPS", "HAVING", "IF",
    "IGNORE", "IMMEDIATE", "IN", "INDEX", "INDEXED", "INITIALLY", "INNER", "INSERT", "INSTEAD", "INTERSECT", "INTO",
    "IS", "ISNULL", "JOIN", "KEY", "LAST", "LEFT", "LIKE", "LIMIT", "MATCH", "MATERIALIZED", "NATURAL", "NO", "NOT",
    "NOTHING", "NOTNULL", "NULL", "NULLS", "OF", "OFFSET", "ON", "OR", "ORDER", "OTHERS", "OUTER", "OVER", "PARTITION",
    "PLAN", "PRAGMA", "PRECEDING", "PRIMARY", "QUERY", "RAISE", "RANGE", "RECURSIVE", "REFERENCES", "REGEXP",
    "REINDEX", "RELEASE", "RENAME", "REPLACE", "RESTRICT", "RETURNING", "RIGHT", "ROLLBACK", "ROW", "ROWS",
    "SAVEPOINT", "SELECT", "SET", "TABLE", "TEMP", "TEMPORARY", "THEN", "TIES", "TO", "TRANSACTION", "TRIGGER",
    "UNBOUNDED", "UNION", "UNIQUE", "UPDATE", "USING", "VACUUM", "VALUES", "VIEW", "VIRTUAL", "WHEN", "WHERE",
    "WINDOW", "WITH", "WITHOUT",
];

fn keyword(word: &str) -> bool {
    KEYWORDS.binary_search(&word.to_ascii_uppercase().as_str()).is_ok()
}

/// The names of a table's row id, where no column of it is called so, and of the columns
/// PostgreSQL gives every table: a column of one of these names is another thing to one of the
/// two readings.
const HIDDEN_COLUMNS: &[&str] = &["rowid", "_rowid_", "oid", "ctid", "xmin", "xmax", "cmin", "cmax", "tableoid"];

/// How the name of a table or an index begins that SQLite keeps for its own, in any case of the
/// letters: it creates none under such a name.
const KEPT: &str = "sqlite_";
const KEPT_FOR_SQLITE: &str = "a name that begins with sqlite_, which SQLite keeps for tables and indexes of its own";

/// What a name in quotes may hold besides ASCII letters, digits and `_`.
const QUOTED_MARKS: &str = " -()%/";

/// The prefix of the name an implicit conversion gets in this dialect
/// ([`crate::types::convert`]), which [`check_plan`] refuses.
pub(crate) const IMPLICIT: &str = "q_lite_conv_";

/// The alias of a select item SQLite names after its text: no name the dialect reads can spell
/// it, so no reference resolves to it.
const NO_NAME: &str = crate::mysql::NO_NAME;

/// What a typed row holds in a column: see the module's "Typed rows".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Integer,
    Real,
    Text,
    /// A string that does not read as a number, in a column declared `DATE`.
    Date,
    /// The same, in a column declared `DATETIME` or `TIMESTAMP`.
    DateTime,
}

/// The kind of a column from the type it is declared with, by SQLite's own rules for a column's
/// affinity, in their order (<https://sqlite.org/datatype3.html>, 3.1): `INT` anywhere in the
/// name makes an integer column, then `CHAR`, `CLOB` or `TEXT` a string one, then `REAL`, `FLOA`
/// or `DOUB` a float one. What is left has `NUMERIC` affinity or none, and is a kind only where
/// its first word is `DATE`, `DATETIME` or `TIMESTAMP`. `None` for any other type, and for none.
pub fn kind_of(declared: &str) -> Option<Kind> {
    let t = declared.to_ascii_uppercase();
    if t.contains("INT") {
        Some(Kind::Integer)
    } else if t.contains("CHAR") || t.contains("CLOB") || t.contains("TEXT") {
        Some(Kind::Text)
    } else if t.contains("BLOB") || t.trim().is_empty() {
        None
    } else if t.contains("REAL") || t.contains("FLOA") || t.contains("DOUB") {
        Some(Kind::Real)
    } else {
        let word: String = t.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        match word.as_str() {
            "DATE" => Some(Kind::Date),
            "DATETIME" | "TIMESTAMP" => Some(Kind::DateTime),
            _ => None,
        }
    }
}

/// The types a column may be declared with here, as the parser writes them back, and whether a
/// length in parentheses may follow. A type is read where its text is on this list and
/// [`kind_of`] names a kind for it: the list keeps out a spelling the parser may have changed.
const COLUMN_TYPES: &[(&str, bool)] = &[
    ("INT", true),
    ("INTEGER", true),
    ("BIGINT", true),
    ("SMALLINT", true),
    ("TINYINT", true),
    ("MEDIUMINT", true),
    ("REAL", false),
    ("FLOAT", false),
    ("DOUBLE", false),
    ("DOUBLE PRECISION", false),
    ("TEXT", true),
    ("VARCHAR", true),
    ("NVARCHAR", true),
    ("CHAR", true),
    ("CHARACTER VARYING", true),
    ("CLOB", false),
    ("DATE", false),
    ("DATETIME", false),
    ("TIMESTAMP", false),
];

/// The kind of a column declared `ty`, and whether the type is `INTEGER` and nothing more, which
/// is what makes a lone primary key the table's row id.
fn column_kind(ty: &DataType) -> Result<(Kind, bool)> {
    let text = ty.to_string().to_ascii_uppercase();
    let (name, length) = match text.split_once('(') {
        Some((name, rest)) => {
            let digits = rest.strip_suffix(')').unwrap_or("");
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(unsupported(format!("a column of type {ty}")));
            }
            (name.trim(), true)
        }
        None => (text.trim(), false),
    };
    let listed = COLUMN_TYPES.iter().any(|(t, takes_length)| *t == name && (!length || *takes_length));
    match kind_of(&text).filter(|_| listed) {
        Some(kind) => Ok((kind, text == "INTEGER")),
        None => Err(unsupported(format!(
            "a column of type {ty}: the SQLite dialect reads integer types, REAL, FLOAT, DOUBLE, TEXT, VARCHAR, \
             CHAR, DATE, DATETIME and TIMESTAMP, each holding values of its own kind"
        ))),
    }
}

thread_local! {
    /// The kinds of the columns of each table of the pair [`read`] last read on this thread, by
    /// the table's name as the plan has it.
    static DECLARED: RefCell<BTreeMap<String, Vec<Kind>>> = const { RefCell::new(BTreeMap::new()) };
    /// The constraints SQLite enforces that [`read`] left out of the text it wrote for the pair
    /// it last read on this thread, as (the table, what the constraint is): see [`left_out`].
    static LEFT_OUT: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// Whether the pair is being lowered with every slice it writes in place: see
    /// [`keeping_slices`].
    static SLICES_KEPT: Cell<bool> = const { Cell::new(false) };
    /// Whether the two queries of the pair [`read`] last read on this thread are one statement
    /// spelled twice ([`one_statement`]).
    static ONE_STATEMENT: Cell<bool> = const { Cell::new(false) };
    /// Why the audit settles no comparison across kinds in the pair [`read`] last read on this
    /// thread ([`settle`]), where there is a reason: something in the pair whose plan does not
    /// say what SQLite converts there ([`unsettle`]).
    static UNSETTLED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// An `IN` list with a member that is not a value written out. SQLite holds each member against
/// the value before `IN` without the affinity a column has (`a IN (x)` is `a = +x` to it), and
/// the plan writes `a = x` for both.
const LISTED: &str = "an IN list of values that are not written out: SQLite holds a member of a list against the \
                      value before IN without the affinity of a column, and the plan does not say which comparisons \
                      are of a list";
/// A value where a condition is read, which the reader writes as the value against 0
/// (`mysql::as_condition`): true of a number, and of a string SQLite reads the number it begins
/// with.
const AS_A_CONDITION: &str = "a value read as a condition: of a string SQLite reads the number it begins with, and \
                              the plan holds the value against 0";
/// A `CAST` the plan holds the operand of in its place, or a float times or over 1.0: a `CAST`
/// has the affinity of the type it names whatever it is of, and a product has none, where the
/// operand left in the plan may be a number written out or a column.
const OPERAND_ALONE: &str = "a CAST of a number written out or of a float, or a float times 1.0: the plan holds the \
                             number itself there, where SQLite gives a CAST the affinity of its type and a product \
                             none";

/// Keep `why` as the reason no comparison across kinds of this pair is settled, unless there is
/// one already.
fn unsettle(why: &'static str) {
    UNSETTLED.with(|reason| reason.set(reason.get().or(Some(why))));
}

/// Run `f` with [`slices_kept`] true: the lowering of a pair with each `LIMIT` where it is
/// written, so that the audit of the plan ([`check_plan`]) reads every slice of the pair. A slice
/// the two queries end in alike is otherwise dropped from both before they are lowered
/// (`normalize::strip_identical_pagination`), and no plan holds it.
pub(crate) fn keeping_slices<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the flag back as it was, also where `f` unwinds.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SLICES_KEPT.with(|kept| kept.set(self.0));
        }
    }
    let _restore = Restore(SLICES_KEPT.with(|kept| kept.replace(true)));
    f()
}

/// Whether the pair is being lowered for the audit of its slices ([`keeping_slices`]).
pub(crate) fn slices_kept() -> bool {
    SLICES_KEPT.with(Cell::get)
}

/// The constraints of the pair [`read`] last read on this thread that SQLite holds the rows of a
/// table to and the PostgreSQL text does not state, each with its table's name: a `CHECK`, and a
/// `FOREIGN KEY` the reading does not carry. The catalog never sees them, so the plan says it
/// lacks them (`lib::attach_constraints`).
pub(crate) fn left_out() -> Vec<(String, String)> {
    LEFT_OUT.with(|l| l.borrow().clone())
}

fn leave_out(table: &str, what: String) {
    LEFT_OUT.with(|l| l.borrow_mut().push((table.to_string(), what)));
}

/// Whether `name` is ASCII letters, digits and `_`, not beginning with a digit.
fn ordinary(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `name` is one a name in quotes may be: [`ordinary`]'s characters and [`QUOTED_MARKS`].
fn quotable(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || QUOTED_MARKS.contains(c))
}

/// Admit the name `id` and write it as the lowering reads it: in lower case, which is how SQLite
/// matches the ASCII letters of a name, and in double quotes, so that PostgreSQL's reading folds
/// nothing more.
fn name(id: &mut Ident) -> Result<()> {
    match id.quote_style {
        None if keyword(&id.value) => {
            return Err(unsupported(format!(
                "{} as a name: it is a keyword of SQLite, and the dialect reads one as a name only in quotes",
                id.value
            )))
        }
        None if !ordinary(&id.value) => {
            return Err(unsupported(format!(
                "the name {}: outside quotes the SQLite dialect reads a name of ASCII letters, digits and `_` \
                 that does not begin with a digit",
                id.value
            )))
        }
        None => {}
        Some('"' | '`' | '[') if quotable(&id.value) => {}
        Some('"' | '`' | '[') => {
            return Err(unsupported(format!(
                "the name {id}: in quotes the SQLite dialect reads a name of ASCII letters, digits, `_`, blanks \
                 and the signs `-()%/`"
            )))
        }
        Some(q) => return Err(unsupported(format!("a name in {q} quotes, which is a string elsewhere"))),
    }
    id.value.make_ascii_lowercase();
    if HIDDEN_COLUMNS.contains(&id.value.as_str()) {
        return Err(unsupported(format!(
            "the name {}: it is a table's row id to SQLite where no column is called so, or a column \
             PostgreSQL gives every table",
            id.value
        )));
    }
    id.quote_style = Some('"');
    Ok(())
}

/// The statements of `src`, a pair written in SQLite: each one admitted, and rewritten into the
/// spelling the lowering reads as SQLite means it (see the module docs). `Err` names the first
/// thing in the text that is not on the list.
pub(crate) fn read(src: &str) -> Result<Vec<Statement>> {
    DECLARED.with(|d| d.borrow_mut().clear());
    LEFT_OUT.with(|l| l.borrow_mut().clear());
    ONE_STATEMENT.with(|one| one.set(false));
    UNSETTLED.with(|reason| reason.set(None));
    let mut cut = guard(src)?;
    ONE_STATEMENT.with(|one| one.set(one_statement(&cut.tokens)));
    let mut parser = Parser::new(&SQLiteDialect {})
        .with_recursion_limit(crate::depth::MAX_DEPTH)
        .with_tokens_with_locations(std::mem::take(&mut cut.tokens));
    let mut statements = crate::parse::to_the_end(&mut parser).map_err(|e| FrontendError::Parse(e.to_string()))?;
    // Before the walks below, which recurse on the tree.
    crate::depth::check(&mut statements)?;
    quoted_strings(src, &cut, &mut statements)?;
    let mut created = Created::default();
    let mut out = Vec::with_capacity(statements.len());
    for statement in statements {
        out.push(match statement {
            Statement::CreateTable(table) => create_table(&table, &mut created)?,
            Statement::CreateIndex(index) => create_index(&index, &mut created)?,
            Statement::Query(mut q) => {
                let admit = Admit { tables: &created, with: RefCell::new(BTreeSet::new()), ahead: RefCell::new(Vec::new()) };
                // Before the walk, which gives the date functions the names the lowering reads.
                clock_word(&q)?;
                admit.query(&mut q, false)?;
                Statement::Query(q)
            }
            other => {
                let text = other.to_string();
                let word = text.split_whitespace().next().unwrap_or("a statement");
                return Err(unsupported(format!(
                    "{word}: the SQLite dialect reads CREATE TABLE, CREATE INDEX and a pair of SELECT statements"
                )));
            }
        });
    }
    DECLARED.with(|d| {
        *d.borrow_mut() = created.tables.iter().map(|(name, t)| (name.clone(), t.kinds())).collect();
    });
    Ok(out)
}

/// Whether `text`, written in double quotes, may be read as a string where it names nothing
/// ([`quoted_strings`]). Not one that holds a quote sign the text of a name may be written
/// with twice, a backslash, which PostgreSQL may read as an escape, or a control character; not
/// a row id's name; and not a name SQLite itself makes up for a column of a derived table,
/// `column1` or `a:1`.
fn string_in_quotes(text: &str) -> bool {
    let folded = folded(text);
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    !text.is_empty()
        && !text.chars().any(|c| matches!(c, '"' | '`' | '\\') || c.is_control())
        && !HIDDEN_COLUMNS.contains(&folded.as_str())
        && !folded.rsplit_once(':').is_some_and(|(_, n)| digits(n))
        && !folded.strip_prefix("column").is_some_and(digits)
}

/// `text` as SQLite matches a name: the ASCII letters in lower case. Each blank character is a
/// space here, so that a name SQLite were to keep with one blank for another is still found.
fn folded(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_whitespace() || c == '\x0b' { ' ' } else { c.to_ascii_lowercase() }).collect()
}

/// How many times `part` stands in `text` where it may be a name: not where it begins or ends in
/// the middle of a word, of letters, digits and `_`, which is no place a name or a select item
/// begins or ends at.
fn times(text: &str, part: &str) -> usize {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let (first, last) = (word(part.chars().next()), word(part.chars().next_back()));
    if part.is_empty() {
        return 0;
    }
    text.char_indices()
        .filter(|(at, _)| {
            text[*at..].starts_with(part)
                && !(first && word(text[..*at].chars().next_back()))
                && !(last && word(text[*at + part.len()..].chars().next()))
        })
        .count()
}

/// What the queries of a pair spell that the reading of a name in double quotes turns on.
#[derive(Default)]
struct Spelled {
    /// Each name in double quotes that stands where a value stands, as written.
    quoted: Vec<String>,
    /// Each string, as it reads.
    strings: Vec<String>,
    /// The names in double quotes that are a select item on their own, [`folded`]: of the
    /// statement being read.
    items: BTreeSet<String>,
}

impl Visitor for Spelled {
    type Break = ();

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        for item in &select.projection {
            if let SelectItem::UnnamedExpr(e) = item {
                if let Expr::Identifier(Ident { value, quote_style: Some('"'), .. }) = unwrapped(e) {
                    self.items.insert(folded(value));
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        match e {
            Expr::Identifier(Ident { value, quote_style: Some('"'), .. }) => self.quoted.push(value.clone()),
            Expr::Value(v) => {
                if let SqlValue::SingleQuotedString(text) = &v.value {
                    self.strings.push(text.clone());
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// Read each name in double quotes that names nothing as SQLite reads it: the string of its
/// text.
///
/// SQLite looks a name in double quotes up like any other where a value stands: among the
/// columns of the query's tables and of the queries around it, a table's row id among them, and
/// among the aliases of the select list. A derived table's columns are named after an alias, a
/// column, or the text of the select item as it is written, and where two have one name SQLite
/// makes one up (`a:1`). Where the name is none of them it is a string. Which names are in reach
/// at a place is not worked out here. A name is read as a string where its text is written
/// nowhere in the pair, as a word or words of their own ([`times`]), but in names in double
/// quotes that stand where a value stands, inside strings, and inside comments: then no table,
/// column or alias is called so, and no select item is written so, for an item's text holds a
/// string or a comment whole, quotes and all, and such a name whole, which has no `"` in it. A
/// name SQLite makes up, and a row id's, are no strings here ([`string_in_quotes`]).
///
/// One name is left: a select item that is such a name and nothing more, `SELECT "x" FROM t`, is
/// the string, and SQLite calls its column `x`. So where the text stands a second time in the
/// statement it is not read: the second may be that column.
fn quoted_strings(src: &str, cut: &Cut, statements: &mut [Statement]) -> Result<()> {
    if cut.quoted.is_empty() {
        return Ok(());
    }
    let mut spelled = Spelled::default();
    // The names that are a select item and stand once more in the same statement.
    let mut twice: BTreeSet<String> = BTreeSet::new();
    for statement in statements.iter().filter(|s| matches!(s, Statement::Query(_))) {
        let before = spelled.quoted.len();
        let _ = statement.visit(&mut spelled);
        let own: Vec<String> = spelled.quoted[before..].iter().map(|name| folded(name)).collect();
        let items = std::mem::take(&mut spelled.items);
        twice.extend(items.into_iter().filter(|item| own.iter().filter(|name| *name == item).count() > 1));
    }
    // Each value of the tree is one token of the text, or the tree is not the text's.
    fn count(values: &[String]) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for value in values {
            *counts.entry(value.as_str()).or_default() += 1;
        }
        counts
    }
    let (names, strings) = (count(&spelled.quoted), count(&spelled.strings));
    let within = |tree: &BTreeMap<&str, usize>, text: &BTreeMap<String, usize>| {
        tree.iter().all(|(value, n)| text.get(*value).is_some_and(|tokens| n <= tokens))
    };
    if !within(&names, &cut.quoted) || !within(&strings, &cut.strings) {
        return Err(unsupported("internal: the queries hold a name or a string the text does not"));
    }
    let text = folded(src);
    // Where a text may stand and be no name: in a name in double quotes that is a value, in a
    // string as it is written, with each `'` twice, and in a comment.
    let apart: Vec<String> = (spelled.quoted.iter().map(|name| folded(name)))
        .chain(spelled.strings.iter().map(|string| folded(&string.replace('\'', "''"))))
        .chain(cut.comments.iter().map(|comment| folded(comment)))
        .collect();
    let mut read: BTreeSet<String> = BTreeSet::new();
    for name in names.keys().copied().filter(|name| string_in_quotes(name)) {
        let matched = folded(name);
        if times(&text, &matched) != apart.iter().map(|part| times(part, &matched)).sum::<usize>() {
            continue;
        }
        if twice.contains(&matched) {
            return Err(unsupported(format!(
                "\"{name}\" as a select item and once more in its statement: it names nothing and so is a string \
                 to SQLite, which calls the item's column {name}, and the other may be that column"
            )));
        }
        read.insert(name.to_string());
    }
    // A name that is not one the dialect reads is a string wherever it is written, or refused.
    for (name, tokens) in &cut.quoted {
        let a_string = read.contains(name) && names.get(name.as_str()) == Some(tokens);
        if !quotable(name) && !a_string {
            return Err(unsupported(not_a_name(&Token::make_word(name, Some('"')))));
        }
    }
    if read.is_empty() {
        return Ok(());
    }
    for statement in statements.iter_mut().filter(|s| matches!(s, Statement::Query(_))) {
        let _ = visit_expressions_mut(statement, |e| {
            if let Expr::Identifier(Ident { value, quote_style: Some('"'), .. }) = e {
                if read.contains(value.as_str()) {
                    *e = Expr::Value(SqlValue::SingleQuotedString(std::mem::take(value)).into());
                }
            }
            ControlFlow::<()>::Continue(())
        });
    }
    Ok(())
}

/// The keywords a string may follow: the ones a value follows. After a name, a number, a string
/// or `)` a string is an alias to SQLite, and after `AS` as well. After `DEFAULT` it is the value
/// a column takes where a row names none, which says nothing of the rows a table holds.
const BEFORE_A_STRING: [&str; 18] = [
    "ALL", "AND", "BETWEEN", "BY", "CASE", "DEFAULT", "DISTINCT", "ELSE", "HAVING", "IN", "LIKE", "NOT", "ON", "OR",
    "SELECT", "THEN", "WHEN", "WHERE",
];

/// The most digits a number may be written with: an integer of so many is one SQLite holds in
/// 64 bits, and a number with a point of so many is the same float however it is read.
const INTEGER_DIGITS: usize = 18;
const FLOAT_DIGITS: usize = 15;
/// The most digits of a float written out whose text is read ([`float_text`]).
const TEXT_DIGITS: usize = 12;

/// What [`guard`] cut a text into.
struct Cut {
    /// The tokens for the parser.
    tokens: Vec<TokenWithSpan>,
    /// How many tokens are each name in double quotes, by the name as written.
    quoted: BTreeMap<String, usize>,
    /// How many tokens are each string, by the string as it reads.
    strings: BTreeMap<String, usize>,
    /// The text of each comment, without the signs that open and close it.
    comments: Vec<String>,
}

/// The keywords after which SQLite reads `MATCH` as a name, as it does after `(`, `,`, `.` and a
/// comparison sign: it is the operator only after a value, and a clause of `REFERENCES` after
/// the table referred to. After `NOT` and `IN` it may be either, and it is left the keyword.
/// `tests/fuzz/sqlite_engine.rs` asks SQLite of each.
pub const BEFORE_MATCH_AS_A_NAME: [&str; 20] = [
    "ALL", "AND", "AS", "BETWEEN", "BY", "CASE", "DISTINCT", "ELSE", "EXISTS", "FROM", "HAVING", "JOIN", "ON", "OR",
    "REFERENCES", "SELECT", "TABLE", "THEN", "WHEN", "WHERE",
];

/// The tokens of `src` for the parser, once every one of them is on the list, with what the
/// reading of a name in double quotes asks of the text ([`quoted_strings`]).
///
/// The list is of what SQLite and the parser are known to cut alike: names and keywords, whole
/// numbers and numbers with one point, strings in single quotes, the comparison signs, `+`, `-`,
/// `*`, `/`, `%`, `||`, parentheses, `.`, `,` and `;`. A token of any other kind is refused before
/// the parser sees it, which is where a parameter, a blob and a number with an exponent stop.
///
/// Three spellings are SQLite's own, and the parser gets the one it reads the same way: `==`,
/// which is `=`; and `VIRTUAL` and `MATCH` where SQLite's grammar has no place for the keyword
/// and so takes the word for a name, which goes to the parser in quotes. `VIRTUAL` is a keyword
/// only after `CREATE`, and `MATCH` after a value ([`BEFORE_MATCH_AS_A_NAME`]).
fn guard(src: &str) -> Result<Cut> {
    // SQLite ends the statement at a NUL.
    if src.contains('\0') {
        return Err(unsupported("a NUL character, where SQLite ends the text"));
    }
    let lex = |unescape: bool| {
        Tokenizer::new(&SQLiteDialect {}, src)
            .with_unescape(unescape)
            .tokenize_with_location()
            .map_err(|e| FrontendError::Parse(ParserError::from(e).to_string()))
    };
    // Twice: as the parser reads them, and with each string as it is written. SQLite has one
    // escape in a string, `''`, and a string the two readings differ on has another.
    let tokens = lex(true)?;
    let written = lex(false)?;
    if tokens.len() != written.len() {
        return Err(unsupported("internal: the text does not cut into the same tokens twice"));
    }
    let mut quoted: BTreeMap<String, usize> = BTreeMap::new();
    let mut strings: BTreeMap<String, usize> = BTreeMap::new();
    let mut comments: Vec<String> = Vec::new();
    // The tokens the parser gets under another spelling, by their place.
    let mut respelled: Vec<(usize, Token)> = Vec::new();
    // The token before this one, and the one before it that is not blank or a comment.
    let mut last: Option<&Token> = None;
    let mut before: Option<&Token> = None;
    let unquoted = |t: Option<&Token>, words: &[&str]| match t {
        Some(Token::Word(w)) => w.quote_style.is_none() && words.iter().any(|k| w.value.eq_ignore_ascii_case(k)),
        _ => false,
    };
    for (at, (t, w)) in tokens.iter().zip(&written).enumerate() {
        let token = &t.token;
        match token {
            Token::Whitespace(Whitespace::Space | Whitespace::Newline | Whitespace::Tab) => {}
            Token::Whitespace(Whitespace::SingleLineComment { prefix, comment }) if prefix == "--" => {
                comments.push(comment.clone());
            }
            // SQLite ends a comment at the first `*/`; the parser may count the `/*` inside one.
            Token::Whitespace(Whitespace::MultiLineComment(text)) => {
                if text.contains("/*") {
                    return Err(unsupported("a comment inside a comment"));
                }
                comments.push(text.clone());
            }
            Token::Word(word) => {
                // The parser reads `1e` and `1x` as a number and its alias.
                if matches!(last, Some(Token::Number(..))) {
                    return Err(unsupported(format!("the name {token} right after a number")));
                }
                let known = match word.quote_style {
                    None => ordinary(&word.value),
                    // One that is no name the dialect reads may be a string ([`quoted_strings`]).
                    Some('"') => quotable(&word.value) || string_in_quotes(&word.value),
                    Some('`' | '[') => quotable(&word.value),
                    Some(_) => false,
                };
                if !known {
                    return Err(unsupported(not_a_name(token)));
                }
                if word.quote_style == Some('"') {
                    *quoted.entry(word.value.clone()).or_default() += 1;
                }
                // The parser reads `SUBSTR(x, 1 FOR 2)` as `SUBSTR(x, 1, 2)`, and SQLite does not.
                if unquoted(Some(token), &["FOR"]) {
                    return Err(unsupported(
                        "FOR outside quotes: SQLite has it in no query (its SUBSTR takes a comma there), and reads it \
                         as a name where one may stand",
                    ));
                }
                // The parser reads `LIMIT ALL` as no limit at all.
                if unquoted(Some(token), &["ALL"]) && unquoted(before, &["LIMIT"]) {
                    return Err(unsupported("LIMIT ALL, which SQLite does not have"));
                }
                let a_name = match word.quote_style {
                    None if word.value.eq_ignore_ascii_case("VIRTUAL") => !unquoted(before, &["CREATE"]),
                    None if word.value.eq_ignore_ascii_case("MATCH") => {
                        unquoted(before, &BEFORE_MATCH_AS_A_NAME)
                            || matches!(
                                before,
                                Some(
                                    Token::LParen
                                        | Token::Comma
                                        | Token::Period
                                        | Token::Eq
                                        | Token::DoubleEq
                                        | Token::Neq
                                        | Token::Lt
                                        | Token::Gt
                                        | Token::LtEq
                                        | Token::GtEq
                                )
                            )
                    }
                    _ => false,
                };
                if a_name {
                    respelled.push((at, Token::make_word(&word.value, Some('`'))));
                }
            }
            Token::Number(text, long) => {
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                let (plain, most) = match text.split_once('.') {
                    None => (digits(text), INTEGER_DIGITS),
                    Some((int, frac)) => (digits(int) && digits(frac), FLOAT_DIGITS + 1),
                };
                if *long || !plain {
                    return Err(unsupported(format!(
                        "the number {text}: the SQLite dialect reads digits, with at most one `.` between them"
                    )));
                }
                if text.len() > most {
                    return Err(unsupported(format!(
                        "the number {text}: the SQLite dialect reads a whole number of at most {INTEGER_DIGITS} \
                         digits, which 64 bits hold, and a number with a point of at most {FLOAT_DIGITS}"
                    )));
                }
            }
            Token::SingleQuotedString(read) => {
                // `''` is the one escape SQLite has in a string.
                let as_sqlite = matches!(&w.token, Token::SingleQuotedString(raw) if raw.replace("''", "'") == *read);
                if !as_sqlite {
                    return Err(unsupported(format!("the string {token}, which holds an escape SQLite does not have")));
                }
                *strings.entry(read.clone()).or_default() += 1;
                let follows = match before {
                    None => true,
                    Some(Token::Word(_)) => unquoted(before, &BEFORE_A_STRING),
                    Some(
                        Token::LParen
                        | Token::Comma
                        | Token::SemiColon
                        | Token::Eq
                        | Token::DoubleEq
                        | Token::Neq
                        | Token::Lt
                        | Token::Gt
                        | Token::LtEq
                        | Token::GtEq
                        | Token::StringConcat,
                    ) => true,
                    Some(_) => false,
                };
                if !follows {
                    let after = before.map(ToString::to_string).unwrap_or_default();
                    return Err(unsupported(match before {
                        Some(Token::Word(word)) if word.quote_style.is_none() && keyword(&word.value) => {
                            format!("a string after {}: {}", after.to_ascii_uppercase(), after_a_keyword(&word.value))
                        }
                        _ => format!("the string {token} after {after}: SQLite reads a name there, an alias"),
                    }));
                }
            }
            // SQLite's other spelling of `=`.
            Token::DoubleEq => respelled.push((at, Token::Eq)),
            Token::Comma
            | Token::SemiColon
            | Token::Period
            | Token::LParen
            | Token::RParen
            | Token::Eq
            | Token::Neq
            | Token::Lt
            | Token::Gt
            | Token::LtEq
            | Token::GtEq
            | Token::Minus
            | Token::Plus
            | Token::Mul
            | Token::Div
            | Token::Mod
            | Token::StringConcat
            | Token::EOF => {}
            other => return Err(unsupported(format!("`{other}`: {}", not_read(other)))),
        }
        last = Some(token);
        if !matches!(token, Token::Whitespace(_)) {
            before = Some(token);
        }
    }
    let mut tokens = tokens;
    for (at, token) in respelled {
        tokens[at].token = token;
    }
    Ok(Cut { tokens, quoted, strings, comments })
}

/// A token of a query, as far as SQLite tells two spellings of one apart ([`one_statement`]).
#[derive(Clone, PartialEq, Eq)]
enum Spelt {
    /// A keyword, in upper case.
    Keyword(String),
    /// A name outside quotes, in backticks or in brackets, as SQLite matches it: its ASCII
    /// letters in lower case.
    Name(String),
    /// A name in double quotes as it is written, which may be a string.
    Quoted(String),
    /// A number or a string as it is written, or a sign.
    Sign(Token),
    /// The name a table goes by in its query, an alias or its own, as the place of that table
    /// among the ones the statement names after a `FROM` or a `JOIN`.
    Table(usize),
}

impl Spelt {
    fn is(&self, word: &str) -> bool {
        matches!(self, Spelt::Keyword(k) if k == word)
    }
}

/// Whether the two queries of the pair are one statement to SQLite, spelled twice: alike token
/// for token but for the case of a keyword or a name, the quotes around a name (backticks,
/// brackets or none; a name in double quotes is held to its like as written, since it may be a
/// string), the words `AS` before a name, `INNER` before `JOIN`, `OUTER` in `LEFT OUTER JOIN` and
/// `ASC`, which change nothing, and the names the tables go by ([`renamed`]). `==` has reached
/// here as `=`, and `!=` is the token `<>` is.
///
/// SQLite compiles the two to one program, and one program over one database returns one
/// result, whatever it leaves to the order rows are read in. `tests/fuzz/sqlite_engine.rs` holds
/// SQLite to it by the program `EXPLAIN` lists.
fn one_statement(tokens: &[TokenWithSpan]) -> bool {
    let mut statements: Vec<Vec<Spelt>> = vec![Vec::new()];
    for t in tokens {
        let spelt = match &t.token {
            Token::Whitespace(_) | Token::EOF => continue,
            Token::SemiColon => {
                statements.push(Vec::new());
                continue;
            }
            Token::Word(word) => match word.quote_style {
                None if keyword(&word.value) => Spelt::Keyword(word.value.to_ascii_uppercase()),
                Some('"') => Spelt::Quoted(word.value.clone()),
                _ => Spelt::Name(word.value.to_ascii_lowercase()),
            },
            other => Spelt::Sign(other.clone()),
        };
        if let Some(statement) = statements.last_mut() {
            statement.push(spelt);
        }
    }
    let mut queries =
        statements.into_iter().filter(|s| s.first().is_some_and(|first| first.is("SELECT") || first.is("WITH")));
    let (Some(a), Some(b), None) = (queries.next(), queries.next(), queries.next()) else { return false };
    let (a, b) = (without_noise(&a), without_noise(&b));
    a == b || matches!((renamed(&a), renamed(&b)), (Some(a), Some(b)) if a == b)
}

/// `tokens` without the words that change nothing: `AS` before a name, which is an alias with
/// the word or without; `INNER` before `JOIN`; `OUTER` between `LEFT` and `JOIN`; and `ASC`.
/// Where SQLite's grammar asks for one of them, both statements have it.
fn without_noise(tokens: &[Spelt]) -> Vec<Spelt> {
    let mut out = Vec::with_capacity(tokens.len());
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1);
        let before = at.checked_sub(1).and_then(|b| tokens.get(b));
        let noise = match token {
            Spelt::Keyword(word) => match word.as_str() {
                "AS" => matches!(next, Some(Spelt::Name(_))),
                "INNER" => next.is_some_and(|n| n.is("JOIN")),
                "OUTER" => next.is_some_and(|n| n.is("JOIN")) && before.is_some_and(|b| b.is("LEFT")),
                "ASC" => true,
                _ => false,
            },
            _ => false,
        };
        if !noise {
            out.push(token.clone());
        }
    }
    out
}

/// `tokens`, of a query [`without_noise`], with the name each table goes by written as the
/// place of the table among those the statement names: `FROM staff AS s … s.pay` and `FROM staff
/// … staff.pay` are then one text. `None` where the text does not say, token by token, which
/// table such a name stands for.
///
/// A table is a name after `FROM` or `JOIN`, and it goes by the name after it, or by its own
/// where a keyword or a sign follows. Such a name is rewritten where it is given and where a
/// `.` follows it, and those are the places it may stand in, with the end of a name after a
/// `.`, where it is a column: one given twice, or written anywhere else (as a table, a column
/// with no table before it, an alias of a derived table or of a select item, a `WITH` query),
/// may be another thing of that name at one of its places, and the text is left as it is. So is one with a name of three parts, a table with a name of two, a table function
/// and a name in double quotes in either place. Then the one thing a statement calls by such a
/// name is the table at that place, in both statements.
fn renamed(tokens: &[Spelt]) -> Option<Vec<Spelt>> {
    let period = |at: usize| matches!(tokens.get(at), Some(Spelt::Sign(Token::Period)));
    // The names the tables go by, each with the place of its table, and where each is given: at
    // the token of its table, where the table goes by its own.
    let mut names: BTreeMap<&str, usize> = BTreeMap::new();
    let mut given: BTreeMap<usize, usize> = BTreeMap::new();
    let mut aliases: BTreeSet<usize> = BTreeSet::new();
    for (at, token) in tokens.iter().enumerate() {
        if !(token.is("FROM") || token.is("JOIN")) {
            continue;
        }
        let table = match tokens.get(at + 1) {
            Some(Spelt::Name(table)) => table,
            Some(Spelt::Quoted(_)) => return None,
            _ => continue,
        };
        let (name, here) = match tokens.get(at + 2) {
            Some(Spelt::Sign(Token::Period | Token::LParen) | Spelt::Quoted(_)) => return None,
            Some(Spelt::Name(alias)) => (alias, at + 2),
            _ => (table, at + 1),
        };
        let place = given.len();
        if names.insert(name, place).is_some() {
            return None;
        }
        given.insert(here, place);
        if here == at + 2 {
            aliases.insert(here);
        }
    }
    let mut out = Vec::with_capacity(tokens.len() + given.len());
    for (at, token) in tokens.iter().enumerate() {
        let place = match token {
            Spelt::Name(name) => names.get(name.as_str()).copied(),
            _ => None,
        };
        match (place, given.get(&at)) {
            // An alias, where it is given.
            (Some(_), Some(place)) if aliases.contains(&at) => out.push(Spelt::Table(*place)),
            // A table that goes by its own name: the table, and the name it goes by.
            (Some(_), Some(place)) => {
                out.push(token.clone());
                out.push(Spelt::Table(*place));
            }
            // No name is given at a place and unknown: unreachable, and no reading if reached.
            (None, Some(_)) => return None,
            (Some(place), None) if period(at + 1) => {
                // `a.b.c` is a column of a table of a schema.
                if period(at + 3) || at.checked_sub(1).is_some_and(period) {
                    return None;
                }
                out.push(Spelt::Table(place));
            }
            // After a `.` and at the end of a name it is a column, whatever table is called so.
            (Some(_), None) if at.checked_sub(1).is_some_and(period) => out.push(token.clone()),
            (Some(_), None) => return None,
            (None, None) => out.push(token.clone()),
        }
    }
    Some(out)
}

/// Why `token`, a name, is not one the dialect reads.
fn not_a_name(token: &Token) -> String {
    format!(
        "the name {token}: the SQLite dialect reads a name of ASCII letters, digits and `_` that does not begin \
         with a digit, and in quotes one with blanks and the signs `-()%/` as well"
    )
}

/// Why a token the list does not hold is not read, for the ones SQLite gives a meaning the plan
/// does not have yet.
fn not_read(token: &Token) -> &'static str {
    match token {
        Token::Placeholder(_) | Token::AtSign | Token::Colon => "a parameter is not read in the SQLite dialect",
        Token::DoubleQuotedString(_) => "a string in double quotes is a name to SQLite where a column has it",
        _ => "not a token the SQLite dialect reads",
    }
}

/// Why a string is not read after the keyword `word`, which is not one of [`BEFORE_A_STRING`].
fn after_a_keyword(word: &str) -> &'static str {
    match word.to_ascii_uppercase().as_str() {
        "ESCAPE" => "LIKE with ESCAPE is not read in the SQLite dialect",
        "GLOB" | "REGEXP" | "MATCH" => "of LIKE and its kin the SQLite dialect reads LIKE alone",
        "AS" => "SQLite reads a name there, an alias",
        "IS" => "IS is read before NULL and NOT NULL only: of two values it is SQLite's equality that holds of two NULLs",
        _ => "the SQLite dialect reads no string there",
    }
}

/// A table as [`create_table`] read it.
struct Table {
    /// The columns in the order declared: the name, the kind, and whether no row holds NULL there.
    columns: Vec<(String, Kind, bool)>,
    /// The columns of the `PRIMARY KEY`, if the table has one.
    primary: Option<Vec<String>>,
    /// Every key, the primary one included.
    keys: Vec<Vec<String>>,
}

impl Table {
    fn kinds(&self) -> Vec<Kind> {
        self.columns.iter().map(|(_, kind, _)| *kind).collect()
    }

    fn kind(&self, column: &str) -> Option<Kind> {
        self.columns.iter().find(|(c, ..)| c == column).map(|(_, kind, _)| *kind)
    }
}

/// The tables read so far, which a later table's `FOREIGN KEY`s are read against.
#[derive(Default)]
struct Created {
    tables: BTreeMap<String, Table>,
    /// The names of the indexes, which are no table's: SQLite has one name for either.
    indexes: BTreeSet<String>,
    /// The tables a `FOREIGN KEY` read so far points at columns of that were no key of theirs.
    keyless: BTreeSet<String>,
}

/// `CREATE TABLE` as the catalog reads it, in PostgreSQL's spelling: the table's name and its
/// columns in lower case, each under the type that holds what a typed row holds there (`bigint`,
/// `double precision`, `text`), the keys SQLite enforces, and the `FOREIGN KEY`s it enforces
/// between columns of one kind.
///
/// The statement is built from what is read, never edited: a clause that is not read cannot reach
/// the catalog. `NOT NULL` is said of a column that says it, and of the table's row id, an
/// `INTEGER PRIMARY KEY`: any other primary key column holds NULL in SQLite, so its key is
/// written `UNIQUE`. A `CHECK` is left out ([`left_out`]), and so is a `FOREIGN KEY` to a table
/// created later, to columns that are no key of their table (SQLite then refuses every row of
/// the child), or between columns of two kinds, which SQLite compares after a conversion.
fn create_table(table: &CreateTable, created: &mut Created) -> Result<Statement> {
    let mut table_name = match table.name.0.as_slice() {
        [ObjectNamePart::Identifier(id)] => id.clone(),
        _ => return Err(unsupported(format!("CREATE TABLE {}: a table named with its database", table.name))),
    };
    name(&mut table_name)?;
    let table_name = table_name.value;
    if created.tables.contains_key(&table_name) {
        return Err(unsupported(format!("CREATE TABLE {table_name}: the table is created twice")));
    }
    if created.indexes.contains(&table_name) {
        return Err(unsupported(format!("CREATE TABLE {table_name}: an index of that name is there already")));
    }
    if table_name.starts_with(KEPT) {
        return Err(unsupported(format!("CREATE TABLE {table_name}: {KEPT_FOR_SQLITE}")));
    }
    let refuse = |what: String| Err(unsupported(format!("CREATE TABLE {table_name}: {what}")));
    // Each column: its name, its kind, whether it says NOT NULL, whether its type is INTEGER alone.
    let mut columns: Vec<(String, Kind, bool, bool)> = Vec::new();
    // The keys: whether it is the primary key, its columns, and whether it is written on a column.
    let mut keys: Vec<(bool, Vec<String>)> = Vec::new();
    let mut foreign: Vec<(Vec<String>, &ForeignKeyConstraint)> = Vec::new();
    let mut checks = 0usize;
    for ColumnDef { name: column, data_type, options } in &table.columns {
        let mut column = column.clone();
        name(&mut column)?;
        let column = column.value;
        if columns.iter().any(|(c, ..)| *c == column) {
            return refuse(format!("two columns named {column}"));
        }
        let (kind, integer) = column_kind(data_type)?;
        let mut not_null = false;
        let mut autoincrement = false;
        let mut primary = false;
        for ColumnOptionDef { name: _, option } in options {
            match option {
                ColumnOption::Null | ColumnOption::Default(_) | ColumnOption::OnConflict(_) => {}
                ColumnOption::NotNull => not_null = true,
                ColumnOption::PrimaryKey(PrimaryKeyConstraint {
                    name: _,
                    index_name: None,
                    index_type: None,
                    columns: key,
                    include,
                    index_options,
                    characteristics: None,
                }) if key.is_empty() && include.is_empty() && index_options.is_empty() => {
                    primary = true;
                    keys.push((true, vec![column.clone()]));
                }
                ColumnOption::Unique(UniqueConstraint {
                    name: _,
                    index_name: None,
                    index_type_display: _,
                    index_type: None,
                    columns: key,
                    include,
                    index_options,
                    characteristics: None,
                    nulls_distinct: NullsDistinctOption::None,
                }) if key.is_empty() && include.is_empty() && index_options.is_empty() => {
                    keys.push((false, vec![column.clone()]));
                }
                ColumnOption::ForeignKey(fk) if fk.columns.is_empty() => foreign.push((vec![column.clone()], fk)),
                ColumnOption::Check(_) => checks += 1,
                ColumnOption::DialectSpecific(tokens)
                    if matches!(tokens.as_slice(), [Token::Word(w)] if w.value.eq_ignore_ascii_case("AUTOINCREMENT")) =>
                {
                    autoincrement = true;
                }
                other => {
                    return refuse(format!(
                        "the column option {other}: the SQLite dialect reads NULL, NOT NULL, DEFAULT, PRIMARY KEY, \
                         AUTOINCREMENT, UNIQUE, CHECK and REFERENCES"
                    ))
                }
            }
        }
        // SQLite takes it on an `INTEGER PRIMARY KEY` and nowhere else.
        if autoincrement && !(primary && integer) {
            return refuse(format!("AUTOINCREMENT on {column}, which is not an INTEGER PRIMARY KEY"));
        }
        columns.push((column, kind, not_null, integer));
    }
    for constraint in &table.constraints {
        let (primary, key) = match constraint {
            TableConstraint::PrimaryKey(PrimaryKeyConstraint {
                name: _,
                index_name: None,
                index_type: None,
                columns: key,
                include,
                index_options,
                characteristics: None,
            }) if include.is_empty() && index_options.is_empty() => (true, key),
            TableConstraint::Unique(UniqueConstraint {
                name: _,
                index_name: None,
                index_type_display: _,
                index_type: None,
                columns: key,
                include,
                index_options,
                characteristics: None,
                nulls_distinct: NullsDistinctOption::None,
            }) if include.is_empty() && index_options.is_empty() => (false, key),
            TableConstraint::Check(_) => {
                checks += 1;
                continue;
            }
            TableConstraint::ForeignKey(fk) => {
                let mut own = Vec::with_capacity(fk.columns.len());
                for id in &fk.columns {
                    let mut id = id.clone();
                    name(&mut id)?;
                    own.push(id.value);
                }
                foreign.push((own, fk));
                continue;
            }
            other => return refuse(format!("the table constraint {other}")),
        };
        let mut names = Vec::with_capacity(key.len());
        for IndexColumn { column, operator_class } in key {
            // A key over a column in an order, under a collation or over an expression is not a
            // key of the column as it is compared here.
            let OrderByExpr {
                expr: Expr::Identifier(id),
                options: OrderByOptions { sort: None, nulls_first: None },
                with_fill: None,
            } = column
            else {
                return refuse(format!("a key over {column}, which is not a column by its name"));
            };
            if operator_class.is_some() {
                return refuse("a key with an operator class".to_string());
            }
            let mut id = id.clone();
            name(&mut id)?;
            if !columns.iter().any(|(c, ..)| *c == id.value) {
                return refuse(format!("a key over {}, which is not a column of the table", id.value));
            }
            if names.contains(&id.value) {
                return refuse(format!("a key over the column {} twice", id.value));
            }
            names.push(id.value);
        }
        if names.is_empty() {
            return refuse("a key over no column".to_string());
        }
        keys.push((primary, names));
    }
    // One primary key, as SQLite has it: a second is an error there.
    let primary: Vec<&Vec<String>> = keys.iter().filter(|(primary, _)| *primary).map(|(_, key)| key).collect();
    if primary.len() > 1 {
        return refuse("two primary keys".to_string());
    }
    let primary: Option<Vec<String>> = primary.first().map(|key| (*key).clone());
    // The row id: a primary key of one column whose declared type is INTEGER, which SQLite gives
    // a value of its own in place of a NULL. `INTEGER PRIMARY KEY DESC`, which is not the row id,
    // the parser does not read.
    let rowid: Option<&str> = match primary.as_deref() {
        Some([one]) if columns.iter().any(|(c, _, _, integer)| c == one && *integer) => Some(one.as_str()),
        _ => None,
    };
    let read: Vec<(String, Kind, bool)> = columns
        .iter()
        .map(|(c, kind, not_null, _)| (c.clone(), *kind, *not_null || rowid == Some(c.as_str())))
        .collect();
    let own = Table { columns: read, primary, keys: keys.iter().map(|(_, key)| key.clone()).collect() };
    let never_null = |c: &String| own.columns.iter().any(|(name, _, not_null)| name == c && *not_null);
    let quoted = |n: &str| format!("\"{n}\"");
    let list = |names: &[String]| names.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(", ");
    let mut parts: Vec<String> = own
        .columns
        .iter()
        .map(|(c, kind, not_null)| {
            let ty = match kind {
                Kind::Integer => "bigint",
                Kind::Real => "double precision",
                Kind::Text | Kind::Date | Kind::DateTime => "text",
            };
            format!("{} {ty}{}", quoted(c), if *not_null { " NOT NULL" } else { "" })
        })
        .collect();
    for (primary, key) in &keys {
        let enforced = *primary && key.iter().all(never_null);
        parts.push(format!("{} ({})", if enforced { "PRIMARY KEY" } else { "UNIQUE" }, list(key)));
    }
    for (columns, fk) in &foreign {
        match reference(&table_name, &own, columns, fk, created)? {
            Ok(carried) => parts.push(carried),
            Err((why, keyless)) => {
                leave_out(&table_name, format!("FOREIGN KEY ({}), {why}", columns.join(", ")));
                created.keyless.extend(keyless);
            }
        }
    }
    if checks > 0 {
        leave_out(&table_name, format!("{checks} CHECK constraint(s), which the SQLite dialect does not read"));
    }
    let text = format!("CREATE TABLE {} ({})", quoted(&table_name), parts.join(", "));
    let read = crate::parse::sql(&PostgreSqlDialect {}, &text)
        .map_err(|e| unsupported(format!("internal: the table as read does not parse: {e}")))?;
    let [Statement::CreateTable(read)] = read.as_slice() else {
        return Err(unsupported("internal: the table as read is not one CREATE TABLE"));
    };
    // Whatever else the statement says: with the name, the columns and the constraints read above
    // put aside, it has to be the bare statement. `WITHOUT ROWID`, `STRICT`, `TEMPORARY` and
    // `AS SELECT` are not. `IF NOT EXISTS` says nothing of a table created once.
    let mut rest = table.clone();
    rest.name = read.name.clone();
    rest.columns = read.columns.clone();
    rest.constraints = read.constraints.clone();
    rest.if_not_exists = false;
    if rest != *read {
        return refuse(
            "the SQLite dialect reads a name, columns and keys, and this states something more (WITHOUT ROWID, \
             STRICT, TEMPORARY or AS SELECT)"
                .to_string(),
        );
    }
    created.tables.insert(table_name, own);
    Ok(Statement::CreateTable(read.clone()))
}

/// `CREATE INDEX` as the catalog reads it, in PostgreSQL's spelling: an index over columns of a
/// table created before it, each by its name. A `UNIQUE` one is a key of the table, to the
/// provers and to a `FOREIGN KEY` of a later table, as SQLite has it.
///
/// Built from what is read, as [`create_table`] builds its statement: an index over part of the
/// table (`WHERE`), over an expression or under a collation is refused. So is a name in double
/// quotes that is no column, which SQLite takes for a string and makes an index over, a `UNIQUE`
/// one a table of one row at most.
fn create_index(index: &CreateIndex, created: &mut Created) -> Result<Statement> {
    let one = |written: &ObjectName| match written.0.as_slice() {
        [ObjectNamePart::Identifier(id)] => {
            let mut id = id.clone();
            name(&mut id).map(|()| id.value)
        }
        _ => Err(unsupported(format!("CREATE INDEX: {written}, named with its database"))),
    };
    let Some(index_name) = &index.name else {
        return Err(unsupported("CREATE INDEX with no name"));
    };
    let index_name = one(index_name)?;
    let table_name = one(&index.table_name)?;
    let refuse = |what: String| Err(unsupported(format!("CREATE INDEX {index_name}: {what}")));
    if created.tables.contains_key(&index_name) || created.indexes.contains(&index_name) {
        return refuse("a table or an index of that name is there already".to_string());
    }
    if index_name.starts_with(KEPT) {
        return refuse(KEPT_FOR_SQLITE.to_string());
    }
    let Some(table) = created.tables.get_mut(&table_name) else {
        return refuse(format!("{table_name} is no table created before it"));
    };
    let mut columns: Vec<String> = Vec::with_capacity(index.columns.len());
    for IndexColumn { column, operator_class } in &index.columns {
        let OrderByExpr {
            expr: Expr::Identifier(id),
            options: OrderByOptions { sort: None | Some(OrderBySort::Asc | OrderBySort::Desc), nulls_first: None },
            with_fill: None,
        } = column
        else {
            return refuse(format!("an index over {column}, which is not a column by its name"));
        };
        if operator_class.is_some() {
            return refuse("an index with an operator class".to_string());
        }
        let mut id = id.clone();
        name(&mut id)?;
        if table.kind(&id.value).is_none() {
            return refuse(format!(
                "an index over {}, which is no column of {table_name}: in double quotes SQLite takes it for a string",
                id.value
            ));
        }
        if columns.contains(&id.value) {
            return refuse(format!("an index over the column {} twice", id.value));
        }
        columns.push(id.value);
    }
    if columns.is_empty() {
        return refuse("an index over no column".to_string());
    }
    // A `FOREIGN KEY` read before the index was read as one to no key, which the index may be.
    if index.unique && created.keyless.contains(&table_name) {
        return refuse(format!(
            "a UNIQUE index on {table_name} after a FOREIGN KEY to columns of it that were no key: create the index \
             before the table that refers to it"
        ));
    }
    let list = columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let unique = if index.unique { "UNIQUE " } else { "" };
    let text = format!("CREATE {unique}INDEX \"{index_name}\" ON \"{table_name}\" ({list})");
    let read = crate::parse::sql(&PostgreSqlDialect {}, &text)
        .map_err(|e| unsupported(format!("internal: the index as read does not parse: {e}")))?;
    let [Statement::CreateIndex(read)] = read.as_slice() else {
        return Err(unsupported("internal: the index as read is not one CREATE INDEX"));
    };
    // Whatever else the statement says: with the names and the columns read above put aside, it
    // has to be the bare statement. `IF NOT EXISTS` says nothing of an index created once.
    let mut rest = index.clone();
    rest.name = read.name.clone();
    rest.table_name = read.table_name.clone();
    rest.columns = read.columns.clone();
    rest.if_not_exists = false;
    if rest != *read {
        return refuse(
            "the SQLite dialect reads a name, a table and its columns, and this states something more (WHERE, for one)"
                .to_string(),
        );
    }
    if index.unique {
        table.keys.push(columns);
    }
    created.indexes.insert(index_name);
    Ok(Statement::CreateIndex(read.clone()))
}

/// The `FOREIGN KEY` `fk` of `table` over its `columns`, in PostgreSQL's spelling, or why it is
/// left out, with the table it points at where that is for want of a key there. `Err` of the
/// function is a statement SQLite itself rejects.
fn reference(
    table: &str,
    own: &Table,
    columns: &[String],
    fk: &ForeignKeyConstraint,
    created: &Created,
) -> Result<std::result::Result<String, (String, Option<String>)>> {
    let refuse = |what: String| Err(unsupported(format!("CREATE TABLE {table}: {what}")));
    let mut seen = BTreeSet::new();
    for c in columns {
        if own.kind(c).is_none() {
            return refuse(format!("a FOREIGN KEY over {c}, a column the table does not have"));
        }
        if !seen.insert(c) {
            return refuse(format!("a FOREIGN KEY over the column {c} twice"));
        }
    }
    let mut target = match fk.foreign_table.0.as_slice() {
        [ObjectNamePart::Identifier(id)] => id.clone(),
        _ => return refuse(format!("a FOREIGN KEY to {}, a table named with its database", fk.foreign_table)),
    };
    name(&mut target)?;
    let parent = if target.value == table {
        own
    } else if let Some(parent) = created.tables.get(&target.value) {
        parent
    } else {
        return Ok(Err((format!("to {}, a table not created before it", target.value), None)));
    };
    let mut to: Vec<String> = Vec::with_capacity(fk.referred_columns.len());
    for id in &fk.referred_columns {
        let mut id = id.clone();
        name(&mut id)?;
        to.push(id.value);
    }
    // With no columns named, the parent's primary key.
    if to.is_empty() {
        match &parent.primary {
            Some(primary) => to = primary.clone(),
            None => return Ok(Err((format!("to {}, which has no primary key", target.value), None))),
        }
    }
    if to.len() != columns.len() {
        return Ok(Err((format!("to {} columns of {}", to.len(), target.value), None)));
    }
    // SQLite takes a row of the child only where the columns named are a key of the parent, all
    // of one and no more.
    let same = |key: &Vec<String>| key.len() == to.len() && key.iter().all(|c| to.contains(c));
    if !parent.keys.iter().any(same) {
        return Ok(Err((format!("to columns of {} that are not a key of it", target.value), Some(target.value))));
    }
    for (c, p) in columns.iter().zip(&to) {
        // SQLite compares the two under the parent column's affinity: between two kinds that is
        // a conversion the plan does not have.
        if own.kind(c) != parent.kind(p) {
            return Ok(Err((format!("between {c} and {p} of {}, columns of two kinds", target.value), None)));
        }
    }
    let list = |names: &[String]| names.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    Ok(Ok(format!("FOREIGN KEY ({}) REFERENCES \"{}\" ({})", list(columns), target.value, list(&to))))
}

/// The walk that admits a query, node by node, and rewrites it for the lowering.
struct Admit<'a> {
    /// The tables of the pair.
    tables: &'a Created,
    /// The names of the `WITH` queries met so far, in the whole statement: a table of one of
    /// these names may be the query, whose columns are not followed.
    with: RefCell<BTreeSet<String>>,
    /// The names of the `WITH` queries that the query being admitted is one of, or that come
    /// after it in its `WITH`: see [`Admit::with`].
    ahead: RefCell<Vec<String>>,
}

/// Whether `e` is a condition as it is written: a comparison, a test, `LIKE`, or `AND`, `OR`,
/// `NOT` over them. To SQLite it is a value as well, the integer 1 or 0.
fn is_condition(e: &Expr) -> bool {
    use BinaryOperator::{And, Eq, Gt, GtEq, Lt, LtEq, NotEq, Or};
    match e {
        Expr::Nested(x) => is_condition(x),
        Expr::BinaryOp { op, .. } => matches!(op, And | Or | Eq | NotEq | Lt | LtEq | Gt | GtEq),
        Expr::UnaryOp { op: UnaryOperator::Not, .. }
        | Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::Between { .. }
        | Expr::In { .. }
        | Expr::Like { .. }
        | Expr::Exists { .. } => true,
        _ => false,
    }
}

/// Whether `e` is arithmetic as it is written, outside parentheses: `+`, `-`, `*`, `/`, `%` of two
/// values, or the negative of one.
fn is_arithmetic(e: &Expr) -> bool {
    use BinaryOperator::{Divide, Minus, Modulo, Multiply, Plus};
    match e {
        Expr::BinaryOp { op, .. } => matches!(op, Plus | Minus | Multiply | Divide | Modulo),
        Expr::UnaryOp { op: UnaryOperator::Minus, expr } => number(expr).is_none(),
        _ => false,
    }
}

/// Whether `e` is `||` of two values as it is written, outside parentheses.
fn is_joined(e: &Expr) -> bool {
    matches!(e, Expr::BinaryOp { op: BinaryOperator::StringConcat, .. })
}

/// The expression under the parentheses around `e`.
fn unwrapped(e: &Expr) -> &Expr {
    let mut inner = e;
    while let Expr::Nested(x) = inner {
        inner = x;
    }
    inner
}

/// The aliases a select gives to anything but the column of that name, as [`Admit`] left them:
/// in lower case.
fn aliases_of(projection: &[SelectItem]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for item in projection {
        let SelectItem::ExprWithAlias { expr, alias } = item else { continue };
        let itself = match unwrapped(expr) {
            Expr::Identifier(id) => id.value == alias.value,
            Expr::CompoundIdentifier(parts) => parts.last().is_some_and(|id| id.value == alias.value),
            _ => false,
        };
        if !itself && alias.value != NO_NAME {
            found.insert(alias.value.clone());
        }
    }
    found
}

/// The names a select gives its items, as [`Admit`] left them: every alias written, the ones of
/// a column's own name among them.
fn names_given(projection: &[SelectItem]) -> BTreeSet<&str> {
    projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. } if alias.value != NO_NAME => Some(alias.value.as_str()),
            _ => None,
        })
        .collect()
}

/// How many items of `projection` are the column `name`, or may hold it: a column of that name,
/// under any alias and of any table, and a `*`.
fn columns_named(projection: &[SelectItem], name: &str) -> usize {
    projection
        .iter()
        .filter(|item| match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => match unwrapped(e) {
                Expr::Identifier(id) => id.value == name,
                Expr::CompoundIdentifier(parts) => parts.last().is_some_and(|id| id.value == name),
                _ => false,
            },
            _ => true,
        })
        .count()
}

/// The first select of `body`: its own, or the leftmost of a chain of set operations.
fn leftmost(body: &SetExpr) -> Option<&Select> {
    match body {
        SetExpr::Select(s) => Some(s),
        SetExpr::SetOperation { left, .. } => leftmost(left),
        _ => None,
    }
}

/// Refuse `e`, an expression of the clause `clause`, where it names one of `aliases` without a
/// table, anywhere in it, a subquery included.
///
/// SQLite looks such a name up among the columns of the query's tables, and where none has it,
/// among the aliases of its select list, before it looks at a query around: `SELECT a + 1 AS x
/// FROM t WHERE x > 0` is a query of SQLite, and PostgreSQL reads `x` as a column of a query
/// around or not at all. Whether a table of the query has the name is not known here, so the
/// name is refused wherever it stands for more than the whole of a key.
fn refuse_alias(e: &Expr, aliases: &BTreeSet<String>, clause: &str) -> Result<()> {
    if aliases.is_empty() {
        return Ok(());
    }
    let found = visit_expressions(e, |x| match x {
        Expr::Identifier(id) if aliases.contains(&id.value) => ControlFlow::Break(id.value.clone()),
        _ => ControlFlow::Continue(()),
    });
    match found {
        ControlFlow::Break(alias) => Err(unsupported(format!(
            "the select alias {alias} named in {clause}: SQLite reads the select item there where no table of the \
             query has a column of that name, and PostgreSQL never does"
        ))),
        ControlFlow::Continue(()) => Ok(()),
    }
}

/// A key of `GROUP BY` or `ORDER BY` that is a literal: a whole number written out is a position
/// in the select list to SQLite and to PostgreSQL, and any other literal is a constant to one and
/// an error to the other.
fn literal_key(e: &Expr, clause: &str) -> Result<()> {
    let literal = match e {
        Expr::Value(v) => !matches!(&v.value, SqlValue::Number(n, false) if n.bytes().all(|b| b.is_ascii_digit())),
        Expr::Nested(_) | Expr::UnaryOp { .. } => matches!(unwrapped(e), Expr::Value(_) | Expr::UnaryOp { .. }),
        _ => false,
    };
    if literal {
        return Err(unsupported(format!(
            "the {clause} key {e}: a constant that is not a whole number written out, a position in the select list"
        )));
    }
    Ok(())
}

/// What the dialect reads of a `LIMIT`: counts written out in digits, which the token list
/// holds to 18 of them. To SQLite a negative count is no bound at all, a float is one where it is
/// whole, a string where it reads as a number, and anything else an error once the query runs.
const NOT_A_COUNT: &str = "LIMIT or OFFSET of anything but a whole number written out in digits: SQLite takes a \
                           negative one for no bound, and a string or a float for the number it reads as";

/// Admit the `LIMIT` of a query: `LIMIT n`, `LIMIT n OFFSET m` and `LIMIT m, n`, which is
/// `LIMIT n OFFSET m` and is written so for the lowering. An `OFFSET 0` is left out, so that
/// `LIMIT 0, n` is the plan of `LIMIT n`.
fn slice(limit_clause: &mut Option<LimitClause>) -> Result<()> {
    if let Some(LimitClause::OffsetCommaLimit { offset, limit }) = limit_clause {
        let null = || Expr::Value(SqlValue::Null.into());
        let (value, limit) = (std::mem::replace(offset, null()), std::mem::replace(limit, null()));
        *limit_clause = Some(LimitClause::LimitOffset {
            limit: Some(limit),
            offset: Some(Offset { value, rows: OffsetRows::None }),
            limit_by: Vec::new(),
        });
    }
    let count = |e: &Expr| number(e).is_some_and(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()));
    match limit_clause {
        None => Ok(()),
        Some(LimitClause::LimitOffset { limit: Some(limit), offset, limit_by }) if limit_by.is_empty() => {
            let plain = match offset {
                None => true,
                Some(Offset { value, rows: OffsetRows::None }) => count(value),
                Some(_) => false,
            };
            if !(count(limit) && plain) {
                return Err(unsupported(NOT_A_COUNT));
            }
            // An offset of no row is no offset, and the plan of the slice without one.
            if offset.as_ref().is_some_and(|skip| number(&skip.value).is_some_and(|text| text.bytes().all(|b| b == b'0'))) {
                *offset = None;
            }
            Ok(())
        }
        Some(_) => Err(unsupported("OFFSET without LIMIT, or LIMIT ... BY, which SQLite does not have")),
    }
}

fn plain_wildcard(options: &WildcardAdditionalOptions) -> Result<()> {
    let WildcardAdditionalOptions {
        wildcard_token: _,
        opt_ilike,
        opt_exclude,
        opt_except,
        opt_replace,
        opt_rename,
        opt_alias,
    } = options;
    if opt_ilike.is_some()
        || opt_exclude.is_some()
        || opt_except.is_some()
        || opt_replace.is_some()
        || opt_rename.is_some()
        || opt_alias.is_some()
    {
        return Err(unsupported("`*` with EXCLUDE, EXCEPT, REPLACE, RENAME or an alias"));
    }
    Ok(())
}

/// The float `text` spells, a number with a point, as the lowering reads a float: PostgreSQL's
/// `float8 '…'` over the shortest text of that float, so that `1.50` and `1.5` are one literal.
/// To PostgreSQL a number with a point is a `numeric`, which SQLite does not have.
fn float_literal(text: &str) -> Result<Expr> {
    let value: f64 = text.parse().map_err(|_| unsupported(format!("the number {text}")))?;
    if !value.is_finite() {
        return Err(unsupported(format!("the number {text}")));
    }
    // `-0.0` is the float 0.0 to every comparison SQLite makes.
    let value = if value == 0.0 { 0.0 } else { value };
    let read = crate::parse::sql(&PostgreSqlDialect {}, &format!("SELECT float8 '{value:?}'"))
        .map_err(|e| unsupported(format!("internal: the float as read does not parse: {e}")))?;
    let item = match read.as_slice() {
        [Statement::Query(q)] => match q.body.as_ref() {
            SetExpr::Select(s) => s.projection.first(),
            _ => None,
        },
        _ => None,
    };
    match item {
        Some(SelectItem::UnnamedExpr(e)) => Ok(e.clone()),
        _ => Err(unsupported("internal: the float as read is not one select item")),
    }
}

/// The text of `e` where it is a number written out.
fn number(e: &Expr) -> Option<&str> {
    match e {
        Expr::Value(v) => match &v.value {
            SqlValue::Number(text, false) => Some(text.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// The text of `e` where it is a string written out, in parentheses or not.
fn string(e: &Expr) -> Option<&str> {
    match unwrapped(e) {
        Expr::Value(v) => match &v.value {
            SqlValue::SingleQuotedString(text) => Some(text.as_str()),
            _ => None,
        },
        _ => None,
    }
}

impl Admit<'_> {
    /// How many of the tables of `from` have a column named `column`, or may have one: a table
    /// of the pair is known to, and a derived table or a `WITH` query is counted as one that may.
    fn having(&self, from: &[TableWithJoins], column: &str) -> usize {
        let factors = from.iter().flat_map(|t| std::iter::once(&t.relation).chain(t.joins.iter().map(|j| &j.relation)));
        factors
            .filter(|factor| match factor {
                TableFactor::Table { name: ObjectName(parts), .. } => match parts.as_slice() {
                    [ObjectNamePart::Identifier(id)] if !self.with.borrow().contains(&id.value) => {
                        self.tables.tables.get(&id.value).is_none_or(|table| table.kind(column).is_some())
                    }
                    _ => true,
                },
                _ => true,
            })
            .count()
    }

    /// Admit `q`. `nameable` says its columns can be named from outside, a derived table's or a
    /// `WITH` query's.
    fn query(&self, q: &mut Query, nameable: bool) -> Result<()> {
        let Query {
            with,
            body,
            order_by,
            limit_clause,
            fetch,
            locks,
            for_clause,
            settings,
            format_clause,
            pipe_operators,
        } = q;
        if fetch.is_some() || for_clause.is_some() || settings.is_some() || format_clause.is_some() {
            return Err(unsupported("FETCH, FOR or a clause of another dialect after a query"));
        }
        if !locks.is_empty() || !pipe_operators.is_empty() {
            return Err(unsupported("a locking clause or a pipe operator, which SQLite does not have"));
        }
        slice(limit_clause)?;
        if let Some(with) = with {
            self.with(with)?;
        }
        self.body(body, nameable, true)?;
        let (aliases, compound) = match body.as_ref() {
            SetExpr::Select(s) => (aliases_of(&s.projection), false),
            _ => (BTreeSet::new(), true),
        };
        if let Some(OrderBy { kind, interpolate }) = order_by {
            let OrderByKind::Expressions(keys) = kind else {
                return Err(unsupported("ORDER BY ALL"));
            };
            if interpolate.is_some() {
                return Err(unsupported("ORDER BY ... INTERPOLATE"));
            }
            for OrderByExpr { expr, options: OrderByOptions { sort, nulls_first }, with_fill } in keys {
                if with_fill.is_some() {
                    return Err(unsupported("ORDER BY ... WITH FILL"));
                }
                // SQLite sorts a NULL below every value: first in an ascending order and last in
                // a descending one, unless the key says. Written out, so that the lowering does
                // not read PostgreSQL's default, which is the other way round.
                let descending = match sort {
                    None | Some(OrderBySort::Asc) => false,
                    Some(OrderBySort::Desc) => true,
                    Some(OrderBySort::Using(_)) => return Err(unsupported("ORDER BY ... USING")),
                };
                if nulls_first.is_none() {
                    *nulls_first = Some(!descending);
                }
                literal_key(expr, "ORDER BY")?;
                let whole = matches!(expr, Expr::Identifier(_)) || number(expr).is_some();
                // Under a set operation SQLite looks a key up in each of its queries in turn.
                if compound && !whole {
                    return Err(unsupported(format!(
                        "the ORDER BY key {expr} of a set operation: the SQLite dialect reads a position or a \
                         column's name there"
                    )));
                }
                self.value(expr)?;
                if !whole {
                    refuse_alias(expr, &aliases, "an ORDER BY key")?;
                }
                // A name that is no alias of the select list SQLite looks up among the tables,
                // where PostgreSQL reads the column of that name the select returns. With two
                // tables that have it SQLite rejects the query, or, under a set operation, goes
                // on to the next query's columns.
                if let (Expr::Identifier(id), Some(first)) = (&*expr, leftmost(body)) {
                    let alias = names_given(&first.projection).contains(id.value.as_str());
                    if !alias && self.having(&first.from, &id.value) > 1 {
                        return Err(unsupported(format!(
                            "the ORDER BY key {}: no alias of the select list, and more than one table of the query \
                             may have a column of that name, which SQLite then rejects or reads off another query \
                             of the set operation",
                            id.value
                        )));
                    }
                    // Under a set operation SQLite then takes the first select item that is the
                    // column, under whatever alias, where PostgreSQL takes the item of that name.
                    if !alias && compound && columns_named(&first.projection, &id.value) != 1 {
                        return Err(unsupported(format!(
                            "the ORDER BY key {} of a set operation: no alias of its first select list, where \
                             SQLite sorts by the first item that is the column of that name, under any alias, and \
                             PostgreSQL by the item of that name",
                            id.value
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Admit the queries of `with`, each in turn.
    ///
    /// To SQLite every query of a `WITH` is in reach of every other, and of itself: `RECURSIVE` is
    /// a word it does not need. So a query that names itself is a recursive one, and one that
    /// names a later query of its `WITH` reads that query, where PostgreSQL reads the table of
    /// that name, or nothing. While a query is admitted its own name and the later ones are
    /// therefore no tables ([`Admit::factor`]).
    fn with(&self, with: &mut With) -> Result<()> {
        let With { with_token: _, recursive, cte_tables } = with;
        if *recursive {
            return Err(unsupported("WITH RECURSIVE"));
        }
        let mut names: Vec<String> = Vec::new();
        for Cte { alias, query: _, from, materialized, closing_paren_token: _ } in cte_tables.iter_mut() {
            if from.is_some() || materialized.is_some() {
                return Err(unsupported("a WITH query with FROM or MATERIALIZED"));
            }
            self.table_alias(alias)?;
            if names.contains(&alias.name.value) {
                return Err(unsupported(format!("two WITH queries named {} in one WITH", alias.name.value)));
            }
            names.push(alias.name.value.clone());
        }
        for (i, cte) in cte_tables.iter_mut().enumerate() {
            let outside = self.ahead.borrow().len();
            self.ahead.borrow_mut().extend(names[i..].iter().cloned());
            let admitted = self.query(&mut cte.query, true);
            self.ahead.borrow_mut().truncate(outside);
            admitted?;
            self.with.borrow_mut().insert(names[i].clone());
        }
        Ok(())
    }

    /// An alias of a table, a derived table or a `WITH` query: a name, and no list of columns.
    fn table_alias(&self, alias: &mut TableAlias) -> Result<()> {
        let TableAlias { explicit: _, name: alias, columns, at } = alias;
        if !columns.is_empty() || at.is_some() {
            return Err(unsupported(format!("the alias {alias} with a list of column names")));
        }
        name(alias)
    }

    /// Admit `body`. `leftmost` says it is the first query of its set operation, or no part of
    /// one.
    fn body(&self, body: &mut SetExpr, nameable: bool, leftmost: bool) -> Result<()> {
        match body {
            SetExpr::Select(s) => self.select(s, nameable && leftmost),
            SetExpr::SetOperation { left, op, set_quantifier, right } => {
                let read = matches!(
                    (&*op, &*set_quantifier),
                    (SetOperator::Union, SetQuantifier::None | SetQuantifier::All)
                        | (SetOperator::Intersect | SetOperator::Except, SetQuantifier::None)
                );
                if !read {
                    return Err(unsupported(format!(
                        "{op} {set_quantifier}: SQLite has UNION, UNION ALL, INTERSECT and EXCEPT"
                    )));
                }
                // SQLite groups a chain of set operations from the left, whatever they are, and
                // takes no parentheses around one. The parser binds INTERSECT first, so a set
                // operation on the right of another is one SQLite groups otherwise.
                if !matches!(right.as_ref(), SetExpr::Select(_)) {
                    return Err(unsupported(
                        "a set operation to the right of another: SQLite groups a chain of them from the left, \
                         INTERSECT included, and takes no parentheses around one",
                    ));
                }
                self.body(left, nameable, leftmost)?;
                self.body(right, nameable, false)
            }
            SetExpr::Query(_) => Err(unsupported("a query in parentheses as a query, which SQLite does not take")),
            SetExpr::Values(_) => Err(unsupported("VALUES as a query")),
            SetExpr::Table(_) => Err(unsupported("TABLE as a query")),
            _ => Err(unsupported("a statement that changes data, as a query")),
        }
    }

    fn select(&self, s: &mut Select, nameable: bool) -> Result<()> {
        let Select {
            select_token: _,
            optimizer_hints,
            distinct,
            select_modifiers,
            top,
            top_before_distinct,
            projection,
            exclude,
            into,
            from,
            lateral_views,
            prewhere,
            selection,
            connect_by,
            group_by,
            cluster_by,
            distribute_by,
            sort_by,
            having,
            named_window,
            qualify,
            window_before_qualify,
            value_table_mode,
            flavor,
        } = s;
        if !matches!(distinct, None | Some(Distinct::Distinct | Distinct::All)) {
            return Err(unsupported("DISTINCT ON"));
        }
        if !named_window.is_empty() {
            return Err(unsupported("a WINDOW clause"));
        }
        if !optimizer_hints.is_empty()
            || select_modifiers.is_some()
            || top.is_some()
            || *top_before_distinct
            || exclude.is_some()
            || into.is_some()
            || !lateral_views.is_empty()
            || prewhere.is_some()
            || !connect_by.is_empty()
            || !cluster_by.is_empty()
            || !distribute_by.is_empty()
            || !sort_by.is_empty()
            || qualify.is_some()
            || *window_before_qualify
            || value_table_mode.is_some()
            || !matches!(flavor, SelectFlavor::Standard)
        {
            return Err(unsupported("a clause of another dialect in SELECT (TOP, INTO, QUALIFY, ...)"));
        }
        // A comma between two tables is a join to SQLite, of the rank of `JOIN` and grouped with it
        // from the left: `a, b JOIN c ON ...` joins `c` to the rows of `a` and `b`, where
        // PostgreSQL joins it to `b` alone.
        if from.len() > 1 {
            let after = from.split_off(1);
            for TableWithJoins { relation, joins } in after {
                let join_operator = JoinOperator::CrossJoin(JoinConstraint::None);
                from[0].joins.push(Join { relation, global: false, join_operator });
                from[0].joins.extend(joins);
            }
        }
        for TableWithJoins { relation, joins } in from.iter_mut() {
            self.factor(relation)?;
            for Join { relation, global, join_operator } in joins {
                if *global {
                    return Err(unsupported("GLOBAL JOIN"));
                }
                self.factor(relation)?;
                match join_operator {
                    JoinOperator::Join(JoinConstraint::On(on))
                    | JoinOperator::Inner(JoinConstraint::On(on))
                    | JoinOperator::Left(JoinConstraint::On(on))
                    | JoinOperator::LeftOuter(JoinConstraint::On(on)) => self.condition(on)?,
                    JoinOperator::CrossJoin(JoinConstraint::None) => {}
                    // To SQLite `JOIN` and `INNER JOIN` with no `ON` are `CROSS JOIN`.
                    JoinOperator::Join(JoinConstraint::None) | JoinOperator::Inner(JoinConstraint::None) => {
                        *join_operator = JoinOperator::CrossJoin(JoinConstraint::None);
                    }
                    _ => {
                        return Err(unsupported(
                            "a join that is not [INNER] JOIN [... ON], LEFT [OUTER] JOIN ... ON or CROSS JOIN \
                             (NATURAL, USING, RIGHT and FULL are not read)",
                        ))
                    }
                }
            }
        }
        // Two tables of one name in a `FROM`: which of them a column is read off is SQLite's to say.
        let mut named = BTreeSet::new();
        for factor in from.iter().flat_map(|t| std::iter::once(&t.relation).chain(t.joins.iter().map(|j| &j.relation))) {
            let name = match factor {
                TableFactor::Table { alias: Some(alias), .. } | TableFactor::Derived { alias: Some(alias), .. } => {
                    &alias.name.value
                }
                TableFactor::Table { name: ObjectName(parts), .. } => match parts.as_slice() {
                    [ObjectNamePart::Identifier(id)] => &id.value,
                    _ => continue,
                },
                _ => continue,
            };
            if !named.insert(name.clone()) {
                return Err(unsupported(format!("two tables named {name} in one FROM")));
            }
        }
        // What the rest of the query, or a query around a derived table, can call each item.
        let mut unnamed = false;
        let mut names: Vec<Option<String>> = Vec::new();
        for item in projection.iter_mut() {
            match self.item(item)? {
                Named::Column(name) | Named::Alias(name) => names.push(Some(name)),
                Named::Columns => names.push(None),
                Named::ByItsText => unnamed = true,
            }
        }
        // SQLite names an item with no alias after its text, `count(*)` or `a + 1`, and a query
        // around can spell that name in quotes. The lowering gives the item no name, so a name
        // that could be such a text must not be another item's.
        if nameable && unnamed && !names.iter().all(|n| n.as_deref().is_some_and(|n| ordinary(n) && n != "null")) {
            return Err(unsupported(
                "a derived table or WITH query that selects a value with no alias beside `*` or a name that is not \
                 a plain word: SQLite names the value after its text, which such a name may be; give it an alias",
            ));
        }
        if let Some(e) = selection {
            self.condition(e)?;
        }
        let aliases = aliases_of(projection);
        let on = from.iter().flat_map(|t| &t.joins).filter_map(|join| match &join.join_operator {
            JoinOperator::Join(JoinConstraint::On(on))
            | JoinOperator::Inner(JoinConstraint::On(on))
            | JoinOperator::Left(JoinConstraint::On(on))
            | JoinOperator::LeftOuter(JoinConstraint::On(on)) => Some(on),
            _ => None,
        });
        for e in on.chain(selection.iter()) {
            refuse_alias(e, &aliases, "WHERE or ON")?;
        }
        let grouped = match group_by {
            GroupByExpr::Expressions(keys, modifiers) if modifiers.is_empty() => {
                for key in keys.iter_mut() {
                    literal_key(key, "GROUP BY")?;
                    self.value(key)?;
                    if !matches!(key, Expr::Identifier(_)) {
                        refuse_alias(key, &aliases, "a GROUP BY key")?;
                    }
                }
                !keys.is_empty()
            }
            _ => return Err(unsupported("GROUP BY ALL, or GROUP BY with a modifier")),
        };
        if let Some(e) = having {
            self.condition(e)?;
            refuse_alias(e, &aliases, "HAVING")?;
            // SQLite rejects it of a query that is not an aggregate one, and the plan makes one
            // group of the rows. A query is one by its `GROUP BY` or by an aggregate among its
            // select items: one in the `HAVING` itself does not make it one.
            let mut items = projection.iter().filter_map(|item| match item {
                SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
                _ => None,
            });
            if !grouped && !items.any(aggregates) {
                return Err(unsupported(
                    "HAVING in a query with no GROUP BY and no aggregate among its select items, which SQLite rejects",
                ));
            }
        }
        Ok(())
    }

    fn factor(&self, factor: &mut TableFactor) -> Result<()> {
        match factor {
            TableFactor::Table {
                name: ObjectName(parts),
                alias,
                args: None,
                with_hints,
                version: None,
                with_ordinality: false,
                partitions,
                json_path: None,
                sample: None,
                index_directives,
                inheritance: None,
            } if with_hints.is_empty() && partitions.is_empty() && index_directives.is_empty() => {
                let [ObjectNamePart::Identifier(id)] = parts.as_mut_slice() else {
                    return Err(unsupported("a table named with its database"));
                };
                name(id)?;
                if self.ahead.borrow().contains(&id.value) {
                    return Err(unsupported(format!(
                        "the WITH query {0} named in itself, or in a query of its WITH before it: to SQLite that is \
                         the WITH query, a recursive one where it names itself, and to PostgreSQL the table {0}",
                        id.value
                    )));
                }
                alias.as_mut().map_or(Ok(()), |a| self.table_alias(a))
            }
            TableFactor::Table { name, .. } => {
                Err(unsupported(format!("the table {name} with a hint, an index or arguments")))
            }
            TableFactor::Derived { lateral: false, subquery, alias: Some(alias), sample: None } => {
                self.table_alias(alias)?;
                self.query(subquery, true)
            }
            TableFactor::Derived { lateral: true, .. } => Err(unsupported("LATERAL")),
            TableFactor::Derived { .. } => Err(unsupported(
                "a derived table without an alias: not read yet in the SQLite dialect; give it one",
            )),
            TableFactor::NestedJoin { .. } => Err(unsupported("a join in parentheses: not read in the SQLite dialect")),
            _ => Err(unsupported("a FROM item that is not a table or a derived table")),
        }
    }

    fn item(&self, item: &mut SelectItem) -> Result<Named> {
        match item {
            SelectItem::UnnamedExpr(e) => {
                self.value(e)?;
                // SQLite names a column after itself, in parentheses too, which are no part of what
                // it parses: `(c)` and `((t.c))` are the column `c`, and a query around reads them
                // by that name. So the parentheses go, and the lowering names the item as it names
                // the column. Anything else SQLite names after its text: the item gets a name
                // nothing spells, and a name that may be such a text is refused where it could be
                // read off the item (`Scope::try_resolve`).
                while let Expr::Nested(inner) = e {
                    if !matches!(crate::casts::unwrap_nested(inner), Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
                        break;
                    }
                    *e = std::mem::replace(&mut **inner, Expr::Value(SqlValue::Null.into()));
                }
                match &*e {
                    Expr::Identifier(id) => Ok(Named::Column(id.value.clone())),
                    Expr::CompoundIdentifier(parts) => {
                        Ok(Named::Column(parts.last().map(|id| id.value.clone()).unwrap_or_default()))
                    }
                    _ => {
                        let expr = std::mem::replace(e, Expr::Value(SqlValue::Null.into()));
                        *item = SelectItem::ExprWithAlias { expr, alias: Ident::with_quote('"', NO_NAME) };
                        Ok(Named::ByItsText)
                    }
                }
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                self.value(expr)?;
                name(alias)?;
                Ok(Named::Alias(alias.value.clone()))
            }
            SelectItem::ExprWithAliases { .. } => Err(unsupported("a select item with several aliases")),
            SelectItem::Wildcard(options) => plain_wildcard(options).map(|()| Named::Columns),
            SelectItem::QualifiedWildcard(kind, options) => {
                plain_wildcard(options)?;
                let SelectItemQualifiedWildcardKind::ObjectName(ObjectName(parts)) = kind else {
                    return Err(unsupported("`.*` after an expression"));
                };
                let [ObjectNamePart::Identifier(id)] = parts.as_mut_slice() else {
                    return Err(unsupported("`.*` after a table named with its database"));
                };
                name(id)?;
                Ok(Named::Columns)
            }
        }
    }

    /// Admit `e`, which stands where SQLite reads a value, and put the integer SQLite makes of a
    /// condition in the place of one: 1 where it holds, 0 where it does not, and NULL where it
    /// is neither ([`crate::mysql::as_integer`]).
    fn value(&self, e: &mut Expr) -> Result<()> {
        if let Expr::Nested(x) = e {
            return self.value(x);
        }
        self.walk(e)?;
        if is_condition(e) {
            *e = crate::mysql::as_integer(std::mem::replace(e, Expr::Value(SqlValue::Null.into())));
        }
        Ok(())
    }

    /// Admit `e`, which stands where SQLite reads a condition: `WHERE`, `ON`, `HAVING`, `WHEN`,
    /// and the operands of `AND`, `OR` and `NOT`. A value there is true where it is a number
    /// other than 0, and is written so ([`crate::mysql::as_condition`]); the audit of the plan
    /// refuses the test of a string, which SQLite reads as the number it begins with.
    fn condition(&self, e: &mut Expr) -> Result<()> {
        if let Expr::Nested(x) = e {
            return self.condition(x);
        }
        self.walk(e)?;
        if !is_condition(e) {
            // Against 0 a number written out is what it is to SQLite; a string is not.
            if number(unwrapped(e)).is_none() {
                unsettle(AS_A_CONDITION);
            }
            *e = crate::mysql::as_condition(std::mem::replace(e, Expr::Value(SqlValue::Null.into())));
        }
        Ok(())
    }

    /// Admit `e`, an operand of `operator`: a value, and a condition only in parentheses.
    /// SQLite ranks `=`, `<>`, `IS` and `IN` below `<` and its kin, and the parser ranks them
    /// alike, so `a = b < c` is `a = (b < c)` to one and `(a = b) < c` to the other. In
    /// parentheses a condition is one operand whoever groups the rest.
    fn operand(&self, e: &mut Expr, operator: &str) -> Result<()> {
        if !matches!(e, Expr::Nested(_)) && is_condition(e) {
            return Err(unsupported(format!(
                "the condition {e} as an operand of {operator} without parentheses: SQLite may group it otherwise \
                 than the parser (`a = b < c` is `a = (b < c)` to it); write it in parentheses"
            )));
        }
        self.value(e)
    }

    /// Admit `e` and what is under it, each part where SQLite reads it, as a value or as a
    /// condition. A condition is an operand of a comparison, of arithmetic or of a test only in
    /// parentheses ([`Admit::operand`]), so the order in which SQLite and the parser group two
    /// comparisons, which differs, is never asked.
    fn walk(&self, e: &mut Expr) -> Result<()> {
        // A number with a point, with its sign: a float, which is no `numeric` of PostgreSQL's.
        let float = match &*e {
            Expr::Value(_) => number(e).filter(|text| text.contains('.')).map(str::to_string),
            Expr::UnaryOp { op: UnaryOperator::Minus, expr } => {
                number(expr).filter(|text| text.contains('.')).map(|text| format!("-{text}"))
            }
            _ => None,
        };
        if let Some(text) = float {
            *e = float_literal(&text)?;
            return Ok(());
        }
        if let Expr::Function(f) = e {
            let named = |word: &str| {
                matches!(f.name.0.as_slice(), [ObjectNamePart::Identifier(id)]
                    if id.quote_style.is_none() && id.value.eq_ignore_ascii_case(word))
            };
            if named("IIF") {
                *e = iif(f)?;
            } else if named("AVG") {
                *e = self.average(f)?;
                return Ok(());
            }
        }
        if let Expr::Cast { kind, expr, data_type, format } = e {
            if !matches!(kind, CastKind::Cast) || format.is_some() {
                return Err(unsupported("a conversion that is not CAST(value AS type)"));
            }
            let marker = cast_marker(data_type)?;
            self.value(expr)?;
            let value = std::mem::replace(expr.as_mut(), Expr::Value(SqlValue::Null.into()));
            *e = marked(marker, vec![value]);
            return Ok(());
        }
        // `x LIKE 'pattern'`. SQLite matches without the case of ASCII letters, which is to match
        // the two in lower case as PostgreSQL's `LIKE` does: so the plan holds SQLite's `LOWER`
        // of the value and the pattern in lower case, and `'%al%'` and `'%Al%'` are one pattern.
        if let Expr::Like { negated: _, any, expr, pattern, escape_char } = e {
            if *any || escape_char.is_some() {
                return Err(unsupported("LIKE with ESCAPE or ANY"));
            }
            self.operand(expr, "LIKE")?;
            let Some(text) = string(pattern) else {
                return Err(unsupported(
                    "LIKE with a pattern that is not a string written out: the SQLite dialect reads the pattern it \
                     can put in lower case",
                ));
            };
            // The one sign SQLite and PostgreSQL read otherwise in a pattern.
            if text.contains('\\') {
                return Err(unsupported(
                    "a backslash in a LIKE pattern: SQLite matches it as itself, and PostgreSQL's LIKE, as which the \
                     plan states the match, reads an escape",
                ));
            }
            let folded = SqlValue::SingleQuotedString(text.to_ascii_lowercase());
            **pattern = Expr::Value(folded.into());
            let value = std::mem::replace(expr.as_mut(), Expr::Value(SqlValue::Null.into()));
            **expr = marked(LOWER_OF, vec![value]);
            return Ok(());
        }
        // `SUBSTR(x, start)` and `SUBSTR(x, start, length)`, which SQLite spells `SUBSTRING` as well.
        if let Expr::Substring { expr, substring_from, substring_for, special, shorthand: _ } = e {
            let Some(from) = substring_from.as_mut().filter(|_| *special) else {
                return Err(unsupported(
                    "SUBSTRING with FROM or FOR, or with no position: SQLite has SUBSTR(x, start) and SUBSTR(x, \
                     start, length)",
                ));
            };
            self.value(expr)?;
            self.value(from)?;
            let taken = |x: &mut Expr| std::mem::replace(x, Expr::Value(SqlValue::Null.into()));
            let mut args = vec![taken(expr), taken(from)];
            if let Some(length) = substring_for {
                self.value(length)?;
                args.push(taken(length));
            }
            *e = marked(SUBSTR_OF, args);
            return Ok(());
        }
        // `TRIM(x)`, of the blanks at both ends, and `TRIM(x, y)`, of the characters of `y`.
        if let Expr::Trim { expr, trim_where, trim_what, trim_characters } = e {
            if trim_where.is_some() || trim_what.is_some() {
                return Err(unsupported("TRIM with BOTH, LEADING, TRAILING or FROM, which SQLite does not have"));
            }
            let taken = |x: &mut Expr| std::mem::replace(x, Expr::Value(SqlValue::Null.into()));
            self.value(expr)?;
            let mut args = vec![taken(expr)];
            match trim_characters.as_deref_mut() {
                None => {}
                Some([characters]) => {
                    self.value(characters)?;
                    args.push(taken(characters));
                }
                Some(_) => return Err(unsupported("TRIM of more than two arguments, which SQLite does not have")),
            }
            *e = marked(TRIM_OF, args);
            return Ok(());
        }
        match e {
            Expr::Identifier(id) => name(id),
            Expr::CompoundIdentifier(parts) => match parts.as_mut_slice() {
                [table, column] => {
                    name(table)?;
                    name(column)
                }
                _ => Err(unsupported("a column named with its database")),
            },
            Expr::Value(v) => match &v.value {
                SqlValue::Number(_, false) | SqlValue::SingleQuotedString(_) | SqlValue::Null => Ok(()),
                SqlValue::Boolean(_) => {
                    Err(unsupported("TRUE or FALSE: to SQLite the integers 1 and 0, which are not read as such yet"))
                }
                other => Err(unsupported(format!("the literal {other}"))),
            },
            Expr::Nested(x) => self.value(x),
            Expr::UnaryOp { op: UnaryOperator::Not, expr } => self.condition(expr),
            // The sign of a number written out, or the negative of a value.
            Expr::UnaryOp { op: UnaryOperator::Minus, expr } => match number(expr) {
                Some(_) => Ok(()),
                None if is_joined(expr) => {
                    Err(unsupported("the negative of `||` without parentheses, which SQLite and the parser may group in two ways"))
                }
                None => self.operand(expr, "-"),
            },
            // SQLite drops a `+` before a value, and with it the affinity of a column.
            Expr::UnaryOp { op, .. } => Err(unsupported(format!("the operator {op} before a value"))),
            Expr::BinaryOp { left, op, right } => {
                use BinaryOperator::{
                    And, Divide, Eq, Gt, GtEq, Lt, LtEq, Minus, Modulo, Multiply, NotEq, Or, Plus, StringConcat,
                };
                // SQLite ranks `||` above `*`, and the parser beside it: `2 * 3 || 4` is
                // `2 * (3 || 4)` to one and `(2 * 3) || 4` to the other. In parentheses either is
                // one operand whoever groups the rest.
                let (joins, computes) = (matches!(op, StringConcat), matches!(op, Plus | Minus | Multiply | Divide | Modulo));
                if [&*left, &*right].into_iter().any(|x| (joins && is_arithmetic(x)) || (computes && is_joined(x))) {
                    return Err(unsupported(
                        "`||` beside arithmetic without parentheses: SQLite joins before it multiplies (`2 * 3 || 4` \
                         is `2 * (3 || 4)` to it), and the parser may group the two otherwise; write one of them in \
                         parentheses",
                    ));
                }
                match op {
                    And | Or => {
                        self.condition(left)?;
                        self.condition(right)
                    }
                    Eq | NotEq | Lt | LtEq | Gt | GtEq | Plus | Minus | Multiply | Divide | Modulo | StringConcat => {
                        let sign = op.to_string();
                        self.operand(left, &sign)?;
                        self.operand(right, &sign)
                    }
                    _ => Err(unsupported(format!("the operator {op}: not read yet in the SQLite dialect"))),
                }
            }
            Expr::IsNull(x) | Expr::IsNotNull(x) => self.operand(x, "IS NULL"),
            Expr::Between { expr, negated: _, low, high } => {
                self.operand(expr, "BETWEEN")?;
                self.operand(low, "BETWEEN")?;
                self.operand(high, "BETWEEN")
            }
            Expr::In { expr, target: InTarget::List(list), negated: _, global: false } if !list.is_empty() => {
                self.operand(expr, "IN")?;
                // A member that may be a column, which has no affinity in a list.
                let written = |x: &Expr| match unwrapped(x) {
                    Expr::Value(_) => true,
                    Expr::UnaryOp { op: UnaryOperator::Minus, expr } => number(expr).is_some(),
                    _ => false,
                };
                if !list.iter().all(written) {
                    unsettle(LISTED);
                }
                list.iter_mut().try_for_each(|x| self.value(x))
            }
            Expr::In { expr, target: InTarget::Subquery(q), negated: _, global: false } => {
                self.operand(expr, "IN")?;
                self.query(q, false)
            }
            Expr::Exists { subquery, negated: _ } => self.query(subquery, false),
            Expr::Subquery(q) => self.query(q, false),
            // `CASE x WHEN v` compares `x` with each `v`, values; `CASE WHEN c` tests `c`.
            Expr::Case { case_token: _, end_token: _, operand, conditions, else_result } => {
                let simple = operand.is_some();
                if let Some(x) = operand {
                    self.value(x)?;
                }
                for CaseWhen { condition, result } in conditions {
                    if simple {
                        self.value(condition)?;
                    } else {
                        self.condition(condition)?;
                    }
                    self.value(result)?;
                }
                else_result.as_mut().map_or(Ok(()), |x| self.value(x))
            }
            Expr::Function(f) => self.call(f),
            Expr::Tuple(_) => Err(unsupported("a row of several values")),
            Expr::ILike { .. } => Err(unsupported("ILIKE, which SQLite does not have")),
            other => Err(unsupported(format!("the expression {other}: not a form the SQLite dialect reads"))),
        }
    }

    /// `AVG(x)` as SQLite computes it of integers: the float of their sum over the float of
    /// their count, `CAST(SUM(x) AS REAL) / COUNT(x)`, which is NULL where no row has a value.
    /// SQLite adds the integers exactly while their sum is one of 64 bits, and past that keeps
    /// the sum to more digits than a float holds, so the average is the same float in whatever
    /// order the rows come (`tests/fuzz/sqlite_engine.rs` asks it). Of floats it adds in the
    /// order of the rows, and the audit of the plan refuses the `SUM` this writes.
    fn average(&self, f: &mut Function) -> Result<Expr> {
        let (_, duplicate_treatment, args) = plain_call(f)?;
        let distinct = matches!(duplicate_treatment, Some(DuplicateTreatment::Distinct));
        let count = args.len();
        let [FunctionArg::Unnamed(FunctionArgExpr::Expr(x))] = args.as_mut_slice() else {
            return Err(unsupported(format!("AVG over {count} argument(s), `*` or a named argument")));
        };
        if duplicate_treatment.is_some() && !distinct {
            return Err(unsupported("AVG with ALL"));
        }
        self.value(x)?;
        let of = |word: &str| {
            let mut call = f.clone();
            call.name = ObjectName(vec![ObjectNamePart::Identifier(Ident::new(word))]);
            Expr::Function(call)
        };
        Ok(Expr::Nested(Box::new(Expr::BinaryOp {
            left: Box::new(marked(REAL_OF, vec![of("SUM")])),
            op: BinaryOperator::Divide,
            right: Box::new(of("COUNT")),
        })))
    }

    /// A call: one of the four aggregates over one argument, `COUNT(*)`, `COALESCE` of two
    /// values or more, `IFNULL`, which is `COALESCE` of two, `NULLIF`, `ABS`, `ROUND` to a
    /// number of digits written out, a function of strings (`LOWER`, `UPPER`, `LENGTH`, `INSTR`,
    /// `REPLACE`, `LTRIM` and `RTRIM`), or a date function (`STRFTIME`, `DATE`, `TIME`,
    /// `DATETIME`, `JULIANDAY`) that does not read the clock. SQLite has a function of its own
    /// under most other names, `MIN` and `MAX` of several arguments among them, and none of them
    /// is read yet.
    fn call(&self, f: &mut Function) -> Result<()> {
        let (function, duplicate_treatment, args) = plain_call(f)?;
        let distinct = matches!(duplicate_treatment, Some(DuplicateTreatment::Distinct));
        let star = matches!(args.as_slice(), [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)]);
        let plain = !star && duplicate_treatment.is_none();
        let admitted = match function.as_str() {
            "COUNT" => (star && duplicate_treatment.is_none()) || (!star && args.len() == 1 && (plain || distinct)),
            "SUM" => !star && args.len() == 1 && (plain || distinct),
            "MIN" | "MAX" => plain && args.len() == 1,
            "COALESCE" => plain && args.len() >= 2,
            "IFNULL" | "NULLIF" => plain && args.len() == 2,
            "ABS" => plain && args.len() == 1,
            // To so many digits after the point, written out: SQLite takes a negative count
            // for none and reads any other value as a number.
            "ROUND" => {
                let digits = |arg: &FunctionArg| match arg {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => number(x).is_some_and(|text| {
                        text.len() <= 2 && text.bytes().all(|b| b.is_ascii_digit())
                    }),
                    _ => false,
                };
                plain && (args.len() == 1 || (args.len() == 2 && digits(&args[1])))
            }
            "LOWER" | "UPPER" | "LENGTH" => plain && args.len() == 1,
            "INSTR" => plain && args.len() == 2,
            "REPLACE" => plain && args.len() == 3,
            // With a second argument, of the characters to take off.
            "LTRIM" | "RTRIM" => plain && (args.len() == 1 || args.len() == 2),
            // Of a time value and what modifies it. Given none, each reads the clock.
            "STRFTIME" | "DATE" | "TIME" | "DATETIME" | "JULIANDAY" => {
                let least = if function == "STRFTIME" { 2 } else { 1 };
                if plain && args.len() < least {
                    return Err(unsupported(format!(
                        "{function} with no time value: SQLite reads the clock there, which no pair is compared under"
                    )));
                }
                plain
            }
            _ => {
                return Err(unsupported(format!(
                    "the function {function}: the SQLite dialect reads COUNT, SUM, AVG, MIN and MAX of one argument, \
                     COALESCE, IFNULL, NULLIF, IIF, ABS, ROUND, LOWER, UPPER, LENGTH, INSTR, REPLACE, SUBSTR, TRIM, \
                     LTRIM, RTRIM, STRFTIME, DATE, TIME, DATETIME and JULIANDAY"
                )))
            }
        };
        if !admitted {
            return Err(unsupported(format!(
                "{function} over {} argument(s){}",
                args.len(),
                if duplicate_treatment.is_some() { " with DISTINCT or ALL" } else { "" }
            )));
        }
        for arg in args.iter_mut() {
            match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => self.value(x)?,
                FunctionArg::Unnamed(FunctionArgExpr::Wildcard) => {}
                _ => return Err(unsupported(format!("{function} with a named argument or `t.*`"))),
            }
        }
        let respelled = match function.as_str() {
            "IFNULL" => Some("COALESCE"),
            "STRFTIME" => Some(STRFTIME_OF),
            "DATE" => Some(DATE_OF),
            "TIME" => Some(TIME_OF),
            "DATETIME" => Some(DATETIME_OF),
            "JULIANDAY" => Some(JULIANDAY_OF),
            "LOWER" => Some(LOWER_OF),
            "UPPER" => Some(UPPER_OF),
            "LENGTH" => Some(LENGTH_OF),
            "INSTR" => Some(INSTR_OF),
            "REPLACE" => Some(REPLACE_OF),
            "LTRIM" => Some(LTRIM_OF),
            "RTRIM" => Some(RTRIM_OF),
            _ => None,
        };
        if let Some(word) = respelled {
            f.name = ObjectName(vec![ObjectNamePart::Identifier(Ident::new(word))]);
        }
        Ok(())
    }
}

/// The name of the call `f`, in upper case, with what stands before its arguments (`DISTINCT`,
/// `ALL`) and the arguments, where it is a call of a function named by one word, over a list of
/// arguments and with nothing after it.
fn plain_call(f: &mut Function) -> Result<(String, &Option<DuplicateTreatment>, &mut Vec<FunctionArg>)> {
    let Function { name, uses_odbc_syntax, parameters, args, within_group, filter, null_treatment, over } = f;
    let function = match name.0.as_slice() {
        [ObjectNamePart::Identifier(id)] if id.quote_style.is_none() => id.value.to_ascii_uppercase(),
        _ => return Err(unsupported(format!("the function {name}"))),
    };
    if over.is_some() {
        return Err(unsupported(format!("the window function {function} ... OVER")));
    }
    if matches!(function.as_str(), "CURRENT_DATE" | "CURRENT_TIME" | "CURRENT_TIMESTAMP") {
        return Err(unsupported(format!("{function}: SQLite reads the clock there, which no pair is compared under")));
    }
    if *uses_odbc_syntax
        || !matches!(parameters, FunctionArguments::None)
        || !within_group.is_empty()
        || filter.is_some()
        || null_treatment.is_some()
    {
        return Err(unsupported(format!("{function} with FILTER, WITHIN GROUP or a clause of another dialect")));
    }
    let FunctionArguments::List(FunctionArgumentList { duplicate_treatment, args, clauses }) = args else {
        return Err(unsupported(format!("{function} without a list of arguments")));
    };
    if !clauses.is_empty() {
        return Err(unsupported(format!("{function} with a clause after its arguments")));
    }
    Ok((function, duplicate_treatment, args))
}

/// `IIF` as the `CASE` it is to SQLite: `IIF(c, a, b)` is `CASE WHEN c THEN a ELSE b END`, with a
/// `WHEN` for each further pair of a condition and a value, and with no `ELSE` where no value is
/// left over.
fn iif(f: &mut Function) -> Result<Expr> {
    let (_, duplicate_treatment, args) = plain_call(f)?;
    let mut values: Vec<Expr> = Vec::with_capacity(args.len());
    for arg in std::mem::take(args) {
        match arg {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => values.push(x),
            _ => return Err(unsupported("IIF with `*`, `t.*` or a named argument")),
        }
    }
    if values.len() < 2 || duplicate_treatment.is_some() {
        return Err(unsupported(format!(
            "IIF over {} argument(s){}",
            values.len(),
            if duplicate_treatment.is_some() { " with DISTINCT or ALL" } else { "" }
        )));
    }
    let else_result = if values.len() % 2 == 1 { values.pop().map(Box::new) } else { None };
    let mut conditions = Vec::with_capacity(values.len() / 2);
    let mut values = values.into_iter();
    while let (Some(condition), Some(result)) = (values.next(), values.next()) {
        conditions.push(CaseWhen { condition, result });
    }
    let (case_token, end_token) = (AttachedToken::empty(), AttachedToken::empty());
    Ok(Expr::Case { case_token, end_token, operand: None, conditions, else_result })
}

/// The names of the calls the reader writes for a `CAST`, which the lowering reads back
/// ([`call`]): a function of one of these names in the text of a pair is no function of
/// SQLite's, and is refused like any other the dialect does not read.
const REAL_OF: &str = "lite_real";
const INTEGER_OF: &str = "lite_integer";
/// And for SQLite's functions of strings, each under a name PostgreSQL has no function of, so
/// that the lowering reads none of them as PostgreSQL's: `LOWER` and `UPPER`, which map ASCII
/// letters alone; `LENGTH`; `INSTR`; `REPLACE`; `SUBSTR`; and `TRIM`, `LTRIM` and `RTRIM`.
const LOWER_OF: &str = "lite_lower";
const UPPER_OF: &str = "lite_upper";
const LENGTH_OF: &str = "lite_length";
const INSTR_OF: &str = "lite_instr";
const REPLACE_OF: &str = "lite_replace";
const SUBSTR_OF: &str = "lite_substr";
const TRIM_OF: &str = "lite_trim";
const LTRIM_OF: &str = "lite_ltrim";
const RTRIM_OF: &str = "lite_rtrim";

/// And for SQLite's date and time functions.
const STRFTIME_OF: &str = "lite_strftime";
const DATE_OF: &str = "lite_date";
const TIME_OF: &str = "lite_time";
const DATETIME_OF: &str = "lite_datetime";
const JULIANDAY_OF: &str = "lite_julianday";

/// SQLite's date and time functions that the dialect reads.
const DATE_FUNCTIONS: [&str; 5] = ["STRFTIME", "DATE", "TIME", "DATETIME", "JULIANDAY"];

/// What a date or time function is given to read the clock or the machine's time zone: `now` is
/// the moment the statement runs at, `subsec` and `subsecond` are that moment where they stand for
/// a time value, and `localtime` and `utc` convert by the time zone of the machine.
const CLOCK_WORDS: [&str; 5] = ["now", "localtime", "utc", "subsec", "subsecond"];

/// Refuse the query `q` where it calls one of [`DATE_FUNCTIONS`] and writes one of
/// [`CLOCK_WORDS`] out as a string, without the case of its letters and the blanks around it,
/// anywhere in it: among the function's arguments, or where a `CASE`, a derived table or a `WITH`
/// may hand it on. That refuses more than SQLite reads as the clock (the word may never reach the
/// function), and not all of it: a query may compute the word (`'no' || 'w'`) and a column may
/// hold it. A proof is of the two queries run at one moment on one machine
/// (`docs/SOUNDNESS.md`).
fn clock_word(q: &Query) -> Result<()> {
    let (mut function, mut word) = (None, None);
    let _ = visit_expressions(q, |e| {
        match e {
            Expr::Function(f) => {
                if let [ObjectNamePart::Identifier(id)] = f.name.0.as_slice() {
                    let name = id.value.to_ascii_uppercase();
                    if function.is_none() && id.quote_style.is_none() && DATE_FUNCTIONS.contains(&name.as_str()) {
                        function = Some(name);
                    }
                }
            }
            Expr::Value(v) => {
                if let SqlValue::SingleQuotedString(text) = &v.value {
                    let text = text.trim().to_ascii_lowercase();
                    if word.is_none() && CLOCK_WORDS.contains(&text.as_str()) {
                        word = Some(text);
                    }
                }
            }
            _ => {}
        }
        ControlFlow::<()>::Continue(())
    });
    match (function, word) {
        (Some(function), Some(word)) => Err(unsupported(format!(
            "'{word}' in a query that calls {function}: SQLite reads the clock or the time zone of the machine \
             where a date function is given that word, which no pair is compared under"
        ))),
        _ => Ok(()),
    }
}

/// The call that stands for a `CAST` to the type `ty`: [`REAL_OF`] or [`INTEGER_OF`]. SQLite
/// converts by the affinity of the type's name, as it gives a column one ([`kind_of`]), and the
/// dialect reads the names of [`COLUMN_TYPES`] that make a float or an integer. A cast to `TEXT`
/// writes a number out, and one to `NUMERIC` keeps an integer and makes one of a whole float.
fn cast_marker(ty: &DataType) -> Result<&'static str> {
    let text = ty.to_string().to_ascii_uppercase();
    let listed = COLUMN_TYPES.iter().any(|(t, _)| *t == text);
    match kind_of(&text).filter(|_| listed) {
        Some(Kind::Real) => Ok(REAL_OF),
        Some(Kind::Integer) => Ok(INTEGER_OF),
        _ => Err(unsupported(format!(
            "CAST to {ty}: the SQLite dialect reads a cast to REAL, FLOAT or DOUBLE and to INTEGER, INT or BIGINT; \
             to a string SQLite writes the number out, which is not read yet"
        ))),
    }
}

/// The call of `function` over `values`.
fn marked(function: &str, values: Vec<Expr>) -> Expr {
    Expr::Function(Function {
        name: ObjectName(vec![ObjectNamePart::Identifier(Ident::new(function))]),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        args: FunctionArguments::List(FunctionArgumentList {
            duplicate_treatment: None,
            args: values.into_iter().map(|value| FunctionArg::Unnamed(FunctionArgExpr::Expr(value))).collect(),
            clauses: Vec::new(),
        }),
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    })
}

/// What the rest of a query can call a select item.
enum Named {
    /// A column, which both readings name after itself.
    Column(String),
    /// An alias, as written.
    Alias(String),
    /// The columns of `*`, whose names are the tables' to say.
    Columns,
    /// A value with no alias, which SQLite names after its text.
    ByItsText,
}

/// The aggregates the dialect reads.
const AGGREGATES: [&str; 4] = ["COUNT", "SUM", "MIN", "MAX"];

/// Whether `e` holds a call of an aggregate that is this query's own: one of [`AGGREGATES`], and
/// not inside a subquery.
fn aggregates(e: &Expr) -> bool {
    let call = |f: &Function| match f.name.0.as_slice() {
        [ObjectNamePart::Identifier(id)] => AGGREGATES.iter().any(|a| id.value.eq_ignore_ascii_case(a)),
        _ => false,
    };
    let args = |f: &Function| match &f.args {
        FunctionArguments::List(FunctionArgumentList { args, .. }) => args
            .iter()
            .any(|arg| matches!(arg, FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) if aggregates(x))),
        _ => false,
    };
    match e {
        Expr::Function(f) => call(f) || args(f),
        Expr::Nested(x) | Expr::UnaryOp { expr: x, .. } | Expr::IsNull(x) | Expr::IsNotNull(x) => aggregates(x),
        Expr::BinaryOp { left, right, .. } => aggregates(left) || aggregates(right),
        Expr::Between { expr, low, high, .. } => aggregates(expr) || aggregates(low) || aggregates(high),
        Expr::Like { expr, pattern, .. } => aggregates(expr) || aggregates(pattern),
        Expr::In { expr, target, .. } => {
            aggregates(expr) || matches!(target, InTarget::List(list) if list.iter().any(aggregates))
        }
        Expr::Case { operand, conditions, else_result, .. } => {
            operand.as_deref().is_some_and(aggregates)
                || conditions.iter().any(|CaseWhen { condition, result }| aggregates(condition) || aggregates(result))
                || else_result.as_deref().is_some_and(aggregates)
        }
        _ => false,
    }
}

/// The plan's names for SQLite's arithmetic. Each is a function of its own name, which every
/// prover reads as a function and nothing more: it may be NULL where its operands are not, as
/// SQLite's `/` and `%` are of a zero divisor and its `-` of two infinite floats.
///
/// Over two integers ([`ADD`], [`SUB`], [`MUL`], [`DIV`], [`MOD`], [`NEG`]): the result is the
/// integer where 64 bits hold it, and past them the float of the same operation over the floats of
/// the operands. `/` cuts the quotient towards zero and `%` takes the sign of the dividend. Where
/// one operand is a float ([`FLOAT_ADD`] and its kin), the other is made one first ([`REAL`]),
/// and `%` takes the integer of each ([`INT`]).
const ADD: &str = "q_lite_add_int";
const SUB: &str = "q_lite_sub_int";
const MUL: &str = "q_lite_mul_int";
const DIV: &str = "q_lite_div_int";
const MOD: &str = "q_lite_mod_int";
const NEG: &str = "q_lite_neg_int";
const FLOAT_ADD: &str = "q_lite_add_float";
const FLOAT_SUB: &str = "q_lite_sub_float";
const FLOAT_MUL: &str = "q_lite_mul_float";
const FLOAT_DIV: &str = "q_lite_div_float";
const FLOAT_NEG: &str = "q_lite_neg_float";
/// The float of a whole number: `CAST(n AS REAL)`, and what SQLite makes of an integer beside a
/// float in arithmetic. The nearest float, as PostgreSQL's conversion is.
const REAL: &str = "q_lite_real";
/// The integer of a number: `CAST(x AS INTEGER)`, which cuts a float towards zero and stops at
/// the ends of 64 bits.
const INT: &str = "q_lite_int";
/// `ROUND` of a float, with the number of digits after the point in the name.
const ROUND: &str = "q_lite_round_";
/// A whole number as SQLite holds it, an integer or a float, read off the arithmetic that
/// computes it: see [`member`].
const EXACT: &str = "q_lite_exact";
/// The number SQLite reads a string as where it does arithmetic on one: not read, and refused by
/// the audit of the plan.
const NUMBER: &str = "q_lite_number";

/// The most digits SQLite's `ROUND` rounds to.
const MOST_ROUNDED: i128 = 30;

/// SQLite's functions of strings, in the plan's terms: each a function to every prover. `LOWER`
/// and `UPPER` map the ASCII letters and leave every other character, where PostgreSQL's map by
/// a locale; `LENGTH` counts characters, and `INSTR` gives the place of the first occurrence of a
/// string in another, counted from 1, or 0; `TRIM`, `LTRIM` and `RTRIM` take off blanks, or the
/// characters of their second argument, at both ends, the left or the right. Each of these is
/// NULL where an argument is and nowhere else, which the provers are told
/// (`is_sqlite_string_function` in each).
///
/// `REPLACE` puts a string for each occurrence of another. It is not told of: where that other
/// is the empty string it returns the value, be the replacement NULL, so it is a function that
/// may be NULL or not of any arguments, like the arithmetic above.
const LOWER: &str = "q_lite_lower";
const UPPER: &str = "q_lite_upper";
const LENGTH: &str = "q_lite_length";
const INSTR: &str = "q_lite_instr";
const REPLACE: &str = "q_lite_replace";
const TRIM: &str = "q_lite_trim";
const LTRIM: &str = "q_lite_ltrim";
const RTRIM: &str = "q_lite_rtrim";
/// `CAST(s AS INTEGER)` and `CAST(s AS REAL)` of a string: the number the string begins with,
/// past its blanks, an integer held to 64 bits or a float, and 0 where it begins with none. Each
/// is a function of the string and NULL of a NULL alone. Arithmetic over a string reads the same
/// number as an integer or as a float, by what the string spells, and stays refused
/// ([`NUMBER`]).
const TEXT_INT: &str = "q_lite_text_int";
const TEXT_REAL: &str = "q_lite_text_real";
/// `SUBSTR(x, start)` and `SUBSTR(x, start, length)` where a position is not written out, or is
/// negative: SQLite counts a negative start from the end and takes a negative length to the
/// left. Over positions written out that are not negative it is PostgreSQL's `SUBSTRING`, the
/// provers' own.
const SUBSTR: &str = "q_lite_substr";
/// SQLite's date and time functions, each a function of its arguments, which are strings: a time
/// value and the modifiers after it, and before them the format of `STRFTIME`. `DATE` of a time
/// value alone is `STRFTIME` of it under [`DATE_FORMAT`]. Each is NULL of a NULL, and of a string
/// that is no time value, format or modifier as well, so the provers are told nothing of where
/// it is NULL. `JULIANDAY` is a float, and the others strings.
///
/// A function of its arguments is what each is at one moment on one machine: SQLite reads the
/// clock for a time value `now`, `subsec` or `subsecond`, and the machine's time zone for
/// `localtime` and `utc`. The reader refuses a query that writes one of those out
/// ([`clock_word`]).
const STRFTIME: &str = "q_lite_strftime";
const DATE: &str = "q_lite_date";
const TIME: &str = "q_lite_time";
const DATETIME: &str = "q_lite_datetime";
const JULIANDAY: &str = "q_lite_julianday";
/// The format under which `STRFTIME` writes what `DATE` writes of a time value alone, whatever
/// string that is. `TIME` and `DATETIME` have no such format: of the time value `subsec`, which
/// is the present moment with its fraction, they write the fraction of the second
/// (`'10:11:12.345'`), and `STRFTIME` under `%H:%M:%S` does not. A column may hold that word.
const DATE_FORMAT: &str = "%Y-%m-%d";
/// The formats under which `STRFTIME` writes digits alone, with a sign before them at most,
/// whatever its other arguments: a year, a month, a day of the month, an hour, a minute, a
/// second, a day of the year, a week of the year and a day of the week. Arithmetic reads such a
/// string as the integer it spells, which is what `CAST(… AS INTEGER)` reads of it
/// ([`TEXT_INT`]). Two formats that look alike are not among them: `%J`, the day of the Julian
/// calendar, writes `2456722` at noon and `2456721.5` at midnight, an integer and a float to
/// arithmetic; and `%s`, the seconds since 1970, writes them with their fraction
/// (`'1394014272.345'`) under `subsec`, which a time value or a modifier that is a column may
/// hold.
const WHOLE_FORMATS: [&str; 9] = ["%Y", "%m", "%d", "%H", "%M", "%S", "%j", "%W", "%w"];

fn in_dialect() -> bool {
    matches!(crate::dialect::current(), crate::Dialect::Sqlite)
}

fn node(operator: &str, operand: Vec<Value>, ty: &str) -> Value {
    json!({ "operator": operator, "operand": operand, "type": ty })
}

/// The type of a float in a plan under construction: PostgreSQL's `float8`, opaque to the
/// provers, whose `=` calls `-0.0` and `0.0` equal ([`crate::equality`]).
fn float_type() -> String {
    crate::types::opaque_of_class("float")
}

/// A lowered operand of arithmetic, by the type the plan gives it.
enum Number {
    /// An integer, or the result of arithmetic over integers.
    Whole(Value),
    Float(Value),
}

fn operand_of(v: &Value) -> Number {
    let ty = crate::types::ty_of(v);
    match ty.as_str() {
        "INTEGER" => Number::Whole(v.clone()),
        // The sum of integers, which the lowering types as PostgreSQL's `numeric`.
        "REAL" => Number::Whole(crate::types::cast_to(v.clone(), "INTEGER")),
        _ if crate::types::coarse_class(&ty) == Some("float") => Number::Float(v.clone()),
        // A string, which SQLite reads as the number it begins with.
        _ => Number::Whole(node(NUMBER, vec![v.clone()], "INTEGER")),
    }
}

/// `v`, an operand of `+`, `-`, `*`, `/`, `%` or of the negative, as SQLite's arithmetic reads
/// it. A string is the number it begins with, and where the string is `STRFTIME` under a format
/// written out that writes digits alone ([`WHOLE_FORMATS`]) that number is the integer the string
/// spells: so `STRFTIME('%Y', a) - STRFTIME('%Y', b)` is the plan of `CAST(STRFTIME('%Y', a) AS
/// INTEGER) - CAST(STRFTIME('%Y', b) AS INTEGER)`. Of any other string the number is an integer
/// or a float by what the string holds, and arithmetic over it stays refused ([`NUMBER`]).
///
/// Arithmetic alone reads so: `ABS` of a string is a float whatever the string spells.
fn arithmetic_operand(v: &Value) -> Number {
    let format = || {
        let operand = v.get("operand").and_then(Value::as_array)?;
        (v.get("operator").and_then(Value::as_str) == Some(STRFTIME)).then(|| written_string(operand.first()?)).flatten()
    };
    match format() {
        Some(format) if WHOLE_FORMATS.contains(&format.as_str()) => {
            Number::Whole(node(TEXT_INT, vec![v.clone()], "INTEGER"))
        }
        _ => operand_of(v),
    }
}

/// The whole number `v` writes out, with its sign, where `v` is a number as the lowering writes
/// one written out in the text.
fn written(v: &Value) -> Option<i128> {
    let digits = |v: &Value| -> Option<i128> {
        let nullary = v.get("operand").and_then(Value::as_array).is_some_and(Vec::is_empty);
        let text = v.get("operator").and_then(Value::as_str)?;
        (nullary && crate::types::ty_of(v) == "INTEGER").then(|| whole(text)).flatten().map(i128::from)
    };
    match (v.get("operator").and_then(Value::as_str), v.get("operand").and_then(Value::as_array).map(Vec::as_slice)) {
        (Some("-"), Some([x])) => digits(x).map(|n| -n),
        _ => digits(v),
    }
}

/// The float `value` written out, as the lowering writes the float literal [`float_literal`]
/// makes of the same number.
fn float_constant(value: f64) -> Value {
    let value = if value == 0.0 { 0.0 } else { value };
    node("q_cast_float8", vec![node(&format!("{value:?}"), Vec::new(), "VARCHAR")], &float_type())
}

/// The float of `n`: itself where it is one, the float written out where `n` is a whole number
/// written out that a float holds exactly (so that `x * 100` and `x * 100.0` are one plan over a
/// float `x`), and [`REAL`] of any other whole number.
fn real(n: Number) -> Value {
    match n {
        Number::Float(v) => v,
        Number::Whole(v) => match written(&v) {
            Some(n) if n.unsigned_abs() <= u128::from(EXACT_IN_A_FLOAT) => float_constant(n as f64),
            _ => node(REAL, vec![v], &float_type()),
        },
    }
}

/// Whether `v` is computed by integer arithmetic that SQLite may leave a float: `+`, `-`, `*`,
/// the negative, and `/` over operands that are none, by a divisor that may be -1 (the one
/// quotient of two integers that 64 bits do not hold is `-9223372036854775808 / -1`).
fn computed(v: &Value) -> bool {
    let operands = v.get("operand").and_then(Value::as_array);
    let exact = |x: &Value| x.get("operator").and_then(Value::as_str) == Some(EXACT);
    match v.get("operator").and_then(Value::as_str) {
        Some(ADD | SUB | MUL | NEG) => true,
        Some(DIV) => operands.is_some_and(|operands| {
            !operands.iter().any(exact) && operands.get(1).and_then(written).is_none_or(|divisor| divisor == -1)
        }),
        _ => false,
    }
}

/// `v`, an operand of integer arithmetic, as that arithmetic reads it.
///
/// The result of integer arithmetic is a whole number that SQLite holds as an integer or, past
/// 64 bits, as a float, and `=` calls the two equal where they are one number: `-9223372036854775807
/// - 2` is the float `-9223372036854775808.0`, equal to the integer. Arithmetic tells them apart
/// (the integer plus 1 is exact, and the float plus 1 is the float again), so the plan must not
/// read such a result by its value, where a prover may put another value `=` calls equal in its
/// place. It is read through [`EXACT`] instead: a function of the arithmetic's spelling and of
/// the values that go into it, which are integers and so one value each. A prover equates two
/// such terms only where the spellings are one and the inputs equal, and SQLite then computes one
/// thing. The audit of the plan holds each input to be an integer, and refuses arithmetic over
/// such a result read any other way, through a column or a `CASE`.
fn member(v: Value) -> Value {
    if !computed(&v) {
        return v;
    }
    let mut inputs = Vec::new();
    let spelling = spelled(&v, &mut inputs);
    let mut operand = vec![node(&spelling.to_string(), Vec::new(), "VARCHAR")];
    operand.extend(inputs);
    node(EXACT, operand, "INTEGER")
}

/// The spelling of the arithmetic `v`, with each value that goes into it replaced by
/// `{"input": k}` and pushed onto `inputs`.
fn spelled(v: &Value, inputs: &mut Vec<Value>) -> Value {
    let operator = v.get("operator").and_then(Value::as_str);
    let operands = v.get("operand").and_then(Value::as_array).map(Vec::as_slice);
    match (operator, operands) {
        (Some(operator), Some(operands)) if computed(v) => {
            let operand: Vec<Value> = operands.iter().map(|x| spelled(x, inputs)).collect();
            json!({ "operator": operator, "operand": operand })
        }
        (Some(EXACT), Some([text, rest @ ..])) => {
            let mut operand = vec![text.get("operator").cloned().unwrap_or(Value::Null)];
            operand.extend(rest.iter().map(|x| spelled(x, inputs)));
            json!({ "operator": EXACT, "operand": operand })
        }
        _ => {
            inputs.push(v.clone());
            json!({ "input": inputs.len() - 1 })
        }
    }
}

/// The two operands of `op` in one order where `op` gives one result in either: SQLite's `+` and
/// `*` do, of integers and of floats, past 64 bits as well.
fn in_order(op: &str, a: Value, b: Value) -> Vec<Value> {
    let (first, second) = (a.to_string(), b.to_string());
    if matches!(op, "+" | "*") && second < first {
        vec![b, a]
    } else {
        vec![a, b]
    }
}

/// SQLite's `+`, `-`, `*`, `/` and `%` of `l` and `r`, in the plan's terms ([`ADD`] and its
/// kin); `None` of any other operator, and in the other dialects. Whether SQLite computes each
/// as the plan says over the operands at hand is [`check_plan`]'s to decide.
pub(crate) fn arith(op: &str, l: &Value, r: &Value) -> Option<Value> {
    if !in_dialect() || !matches!(op, "+" | "-" | "*" | "/" | "%") {
        return None;
    }
    Some(match (arithmetic_operand(l), arithmetic_operand(r)) {
        (Number::Whole(a), Number::Whole(b)) => {
            let name = match op {
                "+" => ADD,
                "-" => SUB,
                "*" => MUL,
                "/" => DIV,
                _ => MOD,
            };
            node(name, in_order(op, member(a), member(b)), "INTEGER")
        }
        // The integer of each operand, and the float of the remainder.
        (a, b) if op == "%" => {
            let int = |n: Number| match n {
                Number::Whole(v) => v,
                Number::Float(v) => node(INT, vec![v], "INTEGER"),
            };
            node(REAL, vec![node(MOD, vec![int(a), int(b)], "INTEGER")], &float_type())
        }
        (a, b) => {
            let (a, b) = (real(a), real(b));
            // A float times or over 1.0 is the float, to the last bit and the sign of a zero.
            let one = float_constant(1.0);
            let kept = match op {
                "*" if b == one => Some(a.clone()),
                "*" if a == one => Some(b.clone()),
                "/" if b == one => Some(a.clone()),
                _ => None,
            };
            if let Some(kept) = kept {
                // The product has no affinity, and what is left may be a column, which has one.
                if kept.get("column").is_some() || kept.get("query").is_some() {
                    unsettle(OPERAND_ALONE);
                }
                return Some(kept);
            }
            let name = match op {
                "+" => FLOAT_ADD,
                "-" => FLOAT_SUB,
                "*" => FLOAT_MUL,
                _ => FLOAT_DIV,
            };
            node(name, in_order(op, a, b), &float_type())
        }
    })
}

/// The negative of `v` as SQLite computes it ([`NEG`], [`FLOAT_NEG`]); `None` in the other
/// dialects, and of a whole number written out, whose sign the lowering writes itself.
pub(crate) fn negation(v: &Value) -> Option<Value> {
    if !in_dialect() {
        return None;
    }
    // The negative of a negative number written out is the number.
    if let Some(n) = written(v) {
        let inner = v.get("operand").and_then(Value::as_array).and_then(|operand| operand.first());
        return inner.filter(|_| n < 0).cloned();
    }
    Some(match arithmetic_operand(v) {
        Number::Whole(v) => node(NEG, vec![member(v)], "INTEGER"),
        Number::Float(v) => node(FLOAT_NEG, vec![v], &float_type()),
    })
}

/// A call the reader admitted that SQLite computes by rules of its own, in the plan's terms;
/// `None` of any other call, and in the other dialects. `operand` is the call's arguments,
/// lowered.
///
/// * `CAST(x AS REAL)`, as the reader wrote it ([`REAL_OF`]): a float is itself, and a whole
///   number its float ([`real`]).
/// * `CAST(x AS INTEGER)` ([`INTEGER_OF`]): [`INT`] of the number, and a whole number written
///   out is itself.
/// * Either cast of a string: the number the string begins with ([`TEXT_REAL`], [`TEXT_INT`]).
/// * `ABS(x)`: the provers' own of a whole number, where SQLite fails on the one integer whose
///   negative 64 bits do not hold, and a function of a float.
/// * `ROUND(x)` and `ROUND(x, n)`: always a float. Of a whole number it is the float of it, and
///   of a float [`ROUND`], with the digits in its name.
pub(crate) fn call(name: &str, operand: &[Value]) -> Option<Value> {
    if !in_dialect() {
        return None;
    }
    let (real_of, integer_of) = (REAL_OF.to_ascii_uppercase(), INTEGER_OF.to_ascii_uppercase());
    if let Some(v) = string_call(name, operand).or_else(|| date_call(name, operand)) {
        return Some(v);
    }
    let string = |x: &Value| crate::types::ty_of(x) == "VARCHAR";
    Some(match (name, operand) {
        // The number a string begins with, as a float or as an integer.
        (name, [x]) if name == real_of && string(x) => node(TEXT_REAL, vec![x.clone()], &float_type()),
        (name, [x]) if name == integer_of && string(x) => node(TEXT_INT, vec![x.clone()], "INTEGER"),
        // The cast has the affinity of a float, and of a float the plan holds the float in its
        // place. A column there may have no affinity: one of a derived table that computes it.
        (name, [x]) if name == real_of => {
            let cast = real(operand_of(x));
            if cast.get("operator").and_then(Value::as_str) != Some(REAL) {
                unsettle(OPERAND_ALONE);
            }
            cast
        }
        (name, [x]) if name == integer_of => match operand_of(x) {
            Number::Whole(v) if written(&v).is_some() => {
                unsettle(OPERAND_ALONE);
                v
            }
            Number::Whole(v) | Number::Float(v) => node(INT, vec![v], "INTEGER"),
        },
        ("ABS", [x]) => match operand_of(x) {
            Number::Whole(v) => node("ABS", vec![v], "INTEGER"),
            Number::Float(v) => node("ABS", vec![v], &float_type()),
        },
        ("ROUND", [x]) | ("ROUND", [x, _]) => {
            let digits = operand.get(1).and_then(written).map_or(0, |n| n.clamp(0, MOST_ROUNDED));
            match operand_of(x) {
                whole @ Number::Whole(_) => real(whole),
                Number::Float(v) => node(&format!("{ROUND}{digits}"), vec![v], &float_type()),
            }
        }
        _ => return None,
    })
}

/// The string `v` writes out, where `v` is a string as the lowering writes one written out in the
/// text ([`crate::types::string_literal`], which writes the string `null` in two halves).
fn written_string(v: &Value) -> Option<String> {
    let constant = |v: &Value| -> Option<String> {
        let nullary = v.get("operand").and_then(Value::as_array).is_some_and(Vec::is_empty);
        let text = v.get("operator").and_then(Value::as_str)?;
        (nullary && crate::types::ty_of(v) == "VARCHAR" && !text.eq_ignore_ascii_case("null")).then(|| text.to_string())
    };
    match (v.get("operator").and_then(Value::as_str), v.get("operand").and_then(Value::as_array).map(Vec::as_slice)) {
        (Some("||"), Some([head, tail])) => {
            let text = format!("{}{}", constant(head)?, constant(tail)?);
            text.eq_ignore_ascii_case("null").then_some(text)
        }
        _ => constant(v),
    }
}

/// SQLite's `LOWER` or `UPPER` of `x`, under `name`. Of a string written out it is the string
/// that writes out, and over a `LOWER` or an `UPPER` it is of what that one is of: each maps the
/// ASCII letters alone, so the last one applied decides.
fn cased(name: &str, x: &Value) -> Value {
    if let Some(text) = written_string(x) {
        let text = if name == LOWER { text.to_ascii_lowercase() } else { text.to_ascii_uppercase() };
        return crate::types::string_literal(&text);
    }
    let inner = match (x.get("operator").and_then(Value::as_str), x.get("operand").and_then(Value::as_array)) {
        (Some(LOWER | UPPER), Some(operand)) if operand.len() == 1 => &operand[0],
        _ => x,
    };
    node(name, vec![inner.clone()], "VARCHAR")
}

/// A position or a length of `SUBSTR` as the plan types a whole number: the sum of integers,
/// which the lowering types as PostgreSQL's `numeric`, is the integer.
fn position(v: &Value) -> Value {
    match crate::types::ty_of(v).as_str() {
        "REAL" => crate::types::cast_to(v.clone(), "INTEGER"),
        _ => v.clone(),
    }
}

/// A call of one of SQLite's functions of strings, as the reader named it, in the plan's terms;
/// `None` of any other call. Whether the arguments are strings is [`check_plan`]'s to decide.
fn string_call(name: &str, operand: &[Value]) -> Option<Value> {
    let named = |marker: &str| name.eq_ignore_ascii_case(marker);
    let node = |operator: &str, ty: &str| node(operator, operand.to_vec(), ty);
    Some(match operand {
        [x] if named(LOWER_OF) => cased(LOWER, x),
        [x] if named(UPPER_OF) => cased(UPPER, x),
        [_] if named(LENGTH_OF) => node(LENGTH, "INTEGER"),
        [_, _] if named(INSTR_OF) => node(INSTR, "INTEGER"),
        [_, _, _] if named(REPLACE_OF) => node(REPLACE, "VARCHAR"),
        [_] | [_, _] if named(TRIM_OF) => node(TRIM, "VARCHAR"),
        [_] | [_, _] if named(LTRIM_OF) => node(LTRIM, "VARCHAR"),
        [_] | [_, _] if named(RTRIM_OF) => node(RTRIM, "VARCHAR"),
        [x, places @ ..] if named(SUBSTR_OF) && matches!(places.len(), 1 | 2) => {
            let mut operand = vec![x.clone()];
            operand.extend(places.iter().map(position));
            // From a start written out and for a length written out, neither negative, SQLite
            // takes the characters PostgreSQL's `SUBSTRING` does. `-0` is written with a sign, and
            // is left to SQLite's own.
            let signed = |place: &Value| place.get("operator").and_then(Value::as_str) == Some("-");
            let as_postgres = places.iter().all(|place| !signed(place) && written(place).is_some_and(|n| n >= 0));
            self::node(if as_postgres { "SUBSTRING" } else { SUBSTR }, operand, "VARCHAR")
        }
        _ => return None,
    })
}

/// A call of one of SQLite's date and time functions, as the reader named it, in the plan's
/// terms; `None` of any other call. `DATE(x)` is `STRFTIME` of `x` under [`DATE_FORMAT`]; with a
/// modifier it keeps its name, and `TIME` and `DATETIME` keep theirs always.
fn date_call(name: &str, operand: &[Value]) -> Option<Value> {
    let named = |marker: &str| name.eq_ignore_ascii_case(marker);
    let node = |operator: &str, ty: &str| node(operator, operand.to_vec(), ty);
    Some(match operand {
        [x] if named(DATE_OF) => self::node(STRFTIME, vec![crate::types::string_literal(DATE_FORMAT), x.clone()], "VARCHAR"),
        [_, _, ..] if named(STRFTIME_OF) => node(STRFTIME, "VARCHAR"),
        [_, ..] if named(DATE_OF) => node(DATE, "VARCHAR"),
        [_, ..] if named(TIME_OF) => node(TIME, "VARCHAR"),
        [_, ..] if named(DATETIME_OF) => node(DATETIME, "VARCHAR"),
        [_, ..] if named(JULIANDAY_OF) => node(JULIANDAY, &float_type()),
        _ => return None,
    })
}

/// The kind of the values an expression of a plan returns, where it is of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Int,
    /// A whole number computed by arithmetic over integers: an integer, or, where the integers
    /// left 64 bits, a float. An integer to the plan.
    Whole,
    Float,
    /// A number the plan types a float and SQLite may hold as an integer: a `CASE` or a
    /// `COALESCE` over floats and an integer written out returns the integer as it is.
    Mixed,
    Text,
    /// A string of a column declared a date, or of a value computed from such columns alone: it
    /// does not read as a number, and SQLite holds a string that does against it as the number.
    Date,
    /// NULL written out, which is of every kind.
    Null,
}

impl Of {
    /// The kind the audit gives a column declared `kind`.
    fn declared(kind: Kind) -> Of {
        match kind {
            Kind::Integer => Of::Int,
            Kind::Real => Of::Float,
            Kind::Text => Of::Text,
            Kind::Date | Kind::DateTime => Of::Date,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Of::Int => "an integer",
            Of::Whole => "a whole number that may be a float past 64 bits",
            Of::Float => "a float",
            Of::Mixed => "a number that may be an integer or a float",
            Of::Text => "a string",
            Of::Date => "a string of a column declared a date",
            Of::Null => "NULL",
        }
    }

    /// The one kind `self` and `other` are of, if they are of one: a NULL is of any, an integer
    /// beside the result of integer arithmetic is a whole number, which SQLite compares with it
    /// as the two numbers, and a float beside a number that may be one is such a number.
    fn with(self, other: Of) -> Option<Of> {
        match (self, other) {
            (Of::Null, kind) | (kind, Of::Null) => Some(kind),
            (a, b) if a == b => Some(a),
            (Of::Int, Of::Whole) | (Of::Whole, Of::Int) => Some(Of::Whole),
            (Of::Float, Of::Mixed) | (Of::Mixed, Of::Float) => Some(Of::Mixed),
            _ => None,
        }
    }

    /// Whether a value of this kind is of the type `ty` in a plan. The sum of integers is one of
    /// PostgreSQL's `numeric` there.
    fn fits(self, ty: Type) -> bool {
        match self {
            Of::Int => matches!(ty, Type::Integer | Type::Real),
            Of::Whole => ty == Type::Integer,
            Of::Float | Of::Mixed => ty == Type::Varbinary,
            Of::Text | Of::Date => ty == Type::Varchar,
            Of::Null => true,
        }
    }
}

/// Whether SQLite converts a value before it compares it. It gives the affinity of one operand to
/// the other, and a column has one where a computed value has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Affinity {
    /// A column of a table, or a column a query returns as it read it: the affinity of the type
    /// the column is declared with.
    Column,
    /// A value that is computed or written out: none.
    None,
    /// Not followed: a `CAST`, which has the affinity of the type it names, and a column of a set
    /// operation, which has that of either side.
    Unknown,
}

/// What an expression of a plan holds, and how SQLite treats it in a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    kind: Of,
    affinity: Affinity,
}

impl Held {
    /// A value of `kind` that is computed.
    fn computed(kind: Of) -> Held {
        Held { kind, affinity: Affinity::None }
    }
}

/// One of the six comparisons, of a left operand with a right one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rel {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Rel {
    /// The comparison the operation `operator` of a plan makes of its two operands, in their
    /// order.
    fn of(operator: &str) -> Option<Rel> {
        Some(match operator {
            "=" => Rel::Eq,
            "<>" => Rel::Ne,
            "<" | "q_str_lt" => Rel::Lt,
            "<=" | "q_str_le" => Rel::Le,
            ">" => Rel::Gt,
            ">=" => Rel::Ge,
            _ => return None,
        })
    }

    /// The same comparison with the operands in the other order.
    fn turned(self) -> Rel {
        match self {
            Rel::Eq | Rel::Ne => self,
            Rel::Lt => Rel::Gt,
            Rel::Le => Rel::Ge,
            Rel::Gt => Rel::Lt,
            Rel::Ge => Rel::Le,
        }
    }

    /// What `number rel string` is to SQLite, which sorts every number below every string.
    fn of_a_number_and_a_string(self) -> bool {
        matches!(self, Rel::Ne | Rel::Lt | Rel::Le)
    }
}

/// One side of a comparison the audit writes in place of one across kinds.
#[derive(Clone, Debug, PartialEq)]
enum Side {
    /// The operand the plan has there, without the conversion the lowering put on it.
    Operand,
    Integer(i64),
    Float(f64),
    Text(String),
}

/// What the audit makes of a comparison ([`Plan::comparison`]).
#[derive(Clone, Debug, PartialEq)]
enum Settled {
    /// The comparison as the plan has it: SQLite makes it of the two values as they are.
    Kept,
    /// The comparison SQLite makes once it has converted one side: of two strings, or of two
    /// numbers.
    Compare { rel: Rel, strings: bool, left: Side, right: Side },
    /// True wherever no operand is NULL, or false there, since one side is a number and the
    /// other a string whatever the rows hold. `left` and `right` say which operands may be NULL:
    /// a value written out is not.
    Fixed { holds: bool, left: bool, right: bool },
}

impl Settled {
    /// The same answer for the comparison with its operands in the other order.
    fn turned(self) -> Settled {
        match self {
            Settled::Kept => Settled::Kept,
            Settled::Compare { rel, strings, left, right } => {
                Settled::Compare { rel: rel.turned(), strings, left: right, right: left }
            }
            Settled::Fixed { holds, left, right } => Settled::Fixed { holds, left: right, right: left },
        }
    }
}

/// What SQLite makes of a string it gives the affinity of a number, as it does to a string held
/// against a column of numbers or of dates.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reads {
    /// The integer the string spells.
    Integer(i64),
    /// The float it spells with a point.
    Float(f64),
    /// The string: it spells no number.
    Text,
    /// A number in a spelling the dialect does not read: with an exponent, or with more digits
    /// than [`INTEGER_DIGITS`] or [`FLOAT_DIGITS`].
    Unsure,
}

/// What `text` is once SQLite has given it the affinity of a number. A string is a number to it
/// where the whole of it, between blanks, is a sign, digits with a point among them or none, and
/// an exponent or none; `'0x10'`, `''` and `'1e'` are strings.
fn reads_as(text: &str) -> Reads {
    const BLANKS: [char; 6] = [' ', '\t', '\n', '\x0b', '\x0c', '\r'];
    let inner = text.trim_matches(BLANKS);
    let negative = inner.starts_with('-');
    let unsigned = inner.strip_prefix(['+', '-']).unwrap_or(inner);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (before, after) = match mantissa.split_once('.') {
        Some((before, after)) => (before, Some(after)),
        None => (mantissa, None),
    };
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let count = before.len() + after.map_or(0, str::len);
    let raised = |exponent: &str| {
        let power = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !power.is_empty() && digits(power)
    };
    if !(digits(before) && after.is_none_or(digits) && count > 0 && exponent.is_none_or(raised)) {
        return Reads::Text;
    }
    let sign = if negative { "-" } else { "" };
    match (after, exponent) {
        (None, None) if count <= INTEGER_DIGITS => match format!("{sign}{before}").parse() {
            Ok(n) => Reads::Integer(n),
            Err(_) => Reads::Unsure,
        },
        (Some(_), None) if count <= FLOAT_DIGITS => match format!("{sign}{mantissa}").parse::<f64>() {
            Ok(value) if value.is_finite() => Reads::Float(value),
            _ => Reads::Unsure,
        },
        _ => Reads::Unsure,
    }
}

/// `v rel c` for a whole number `v` and the float `c`, which SQLite compares as the two numbers:
/// a comparison of `v` with an integer, or one that never holds. `None` past the whole numbers a
/// float holds exactly.
fn whole_against(rel: Rel, c: f64) -> Option<Settled> {
    if c.is_nan() || c.abs() > EXACT_IN_A_FLOAT as f64 {
        return None;
    }
    let with = |rel: Rel, n: f64| Settled::Compare { rel, strings: false, left: Side::Operand, right: Side::Integer(n as i64) };
    Some(if c.fract() == 0.0 {
        with(rel, c)
    } else {
        match rel {
            Rel::Eq => Settled::Fixed { holds: false, left: true, right: false },
            Rel::Ne => Settled::Fixed { holds: true, left: true, right: false },
            Rel::Lt | Rel::Le => with(Rel::Lt, c.ceil()),
            Rel::Gt | Rel::Ge => with(Rel::Gt, c.floor()),
        }
    })
}

/// The operand under a conversion the lowering puts on one side of a comparison so that the two
/// are of one type to PostgreSQL: of a number to a string, and of anything to a float.
fn unconverted(e: &ir::Expr) -> Option<&ir::Expr> {
    match e {
        ir::Expr::Cast { ty: Type::Varchar, operand } => Some(operand),
        ir::Expr::Call { operator, operand, .. } if operator == "q_cast_double_precision" || operator.starts_with("q_cast__") => {
            match operand.as_slice() {
                [x] => Some(x),
                _ => None,
            }
        }
        _ => None,
    }
}

/// [`unconverted`], of a plan as the lowering wrote it.
fn unconverted_value(v: &Value) -> &Value {
    let conversion = match v.get("operator").and_then(Value::as_str) {
        Some("CAST") => crate::types::ty_of(v) == "VARCHAR",
        Some(name) => name == "q_cast_double_precision" || name.starts_with("q_cast__"),
        None => false,
    };
    match v.get("operand").and_then(Value::as_array).map(Vec::as_slice) {
        Some([x]) if conversion => x,
        _ => v,
    }
}

/// The integer `e` writes out, with its sign.
fn integer_written(e: &ir::Expr) -> Option<i64> {
    let digits = |e: &ir::Expr| match e {
        ir::Expr::Literal { value, ty: Type::Integer } if value.len() <= INTEGER_DIGITS => {
            whole(value).and_then(|n| i64::try_from(n).ok())
        }
        _ => None,
    };
    match e {
        ir::Expr::Call { operator, operand, .. } if operator == "-" => match operand.as_slice() {
            [x] => digits(x).map(|n| -n),
            _ => None,
        },
        _ => digits(e),
    }
}

/// The float `e` writes out ([`float_constant`]).
fn float_written(e: &ir::Expr) -> Option<f64> {
    match e {
        ir::Expr::Call { operator, operand, .. } if operator == "q_cast_float8" => match operand.as_slice() {
            [ir::Expr::Literal { value, ty: Type::Varchar }] => value.parse().ok().filter(|c: &f64| c.is_finite()),
            _ => None,
        },
        _ => None,
    }
}

/// The text SQLite writes the float `c` as where it holds it against a column of strings, with a
/// point (`1.0`, `0.5`): the shortest spelling that reads back as `c`, where SQLite finds that
/// one. It writes 17 digits and shortens them only where the sixteenth is clean, which it is for
/// a number of [`TEXT_DIGITS`] digits from 0.001 up to 10^15 and is not for every one below
/// (`0.000986` is `'0.0009859999999999999'` to it), so that is what is read.
fn float_text(c: f64) -> Option<String> {
    let text = format!("{c:?}");
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_digit).skip_while(|b| *b == b'0').collect();
    let digits = digits.iter().rposition(|b| *b != b'0').map_or(0, |last| last + 1);
    ((1e-3..1e15).contains(&c.abs()) && digits <= TEXT_DIGITS).then_some(text)
}

fn refuse<T>(what: impl std::fmt::Display) -> Result<T> {
    Err(unsupported(format!("in the SQLite dialect, {what}")))
}

const AS_VALUE: &str = "a condition read as a value: to SQLite it is the integer 1 or 0";
const AS_CONDITION: &str = "a value read as a condition: to SQLite a number is one, true where it is not 0";
const SEVERAL_ROWS: &str = "a subquery used as a value that may return several rows: SQLite takes the first of them, \
                            where PostgreSQL raises an error";
const INTEGER_AS_FLOAT: &str = "an integer held against a float, other than one written out that a float holds \
                                exactly: SQLite compares the two numbers, and the plan the integer as a float";

const TWO_NUMBERS: &str = "a value converted to the type of the value it is held against, as PostgreSQL converts an \
                           integer beside a float: SQLite compares the two numbers as they are";

const WHOLE_READ: &str = "arithmetic over a whole number that may be a float past 64 bits, read through a column, a \
                          CASE or a call: SQLite adds, subtracts and divides the float where it is one, and the \
                          plan does not say which it is";
const QUOTIENT_OF_WHOLE: &str = "`/` or `%` of a number computed by integer arithmetic: past 64 bits that number is a \
                                 float, and SQLite then divides floats";
const MIXED_READ: &str = "arithmetic over a number that may be an integer or a float, a CASE or a COALESCE over both: \
                          SQLite computes with the one it is";
const STRING_AS_NUMBER: &str = "arithmetic over a string: SQLite reads the number the string begins with, which is not \
                                read yet";
const SUM_OF_WHOLE: &str = "SUM or AVG of whole numbers that may be floats past 64 bits: SQLite adds floats in the \
                            order it meets the rows";

/// The largest whole number below which every one is a float exactly: 2^53.
const EXACT_IN_A_FLOAT: u64 = 1 << 53;

/// Whether `r` returns one row at most, whatever its tables hold: an aggregate over all the rows
/// of its source, the one row a query over no table reads, or a slice of one row (`LIMIT 1`).
fn one_row(r: &Relation) -> bool {
    match r {
        Relation::Group { keys, .. } => keys.is_empty(),
        Relation::Values { content, .. } => content.len() <= 1,
        // A slice of one row at most, which is the first row SQLite takes anyway.
        Relation::Sort { limit: Some(ir::Expr::Literal { value, ty: Type::Integer }), .. }
            if matches!(value.as_str(), "0" | "1") =>
        {
            true
        }
        Relation::Project { source, .. }
        | Relation::Filter { source, .. }
        | Relation::Distinct(source)
        | Relation::Sort { source, .. } => one_row(source),
        Relation::Scan(_)
        | Relation::Join { .. }
        | Relation::Union(_)
        | Relation::Except(_)
        | Relation::Intersect(_)
        | Relation::IntersectAll(_)
        | Relation::ExceptAll(_) => false,
    }
}

/// A slice the dialect does not read: one a tie can change.
const OPEN_SLICE: &str = "a LIMIT over rows its ORDER BY may leave tied, or that has none: SQLite keeps the rows it \
                          reads first, which is a matter of how it runs the query, and two queries of the same rows \
                          may read them in two orders";

/// The number of columns `r` returns.
fn width(r: &Relation, schemas: &[ir::Schema]) -> usize {
    match r {
        Relation::Scan(i) => schemas.get(*i).map_or(0, |schema| schema.types.len()),
        Relation::Project { target, .. } => target.len(),
        Relation::Join { left, right, .. } => width(left, schemas) + width(right, schemas),
        Relation::Group { keys, function, .. } => keys.len() + function.len(),
        Relation::Values { schema, .. } => schema.len(),
        Relation::Distinct(source) | Relation::Filter { source, .. } | Relation::Sort { source, .. } => {
            width(source, schemas)
        }
        Relation::Union(sides)
        | Relation::Except(sides)
        | Relation::Intersect(sides)
        | Relation::IntersectAll(sides)
        | Relation::ExceptAll(sides) => width(&sides[0], schemas),
    }
}

/// Sets of columns of `r` that no two of its rows agree on, each a list of positions in the row
/// `r` returns; the empty set where `r` returns one row at most. Agreeing is what a sort's tie
/// is: two NULLs agree. `depth` is the number of columns of the queries around, which an
/// expression of `r` numbers before `r`'s own.
///
/// Read off what the plan states and nothing else: a key of a table that holds no NULL (the
/// plan's `key`, where a unique column that may be NULL is not one, and neither is a primary key
/// SQLite lets hold NULL); the keys of a grouping, one row to a group; all the columns of a
/// `DISTINCT`; a key of each side of a join, taken together; and a key of the rows a filter, a
/// slice, an `EXCEPT` or an `INTERSECT` keeps some of. A projection keeps a key whose columns it
/// returns as they are. Anything else has none.
fn row_keys(r: &Relation, schemas: &[ir::Schema], depth: usize) -> Vec<Vec<usize>> {
    match r {
        Relation::Scan(i) => schemas.get(*i).map(|schema| schema.key.clone()).unwrap_or_default(),
        Relation::Filter { source, .. } => row_keys(source, schemas, depth),
        Relation::Sort { .. } if one_row(r) => vec![Vec::new()],
        Relation::Sort { source, .. } => row_keys(source, schemas, depth),
        Relation::Distinct(source) => {
            let mut keys = row_keys(source, schemas, depth);
            keys.push((0..width(source, schemas)).collect());
            keys
        }
        Relation::Project { source, target } => {
            // Where the projection returns the column `c` of its source as it is.
            let returned = |c: usize| {
                target.iter().position(|e| matches!(e, ir::Expr::Column { index, .. } if *index as usize == depth + c))
            };
            row_keys(source, schemas, depth)
                .into_iter()
                .filter_map(|key| key.into_iter().map(returned).collect::<Option<Vec<usize>>>())
                .collect()
        }
        Relation::Join { left, right, .. } => {
            let (shift, right) = (width(left, schemas), row_keys(right, schemas, depth));
            let mut keys = Vec::new();
            for a in row_keys(left, schemas, depth) {
                for b in &right {
                    keys.push(a.iter().copied().chain(b.iter().map(|c| shift + c)).collect());
                }
            }
            keys
        }
        Relation::Group { keys, .. } => vec![(0..keys.len()).collect()],
        Relation::Values { content, .. } if content.len() <= 1 => vec![Vec::new()],
        Relation::Values { .. } | Relation::Union(_) => Vec::new(),
        Relation::Except(sides)
        | Relation::Intersect(sides)
        | Relation::IntersectAll(sides)
        | Relation::ExceptAll(sides) => row_keys(&sides[0], schemas, depth),
    }
}

/// Whether the slice of `source` by `keys`, `limit` rows of it, keeps the same rows however ties
/// are settled, so that it is a function of the rows of `source`:
///
/// * it keeps no row (`LIMIT 0`);
/// * no two rows tie: the sort's columns hold a set of columns no two rows agree on
///   ([`row_keys`]), which is every row where `source` returns one at most;
/// * two rows that tie are one row twice: every column of `source` is a column sorted by, or one
///   that holds one value in every row, a literal or a column of a query around.
fn settled(source: &Relation, limit: Option<&ir::Expr>, keys: &[ir::SortKey], schemas: &[ir::Schema], depth: usize) -> bool {
    if matches!(limit, Some(ir::Expr::Literal { value, ty: Type::Integer }) if value == "0") {
        return true;
    }
    let sorted = |c: usize| keys.iter().any(|key| key.column as usize == c);
    if row_keys(source, schemas, depth).iter().any(|key| key.iter().all(|&c| sorted(c))) {
        return true;
    }
    let fixed = |c: usize| match source {
        Relation::Project { target, .. } => match target.get(c) {
            Some(ir::Expr::Literal { .. }) => true,
            Some(ir::Expr::Column { index, .. }) => (*index as usize) < depth,
            _ => false,
        },
        _ => false,
    };
    (0..width(source, schemas)).all(|c| sorted(c) || fixed(c))
}

/// The audit of a plan: what each column holds, and whether SQLite computes each operation over
/// values of those kinds as the plan says.
struct Plan<'a> {
    schemas: &'a [ir::Schema],
    declared: BTreeMap<String, Vec<Kind>>,
    /// What the audit made of each comparison it met, by the number [`number_comparisons`] gave it.
    settled: RefCell<BTreeMap<u64, Settled>>,
}

impl Plan<'_> {
    /// The kinds of the columns `r` returns. `outer` holds the kinds of the columns of the
    /// queries around, which an expression of `r` numbers before `r`'s own.
    fn relation(&self, r: &Relation, outer: &[Held]) -> Result<Vec<Held>> {
        let within = |own: &[Held]| -> Vec<Held> { outer.iter().chain(own).copied().collect() };
        match r {
            Relation::Scan(i) => {
                let Some(schema) = self.schemas.get(*i) else { return refuse("internal: a scan of no table") };
                let Some(kinds) = self.declared.get(&schema.name) else {
                    return refuse(format!("internal: the table {} is not one the pair creates", schema.name));
                };
                let kinds: Vec<Of> = kinds.iter().map(|k| Of::declared(*k)).collect();
                let typed = kinds.len() == schema.types.len() && kinds.iter().zip(&schema.types).all(|(k, ty)| k.fits(*ty));
                if !typed {
                    return refuse(format!("internal: the table {} is not typed as it is declared", schema.name));
                }
                Ok(kinds.into_iter().map(|kind| Held { kind, affinity: Affinity::Column }).collect())
            }
            Relation::Distinct(source) => self.relation(source, outer),
            Relation::Filter { source, condition } => {
                let own = self.relation(source, outer)?;
                self.condition(condition, &within(&own))?;
                Ok(own)
            }
            Relation::Project { source, target } => {
                let env = within(&self.relation(source, outer)?);
                target.iter().map(|e| self.held(e, &env)).collect()
            }
            Relation::Join { left, right, kind, condition } => {
                if !matches!(kind, JoinKind::Inner | JoinKind::Left) {
                    return refuse("a RIGHT or FULL join");
                }
                let mut own = self.relation(left, outer)?;
                own.extend(self.relation(right, outer)?);
                self.condition(condition, &within(&own))?;
                Ok(own)
            }
            Relation::Group { source, keys, function } => {
                let env = within(&self.relation(source, outer)?);
                let mut own = keys.iter().map(|e| self.held(e, &env)).collect::<Result<Vec<Held>>>()?;
                for f in function {
                    let kind = self.aggregate(f, &env)?;
                    // An aggregate has no affinity, and `MIN` or `MAX` may stand for the first row
                    // of a sorted column, which has the column's (`lower::first_row_as_extremum`).
                    let extremum = matches!(f.operator.as_str(), "MIN" | "MAX");
                    own.push(Held { kind, affinity: if extremum { Affinity::Unknown } else { Affinity::None } });
                }
                Ok(own)
            }
            // A slice keeps the rows its keys put first. Each key is a column of one kind, which
            // SQLite sorts as the plan's type does: numbers by their value, strings by their
            // bytes, and NULLs where the key says, which the reader wrote out. Read only where
            // the keys say which rows those are ([`settled`]).
            Relation::Sort { source, offset, limit, keys } => {
                let own = self.relation(source, outer)?;
                for bound in [offset, limit].into_iter().flatten() {
                    if !matches!(self.value(bound, outer)?, Of::Int) {
                        return refuse("internal: a LIMIT or OFFSET that is no whole number");
                    }
                }
                if keys.iter().any(|key| own.get(key.column as usize).is_none()) {
                    return refuse("internal: a sort by a column its source does not return");
                }
                // Which rows tie is all the plan can say of a slice; which of them SQLite keeps
                // is not, unless the two queries are one statement, which keeps the same ones
                // twice.
                if !settled(source, limit.as_ref(), keys, self.schemas, outer.len()) && !ONE_STATEMENT.with(Cell::get) {
                    return refuse(OPEN_SLICE);
                }
                Ok(own)
            }
            Relation::Values { schema, content } => {
                let mut own = vec![Held::computed(Of::Null); schema.len()];
                for row in content {
                    if row.len() != own.len() {
                        return refuse("internal: a row of another width than its relation");
                    }
                    for (held, e) in own.iter_mut().zip(row) {
                        let found = self.held(e, outer)?;
                        held.kind = match held.kind.with(found.kind) {
                            Some(kind) => kind,
                            None => return refuse(across("two rows of values hold", held.kind, found.kind)),
                        };
                        if found.affinity != Affinity::None {
                            held.affinity = Affinity::Unknown;
                        }
                    }
                }
                Ok(own)
            }
            Relation::Union(sides) | Relation::Except(sides) | Relation::Intersect(sides) => {
                let (a, b) = (self.relation(&sides[0], outer)?, self.relation(&sides[1], outer)?);
                if a.len() != b.len() {
                    return refuse("internal: a set operation over two widths");
                }
                // The affinity of a column of a set operation is that of either side.
                a.into_iter()
                    .zip(b)
                    .map(|(x, y)| match x.kind.with(y.kind) {
                        Some(kind) => Ok(Held { kind, affinity: Affinity::Unknown }),
                        None => refuse(across("the two sides of a set operation hold", x.kind, y.kind)),
                    })
                    .collect()
            }
            Relation::IntersectAll(_) | Relation::ExceptAll(_) => refuse("INTERSECT ALL or EXCEPT ALL"),
        }
    }

    /// The kind of the value `e`, over columns of the kinds `env`.
    fn value(&self, e: &ir::Expr, env: &[Held]) -> Result<Of> {
        match e {
            ir::Expr::Column { .. } => self.held(e, env).map(|held| held.kind),
            ir::Expr::Literal { value, .. } if value == "NULL" => Ok(Of::Null),
            ir::Expr::Literal { value, ty: Type::Integer | Type::Real } if whole(value).is_some() => Ok(Of::Int),
            ir::Expr::Literal { ty: Type::Varchar, .. } => Ok(Of::Text),
            ir::Expr::Literal { ty: Type::Boolean, .. } => refuse(AS_VALUE),
            ir::Expr::Literal { value, ty } => refuse(format!("the constant {value} of type {}", ty.name())),
            ir::Expr::Cast { ty, operand } => match (self.value(operand, env)?, ty) {
                (Of::Null, _) => Ok(Of::Null),
                // The sum of integers beside an integer: the same number.
                (Of::Int, Type::Real | Type::Integer) => Ok(Of::Int),
                (kind, _) => refuse(format!("a conversion of {} to {}", kind.name(), ty.name())),
            },
            ir::Expr::Call { operator, operand, .. } => match (numbered(operator).1, operand.as_slice()) {
                // `[when, then, …, else]`.
                ("CASE", [.., _]) if operand.len() % 2 == 1 => {
                    let mut found = Of::Null;
                    for (i, x) in operand.iter().enumerate() {
                        if i % 2 == 0 && i + 1 < operand.len() {
                            self.condition(x, env)?;
                        } else {
                            let kind = self.value(x, env)?;
                            found = match found.with(kind) {
                                Some(kind) => kind,
                                None => return refuse(across("a CASE returns", found, kind)),
                            };
                        }
                    }
                    Ok(found)
                }
                ("COALESCE", [_, _, ..]) => {
                    let mut found = Of::Null;
                    for x in operand {
                        let kind = self.value(x, env)?;
                        found = match found.with(kind) {
                            Some(kind) => kind,
                            None => return refuse(across("a COALESCE returns", found, kind)),
                        };
                    }
                    Ok(found)
                }
                // `NULLIF(a, b)` is `a`, or NULL where the two are equal.
                ("NULLIF", [a, b]) => {
                    let (x, y) = (self.value(a, env)?, self.value(b, env)?);
                    match x.with(y) {
                        Some(_) => Ok(x),
                        None => refuse(across("a NULLIF compares", x, y)),
                    }
                }
                ("-", [ir::Expr::Literal { value, ty: Type::Integer }]) if whole(value).is_some() => Ok(Of::Int),
                // Integer arithmetic: of integers, and of what such arithmetic computes where
                // it is read as SQLite holds it ([`member`]).
                (ADD | SUB | MUL, [a, b]) => {
                    self.whole(a, env, true)?;
                    self.whole(b, env, true)?;
                    Ok(Of::Whole)
                }
                (NEG, [x]) => self.whole(x, env, true).map(|()| Of::Whole),
                // A remainder is an integer, and so is a quotient by a number written out that
                // is not -1.
                (DIV | MOD, [a, b]) => {
                    self.whole(a, env, false)?;
                    self.whole(b, env, false)?;
                    let kept = match b {
                        ir::Expr::Literal { value, ty: Type::Integer } => whole(value).is_some(),
                        ir::Expr::Call { operator, operand, .. } if operator == "-" => match operand.as_slice() {
                            [ir::Expr::Literal { value, ty: Type::Integer }] => whole(value).is_some_and(|n| n != 1),
                            _ => false,
                        },
                        _ => false,
                    };
                    Ok(if operator == MOD || kept { Of::Int } else { Of::Whole })
                }
                // The float of a whole number is one float, whichever way SQLite holds the number.
                (REAL, [x]) => match self.value(x, env)? {
                    Of::Int | Of::Whole => Ok(Of::Float),
                    Of::Null => Ok(Of::Null),
                    kind => refuse(format!("internal: the float of {}", kind.name())),
                },
                // And the integer of a number one integer.
                (INT, [x]) => match self.value(x, env)? {
                    Of::Int | Of::Whole | Of::Float | Of::Mixed => Ok(Of::Int),
                    Of::Null => Ok(Of::Null),
                    kind => refuse(format!("internal: the integer of {}", kind.name())),
                },
                (FLOAT_ADD | FLOAT_SUB | FLOAT_MUL | FLOAT_DIV, [a, b]) => {
                    self.float(a, env)?;
                    self.float(b, env)?;
                    Ok(Of::Float)
                }
                (FLOAT_NEG, [x]) => self.float(x, env).map(|()| Of::Float),
                // `ROUND` makes a float of an integer first, so it rounds one number one way.
                (name, [x]) if rounds(name) => match self.value(x, env)? {
                    Of::Float | Of::Mixed => Ok(Of::Float),
                    Of::Null => Ok(Of::Null),
                    kind => refuse(format!("internal: ROUND of {}", kind.name())),
                },
                // The distance from zero of a number, however SQLite holds it.
                ("ABS", [x]) => match self.value(x, env)? {
                    kind @ (Of::Int | Of::Whole | Of::Float | Of::Mixed | Of::Null) => Ok(kind),
                    kind => refuse(format!("internal: ABS of {}", kind.name())),
                },
                (NUMBER, _) => refuse(STRING_AS_NUMBER),
                // The number a string begins with: an integer, or a float.
                (TEXT_INT, [x]) => self.string(x, env, "a CAST to INTEGER").map(|()| Of::Int),
                (TEXT_REAL, [x]) => self.string(x, env, "a CAST to REAL").map(|()| Of::Float),
                // `||` of two strings, which is how the lowering writes the string `null` as well.
                ("||", [a, b]) => {
                    self.string(a, env, "`||`")?;
                    self.string(b, env, "`||`")?;
                    Ok(Of::Text)
                }
                // SQLite's functions of strings, over strings.
                (LOWER | UPPER | LENGTH, [_])
                | (TRIM | LTRIM | RTRIM, [_] | [_, _])
                | (INSTR, [_, _])
                | (REPLACE, [_, _, _]) => {
                    let name = operator.trim_start_matches("q_lite_").to_ascii_uppercase();
                    operand.iter().try_for_each(|x| self.string(x, env, &name))?;
                    Ok(if matches!(operator.as_str(), LENGTH | INSTR) { Of::Int } else { Of::Text })
                }
                // SQLite's date and time functions, over strings.
                (STRFTIME, [_, _, ..]) | (DATE | TIME | DATETIME | JULIANDAY, [_, ..]) => {
                    for x in operand {
                        match self.value(x, env)? {
                            Of::Text | Of::Date | Of::Null => {}
                            kind => {
                                return refuse(format!(
                                    "a date or time function of {}: SQLite reads a number as a day of the Julian \
                                     calendar, or as seconds, which is not read yet",
                                    kind.name()
                                ))
                            }
                        }
                    }
                    Ok(if operator == JULIANDAY { Of::Float } else { Of::Text })
                }
                // From a start and for a length written out, as PostgreSQL counts them too.
                ("SUBSTRING", [x, places @ ..]) if matches!(places.len(), 1 | 2) => {
                    self.string(x, env, "SUBSTR")?;
                    let written = |place: &ir::Expr| {
                        matches!(place, ir::Expr::Literal { value, ty: Type::Integer } if whole(value).is_some())
                    };
                    if !places.iter().all(written) {
                        return refuse("internal: SUBSTRING from a place that is not written out");
                    }
                    Ok(Of::Text)
                }
                // From any other whole number: SQLite takes the integer of one, as its cast to an
                // integer does, so a float past 64 bits is the end of them.
                (SUBSTR, [x, places @ ..]) if matches!(places.len(), 1 | 2) => {
                    self.string(x, env, "SUBSTR")?;
                    for place in places {
                        match self.value(place, env)? {
                            Of::Int | Of::Whole | Of::Null => {}
                            kind => {
                                return refuse(format!(
                                    "SUBSTR from or for {}: SQLite cuts a float to an integer and reads a string as \
                                     the number it begins with, which is not read yet",
                                    kind.name()
                                ))
                            }
                        }
                    }
                    Ok(Of::Text)
                }
                ("q_cast_float8", [ir::Expr::Literal { ty: Type::Varchar, .. }]) => Ok(Of::Float),
                (name, [x]) if name == "q_cast_double_precision" || name.starts_with("q_cast__") => {
                    let written = match x {
                        ir::Expr::Literal { value, ty: Type::Integer } => whole(value),
                        ir::Expr::Call { operator, operand, .. } if operator == "-" => match operand.as_slice() {
                            [ir::Expr::Literal { value, ty: Type::Integer }] => whole(value),
                            _ => None,
                        },
                        _ => None,
                    };
                    // The integer to SQLite, which compares it with a float as the two numbers
                    // and returns it from a `CASE` as it is.
                    match written {
                        Some(n) if n <= EXACT_IN_A_FLOAT => Ok(Of::Mixed),
                        _ if name.starts_with("q_cast__") => refuse(TWO_NUMBERS),
                        _ => refuse(INTEGER_AS_FLOAT),
                    }
                }
                (name, _) if name.starts_with(IMPLICIT) => refuse(format!(
                    "a conversion SQLite makes by its own rules, {}",
                    name[IMPLICIT.len()..].replace('_', " to ")
                )),
                (name, _) if CONDITIONS.contains(&name) => refuse(AS_VALUE),
                // A conversion the lowering puts between the two sides of a comparison, a `CASE`
                // or a set operation, named after the other side's type.
                (name, _) if name.starts_with("q_cast__") => refuse(TWO_NUMBERS),
                (name, _) => refuse(format!("the operation {name}, which is not one the dialect reads")),
            },
            ir::Expr::Subquery { operator, operand, .. } => match (operator.as_str(), operand.as_slice()) {
                ("$SCALAR_QUERY", []) => self.held(e, env).map(|held| held.kind),
                ("IN" | "EXISTS", _) => refuse(AS_VALUE),
                (name, _) => refuse(format!("the subquery operation {name}, which is not one the dialect reads")),
            },
        }
    }

    /// What `e` holds, and the affinity SQLite gives it in a comparison: a column's, that of the
    /// column a subquery read as a value returns, and none for a value that is computed.
    fn held(&self, e: &ir::Expr, env: &[Held]) -> Result<Held> {
        match e {
            ir::Expr::Column { index, ty } => match env.get(*index as usize) {
                Some(held) if held.kind.fits(*ty) => Ok(*held),
                Some(held) => refuse(format!("internal: a column of {} typed {}", held.kind.name(), ty.name())),
                None => refuse("internal: a column of no relation in reach"),
            },
            ir::Expr::Subquery { operator, operand, query, .. } if operator == "$SCALAR_QUERY" && operand.is_empty() => {
                let own = self.relation(query, env)?;
                let [held] = own.as_slice() else { return refuse("a subquery used as a value that returns several columns") };
                if !one_row(query) {
                    return refuse(SEVERAL_ROWS);
                }
                Ok(*held)
            }
            _ => {
                let kind = self.value(e, env)?;
                // A `CAST` has the affinity of the type it names; under the same names stands
                // the float SQLite makes of an integer beside one, which has none.
                let cast = matches!(e, ir::Expr::Call { operator, .. }
                    if matches!(operator.as_str(), REAL | INT | TEXT_INT | TEXT_REAL));
                Ok(Held { kind, affinity: if cast { Affinity::Unknown } else { Affinity::None } })
            }
        }
    }

    /// What to make of the comparison `operator` of `a` with `b`. Of two values of one kind it is
    /// kept: SQLite compares them as PostgreSQL does two of one type, integers and floats as
    /// numbers and strings byte by byte. Of two kinds it is what SQLite makes of it once it has
    /// converted one side by the affinity of the other ([`settle`]), read off the two operands
    /// without the conversion the lowering put on one of them, which is PostgreSQL's.
    fn comparison(&self, operator: &str, a: &ir::Expr, b: &ir::Expr, env: &[Held]) -> Result<Settled> {
        let Some(rel) = Rel::of(operator) else { return refuse(format!("internal: the comparison {operator}")) };
        if unconverted(a).is_some() || unconverted(b).is_some() {
            let (p, q) = (unconverted(a).unwrap_or(a), unconverted(b).unwrap_or(b));
            let (x, y) = (self.held(p, env)?, self.held(q, env)?);
            if x.kind.with(y.kind).is_none() {
                match settle(rel, p, x, q, y)? {
                    Some(Settled::Kept) => return refuse("internal: a comparison kept under a conversion"),
                    Some(settled) => return Ok(settled),
                    // The conversion is refused below, as what it is.
                    None => {}
                }
            }
        }
        let (x, y) = (self.held(a, env)?, self.held(b, env)?);
        let kind = match x.kind.with(y.kind) {
            Some(kind) => kind,
            None => match settle(rel, a, x, b, y)? {
                // A string of a date column and a string, compared as two strings.
                Some(Settled::Kept) => Of::Text,
                Some(settled) => return Ok(settled),
                None => return refuse(across("a comparison holds", x.kind, y.kind)),
            },
        };
        // An order of strings is spelled by its own name, and of numbers by the sign.
        let strings = matches!(kind, Of::Text | Of::Date);
        let read = match operator {
            "=" | "<>" => true,
            "q_str_lt" | "q_str_le" => strings || kind == Of::Null,
            _ => !strings,
        };
        if read {
            Ok(Settled::Kept)
        } else {
            refuse(format!("internal: {operator} over {}", kind.name()))
        }
    }

    /// Keep what the audit made of the comparison numbered `number`.
    fn note(&self, number: u64, settled: Settled) -> Result<()> {
        let mut all = self.settled.borrow_mut();
        match all.get(&number) {
            Some(before) if *before != settled => refuse("internal: a comparison read in two ways"),
            _ => {
                all.insert(number, settled);
                Ok(())
            }
        }
    }

    /// Admit `x`, an operand of integer arithmetic: an integer, or, where `computed` allows,
    /// what integer arithmetic computes of integers, read as SQLite holds it ([`member`]).
    fn whole(&self, x: &ir::Expr, env: &[Held], computed: bool) -> Result<()> {
        if let ir::Expr::Call { operator, operand, .. } = x {
            if operator == EXACT {
                let [ir::Expr::Literal { ty: Type::Varchar, .. }, inputs @ ..] = operand.as_slice() else {
                    return refuse("internal: arithmetic read off no spelling");
                };
                if !computed {
                    return refuse(QUOTIENT_OF_WHOLE);
                }
                return inputs.iter().try_for_each(|input| self.whole(input, env, false));
            }
        }
        match self.value(x, env)? {
            Of::Int | Of::Null => Ok(()),
            Of::Whole => refuse(WHOLE_READ),
            kind => refuse(format!("internal: integer arithmetic over {}", kind.name())),
        }
    }

    /// Admit `x`, which `what` reads as a string: a string. Of a number SQLite reads the text it
    /// writes the number as, which the plan does not say.
    fn string(&self, x: &ir::Expr, env: &[Held], what: &str) -> Result<()> {
        match self.value(x, env)? {
            Of::Text | Of::Date | Of::Null => Ok(()),
            kind => refuse(format!(
                "{what} of {}: SQLite reads the text it writes a number as, which is not read yet",
                kind.name()
            )),
        }
    }

    /// Admit `x`, an operand of float arithmetic: a float.
    fn float(&self, x: &ir::Expr, env: &[Held]) -> Result<()> {
        match self.value(x, env)? {
            Of::Float | Of::Null => Ok(()),
            Of::Mixed => refuse(MIXED_READ),
            kind => refuse(format!("internal: float arithmetic over {}", kind.name())),
        }
    }

    /// Admit the condition `e`, over columns of the kinds `env`.
    fn condition(&self, e: &ir::Expr, env: &[Held]) -> Result<()> {
        match e {
            // What the lowering writes for a join with no condition.
            ir::Expr::Literal { value, ty: Type::Boolean } if value != "NULL" => Ok(()),
            ir::Expr::Call { operator, operand, .. } => match (numbered(operator).1, operand.as_slice()) {
                ("AND" | "OR", [_, ..]) => operand.iter().try_for_each(|x| self.condition(x, env)),
                ("NOT", [x]) => self.condition(x, env),
                ("IS NULL" | "IS NOT NULL", [x]) => self.value(x, env).map(|_| ()),
                (name @ ("=" | "<>" | "<" | "<=" | ">" | ">=" | "q_str_lt" | "q_str_le"), [a, b]) => {
                    let settled = self.comparison(name, a, b, env)?;
                    match numbered(operator).0 {
                        Some(number) => self.note(number, settled),
                        None if settled == Settled::Kept => Ok(()),
                        None => refuse("internal: a comparison of two kinds that has no number"),
                    }
                }
                // `LIKE` as the reader writes it: SQLite's `LOWER` of the value against a pattern
                // written out in lower case, which PostgreSQL's `LIKE` matches as SQLite's does
                // the two as they were written. A backslash is an escape to PostgreSQL's alone.
                ("LIKE", [value, pattern]) => {
                    let folded = |text: &str| !text.bytes().any(|b| b.is_ascii_uppercase());
                    let lowered = match value {
                        ir::Expr::Call { operator, .. } if operator == LOWER => true,
                        written => text_written(written).is_some_and(|text| folded(&text)),
                    };
                    let matched = text_written(pattern).is_some_and(|text| folded(&text) && !text.contains('\\'));
                    if !lowered || !matched {
                        return refuse("internal: a LIKE that is not of a value and a pattern in lower case");
                    }
                    self.string(value, env, "LIKE")
                }
                (name, _) if CONDITIONS.contains(&name) => refuse(format!("internal: {name} over {} operands", operand.len())),
                (name, _) if name.starts_with(IMPLICIT) || VALUES.contains(&name) => refuse(AS_CONDITION),
                (name, _) => refuse(format!("the operation {name}, which is not one the dialect reads")),
            },
            ir::Expr::Subquery { operator, operand, query, .. } => match (operator.as_str(), operand.as_slice()) {
                ("IN", [x]) => {
                    let kind = self.value(x, env)?;
                    let own = self.relation(query, env)?;
                    let [found] = own.as_slice() else { return refuse("IN over a subquery of several columns") };
                    match kind.with(found.kind) {
                        Some(_) => Ok(()),
                        None => refuse(across("IN holds", kind, found.kind)),
                    }
                }
                ("EXISTS", []) => self.relation(query, env).map(|_| ()),
                ("$SCALAR_QUERY", _) => refuse(AS_CONDITION),
                (name, _) => refuse(format!("the subquery operation {name}, which is not one the dialect reads")),
            },
            ir::Expr::Column { .. } | ir::Expr::Literal { .. } | ir::Expr::Cast { .. } => refuse(AS_CONDITION),
        }
    }

    /// The kind of what the aggregate `f` returns, over columns of the kinds `env`.
    fn aggregate(&self, f: &AggCall, env: &[Held]) -> Result<Of> {
        match (f.operator.as_str(), f.operand.as_slice()) {
            ("COUNT", []) => Ok(Of::Int),
            ("COUNT", [x]) => self.value(x, env).map(|_| Of::Int),
            ("MIN" | "MAX", [x]) => self.value(x, env),
            // The sum of integers is their sum, or an error where it leaves 64 bits. Of floats it
            // is the sum in the order SQLite met them.
            ("SUM", [x]) => match self.value(x, env)? {
                kind @ (Of::Int | Of::Null) => Ok(kind),
                Of::Whole => refuse(SUM_OF_WHOLE),
                kind => refuse(format!(
                    "SUM or AVG of {}: the dialect reads the sum of integers, and SQLite adds floats in the order it \
                     meets the rows",
                    kind.name()
                )),
            },
            (name, _) => refuse(format!("the aggregate {name} over {} argument(s)", f.operand.len())),
        }
    }
}

/// The operations of a plan that are conditions, and the ones this module reads that are values.
const CONDITIONS: &[&str] =
    &["AND", "OR", "NOT", "IS NULL", "IS NOT NULL", "=", "<>", "<", "<=", ">", ">=", "q_str_lt", "q_str_le", "LIKE"];
const VALUES: &[&str] = &[
    "CASE", "COALESCE", "NULLIF", "ABS", "-", "q_cast_float8", "q_cast_double_precision", ADD, SUB, MUL, DIV, MOD, NEG,
    FLOAT_ADD, FLOAT_SUB, FLOAT_MUL, FLOAT_DIV, FLOAT_NEG, REAL, INT, EXACT, NUMBER, "||", "SUBSTRING", LOWER, UPPER,
    LENGTH, INSTR, REPLACE, TRIM, LTRIM, RTRIM, SUBSTR, TEXT_INT, TEXT_REAL, STRFTIME, DATE, TIME, DATETIME, JULIANDAY,
];

/// The string the expression `e` of a plan writes out ([`written_string`]).
fn text_written(e: &ir::Expr) -> Option<String> {
    let constant = |e: &ir::Expr| match e {
        ir::Expr::Literal { value, ty: Type::Varchar } if !value.eq_ignore_ascii_case("null") => Some(value.clone()),
        _ => None,
    };
    match e {
        ir::Expr::Call { operator, operand, .. } if operator == "||" => match operand.as_slice() {
            [head, tail] => {
                let text = format!("{}{}", constant(head)?, constant(tail)?);
                text.eq_ignore_ascii_case("null").then_some(text)
            }
            _ => None,
        },
        _ => constant(e),
    }
}

/// Whether `name` is [`ROUND`] to a number of digits.
fn rounds(name: &str) -> bool {
    name.strip_prefix(ROUND).is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// The whole number `text` spells in digits alone.
fn whole(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

/// Why two kinds do not go together, in words: `what` is where they met.
fn across(what: &str, a: Of, b: Of) -> String {
    format!(
        "{what} {} and {}: SQLite compares values of two kinds by their affinity and their class, which the plan \
         does not say",
        a.name(),
        b.name()
    )
}

/// Whether `e` is a value written out, which is never NULL: a number or a string.
fn written_out(e: &ir::Expr) -> bool {
    integer_written(e).is_some() || float_written(e).is_some() || text_written(e).is_some()
}

/// What SQLite makes of `p rel q`, two operands of kinds that do not go together, each as it is
/// under the conversion the lowering put on it. `None` where this has no answer and the plan's
/// own conversion is what there is to refuse.
///
/// SQLite converts before it compares, by affinity: a column has the affinity of its declared
/// type, a value that is computed or written out has none. Where one operand is a column of
/// numbers or of dates and the other has the affinity of a string or none, it reads the other
/// as a number where that is a string spelling one. Where one is a column of strings and the
/// other has no affinity, it writes the other out as text where that is a number. Nothing else
/// is converted. Then every number is below every string, two numbers compare as numbers and
/// two strings byte by byte.
///
/// Over typed rows that is one of three things, by the kinds and the affinities alone:
///
/// * a comparison of two values of one kind, where the converted side is written out: `text = 1`
///   is `text = '1'`, `number = '1'` is `number = 1`, and an integer against a float written out
///   is the integer against a whole number (`n > 2.5` is `n > 2`);
/// * true, or false, wherever no operand is NULL, where one side stays a number and the other
///   a string: `SUBSTR(text, 1, 4) = 2014` never holds, a date is above every number, and
///   `number < 'abc'` always holds;
/// * the comparison of two strings the plan has, of a date and a string: a string of a date
///   column spells no number, so `=` and `<>` are of the two strings whatever SQLite converts,
///   and an order is where the other side is written out and spells none either.
///
/// What depends on the rows is refused: a column of numbers against a string that is read or
/// computed, which is a number in one row and a string in the next; a column of strings against
/// a number that is computed, whose text the plan cannot write; an order of a date column and
/// such a string.
fn settle(rel: Rel, p: &ir::Expr, x: Held, q: &ir::Expr, y: Held) -> Result<Option<Settled>> {
    let rank = |kind: Of| match kind {
        Of::Int | Of::Whole => 0,
        Of::Float | Of::Mixed => 1,
        Of::Date => 2,
        Of::Text => 3,
        Of::Null => 4,
    };
    if rank(x.kind) > rank(y.kind) {
        return Ok(settle(rel.turned(), q, y, p, x)?.map(Settled::turned));
    }
    let what = format!("a comparison of {} and {}", x.kind.name(), y.kind.name());
    if let Some(why) = UNSETTLED.with(Cell::get) {
        return refuse(format!("{what}, in a pair with {why}"));
    }
    let fixed = |holds: bool| {
        let (left, right) = (!written_out(p), !written_out(q));
        if left || right {
            Ok(Some(Settled::Fixed { holds, left, right }))
        } else {
            refuse(format!("{what}, both written out"))
        }
    };
    let compare = |rel: Rel, strings: bool, left: Side, right: Side| Ok(Some(Settled::Compare { rel, strings, left, right }));
    let unread = || {
        refuse(format!(
            "{what}, the string one that spells a number with an exponent or in more digits than the dialect reads a \
             number in"
        ))
    };
    let not_followed = || {
        refuse(format!(
            "{what}, one of them a CAST, a MIN or a MAX, or a column of a set operation: SQLite converts by the \
             affinity of each side, which the dialect does not follow there"
        ))
    };
    match (x.kind, y.kind) {
        // Two numbers, which SQLite compares as they are: an integer with a float written out.
        (Of::Int | Of::Whole, Of::Float | Of::Mixed) => Ok(float_written(q).and_then(|c| whole_against(rel, c))),
        // A number and a string that spells none: whichever side SQLite converts stays what it is.
        (Of::Int | Of::Whole | Of::Float | Of::Mixed, Of::Date) => fixed(rel.of_a_number_and_a_string()),
        (Of::Int | Of::Whole | Of::Float | Of::Mixed, Of::Text) => match (text_written(q), x.affinity, y.affinity) {
            // A column of numbers and a string written out: the number the string spells, and a
            // string that spells none stays one.
            (Some(text), Affinity::Column, _) => match (reads_as(&text), x.kind) {
                (Reads::Text, _) => fixed(rel.of_a_number_and_a_string()),
                (Reads::Integer(n), Of::Int) => compare(rel, false, Side::Operand, Side::Integer(n)),
                (Reads::Float(c), Of::Int) => match whole_against(rel, c) {
                    Some(settled) => Ok(Some(settled)),
                    None => unread(),
                },
                (Reads::Integer(n), Of::Float) if n.unsigned_abs() <= EXACT_IN_A_FLOAT => {
                    compare(rel, false, Side::Operand, Side::Float(n as f64))
                }
                (Reads::Float(c), Of::Float) => compare(rel, false, Side::Operand, Side::Float(c)),
                _ => unread(),
            },
            // A number that is computed and a string written out: neither is converted.
            (Some(_), Affinity::None, _) => fixed(rel.of_a_number_and_a_string()),
            // A number written out and a column of strings: the text SQLite writes the number as.
            (None, Affinity::None, Affinity::Column) => {
                match integer_written(p).map(|n| n.to_string()).or_else(|| float_written(p).and_then(float_text)) {
                    Some(text) => compare(rel, true, Side::Text(text), Side::Operand),
                    None => refuse(format!(
                        "{what}, a column of strings and a number that is not written out, or is written in more \
                         digits than the dialect reads a number in: SQLite compares the text it writes the number \
                         as, which is not read yet"
                    )),
                }
            }
            // Two values that are computed: neither is converted.
            (None, Affinity::None, Affinity::None) => fixed(rel.of_a_number_and_a_string()),
            (None, Affinity::Column, Affinity::Column | Affinity::None) => refuse(format!(
                "{what}, a column of numbers and a string that is not written out: SQLite compares the number the \
                 string spells in the rows where it spells one, which the plan does not say"
            )),
            _ => not_followed(),
        },
        (Of::Date, Of::Text) => {
            // No number on either side whatever SQLite converts: a date that is computed has no
            // affinity to give, and a string that spells a number equals no date as a string
            // either.
            if x.affinity == Affinity::None || matches!(rel, Rel::Eq | Rel::Ne) {
                return Ok(Some(Settled::Kept));
            }
            match (text_written(q).map(|text| reads_as(&text)), x.affinity) {
                (Some(Reads::Text), _) => Ok(Some(Settled::Kept)),
                // The string is a number to a date column, and below every date.
                (Some(_), Affinity::Column) => fixed(rel.turned().of_a_number_and_a_string()),
                (Some(_), _) => not_followed(),
                (None, _) => refuse(format!(
                    "an order of {} and a string that is not written out: SQLite sorts the string below every date \
                     in the rows where it spells a number, which the plan does not say",
                    x.kind.name()
                )),
            }
        }
        _ => Ok(None),
    }
}

/// The name [`number_comparisons`] gives a comparison: this, its number, `_`, and the name it had.
const NUMBERED: &str = "q_lite_compare_";

/// The comparisons of a plan.
const COMPARISONS: [&str; 8] = ["=", "<>", "<", "<=", ">", ">=", "q_str_lt", "q_str_le"];

/// The number and the name of a comparison [`number_comparisons`] renamed, or no number and `operator`.
fn numbered(operator: &str) -> (Option<u64>, &str) {
    let split = || {
        let (number, name) = operator.strip_prefix(NUMBERED)?.split_once('_')?;
        Some((Some(number.parse().ok()?), name))
    };
    split().unwrap_or((None, operator))
}

/// Give every comparison of the plan `v` a number, in its name: the audit reads a plan and
/// changes none, so it says by that number what to make of each ([`write_settled`]).
fn number_comparisons(v: &mut Value, next: &mut u64) {
    match v {
        Value::Object(m) => {
            let two = m.get("operand").and_then(Value::as_array).is_some_and(|operand| operand.len() == 2);
            if let (true, Some(Value::String(name))) = (two, m.get_mut("operator")) {
                if COMPARISONS.contains(&name.as_str()) {
                    *name = format!("{NUMBERED}{next}_{name}");
                    *next += 1;
                }
            }
            m.values_mut().for_each(|x| number_comparisons(x, next));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| number_comparisons(x, next)),
        _ => {}
    }
}

/// The integer `n` as the lowering writes one written out.
fn integer_constant(n: i64) -> Value {
    let digits = node(&n.unsigned_abs().to_string(), Vec::new(), "INTEGER");
    if n < 0 {
        node("-", vec![digits], "INTEGER")
    } else {
        digits
    }
}

/// The comparison of `a` with `b` as the audit settled it, where it did not keep it. `name` is
/// the name the lowering gave it.
fn rebuilt(name: &str, a: &Value, b: &Value, settled: &Settled) -> Option<Value> {
    let bare = |v: &Value| unconverted_value(v).clone();
    let boolean = |operator: &str, operand: Vec<Value>| node(operator, operand, "BOOLEAN");
    match settled {
        Settled::Kept => None,
        Settled::Compare { rel, strings, left, right } => {
            let side = |side: &Side, v: &Value| match side {
                Side::Operand => bare(v),
                Side::Integer(n) => integer_constant(*n),
                Side::Float(c) => {
                    let mut constant = float_constant(*c);
                    crate::types::rename_emitted_types(&mut constant);
                    constant
                }
                Side::Text(text) => node(text, Vec::new(), "VARCHAR"),
            };
            let (l, r) = (side(left, a), side(right, b));
            // The lowering writes an order of strings the lesser first, so one that is now of
            // numbers has lost which side was written first: the operand is, as in `x > 2`.
            let turn = !*strings && name.starts_with("q_str_") && *left != Side::Operand && *right == Side::Operand;
            let (rel, l, r) = if turn { (rel.turned(), r, l) } else { (*rel, l, r) };
            // As the lowering spells each: an order of strings by its own name, the lesser first.
            Some(match (rel, strings) {
                (Rel::Eq, _) => boolean("=", vec![l, r]),
                (Rel::Ne, _) => boolean("<>", vec![l, r]),
                (Rel::Lt, true) => boolean("q_str_lt", vec![l, r]),
                (Rel::Le, true) => boolean("q_str_le", vec![l, r]),
                (Rel::Gt, true) => boolean("q_str_lt", vec![r, l]),
                (Rel::Ge, true) => boolean("q_str_le", vec![r, l]),
                (Rel::Lt, false) => boolean("<", vec![l, r]),
                (Rel::Le, false) => boolean("<=", vec![l, r]),
                (Rel::Gt, false) => boolean(">", vec![l, r]),
                (Rel::Ge, false) => boolean(">=", vec![l, r]),
            })
        }
        // `x = x` is true where `x` is not NULL and NULL where it is, as the comparison was;
        // `x <> x` is false there.
        Settled::Fixed { holds, left, right } => {
            let test = if *holds { "=" } else { "<>" };
            let mut terms: Vec<Value> = [(left, a), (right, b)]
                .into_iter()
                .filter(|(tested, _)| **tested)
                .map(|(_, v)| boolean(test, vec![bare(v), bare(v)]))
                .collect();
            Some(match terms.len() {
                1 => terms.remove(0),
                _ => boolean(if *holds { "AND" } else { "OR" }, terms),
            })
        }
    }
}

/// Write every comparison of the plan `v` as the audit settled it, under the name it had.
fn write_settled(v: &mut Value, settled: &BTreeMap<u64, Settled>) -> Result<()> {
    let written = match v {
        Value::Object(m) => {
            m.values_mut().try_for_each(|x| write_settled(x, settled))?;
            let found = match (m.get("operator").and_then(Value::as_str), m.get("operand").and_then(Value::as_array)) {
                (Some(operator), Some(operand)) => match (numbered(operator), operand.as_slice()) {
                    ((Some(number), name), [a, b]) => Some((name.to_string(), rebuilt_by(settled, number, name, a, b)?)),
                    _ => None,
                },
                _ => None,
            };
            match found {
                Some((_, Some(written))) => Some(written),
                Some((name, None)) => {
                    m.insert("operator".to_string(), json!(name));
                    None
                }
                None => None,
            }
        }
        Value::Array(a) => {
            a.iter_mut().try_for_each(|x| write_settled(x, settled))?;
            None
        }
        _ => None,
    };
    if let Some(written) = written {
        *v = written;
    }
    Ok(())
}

/// [`rebuilt`] for the comparison numbered `number`.
fn rebuilt_by(settled: &BTreeMap<u64, Settled>, number: u64, name: &str, a: &Value, b: &Value) -> Result<Option<Value>> {
    match settled.get(&number) {
        Some(settled) => Ok(rebuilt(name, a, b, settled)),
        None => refuse("internal: a comparison the audit did not reach"),
    }
}

/// The whole number `v` converts to a float, where `v` is the conversion the lowering puts on an
/// integer written out that stands beside a float, and a float holds the number exactly.
fn converted(v: &Value) -> Option<i128> {
    let name = v.get("operator").and_then(Value::as_str)?;
    let [x] = v.get("operand").and_then(Value::as_array)?.as_slice() else { return None };
    let conversion = name == "q_cast_double_precision" || name.starts_with("q_cast__");
    (conversion && crate::types::ty_of(v) == "VARBINARY")
        .then(|| written(x))
        .flatten()
        .filter(|n| n.unsigned_abs() <= u128::from(EXACT_IN_A_FLOAT))
}

/// Write each integer written out that a comparison holds against a float as the float it is
/// there: SQLite compares the two numbers, and the float of the integer is that number. The
/// lowering names the conversion after what the integer stands beside, so `x > 2` over a
/// column and over a quotient were two functions of 2, and neither the constant `2.0` is.
/// Outside a comparison the conversion is left as it is: a `CASE` returns the integer.
fn compared_floats(v: &mut Value) {
    match v {
        Value::Object(m) => {
            let comparison =
                matches!(m.get("operator").and_then(Value::as_str), Some("=" | "<>" | "<" | "<=" | ">" | ">="));
            if let (true, Some(Value::Array(operands))) = (comparison, m.get_mut("operand")) {
                for x in operands.iter_mut() {
                    if let Some(n) = converted(x) {
                        *x = float_constant(n as f64);
                        crate::types::rename_emitted_types(x);
                    }
                }
            }
            m.values_mut().for_each(compared_floats);
        }
        Value::Array(a) => a.iter_mut().for_each(compared_floats),
        _ => {}
    }
}

/// Refuse the plan `input` where it holds an operation SQLite does not compute as the plan says,
/// over typed rows; then mark it as lowered under this dialect.
///
/// The walk gives every column a kind ([`Of`]): a table's from what [`read`] declared, and a
/// computed one from its expression. An operation is admitted where it is on the list and its
/// operands are of one kind, since SQLite compares two values of one class as PostgreSQL compares
/// two of one type: integers and floats as numbers, strings byte by byte, which is the order of
/// their code points.
///
/// A comparison of two kinds is the one thing the walk changes. The lowering wrote it as
/// PostgreSQL converts it; the walk says what SQLite makes of it ([`settle`]), by the number
/// each comparison is given first, and that is written in its place. The plan is then walked
/// once more, as any plan is: with no numbers, so a comparison of two kinds left in it is
/// refused.
pub(crate) fn check_plan(input: &mut Value) -> Result<()> {
    compared_floats(input);
    if let Some(queries) = input.get_mut("queries") {
        number_comparisons(queries, &mut 0);
    }
    let settled = audit(input)?;
    if let Some(queries) = input.get_mut("queries") {
        write_settled(queries, &settled)?;
    }
    // What the audit wrote in place of a comparison is read as any plan is: with no number on
    // a comparison, one of two kinds that is not kept is refused.
    if settled.values().any(|settled| *settled != Settled::Kept) {
        audit(input)?;
    }
    input["dialect"] = json!(crate::Dialect::Sqlite.name());
    Ok(())
}

/// The audit of the plan `input`: what it made of each comparison [`number_comparisons`] numbered.
fn audit(input: &Value) -> Result<BTreeMap<u64, Settled>> {
    let plan =
        ir::Input::parse(input).map_err(|e| unsupported(format!("internal: the plan does not read back: {e}")))?;
    let check =
        Plan { schemas: &plan.schemas, declared: DECLARED.with(|d| d.borrow().clone()), settled: RefCell::new(BTreeMap::new()) };
    for q in &plan.queries {
        check.relation(q, &[])?;
    }
    Ok(check.settled.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keywords_are_sorted_for_the_search() {
        assert!(KEYWORDS.windows(2).all(|w| w[0] < w[1]));
        assert!(keyword("isnull") && keyword("Select") && !keyword("year") && !keyword("date"));
    }

    #[test]
    fn a_column_is_of_the_kind_its_type_names() {
        let kind = |ty: &str| {
            let sql = format!("CREATE TABLE t (c {ty})");
            match crate::parse::sql(&SQLiteDialect {}, &sql).expect("parses").remove(0) {
                Statement::CreateTable(t) => column_kind(&t.columns[0].data_type).ok(),
                other => panic!("not a table: {other}"),
            }
        };
        assert_eq!(kind("INTEGER"), Some((Kind::Integer, true)));
        assert_eq!(kind("integer"), Some((Kind::Integer, true)));
        assert_eq!(kind("INT"), Some((Kind::Integer, false)));
        assert_eq!(kind("BIGINT"), Some((Kind::Integer, false)));
        assert_eq!(kind("INTEGER(4)"), Some((Kind::Integer, false)));
        assert_eq!(kind("REAL"), Some((Kind::Real, false)));
        assert_eq!(kind("FLOAT"), Some((Kind::Real, false)));
        assert_eq!(kind("DOUBLE"), Some((Kind::Real, false)));
        assert_eq!(kind("TEXT"), Some((Kind::Text, false)));
        assert_eq!(kind("VARCHAR(20)"), Some((Kind::Text, false)));
        assert_eq!(kind("CHAR(3)"), Some((Kind::Text, false)));
        assert_eq!(kind("DATE"), Some((Kind::Date, false)));
        assert_eq!(kind("DATETIME"), Some((Kind::DateTime, false)));
        assert_eq!(kind("TIMESTAMP"), Some((Kind::DateTime, false)));
        for other in ["NUMERIC", "DECIMAL(10,2)", "BOOLEAN", "BLOB", "FLOAT(10)", "DATETIME(6)", "POINT"] {
            assert_eq!(kind(other), None, "{other}");
        }
    }

    /// Whether `a` and `b` are one statement spelled twice, after the tables of a pair.
    fn one(a: &str, b: &str) -> bool {
        let src = format!("CREATE TABLE t (a INTEGER, b INTEGER);\n{a};\n{b};\n");
        one_statement(&guard(&src).expect("the tokens are read").tokens)
    }

    #[test]
    fn two_spellings_of_a_statement_are_one_statement() {
        let a = "SELECT T1.id FROM patient AS T1 INNER JOIN lab AS T2 ON T1.id = T2.patient ORDER BY T1.born DESC LIMIT 3";
        for b in [
            a,
            // The case of a keyword and of a name, and the quotes around a name.
            "select t1.ID from Patient as t1 inner join LAB as t2 on t1.id = t2.patient order by t1.born desc limit 3",
            "SELECT `T1`.`id` FROM [patient] AS T1 INNER JOIN `lab` AS [T2] ON T1.id = T2.patient ORDER BY T1.born DESC LIMIT 3",
            // The words that change nothing.
            "SELECT T1.id FROM patient T1 JOIN lab T2 ON T1.id = T2.patient ORDER BY T1.born DESC LIMIT 3",
            // The names the tables go by: others, and their own.
            "SELECT p.id FROM patient AS p JOIN lab AS l ON p.id = l.patient ORDER BY p.born DESC LIMIT 3",
            "SELECT T2.id FROM patient AS T2 JOIN lab AS T1 ON T2.id = T1.patient ORDER BY T2.born DESC LIMIT 3",
            "SELECT `patient`.`id` FROM `patient` INNER JOIN `lab` ON `patient`.`id` = `lab`.`patient` ORDER BY `patient`.`born` DESC LIMIT 3",
            // SQLite's other spelling of `=`.
            "SELECT T1.id FROM patient AS T1 INNER JOIN lab AS T2 ON T1.id == T2.patient ORDER BY T1.born DESC LIMIT 3",
        ] {
            assert!(one(a, b), "{b}");
            assert!(one(b, a), "{b}");
        }
        assert!(one("SELECT a FROM t WHERE a <> 1 ORDER BY b ASC LIMIT 1", "SELECT a FROM t WHERE a != 1 ORDER BY b LIMIT 1"));
        assert!(one(
            "SELECT x.a FROM t AS x LEFT OUTER JOIN t AS y ON x.a = y.b LIMIT 1",
            "SELECT u.a FROM t u LEFT JOIN t v ON u.a = v.b LIMIT 1"
        ));
        // A table named twice by its own name is read as it is written, and no further.
        let twice = "SELECT a FROM t WHERE a IN (SELECT b FROM t LIMIT 1)";
        assert!(one(twice, &twice.to_lowercase()));
        assert!(one("WITH w AS (SELECT a FROM t) SELECT w.a FROM w LIMIT 1", "with w as (select a from t) select w.a from w limit 1"));
    }

    #[test]
    fn two_statements_are_not_one() {
        let a = "SELECT x.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 1";
        for b in [
            // The tables the other way round, which SQLite reads in another order.
            "SELECT x.a FROM u AS y JOIN t AS x ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
            // A join SQLite does not reorder, and one written with a comma.
            "SELECT x.a FROM t AS x CROSS JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
            "SELECT x.a FROM t AS x, u AS y WHERE x.a = y.a ORDER BY x.b DESC LIMIT 1",
            // The two sides of a comparison, a direction, a count, a column.
            "SELECT x.a FROM t AS x JOIN u AS y ON y.a = x.a ORDER BY x.b DESC LIMIT 1",
            "SELECT x.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b LIMIT 1",
            "SELECT x.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 2",
            "SELECT x.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY y.b DESC LIMIT 1",
            "SELECT y.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
            // The names of the two tables given the other way round.
            "SELECT x.a FROM t AS y JOIN u AS x ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
            // An alias of a select item, which is compared as it is written.
            "SELECT x.a AS first FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
            "SELECT ALL x.a FROM t AS x JOIN u AS y ON x.a = y.a ORDER BY x.b DESC LIMIT 1",
        ] {
            assert!(!one(a, b), "{b}");
            assert!(!one(b, a), "{b}");
        }
        // A string, a number and a name in double quotes are compared as they are written.
        assert!(!one("SELECT a FROM t WHERE a = 'x' LIMIT 1", "SELECT a FROM t WHERE a = 'X' LIMIT 1"));
        assert!(!one("SELECT a FROM t WHERE a = 1 LIMIT 1", "SELECT a FROM t WHERE a = 1.0 LIMIT 1"));
        assert!(!one("SELECT a FROM t WHERE a = \"x\" LIMIT 1", "SELECT a FROM t WHERE a = \"X\" LIMIT 1"));
        assert!(!one("SELECT \"a\" FROM t LIMIT 1", "SELECT a FROM t LIMIT 1"));
        // A name a table goes by that stands elsewhere too may be another thing there. Here it
        // is: `t1.b` is the derived table's in the first and the table's in the second.
        assert!(!one(
            "SELECT (SELECT t1.b FROM (SELECT 1 AS b) t1 LIMIT 1) FROM t AS t1",
            "SELECT (SELECT z.b FROM (SELECT 1 AS b) t1 LIMIT 1) FROM t AS z"
        ));
        assert!(!one("SELECT x.a FROM t AS x ORDER BY x LIMIT 1", "SELECT y.a FROM t AS y ORDER BY x LIMIT 1"));
        assert!(!one("SELECT x.a FROM t AS x JOIN x ON 1 = 1 LIMIT 1", "SELECT y.a FROM t AS y JOIN x ON 1 = 1 LIMIT 1"));
        assert!(!one("SELECT main.t.a FROM t LIMIT 1", "SELECT main.u.a FROM t AS u LIMIT 1"));
        assert!(!one("SELECT x.a FROM main.t AS x LIMIT 1", "SELECT y.a FROM main.t AS y LIMIT 1"));
        // A table of the same statement under two names in the two: each name is given once.
        assert!(!one(
            "SELECT x.a FROM t AS x WHERE x.a IN (SELECT x.b FROM u AS x LIMIT 1)",
            "SELECT y.a FROM t AS y WHERE y.a IN (SELECT z.b FROM u AS z LIMIT 1)"
        ));
        // And the pair is two queries, each a statement.
        assert!(!one("SELECT a FROM t LIMIT 1", "CREATE INDEX i ON t (a)"));
    }
}
