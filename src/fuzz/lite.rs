// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The SQLite engine: a pair as SQLite 3.55.0 runs it, on rows of the kinds their columns declare.
//!
//! A verdict of this engine is a claim about that version, built as it is here, and about
//! nothing else: a comparison converts by the affinity of its columns, `7 / 0` is NULL, `LIKE`
//! does not tell `a` from `A`, a NULL sorts first, and a query may return a column it does not
//! group by. `docs/fuzz.md` ("The SQLite engine") states each rule below.
//!
//! **The engine is compiled in.** SQLite's own source, at the one version [`VERSION`] names,
//! built with the crate and linked into `sqleq-fuzz`: no server, and the same engine on every
//! machine. It is built with SQLite's mathematical functions ([`MATH_FUNCS`]), as the SQLite
//! shell and the distributions' packages are; the crate that compiles it leaves them out unless
//! the build asks, which `.cargo/config.toml` does (`LIBSQLITE3_FLAGS`). A build that links
//! another version, or a SQLite without those functions, is refused ([`version`]). Each pair
//! runs in a database of its own, in memory, that is gone with the pair.
//!
//! **The settings.** Every setting a statement's meaning rests on is set on each connection
//! (`SETTINGS`, `PRAGMAS`), to the value SQLite ships with, but for one: foreign keys are
//! enforced. So `"x"` is the string `'x'` where it names no column, and `LIKE` ignores the case
//! of ASCII letters. Three more are the engine's own and change no statement it runs: nothing is
//! attached, the schema tables cannot be written, and what a statement sets aside is kept in
//! memory.
//!
//! **Typed rows.** SQLite stores any value in any column. This engine draws, for each column, a
//! value of the kind its declared type names, or NULL, and no other (`kind_of`): an integer in a
//! column whose type contains `INT`, a float in a `REAL`, `FLOAT` or `DOUBLE`, a string in a
//! `TEXT`, `CHAR` or `CLOB`, and in a `DATE`, `DATETIME` or `TIMESTAMP` a string that does not
//! read as a number, which SQLite would store as one. A table with a column of any other type
//! (`NUMERIC`, `DECIMAL`, `BOOLEAN`, `BLOB`, none) is not loaded
//! ([`Verdict::NotComparable`]). What SQLite holds is read back after each load, and a value
//! it stored as another kind ends the trial. So a counterexample is a database of typed rows, and
//! no counterexample says nothing of a database that holds `'abc'` in an `INTEGER` column.
//!
//! **Only what is read is run, and SQLite is the judge of it.** Each statement of the DDL is a
//! `CREATE TABLE`, a `CREATE INDEX`, a `DROP TABLE` or a `DROP INDEX`, and each side is one
//! `SELECT`, with no parameter. That is read off the text first (`read_ddl`, `read_query`), and
//! then held by SQLite's authorizer while the statement is compiled (`Gate`): a side may read the
//! pair's tables and call the functions of [`KNOWN_FUNCS`] and of the lists beside it, and
//! nothing else; the DDL may create
//! and drop tables and indexes of the pair's database, and nothing else. A view, a trigger, a
//! virtual or temporary table, `ATTACH`, a `PRAGMA`, the schema tables, a function that is not a
//! function of its arguments: none is run. Nor is a statement that names a collation, or the
//! `rowid` no column declares, which is the order the rows were stored in.
//!
//! **The clock is not read.** SQLite gives no way to hold it, so a side that reads it
//! (`CURRENT_DATE`, `date('now')`, `date('subsec')`, a date function with no time) is
//! `NOT-COMPARABLE`, and so is one that reads the machine's time zone (`'localtime'`, `'utc'`).
//! The date and time functions are replaced, on the pair's connection, by ones that refuse those
//! arguments however they are spelled and hand every other call to SQLite's own
//! (`hold_the_clock`).
//!
//! **The rows are SQLite's to accept.** The tables are read back from SQLite once the DDL has run
//! (`catalog`): a `PRIMARY KEY` column holds NULL there unless it says `NOT NULL` or is the
//! `rowid`. Rows are drawn for every table, parents of a foreign key first, and each row SQLite
//! rejects is left out, so every instance is one the DDL allows. A table whose foreign key names
//! no key of its parent takes no row at all, as on SQLite with its keys enforced (`load`).
//!
//! **The values are the pair's own, among others.** Beside the trials on small domains, a block
//! of trials draws half its cells from what the pair holds each column against (`literal_pool`):
//! a literal the column is compared with, and one an expression of the column is
//! ([`literals::harvest_wide_parsed`]); a number and its neighbours; the bound of a `CHECK` and
//! values on either side of it (`beside_bounds`); for a year or a month a column of dates is
//! asked about, dates of that year or month (`dates_of`). A second block of as many trials
//! draws nine cells in ten from them, for the query that puts several conditions on one row,
//! and a last one draws values SQLite treats in a way of its own (`specials`). Each block has a
//! stream of random numbers of its own.
//!
//! **A table whose constraints few drawn rows meet gets rows of its own.** Where the DDL has a
//! `CHECK` that holds a column against constants, or a foreign key, a further block of
//! `--trials / 4` trials draws a held column from the values its `CHECK` accepts alone, and
//! fills a foreign key from a row SQLite accepted into the table it refers to
//! ([`crate::fuzz::constraints`]). These count toward nothing: a pair can only gain a
//! counterexample by them.
//!
//! **Two results are the same when SQLite's `=` says so.** SQLite has no `EXCEPT ALL`, so the two
//! bags are compared here (`bags`), by SQLite's rule: the integer 1 and the float 1.0 are one
//! value, a string is never a number, and two NULLs are the same row. A float is compared to a
//! tolerance, since a sum of floats is accumulated in the order the rows are read in. Rows of
//! two widths are not the same rows.
//!
//! **A choice among rows is no difference**, as on the other engines ([`crate::fuzz::limits`],
//! under [`Equality::Affinity`]), and SQLite makes three choices of its own. A column outside the
//! `GROUP BY` takes its value from some row of the group, the row of a lone `MIN` or `MAX` where
//! there is one (`bare_columns`). A subquery used as a value returns its first row where it has
//! several (`as_read`). And `GROUP_CONCAT` joins its values in the order it met them
//! (`arbitrary_aggregates`). Where the rows do not settle such a choice, the trials compare the
//! number of rows alone, or the pair is `NONDET-SKIP`.
//!
//! **A side's own `LIMIT` is asked about on each instance.** Where all that is left to the order
//! of the rows is which of the rows tied at the cut a side's last `LIMIT n` keeps, the side is
//! run twice more with every column it returns added to its `ORDER BY`, ascending and then
//! descending (`tiebreaks`). Two answers that are the same rows say the tied rows return alike on
//! this instance, so the result is one result and its rows are compared; otherwise the trial
//! compares the number of rows, as before (`Compared::WhereNoTie`). A side with an `OFFSET`, or a
//! `DISTINCT` sorted by what it does not return, is not asked: there the two answers can agree
//! while the result is still a choice.
//!
//! Beyond those rules each side is run three times on each instance: as it is, with SQLite
//! reading every unordered scan backwards, and with the rows stored in the opposite order. A side
//! whose three results differ returned what the order of the rows chose, and that trial is not
//! compared (`Trial::settled`). Three runs find such a choice often and not always. One thing
//! nothing here finds: where a `DISTINCT`, a `GROUP BY` or a `UNION` meets the integer 1 and the
//! float 1.0 in one column it keeps the one it met first, and a query that tells them apart
//! afterwards (`typeof`, `/`, `||`) returns what that order chose.
//!
//! **A pair ends.** A statement has ten seconds (`STATEMENT_WAIT`), a result a million rows, and a
//! pair two minutes (`PAIR_BUDGET`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{RngExt, SeedableRng};
use rusqlite::config::DbConfig;
use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::types::{Value as Stored, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use sqlparser::ast::{
    visit_expressions_mut, visit_relations, Expr, Function, FunctionArg, FunctionArgExpr, FunctionArgumentClause,
    FunctionArguments, GroupByExpr, Ident, ObjectName, ObjectNamePart, OrderByKind, Query, Select, SelectItem,
    SetExpr, SetOperator, SetQuantifier, Statement, TableFactor, Value, Visit, Visitor,
};
use sqlparser::dialect::SQLiteDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use crate::fuzz::constraints::{self, Fk, Pool};
use crate::fuzz::gen::{beyond, randval, Val};
use crate::fuzz::lex::{lex_as_sqlite, split_statements_sqlite, Tok};
use crate::fuzz::limits::{self, Choice, Equality};
use crate::fuzz::literals;
use crate::fuzz::pair::{order_broken, order_witness, small_size, Config, Verdict, SMALL_STREAM};
use crate::fuzz::pg::{Outcome, Timing};
use crate::fuzz::schema::{Column, Schema, Table, VType};
// One rule for both: the rows this engine draws are the rows a proof in the dialect is about.
use crate::sqlite::{kind_of, Kind};

/// The SQLite this engine's verdicts are claims about: the one `libsqlite3-sys` compiles in.
pub const VERSION: &str = "3.55.0";

/// The settings of a connection a statement's meaning rests on, each at the value SQLite ships
/// with, but for the first: SQLite ships with foreign keys not enforced, and the crate that
/// compiles it here turns them on, as this engine does whatever the build.
const SETTINGS: &[(DbConfig, bool)] = &[
    (DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true),
    (DbConfig::SQLITE_DBCONFIG_DQS_DML, true),
    (DbConfig::SQLITE_DBCONFIG_DQS_DDL, true),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, true),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, true),
    (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, true),
    (DbConfig::SQLITE_DBCONFIG_LEGACY_ALTER_TABLE, false),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_FTS3_TOKENIZER, false),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, false),
    (DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA, false),
    (DbConfig::SQLITE_DBCONFIG_REVERSE_SCANORDER, false),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_COMMENTS, true),
];

/// The engine's own settings, which change nothing of a statement it runs: no schema table is
/// written and nothing is attached.
const OWN_SETTINGS: &[(DbConfig, bool)] = &[
    (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, false),
    (DbConfig::SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, false),
];

/// The settings SQLite has a `PRAGMA` for and no other switch, at the values it ships with; and
/// the engine's own, `temp_store`: what a statement sets aside to sort or to group is kept in
/// memory, so no file is written.
///
/// `case_sensitive_like` is not among them, though `LIKE` rests on it: it is off on a connection
/// until something turns it on, nothing reads it back, and setting it at all registers `LIKE`
/// again as a function SQLite no longer takes for one of its arguments alone, which a `CHECK`
/// may then not call.
const PRAGMAS: &[(&str, &str)] = &[
    ("encoding", "'UTF-8'"),
    ("ignore_check_constraints", "OFF"),
    ("defer_foreign_keys", "OFF"),
    ("recursive_triggers", "OFF"),
    ("automatic_index", "ON"),
    ("query_only", "OFF"),
    ("temp_store", "MEMORY"),
];

/// The longest string or blob a statement may build, in bytes: SQLite's own limit is a billion,
/// and `zeroblob(1000000000)` would take that much memory. Past it SQLite raises an error, which
/// ends the trial.
const LONGEST_VALUE: i32 = 16 << 20;

/// How long one statement may run. One that is not through is interrupted, as the other engines
/// time theirs out.
const STATEMENT_WAIT: Duration = Duration::from_secs(10);

/// How many rows of a result are read. A side that returns more is not compared on that trial.
const MOST_ROWS: usize = 1_000_000;

/// How long a pair's trials may run. One that is not through by then is answered on the trials it
/// did run.
const PAIR_BUDGET: Duration = Duration::from_secs(120);

/// Seeds the literal trials' stream, the dense trials' and the special trials', each apart from
/// the others', so that adding a block of trials leaves what the earlier ones drew as it was.
const LITERAL_STREAM: u64 = 0x11e7_e4a1_5eed_3550;
const SPECIAL_STREAM: u64 = 0x5bec_1a15_5eed_3550;
const DENSE_STREAM: u64 = 0xde5e_11e7_5eed_3550;
/// And the constraint trials', apart from every other as well.
const CONSTRAINT_STREAM: u64 = 0xc0a5_7a1e_5eed_3550;

/// The scalar and window functions a side may call: SQLite's own that return what their
/// arguments determine, by the names SQLite resolves them to. The mathematical ones are in
/// [`MATH_FUNCS`], the aggregates in [`AGGREGATES`] and the date and time functions in
/// [`DATE_FUNCS`]. `LIKE` and `GLOB` are the functions `like` and `glob` to SQLite.
///
/// Left out on purpose: the JSON functions and the full-text and R-tree ones, which no pair has
/// been checked against.
pub const KNOWN_FUNCS: &[&str] = &[
    "abs", "char", "coalesce", "concat", "concat_ws", "format", "glob", "hex", "if", "ifnull", "iif", "instr",
    "length", "like", "likelihood", "likely", "lower", "ltrim", "max", "min", "nullif", "octet_length", "printf",
    "quote", "replace", "round", "rtrim", "sign", "soundex", "substr", "substring", "trim", "typeof", "unhex",
    "unicode", "unistr", "unistr_quote", "unlikely", "upper", "zeroblob",
    // Window functions.
    "cume_dist", "dense_rank", "first_value", "lag", "last_value", "lead", "nth_value", "ntile", "percent_rank",
    "rank", "row_number",
];

/// SQLite's mathematical functions, which a side may call as well. SQLite has them only where it
/// is compiled with `SQLITE_ENABLE_MATH_FUNCTIONS`: the shell, Python's module and the
/// distributions' packages are, so SQL written for SQLite calls them freely. Here the build asks
/// for them (`LIBSQLITE3_FLAGS` in `.cargo/config.toml`), and [`version`] refuses a SQLite
/// without them. `exp`, `ln`, `pow`, the trigonometric ones and their kin are the C library's,
/// whose last digit may differ from one C library to another: both sides of a pair run on the
/// one library, and two floats that agree to one part in a thousand million are one value to
/// this engine.
pub const MATH_FUNCS: &[&str] = &[
    "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "ceil", "ceiling", "cos", "cosh", "degrees",
    "exp", "floor", "ln", "log", "log10", "log2", "mod", "pi", "pow", "power", "radians", "sin", "sinh", "sqrt",
    "tan", "tanh", "trunc",
];

/// SQLite's aggregate functions that a side may call. `min` and `max` are aggregates with one
/// argument and scalar functions with more, and are in [`KNOWN_FUNCS`] as well.
pub const AGGREGATES: &[&str] = &["avg", "count", "group_concat", "max", "min", "string_agg", "sum", "total"];

/// The aggregates whose value is the order SQLite met the rows in.
const ARBITRARY_AGGREGATES: &[&str] = &["group_concat", "string_agg"];

/// The date and time functions, each with the place of its first time value among its arguments
/// and how many time values it takes there: `timediff` takes two, and the others one, with
/// modifiers after it. A side calls them through `hold_the_clock`.
pub const DATE_FUNCS: &[(&str, usize, usize)] = &[
    ("date", 0, 1),
    ("time", 0, 1),
    ("datetime", 0, 1),
    ("julianday", 0, 1),
    ("unixepoch", 0, 1),
    ("strftime", 1, 1),
    ("timediff", 0, 2),
];

/// The functions that return another value each time they are called.
pub const NONDET_FUNCS: &[&str] = &["random", "randomblob"];

/// The functions that read the connection or the library, not the tables.
pub const SESSION_FUNCS: &[&str] = &[
    "changes",
    "last_insert_rowid",
    "load_extension",
    "sqlite_compileoption_get",
    "sqlite_compileoption_used",
    "sqlite_log",
    "sqlite_source_id",
    "sqlite_version",
    "total_changes",
];

/// The functions SQLite calls for `CURRENT_TIME`, `CURRENT_DATE` and `CURRENT_TIMESTAMP`.
pub const CLOCK_FUNCS: &[&str] = &["current_date", "current_time", "current_timestamp"];

/// The names of the `rowid`, where no column of the table is called so.
const ROWID_NAMES: &[&str] = &["rowid", "_rowid_", "oid"];

/// What a time value or a modifier must not be, to a date or time function: the clock, and the
/// two conversions that read the machine's time zone.
const CLOCK_WORDS: &[&str] = &["now", "localtime", "utc"];

/// What a time value must not be, though a modifier may: in the place of the time value it means
/// now, to the fraction of a second.
const SUBSEC_WORDS: &[&str] = &["subsec", "subsecond"];

/// The word a date or time function reads `text` as. SQLite reads such an argument up to its
/// first NUL (`'now' || char(0) || 'x'` is the clock), and this engine takes the word without the
/// spaces around it and without the case of its letters, which refuses more than SQLite reads.
fn clock_word(text: &str) -> String {
    text.split('\0').next().unwrap_or_default().trim().to_ascii_lowercase()
}

/// Whether `word`, the argument at `place` of a date or time function whose time values are the
/// `count` arguments from `first`, reads the clock there.
fn reads_the_clock(word: &str, place: usize, first: usize, count: usize) -> bool {
    word == "now" || ((first..first + count).contains(&place) && SUBSEC_WORDS.contains(&word))
}

/// One value of a result, in the class SQLite holds it in.
#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Null,
    Int(i64),
    Real(f64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

type Row = Vec<Cell>;

impl Cell {
    fn of(v: ValueRef<'_>) -> Cell {
        match v {
            ValueRef::Null => Cell::Null,
            ValueRef::Integer(i) => Cell::Int(i),
            ValueRef::Real(r) => Cell::Real(r),
            ValueRef::Text(t) => Cell::Text(t.to_vec()),
            ValueRef::Blob(b) => Cell::Blob(b.to_vec()),
        }
    }

    fn stored(&self) -> Stored {
        match self {
            Cell::Null => Stored::Null,
            Cell::Int(i) => Stored::Integer(*i),
            Cell::Real(r) => Stored::Real(*r),
            Cell::Text(t) => Stored::Text(String::from_utf8_lossy(t).into_owned()),
            Cell::Blob(b) => Stored::Blob(b.clone()),
        }
    }

    /// The value as a SQLite literal, for a counterexample.
    fn literal(&self) -> String {
        match self {
            Cell::Null => "NULL".to_string(),
            Cell::Int(i) => i.to_string(),
            Cell::Real(r) if r.is_infinite() => if *r > 0.0 { "9e999" } else { "-9e999" }.to_string(),
            Cell::Real(r) => format!("{r:?}"),
            Cell::Text(t) => ql(&String::from_utf8_lossy(t)),
            Cell::Blob(b) => format!("X'{}'", b.iter().map(|x| format!("{x:02X}")).collect::<String>()),
        }
    }
}

/// A name in double quotes, as SQLite reads one.
fn qi(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// A string literal: a quote is doubled, and nothing else is special to SQLite.
fn ql(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

impl Kind {
    /// The domain the shared generator draws from, and the family [`limits`] compares within.
    fn vt(self) -> VType {
        match self {
            Kind::Integer => VType::Integer,
            Kind::Real => VType::Double,
            Kind::Text => VType::Varchar,
            Kind::Date => VType::Date,
            Kind::DateTime => VType::Timestamp,
        }
    }

    /// Whether SQLite holds a value of this kind as `cell`. A NULL is of every kind.
    fn holds(self, cell: &Cell) -> bool {
        matches!(
            (self, cell),
            (_, Cell::Null)
                | (Kind::Integer, Cell::Int(_))
                | (Kind::Real, Cell::Real(_))
                | (Kind::Text | Kind::Date | Kind::DateTime, Cell::Text(_))
        )
    }
}

/// What a statement raised: SQLite's message, bounded like the other engines', and what kind of
/// end it was.
#[derive(Clone, Debug)]
struct Raised {
    msg: String,
    end: End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum End {
    /// SQLite's own error.
    Error,
    /// The authorizer turned the statement away, for this.
    Denied(Denied),
    /// Not through in [`STATEMENT_WAIT`].
    Timeout,
    /// More than [`MOST_ROWS`] rows.
    TooMany,
}

/// SQLite's words for an error, or this engine's for one of its own date and time functions.
fn message(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(f, None) => f.to_string(),
        rusqlite::Error::SqliteFailure(_, Some(msg)) => msg.clone(),
        rusqlite::Error::MultipleStatement => "more than one statement".to_string(),
        rusqlite::Error::Empty => "no statement".to_string(),
        other => other.to_string(),
    }
}

fn raised(e: rusqlite::Error) -> Raised {
    let end = match &e {
        rusqlite::Error::SqliteFailure(f, _) if f.code == ErrorCode::OperationInterrupted => End::Timeout,
        _ => End::Error,
    };
    let msg = match end {
        End::Timeout => format!("no result in {} s", STATEMENT_WAIT.as_secs()),
        _ => message(&e).lines().next().unwrap_or("").chars().take(240).collect(),
    };
    Raised { msg, end }
}

/// Why the authorizer turned a statement away.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Denied {
    Nondet(String),
    Session(String),
    Clock(String),
    Unknown(String),
    /// A table that is not the pair's.
    Table(String),
    /// Something a `SELECT` over the pair's tables does not do, or the pair's DDL.
    Action(String),
}

impl Denied {
    fn verdict(&self) -> Verdict {
        let refuse = |why: String| Verdict::NotComparable(why);
        match self {
            Denied::Nondet(_) => Verdict::NondetSkip,
            Denied::Session(f) => {
                refuse(format!("session: `{f}` reads the connection or the library, not the tables"))
            }
            Denied::Clock(f) => refuse(format!("clock: `{f}` reads the clock, which the SQLite engine cannot hold")),
            Denied::Unknown(f) => refuse(format!(
                "the function `{f}`: not one the SQLite engine knows to be a function of its arguments"
            )),
            Denied::Table(t) => refuse(format!("the table `{t}`: not one of the pair's")),
            Denied::Action(a) => refuse(format!("{a}: the SQLite engine runs CREATE TABLE, CREATE INDEX, DROP TABLE and DROP INDEX, and compares SELECT statements")),
        }
    }
}

/// What the statement being compiled may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The engine's own statements: anything.
    Own,
    /// A statement of the pair's DDL.
    Ddl,
    /// An `INSERT` of a trial's rows, with what the table checks of them.
    Load,
    /// A side of the pair.
    Side,
}

/// The authorizer's state: what is being compiled, and the first thing it turned away.
#[derive(Debug)]
struct Gate {
    mode: Mode,
    /// The pair's tables, lower-cased: empty until the DDL has run.
    tables: BTreeSet<String>,
    denied: Option<Denied>,
}

impl Gate {
    fn function(&self, name: &str) -> Option<Denied> {
        let f = name.to_ascii_lowercase();
        let has = |list: &[&str]| list.contains(&f.as_str());
        if has(KNOWN_FUNCS) || has(MATH_FUNCS) || has(AGGREGATES) || DATE_FUNCS.iter().any(|(d, ..)| *d == f) {
            None
        } else if has(NONDET_FUNCS) {
            Some(Denied::Nondet(f))
        } else if has(SESSION_FUNCS) {
            Some(Denied::Session(f))
        } else if has(CLOCK_FUNCS) {
            Some(Denied::Clock(f))
        } else {
            Some(Denied::Unknown(f))
        }
    }

    /// SQLite's question, answered: `None` to allow.
    fn judge(&self, ctx: &AuthContext<'_>) -> Option<Denied> {
        let main = matches!(ctx.database_name, None | Some("main"));
        let schema_table = |t: &str| t.eq_ignore_ascii_case("sqlite_master") || t.eq_ignore_ascii_case("sqlite_schema");
        let action = |what: &str| Some(Denied::Action(what.to_string()));
        match (self.mode, ctx.action) {
            (Mode::Own, _) => None,
            (_, AuthAction::Function { function_name }) => self.function(function_name),
            (Mode::Side, AuthAction::Select | AuthAction::Recursive) => None,
            (Mode::Side, AuthAction::Read { table_name, .. }) => {
                let known = main && self.tables.contains(&table_name.to_lowercase());
                (!known).then(|| Denied::Table(table_name.to_string()))
            }
            (Mode::Side, _) => action("not a SELECT over the pair's tables"),
            (
                Mode::Ddl,
                AuthAction::CreateTable { .. }
                | AuthAction::CreateIndex { .. }
                | AuthAction::DropTable { .. }
                | AuthAction::DropIndex { .. }
                | AuthAction::Reindex { .. },
            ) if main => None,
            // What creating and dropping a table or an index does to the schema table, and what
            // dropping a table does to its own rows and to those that refer to them.
            (
                Mode::Ddl,
                AuthAction::Insert { table_name }
                | AuthAction::Update { table_name, .. }
                | AuthAction::Read { table_name, .. },
            ) if main && schema_table(table_name) => None,
            (Mode::Ddl, AuthAction::Delete { .. } | AuthAction::Select) if main => None,
            (Mode::Ddl, AuthAction::Read { .. } | AuthAction::Update { .. }) if main => None,
            (Mode::Ddl, _) => action("a statement of the DDL"),
            (Mode::Load, AuthAction::Insert { .. } | AuthAction::Read { .. } | AuthAction::Select) if main => None,
            (Mode::Load, _) => action("a table that does more than take a row"),
        }
    }
}

/// The engine, for one worker: SQLite at [`VERSION`], and a connection apart from every pair's.
pub struct Session {
    /// A connection no pair's statement runs on: SQLite's own date and time functions are called
    /// here, with the arguments a pair's statement gave them (`hold_the_clock`), and it holds one
    /// table with a `NUMERIC` column, to ask SQLite what it would store a string as (`as_text`).
    aside: Arc<Mutex<Connection>>,
}

/// SQLite's version, if this build's SQLite is the one this engine's verdicts are claims about:
/// the version [`VERSION`] names, compiled with its mathematical functions ([`MATH_FUNCS`]).
pub fn version() -> Result<&'static str, String> {
    match rusqlite::version() {
        VERSION => {}
        other => {
            return Err(format!(
                "this build links SQLite {other}, and the SQLite engine's verdicts are claims about {VERSION}"
            ))
        }
    }
    // SQLite says how it was compiled. A build made outside this repository, or with a
    // `LIBSQLITE3_FLAGS` of its own in the environment, does not read `.cargo/config.toml`'s.
    let conn = Connection::open_in_memory().map_err(|e| format!("cannot open SQLite: {e}"))?;
    let with_math: i64 = conn
        .query_row("SELECT sqlite_compileoption_used('ENABLE_MATH_FUNCTIONS')", [], |row| row.get(0))
        .map_err(|e| format!("cannot ask SQLite how it was compiled: {e}"))?;
    if with_math == 0 {
        return Err(NO_MATH.to_string());
    }
    Ok(VERSION)
}

/// What [`version`] says of a SQLite compiled without its mathematical functions.
pub const NO_MATH: &str = "this build compiled SQLite without its mathematical functions (`ceil`, `sqrt`, ...), \
     and the SQLite engine's verdicts are claims about a SQLite that has them: build sqleq in its repository, \
     whose .cargo/config.toml sets LIBSQLITE3_FLAGS, or with LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_MATH_FUNCTIONS";

/// An in-memory database with the settings of the module's "The settings".
fn connect() -> Result<Connection, String> {
    let flags =
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_in_memory_with_flags(flags).map_err(|e| format!("cannot open SQLite: {e}"))?;
    for (setting, value) in SETTINGS.iter().chain(OWN_SETTINGS) {
        conn.set_db_config(*setting, *value).map_err(|e| format!("cannot set {setting:?}: {e}"))?;
    }
    for (name, value) in PRAGMAS {
        // A `PRAGMA` may answer with a row, which is of no interest here.
        let mut stmt = conn.prepare(&format!("PRAGMA {name} = {value}")).map_err(|e| format!("cannot set {name}: {e}"))?;
        let mut rows = stmt.raw_query();
        while rows.next().map_err(|e| format!("cannot set {name}: {e}"))?.is_some() {}
    }
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, LONGEST_VALUE).map_err(|e| e.to_string())?;
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).map_err(|e| e.to_string())?;
    Ok(conn)
}

impl Session {
    /// The engine, or why this build has not got it: see [`version`].
    pub fn open() -> Result<Session, String> {
        version()?;
        let aside = connect()?;
        aside.execute_batch("CREATE TABLE stored (x NUMERIC)").map_err(|e| format!("cannot open SQLite: {e}"))?;
        Ok(Session { aside: Arc::new(Mutex::new(aside)) })
    }

    /// Whether SQLite stores `text` as a string in a `DATE` or a `DATETIME` column, which have
    /// `NUMERIC` affinity: a string that reads as a number is stored as the number.
    fn as_text(&self, text: &str) -> bool {
        let aside = self.aside.lock().unwrap_or_else(|e| e.into_inner());
        let stored = aside
            .execute("DELETE FROM stored", [])
            .and_then(|_| aside.execute("INSERT INTO stored VALUES (?1)", [text]))
            .and_then(|_| aside.query_row("SELECT typeof(x) FROM stored", [], |r| r.get::<_, String>(0)));
        stored.is_ok_and(|class| class == "text")
    }
}

/// A user function's error, with a message of this engine's.
fn refused(why: String) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(why.into())
}

/// Replace, on `conn`, each date and time function by one that refuses to read the clock or the
/// time zone and is SQLite's own in everything else.
///
/// SQLite reads the clock where a time value is the string `now`, or `subsec` or `subsecond`
/// (a modifier anywhere else), and where a function is given no time value at all; it reads the
/// machine's time zone for the modifiers `localtime` and `utc`. Those are values, which a
/// statement can compute (`'n' || 'ow'`), so no reading of its text finds them all. A function
/// registered on a connection is called in place of SQLite's own of that name, so the replacement
/// sees the values: it raises an error for those, and for a call with no time value, and otherwise
/// asks SQLite's own function, on the session's other connection, with the same arguments, each
/// in the class it came in.
fn hold_the_clock(conn: &Connection, aside: &Arc<Mutex<Connection>>) -> rusqlite::Result<()> {
    for (name, first, count) in DATE_FUNCS {
        let aside = Arc::clone(aside);
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        conn.create_scalar_function(*name, -1, flags, move |ctx| {
            let args: Vec<Stored> = (0..ctx.len()).map(|i| Cell::of(ctx.get_raw(i)).stored()).collect();
            if args.len() <= *first {
                return Err(refused(format!("clock: `{name}` with no time value reads the clock")));
            }
            for (place, arg) in args.iter().enumerate() {
                let text = match arg {
                    Stored::Text(t) => t.clone(),
                    Stored::Blob(b) => String::from_utf8_lossy(b).into_owned(),
                    _ => continue,
                };
                let word = clock_word(&text);
                if CLOCK_WORDS.contains(&word.as_str()) || reads_the_clock(&word, place, *first, *count) {
                    return Err(refused(format!(
                        "clock: `{name}` given '{word}' reads the clock or the machine's time zone"
                    )));
                }
            }
            let places: Vec<String> = (1..=args.len()).map(|i| format!("?{i}")).collect();
            let aside = aside.lock().unwrap_or_else(|e| e.into_inner());
            let mut stmt = aside.prepare(&format!("SELECT {name}({})", places.join(", ")))?;
            stmt.query_row(rusqlite::params_from_iter(args.iter()), |row| row.get::<_, Stored>(0))
        })?;
    }
    Ok(())
}

/// A pair's database, and what holds its statements to what they were read as.
struct Db {
    conn: Connection,
    gate: Arc<Mutex<Gate>>,
    /// When the statement that is running is interrupted.
    deadline: Arc<Mutex<Option<Instant>>>,
    /// The statements of the pair run so far.
    runs: usize,
    /// What the pair is run at: a further round gives a statement less than [`STATEMENT_WAIT`]
    /// ([`Config::statement_limit`]).
    cfg: Config,
}

impl Db {
    fn open(s: &Session, cfg: Config) -> Result<Db, String> {
        let mut conn = connect()?;
        hold_the_clock(&conn, &s.aside).map_err(|e| format!("cannot open SQLite: {e}"))?;
        let gate = Arc::new(Mutex::new(Gate { mode: Mode::Own, tables: BTreeSet::new(), denied: None }));
        let deadline: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let judge = Arc::clone(&gate);
        conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            let mut gate = judge.lock().unwrap_or_else(|e| e.into_inner());
            match gate.judge(&ctx) {
                None => Authorization::Allow,
                Some(denied) => {
                    gate.denied.get_or_insert(denied);
                    Authorization::Deny
                }
            }
        }))
        .map_err(|e| format!("cannot open SQLite: {e}"))?;
        let until = Arc::clone(&deadline);
        conn.progress_handler(
            4096,
            Some(move || until.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| Instant::now() >= t)),
        )
        .map_err(|e| format!("cannot open SQLite: {e}"))?;
        Ok(Db { conn, gate, deadline, runs: 0, cfg })
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run `f` with the authorizer in `mode` and the clock running against [`STATEMENT_WAIT`],
    /// and say what the authorizer turned away, if it did.
    fn held<T>(&mut self, mode: Mode, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, Raised> {
        {
            let mut gate = self.gate();
            gate.mode = mode;
            gate.denied = None;
        }
        let wait = self.cfg.statement_limit().unwrap_or(STATEMENT_WAIT);
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + wait);
        let out = f(&self.conn);
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let denied = {
            let mut gate = self.gate();
            gate.mode = Mode::Own;
            gate.denied.take()
        };
        self.runs += 1;
        out.map_err(|e| {
            let mut r = raised(e);
            if let Some(denied) = denied {
                r.end = End::Denied(denied);
            }
            r
        })
    }

    /// One of the engine's own statements, which returns no row.
    fn own(&mut self, sql: &str) -> Result<(), Raised> {
        self.conn.execute_batch(sql).map_err(raised)
    }

    /// The rows of one of the engine's own queries.
    fn rows(&self, sql: &str, params: &[Stored]) -> Result<Vec<Row>, Raised> {
        read(&self.conn, sql, params).map_err(raised)
    }

    /// Whether SQLite takes `sql` as one statement a side may be: compiled, and not run. `Ok`
    /// with the number of columns it returns.
    fn takes(&mut self, sql: &str) -> Result<usize, Raised> {
        self.held(Mode::Side, |conn| conn.prepare(sql).map(|stmt| stmt.column_count()))
    }

    /// The rows a side returns, in the order it returns them.
    fn side(&mut self, sql: &str) -> Result<Vec<Row>, Raised> {
        let got = self.held(Mode::Side, |conn| read(conn, sql, &[]))?;
        if got.len() > MOST_ROWS {
            return Err(Raised { msg: format!("more than {MOST_ROWS} rows"), end: End::TooMany });
        }
        Ok(got)
    }

    /// Whether SQLite reads every scan the statement leaves unordered backwards.
    fn backwards(&mut self, on: bool) -> Result<(), Raised> {
        self.conn.set_db_config(DbConfig::SQLITE_DBCONFIG_REVERSE_SCANORDER, on).map(|_| ()).map_err(raised)
    }
}

/// The rows of `sql` on `conn`, up to one more than [`MOST_ROWS`].
fn read(conn: &Connection, sql: &str, params: &[Stored]) -> rusqlite::Result<Vec<Row>> {
    let mut stmt = conn.prepare(sql)?;
    let width = stmt.column_count();
    let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push((0..width).map(|i| row.get_ref(i).map(Cell::of)).collect::<rusqlite::Result<Row>>()?);
        if out.len() > MOST_ROWS {
            break;
        }
    }
    Ok(out)
}

/// A column as SQLite holds it.
#[derive(Clone, Debug)]
struct Col {
    /// As declared.
    name: String,
    kind: Kind,
}

/// A table as SQLite holds it, with the model [`limits`] and the generator read.
#[derive(Clone, Debug)]
struct Loaded {
    /// As declared.
    name: String,
    cols: Vec<Col>,
    model: Table,
    /// The tables its foreign keys refer to, lower-cased.
    parents: BTreeSet<String>,
    /// Its foreign keys, column by column.
    references: Vec<Reference>,
    /// The columns of its `PRIMARY KEY`, in the key's order: what a foreign key that names no
    /// column of it refers to.
    key: Vec<usize>,
}

/// A foreign key as SQLite lists it: the table it refers to, lower-cased, and each of its
/// columns with the column referred to, or with none where the key names the table alone.
#[derive(Clone, Debug)]
struct Reference {
    id: i64,
    parent: String,
    columns: Vec<(String, Option<String>)>,
}

fn text_of(cell: &Cell) -> String {
    match cell {
        Cell::Text(t) => String::from_utf8_lossy(t).into_owned(),
        Cell::Int(i) => i.to_string(),
        _ => String::new(),
    }
}

fn int_of(cell: &Cell) -> i64 {
    match cell {
        Cell::Int(i) => *i,
        _ => 0,
    }
}

/// The pair's tables, read back from SQLite: `Err` with the verdict where one cannot be loaded
/// with typed rows.
///
/// A column is `NOT NULL` where SQLite holds it so: where the DDL says it, in the key of a
/// `WITHOUT ROWID` table, and where it is the `rowid` itself (the one `INTEGER PRIMARY KEY` column
/// of a table with a `rowid`, for which SQLite makes no index). Any other `PRIMARY KEY` column
/// holds NULL, as many times as rows have one. A key is a unique index over columns, whole and
/// not partial, or the `rowid`.
fn catalog(db: &Db) -> Result<Vec<Loaded>, Verdict> {
    let failed = |e: Raised| Verdict::Error(format!("catalog: {}", e.msg));
    let refuse = |why: String| Verdict::NotComparable(why);
    let others = db
        .rows("SELECT type, name FROM sqlite_schema WHERE type NOT IN ('table', 'index')", &[])
        .map_err(failed)?;
    if let Some(other) = others.first() {
        return Err(refuse(format!("a {} (`{}`): the SQLite engine loads tables", text_of(&other[0]), text_of(&other[1]))));
    }
    let listed = db
        .rows(
            "SELECT name, wr FROM pragma_table_list WHERE schema = 'main' AND type = 'table' \
             AND lower(substr(name, 1, 7)) <> 'sqlite_' ORDER BY name",
            &[],
        )
        .map_err(failed)?;
    let mut out: Vec<Loaded> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for entry in &listed {
        let name = text_of(&entry[0]);
        let without_rowid = int_of(&entry[1]) != 0;
        if !names.insert(name.to_lowercase()) {
            return Err(refuse(format!("the table `{name}`: two tables whose names differ by case alone")));
        }
        let table = [Stored::Text(name.clone())];
        let columns = db
            .rows("SELECT name, type, \"notnull\", pk, hidden FROM pragma_table_xinfo(?1) ORDER BY cid", &table)
            .map_err(failed)?;
        let indexes = db
            .rows("SELECT name, \"unique\", origin, partial FROM pragma_index_list(?1) ORDER BY seq", &table)
            .map_err(failed)?;
        let in_key = columns.iter().filter(|c| int_of(&c[3]) > 0).count();
        let key_index = indexes.iter().any(|i| text_of(&i[2]) == "pk");
        // The one `INTEGER PRIMARY KEY` column of a table with a rowid is the rowid, and has no index.
        let rowid = !without_rowid && in_key == 1 && !key_index;
        let mut cols = Vec::new();
        let mut model = Table::default();
        for c in &columns {
            let (column, declared) = (text_of(&c[0]), text_of(&c[1]));
            if int_of(&c[4]) != 0 {
                return Err(refuse(format!("the column `{name}.{column}` is generated or hidden: the SQLite engine loads none")));
            }
            let Some(kind) = kind_of(&declared) else {
                let declared = if declared.trim().is_empty() { "no type".to_string() } else { format!("`{declared}`") };
                return Err(refuse(format!(
                    "typed rows: the column `{name}.{column}` is declared {declared}, and the SQLite engine draws \
                     integers, floats, strings and dates"
                )));
            };
            let key = int_of(&c[3]) > 0;
            let notnull = int_of(&c[2]) != 0 || (key && (rowid || without_rowid));
            let lower = column.to_lowercase();
            if model.cols.iter().any(|m| m.name == lower) {
                return Err(refuse(format!("the column `{name}.{column}`: two columns whose names differ by case alone")));
            }
            if key && rowid {
                model.keys.push(vec![lower.clone()]);
            }
            model.cols.push(Column { name: lower, vt: kind.vt(), notnull, array: false, sequenced: false });
            cols.push(Col { name: column, kind });
        }
        for index in &indexes {
            if int_of(&index[1]) == 0 || int_of(&index[3]) != 0 {
                continue;
            }
            let parts = db
                .rows(
                    "SELECT cid, coll FROM pragma_index_xinfo(?1) WHERE key = 1 ORDER BY seqno",
                    &[Stored::Text(text_of(&index[0]))],
                )
                .map_err(failed)?;
            if let Some(odd) = parts.iter().find(|p| !text_of(&p[1]).eq_ignore_ascii_case("BINARY")) {
                return Err(refuse(format!("collation: an index of `{name}` compares under {}", text_of(&odd[1]))));
            }
            // A part that is the rowid (-1) or an expression (-2) is no column.
            let key: Option<Vec<String>> = parts
                .iter()
                .map(|p| usize::try_from(int_of(&p[0])).ok().and_then(|cid| model.cols.get(cid)).map(|c| c.name.clone()))
                .collect();
            if let Some(key) = key.filter(|k| !k.is_empty()) {
                if !model.keys.contains(&key) {
                    model.keys.push(key);
                }
            }
        }
        let listed = db
            .rows("SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq", &table)
            .map_err(failed)?;
        let mut references: Vec<Reference> = Vec::new();
        for part in &listed {
            let column = (text_of(&part[2]), matches!(part[3], Cell::Text(_)).then(|| text_of(&part[3])));
            match references.last_mut() {
                Some(last) if last.id == int_of(&part[0]) => last.columns.push(column),
                _ => references.push(Reference {
                    id: int_of(&part[0]),
                    parent: text_of(&part[1]).to_lowercase(),
                    columns: vec![column],
                }),
            }
        }
        let parents = references.iter().map(|r| r.parent.clone()).collect();
        let mut key: Vec<(i64, usize)> =
            columns.iter().enumerate().filter(|(_, c)| int_of(&c[3]) > 0).map(|(i, c)| (int_of(&c[3]), i)).collect();
        key.sort();
        let key = key.into_iter().map(|(_, i)| i).collect();
        out.push(Loaded { name, cols, model, parents, references, key });
    }
    Ok(parents_first(out))
}

/// Each table's foreign keys by the place of their tables and columns in `tables`, for
/// [`constraints::refer`]. One that names a table or a column that is not there, or as many
/// columns as its parent's key has not, is left out: SQLite takes no row of such a table.
fn foreign_keys(tables: &[Loaded]) -> Vec<Vec<Fk>> {
    let place = |t: &Loaded, name: &str| t.model.cols.iter().position(|c| c.name == name.to_lowercase());
    let key = |t: &Loaded, r: &Reference| {
        let parent = tables.iter().position(|p| p.name.to_lowercase() == r.parent)?;
        let cols: Option<Vec<usize>> = r.columns.iter().map(|(c, _)| place(t, c)).collect();
        let to: Option<Vec<usize>> = if r.columns.iter().all(|(_, to)| to.is_none()) {
            Some(tables[parent].key.clone()).filter(|key| key.len() == r.columns.len())
        } else {
            r.columns.iter().map(|(_, to)| place(&tables[parent], to.as_deref()?)).collect()
        };
        Some(Fk { cols: cols?, parent, to: to? })
    };
    tables.iter().map(|t| t.references.iter().filter_map(|r| key(t, r)).collect()).collect()
}

/// The tables with each one after those its foreign keys refer to, where that is an order; a
/// table in a cycle of references comes where it stood.
fn parents_first(mut tables: Vec<Loaded>) -> Vec<Loaded> {
    let mut out: Vec<Loaded> = Vec::with_capacity(tables.len());
    while !tables.is_empty() {
        let placed: BTreeSet<String> = out.iter().map(|t| t.name.to_lowercase()).collect();
        let waiting: BTreeSet<String> = tables.iter().map(|t| t.name.to_lowercase()).collect();
        let ready = tables.iter().position(|t| {
            t.parents.iter().all(|p| placed.contains(p) || !waiting.contains(p) || *p == t.name.to_lowercase())
        });
        out.push(tables.remove(ready.unwrap_or(0)));
    }
    out
}

fn lower_name(n: &ObjectName) -> String {
    n.0.last()
        .and_then(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
            _ => None,
        })
        .unwrap_or_default()
}

/// A side of the pair, as read.
#[derive(Debug)]
struct Side {
    stmt: Statement,
    /// The statement's text without the `;` that ends it: what SQLite is handed.
    body: String,
    /// Whether it names a `rowid` ([`ROWID_NAMES`]), in any quotes.
    rowid: Option<String>,
    /// Its own `LIMIT`, where it ends in one and in nothing else: see [`tiebreaks`].
    cut: Option<TopCut>,
}

/// The `LIMIT <n>` a side ends in, `n` a whole number written out, with no `OFFSET`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TopCut {
    /// The byte of the side's text its `LIMIT` starts at.
    at: usize,
    /// Whether the statement's own `ORDER BY` stands before it.
    ordered: bool,
}

/// The significant tokens of a statement, and why it is not run where they say so: a parameter,
/// which this engine binds none of and SQLite would read as NULL, and a collation.
fn read_tokens(sql: &str) -> Result<Vec<Tok>, String> {
    let toks: Vec<Tok> =
        lex_as_sqlite(sql).map_err(|e| format!("lex: {e}"))?.into_iter().filter(|t| !t.is_blank()).collect();
    for t in &toks {
        match &t.token {
            Token::Placeholder(p) => return Err(format!("parameters: `{p}`, and the SQLite engine binds none")),
            Token::Colon | Token::AtSign => {
                return Err("parameters: `:name` or `@name`, and the SQLite engine binds none".to_string())
            }
            Token::Word(w) if w.quote_style.is_none() => {
                if w.value.starts_with(['@', ':', '$', '?']) {
                    return Err(format!("parameters: `{}`, and the SQLite engine binds none", w.value));
                }
                if w.value.eq_ignore_ascii_case("collate") {
                    return Err("collation: the statement names one (`COLLATE`)".to_string());
                }
            }
            _ => {}
        }
    }
    Ok(toks)
}

/// The arguments of a call that are plain expressions.
fn arguments(f: &Function) -> Vec<&Expr> {
    match &f.args {
        FunctionArguments::List(list) => list
            .args
            .iter()
            .filter_map(|arg| match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A side, if it is one `SELECT` this engine may run: see the module's "Only what is read is
/// run". `Err` with the verdict otherwise.
///
/// What is refused here is what the text shows plainly, for a verdict that says why: a statement
/// that is no query, a table that is a function's result or is named with its database, and a
/// date or time function written with the clock for an argument. The functions a side calls are
/// SQLite's to name, when it compiles the side (`Gate`).
fn read_query(sql: &str) -> Result<Side, Verdict> {
    let refuse = |why: &str| Verdict::NotComparable(why.to_string());
    let toks = read_tokens(sql).map_err(Verdict::NotComparable)?;
    let mut last = toks.len();
    while last > 0 && matches!(toks[last - 1].token, Token::SemiColon) {
        last -= 1;
    }
    let body = match toks.get(last) {
        Some(semicolon) => sql[..semicolon.start].trim().to_string(),
        None => sql.trim().to_string(),
    };
    let word = |t: &Tok| match &t.token {
        Token::Word(w) => Some(w.value.to_lowercase()),
        _ => None,
    };
    if matches!(toks.first().and_then(word).as_deref(), Some("explain")) {
        return Err(refuse("explain"));
    }
    for t in &toks {
        if let Token::Word(w) = &t.token {
            let name = w.value.to_ascii_lowercase();
            if w.quote_style.is_none() && CLOCK_FUNCS.contains(&name.as_str()) {
                return Err(Denied::Clock(name).verdict());
            }
        }
    }
    let rowid = toks.iter().filter_map(word).find(|w| ROWID_NAMES.contains(&w.as_str()));
    let mut parser = Parser::new(&SQLiteDialect {}).with_tokens_with_locations(toks.iter().map(Tok::with_span).collect());
    let mut stmts =
        crate::parse::to_the_end(&mut parser).map_err(|e| Verdict::NotComparable(format!("parse: {e}")))?;
    // Before anything walks the tree: a long chain of one operator parses, by a loop, into a
    // tree deeper than the stack a walk of it has.
    crate::depth::check(&mut stmts).map_err(|e| Verdict::NotComparable(e.to_string()))?;
    if stmts.len() != 1 {
        return Err(Verdict::NotComparable(format!("a side is {} statements, not one", stmts.len())));
    }
    let stmt = stmts.remove(0);
    let Statement::Query(q) = &stmt else {
        return Err(refuse("not a query: the SQLite engine compares SELECT statements"));
    };
    #[derive(Default)]
    struct Shape {
        why: Option<Verdict>,
    }
    fn arms_are_queries(body: &SetExpr) -> bool {
        let mut todo = vec![body];
        while let Some(b) = todo.pop() {
            match b {
                SetExpr::Select(_) | SetExpr::Query(_) | SetExpr::Values(_) => {}
                SetExpr::SetOperation { left, right, .. } => todo.extend([&**left, &**right]),
                _ => return false,
            }
        }
        true
    }
    impl Visitor for Shape {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            if !arms_are_queries(&q.body) {
                self.why = Some(Verdict::NotComparable(
                    "not a query: the SQLite engine compares SELECT statements".to_string(),
                ));
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<()> {
            if !matches!(
                t,
                TableFactor::Table { args: None, .. } | TableFactor::Derived { .. } | TableFactor::NestedJoin { .. }
            ) {
                self.why = Some(Verdict::NotComparable(
                    "a table that is a function's result, not one of the pair's".to_string(),
                ));
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            let Expr::Function(f) = e else { return ControlFlow::Continue(()) };
            let name = lower_name(&f.name);
            let Some((_, first, count)) = DATE_FUNCS.iter().find(|(d, ..)| *d == name) else {
                return ControlFlow::Continue(());
            };
            let args = arguments(f);
            if args.len() <= *first {
                self.why = Some(Denied::Clock(format!("{name}()")).verdict());
            }
            for (place, arg) in args.into_iter().enumerate() {
                // In double quotes too: `"now"` is the string where no column is called so.
                let text = match arg {
                    Expr::Value(v) => match &v.value {
                        Value::SingleQuotedString(s) => Some(s),
                        _ => None,
                    },
                    Expr::Identifier(id) if id.quote_style == Some('"') => Some(&id.value),
                    _ => None,
                };
                let word = text.map(|t| clock_word(t)).unwrap_or_default();
                if reads_the_clock(&word, place, *first, *count) {
                    self.why = Some(Denied::Clock(format!("{name}('{word}')")).verdict());
                } else if CLOCK_WORDS.contains(&word.as_str()) {
                    self.why = Some(Verdict::NotComparable(format!(
                        "session: `{name}` with '{word}' reads the machine's time zone"
                    )));
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut shape = Shape::default();
    let _ = q.visit(&mut shape);
    if let Some(why) = shape.why {
        return Err(why);
    }
    let mut qualified = false;
    let _ = visit_relations(&stmt, |name: &ObjectName| {
        qualified |= name.0.len() != 1;
        ControlFlow::<()>::Continue(())
    });
    if qualified {
        return Err(refuse("a table named with its database, which is not the pair's"));
    }
    let cut = top_cut(q, &toks[..last]);
    Ok(Side { stmt, body, rowid, cut })
}

/// Where `q`, a side whose tokens are `toks`, ends in its own `LIMIT <n>`: the parser read a
/// count and no offset, and the text ends in the word and one whole number.
fn top_cut(q: &Query, toks: &[Tok]) -> Option<TopCut> {
    let counted = match &q.limit_clause {
        Some(sqlparser::ast::LimitClause::LimitOffset { limit: Some(limit), offset: None, limit_by }) => {
            limit_by.is_empty() && matches!(limit, Expr::Value(v) if matches!(v.value, Value::Number(..)))
        }
        _ => false,
    };
    let ordered = match q.order_by.as_ref().map(|o| &o.kind) {
        None => false,
        Some(OrderByKind::Expressions(keys)) if !keys.is_empty() => true,
        Some(_) => return None,
    };
    let [.., word, count] = toks else { return None };
    let is_limit = matches!(&word.token, Token::Word(w) if w.quote_style.is_none() && w.value.eq_ignore_ascii_case("limit"));
    let is_count = matches!(&count.token, Token::Number(n, _) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    (counted && q.fetch.is_none() && is_limit && is_count).then_some(TopCut { at: word.start, ordered })
}

/// The DDL as the statements this engine may run: see the module's "Only what is read is run".
/// `Err` with the verdict otherwise.
///
/// A statement is read by its first words and no further: what a `CREATE TABLE` declares is
/// SQLite's to read, and what it does is the authorizer's to allow (`Gate`). Three things are
/// refused on the text: a name with a `.` in it, which is another database's, a `CREATE TABLE …
/// AS SELECT`, whose columns have no declared type, and a collation.
fn read_ddl(ddl: &str) -> Result<Vec<String>, Verdict> {
    let refuse = |why: String| Verdict::NotComparable(format!("ddl: {why}"));
    let pieces = split_statements_sqlite(ddl).map_err(&refuse)?;
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let toks = read_tokens(piece).map_err(&refuse)?;
        let words: Vec<String> = toks
            .iter()
            .map_while(|t| match &t.token {
                Token::Word(w) if w.quote_style.is_none() => Some(w.value.to_ascii_lowercase()),
                _ => None,
            })
            .take(3)
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let creates_table = matches!(words.as_slice(), ["create", "table", ..]);
        let ok = creates_table
            || matches!(
                words.as_slice(),
                ["create", "index", ..] | ["create", "unique", "index"] | ["drop", "table", ..] | ["drop", "index", ..]
            );
        if !ok {
            let head: String = piece.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
            return Err(refuse(format!(
                "`{head} …`: only CREATE TABLE, CREATE INDEX, DROP TABLE and DROP INDEX are run"
            )));
        }
        let mut depth = 0usize;
        for t in &toks {
            match &t.token {
                Token::Period => {
                    return Err(refuse("a name with a `.` in it: every name is of the pair's own database".to_string()))
                }
                Token::LParen => depth += 1,
                Token::RParen => depth = depth.saturating_sub(1),
                Token::Word(w)
                    if creates_table && depth == 0 && w.quote_style.is_none() && w.value.eq_ignore_ascii_case("select") =>
                {
                    return Err(refuse("CREATE TABLE … AS SELECT, whose columns declare no type".to_string()))
                }
                _ => {}
            }
        }
        out.push(piece.to_string());
    }
    Ok(out)
}

/// The DDL as the parser reads it, for the values its `CHECK`s hold a column to
/// ([`literal_pool`]) and nothing else: a statement the parser does not read gives none, and
/// SQLite runs the text as the pair wrote it either way.
fn parsed_ddl(statements: &[String]) -> Vec<Statement> {
    let read = |text: &String| {
        let mut parsed = crate::parse::sql(&SQLiteDialect {}, text).ok()?;
        crate::depth::check(&mut parsed).ok()?;
        Some(parsed)
    };
    statements.iter().filter_map(read).flatten().collect()
}

/// `e` without the parentheses around it.
fn unwrapped(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(inner) => unwrapped(inner),
        e => e,
    }
}

/// Whether `e` is a call of an aggregate function: one of [`AGGREGATES`] with no `OVER`, and for
/// `min` and `max` with one argument, which are scalar functions of two or more.
fn is_aggregate(e: &Expr) -> bool {
    let Expr::Function(f) = e else { return false };
    let name = lower_name(&f.name);
    if f.over.is_some() || f.name.0.len() != 1 || !AGGREGATES.contains(&name.as_str()) {
        return false;
    }
    let counted = match &f.args {
        FunctionArguments::List(list) => list.args.len(),
        _ => 0,
    };
    !matches!(name.as_str(), "min" | "max") || counted == 1
}

/// The `SELECT`s whose rows are the statement's own: its body, through parentheses and the
/// branches of a `UNION ALL`. By address, which is what a visitor sees.
fn top_selects(body: &SetExpr, out: &mut HashSet<usize>) {
    match body {
        SetExpr::Select(sel) => {
            out.insert(&**sel as *const Select as usize);
        }
        SetExpr::Query(q) => top_selects(&q.body, out),
        SetExpr::SetOperation { op: SetOperator::Union, set_quantifier: SetQuantifier::All, left, right } => {
            top_selects(left, out);
            top_selects(right, out);
        }
        _ => {}
    }
}

/// What the aggregates of [`ARBITRARY_AGGREGATES`] leave determined in `q`'s result.
///
/// `GROUP_CONCAT` joins the values of a group in the order SQLite met them. One whose own `ORDER
/// BY` lists every expression it joins is determined: rows that tie there join the same text.
/// Any other call leaves a value open. Read by the statement's own select list alone, with no
/// `DISTINCT` there and no `HAVING`, the open value is one cell of a row that is there whatever
/// it holds: [`Choice::Cardinality`]. Read anywhere else it can decide which rows there are:
/// [`Choice::Unbounded`].
fn arbitrary_aggregates(q: &Query) -> Choice {
    fn open(f: &Function) -> bool {
        if !ARBITRARY_AGGREGATES.contains(&lower_name(&f.name).as_str()) {
            return false;
        }
        let FunctionArguments::List(list) = &f.args else { return true };
        let ordered: Vec<String> = list
            .clauses
            .iter()
            .flat_map(|c| match c {
                FunctionArgumentClause::OrderBy(keys) => keys.iter().map(|k| k.expr.to_string()).collect(),
                _ => Vec::new(),
            })
            .collect();
        // A separator is the same for every row, whatever order they come in.
        !list.args.iter().all(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => {
                matches!(unwrapped(e), Expr::Value(_)) || ordered.contains(&e.to_string())
            }
            _ => false,
        })
    }
    /// The open calls, all of them and those in no subquery of what is visited.
    #[derive(Default)]
    struct Count {
        all: usize,
        own: usize,
        subqueries: usize,
    }
    impl Visitor for Count {
        type Break = ();
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            self.subqueries += 1;
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            self.subqueries -= 1;
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            if matches!(e, Expr::Function(f) if open(f)) {
                self.all += 1;
                if self.subqueries == 0 {
                    self.own += 1;
                }
            }
            ControlFlow::Continue(())
        }
    }
    let mut all = Count::default();
    let _ = q.visit(&mut all);
    if all.all == 0 {
        return Choice::Determined;
    }
    let mut listed = Count::default();
    if let SetExpr::Select(sel) = &*q.body {
        if sel.distinct.is_none() && sel.having.is_none() {
            for item in &sel.projection {
                if let SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } = item {
                    let _ = e.visit(&mut listed);
                }
            }
        }
    }
    if listed.own == all.all {
        Choice::Cardinality
    } else {
        Choice::Unbounded
    }
}


/// A column's name as its parts, lower-cased: `None` for anything else.
fn path(e: &Expr) -> Option<Vec<String>> {
    match unwrapped(e) {
        Expr::Identifier(id) => Some(vec![id.value.to_lowercase()]),
        Expr::CompoundIdentifier(ids) => Some(ids.iter().map(|i| i.value.to_lowercase()).collect()),
        _ => None,
    }
}

/// What the `FROM` of a query level names.
#[derive(Default)]
struct Level {
    /// The names a column of it may be qualified with.
    names: BTreeSet<String>,
    /// The columns of those of its entries that are tables of the pair.
    columns: BTreeSet<String>,
    /// Whether an entry's columns are not known here: a subquery's, a `WITH` query's.
    open: bool,
}

impl Level {
    fn of_select(sel: &Select, schema: &Schema, ctes: &HashSet<String>) -> Level {
        let mut level = Level::default();
        for from in &sel.from {
            level.factor(&from.relation, schema, ctes);
            for join in &from.joins {
                level.factor(&join.relation, schema, ctes);
            }
        }
        level
    }

    /// The level of a query's body: of its one `SELECT`. Of a set operation, whose branches each
    /// look a name up in their own tables, the names of all of them and no column.
    fn of_query(q: &Query, schema: &Schema, ctes: &HashSet<String>) -> Level {
        let mut level = Level::default();
        let mut selects = 0usize;
        let mut arms = vec![&*q.body];
        while let Some(arm) = arms.pop() {
            match arm {
                SetExpr::Select(sel) => {
                    selects += 1;
                    let one = Level::of_select(sel, schema, ctes);
                    level.names.extend(one.names);
                    level.columns.extend(one.columns);
                    level.open |= one.open;
                }
                SetExpr::SetOperation { left, right, .. } => arms.extend([&**left, &**right]),
                _ => {}
            }
        }
        if selects != 1 {
            level.columns.clear();
            level.open = true;
        }
        level
    }

    fn factor(&mut self, t: &TableFactor, schema: &Schema, ctes: &HashSet<String>) {
        let called = |alias: &Option<sqlparser::ast::TableAlias>| alias.as_ref().map(|a| a.name.value.to_lowercase());
        match t {
            TableFactor::Table { name, alias, .. } => {
                let table = lower_name(name);
                let renamed = alias.as_ref().is_some_and(|a| !a.columns.is_empty());
                match schema.get(&table) {
                    Some(model) if !ctes.contains(&table) && !renamed => {
                        self.columns.extend(model.cols.iter().map(|c| c.name.clone()));
                    }
                    _ => self.open = true,
                }
                self.names.insert(called(alias).unwrap_or(table));
            }
            TableFactor::Derived { alias, .. } => {
                self.open = true;
                self.names.extend(called(alias));
            }
            TableFactor::NestedJoin { table_with_joins, alias } => {
                self.factor(&table_with_joins.relation, schema, ctes);
                for join in &table_with_joins.joins {
                    self.factor(&join.relation, schema, ctes);
                }
                self.names.extend(called(alias));
            }
            _ => self.open = true,
        }
    }

    /// Whether a column called `path` is one of this level's: `None` where that cannot be said.
    fn holds(&self, path: &[String]) -> Option<bool> {
        match path {
            [] => Some(false),
            [column] if self.columns.contains(column) => Some(true),
            [_] => (!self.open).then_some(false),
            [.., table, _] => Some(self.names.contains(table)),
        }
    }
}

/// What some expressions of a query level read outside every aggregate of that level, and the
/// level's aggregates among them.
struct Bare<'s> {
    schema: &'s Schema,
    ctes: &'s HashSet<String>,
    /// The levels of the subqueries the walk is inside, the outermost first.
    scopes: Vec<Level>,
    in_aggregate: usize,
    /// The columns named outside the level's aggregates, but for those a subquery's own tables
    /// answer to.
    named: Vec<Expr>,
    /// The level's aggregate calls.
    calls: Vec<Function>,
}

impl<'s> Bare<'s> {
    fn of<'e>(exprs: impl IntoIterator<Item = &'e Expr>, schema: &'s Schema, ctes: &'s HashSet<String>) -> Bare<'s> {
        let mut bare = Bare { schema, ctes, scopes: Vec::new(), in_aggregate: 0, named: Vec::new(), calls: Vec::new() };
        for e in exprs {
            let _ = e.visit(&mut bare);
        }
        bare
    }
}

impl Visitor for Bare<'_> {
    type Break = ();
    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
        self.scopes.push(Level::of_query(q, self.schema, self.ctes));
        ControlFlow::Continue(())
    }
    fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
        self.scopes.pop();
        ControlFlow::Continue(())
    }
    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if self.scopes.is_empty() && is_aggregate(e) {
            if let (0, Expr::Function(f)) = (self.in_aggregate, e) {
                self.calls.push(f.clone());
            }
            self.in_aggregate += 1;
        } else if self.in_aggregate == 0 && matches!(e, Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
            // SQLite looks a name up in the innermost query first. One a subquery's tables hold
            // is the subquery's; one they may hold is taken for this level's, which errs toward
            // a column read here.
            let p = path(e).unwrap_or_default();
            let inner = self.scopes.iter().rev().map(|scope| scope.holds(&p)).find(|held| *held != Some(false));
            if inner != Some(Some(true)) {
                self.named.push(e.clone());
            }
        }
        ControlFlow::Continue(())
    }
    fn post_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if self.scopes.is_empty() && is_aggregate(e) {
            self.in_aggregate -= 1;
        }
        ControlFlow::Continue(())
    }
}

/// What the columns one grouped `SELECT` reads outside its aggregates leave open: see
/// [`bare_columns`]. `order` is the `ORDER BY` of the query `sel` is the whole body of, `top`
/// whether its rows are the statement's own, and `nested` whether a query encloses it.
fn bare_level(
    sel: &Select,
    order: &[&Expr],
    top: bool,
    nested: bool,
    schema: &Schema,
    ctes: &HashSet<String>,
) -> Choice {
    let items: Vec<&Expr> = sel
        .projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
            _ => None,
        })
        .collect();
    let everything = items.len() != sel.projection.len();
    let keys: &[Expr] = match &sel.group_by {
        GroupByExpr::Expressions(keys, _) => keys,
        GroupByExpr::All(_) => &[],
    };
    let listed = Bare::of(items.iter().copied(), schema, ctes);
    let having = Bare::of(&sel.having, schema, ctes);
    let sorted = Bare::of(order.iter().copied(), schema, ctes);
    let calls: Vec<&Function> = listed.calls.iter().chain(&having.calls).chain(&sorted.calls).collect();
    let level = Level::of_select(sel, schema, ctes);
    // An aggregate whose columns are all another query's is that query's aggregate, and makes a
    // grouped query of it, which no rule here reads.
    if nested {
        for call in &calls {
            let mut columns: Vec<Vec<String>> = Vec::new();
            for arg in arguments(call) {
                let _ = sqlparser::ast::visit_expressions(arg, |x: &Expr| {
                    if matches!(x, Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
                        columns.extend(path(x));
                    }
                    ControlFlow::<()>::Continue(())
                });
            }
            if !columns.is_empty() && columns.iter().all(|p| level.holds(p) == Some(false)) {
                return Choice::Unbounded;
            }
        }
    }
    if calls.is_empty() && sel.having.is_none() && keys.is_empty() {
        return Choice::Determined;
    }
    let aliases: BTreeMap<String, &Expr> = sel
        .projection
        .iter()
        .rev()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { expr, alias } => Some((alias.value.to_lowercase(), expr)),
            _ => None,
        })
        .collect();
    let names_column = |e: &Expr| matches!(unwrapped(e), Expr::Identifier(_) | Expr::CompoundIdentifier(_));
    // What a name stands for where it is an alias of the select list: SQLite reads a name in a
    // `GROUP BY` or a `HAVING` as a column where there is one, and as an alias where there is none.
    let alias_of = |e: &Expr| match unwrapped(e) {
        Expr::Identifier(id) => {
            let name = id.value.to_lowercase();
            let column = level.holds(std::slice::from_ref(&name)) != Some(false);
            aliases.get(&name).copied().filter(|_| !column)
        }
        _ => None,
    };
    // What two rows of a group agree on: what the level groups by, as a column, a place in the
    // select list or an alias.
    let mut seeds: Vec<&Expr> = Vec::new();
    for key in keys {
        match unwrapped(key) {
            Expr::Value(v) => {
                if let (Value::Number(n, _), false) = (&v.value, everything) {
                    let at = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1));
                    seeds.extend(at.and_then(|i| items.get(i)).copied());
                }
            }
            key => {
                seeds.push(key);
                seeds.extend(alias_of(key));
            }
        }
    }
    // And the rows SQLite may take the columns from, where the level has one `MIN` or `MAX`:
    // those that hold the least or the greatest value, so they agree on its argument as well.
    let extremes: Vec<&Function> =
        calls.iter().copied().filter(|f| matches!(lower_name(&f.name).as_str(), "min" | "max")).collect();
    let spelled: BTreeSet<String> = extremes.iter().map(|f| f.to_string()).collect();
    if let (1, Some(only)) = (spelled.len(), extremes.first()) {
        let plain = only.filter.is_none()
            && matches!(&only.args, FunctionArguments::List(l) if l.duplicate_treatment.is_none() && l.clauses.is_empty());
        if plain {
            seeds.extend(arguments(only));
        }
    }
    seeds.retain(|e| names_column(e));
    let agreed = limits::agreed(sel, schema, ctes, Equality::Affinity, &seeds);
    // Over one table a column is the table's however it is written.
    let one_table = matches!(sel.from.as_slice(), [only] if only.joins.is_empty()
        && matches!(only.relation, TableFactor::Table { .. } | TableFactor::Derived { .. }));
    let key_paths: Vec<Vec<String>> = seeds.iter().filter_map(|e| path(e)).collect();
    // Whether the rows of a group agree on what `e` names: a column the closure reaches, a key as
    // it is written, or no column of this level at all (an enclosing query's, the same for every
    // row here, or a string in double quotes).
    let settled = |e: &Expr| -> bool {
        if let Some(known) = agreed.as_ref().and_then(|a| a.on(e)) {
            return known;
        }
        let Some(p) = path(e) else { return true };
        key_paths.iter().any(|k| *k == p || (one_table && k.last() == p.last())) || level.holds(&p) == Some(false)
    };
    let open = |bare: &Bare| bare.named.iter().any(|e| !settled(e));
    let listed_open = (everything && !agreed.as_ref().is_some_and(|a| a.whole())) || open(&listed);
    let having_open = having.named.iter().any(|e| match alias_of(e) {
        Some(aliased) => open(&Bare::of([aliased], schema, ctes)),
        None => !settled(e),
    });
    // An `ORDER BY` reads a name as an alias first, and the select list has answered for it.
    let sorted_open = sorted.named.iter().any(|e| {
        let alias = matches!(e, Expr::Identifier(id) if aliases.contains_key(&id.value.to_lowercase()));
        !alias && !settled(e)
    });
    if having_open {
        Choice::Unbounded
    } else if listed_open || sorted_open {
        if top && sel.distinct.is_none() {
            Choice::Cardinality
        } else {
            Choice::Unbounded
        }
    } else {
        Choice::Determined
    }
}

/// What the columns `q` reads outside its `GROUP BY` leave determined in its result.
///
/// SQLite runs `SELECT a, b FROM t GROUP BY a`: `b` is the `b` of some row of the group, and
/// which one is the order SQLite read the rows in. Beside one `MIN` or `MAX` it is a row that
/// holds that least or greatest value, and still some row where several do. Such a column is
/// determined where every row it may come from holds the same value: where the rows of a group
/// agree on it. They agree on what the level groups by and on the argument of its one `MIN` or
/// `MAX`, and from those on whatever [`limits::agreed`] reaches (a table's other columns once a
/// key of it is among them, a column held equal to one of them); where that closure reads nothing
/// (an outer join, a subquery in the `FROM`) a column is determined only where it is written as
/// the level groups by it.
///
/// A column that is not: read by the statement's own select list or `ORDER BY`, with no
/// `DISTINCT`, it is a cell of a row that is there whatever it holds ([`Choice::Cardinality`]);
/// read by a `HAVING`, under a `DISTINCT` or below the top it can decide which rows there are
/// ([`Choice::Unbounded`]).
fn bare_columns(q: &Query, schema: &Schema, ctes: &HashSet<String>) -> Choice {
    struct Levels<'s> {
        schema: &'s Schema,
        ctes: &'s HashSet<String>,
        top: HashSet<usize>,
        depth: usize,
        choice: Choice,
    }
    impl Visitor for Levels<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            self.depth += 1;
            let order: Vec<&Expr> = match q.order_by.as_ref().map(|o| &o.kind) {
                Some(OrderByKind::Expressions(items)) => items.iter().map(|i| &i.expr).collect(),
                _ => Vec::new(),
            };
            let lone = matches!(&*q.body, SetExpr::Select(_));
            let mut arms = vec![&*q.body];
            while let Some(arm) = arms.pop() {
                match arm {
                    SetExpr::Select(sel) => {
                        let order: &[&Expr] = if lone { &order } else { &[] };
                        let top = self.top.contains(&(&**sel as *const Select as usize));
                        let found = bare_level(sel, order, top, self.depth > 1, self.schema, self.ctes);
                        self.choice = self.choice.max(found);
                    }
                    SetExpr::SetOperation { left, right, .. } => arms.extend([&**left, &**right]),
                    _ => {}
                }
            }
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            self.depth -= 1;
            ControlFlow::Continue(())
        }
    }
    let mut levels = Levels { schema, ctes, top: HashSet::new(), depth: 0, choice: Choice::Determined };
    top_selects(&q.body, &mut levels.top);
    let _ = q.visit(&mut levels);
    levels.choice
}

/// What the rules leave of a side's result to the order SQLite read its rows in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rests {
    /// Nothing: the result is the instance's.
    Nothing,
    /// Which rows it returns, and not how many.
    Rows,
    /// More than a trial can compare.
    All,
}

/// What `read`, a side as [`as_read`] gives it, rests on: by the cuts and the choices
/// [`limits`] reads under [`Equality::Affinity`], and SQLite's own ([`arbitrary_aggregates`],
/// [`bare_columns`]).
fn rests(read: &Statement, schema: &Schema) -> Rests {
    let stmts = std::slice::from_ref(read);
    let cuts = limits::cuts_parsed(stmts, schema, Equality::Affinity);
    let own = match read {
        Statement::Query(q) => arbitrary_aggregates(q).max(bare_columns(q, schema, &limits::cte_names(stmts))),
        _ => Choice::Unbounded,
    };
    let choice = limits::choices_parsed(stmts, schema, Equality::Affinity).max(own);
    // This engine binds no parameter, so every cut is a count that cuts.
    let open = |c: &limits::Cut| !c.total;
    if choice == Choice::Unbounded || cuts.iter().any(|c| !c.counted && open(c)) {
        Rests::All
    } else if choice == Choice::Cardinality || cuts.iter().any(open) {
        Rests::Rows
    } else {
        Rests::Nothing
    }
}

/// Whether every key of `keys`, the `ORDER BY` of the `SELECT` `sel`, is a column it returns:
/// written as an item of the select list is, by an item's alias, or by its place.
fn keys_are_returned(sel: &Select, keys: &[&Expr]) -> bool {
    let text = |e: &Expr| unwrapped(e).to_string().to_lowercase();
    keys.iter().all(|key| match unwrapped(key) {
        Expr::Value(v) if matches!(v.value, Value::Number(..)) => true,
        key => sel.projection.iter().any(|item| match item {
            SelectItem::UnnamedExpr(e) => text(e) == text(key),
            SelectItem::ExprWithAlias { expr, alias } => {
                text(expr) == text(key) || matches!(key, Expr::Identifier(id) if id.value.eq_ignore_ascii_case(&alias.value))
            }
            _ => false,
        }),
    })
}

/// The two statements that say, on an instance, whether a side's own `LIMIT` cut through rows
/// that tie: `side` with every column it returns added to its `ORDER BY`, ascending in one and
/// descending in the other. `None` for a side they do not say it of.
///
/// `ORDER BY k LIMIT n` returns the first `n` rows by `k`, and where rows tie on `k` across the
/// `n`th place, whichever of them SQLite read first. The rules read that off the text
/// ([`limits::Cut::total`]), for every instance at once, and `ORDER BY score DESC LIMIT 1` has
/// ties on some instance for nearly any `score`. On one instance it is a fact. The rows that tie
/// across the place are one group; the first statement takes those of it with the least columns
/// and the second those with the greatest, so where the two return the same rows, every row of
/// the group returns the same columns, and whichever rows SQLite takes of it the result is the
/// same. Where they differ, the side's result on that instance is SQLite's choice.
///
/// That is so where the rows `LIMIT` cuts, and what it sorts them by, are the instance's own:
/// - the side without its `LIMIT` leaves nothing to the order of the rows ([`rests`]);
/// - under `DISTINCT` every sort key is a returned column, since SQLite sorts the others by the
///   key of whichever of the rows that were one it kept;
/// - there is no `OFFSET`, under which rows that tie across both ends of the window pass this
///   test and are still a choice ([`TopCut`]).
///
/// A place in an `ORDER BY` is the column of that number to SQLite, in a compound `SELECT` too.
fn tiebreaks(side: &Side, width: usize, schema: &Schema) -> Option<[String; 2]> {
    let cut = side.cut?;
    let Statement::Query(q) = &side.stmt else { return None };
    if let SetExpr::Select(sel) = &*q.body {
        let keys: Vec<&Expr> = match q.order_by.as_ref().map(|o| &o.kind) {
            Some(OrderByKind::Expressions(keys)) => keys.iter().map(|k| &k.expr).collect(),
            _ => Vec::new(),
        };
        if sel.distinct.is_some() && !keys_are_returned(sel, &keys) {
            return None;
        }
    }
    let mut uncut = q.clone();
    uncut.limit_clause = None;
    if width == 0 || rests(&as_read(&Statement::Query(uncut), schema), schema) != Rests::Nothing {
        return None;
    }
    let by = |way: &str| {
        let columns: Vec<String> = (1..=width).map(|i| format!("{i} {way}")).collect();
        let lead = if cut.ordered { "," } else { "ORDER BY" };
        format!("{}{lead} {} {}", &side.body[..cut.at], columns.join(", "), &side.body[cut.at..])
    };
    Some([by("ASC"), by("DESC")])
}

/// `stmt` as [`limits`] is to read it: with the string each double-quoted name is where SQLite
/// finds no column of that name, and with the `LIMIT 1` SQLite gives every subquery used as a
/// value.
///
/// SQLite reads `"x"` as the string `'x'` where no column is called `x`. Here that is a name
/// that is no column of any of the pair's tables and that the statement gives to nothing (`AS`,
/// a `WITH` query, a column list): the other names stay names.
///
/// A subquery used as a value returns its first row where it has several, which is what
/// `LIMIT 1` says, so the cut is written in and read like any other: its rows are determined or
/// they are not ([`limits::Cut::total`]), and the levels above see how many there are or more
/// ([`limits::Cut::counted`]). A subquery that is one aggregate with no `GROUP BY` returns one
/// row and is left as it is.
///
/// For the analysis alone: SQLite is handed the statement as the pair wrote it.
fn as_read(stmt: &Statement, schema: &Schema) -> Statement {
    let mut taken: BTreeSet<String> = schema.values().flat_map(|t| t.cols.iter().map(|c| c.name.clone())).collect();
    struct Given<'a>(&'a mut BTreeSet<String>);
    impl Given<'_> {
        fn alias(&mut self, alias: &Option<sqlparser::ast::TableAlias>) {
            if let Some(a) = alias {
                self.0.insert(a.name.value.to_lowercase());
                self.0.extend(a.columns.iter().map(|c| c.name.value.to_lowercase()));
            }
        }
    }
    impl Visitor for Given<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            for cte in q.with.iter().flat_map(|w| &w.cte_tables) {
                self.0.insert(cte.alias.name.value.to_lowercase());
                self.0.extend(cte.alias.columns.iter().map(|c| c.name.value.to_lowercase()));
            }
            let mut arms = vec![&*q.body];
            while let Some(arm) = arms.pop() {
                match arm {
                    SetExpr::Select(sel) => {
                        for item in &sel.projection {
                            if let SelectItem::ExprWithAlias { alias, .. } = item {
                                self.0.insert(alias.value.to_lowercase());
                            }
                        }
                    }
                    SetExpr::SetOperation { left, right, .. } => arms.extend([&**left, &**right]),
                    _ => {}
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<()> {
            match t {
                TableFactor::Table { alias, .. }
                | TableFactor::Derived { alias, .. }
                | TableFactor::NestedJoin { alias, .. } => self.alias(alias),
                _ => {}
            }
            ControlFlow::Continue(())
        }
    }
    let _ = stmt.visit(&mut Given(&mut taken));
    let mut read = stmt.clone();
    let _ = visit_expressions_mut(&mut read, |e: &mut Expr| {
        match e {
            Expr::Identifier(Ident { value, quote_style: Some('"'), .. }) if !taken.contains(&value.to_lowercase()) => {
                *e = Expr::value(Value::SingleQuotedString(std::mem::take(value)));
            }
            Expr::Subquery(q) if q.limit_clause.is_none() && q.fetch.is_none() && !one_aggregate(q) => {
                q.limit_clause = Some(sqlparser::ast::LimitClause::LimitOffset {
                    limit: Some(Expr::value(Value::Number("1".to_string(), false))),
                    offset: None,
                    limit_by: Vec::new(),
                });
            }
            _ => {}
        }
        ControlFlow::<()>::Continue(())
    });
    read
}

/// Whether `q` is one `SELECT` with an aggregate and no `GROUP BY`, which returns one row at
/// most.
fn one_aggregate(q: &Query) -> bool {
    let SetExpr::Select(sel) = &*q.body else { return false };
    if !matches!(&sel.group_by, GroupByExpr::Expressions(keys, _) if keys.is_empty()) {
        return false;
    }
    let mut aggregated = false;
    let mut subqueries = 0usize;
    struct Own<'a>(&'a mut bool, &'a mut usize);
    impl Visitor for Own<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            *self.1 += 1;
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            *self.1 -= 1;
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            *self.0 |= *self.1 == 0 && is_aggregate(e);
            ControlFlow::Continue(())
        }
    }
    for item in &sel.projection {
        if let SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } = item {
            let _ = e.visit(&mut Own(&mut aggregated, &mut subqueries));
        }
    }
    aggregated
}

/// The strings a `LIKE` or a `GLOB` holds a column against, by the column's bare lower-cased
/// name, without their wildcards.
fn patterns<'a>(stmts: impl IntoIterator<Item = &'a Statement>) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for stmt in stmts {
        let _ = sqlparser::ast::visit_expressions(stmt, |e: &Expr| {
            let (column, pattern, wild): (&Expr, &Expr, &[char]) = match e {
                Expr::Like { expr, pattern, .. } | Expr::ILike { expr, pattern, .. } => (expr, pattern, &['%', '_']),
                Expr::BinaryOp { left, op: sqlparser::ast::BinaryOperator::Glob, right } => (left, right, &['*', '?']),
                _ => return ControlFlow::<()>::Continue(()),
            };
            let text = match unwrapped(pattern) {
                Expr::Value(v) => match &v.value {
                    Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            };
            if let (Some(name), Some(text)) = (path(column).and_then(|p| p.last().cloned()), text) {
                let plain: String = text.chars().filter(|c| !wild.contains(c)).collect();
                let held = out.entry(name).or_default();
                if !held.contains(&plain) {
                    held.push(plain);
                }
            }
            ControlFlow::Continue(())
        });
    }
    out
}

/// A drawn value as SQLite is handed it.
fn stored(v: Val) -> Stored {
    match v {
        Val::Int(i) => Stored::Integer(i),
        Val::Dbl(d) => Stored::Real(d),
        Val::Str(s) | Val::Date(s) | Val::Ts(s) | Val::Uuid(s) => Stored::Text(s),
        Val::Bool(b) => Stored::Integer(i64::from(b)),
        Val::Null | Val::List(_) => Stored::Null,
    }
}

/// A value of the small domains for a column: NULL three times in ten where it may be.
fn draw(kind: Kind, model: &Column, rng: &mut StdRng) -> Stored {
    stored(randval(kind.vt(), !model.notnull, rng))
}

/// A value past the small domain for column `j` of `t`, and another each time
/// ([`crate::fuzz::gen::beyond`], counted by `past`): what a further round gives a row that
/// repeats an earlier one on a key ([`Table::widen`]).
fn past_domain(t: &Loaded, j: usize, past: &mut usize) -> Option<Stored> {
    let v = beyond(t.cols[j].kind.vt(), *past)?;
    *past += 1;
    Some(stored(v))
}

/// The values a column of `kind` takes from the literals the pair holds it against (`lits`) and
/// the patterns it matches it with (`likes`). `parts` are those of `lits` that only an
/// expression of the column is held against (`substr(c, 1, 4) = '2014'`), and not the column.
///
/// An integer column takes each number and its two neighbours, a float column the number, one
/// less and one more, a string column the string, and the text of a number too, which SQLite
/// compares it with as text. A date column takes the string where SQLite stores it as one, and
/// a day either side, and the dates a part of a date stands for ([`dates_of`]); a string
/// column takes those dates of `parts` and of the patterns only, since what it is itself held
/// against is a string it may hold. A pattern gives the string it is without its wildcards, in
/// the case it is written in and in the other, since `LIKE` takes both and `=` does not.
fn literal_pool(
    s: &Session,
    kind: Kind,
    lits: &[literals::Lit],
    parts: &[literals::Lit],
    likes: &[String],
) -> Vec<Stored> {
    let mut out: Vec<Stored> = Vec::new();
    let mut push = |v: Stored| {
        if !out.contains(&v) {
            out.push(v);
        }
    };
    let texts = || lits.iter().map(|l| match l {
        literals::Lit::Number(t) | literals::Lit::Text(t) => t.trim(),
    });
    match kind {
        Kind::Integer => {
            for v in literals::values(VType::Integer, "bigint", lits) {
                push(stored(v));
            }
            // `a > 1.5` cuts between 1 and 2.
            for t in texts() {
                if let (Err(_), Ok(x)) = (t.parse::<i64>(), t.parse::<f64>()) {
                    if x.is_finite() && x.abs() < 9.0e18 {
                        push(Stored::Integer(x.floor() as i64));
                        push(Stored::Integer(x.ceil() as i64));
                    }
                }
            }
        }
        Kind::Real => {
            for t in texts() {
                if let Ok(x) = t.parse::<f64>() {
                    if x.is_finite() {
                        // `f > 50000` needs a value above it, as an integer column gets one.
                        for v in [x, x - 1.0, x + 1.0] {
                            push(Stored::Real(v + 0.0));
                        }
                    }
                }
            }
        }
        Kind::Text => {
            for t in texts() {
                push(Stored::Text(t.to_string()));
            }
            for like in likes {
                push(Stored::Text(like.clone()));
                push(Stored::Text(like.to_ascii_uppercase()));
                push(Stored::Text(like.to_ascii_lowercase()));
            }
            // A column of strings holds dates as often as a column of dates does.
            for t in texts() {
                for date in days_beside(t, false) {
                    push(Stored::Text(date));
                }
            }
            let parts = parts.iter().map(|l| match l {
                literals::Lit::Number(t) | literals::Lit::Text(t) => t.trim(),
            });
            for t in parts.chain(likes.iter().map(String::as_str)) {
                for date in dates_of(t) {
                    push(Stored::Text(date));
                }
            }
        }
        Kind::Date | Kind::DateTime => {
            let mut dates: Vec<String> = Vec::new();
            for l in lits {
                if let literals::Lit::Text(t) = l {
                    dates.push(t.clone());
                    dates.extend(days_beside(t, kind == Kind::Date));
                }
            }
            dates.extend(likes.iter().cloned());
            for t in texts().chain(likes.iter().map(String::as_str)) {
                for date in dates_of(t) {
                    if kind == Kind::DateTime {
                        dates.push(format!("{date} 00:00:00"));
                    }
                    dates.push(date);
                }
            }
            for t in dates {
                if s.as_text(&t) {
                    push(Stored::Text(t));
                }
            }
        }
    }
    out
}

/// The day before and the day after the date `text` starts with, each with the time `text`
/// goes on with, and `alone` too.
fn days_beside(text: &str, alone: bool) -> Vec<String> {
    let (day, rest) = match text.char_indices().nth(10) {
        Some((at, c)) if c == ' ' || c == 'T' => text.split_at(at),
        _ => (text, ""),
    };
    let mut out = Vec::new();
    for v in literals::values(VType::Date, "date", &[literals::Lit::Text(day.to_string())]) {
        if let Val::Date(d) = v {
            out.push(format!("{d}{rest}"));
            if alone {
                out.push(d);
            }
        }
    }
    out
}

/// The dates that a part of a date stands for. A query holds `strftime('%Y', d)` or
/// `substr(d, 1, 4)` against `'2014'`, and no drawn date is of that year: a year gives its first
/// and last day, one in between, and the days either side of it; a year and a month
/// (`'2014-05'`) the same of the month; two digits alone a date of that month, and of that day.
fn dates_of(text: &str) -> Vec<String> {
    let number = |t: &str, digits: usize| -> Option<u32> {
        (t.len() == digits && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
    };
    let text = text.trim();
    if let Some(y) = number(text, 4).filter(|y| (1000..9999).contains(y)) {
        return vec![
            format!("{y}-01-01"),
            format!("{y}-12-31"),
            format!("{y}-06-15"),
            format!("{}-12-31", y - 1),
            format!("{}-01-01", y + 1),
        ];
    }
    if let Some((y, m)) = text.split_once('-').and_then(|(y, m)| number(y, 4).zip(number(m, 2))) {
        if (1000..9999).contains(&y) && (1..=12).contains(&m) {
            let before = if m == 1 { format!("{}-12-28", y - 1) } else { format!("{y}-{:02}-28", m - 1) };
            let after = if m == 12 { format!("{}-01-01", y + 1) } else { format!("{y}-{:02}-01", m + 1) };
            return vec![format!("{y}-{m:02}-01"), format!("{y}-{m:02}-28"), before, after];
        }
    }
    match number(text, 2) {
        Some(n) if (1..=12).contains(&n) => vec![format!("2020-{n:02}-15"), format!("2020-01-{n:02}")],
        Some(n) if (13..=31).contains(&n) => vec![format!("2020-01-{n:02}")],
        _ => Vec::new(),
    }
}

/// More values beside the numbers a `CHECK` holds a column to (`bounds`): the rows SQLite
/// accepts are on one side of such a number, and two of them differ only where there is more
/// than one value on that side.
fn beside_bounds(kind: Kind, bounds: &[literals::Lit]) -> Vec<Stored> {
    let numbers = bounds.iter().filter_map(|l| match l {
        literals::Lit::Number(t) | literals::Lit::Text(t) => t.trim().parse::<f64>().ok(),
    });
    let numbers = numbers.filter(|x| x.is_finite() && x.abs() < 9.0e18);
    match kind {
        Kind::Integer => numbers.flat_map(|x| [-3, -2, 2, 3].map(|d| Stored::Integer(x.round() as i64 + d))).collect(),
        Kind::Real => numbers.flat_map(|x| [-3.0, -2.0, 2.0, 3.0].map(|d| Stored::Real(x + d))).collect(),
        Kind::Text | Kind::Date | Kind::DateTime => Vec::new(),
    }
}

/// Values of a kind that SQLite treats in a way of its own, beyond the small domains: the ends
/// of the 64-bit integers, where `+` turns into a float; a float that is no integer; strings
/// that differ by the case of an ASCII letter, which `LIKE` does not see and `=` does, by a
/// trailing space, and that read as numbers; a date in another year, a leap day, and a date
/// with and without a time.
fn specials(kind: Kind) -> Vec<Stored> {
    let text = |all: &[&str]| all.iter().map(|t| Stored::Text((*t).to_string())).collect();
    match kind {
        Kind::Integer => [-1, 10, i64::MIN, i64::MAX].into_iter().map(Stored::Integer).collect(),
        Kind::Real => [-1.0, 0.5, 1.5, 10.0].into_iter().map(Stored::Real).collect(),
        Kind::Text => text(&["", "A", "a ", "ab", "Ab", "1", "01", "1.0", "é"]),
        Kind::Date => text(&["2019-12-31", "2020-02-29", "9999-12-31", "2020-01-01 00:00:00"]),
        Kind::DateTime => text(&["2019-12-31 23:59:59", "2020-02-29 12:00:00", "2020-01-01", "2020-01-01 00:00:00.500"]),
    }
}

/// What a load came to.
enum Load {
    /// The rows SQLite holds, table by table, in the order it stores them.
    Held(Vec<Vec<Row>>),
    /// SQLite stored a value as another kind than its column's: the instance is not one of typed
    /// rows.
    Untyped(String),
    /// The pair is not this engine's to run, or the load failed.
    End(Verdict),
}

/// Insert `rows` into the pair's tables, each row a statement of its own so that one SQLite
/// rejects (a key, a `CHECK`, a foreign key) is left out and the others stay, and read back what
/// SQLite holds.
fn load(db: &mut Db, tables: &[Loaded], rows: &[Vec<Vec<Stored>>], timing: &mut Timing) -> Load {
    for (t, rows) in tables.iter().zip(rows) {
        let columns: Vec<String> = t.cols.iter().map(|c| qi(&c.name)).collect();
        let places: Vec<String> = (1..=t.cols.len()).map(|i| format!("?{i}")).collect();
        let sql = format!("INSERT INTO {} ({}) VALUES ({})", qi(&t.name), columns.join(", "), places.join(", "));
        let kept = db.held(Mode::Load, |conn| {
            let mut stmt = match conn.prepare(&sql) {
                Ok(stmt) => stmt,
                // A `FOREIGN KEY` that names no key of its parent: SQLite creates the table, and
                // with foreign keys enforced compiles no `INSERT` into it, so it takes no row.
                Err(e) if message(&e).starts_with("foreign key mismatch") => return Ok(0),
                Err(e) => return Err(e),
            };
            let mut kept = 0usize;
            for row in rows {
                match stmt.execute(rusqlite::params_from_iter(row.iter())) {
                    Ok(_) => kept += 1,
                    // The clock, read by a `CHECK`: not a row SQLite rejects.
                    Err(e) if raised_clock(&e) => return Err(e),
                    Err(_) => {}
                }
            }
            Ok(kept)
        });
        let kept = match kept {
            Ok(kept) => kept,
            Err(Raised { end: End::Denied(denied), .. }) => return Load::End(denied.verdict()),
            Err(e) if e.msg.starts_with(CLOCK) => return Load::End(Verdict::NotComparable(e.msg)),
            Err(e) => return Load::End(Verdict::Error(format!("insert into {}: {}", t.name, e.msg))),
        };
        timing.rows_tried += rows.len();
        timing.rows_kept += kept;
        let by_table = timing.rows_by_table.entry(t.name.clone()).or_default();
        by_table.0 += rows.len();
        by_table.1 += kept;
    }
    held(db, tables)
}

/// Draw and insert the rows of a constraint trial, table by table, a table that is referred to
/// before the ones that refer to it: each column from its pool or its small domain, and each
/// foreign key from a row SQLite has just accepted into the table it refers to
/// ([`constraints::refer`]). The rows drawn and the rows kept, per table; `None` where the load
/// cannot go on.
fn load_referring(
    db: &mut Db,
    tables: &[Loaded],
    pools: &[Vec<Pool<Stored>>],
    fks: &[Vec<Fk>],
    cfg: Config,
    rng: &mut StdRng,
) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut kept: Vec<Vec<Vec<Stored>>> = vec![Vec::new(); tables.len()];
    for (ti, t) in tables.iter().enumerate() {
        let nullable: Vec<bool> = t.model.cols.iter().map(|m| !m.notnull).collect();
        let mut rows: Vec<Vec<Stored>> = Vec::with_capacity(cfg.nrows);
        let mut past = 0usize;
        for _ in 0..cfg.nrows {
            let mut row: Vec<Stored> = t
                .cols
                .iter()
                .zip(&t.model.cols)
                .enumerate()
                .map(|(j, (c, m))| {
                    pools[ti][j].cell(!m.notnull, &Stored::Null, rng).unwrap_or_else(|| draw(c.kind, m, rng))
                })
                .collect();
            constraints::refer(&mut row, &fks[ti], ti, &kept, &rows, &nullable, &Stored::Null, rng);
            if cfg.further.is_some() {
                t.model.widen(&rows, &mut row, &Stored::Null, rng, |j| past_domain(t, j, &mut past));
            }
            rows.push(row);
        }
        let columns: Vec<String> = t.cols.iter().map(|c| qi(&c.name)).collect();
        let places: Vec<String> = (1..=t.cols.len()).map(|i| format!("?{i}")).collect();
        let sql = format!("INSERT INTO {} ({}) VALUES ({})", qi(&t.name), columns.join(", "), places.join(", "));
        let taken = db.held(Mode::Load, |conn| {
            let mut stmt = match conn.prepare(&sql) {
                Ok(stmt) => stmt,
                // As in [`load`]: a table SQLite compiles no `INSERT` into takes no row.
                Err(e) if message(&e).starts_with("foreign key mismatch") => return Ok(Vec::new()),
                Err(e) => return Err(e),
            };
            let mut taken: Vec<bool> = Vec::with_capacity(rows.len());
            for row in &rows {
                match stmt.execute(rusqlite::params_from_iter(row.iter())) {
                    Ok(_) => taken.push(true),
                    Err(e) if raised_clock(&e) => return Err(e),
                    Err(_) => taken.push(false),
                }
            }
            Ok(taken)
        });
        let taken = taken.ok()?;
        kept[ti] = rows.into_iter().zip(taken).filter(|(_, took)| *took).map(|(row, _)| row).collect();
    }
    Some((vec![cfg.nrows; tables.len()], kept.iter().map(Vec::len).collect()))
}

/// What [`constraints::Room::takes`] measures a value of a column of `kind` by.
fn measure(kind: Kind, v: &Stored) -> Option<f64> {
    match (kind, v) {
        (Kind::Integer | Kind::Real, Stored::Integer(i)) => Some(*i as f64),
        (Kind::Integer | Kind::Real, Stored::Real(x)) => Some(*x),
        (Kind::Date, Stored::Text(t)) => literals::days(t).map(|d| d as f64),
        _ => None,
    }
}

/// What SQLite holds in the pair's tables, each in the order it stores it.
fn held(db: &Db, tables: &[Loaded]) -> Load {
    let mut out = Vec::with_capacity(tables.len());
    for t in tables {
        let columns: Vec<String> = t.cols.iter().map(|c| qi(&c.name)).collect();
        let rows = match db.rows(&format!("SELECT {} FROM {}", columns.join(", "), qi(&t.name)), &[]) {
            Ok(rows) => rows,
            Err(e) => return Load::End(Verdict::Error(format!("read back {}: {}", t.name, e.msg))),
        };
        for row in &rows {
            if let Some((c, cell)) = t.cols.iter().zip(row).find(|(c, cell)| !c.kind.holds(cell)) {
                return Load::Untyped(format!(
                    "typed rows: SQLite holds {} in `{}.{}`, which is declared for another kind",
                    cell.literal(),
                    t.name,
                    c.name
                ));
            }
        }
        out.push(rows);
    }
    Load::Held(out)
}

/// Store `rows`, the rows a load left, once more with each table's in the opposite order:
/// whether SQLite then holds the same rows. Foreign keys are checked once all the rows are in,
/// since a row may now come before the one it refers to.
fn reload(db: &mut Db, tables: &[Loaded], rows: &[Vec<Row>]) -> bool {
    if db.own("PRAGMA defer_foreign_keys = ON").is_err() {
        return false;
    }
    for (t, rows) in tables.iter().zip(rows) {
        let columns: Vec<String> = t.cols.iter().map(|c| qi(&c.name)).collect();
        let places: Vec<String> = (1..=t.cols.len()).map(|i| format!("?{i}")).collect();
        let sql = format!("INSERT INTO {} ({}) VALUES ({})", qi(&t.name), columns.join(", "), places.join(", "));
        let stored = db.held(Mode::Load, |conn| {
            let mut stmt = conn.prepare(&sql)?;
            for row in rows.iter().rev() {
                let cells: Vec<Stored> = row.iter().map(Cell::stored).collect();
                stmt.execute(rusqlite::params_from_iter(cells.iter()))?;
            }
            Ok(())
        });
        if stored.is_err() {
            return false;
        }
    }
    let unmet = db.rows("PRAGMA foreign_key_check", &[]);
    if !unmet.is_ok_and(|rows| rows.is_empty()) || db.own("PRAGMA defer_foreign_keys = OFF").is_err() {
        return false;
    }
    match held(db, tables) {
        Load::Held(again) => again.iter().zip(rows).all(|(x, y)| {
            let (mut x, mut y): (Vec<String>, Vec<String>) = (x.iter().map(shown).collect(), y.iter().map(shown).collect());
            x.sort();
            y.sort();
            x == y
        }),
        _ => false,
    }
}

/// A row as a counterexample writes it.
fn shown(row: &Row) -> String {
    let cells: Vec<String> = row.iter().map(Cell::literal).collect();
    format!("({})", cells.join(","))
}

/// The instance, as the other engines write theirs: each table with the rows SQLite holds.
fn describe(tables: &[Loaded], rows: &[Vec<Row>]) -> String {
    let shown: Vec<String> = tables
        .iter()
        .zip(rows)
        .map(|(t, rows)| {
            let mut rows: Vec<String> = rows.iter().map(shown).collect();
            rows.sort();
            format!("{}=[{}]", t.name, rows.join("; "))
        })
        .collect();
    shown.join("  ")
}

/// How an error of this engine's own date and time functions starts (`hold_the_clock`).
const CLOCK: &str = "clock: ";

fn raised_clock(e: &rusqlite::Error) -> bool {
    message(e).starts_with(CLOCK)
}

/// How far apart two floats may be and still be one value, as a part of the larger of them, or
/// of 1 where both are smaller: see [`bags`].
const FLOAT_TOLERANCE: f64 = 1e-9;

/// The most rows two results with floats may have for their rows to be matched one to one where
/// sorting them does not line them up.
const MOST_MATCHED: usize = 512;

fn close(x: f64, y: f64) -> bool {
    x == y || (x.is_finite() && y.is_finite() && (x - y).abs() <= FLOAT_TOLERANCE * x.abs().max(y.abs()).max(1.0))
}

/// Whether two cells are one value: to SQLite's `=`, with a NULL the same as a NULL and a float
/// to [`FLOAT_TOLERANCE`]. An integer is the float of its value, and a string is never a number.
fn same(a: &Cell, b: &Cell) -> bool {
    match (a, b) {
        (Cell::Null, Cell::Null) => true,
        (Cell::Int(x), Cell::Int(y)) => x == y,
        (Cell::Int(i), Cell::Real(r)) | (Cell::Real(r), Cell::Int(i)) => close(*i as f64, *r),
        (Cell::Real(x), Cell::Real(y)) => close(*x, *y),
        (Cell::Text(x), Cell::Text(y)) | (Cell::Blob(x), Cell::Blob(y)) => x == y,
        _ => false,
    }
}

fn same_row(a: &Row, b: &Row) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
}

/// A number without its last digits: to twelve significant ones.
fn rounded(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x + 0.0;
    }
    let scale = 10f64.powf(11.0 - x.abs().log10().floor());
    let y = (x * scale).round() / scale;
    if y.is_finite() {
        y
    } else {
        x
    }
}

/// An order on cells under which two that are [`same`] come together: by class, and within it
/// by value, a number as the float it is `floats` or exactly.
fn cell_order(a: &Cell, b: &Cell, floats: bool) -> std::cmp::Ordering {
    let class = |c: &Cell| match c {
        Cell::Null => 0u8,
        Cell::Int(_) | Cell::Real(_) => 1,
        Cell::Text(_) => 2,
        Cell::Blob(_) => 3,
    };
    let number = |c: &Cell| match c {
        Cell::Int(i) => rounded(*i as f64),
        Cell::Real(r) => rounded(*r),
        _ => 0.0,
    };
    match (a, b) {
        (Cell::Int(x), Cell::Int(y)) if !floats => x.cmp(y),
        (Cell::Text(x), Cell::Text(y)) | (Cell::Blob(x), Cell::Blob(y)) => x.cmp(y),
        _ => class(a).cmp(&class(b)).then_with(|| number(a).total_cmp(&number(b))),
    }
}

/// What two results are to each other, as bags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bags {
    Same,
    Differ,
    /// Too many rows with floats to match one to one.
    Unsettled,
}

/// Compare two results as bags of rows, by [`same`].
///
/// SQLite has no `EXCEPT ALL`, and its `EXCEPT` would tell a float from the same float
/// accumulated in another order: a sum or an average of floats is added up in the order the rows
/// are read in, which two statements need not share, so its last digits are the plan's. Each
/// result is sorted under an order that puts equal rows together, and the two are compared place
/// by place. With no float in either that is exact. With one, two rows are one when every number
/// of one is within [`FLOAT_TOLERANCE`] of the other's; the sort ignores a number's last digits,
/// and where it still lines two such rows up apart the rows are matched one to one, which is
/// done for results of up to [`MOST_MATCHED`] rows.
///
/// What this gives up is a difference smaller than the tolerance, which is then not reported.
fn bags(a: &[Row], b: &[Row]) -> Bags {
    if a.len() != b.len() {
        return Bags::Differ;
    }
    let real = |rows: &[Row]| rows.iter().flatten().any(|c| matches!(c, Cell::Real(_)));
    let floats = real(a) || real(b);
    let order = |x: &&Row, y: &&Row| {
        x.len().cmp(&y.len()).then_with(|| {
            x.iter().zip(y.iter()).map(|(p, q)| cell_order(p, q, floats)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
        })
    };
    let (mut x, mut y): (Vec<&Row>, Vec<&Row>) = (a.iter().collect(), b.iter().collect());
    x.sort_by(order);
    y.sort_by(order);
    if x.iter().zip(&y).all(|(p, q)| same_row(p, q)) {
        Bags::Same
    } else if !floats {
        Bags::Differ
    } else if x.len() > MOST_MATCHED {
        Bags::Unsettled
    } else if matched(&x, &y) {
        Bags::Same
    } else {
        Bags::Differ
    }
}

/// Whether the rows of `x` can be paired with those of `y`, each with one that is the
/// [`same_row`]: a maximum matching, grown from the pairs that already stand in the same place.
fn matched(x: &[&Row], y: &[&Row]) -> bool {
    fn grow(i: usize, x: &[&Row], y: &[&Row], owner: &mut [Option<usize>], seen: &mut [bool]) -> bool {
        for j in 0..y.len() {
            if seen[j] || !same_row(x[i], y[j]) {
                continue;
            }
            seen[j] = true;
            let free = match owner[j] {
                None => true,
                Some(other) => grow(other, x, y, owner, seen),
            };
            if free {
                owner[j] = Some(i);
                return true;
            }
        }
        false
    }
    let mut owner: Vec<Option<usize>> = vec![None; y.len()];
    let mut placed = vec![false; x.len()];
    for i in 0..x.len() {
        if same_row(x[i], y[i]) {
            owner[i] = Some(i);
            placed[i] = true;
        }
    }
    (0..x.len()).all(|i| placed[i] || grow(i, x, y, &mut owner, &mut vec![false; y.len()]))
}

/// Whether `theirs` is out of the order `own` is sorted in, by the columns `keys` names: see
/// [`order_broken`]. The columns are read up to the first that holds a float, and that one with
/// it: two floats within the tolerance are one value here and two to the `ORDER BY` that sorted
/// them, so the columns after it may stand in either order.
fn out_of_order(own: &[Row], theirs: &[Row], keys: &crate::SortKeys) -> bool {
    let float = |k: usize| own.iter().chain(theirs).any(|row| matches!(row.get(k), Some(Cell::Real(_))));
    let mut columns = Vec::new();
    for &k in &keys.columns {
        columns.push(k);
        if float(k) {
            break;
        }
    }
    let read = crate::SortKeys { columns, width: keys.width };
    order_broken(own, theirs, &read, |_, x, y| !same(x, y)).is_some()
}

/// One instance, run.
struct Trial {
    /// The two results, as SQLite returned them on the rows as loaded.
    a: Vec<Row>,
    b: Vec<Row>,
    /// Whether each side returned the same result however its rows were read: see [`run_trial`].
    settled: bool,
    /// Whether the instance compares how many rows the two results have, and not the rows.
    sizes: bool,
}

/// What a pair's trials compare.
#[derive(Clone, Debug)]
enum Compared {
    /// The rows.
    Rows,
    /// How many there are: a side returns rows SQLite chose.
    Sizes,
    /// The rows, on the instances where no side's own `LIMIT` cut through a tie, and how many
    /// on the others: the two statements that say so, for each side that ends in such a
    /// `LIMIT` ([`tiebreaks`]).
    WhereNoTie([Option<[String; 2]>; 2]),
}

/// Whether two results are told apart by how many rows they have, or, where both have some, by
/// how many columns: rows of two widths are not the same rows, whichever of them SQLite chose.
fn sizes_differ(x: &[Row], y: &[Row]) -> bool {
    x.len() != y.len() || x.first().zip(y.first()).is_some_and(|(p, q)| p.len() != q.len())
}

/// Whether two runs of one side returned the same result: the same rows, or as many where the
/// trial compares no more (`sizes`).
fn agree(x: &[Row], y: &[Row], sizes: bool) -> bool {
    if sizes {
        x.len() == y.len()
    } else {
        bags(x, y) == Bags::Same
    }
}

/// Run both sides on the instance `rows` loaded, three times: as loaded, with SQLite reading
/// every unordered scan backwards, and with each table's rows stored in the opposite order.
///
/// The result of a query is its own where nothing in it is left to the order of the rows. What
/// the rules of this module do not find to be so left may still be: a side whose three results
/// are not one result returned what that order chose, and [`Trial::settled`] says so. The third
/// run is skipped where SQLite does not take the rows back in the opposite order.
///
/// The trial's transaction is rolled back and begun again on the way, and is open at the end.
fn run_trial(
    db: &mut Db,
    tables: &[Loaded],
    rows: &[Vec<Row>],
    a: &str,
    b: &str,
    compared: &Compared,
) -> Result<Trial, Raised> {
    let both = |db: &mut Db| db.side(a).and_then(|ra| db.side(b).map(|rb| (ra, rb)));
    let (ra, rb) = both(db)?;
    let sizes = match compared {
        Compared::Rows => false,
        Compared::Sizes => true,
        Compared::WhereNoTie(ties) => {
            // A statement of the two that SQLite does not run says nothing, and the instance
            // compares what it would have without them.
            let mut tied = false;
            for (own, asked) in [(&ra, &ties[0]), (&rb, &ties[1])] {
                let Some([up, down]) = asked else { continue };
                tied |= match (db.side(up), db.side(down)) {
                    (Ok(least), Ok(greatest)) => {
                        bags(&least, &greatest) != Bags::Same || bags(own, &least) != Bags::Same
                    }
                    _ => true,
                };
            }
            tied
        }
    };
    let mut settled = true;
    let mut check = |again: Result<(Vec<Row>, Vec<Row>), Raised>| match again {
        Ok((xa, xb)) => settled &= agree(&ra, &xa, sizes) && agree(&rb, &xb, sizes),
        // An error on the rows in one order and not in another.
        Err(_) => settled = false,
    };
    db.backwards(true)?;
    let backwards = both(db);
    db.backwards(false)?;
    check(backwards);
    db.own("ROLLBACK; BEGIN")?;
    if reload(db, tables, rows) {
        check(both(db));
    }
    Ok(Trial { a: ra, b: rb, settled, sizes })
}

/// Test one pair on SQLite: see the module.
pub fn test_pair_sqlite(s: &Session, a: &str, b: &str, ddl: &str, cfg: Config) -> Outcome {
    test_pair_sqlite_sorted(s, a, b, ddl, cfg, &[None, None])
}

/// [`test_pair_sqlite`], and where the two sides return the same rows, whether each returns
/// them in the order the other sorts by: `sort[0]` is what A sorts by and `sort[1]` what B does,
/// `None` for a side with no `ORDER BY` that is compared.
pub fn test_pair_sqlite_sorted(
    s: &Session,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
) -> Outcome {
    let mut timing = Timing::default();
    let verdict = run_pair(s, a, b, ddl, cfg, sort, &mut timing);
    Outcome { verdict, timing }
}

fn run_pair(
    s: &Session,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
    timing: &mut Timing,
) -> Verdict {
    // --- what is read, before SQLite is handed anything ---
    let (side_a, side_b) = match (read_query(a), read_query(b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(v), _) | (_, Err(v)) => return v,
    };
    let statements = match read_ddl(ddl) {
        Ok(st) if st.is_empty() => return Verdict::NoSchema,
        Ok(st) => st,
        Err(v) => return v,
    };

    // --- the schema, as written, in a database of its own ---
    let started = Instant::now();
    let mut db = match Db::open(s, cfg) {
        Ok(db) => db,
        Err(e) => return Verdict::Error(e),
    };
    for st in &statements {
        match db.held(Mode::Ddl, |conn| conn.execute(st, [])) {
            Ok(_) => {}
            Err(Raised { end: End::Denied(denied), .. }) => return denied.verdict(),
            Err(e) => return Verdict::Error(format!("ddl: {}", e.msg)),
        }
    }
    let tables = match catalog(&db) {
        Ok(t) if t.is_empty() => return Verdict::NoSchema,
        Ok(t) => t,
        Err(v) => return v,
    };
    let checks = parsed_ddl(&statements);
    let verdict = run_loaded(s, &mut db, [&side_a, &side_b], &checks, &tables, cfg, sort, started, timing);
    timing.round_trips = db.runs;
    verdict
}

#[allow(clippy::too_many_arguments)]
fn run_loaded(
    s: &Session,
    db: &mut Db,
    sides: [&Side; 2],
    checks: &[Statement],
    tables: &[Loaded],
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
    started: Instant,
    timing: &mut Timing,
) -> Verdict {
    let [side_a, side_b] = sides;
    db.gate().tables = tables.iter().map(|t| t.name.to_lowercase()).collect();
    timing.ddl_ms = started.elapsed().as_secs_f64() * 1000.0;
    let schema: Schema = tables.iter().map(|t| (t.name.to_lowercase(), t.model.clone())).collect();
    let mut named: BTreeSet<String> = BTreeSet::new();
    for side in sides {
        let _ = visit_relations(&side.stmt, |name: &ObjectName| {
            named.insert(lower_name(name));
            ControlFlow::<()>::Continue(())
        });
    }
    if !named.iter().any(|n| schema.contains_key(n)) {
        return Verdict::NoTables;
    }
    // The `rowid` is the order the rows were stored in, unless the tables declare a column of
    // that name.
    for side in sides {
        if let Some(word) = &side.rowid {
            if !tables.iter().all(|t| t.model.cols.iter().any(|c| c.name == *word)) {
                return Verdict::NotComparable(format!(
                    "the `{word}` of a table, which is where SQLite stored each row and not a value of it"
                ));
            }
        }
    }

    // --- the two sides, as SQLite takes them ---
    // What SQLite rejects here (a column that is not there, a second statement) it would reject
    // on every instance, and what the authorizer turns away is not this engine's to run.
    let mut widths = [0usize; 2];
    for (side, width) in sides.into_iter().zip(&mut widths) {
        match db.takes(&side.body) {
            Ok(columns) => *width = columns,
            Err(Raised { end: End::Denied(denied), .. }) => return denied.verdict(),
            Err(e) => {
                // SQLite's refusal of the statement, unless it ran out of time to compile it, or
                // lacks a function (`REGEXP`, or one an extension brings) that the application's
                // SQLite may have.
                timing.engine_refused = e.end == End::Error && !e.msg.starts_with("no such function:");
                return Verdict::Error(e.msg);
            }
        }
    }

    // --- the cuts and the choices among rows, on the tables as SQLite holds them ---
    let (read_a, read_b) = (as_read(&side_a.stmt, &schema), as_read(&side_b.stmt, &schema));
    let found = [rests(&read_a, &schema), rests(&read_b, &schema)];
    if found.contains(&Rests::All) {
        return Verdict::NondetSkip;
    }
    // Where all that a side leaves open is its own `LIMIT`, each instance says whether that cut
    // through a tie, and the others compare their rows.
    let compared = if !found.contains(&Rests::Rows) {
        Compared::Rows
    } else {
        let ask = |i: usize| match found[i] {
            Rests::Rows => tiebreaks(sides[i], widths[i], &schema).map(Some),
            _ => Some(None),
        };
        match (ask(0), ask(1)) {
            (Some(a), Some(b)) => Compared::WhereNoTie([a, b]),
            _ => Compared::Sizes,
        }
    };

    // --- the values beyond the small domains: the pair's literals, and each kind's specials ---
    // Read widely: a literal that an expression of a column is held against (`a + b > 10`) is
    // one the rows have to stand on both sides of as well. And so is one a `CHECK` holds a
    // column to (`bounds`), without which SQLite may accept no drawn row of the table at all.
    let literals_of = |found: BTreeMap<String, Vec<literals::Side>>| -> BTreeMap<String, Vec<literals::Lit>> {
        let lits = |sides: Vec<literals::Side>| {
            sides.into_iter().filter_map(|side| match side {
                literals::Side::Lit(lit) => Some(lit),
                literals::Side::Constant(_) => None,
            })
        };
        found.into_iter().map(|(name, sides)| (name, lits(sides).collect())).collect()
    };
    let harvested = literals_of(literals::harvest_wide_parsed([&read_a, &read_b]));
    let direct = literals::harvest_parsed([&read_a, &read_b]);
    let bounds = literals_of(literals::harvest_wide_parsed(checks));
    let likes = patterns([&read_a, &read_b].into_iter().chain(checks));
    let literal_pools: Vec<Vec<Vec<Stored>>> = tables
        .iter()
        .map(|t| {
            t.cols
                .iter()
                .zip(&t.model.cols)
                .map(|(c, m)| {
                    let held = bounds.get(&m.name).map(Vec::as_slice).unwrap_or(&[]);
                    let lits: Vec<literals::Lit> =
                        harvested.get(&m.name).into_iter().flatten().chain(held).cloned().collect();
                    let likes = likes.get(&m.name).map(Vec::as_slice).unwrap_or(&[]);
                    let own = direct.get(&m.name).map(Vec::as_slice).unwrap_or(&[]);
                    let parts: Vec<literals::Lit> = harvested
                        .get(&m.name)
                        .into_iter()
                        .flatten()
                        .filter(|lit| !own.contains(lit))
                        .cloned()
                        .collect();
                    let mut pool = literal_pool(s, c.kind, &lits, &parts, likes);
                    for v in beside_bounds(c.kind, held) {
                        if !pool.contains(&v) {
                            pool.push(v);
                        }
                    }
                    pool
                })
                .collect()
        })
        .collect();
    let special_pools: Vec<Vec<Vec<Stored>>> =
        tables.iter().map(|t| t.cols.iter().map(|c| specials(c.kind)).collect()).collect();
    let any = |pools: &[Vec<Vec<Stored>>]| pools.iter().flatten().any(|p| !p.is_empty());
    let ordinary = cfg.total_trials();
    let literal_trials = if any(&literal_pools) { cfg.trials / 4 } else { 0 };
    // A condition on one column is met by half the cells a literal trial draws from the pools.
    // A query that puts three such conditions on a row, and joins it, is met by rows nearly all
    // of whose cells are: as many trials again draw nine cells in ten from them.
    let dense_trials = literal_trials;
    let special_trials = if any(&special_pools) { cfg.trials / 4 } else { 0 };
    timing.trials = ordinary + literal_trials + dense_trials + special_trials;

    // --- the rows the schema's own constraints let in (`constraints`) ---
    // The pools above hold the bound of a `CHECK` and values on both sides of it, for half a
    // table's cells or nine in ten, so the rows SQLite accepts are few where two columns are
    // held, and a row that must name a row of another table by two columns names one seldom.
    // Where the schema has such a `CHECK` or a foreign key, another `--trials / 4` trials,
    // after every other and from a stream of their own, draw a held column from the values
    // its `CHECK` accepts, and the pair's literals for it as far as the `CHECK` leaves room,
    // and fill a foreign key from a row of the table it refers to. They count toward nothing:
    // a pair can only gain a counterexample.
    let held_to = constraints::checks(checks);
    let fks = foreign_keys(tables);
    let constraint_pools: Vec<Vec<Pool<Stored>>> = tables
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let checked = held_to.get(&t.name.to_lowercase());
            t.cols
                .iter()
                .zip(&t.model.cols)
                .enumerate()
                .map(|(j, (c, m))| {
                    let held = checked.and_then(|h| h.get(&m.name)).map_or(&[][..], Vec::as_slice);
                    let values = constraints::values(c.kind.vt(), "bigint", held).into_iter().map(stored).collect();
                    let room = constraints::room(c.kind.vt(), held);
                    let takes = |v: &Stored| room.takes(measure(c.kind, v));
                    Pool::new(!held.is_empty(), values, &literal_pools[ti][j], takes)
                })
                .collect()
        })
        .collect();
    let constrained = fks.iter().any(|f| !f.is_empty()) || constraint_pools.iter().flatten().any(|p| p.held);
    let constraint_trials = if constrained { cfg.trials / 4 } else { 0 };
    timing.constraint_trials = constraint_trials;

    let mut full_rng = StdRng::seed_from_u64(cfg.seed);
    let mut small_rng = StdRng::seed_from_u64(cfg.seed ^ SMALL_STREAM);
    let mut literal_rng = StdRng::seed_from_u64(cfg.seed ^ LITERAL_STREAM);
    let mut special_rng = StdRng::seed_from_u64(cfg.seed ^ SPECIAL_STREAM);
    let mut dense_rng = StdRng::seed_from_u64(cfg.seed ^ DENSE_STREAM);
    let mut constraint_rng = StdRng::seed_from_u64(cfg.seed ^ CONSTRAINT_STREAM);
    let small_trials = cfg.trials / 4;
    // Set once a special trial has run into the statement's deadline: the rest are skipped.
    // And the same for the constraint trials.
    let mut special_over = false;
    let mut constraint_over = false;
    // What the trials before the constraint trials found, which those leave as it is.
    let mut before: Option<(Option<String>, usize, usize, usize)> = None;
    let mut last_err: Option<String> = None;
    let mut ok_trials = 0usize;
    // The trials on which a side's result changed with the order its rows were read in.
    let mut unsettled = 0usize;
    // The first instance on which the two sides returned the same rows as two lists, where the
    // caller says how each is sorted (`sort`).
    let mut unordered: Option<String> = None;
    // A further round is over at its own time, where that is sooner ([`crate::fuzz::Further`]).
    let until = Instant::now() + PAIR_BUDGET;
    let until = cfg.further.and_then(|f| f.until).map_or(until, |t| t.min(until));

    for i in 0..timing.trials + constraint_trials {
        let literal = (ordinary..ordinary + literal_trials).contains(&i);
        let dense = (ordinary + literal_trials..ordinary + literal_trials + dense_trials).contains(&i);
        let special = (ordinary + literal_trials + dense_trials..timing.trials).contains(&i);
        // A constraint trial counts toward nothing the verdict rests on: it is not one of the
        // trials that ran, what it raises is not reported, and where it cannot go on, the pair
        // is answered as the trials before it left it. None is begun where a special trial ran
        // into the statement's deadline, since a statement one value keeps running may be kept
        // running by another, nor where no trial was compared: the pair's verdict is then what
        // those raised, which is no verdict to turn into a counterexample.
        let constraint = i >= timing.trials;
        if special && special_over {
            continue;
        }
        if constraint && (special_over || constraint_over || ok_trials == 0) {
            continue;
        }
        if Instant::now() >= until {
            if !constraint {
                last_err = Some(format!(
                    "the pair's trials were not through in {} s: the rest were not run",
                    PAIR_BUDGET.as_secs()
                ));
            }
            break;
        }
        if constraint && before.is_none() {
            before = Some((last_err.clone(), ok_trials, unsettled, timing.uncomparable));
        }
        let small = i < ordinary && i % 5 == 4 && i / 5 < small_trials;
        let t_trial = Instant::now();
        let rng: &mut StdRng = if constraint {
            &mut constraint_rng
        } else if special {
            &mut special_rng
        } else if dense {
            &mut dense_rng
        } else if literal {
            &mut literal_rng
        } else if small {
            &mut small_rng
        } else {
            &mut full_rng
        };
        let pools = if special {
            Some(&special_pools)
        } else if literal || dense {
            Some(&literal_pools)
        } else {
            None
        };
        let share = if dense { 0.9 } else { 0.5 };
        // A constraint trial draws its rows as it loads them, below.
        let rowdata: Vec<Vec<Vec<Stored>>> = if constraint {
            Vec::new()
        } else {
            tables
                .iter()
                .enumerate()
                .map(|(ti, t)| {
                    let size = if small { small_size(rng, cfg.nrows) } else { cfg.nrows };
                    let mut rows: Vec<Vec<Stored>> = Vec::with_capacity(size);
                    let mut past = 0usize;
                    for _ in 0..size {
                        let mut row: Vec<Stored> = t
                            .cols
                            .iter()
                            .zip(&t.model.cols)
                            .enumerate()
                            .map(|(j, (c, m))| match pools.map(|p| &p[ti][j]) {
                                Some(pool) if !pool.is_empty() && rng.random_bool(share) => {
                                    pool.choose(rng).cloned().unwrap_or(Stored::Null)
                                }
                                _ => draw(c.kind, m, rng),
                            })
                            .collect();
                        if cfg.further.is_some() {
                            t.model.widen(&rows, &mut row, &Stored::Null, rng, |j| past_domain(t, j, &mut past));
                        }
                        rows.push(row);
                    }
                    rows
                })
                .collect()
        };
        if let Err(e) = db.own("BEGIN") {
            if constraint {
                break;
            }
            return Verdict::Error(e.msg);
        }
        let loaded = if constraint {
            match load_referring(db, tables, &constraint_pools, &fks, cfg, rng) {
                // The rows are among each table's own, though not among the ones the verdict
                // rests on: a table these trials got a row into was not empty on every instance
                // the pair was run on ([`Timing::caveat`]).
                Some((drawn, kept)) => {
                    for (t, (drawn, kept)) in tables.iter().zip(drawn.iter().zip(&kept)) {
                        let by_table = timing.rows_by_table.entry(t.name.clone()).or_default();
                        by_table.0 += drawn;
                        by_table.1 += kept;
                    }
                    held(db, tables)
                }
                None => {
                    let _ = db.own("ROLLBACK");
                    break;
                }
            }
        } else {
            load(db, tables, &rowdata, timing)
        };
        let rows = match loaded {
            Load::Held(rows) => rows,
            Load::Untyped(why) => {
                let _ = db.own("ROLLBACK");
                if !special {
                    last_err = Some(why);
                }
                continue;
            }
            Load::End(_) if constraint => {
                let _ = db.own("ROLLBACK");
                break;
            }
            Load::End(verdict) => return verdict,
        };
        let ran = run_trial(db, tables, &rows, &side_a.body, &side_b.body, &compared);
        if let Err(e) = db.own("ROLLBACK") {
            if constraint {
                break;
            }
            return Verdict::Error(e.msg);
        }
        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
        let trial = match ran {
            Ok(trial) => trial,
            // Whatever a constraint trial raises, it says nothing of the pair. One that ran
            // into the statement's deadline ends them: a value a `CHECK` lets in, far from the
            // small domains, can keep a statement running as a special value can.
            Err(e) if constraint => {
                constraint_over |= e.end == End::Timeout;
                continue;
            }
            Err(e) if e.msg.starts_with(CLOCK) => return Verdict::NotComparable(e.msg),
            Err(Raised { end: End::Denied(denied), .. }) => return denied.verdict(),
            Err(e) => {
                if e.end == End::Timeout {
                    // A special value can keep a statement running (a recursion that counts down
                    // to a zero a negative number never reaches), which says nothing of the pair.
                    if special {
                        special_over = true;
                        continue;
                    }
                    return Verdict::Error(e.msg);
                }
                // What a special value raises is not the run's last error.
                if !special {
                    last_err = Some(e.msg);
                }
                continue;
            }
        };
        if !trial.settled {
            unsettled += 1;
            last_err = Some(
                "a side returned another result when its rows were read in another order: the trial was not compared"
                    .to_string(),
            );
            continue;
        }
        ok_trials += 1;
        let (ra, rb) = (&trial.a, &trial.b);
        // A trial that may not compare the values still compares how many rows there are.
        let found = match trial.sizes {
            true if sizes_differ(ra, rb) => Bags::Differ,
            true => Bags::Same,
            false => bags(ra, rb),
        };
        match found {
            Bags::Differ => return Verdict::NotEquivalent(describe(tables, &rows)),
            Bags::Unsettled => {
                timing.uncomparable += 1;
                last_err = Some(format!(
                    "uncomparable: results of more than {MOST_MATCHED} rows with floats whose last digits differ"
                ));
            }
            // The same rows: are they the same list? Read once per pair, on the first trial
            // that tells the two lists apart; the trials go on, since one that tells the rows
            // apart is the stronger finding.
            Bags::Same if !trial.sizes && unordered.is_none() => {
                for (sorted_side, other, keys, own, theirs) in
                    [("A", "B", &sort[0], ra, rb), ("B", "A", &sort[1], rb, ra)]
                {
                    let Some(keys) = keys else { continue };
                    if out_of_order(own, theirs, keys) {
                        unordered = Some(order_witness(sorted_side, other, keys, &describe(tables, &rows)));
                        break;
                    }
                }
            }
            Bags::Same => {}
        }
    }
    // A constraint trial adds a counterexample or nothing: what the earlier trials found stands.
    if let Some((err, ok, unsettled_before, uncomparable)) = before {
        (last_err, ok_trials, unsettled) = (err, ok, unsettled_before);
        timing.uncomparable = uncomparable;
    }
    // No trial told the rows apart, and one told the two lists apart.
    if let Some(witness) = unordered {
        return Verdict::NotEquivalentOrder(witness);
    }
    match (ok_trials, last_err) {
        // Every trial that ran returned what the order of the rows chose.
        (0, Some(_)) if unsettled > 0 => Verdict::NondetSkip,
        (0, Some(e)) => Verdict::Error(e),
        (_, Some(e)) => Verdict::NoCounterexamplePartial { ok: ok_trials, last_err: e },
        (_, None) => Verdict::NoCounterexample,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pair's database with `ddl` run, and its tables.
    fn database(s: &Session, ddl: &str) -> (Db, Vec<Loaded>) {
        let mut db = Db::open(s, Config::default()).expect("a database");
        for st in read_ddl(ddl).unwrap_or_else(|v| panic!("{}", v.label())) {
            db.held(Mode::Ddl, |conn| conn.execute(&st, [])).unwrap_or_else(|e| panic!("{st}: {}", e.msg));
        }
        let tables = catalog(&db).unwrap_or_else(|v| panic!("{}", v.label()));
        db.gate().tables = tables.iter().map(|t| t.name.to_lowercase()).collect();
        (db, tables)
    }

    fn query(sql: &str) -> Query {
        match read_query(sql).map(|side| side.stmt) {
            Ok(Statement::Query(q)) => *q,
            Ok(other) => panic!("{sql}: {other}"),
            Err(v) => panic!("{sql}: {}", v.label()),
        }
    }

    fn one(conn: &Connection, sql: &str) -> Cell {
        read(conn, sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}")).remove(0).remove(0)
    }

    /// The settings a statement's meaning rests on are the ones this build of SQLite opens a
    /// connection with, so setting them changes nothing here and holds them on a build that
    /// opens one otherwise; and each reads back as it was set.
    #[test]
    fn the_settings_are_the_ones_sqlite_ships_with_but_for_foreign_keys() {
        let fresh = Connection::open_in_memory().expect("open");
        let set = connect().expect("open");
        for (setting, value) in SETTINGS.iter().chain(OWN_SETTINGS) {
            assert_eq!(set.db_config(*setting).ok(), Some(*value), "{setting:?}");
        }
        for (setting, value) in SETTINGS {
            assert_eq!(fresh.db_config(*setting).ok(), Some(*value), "{setting:?} on a connection as opened");
        }
        // The crate that compiles SQLite turns foreign keys on; SQLite itself ships with them off.
        assert_eq!(one(&set, "PRAGMA foreign_keys"), Cell::Int(1));
        for (pragma, value) in [
            ("encoding", Cell::Text(b"UTF-8".to_vec())),
            ("ignore_check_constraints", Cell::Int(0)),
            ("defer_foreign_keys", Cell::Int(0)),
            ("recursive_triggers", Cell::Int(0)),
            ("automatic_index", Cell::Int(1)),
            ("query_only", Cell::Int(0)),
            ("reverse_unordered_selects", Cell::Int(0)),
        ] {
            assert_eq!(one(&set, &format!("PRAGMA {pragma}")), value, "{pragma}");
            assert_eq!(one(&fresh, &format!("PRAGMA {pragma}")), value, "{pragma} on a connection as opened");
        }
        assert_eq!(one(&set, "PRAGMA temp_store"), Cell::Int(2));
        // What the settings come to: `LIKE` without case, `"x"` a string.
        assert_eq!(one(&set, "SELECT 'a' LIKE 'A'"), Cell::Int(1));
        assert_eq!(one(&set, "SELECT \"no such column\""), Cell::Text(b"no such column".to_vec()));
        // And what the build comes to: SQLite's mathematical functions, which the crate that
        // compiles SQLite leaves out unless the build asks (`LIBSQLITE3_FLAGS`).
        assert_eq!(one(&set, "SELECT sqlite_compileoption_used('ENABLE_MATH_FUNCTIONS')"), Cell::Int(1), "{NO_MATH}");
        assert_eq!(one(&set, "SELECT sqrt(4)"), Cell::Real(2.0));
        assert_eq!(one(&set, "SELECT ceil(1.5)"), Cell::Real(2.0));
        assert_eq!(one(&set, "SELECT floor(-1.5)"), Cell::Real(-2.0));
        assert_eq!(one(&set, "SELECT ceil(3)"), Cell::Int(3));
        assert_eq!(one(&set, "SELECT sqrt(-1)"), Cell::Null);
        assert!(read(&set, "ATTACH DATABASE ':memory:' AS other", &[]).is_err());
        assert_eq!(version(), Ok(VERSION));
    }

    /// Every function this SQLite has is one a side may call, one it is refused for by name, or
    /// one left out by name here: a function a later SQLite adds is none of them, and fails this
    /// test before it is taken for a function of its arguments.
    #[test]
    fn every_function_of_this_sqlite_is_listed_or_left_out_by_name() {
        const DETERMINISTIC: i64 = 0x800;
        // JSON, full-text search and R-tree, and what belongs to them.
        let left_out = |name: &str| {
            ["json", "fts", "rtree"].iter().any(|prefix| name.starts_with(prefix))
                || ["->", "->>", "bm25", "highlight", "match", "matchinfo", "offsets", "optimize", "snippet", "subtype"]
                    .contains(&name)
        };
        let dates: Vec<&str> = DATE_FUNCS.iter().map(|(name, ..)| *name).collect();
        let allowed = |name: &str| {
            KNOWN_FUNCS.contains(&name) || MATH_FUNCS.contains(&name) || AGGREGATES.contains(&name) || dates.contains(&name)
        };
        let refused = |name: &str| NONDET_FUNCS.contains(&name) || SESSION_FUNCS.contains(&name) || CLOCK_FUNCS.contains(&name);
        // As SQLite opens a connection: before this engine puts its own date functions on one.
        let conn = connect().expect("open");
        let listed = read(&conn, "SELECT name, type, flags FROM pragma_function_list", &[]).expect("the functions");
        let mut names = BTreeSet::new();
        for row in &listed {
            let (name, class, flags) = (text_of(&row[0]), text_of(&row[1]), int_of(&row[2]));
            assert!(
                [allowed(&name), refused(&name), left_out(&name)].iter().filter(|x| **x).count() == 1,
                "`{name}` is in no list, or in two"
            );
            if class == "s" {
                assert_eq!(flags & DETERMINISTIC != 0, allowed(&name) || left_out(&name) && flags & DETERMINISTIC != 0, "`{name}`: {flags:#x}");
            }
            names.insert(name);
        }
        // And each name listed is a function of this SQLite.
        for name in KNOWN_FUNCS.iter().chain(AGGREGATES).chain(&dates).chain(NONDET_FUNCS).chain(SESSION_FUNCS).chain(CLOCK_FUNCS) {
            assert!(names.contains(*name), "`{name}` is no function of SQLite {VERSION}");
        }
        // The mathematical ones are there only in a SQLite compiled with them.
        for name in MATH_FUNCS {
            assert!(names.contains(*name), "`{name}` is no function of this build's SQLite {VERSION}: {NO_MATH}");
        }
        let gate = Gate { mode: Mode::Side, tables: BTreeSet::new(), denied: None };
        assert_eq!(gate.function("ABS"), None);
        assert_eq!(gate.function("CEIL"), None);
        assert_eq!(gate.function("Random"), Some(Denied::Nondet("random".to_string())));
        assert_eq!(gate.function("json"), Some(Denied::Unknown("json".to_string())));
    }

    #[test]
    fn a_columns_kind_is_its_declared_types_by_sqlites_rule() {
        for (declared, kind) in [
            ("INTEGER", Some(Kind::Integer)),
            ("int", Some(Kind::Integer)),
            ("BIGINT", Some(Kind::Integer)),
            ("UNSIGNED BIG INT", Some(Kind::Integer)),
            ("TINYINT(1)", Some(Kind::Integer)),
            // `INT` anywhere, before anything else is asked.
            ("POINT", Some(Kind::Integer)),
            ("INTERVAL", Some(Kind::Integer)),
            ("CHARINT", Some(Kind::Integer)),
            ("TEXT", Some(Kind::Text)),
            ("VARCHAR(255)", Some(Kind::Text)),
            ("NVARCHAR(10)", Some(Kind::Text)),
            ("CHARACTER(20)", Some(Kind::Text)),
            ("CLOB", Some(Kind::Text)),
            ("REAL", Some(Kind::Real)),
            ("FLOAT", Some(Kind::Real)),
            ("DOUBLE PRECISION", Some(Kind::Real)),
            // `CHAR` before `DOUB`, as SQLite asks.
            ("DOUBLECHAR", Some(Kind::Text)),
            ("DATE", Some(Kind::Date)),
            ("date", Some(Kind::Date)),
            ("DATETIME", Some(Kind::DateTime)),
            ("TIMESTAMP", Some(Kind::DateTime)),
            ("TIMESTAMP(6)", Some(Kind::DateTime)),
            ("NUMERIC", None),
            ("DECIMAL(10,5)", None),
            ("BOOLEAN", None),
            ("BLOB", None),
            ("", None),
            ("  ", None),
            ("JSON", None),
            ("TIME", None),
            ("DATES", None),
            ("YEAR", None),
            // `BLOB` before `REAL`.
            ("REALBLOB", None),
        ] {
            assert_eq!(kind_of(declared), kind, "{declared:?}");
        }
        // And SQLite agrees: a value of the kind is stored as the class the kind holds.
        let s = Session::open().expect("the engine");
        let (mut db, tables) = database(
            &s,
            "CREATE TABLE t (a POINT, b DOUBLECHAR, c DOUBLE PRECISION, d DATE, e TIMESTAMP(6), f UNSIGNED BIG INT)",
        );
        let row = vec![
            Stored::Integer(7),
            Stored::Text("7".to_string()),
            Stored::Real(7.0),
            Stored::Text("2020-01-01".to_string()),
            Stored::Text("2020-01-01 00:00:00".to_string()),
            Stored::Integer(i64::MAX),
        ];
        match load(&mut db, &tables, &[vec![row]], &mut Timing::default()) {
            Load::Held(rows) => assert_eq!(rows[0].len(), 1),
            Load::Untyped(why) => panic!("{why}"),
            Load::End(v) => panic!("{}", v.label()),
        }
        // What is not of the kind is found when it is read back.
        let (mut db, tables) = database(&s, "CREATE TABLE t (d DATE, f REAL)");
        for (row, found) in [
            (vec![Stored::Text("2020".to_string()), Stored::Null], true),
            (vec![Stored::Text("1e3".to_string()), Stored::Null], true),
            (vec![Stored::Null, Stored::Text("abc".to_string())], true),
            (vec![Stored::Text(" 2020-01-01".to_string()), Stored::Real(1.0)], false),
            // A float column stores an integer as the float.
            (vec![Stored::Null, Stored::Integer(1)], false),
        ] {
            db.own("BEGIN").expect("begin");
            let got = load(&mut db, &tables, &[vec![row.clone()]], &mut Timing::default());
            assert_eq!(matches!(got, Load::Untyped(_)), found, "{row:?}");
            db.own("ROLLBACK").expect("rollback");
        }
        assert!(s.as_text("2020-01-01") && s.as_text("") && s.as_text("abc") && s.as_text("1 2"));
        for number in ["2020", " 12 ", "1e3", "-0.5", "+7"] {
            assert!(!s.as_text(number), "{number:?}");
        }
        // A number in hexadecimal is one in a statement and not in a string.
        assert!(s.as_text("0x10"));
    }

    #[test]
    fn the_tables_are_read_back_as_sqlite_holds_them() {
        let s = Session::open().expect("the engine");
        let (_, tables) = database(
            &s,
            "CREATE TABLE Child (Id INTEGER PRIMARY KEY, P INT REFERENCES parent (id), u TEXT UNIQUE, n TEXT NOT NULL); \
             CREATE TABLE parent (id INT PRIMARY KEY, a INT, b INT, UNIQUE (a, b)); \
             CREATE TABLE w (k TEXT, v REAL, PRIMARY KEY (k)) WITHOUT ROWID; \
             CREATE UNIQUE INDEX parent_b ON parent (b); CREATE UNIQUE INDEX part ON parent (a) WHERE b > 0; \
             CREATE UNIQUE INDEX expr ON parent (a + 1); CREATE INDEX plain ON parent (a)",
        );
        // Parents first.
        let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["parent", "Child", "w"]);
        let table = |name: &str| tables.iter().find(|t| t.name == name).expect("the table");
        let notnull = |name: &str| -> Vec<bool> { table(name).model.cols.iter().map(|c| c.notnull).collect() };
        let keys = |name: &str| {
            let mut keys = table(name).model.keys.clone();
            keys.sort();
            keys
        };
        // The rowid is never NULL; a key that is not the rowid may be; one of a table without a
        // rowid is not.
        assert_eq!(notnull("Child"), [true, false, false, true]);
        assert_eq!(notnull("parent"), [false, false, false]);
        assert_eq!(notnull("w"), [true, false]);
        assert_eq!(keys("Child"), [vec!["id".to_string()], vec!["u".to_string()]]);
        assert_eq!(keys("parent"), [vec!["a".to_string(), "b".to_string()], vec!["b".to_string()], vec!["id".to_string()]]);
        assert_eq!(keys("w"), [vec!["k".to_string()]]);
        assert_eq!(table("Child").cols[0].name, "Id");
        assert_eq!(table("Child").model.cols[0].name, "id");
        assert_eq!(table("Child").parents, BTreeSet::from(["parent".to_string()]));
    }

    #[test]
    fn the_ddl_is_tables_and_indexes() {
        let read = |ddl: &str| read_ddl(ddl).map_err(|v| v.label());
        assert_eq!(
            read("CREATE TABLE t (a INT); -- c\nCREATE UNIQUE INDEX i ON t (a);\nDROP INDEX i; drop table t"),
            Ok(vec![
                "CREATE TABLE t (a INT)".to_string(),
                "CREATE UNIQUE INDEX i ON t (a)".to_string(),
                "DROP INDEX i".to_string(),
                "drop table t".to_string()
            ])
        );
        assert_eq!(read("  ;; "), Ok(Vec::new()));
        // A `SELECT` in parentheses is a `CHECK`'s or a default's, and SQLite's to refuse.
        assert!(read("CREATE TABLE t (a INT CHECK (a IN (SELECT 1)))").is_ok());
        for ddl in [
            "CREATE VIEW v AS SELECT 1",
            "CREATE TEMP TABLE t (a INT)",
            "CREATE TEMPORARY TABLE t (a INT)",
            "CREATE VIRTUAL TABLE t USING fts5 (a)",
            "CREATE TRIGGER g AFTER INSERT ON t BEGIN SELECT 1; END",
            "CREATE TABLE t AS SELECT 1 AS a",
            "CREATE TABLE t (a INT) ; CREATE TABLE u AS WITH q AS (SELECT 1) SELECT * FROM q",
            "CREATE TABLE main.t (a INT)",
            "CREATE TABLE t (a TEXT COLLATE NOCASE)",
            "CREATE INDEX i ON t (a COLLATE NOCASE)",
            "ALTER TABLE t ADD COLUMN b INT",
            "INSERT INTO t VALUES (1)",
            "PRAGMA foreign_keys = OFF",
            "ATTACH ':memory:' AS x",
            "VACUUM",
            "CREATE TABLE t (a INT DEFAULT ?)",
            "SELECT 1",
        ] {
            let got = read(ddl);
            assert!(got.as_ref().is_err_and(|e| e.starts_with("NOT-COMPARABLE:ddl: ")), "{ddl}: {got:?}");
        }
    }

    #[test]
    fn two_results_are_compared_as_bags_under_sqlites_equality() {
        let int = Cell::Int;
        let real = Cell::Real;
        let text = |t: &str| Cell::Text(t.as_bytes().to_vec());
        assert!(same(&int(1), &real(1.0)) && same(&real(0.0), &real(-0.0)) && same(&Cell::Null, &Cell::Null));
        assert!(!same(&int(1), &text("1")) && !same(&Cell::Null, &int(0)) && !same(&text("a"), &text("A")));
        assert!(!same(&text("a"), &Cell::Blob(b"a".to_vec())));
        assert!(same(&real(0.1 + 0.2), &real(0.3)) && !same(&real(0.3), &real(0.300001)));
        assert!(same(&real(f64::INFINITY), &real(f64::INFINITY)) && !same(&real(f64::INFINITY), &real(1e308)));
        assert!(!same(&int(i64::MAX), &int(i64::MAX - 1)));

        let rows = |cells: &[Cell]| -> Vec<Row> { cells.iter().map(|c| vec![c.clone()]).collect() };
        assert_eq!(bags(&rows(&[int(1), int(2)]), &rows(&[int(2), int(1)])), Bags::Same);
        assert_eq!(bags(&rows(&[int(1), int(1)]), &rows(&[int(1), int(2)])), Bags::Differ);
        assert_eq!(bags(&rows(&[int(1)]), &rows(&[int(1), int(1)])), Bags::Differ);
        assert_eq!(bags(&rows(&[int(1), text("1"), Cell::Null]), &rows(&[Cell::Null, real(1.0), text("1")])), Bags::Same);
        assert_eq!(bags(&[], &[]), Bags::Same);
        assert_eq!(bags(&[vec![int(1)]], &[vec![int(1), int(1)]]), Bags::Differ);
        // Two large integers that are one float are still two integers.
        let big = 1i64 << 60;
        assert_eq!(bags(&rows(&[int(big), int(big + 1), real(0.5)]), &rows(&[int(big + 1), int(big), real(0.5)])), Bags::Same);
        assert_eq!(bags(&rows(&[int(big), int(big), real(0.5)]), &rows(&[int(big + 1), int(big), real(0.5)])), Bags::Differ);
        // Floats whose last digits differ sort apart beside another column, and are matched.
        let (x, y) = (0.1 + 0.2, 0.3);
        let a = vec![vec![real(x), int(1)], vec![real(y), int(2)]];
        let b = vec![vec![real(y), int(1)], vec![real(x), int(2)]];
        assert_eq!(bags(&a, &b), Bags::Same);
        let b = vec![vec![real(y), int(2)], vec![real(x), int(2)]];
        assert_eq!(bags(&a, &b), Bags::Differ);
        // A pairing the sorted order does not give: 5e-10 is 0 and 1e-9, which are not each other.
        let (lo, mid, hi) = (1.0, 1.0 + 6e-10, 1.0 + 1.2e-9);
        assert!(same(&real(lo), &real(mid)) && same(&real(mid), &real(hi)) && !same(&real(lo), &real(hi)));
        assert_eq!(bags(&rows(&[real(mid), real(hi)]), &rows(&[real(lo), real(mid)])), Bags::Same);
        assert_eq!(bags(&rows(&[real(hi), real(hi)]), &rows(&[real(lo), real(mid)])), Bags::Differ);
        // Past the size that is matched, a difference in the last digits is not settled.
        let many = |shift: f64| -> Vec<Row> { (0..=MOST_MATCHED).map(|i| vec![real(i as f64 * 1e-10 + shift)]).collect() };
        assert_eq!(bags(&many(0.0), &many(0.0)), Bags::Same);
        assert_ne!(bags(&many(0.0), &many(1.0)), Bags::Same);

        let keys = |columns: &[usize]| crate::SortKeys { columns: columns.to_vec(), width: 2 };
        let own = vec![vec![int(1), int(1)], vec![int(1), int(2)], vec![int(2), int(1)]];
        let tied = vec![vec![int(1), int(2)], vec![int(1), int(1)], vec![int(2), int(1)]];
        assert!(!out_of_order(&own, &tied, &keys(&[0])) && out_of_order(&own, &tied, &keys(&[0, 1])));
        // A float key is read with the tolerance, and no key after it.
        let own = vec![vec![real(x), int(1)], vec![real(y), int(2)]];
        let theirs = vec![vec![real(y), int(2)], vec![real(x), int(1)]];
        assert!(!out_of_order(&own, &theirs, &keys(&[0, 1])));
    }

    /// A side whose result is the order of its rows is found by running it on them in another:
    /// what no rule read is still not compared.
    #[test]
    fn a_side_whose_result_is_the_order_of_its_rows_is_not_settled() {
        let s = Session::open().expect("the engine");
        for ddl in ["CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)", "CREATE TABLE t (id INT, a INTEGER)"] {
            let (mut db, tables) = database(&s, ddl);
            let rows: Vec<Vec<Stored>> = (1..=3).map(|i| vec![Stored::Integer(i), Stored::Integer(i * 10)]).collect();
            let mut settled = |a: &str, b: &str| {
                db.own("BEGIN").expect("begin");
                let Load::Held(held) = load(&mut db, &tables, std::slice::from_ref(&rows), &mut Timing::default()) else {
                    panic!("the rows were not loaded")
                };
                let trial = run_trial(&mut db, &tables, &held, a, b, &Compared::Rows).unwrap_or_else(|e| panic!("{}", e.msg));
                db.own("ROLLBACK").expect("rollback");
                trial.settled
            };
            assert!(settled("SELECT a FROM t", "SELECT a FROM t ORDER BY a DESC"), "{ddl}");
            assert!(settled("SELECT a FROM t ORDER BY a LIMIT 1", "SELECT MIN(a) FROM t"), "{ddl}");
            assert!(!settled("SELECT a FROM t LIMIT 1", "SELECT MIN(a) FROM t"), "{ddl}");
            assert!(!settled("SELECT MIN(a) FROM t", "SELECT a FROM t LIMIT 1"), "{ddl}");
            assert!(!settled("SELECT a, COUNT(*) FROM t", "SELECT 1"), "{ddl}");
            assert!(!settled("SELECT GROUP_CONCAT(a) FROM t", "SELECT 1"), "{ddl}");
            assert!(!settled("SELECT (SELECT a FROM t)", "SELECT 1"), "{ddl}");
        }
    }

    #[test]
    fn a_statement_is_read_for_the_analysis_as_sqlite_reads_it() {
        let schema: Schema = [(
            "t".to_string(),
            Table {
                cols: ["id", "a", "s"]
                    .iter()
                    .map(|name| Column { name: (*name).to_string(), vt: VType::Integer, notnull: true, array: false, sequenced: false })
                    .collect(),
                keys: vec![vec!["id".to_string()]],
                ..Table::default()
            },
        )]
        .into();
        let read = |sql: &str| as_read(&Statement::Query(Box::new(query(sql))), &schema).to_string();
        // A name in double quotes is a string where it is nothing else.
        assert_eq!(read("SELECT \"a\", \"A\", \"b\" FROM t"), "SELECT \"a\", \"A\", 'b' FROM t");
        assert_eq!(read("SELECT a AS \"b\" FROM t ORDER BY \"b\""), "SELECT a AS \"b\" FROM t ORDER BY \"b\"");
        assert_eq!(read("SELECT \"x\".a, \"y\" FROM t AS x"), "SELECT \"x\".a, 'y' FROM t AS x");
        assert_eq!(read("WITH q (\"n\") AS (SELECT 1) SELECT \"n\", \"m\" FROM q"), "WITH q (\"n\") AS (SELECT 1) SELECT \"n\", 'm' FROM q");
        assert_eq!(read("SELECT `b`, [c] FROM t"), "SELECT `b`, [c] FROM t");
        // A subquery used as a value returns one row.
        assert_eq!(read("SELECT (SELECT a FROM t) FROM t"), "SELECT (SELECT a FROM t LIMIT 1) FROM t");
        assert_eq!(read("SELECT (SELECT a FROM t LIMIT 2) FROM t"), "SELECT (SELECT a FROM t LIMIT 2) FROM t");
        assert_eq!(read("SELECT (SELECT MAX(a) FROM t), (SELECT MAX(a) FROM t GROUP BY s)"), "SELECT (SELECT MAX(a) FROM t), (SELECT MAX(a) FROM t GROUP BY s LIMIT 1)");
        assert_eq!(
            read("SELECT a FROM t WHERE a IN (SELECT a FROM t) AND EXISTS (SELECT 1 FROM t) AND a = (SELECT (SELECT a FROM t))"),
            "SELECT a FROM t WHERE a IN (SELECT a FROM t) AND EXISTS (SELECT 1 FROM t) AND a = (SELECT (SELECT a FROM t LIMIT 1) LIMIT 1)"
        );

        let ctes = HashSet::new();
        let bare = |sql: &str| bare_columns(&query(sql), &schema, &ctes);
        for (sql, choice) in [
            ("SELECT a, s FROM t", Choice::Determined),
            ("SELECT a, COUNT(*) FROM t GROUP BY a", Choice::Determined),
            ("SELECT t.a, COUNT(*) FROM t GROUP BY a", Choice::Determined),
            ("SELECT s, COUNT(*) FROM t GROUP BY a", Choice::Cardinality),
            ("SELECT s, COUNT(*) FROM t", Choice::Cardinality),
            ("SELECT * FROM t GROUP BY a", Choice::Cardinality),
            ("SELECT * FROM t GROUP BY id", Choice::Determined),
            ("SELECT a, s FROM t GROUP BY id", Choice::Determined),
            ("SELECT COUNT(*) FROM t GROUP BY a ORDER BY s", Choice::Cardinality),
            ("SELECT s AS a FROM t GROUP BY a", Choice::Cardinality),
            ("SELECT s AS k FROM t GROUP BY k", Choice::Determined),
            ("SELECT s, a FROM t GROUP BY 2", Choice::Cardinality),
            ("SELECT s, a FROM t GROUP BY 1", Choice::Cardinality),
            ("SELECT s FROM t GROUP BY 1", Choice::Determined),
            ("SELECT s FROM t GROUP BY lower(s)", Choice::Cardinality),
            ("SELECT lower(s) FROM t GROUP BY s", Choice::Determined),
            ("SELECT DISTINCT s FROM t GROUP BY a", Choice::Unbounded),
            ("SELECT a FROM t GROUP BY a HAVING s > 1", Choice::Unbounded),
            ("SELECT s AS x FROM t GROUP BY a HAVING x > 1", Choice::Unbounded),
            ("SELECT a AS x FROM t GROUP BY a HAVING x > 1", Choice::Determined),
            ("SELECT 1 FROM (SELECT s FROM t GROUP BY a) q", Choice::Unbounded),
            ("SELECT a FROM t WHERE a IN (SELECT s FROM t GROUP BY a)", Choice::Unbounded),
            ("SELECT s FROM t GROUP BY a UNION ALL SELECT a FROM t", Choice::Cardinality),
            ("SELECT s FROM t GROUP BY a UNION SELECT a FROM t", Choice::Unbounded),
            // The row of the one `MIN` or `MAX`.
            ("SELECT s, MAX(id) FROM t", Choice::Determined),
            ("SELECT s, MAX(a) FROM t", Choice::Cardinality),
            ("SELECT a, MAX(a) FROM t", Choice::Determined),
            ("SELECT s, MAX(id) FROM t HAVING MAX(id) > 1", Choice::Determined),
            ("SELECT s, MAX(id), MIN(id) FROM t", Choice::Cardinality),
            ("SELECT s, MAX(id + 0) FROM t", Choice::Cardinality),
            ("SELECT s, MAX(DISTINCT id) FROM t", Choice::Cardinality),
            ("SELECT s, MAX(id, a) FROM t", Choice::Determined),
            ("SELECT s, COUNT(*), MAX(id, a) FROM t", Choice::Cardinality),
            // What a condition holds to a value, and a subquery's own columns.
            ("SELECT s, COUNT(*) FROM t WHERE s = 'x'", Choice::Determined),
            ("SELECT a, COUNT(*) FROM t WHERE id = 3", Choice::Determined),
            ("SELECT a, (SELECT COUNT(*) FROM t AS u WHERE u.s = t.a) FROM t GROUP BY a", Choice::Determined),
            ("SELECT a, (SELECT COUNT(*) FROM t AS u WHERE u.s = t.s) FROM t GROUP BY a", Choice::Cardinality),
            ("SELECT a FROM t GROUP BY a HAVING COUNT(*) > (SELECT COUNT(*) FROM t WHERE s = 1)", Choice::Determined),
            ("SELECT a FROM t GROUP BY a HAVING COUNT(*) > (SELECT COUNT(*) FROM (SELECT 1 AS one) q WHERE s = 1)", Choice::Unbounded),
            // No closure is read over an outer join: a key as it is written, and nothing more.
            ("SELECT t.a, COUNT(*) FROM t LEFT JOIN t AS u ON u.id = t.a GROUP BY t.a", Choice::Determined),
            ("SELECT t.id, t.a FROM t LEFT JOIN t AS u ON u.id = t.a GROUP BY t.id", Choice::Cardinality),
            // An aggregate of the enclosing query, in a subquery.
            ("SELECT a, (SELECT MAX(t.s) FROM t AS u) FROM t", Choice::Unbounded),
            ("SELECT a, (SELECT MAX(u.s) FROM t AS u) FROM t", Choice::Determined),
            ("SELECT a, (SELECT COUNT(*) FROM t AS u) FROM t", Choice::Determined),
        ] {
            assert_eq!(bare(sql), choice, "{sql}");
        }
        let joined = |sql: &str| arbitrary_aggregates(&query(sql));
        for (sql, choice) in [
            ("SELECT COUNT(*), MAX(s) FROM t", Choice::Determined),
            ("SELECT GROUP_CONCAT(s) FROM t", Choice::Cardinality),
            ("SELECT a, group_concat(s, '; ') FROM t GROUP BY a", Choice::Cardinality),
            ("SELECT STRING_AGG(s, ',') FROM t", Choice::Cardinality),
            ("SELECT GROUP_CONCAT('x'), GROUP_CONCAT('x', ',') FROM t", Choice::Determined),
            ("SELECT DISTINCT GROUP_CONCAT(s) FROM t GROUP BY a", Choice::Unbounded),
            ("SELECT a FROM t GROUP BY a HAVING GROUP_CONCAT(s) = 'x'", Choice::Unbounded),
            ("SELECT a FROM t WHERE s = (SELECT GROUP_CONCAT(s) FROM t)", Choice::Unbounded),
            ("SELECT a FROM t GROUP BY a ORDER BY GROUP_CONCAT(s)", Choice::Unbounded),
        ] {
            assert_eq!(joined(sql), choice, "{sql}");
        }
    }

    #[test]
    fn a_sides_own_limit_is_asked_about_with_every_column_as_a_last_key() {
        let schema: Schema = [(
            "t".to_string(),
            Table {
                cols: ["id", "a", "s"]
                    .iter()
                    .map(|name| Column { name: (*name).to_string(), vt: VType::Integer, notnull: true, array: false, sequenced: false })
                    .collect(),
                keys: vec![vec!["id".to_string()]],
                ..Table::default()
            },
        )]
        .into();
        let asked = |sql: &str, width: usize| {
            let side = read_query(sql).unwrap_or_else(|v| panic!("{sql}: {}", v.label()));
            tiebreaks(&side, width, &schema)
        };
        let both = |up: &str, down: &str| Some([up.to_string(), down.to_string()]);
        assert_eq!(
            asked("SELECT s FROM t ORDER BY a DESC LIMIT 1;", 1),
            both("SELECT s FROM t ORDER BY a DESC , 1 ASC LIMIT 1", "SELECT s FROM t ORDER BY a DESC , 1 DESC LIMIT 1")
        );
        assert_eq!(
            asked("SELECT s, a FROM t limit 2", 2),
            both("SELECT s, a FROM t ORDER BY 1 ASC, 2 ASC limit 2", "SELECT s, a FROM t ORDER BY 1 DESC, 2 DESC limit 2")
        );
        assert_eq!(
            asked("SELECT a FROM t UNION ALL SELECT id FROM t ORDER BY 1 -- the least\nLIMIT 3", 1),
            both(
                "SELECT a FROM t UNION ALL SELECT id FROM t ORDER BY 1 -- the least\n, 1 ASC LIMIT 3",
                "SELECT a FROM t UNION ALL SELECT id FROM t ORDER BY 1 -- the least\n, 1 DESC LIMIT 3"
            )
        );
        assert!(asked("SELECT a, COUNT(*) FROM t GROUP BY a ORDER BY COUNT(*) DESC LIMIT 1", 2).is_some());
        assert!(asked("SELECT DISTINCT a AS x, s FROM t ORDER BY x, (s), 2 LIMIT 1", 2).is_some());
        for (sql, why) in [
            ("SELECT s FROM t ORDER BY a", "no LIMIT"),
            ("SELECT s FROM t ORDER BY a LIMIT 1 OFFSET 1", "an OFFSET"),
            ("SELECT s FROM t ORDER BY a LIMIT 1, 2", "an offset"),
            ("SELECT s FROM t ORDER BY a LIMIT 1 + 1", "a count that is computed"),
            ("SELECT s FROM t ORDER BY a LIMIT (SELECT 1)", "a count that is a subquery"),
            ("SELECT s FROM t WHERE a IN (SELECT a FROM t ORDER BY s LIMIT 1)", "a LIMIT that is not its own"),
            ("SELECT s FROM (SELECT s, a FROM t LIMIT 2) x ORDER BY a LIMIT 1", "a cut below it"),
            ("SELECT DISTINCT s FROM t ORDER BY a LIMIT 1", "a key DISTINCT does not return"),
            ("SELECT s, COUNT(*) FROM t GROUP BY a ORDER BY a LIMIT 1", "a column outside the GROUP BY"),
            ("SELECT (SELECT s FROM t) FROM t ORDER BY a LIMIT 1", "a subquery that returns its first row"),
        ] {
            assert_eq!(asked(sql, 1), None, "{sql}: {why}");
        }
        // Rows of two widths are two results, and no rows are no rows.
        let row = |cells: &[i64]| -> Row { cells.iter().map(|c| Cell::Int(*c)).collect() };
        assert!(sizes_differ(&[row(&[1])], &[row(&[1, 2])]) && sizes_differ(&[row(&[1])], &[]));
        assert!(!sizes_differ(&[row(&[1])], &[row(&[2])]) && !sizes_differ(&[], &[]));
    }

    #[test]
    fn a_side_is_one_select_with_no_parameter() {
        for sql in [
            "SELECT a, b FROM t LIMIT 1, 2",
            "SELECT `a`, [b], \"c\" FROM `t` WHERE b == 'x' AND c IS NOT 1",
            "WITH q AS (SELECT a FROM t) SELECT * FROM q",
            "SELECT a FROM t UNION ALL SELECT b FROM u ORDER BY 1 LIMIT 3",
            "SELECT IIF(a > 1, 'x', 'y'), IFNULL(a, 0), a || 'x', CAST(a AS REAL) / 2, a GLOB 'x*' FROM t",
            "SELECT strftime('%Y', d), date(d, '+1 day'), julianday(d) - julianday('2020-01-01') FROM t",
            "SELECT time(d, 'subsec'), strftime('subsec', d, 'subsecond') FROM t",
            "VALUES (1, 2)",
            "SELECT a FROM t;",
        ] {
            assert!(read_query(sql).is_ok(), "{sql}: {:?}", read_query(sql).err().map(|v| v.label()));
        }
        for (sql, why) in [
            ("SELECT a FROM other.t", "a table named with its database"),
            ("SELECT a FROM t WHERE a = ?", "parameters"),
            ("SELECT a FROM t WHERE a = ?2", "parameters"),
            ("SELECT a FROM t WHERE a = :x", "parameters"),
            ("SELECT a FROM t WHERE a = @x", "parameters"),
            ("SELECT a FROM t WHERE a = $x", "parameters"),
            ("SELECT a FROM t; SELECT b FROM t", "a side is 2 statements"),
            ("DELETE FROM t", "not a query"),
            ("EXPLAIN SELECT a FROM t", "explain"),
            ("SELECT a COLLATE NOCASE FROM t", "collation"),
            ("SELECT * FROM generate_series(1, 3)", "a table that is a function's result"),
            ("SELECT date('now')", "clock"),
            ("SELECT datetime()", "clock"),
            ("SELECT strftime('%s')", "clock"),
            ("SELECT unixepoch('subsec')", "clock"),
            ("SELECT strftime('%f', ' SubSecond ')", "clock"),
            ("SELECT timediff(d, 'subsec') FROM t", "clock"),
            ("SELECT CURRENT_TIMESTAMP", "clock"),
            ("SELECT time(d, 'LocalTime') FROM t", "session"),
            ("SELECT $$x$$", "parameters"),
            ("SELECT 'x", "lex"),
        ] {
            let got = read_query(sql).err().map(|v| v.label()).unwrap_or_default();
            assert!(got.starts_with(&format!("NOT-COMPARABLE:{why}")), "{sql}: {got}");
        }
        assert_eq!(read_query("SELECT a FROM t ; ").map(|side| side.body).ok().as_deref(), Some("SELECT a FROM t"));
        assert_eq!(read_query("SELECT \"RowId\" FROM t").ok().and_then(|side| side.rowid).as_deref(), Some("rowid"));
    }

    #[test]
    fn the_pools_hold_what_the_pair_compares_a_column_with() {
        use literals::Lit;
        let s = Session::open().expect("the engine");
        let number = |n: &str| Lit::Number(n.to_string());
        let string = |t: &str| Lit::Text(t.to_string());
        let text = |t: &str| Stored::Text(t.to_string());
        assert_eq!(
            literal_pool(&s, Kind::Integer, &[number("5"), number("1.5"), string("7")], &[], &[]),
            [4, 5, 6, 7, 8, 1, 2].map(Stored::Integer)
        );
        assert_eq!(
            literal_pool(&s, Kind::Integer, &[number("9223372036854775807")], &[], &[]),
            [i64::MAX - 1, i64::MAX].map(Stored::Integer)
        );
        assert_eq!(
            literal_pool(&s, Kind::Real, &[number("5"), string("x"), string("0.5")], &[], &[]),
            [5.0, 4.0, 6.0, 0.5, -0.5, 1.5].map(Stored::Real)
        );
        assert_eq!(
            literal_pool(&s, Kind::Text, &[number("5"), string("x")], &[], &["aB".to_string()]),
            [text("5"), text("x"), text("aB"), text("AB"), text("ab")]
        );
        assert_eq!(
            literal_pool(&s, Kind::Date, &[string("2020-03-01"), string("2020"), number("7")], &[], &[]),
            ["2020-03-01", "2020-02-29", "2020-03-02", "2020-01-01", "2020-12-31", "2020-06-15", "2019-12-31", "2021-01-01"]
                .map(text)
        );
        assert_eq!(
            literal_pool(&s, Kind::DateTime, &[string("2020-03-01 10:00:00")], &[], &[]),
            [text("2020-03-01 10:00:00"), text("2020-02-29 10:00:00"), text("2020-03-02 10:00:00")]
        );
        // A part of a date stands for dates, in a column of dates and in one of strings.
        assert_eq!(dates_of("2014"), ["2014-01-01", "2014-12-31", "2014-06-15", "2013-12-31", "2015-01-01"]);
        assert_eq!(dates_of("2014-01"), ["2014-01-01", "2014-01-28", "2013-12-28", "2014-02-01"]);
        assert_eq!(dates_of("2014-12"), ["2014-12-01", "2014-12-28", "2014-11-28", "2015-01-01"]);
        assert_eq!(dates_of("05"), ["2020-05-15", "2020-01-05"]);
        assert_eq!(dates_of("31"), ["2020-01-31"]);
        for none in ["", "x", "0999", "20140", "2014-13", "32", "5", "2014-01-01"] {
            assert!(dates_of(none).is_empty(), "{none}");
        }
        assert_eq!(
            literal_pool(&s, Kind::Date, &[string("2014")], &[], &[]),
            ["2014-01-01", "2014-12-31", "2014-06-15", "2013-12-31", "2015-01-01"].map(text)
        );
        assert_eq!(
            literal_pool(&s, Kind::DateTime, &[number("2014")], &[], &["2014-05".to_string()]),
            [
                "2014-05", "2014-01-01 00:00:00", "2014-01-01", "2014-12-31 00:00:00", "2014-12-31", "2014-06-15 00:00:00",
                "2014-06-15", "2013-12-31 00:00:00", "2013-12-31", "2015-01-01 00:00:00", "2015-01-01",
                "2014-05-01 00:00:00", "2014-05-01", "2014-05-28 00:00:00", "2014-05-28", "2014-04-28 00:00:00",
                "2014-04-28", "2014-06-01 00:00:00", "2014-06-01",
            ]
            .map(text)
        );
        // A column of strings takes the dates of a part only where an expression of the column is
        // held against it: the column itself may hold the string `1999`.
        let both = [string("2020-03-01"), string("1999")];
        assert_eq!(
            literal_pool(&s, Kind::Text, &both, &[string("1999")], &[]),
            [
                "2020-03-01", "1999", "2020-02-29", "2020-03-02", "1999-01-01", "1999-12-31", "1999-06-15",
                "1998-12-31", "2000-01-01",
            ]
            .map(text)
        );
        assert_eq!(literal_pool(&s, Kind::Text, &both, &[], &[]), ["2020-03-01", "1999", "2020-02-29", "2020-03-02"].map(text));
        // A `CHECK` holds a column to one side of a number, and there is more than one value there.
        assert_eq!(beside_bounds(Kind::Integer, &[number("500")]), [497, 498, 502, 503].map(Stored::Integer));
        assert_eq!(beside_bounds(Kind::Real, &[number("0.5")]), [-2.5, -1.5, 2.5, 3.5].map(Stored::Real));
        assert!(beside_bounds(Kind::Text, &[number("500")]).is_empty());
        let found = patterns([&Statement::Query(Box::new(query(
            "SELECT 1 FROM t WHERE s LIKE '%a_b%' AND t.s NOT LIKE 'c' AND s GLOB 'd*?' AND s LIKE a",
        )))]);
        assert_eq!(found.get("s"), Some(&vec!["ab".to_string(), "c".to_string(), "d".to_string()]));
        // Every special is of its kind, to SQLite.
        for kind in [Kind::Integer, Kind::Real, Kind::Text, Kind::Date, Kind::DateTime] {
            for v in specials(kind) {
                let typed = match (&v, kind) {
                    (Stored::Integer(_), Kind::Integer) | (Stored::Real(_), Kind::Real) | (Stored::Text(_), Kind::Text) => true,
                    (Stored::Text(t), Kind::Date | Kind::DateTime) => s.as_text(t),
                    _ => false,
                };
                assert!(typed, "{v:?} in a {kind:?} column");
            }
        }
    }

    /// The date and time functions a pair calls are SQLite's own, but for the clock.
    #[test]
    fn a_date_function_is_sqlites_own_but_for_the_clock() {
        let s = Session::open().expect("the engine");
        let (db, _) = database(&s, "CREATE TABLE t (d DATE)");
        let plain = connect().expect("open");
        for sql in [
            "SELECT date('2020-02-28', '+2 days')",
            "SELECT datetime('2020-02-28 23:59:59', '+1 second', 'start of month')",
            "SELECT time('12:34:56.789', 'subsec')",
            "SELECT strftime('%f', '12:34:56.789', 'subsecond')",
            // To `strftime` the first argument is the format, whatever it says.
            "SELECT strftime('subsec', '2020-01-01')",
            "SELECT julianday('2020-01-01')",
            "SELECT julianday(2458849.5)",
            "SELECT unixepoch('2020-01-01')",
            "SELECT strftime('%Y-%j %w %s', '2020-12-31')",
            "SELECT strftime('%Y', NULL)",
            "SELECT timediff('2020-03-01', '2019-12-31')",
            "SELECT date('not a date')",
            "SELECT date(0)",
            "SELECT typeof(julianday('2020-01-01')), typeof(unixepoch('2020-01-01')), typeof(date('x'))",
            "SELECT date(x'323032302d30312d3031')",
        ] {
            assert_eq!(db.rows(sql, &[]).map_err(|e| e.msg).ok(), read(&plain, sql, &[]).ok(), "{sql}");
        }
        for sql in [
            "SELECT date()",
            "SELECT date('now')",
            "SELECT date(' NOW ')",
            "SELECT strftime('%Y')",
            "SELECT datetime('2020-01-01', 'localtime')",
            "SELECT datetime('2020-01-01', 'UTC')",
            "SELECT unixepoch()",
            "SELECT timediff('now', '2020-01-01')",
            "SELECT julianday(lower('NOW'))",
            // As the time value, `subsec` is now: it is a modifier in every other place.
            "SELECT unixepoch('subsec')",
            "SELECT julianday('SubSecond')",
            "SELECT strftime('%f', 'sub' || 'sec')",
            "SELECT timediff('2020-01-01', 'subsec')",
            "SELECT timediff('subsecond', '2020-01-01')",
            // SQLite reads the argument up to its first NUL.
            "SELECT date('now' || char(0) || 'x')",
            "SELECT datetime('2020-01-01', 'localtime' || char(0))",
            "SELECT unixepoch(CAST('subsec' || char(0) || 'x' AS BLOB))",
        ] {
            let got = db.rows(sql, &[]).map_err(|e| e.msg);
            assert!(got.as_ref().is_err_and(|e| e.starts_with(CLOCK)), "{sql}: {got:?}");
        }
    }
}
