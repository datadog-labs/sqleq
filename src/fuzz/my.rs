// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The MySQL engine: a pair as MySQL 8.4 runs it, under its default `sql_mode` and a binary
//! collation.
//!
//! A verdict of this engine is a claim about that server and those settings, and about nothing
//! else: integer `/` is a decimal there, `||` is `OR`, a NULL sorts first, and a string compares
//! with a number as a number. `docs/fuzz.md` ("The MySQL engine") states each rule below.
//!
//! **The server.** Not started here: MySQL has no small build to fetch and takes seconds to come
//! up, so the engine connects to one that is running, named by `SQLEQ_MYSQL_URL`
//! ([`Server::connect`]). It must be a MySQL 8.4 ([`SERIES`]), since the semantics differ between
//! series, and it must hold table names as written (`lower_case_table_names = 0`).
//!
//! **The session.** Every setting a statement's meaning rests on is set to its 8.4 default
//! (`PINNED`), whatever the server was started with: the `sql_mode` in full, so
//! `ONLY_FULL_GROUP_BY` and the strict mode are on; the connection's character set and collation,
//! `utf8mb4` and `utf8mb4_0900_bin`; the time zone, UTC. The ones only an administrator can set
//! are read and must hold their defaults (`HELD`).
//!
//! **Strings are compared by identity.** `utf8mb4_0900_bin` is a binary collation that does not
//! pad, so `'a'`, `'A'` and `'a '` are three values, as they are to Postgres. Under MySQL's own
//! default, `utf8mb4_0900_ai_ci`, they are fewer, and a `DISTINCT` or a `GROUP BY` then keeps
//! whichever spelling it met first: a result nothing determines. So the pair's database is
//! created with the binary collation, a column that ends up with another one is not loaded
//! ([`Verdict::NotComparable`]), and a statement that names a collation or a character set
//! (`COLLATE`, `CONVERT`, `_utf8mb4'…'`, `N'…'`) is not run.
//!
//! **One database per pair**, created for it and dropped after. MySQL commits at each DDL
//! statement, so a pair's schema cannot be rolled back as the Postgres engine rolls it back. A
//! database a killed run left behind is dropped by the next one (`sweep`): each session holds a
//! named lock for as long as it lives, and a database whose lock is free has no owner.
//!
//! **Only what is read is run.** The server is someone's, and the account may be its root. Each
//! statement of the DDL must parse as a `CREATE TABLE`, a `CREATE INDEX`, an `ALTER TABLE` or a
//! `DROP TABLE` of a table named without a database, and each side as one `SELECT` over tables
//! and functions named so, with no `INTO`, no locking clause, no parameter and no user or system
//! variable (`read_query`, `read_ddl`). Anything else is `NOT-COMPARABLE` and nothing of it is
//! sent. What is sent goes through `PREPARE`, which takes one statement, so that a side is one
//! statement is MySQL's reading and not only this crate's (`Session::prepare`). So this engine
//! compares query pairs only: no mutations, no parameters, no views, routines or triggers. A
//! function the server's administrator installed is still called where a side calls it.
//!
//! **The rows are MySQL's to accept.** The tables are read back from `information_schema` once
//! the DDL has run, rows are drawn for every one of them, parents of a foreign key first, and
//! each row MySQL rejects (a key, a `CHECK`, a foreign key, a value its strict mode will not
//! store) is left out, so every instance is one the DDL allows. Each trial runs in a transaction
//! that is rolled back; a table that is not InnoDB would keep its rows, and is not loaded.
//!
//! **The clock is an input**, as on Postgres: `SET timestamp` holds `NOW()`, `CURDATE()` and
//! every other reading of the statement's start to one of three instants, in turn
//! (`CLOCKS`). `SYSDATE()` reads the real clock whatever is set, and is `NONDET-SKIP` with
//! `RAND()` and `UUID()`.
//!
//! **Two results are the same when MySQL says so.** They are compared as text first. Where the
//! text differs and the sizes agree, MySQL itself is asked whether a row of one is missing from
//! the other: `(A) EXCEPT ALL (B)` and the reverse, on the instance as loaded, so `2.0` and
//! `2.00` are one value and no value takes a round trip through text (a `FLOAT` prints six
//! digits of what it holds). The columns compare at the type MySQL's set operations give them,
//! which for a number against a string is a string: `1` and `'1.0'` are two values there, though
//! `1 = '1.0'` holds.
//!
//! **A choice among tied rows is no difference**, as on the other engines
//! ([`crate::fuzz::limits`]), with one rule of MySQL's own: an equality between a string and a
//! number pins neither ([`limits::Equality::Coercing`]). `GROUP_CONCAT` in an order its own
//! `ORDER BY` does not settle, `ANY_VALUE`, `JSON_ARRAYAGG` and `JSON_OBJECTAGG` leave only the
//! number of rows to compare where they are read by the select list alone, and nothing anywhere
//! else (`arbitrary_aggregates`).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::time::Instant;

use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder};
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{RngExt, SeedableRng};
use sqlparser::ast::{
    visit_relations, AlterTableOperation, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentClause, FunctionArguments, ObjectName, ObjectNamePart, ObjectType, Query,
    Select, SelectItem, SetExpr, Statement, Visit, Visitor,
};
use sqlparser::dialect::MySqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use crate::fuzz::gen::{randval, Val};
use crate::fuzz::lex::{is_literal_token, lex_as_mysql, split_statements_mysql, Tok};
use crate::fuzz::limits::{self, Choice, Equality};
use crate::fuzz::literals;
use crate::fuzz::pair::{small_size, Config, Verdict, SMALL_STREAM};
use crate::fuzz::pg::{Outcome, Timing};
use crate::fuzz::schema::{Column, Schema, Table, VType};

/// The MySQL release series this engine's verdicts are claims about.
pub const SERIES: &str = "8.4";

/// The environment variable that names the server: `mysql://user:password@host:port`. The account
/// creates and drops databases whose names start with `sqleq_fz_`.
pub const URL_VAR: &str = "SQLEQ_MYSQL_URL";

/// What every database of this engine is named by, and every lock.
const DB_PREFIX: &str = "sqleq_fz_";

/// The collation every string is compared under.
const COLLATION: &str = "utf8mb4_0900_bin";

/// The session variables a statement's meaning rests on, at their MySQL 8.4 defaults, and the
/// engine's own two limits. Each is set on every connection, so that a server started with other
/// values gives the same verdicts. The time zone's default is the system's; it is UTC here, as in
/// the Postgres engine's session.
const PINNED: &[(&str, &str)] = &[
    (
        "sql_mode",
        "'ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,\
         ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION'",
    ),
    ("time_zone", "'+00:00'"),
    ("div_precision_increment", "4"),
    ("group_concat_max_len", "1024"),
    ("default_week_format", "0"),
    ("lc_time_names", "'en_US'"),
    ("sql_auto_is_null", "0"),
    ("sql_select_limit", "18446744073709551615"),
    ("sql_big_selects", "1"),
    ("sql_safe_updates", "0"),
    ("max_sort_length", "1024"),
    ("cte_max_recursion_depth", "1000"),
    ("foreign_key_checks", "1"),
    ("unique_checks", "1"),
    ("default_storage_engine", "InnoDB"),
    ("windowing_use_high_precision", "1"),
    ("block_encryption_mode", "'aes-128-ecb'"),
    ("autocommit", "1"),
    // The engine's own: a `SELECT` is given ten seconds, as a statement is on Postgres, and a
    // lock two.
    ("max_execution_time", "10000"),
    ("innodb_lock_wait_timeout", "2"),
];

/// The settings only an administrator can change in a session, which must hold these values, their
/// 8.4 defaults: a table is created as its DDL writes it, and table names are held as written, so
/// `t` and `T` are two tables.
const HELD: &[(&str, &str)] = &[
    ("explicit_defaults_for_timestamp", "1"),
    ("sql_generate_invisible_primary_key", "0"),
    ("sql_require_primary_key", "0"),
    ("lower_case_table_names", "0"),
];

/// The instants the clock reads, one per trial in turn, as seconds since 1970 in UTC and as MySQL
/// prints them: before every generated date and timestamp, among them (the middle one of
/// [`crate::fuzz::gen::TIMESTAMPS`]), and after them. Never 0, which `SET timestamp` reads as "the
/// real clock", and within what a `TIMESTAMP` column holds.
const CLOCKS: [(u64, &str); 3] = [
    (1, "1970-01-01 00:00:01"),
    (1_577_966_400, "2020-01-02 12:00:00"),
    (2_145_916_799, "2037-12-31 23:59:59"),
];

/// Seeds the literal trials' stream and the special trials', apart from the others'.
const LITERAL_STREAM: u64 = 0x11e7_e4a1_5eed_3306;
const SPECIAL_STREAM: u64 = 0x5bec_1a15_5eed_3306;

/// The server's error for a `SELECT` that ran past `max_execution_time`.
const ER_QUERY_TIMEOUT: u16 = 3024;
/// The server's error for the operands of a set operation that differ in width.
const ER_WRONG_NUMBER_OF_COLUMNS_IN_SELECT: u16 = 1222;

/// What the server raised: its error number, where it is the server's, and the first line of its
/// message, bounded like the other engines'.
#[derive(Clone, Debug)]
struct Raised {
    code: Option<u16>,
    msg: String,
}

fn raised(e: mysql::Error) -> Raised {
    raised_in(e, None)
}

/// [`raised`], without the name of the pair's database: it is made up here and differs from one
/// run to the next, and a verdict's text should not.
fn raised_in(e: mysql::Error, database: Option<&str>) -> Raised {
    let (code, text) = match e {
        mysql::Error::MySqlError(m) => (Some(m.code), m.message),
        other => (None, other.to_string()),
    };
    let mut line = text.lines().next().unwrap_or("").to_string();
    if let Some(db) = database {
        line = line.replace(&format!("{db}."), "");
    }
    Raised { code, msg: line.chars().take(240).collect() }
}

/// A row of a result: each value as the bytes MySQL sends for it, `None` for NULL.
type Row = Vec<Option<Vec<u8>>>;

/// A MySQL server to run pairs on.
pub struct Server {
    opts: Opts,
    version: String,
}

impl Server {
    /// The server [`URL_VAR`] names, if it is one this engine's verdicts can be claims about. Drops
    /// the databases that sessions no longer alive left on it (`sweep`).
    pub fn connect() -> Result<Server, String> {
        let url = std::env::var(URL_VAR).map_err(|_| {
            format!(
                "the MySQL engine runs on a MySQL {SERIES} server that is already up: set \
                 {URL_VAR} to it (mysql://user:password@host:port)"
            )
        })?;
        // The URL holds a password, so neither it nor the parser's message, which may quote it,
        // is repeated.
        let opts = Opts::from_url(&url)
            .map_err(|_| format!("{URL_VAR} is not a MySQL URL (mysql://user:password@host:port)"))?;
        // Whatever database the URL names is not this engine's to use.
        let opts: Opts = OptsBuilder::from_opts(opts).db_name(None::<String>).into();
        let mut conn = Conn::new(opts.clone())
            .map_err(|e| format!("cannot connect to the MySQL server {URL_VAR} names: {}", raised(e).msg))?;
        let version: String = conn
            .query_first("SELECT VERSION()")
            .map_err(|e| raised(e).msg)?
            .unwrap_or_default();
        if !version.starts_with(&format!("{SERIES}.")) {
            return Err(format!(
                "the server {URL_VAR} names is MySQL {version}: the MySQL engine's verdicts are \
                 claims about MySQL {SERIES}"
            ));
        }
        sweep(&mut conn);
        Ok(Server { opts, version })
    }

    /// The server's version, as `SELECT VERSION()` reports it (`8.4.13`).
    pub fn version(&self) -> &str {
        &self.version
    }

    /// A connection of its own for one worker, with the session pinned.
    pub fn session(&self) -> Result<Session, String> {
        let mut conn = Conn::new(self.opts.clone()).map_err(|e| raised(e).msg)?;
        let sets: Vec<String> =
            PINNED.iter().map(|(name, value)| format!("SESSION {name} = {value}")).collect();
        conn.query_drop(format!("SET {}", sets.join(", "))).map_err(|e| raised(e).msg)?;
        conn.query_drop(format!("SET NAMES utf8mb4 COLLATE {COLLATION}")).map_err(|e| raised(e).msg)?;
        for (name, want) in HELD {
            let got: Option<String> =
                conn.query_first(format!("SELECT @@{name}")).map_err(|e| raised(e).msg)?;
            if got.as_deref() != Some(want) {
                return Err(format!(
                    "the server's {name} is {}, not {want}: the MySQL engine's verdicts are \
                     claims about MySQL {SERIES} as it is installed",
                    got.as_deref().unwrap_or("NULL")
                ));
            }
        }
        // Unique among the sessions alive on the server: the process, the instant, and a counter
        // for the sessions of one process.
        static SESSIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let token = format!(
            "{:x}x{:x}x{:x}",
            std::process::id(),
            nanos,
            SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let locked: Option<Option<i64>> = conn
            .query_first(format!("SELECT GET_LOCK('{DB_PREFIX}{token}', 0)"))
            .map_err(|e| raised(e).msg)?;
        if locked != Some(Some(1)) {
            return Err(format!("cannot take the lock {DB_PREFIX}{token}"));
        }
        Ok(Session { conn, token, made: 0, current: None, prepared: Vec::new(), trips: 0 })
    }
}

/// The token in a database's name, which is its owner's lock: `sqleq_fz_<token>_<n>`.
fn owner(database: &str) -> Option<&str> {
    let rest = database.strip_prefix(DB_PREFIX)?;
    let (token, n) = rest.rsplit_once('_')?;
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (plain(token) && plain(n)).then_some(token)
}

/// Drop the databases of sessions that are gone. A session holds the lock named in its databases
/// from before it creates the first until its connection closes, however it ends, so a database
/// whose lock is free has no owner. Failures are left for the next run: a sweep is housekeeping,
/// and a pair's verdict never rests on it.
fn sweep(conn: &mut Conn) {
    let names: Vec<String> = conn
        .query(format!(
            "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME LIKE '{}%'",
            DB_PREFIX.replace('_', "\\_")
        ))
        .unwrap_or_default();
    for name in names {
        let Some(token) = owner(&name) else { continue };
        let free: Option<Option<i64>> = conn
            .query_first(format!("SELECT IS_FREE_LOCK('{DB_PREFIX}{token}')"))
            .unwrap_or(None);
        if free == Some(Some(1)) {
            let _ = conn.query_drop(format!("DROP DATABASE IF EXISTS {}", qi(&name)));
        }
    }
}

/// One worker's connection, and the database of the pair it is testing.
pub struct Session {
    conn: Conn,
    token: String,
    made: u64,
    current: Option<String>,
    /// The statements of the pair's own text the server holds prepared, by name.
    prepared: Vec<&'static str>,
    trips: usize,
}

impl Session {
    /// Run a statement this engine wrote.
    fn exec(&mut self, sql: &str) -> Result<(), Raised> {
        self.trips += 1;
        let database = self.current.as_deref();
        self.conn.query_drop(sql).map_err(|e| raised_in(e, database))
    }

    /// The rows of the first result set of a statement this engine wrote.
    fn rows(&mut self, sql: &str) -> Result<Vec<Row>, Raised> {
        self.trips += 1;
        let database = self.current.as_deref();
        let mut result = self.conn.query_iter(sql).map_err(|e| raised_in(e, database))?;
        let mut out = Vec::new();
        if let Some(set) = result.iter() {
            for row in set {
                let row = row.map_err(|e| raised_in(e, database))?;
                out.push(
                    row.unwrap()
                        .into_iter()
                        .map(|v| match v {
                            mysql::Value::NULL => None,
                            mysql::Value::Bytes(b) => Some(b),
                            other => Some(other.as_sql(true).into_bytes()),
                        })
                        .collect(),
                );
            }
        }
        Ok(out)
    }

    /// [`Session::rows`] as text, for what is read to be shown or to be parsed here.
    fn texts(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, Raised> {
        let rows = self.rows(sql)?;
        Ok(rows
            .into_iter()
            .map(|r| r.into_iter().map(|v| v.map(|b| String::from_utf8_lossy(&b).into_owned())).collect())
            .collect())
    }

    /// Hand the server a statement of the pair's own text, to run under `name`
    /// ([`Session::run`]).
    ///
    /// This is the only way text that is not this engine's reaches the server, and the reason is
    /// what `PREPARE` takes: one statement. The connection itself would run `SELECT 1; DROP …` as
    /// the two statements it is, so that the text is one statement is not left to this crate's
    /// reading of it ([`read_query`], [`read_ddl`]), which MySQL's lexer need not share.
    fn prepare(&mut self, name: &'static str, sql: &str) -> Result<(), Raised> {
        self.exec(&format!("PREPARE {name} FROM {}", ql(sql)))?;
        if !self.prepared.contains(&name) {
            self.prepared.push(name);
        }
        Ok(())
    }

    /// The rows of the statement prepared under `name`, on the tables as they are now.
    fn run(&mut self, name: &'static str) -> Result<Vec<Row>, Raised> {
        self.rows(&format!("EXECUTE {name}"))
    }

    /// Leave whatever an earlier pair left open (a panic can leave a transaction and a database),
    /// then create this pair's database and enter it.
    fn fresh_database(&mut self) -> Result<(), Raised> {
        self.close_database();
        self.made += 1;
        let name = format!("{DB_PREFIX}{}_{}", self.token, self.made);
        self.exec(&format!(
            "CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE {COLLATION}",
            qi(&name)
        ))?;
        self.current = Some(name.clone());
        self.exec(&format!("USE {}", qi(&name)))
    }

    fn close_database(&mut self) {
        let _ = self.exec("ROLLBACK");
        for name in std::mem::take(&mut self.prepared) {
            let _ = self.exec(&format!("DEALLOCATE PREPARE {name}"));
        }
        if let Some(name) = self.current.take() {
            let _ = self.exec(&format!("DROP DATABASE IF EXISTS {}", qi(&name)));
        }
    }

    /// Leave what a pair that did not finish left behind: a panic in the middle of one can leave
    /// its transaction open and its database in place.
    pub fn recover(&mut self) {
        self.close_database();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close_database();
    }
}

/// An identifier, quoted as MySQL quotes one.
fn qi(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

/// A string literal under the default `sql_mode`, in which a backslash escapes.
fn ql(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// A column as MySQL holds it.
#[derive(Clone, Debug)]
struct Col {
    name: String,
    /// `int`, `varchar`, `decimal`, …: `information_schema`'s `DATA_TYPE`.
    data_type: String,
    unsigned: bool,
    /// The characters a string column holds at most.
    max_len: Option<usize>,
    /// The digits after the point of a `decimal`.
    scale: usize,
    auto_increment: bool,
    /// Computed from other columns: an `INSERT` gives it no value.
    generated: bool,
    /// The labels of an `enum`, which are all it holds.
    labels: Vec<String>,
}

/// A table as MySQL holds it, and as the analyses and the generator read it.
#[derive(Clone, Debug)]
struct Loaded {
    name: String,
    cols: Vec<Col>,
    /// The same columns, by lower-cased name, with the keys MySQL enforces on whole columns.
    model: Table,
    /// The tables its foreign keys reference.
    parents: BTreeSet<String>,
}

/// The value domain of a MySQL type. A type with none of its own (a `set`, a `blob`, a geometry)
/// is drawn as a string, and MySQL rejects what it cannot store.
fn domain(data_type: &str, precision: usize, scale: usize) -> VType {
    match data_type {
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "year" | "bit" => VType::Integer,
        "float" | "double" => VType::Double,
        "decimal" => VType::Decimal(precision.min(65) as u8, scale.min(30) as u8),
        "date" => VType::Date,
        "datetime" | "timestamp" => VType::Timestamp,
        "time" => VType::Time,
        "json" => VType::Json,
        _ => VType::Varchar,
    }
}

/// The labels of `enum('a','b')`, as `COLUMN_TYPE` spells it: each in single quotes, a quote
/// inside one doubled.
fn enum_labels(column_type: &str) -> Vec<String> {
    let Some(body) = column_type.strip_prefix("enum(").and_then(|s| s.strip_suffix(')')) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            continue;
        }
        let mut label = String::new();
        loop {
            match chars.next() {
                Some('\'') if chars.peek() == Some(&'\'') => {
                    chars.next();
                    label.push('\'');
                }
                Some('\'') | None => break,
                Some(c) => label.push(c),
            }
        }
        out.push(label);
    }
    out
}

/// The tables of the pair's database, read off `information_schema` once the DDL has run, or why
/// rows drawn for them would not stand for it.
fn catalog(s: &mut Session) -> Result<Vec<Loaded>, Verdict> {
    let failed = |e: Raised| Verdict::Error(format!("catalog: {}", e.msg));
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    let mut tables: Vec<Loaded> = Vec::new();
    let listed = s
        .texts(
            "SELECT TABLE_NAME, TABLE_TYPE, ENGINE FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME",
        )
        .map_err(failed)?;
    for r in &listed {
        let (name, kind, engine) = (text(&r[0]), text(&r[1]), text(&r[2]));
        if kind != "BASE TABLE" {
            return Err(Verdict::NotComparable(format!("ddl: {name} is a {}", kind.to_lowercase())));
        }
        // A trial's rows are rolled back, which only a transactional engine does.
        if engine != "InnoDB" {
            return Err(Verdict::NotComparable(format!(
                "ddl: table {name} is {engine}, which does not roll a trial's rows back"
            )));
        }
        if tables.iter().any(|t| t.name.eq_ignore_ascii_case(&name)) {
            return Err(Verdict::NotComparable(format!(
                "ddl: two tables are named {name} but for the case of a letter"
            )));
        }
        tables.push(Loaded { name, cols: Vec::new(), model: Table::default(), parents: BTreeSet::new() });
    }
    let columns = s
        .texts(
            "SELECT TABLE_NAME, COLUMN_NAME, DATA_TYPE, COLUMN_TYPE, IS_NULLABLE, COLLATION_NAME, \
                    EXTRA, CHARACTER_MAXIMUM_LENGTH, NUMERIC_PRECISION, NUMERIC_SCALE \
             FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() \
             ORDER BY TABLE_NAME, ORDINAL_POSITION",
        )
        .map_err(failed)?;
    for r in &columns {
        let Some(t) = tables.iter_mut().find(|t| t.name == text(&r[0])) else { continue };
        let (name, data_type, column_type) = (text(&r[1]), text(&r[2]).to_lowercase(), text(&r[3]));
        if let Some(collation) = &r[5] {
            if collation != COLLATION && collation != "binary" {
                return Err(Verdict::NotComparable(format!(
                    "collation: {}.{name} is {collation}, and strings are compared under {COLLATION}",
                    t.name
                )));
            }
        }
        let extra = text(&r[6]).to_lowercase();
        let number = |v: &Option<String>| v.as_deref().and_then(|n| n.parse::<usize>().ok());
        let scale = number(&r[9]).unwrap_or(0);
        t.model.cols.push(Column {
            name: name.to_lowercase(),
            vt: domain(&data_type, number(&r[8]).unwrap_or(0), scale),
            notnull: text(&r[4]) == "NO",
            array: false,
            sequenced: false,
        });
        t.cols.push(Col {
            name,
            unsigned: column_type.to_lowercase().contains("unsigned"),
            max_len: number(&r[7]),
            scale,
            auto_increment: extra.contains("auto_increment"),
            // `VIRTUAL GENERATED` or `STORED GENERATED`. Not `DEFAULT_GENERATED`, which marks a
            // default that is an expression (`DEFAULT CURRENT_TIMESTAMP` too): a default is no
            // constraint, and the column holds what it is given.
            generated: extra.contains("virtual generated") || extra.contains("stored generated"),
            labels: if data_type == "enum" { enum_labels(&column_type) } else { Vec::new() },
            data_type,
        });
    }
    // A unique index is a key where each part is a whole column: over the first characters of
    // one, or over an expression, it says nothing of the column's values.
    let unique = s
        .texts(
            "SELECT TABLE_NAME, INDEX_NAME, COLUMN_NAME, SUB_PART, EXPRESSION \
             FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() AND NON_UNIQUE = 0 \
             ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX",
        )
        .map_err(failed)?;
    let mut keys: BTreeMap<(String, String), Option<Vec<String>>> = BTreeMap::new();
    for r in &unique {
        let key = keys.entry((text(&r[0]), text(&r[1]))).or_insert_with(|| Some(Vec::new()));
        match (&r[2], &r[3], &r[4]) {
            (Some(col), None, None) => {
                if let Some(cols) = key {
                    cols.push(col.to_lowercase());
                }
            }
            _ => *key = None,
        }
    }
    for ((table, _), cols) in keys {
        if let (Some(t), Some(cols)) = (tables.iter_mut().find(|t| t.name == table), cols) {
            t.model.keys.push(cols);
        }
    }
    let references = s
        .texts(
            "SELECT TABLE_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME \
             FROM information_schema.KEY_COLUMN_USAGE \
             WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME IS NOT NULL",
        )
        .map_err(failed)?;
    let here = s.current.clone().unwrap_or_default();
    for r in &references {
        if text(&r[1]) != here {
            return Err(Verdict::NotComparable(format!(
                "ddl: a foreign key of {} references a table of another database",
                text(&r[0])
            )));
        }
        if let Some(t) = tables.iter_mut().find(|t| t.name == text(&r[0])) {
            t.parents.insert(text(&r[2]));
        }
    }
    Ok(parents_first(tables))
}

/// The tables with each one after the tables its foreign keys reference, so that a row's parent
/// is there when the row is inserted. Tables that reference each other keep their order: their
/// rows go in on the second pass ([`load`]).
fn parents_first(mut tables: Vec<Loaded>) -> Vec<Loaded> {
    let mut out: Vec<Loaded> = Vec::with_capacity(tables.len());
    while !tables.is_empty() {
        let ready = tables.iter().position(|t| {
            t.parents.iter().all(|p| *p == t.name || out.iter().any(|o| o.name == *p))
        });
        out.push(tables.remove(ready.unwrap_or(0)));
    }
    out
}

/// The functions whose value differs from one call to the next, or with the order rows are read
/// in: no instance makes two statements agree on one. `SYSDATE()` is the clock `SET timestamp`
/// does not hold. The lock functions are here because a session's lock is what marks its
/// databases as owned ([`sweep`]).
const NONDET_FUNCS: &[&str] = &[
    "rand",
    "uuid",
    "uuid_short",
    "sysdate",
    "random_bytes",
    "sleep",
    "benchmark",
    "get_lock",
    "release_lock",
    "release_all_locks",
    "is_free_lock",
    "is_used_lock",
    "last_insert_id",
    "row_count",
    "found_rows",
    "connection_id",
    "ps_current_thread_id",
    "ps_thread_id",
    "master_pos_wait",
    "source_pos_wait",
    "wait_for_executed_gtid_set",
    "load_file",
];

/// The functions that read the session or the server rather than the pair's tables: the name of
/// the pair's database is made up here, and the account is whoever runs the test.
const SESSION_FUNCS: &[&str] = &[
    "database",
    "schema",
    "user",
    "current_user",
    "session_user",
    "system_user",
    "version",
    "current_role",
    "icu_version",
    "roles_graphml",
];

/// The readings of the clock `SET timestamp` holds, by which a counterexample says the instant.
const CLOCK_WORDS: &[&str] = &[
    "now",
    "current_timestamp",
    "curdate",
    "current_date",
    "curtime",
    "current_time",
    "localtime",
    "localtimestamp",
    "utc_date",
    "utc_time",
    "utc_timestamp",
    "unix_timestamp",
];

/// The aggregates whose value depends on the order the rows of a group are read in, or on which
/// of them is read.
const ARBITRARY_AGGREGATES: &[&str] = &["group_concat", "any_value", "json_arrayagg", "json_objectagg"];

fn lower_name(n: &ObjectName) -> String {
    n.0.last()
        .and_then(|p| match p {
            ObjectNamePart::Identifier(id) => Some(id.value.to_lowercase()),
            _ => None,
        })
        .unwrap_or_default()
}

/// What the tokens of a side say before it is parsed: `Err` with the verdict where it cannot be
/// compared here.
fn read_tokens(sql: &str) -> Result<Vec<Tok>, Verdict> {
    let refuse = |why: String| Verdict::NotComparable(why);
    let toks: Vec<Tok> = lex_as_mysql(sql)
        .map_err(|e| refuse(format!("lex: {e}")))?
        .into_iter()
        .filter(|t| !t.is_blank())
        .collect();
    let word = |t: &Tok| match &t.token {
        Token::Word(w) if w.quote_style.is_none() => Some(w.value.to_lowercase()),
        _ => None,
    };
    for (i, t) in toks.iter().enumerate() {
        let next = toks.get(i + 1).map(|n| &n.token);
        match &t.token {
            Token::Placeholder(p) => {
                return Err(refuse(format!("parameters: `{p}`, and the MySQL engine binds none")))
            }
            Token::NationalStringLiteral(_) => {
                return Err(refuse("collation: `N'…'` is a string of another character set".to_string()))
            }
            _ => {}
        }
        let Some(w) = word(t) else { continue };
        if w.starts_with('@') {
            return Err(refuse(format!("session: `{w}` is a variable of the session or the server")));
        }
        if w.starts_with('_') && next.is_some_and(is_literal_token) {
            return Err(refuse(format!("collation: `{w}'…'` is a string of another character set")));
        }
        let called = matches!(next, Some(Token::LParen));
        if called && NONDET_FUNCS.contains(&w.as_str()) {
            return Err(Verdict::NondetSkip);
        }
        if (called && SESSION_FUNCS.contains(&w.as_str())) || w == "current_user" || w == "current_role" {
            return Err(refuse(format!("session: `{w}` reads the session or the server, not the tables")));
        }
        match w.as_str() {
            "collate" => return Err(refuse("collation: the statement names one (`COLLATE`)".to_string())),
            "convert" if called => {
                return Err(refuse("collation: `CONVERT` gives a string another character set".to_string()))
            }
            "charset" => return Err(refuse("collation: the statement names a character set".to_string())),
            "character" if toks.get(i + 1).and_then(word).as_deref() == Some("set") => {
                return Err(refuse("collation: the statement names a character set".to_string()))
            }
            "outfile" | "dumpfile" => return Err(refuse("the statement writes a file".to_string())),
            _ => {}
        }
    }
    Ok(toks)
}

/// A side of the pair, as read.
#[derive(Debug)]
struct Side {
    stmt: Statement,
    /// The statement's text without the `;` that ends it, which is what the server is handed: a
    /// side is also an operand of the comparison ([`differ_on_server`]), where a `;` ends more
    /// than the side.
    body: String,
    /// Whether it reads the clock.
    clocked: bool,
}

/// A side, if it is one `SELECT` this engine may run: see the module's "Only what is read is
/// run". `Err` with the verdict otherwise.
fn read_query(sql: &str) -> Result<Side, Verdict> {
    let refuse = |why: &str| Verdict::NotComparable(why.to_string());
    let toks = read_tokens(sql)?;
    let mut last = toks.len();
    while last > 0 && matches!(toks[last - 1].token, Token::SemiColon) {
        last -= 1;
    }
    let body = match toks.get(last) {
        Some(semicolon) => sql[..semicolon.start].trim().to_string(),
        None => sql.trim().to_string(),
    };
    let first = toks.first().and_then(|t| match &t.token {
        Token::Word(w) => Some(w.value.to_lowercase()),
        _ => None,
    });
    if matches!(first.as_deref(), Some("explain" | "describe" | "desc" | "analyze")) {
        return Err(refuse("explain"));
    }
    let clocked = toks.iter().any(|t| {
        matches!(&t.token, Token::Word(w)
            if w.quote_style.is_none() && CLOCK_WORDS.contains(&w.value.to_lowercase().as_str()))
    });
    let mut stmts = Parser::parse_sql(&MySqlDialect {}, sql)
        .map_err(|e| Verdict::NotComparable(format!("parse: {e}")))?;
    if stmts.len() != 1 {
        return Err(Verdict::NotComparable(format!("a side is {} statements, not one", stmts.len())));
    }
    let stmt = stmts.remove(0);
    let Statement::Query(q) = &stmt else {
        return Err(refuse("not a query: the MySQL engine compares SELECT statements"));
    };
    struct Shape(Option<&'static str>);
    impl Visitor for Shape {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            if !q.locks.is_empty() {
                self.0 = Some("a locking clause (FOR UPDATE, FOR SHARE)");
            }
            if !matches!(
                &*q.body,
                SetExpr::Select(_) | SetExpr::Query(_) | SetExpr::SetOperation { .. } | SetExpr::Values(_)
            ) {
                self.0 = Some("not a query: the MySQL engine compares SELECT statements");
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_select(&mut self, sel: &Select) -> ControlFlow<()> {
            if sel.into.is_some() {
                self.0 = Some("SELECT … INTO, which stores what it reads");
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            // A stored function is some database's, and may do anything a statement does.
            if matches!(e, Expr::Function(f) if f.name.0.len() != 1) {
                self.0 = Some("a function named with its database, which is not the pair's");
            }
            ControlFlow::Continue(())
        }
    }
    let mut shape = Shape(None);
    let _ = q.visit(&mut shape);
    if let Some(why) = shape.0 {
        return Err(refuse(why));
    }
    let mut qualified = false;
    let _ = visit_relations(&stmt, |name: &ObjectName| {
        qualified |= name.0.len() != 1;
        ControlFlow::<()>::Continue(())
    });
    if qualified {
        return Err(refuse("a table named with its database, which is not the pair's"));
    }
    Ok(Side { stmt, body, clocked })
}

/// The DDL as the statements this engine may run, each one a statement of the pair's own
/// database: see the module's "Only what is read is run". `Err` with the verdict otherwise.
fn read_ddl(ddl: &str) -> Result<Vec<String>, Verdict> {
    let refuse = |why: String| Verdict::NotComparable(format!("ddl: {why}"));
    let bare = |n: &ObjectName| n.0.len() == 1;
    let pieces = split_statements_mysql(ddl).map_err(&refuse)?;
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        // What a statement of these four kinds can still reach beyond the pair's database: a
        // name of another one (`REFERENCES other.t`, which no table's own definition needs a `.`
        // for), a variable, a file's place on the server, another server.
        let toks: Vec<Tok> =
            lex_as_mysql(piece).map_err(&refuse)?.into_iter().filter(|t| !t.is_blank()).collect();
        let word = |i: usize| match toks.get(i).map(|t| &t.token) {
            Some(Token::Word(w)) if w.quote_style.is_none() => Some(w.value.to_lowercase()),
            _ => None,
        };
        for (i, t) in toks.iter().enumerate() {
            let why = match (&t.token, word(i).as_deref()) {
                (Token::Period, _) => "a name with a `.` in it: every name is of the pair's own database",
                (Token::Placeholder(_), _) => "a parameter",
                (_, Some(w)) if w.starts_with('@') => "a variable of the session or the server",
                (_, Some("directory"))
                    if i > 0 && matches!(word(i - 1).as_deref(), Some("data" | "index")) =>
                {
                    "DATA DIRECTORY or INDEX DIRECTORY, a place on the server for the table's files"
                }
                (_, Some("connection"))
                    if toks.get(i + 1).is_some_and(|n| n.token == Token::Eq || is_literal_token(&n.token)) =>
                {
                    "CONNECTION, a table on another server"
                }
                _ => continue,
            };
            return Err(refuse(why.to_string()));
        }
        let mut stmts = Parser::parse_sql(&MySqlDialect {}, piece).map_err(|e| refuse(format!("parse: {e}")))?;
        if stmts.len() != 1 {
            return Err(refuse("a statement that is not one statement".to_string()));
        }
        let ok = match stmts.remove(0) {
            Statement::CreateTable(t) => {
                bare(&t.name)
                    && !t.temporary
                    && !t.external
                    && t.query.is_none()
                    && t.like.is_none()
                    && t.clone.is_none()
            }
            Statement::CreateIndex(i) => bare(&i.table_name),
            Statement::AlterTable(t) => {
                bare(&t.name)
                    && !t.operations.iter().any(|op| matches!(op, AlterTableOperation::RenameTable { .. }))
            }
            Statement::Drop { object_type: ObjectType::Table, names, temporary: false, .. } => {
                names.iter().all(bare)
            }
            _ => false,
        };
        if !ok {
            let head: String = piece.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
            return Err(refuse(format!(
                "`{head} …`: only CREATE TABLE, CREATE INDEX, ALTER TABLE and DROP TABLE, of a \
                 table named without a database and not built from another, are run"
            )));
        }
        out.push(piece.to_string());
    }
    Ok(out)
}

/// What the aggregates of [`ARBITRARY_AGGREGATES`] leave determined in `q`'s result.
///
/// A `GROUP_CONCAT` whose `ORDER BY` lists every expression it concatenates is determined: rows
/// that tie in that order concatenate the same text. Any other call leaves a value open. Read by
/// the statement's own select list alone, with no `DISTINCT` there and no `HAVING`, which MySQL
/// lets name a column of the select list, the open value is one cell of a row that is there
/// whatever it holds: [`Choice::Cardinality`]. Read anywhere else (a subquery in `FROM`, under a
/// set operation), it can decide which rows there are: [`Choice::Unbounded`].
fn arbitrary_aggregates(q: &Query) -> Choice {
    fn open(f: &Function) -> bool {
        let name = lower_name(&f.name);
        if !ARBITRARY_AGGREGATES.contains(&name.as_str()) {
            return false;
        }
        if name != "group_concat" {
            return true;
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
        !list.args.iter().all(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => ordered.contains(&e.to_string()),
            _ => false,
        })
    }
    #[derive(Default)]
    struct Count(usize);
    impl Visitor for Count {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            if matches!(e, Expr::Function(f) if open(f)) {
                self.0 += 1;
            }
            ControlFlow::Continue(())
        }
    }
    let mut all = Count::default();
    let _ = q.visit(&mut all);
    if all.0 == 0 {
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
    if listed.0 == all.0 {
        Choice::Cardinality
    } else {
        Choice::Unbounded
    }
}

/// The type name [`literals::values`] reads an integer column's range from.
fn range_name(data_type: &str) -> &'static str {
    match data_type {
        "tinyint" | "smallint" | "year" | "bit" => "smallint",
        "mediumint" | "int" => "integer",
        "bigint" => "bigint",
        _ => "text",
    }
}

/// Whether a string column of this width holds `v`: a longer one is rejected under the strict
/// mode, and would take its whole row with it.
fn fits(c: &Col, v: &Val) -> bool {
    match (v, c.max_len) {
        (Val::Str(s), Some(n)) => s.chars().count() <= n,
        _ => true,
    }
}

/// The values of a column's type that the small domains leave out, and that MySQL treats as no
/// ordinary value is treated.
///
/// * A number: a negative one, one of two digits, and a fraction where the type holds one.
/// * A string: the empty one; an upper-case letter and a trailing space, which the binary
///   collation tells from `a` and MySQL's default one does not; and strings MySQL reads as numbers
///   in a comparison with one, where `'01' = 1` and `'1.0' = 1` hold and `'01' = '1'` does not.
/// * A date or a timestamp: the day before the domain's first, a leap day, and the last one the
///   type holds, past which arithmetic gives NULL. A time: a negative one and one past a day,
///   both of which MySQL's `TIME` holds.
///
/// MySQL has no infinite date and no `NaN`, so there is none here.
fn specials(c: &Col, vt: VType) -> Vec<Val> {
    if !c.labels.is_empty() || c.generated {
        return Vec::new();
    }
    let strs = |vs: &[&str]| -> Vec<Val> { vs.iter().map(|v| Val::Str((*v).to_string())).collect() };
    let mut out = match (vt, c.data_type.as_str()) {
        (VType::Integer, "year" | "bit") => Vec::new(),
        (VType::Integer, _) => vec![Val::Int(-1), Val::Int(10)],
        (VType::Decimal(..), _) if c.scale == 0 => vec![Val::Dbl(-1.0), Val::Dbl(10.0)],
        (VType::Double | VType::Decimal(..), _) => vec![Val::Dbl(-1.0), Val::Dbl(0.5), Val::Dbl(10.0)],
        (VType::Date, _) => strs(&["2019-12-31", "2020-02-29", "9999-12-31"]),
        (VType::Timestamp, "timestamp") => strs(&["2019-12-31 23:59:59", "2038-01-19 03:14:07"]),
        (VType::Timestamp, _) => strs(&["2019-12-31 23:59:59", "9999-12-31 23:59:59"]),
        (VType::Time, _) => strs(&["-00:00:01", "24:00:00"]),
        (VType::Varchar, "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext") => {
            strs(&["", "A", "a ", "ab", "1", "01", "1.0"])
        }
        _ => Vec::new(),
    };
    if c.unsigned {
        out.retain(|v| !matches!(v, Val::Int(i) if *i < 0) && !matches!(v, Val::Dbl(d) if *d < 0.0));
    }
    out.retain(|v| fits(c, v));
    out
}

/// A value as a MySQL literal for an `INSERT` into `c`. A string literal is read as the column's
/// type, a date and a time among them. An `AUTO_INCREMENT` column takes 3 for 0, which MySQL
/// would replace with the next number of a counter that no rollback winds back.
fn lit(v: &Val, c: &Col) -> String {
    match v {
        Val::Null => "NULL".to_string(),
        Val::Int(0) if c.auto_increment => "3".to_string(),
        Val::Int(i) => i.to_string(),
        Val::Dbl(d) => format!("{d:?}"),
        Val::Bool(b) => if *b { "1" } else { "0" }.to_string(),
        Val::Str(s) | Val::Date(s) | Val::Ts(s) | Val::Uuid(s) => ql(s),
        // No MySQL column is an array.
        Val::List(_) => "NULL".to_string(),
    }
}

/// A value for a column: one of an `enum`'s labels, or one of its type's small domain.
fn draw(c: &Col, model: &Column, rng: &mut StdRng) -> Val {
    if c.labels.is_empty() {
        return randval(model.vt, !model.notnull, rng);
    }
    if !model.notnull && rng.random_bool(0.3) {
        return Val::Null;
    }
    Val::Str(c.labels.choose(rng).unwrap().clone())
}

/// Whether `row` repeats no earlier row on a key MySQL enforces, a key with a NULL in it
/// excepted, as MySQL excepts it. MySQL is the judge; this only spares the batch that holds a
/// row it would reject.
fn fresh(model: &Table, kept: &[Vec<Val>], row: &[Val]) -> bool {
    model.keys.iter().all(|key| {
        let idx: Vec<usize> =
            key.iter().filter_map(|c| model.cols.iter().position(|col| &col.name == c)).collect();
        idx.len() != key.len()
            || idx.iter().any(|&i| row[i] == Val::Null)
            || !kept.iter().any(|other| idx.iter().all(|&i| other[i] == row[i]))
    })
}

fn insert_sql(t: &Loaded, rows: &[&Vec<Val>]) -> Option<String> {
    let cols: Vec<usize> = (0..t.cols.len()).filter(|&j| !t.cols[j].generated).collect();
    if rows.is_empty() || cols.is_empty() {
        return None;
    }
    let names: Vec<String> = cols.iter().map(|&j| qi(&t.cols[j].name)).collect();
    let values: Vec<String> = rows
        .iter()
        .map(|r| format!("({})", cols.iter().map(|&j| lit(&r[j], &t.cols[j])).collect::<Vec<_>>().join(", ")))
        .collect();
    Some(format!("INSERT INTO {} ({}) VALUES {}", qi(&t.name), names.join(", "), values.join(", ")))
}

/// Insert a trial's rows, leaving out the ones MySQL rejects. A table's rows go in as one
/// statement, and one by one where MySQL rejects that; a row rejected then is tried once more
/// after every table has had its turn, for the parent it may have waited for. The rows kept, per
/// table.
fn load(s: &mut Session, tables: &[Loaded], rows: &[Vec<Vec<Val>>]) -> Vec<usize> {
    let mut kept = vec![0usize; tables.len()];
    let mut waiting: Vec<(usize, usize)> = Vec::new();
    for (i, t) in tables.iter().enumerate() {
        let all: Vec<&Vec<Val>> = rows[i].iter().collect();
        let Some(sql) = insert_sql(t, &all) else { continue };
        if s.exec(&sql).is_ok() {
            kept[i] = all.len();
            continue;
        }
        for (j, row) in rows[i].iter().enumerate() {
            match insert_sql(t, &[row]).map(|sql| s.exec(&sql)) {
                Some(Ok(())) => kept[i] += 1,
                Some(Err(_)) => waiting.push((i, j)),
                None => {}
            }
        }
    }
    for (i, j) in waiting {
        if insert_sql(&tables[i], &[&rows[i][j]]).is_some_and(|sql| s.exec(&sql).is_ok()) {
            kept[i] += 1;
        }
    }
    kept
}

/// A bag of rows, in an order of its own: two bags are the same text when these are equal. The
/// bytes are compared as sent, so a NULL is no string and two values of a binary column that are
/// not the same bytes are not the same text.
fn sorted(rows: &[Row]) -> Vec<&Row> {
    let mut bag: Vec<&Row> = rows.iter().collect();
    bag.sort();
    bag
}

/// The names the pair's statements are prepared under: its two sides, and each side less the
/// other.
const SIDE_A: &str = "sqleq_a";
const SIDE_B: &str = "sqleq_b";
const A_LESS_B: &str = "sqleq_a_less_b";
const B_LESS_A: &str = "sqleq_b_less_a";
/// And the name each DDL statement is prepared under, in its turn.
const DDL: &str = "sqleq_ddl";

/// Whether MySQL finds a row of one side that the other has not got, on the instance as loaded:
/// `Ok(true)` when it does, `Err` when it cannot say. `ready` is whether the two statements that
/// ask are prepared, which the first call sees to.
///
/// Each side goes on lines of its own between its parentheses, since it may end in a `--`
/// comment that would swallow the rest of a line.
fn differ_on_server(s: &mut Session, a: &Side, b: &Side, ready: &mut bool) -> Result<bool, Raised> {
    if !*ready {
        for (name, x, y) in [(A_LESS_B, a, b), (B_LESS_A, b, a)] {
            match s.prepare(name, &format!("(\n{}\n) EXCEPT ALL (\n{}\n) LIMIT 1", x.body, y.body)) {
                Ok(()) => {}
                // Rows of two widths are not the same rows.
                Err(e) if e.code == Some(ER_WRONG_NUMBER_OF_COLUMNS_IN_SELECT) => return Ok(true),
                Err(e) => return Err(e),
            }
        }
        *ready = true;
    }
    for name in [A_LESS_B, B_LESS_A] {
        if !s.run(name)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A counterexample: the clock, where the pair reads it, and the rows of every table as MySQL
/// holds them, which is the instance both sides ran on whatever was drawn for it.
fn describe(s: &mut Session, tables: &[Loaded], clock: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(c) = clock {
        parts.push(format!("clock: {c} UTC"));
    }
    let mut shown = Vec::new();
    for t in tables {
        // A `BIT` column is sent as the bytes it is, and shown as the number it is.
        let cols: Vec<String> = t
            .cols
            .iter()
            .map(|c| if c.data_type == "bit" { format!("{} + 0", qi(&c.name)) } else { qi(&c.name) })
            .collect();
        let rows = match s.texts(&format!("SELECT {} FROM {}", cols.join(", "), qi(&t.name))) {
            Ok(rows) => rows,
            Err(e) => {
                shown.push(format!("{}=[cannot be read back: {}]", t.name, e.msg));
                continue;
            }
        };
        let mut rs: Vec<String> = rows
            .iter()
            .map(|r| {
                let cells: Vec<String> = r
                    .iter()
                    .zip(&t.model.cols)
                    .map(|(v, c)| match (v, c.vt) {
                        (None, _) => "NULL".to_string(),
                        (Some(v), VType::Integer | VType::Double | VType::Decimal(..)) => v.clone(),
                        (Some(v), _) => ql(v),
                    })
                    .collect();
                format!("({})", cells.join(","))
            })
            .collect();
        rs.sort();
        shown.push(format!("{}=[{}]", t.name, rs.join("; ")));
    }
    parts.push(shown.join("  "));
    parts.join("  |  ")
}

/// Test one pair on MySQL: see the module. The session must not be inside a transaction.
pub fn test_pair_mysql(s: &mut Session, a: &str, b: &str, ddl: &str, cfg: Config) -> Outcome {
    s.trips = 0;
    let mut timing = Timing::default();
    let verdict = run_pair(s, a, b, ddl, cfg, &mut timing);
    s.close_database();
    timing.round_trips = s.trips;
    Outcome { verdict, timing }
}

fn run_pair(s: &mut Session, a: &str, b: &str, ddl: &str, cfg: Config, timing: &mut Timing) -> Verdict {
    // --- what is read, before anything is sent ---
    let (side_a, side_b) = match (read_query(a), read_query(b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(v), _) | (_, Err(v)) => return v,
    };
    let (qa, qb) = (&side_a.stmt, &side_b.stmt);
    let clocked = side_a.clocked || side_b.clocked;
    let statements = match read_ddl(ddl) {
        Ok(st) if st.is_empty() => return Verdict::NoSchema,
        Ok(st) => st,
        Err(v) => return v,
    };

    // --- the schema, as written, in a database of its own ---
    let started = Instant::now();
    if let Err(e) = s.fresh_database() {
        return Verdict::Error(format!("ddl: {}", e.msg));
    }
    for st in &statements {
        if let Err(e) = s.prepare(DDL, st).and_then(|()| s.exec(&format!("EXECUTE {DDL}"))) {
            return Verdict::Error(format!("ddl: {}", e.msg));
        }
    }
    let tables = match catalog(s) {
        Ok(t) if t.is_empty() => return Verdict::NoSchema,
        Ok(t) => t,
        Err(v) => return v,
    };
    timing.ddl_ms = started.elapsed().as_secs_f64() * 1000.0;
    let schema: Schema = tables.iter().map(|t| (t.name.to_lowercase(), t.model.clone())).collect();
    let mut named: BTreeSet<String> = BTreeSet::new();
    for st in [qa, qb] {
        let _ = visit_relations(st, |name: &ObjectName| {
            named.insert(lower_name(name));
            ControlFlow::<()>::Continue(())
        });
    }
    if !named.iter().any(|n| schema.contains_key(n)) {
        return Verdict::NoTables;
    }

    // --- the cuts and the choices among tied rows, on the tables as MySQL holds them ---
    let (sa, sb) = (std::slice::from_ref(qa), std::slice::from_ref(qb));
    let cuts: Vec<limits::Cut> = limits::cuts_parsed(sa, &schema, Equality::Coercing)
        .into_iter()
        .chain(limits::cuts_parsed(sb, &schema, Equality::Coercing))
        .collect();
    // This engine binds no parameter, so every cut is a count that cuts.
    let open = |c: &limits::Cut| !c.total;
    let aggregates = match (qa, qb) {
        (Statement::Query(x), Statement::Query(y)) => arbitrary_aggregates(x).max(arbitrary_aggregates(y)),
        _ => Choice::Unbounded,
    };
    let choice = limits::choices_parsed(sa, &schema, Equality::Coercing)
        .max(limits::choices_parsed(sb, &schema, Equality::Coercing))
        .max(aggregates);
    if choice == Choice::Unbounded || cuts.iter().any(|c| !c.counted && open(c)) {
        return Verdict::NondetSkip;
    }
    let nondet = choice == Choice::Cardinality || cuts.iter().any(open);

    // --- the values beyond the small domains: the pair's literals, and each type's specials ---
    let harvested = literals::harvest_parsed([qa, qb]);
    let literal_pools: Vec<Vec<Vec<Val>>> = tables
        .iter()
        .map(|t| {
            t.cols
                .iter()
                .zip(&t.model.cols)
                .map(|(c, m)| match harvested.get(&m.name) {
                    Some(lits) if c.labels.is_empty() && !c.generated && m.vt != VType::Json => {
                        let mut vals = literals::values(m.vt, range_name(&c.data_type), lits);
                        // A string column held against a number is compared as a number, so the
                        // number's own text is a value worth a row.
                        if m.vt == VType::Varchar {
                            for l in lits {
                                if let literals::Lit::Number(n) = l {
                                    let v = Val::Str(n.clone());
                                    if !vals.contains(&v) {
                                        vals.push(v);
                                    }
                                }
                            }
                        }
                        vals.retain(|v| fits(c, v));
                        vals
                    }
                    _ => Vec::new(),
                })
                .collect()
        })
        .collect();
    let special_pools: Vec<Vec<Vec<Val>>> = tables
        .iter()
        .map(|t| t.cols.iter().zip(&t.model.cols).map(|(c, m)| specials(c, m.vt)).collect())
        .collect();
    let any = |pools: &[Vec<Vec<Val>>]| pools.iter().flatten().any(|p| !p.is_empty());
    let ordinary = cfg.total_trials();
    let literal_trials = if any(&literal_pools) { cfg.trials / 4 } else { 0 };
    let special_trials = if any(&special_pools) { cfg.trials / 4 } else { 0 };
    timing.trials = ordinary + literal_trials + special_trials;

    let mut full_rng = StdRng::seed_from_u64(cfg.seed);
    let mut small_rng = StdRng::seed_from_u64(cfg.seed ^ SMALL_STREAM);
    let mut literal_rng = StdRng::seed_from_u64(cfg.seed ^ LITERAL_STREAM);
    let mut special_rng = StdRng::seed_from_u64(cfg.seed ^ SPECIAL_STREAM);
    let small_trials = cfg.trials / 4;
    // Set once a special trial has run into the statement timeout: the rest of them are skipped.
    let mut special_over = false;
    let mut last_err: Option<String> = None;
    let mut ok_trials = 0usize;

    // --- the two sides, prepared once and run on every instance ---
    // What MySQL rejects here (a column that is not there, a select list `ONLY_FULL_GROUP_BY`
    // forbids, a second statement) it would reject on every instance.
    for (name, side) in [(SIDE_A, &side_a), (SIDE_B, &side_b)] {
        if let Err(e) = s.prepare(name, &side.body) {
            return Verdict::Error(e.msg);
        }
    }
    let mut comparison_ready = false;

    for i in 0..timing.trials {
        let literal = (ordinary..ordinary + literal_trials).contains(&i);
        let special = i >= ordinary + literal_trials;
        if special && special_over {
            continue;
        }
        let small = i < ordinary && i % 5 == 4 && i / 5 < small_trials;
        let t_trial = Instant::now();
        // By the trial's number, not the generator, so every value drawn is the one it would be.
        let (instant, clock) = CLOCKS[i % CLOCKS.len()];
        if let Err(e) = s.exec(&format!("SET timestamp = {instant}; START TRANSACTION")) {
            return Verdict::Error(e.msg);
        }
        let rng: &mut StdRng = if special {
            &mut special_rng
        } else if literal {
            &mut literal_rng
        } else if small {
            &mut small_rng
        } else {
            &mut full_rng
        };
        let pools = if special {
            Some(&special_pools)
        } else if literal {
            Some(&literal_pools)
        } else {
            None
        };
        let rowdata: Vec<Vec<Vec<Val>>> = tables
            .iter()
            .enumerate()
            .map(|(ti, t)| {
                let size = if small { small_size(rng, cfg.nrows) } else { cfg.nrows };
                let mut rows: Vec<Vec<Val>> = Vec::with_capacity(size);
                for _ in 0..size {
                    let row: Vec<Val> = t
                        .cols
                        .iter()
                        .zip(&t.model.cols)
                        .enumerate()
                        .map(|(j, (c, m))| match pools.map(|p| &p[ti][j]) {
                            Some(pool) if !pool.is_empty() && rng.random_bool(0.5) => {
                                pool.choose(rng).unwrap().clone()
                            }
                            _ => draw(c, m, rng),
                        })
                        .collect();
                    if fresh(&t.model, &rows, &row) {
                        rows.push(row);
                    }
                }
                rows
            })
            .collect();
        let kept = load(s, &tables, &rowdata);
        timing.rows_tried += rowdata.iter().map(Vec::len).sum::<usize>();
        timing.rows_kept += kept.iter().sum::<usize>();
        for (ti, t) in tables.iter().enumerate() {
            let e = timing.rows_by_table.entry(t.name.clone()).or_default();
            e.0 += rowdata[ti].len();
            e.1 += kept[ti];
        }

        let sides = s.run(SIDE_A).and_then(|ra| s.run(SIDE_B).map(|rb| (ra, rb)));
        let (ra, rb) = match sides {
            Ok(both) => both,
            Err(e) => {
                let _ = s.exec("ROLLBACK");
                timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
                if e.code == Some(ER_QUERY_TIMEOUT) {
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
        ok_trials += 1;
        let mut verdict = None;
        if sorted(&ra) != sorted(&rb) && !(nondet && ra.len() == rb.len()) {
            // The text differs. Two sizes are a difference whatever the values; one size may
            // still hold the same values, which is MySQL's to say.
            let real = if ra.len() != rb.len() {
                true
            } else {
                match differ_on_server(s, &side_a, &side_b, &mut comparison_ready) {
                    Ok(true) => true,
                    Ok(false) => {
                        timing.eq_agreed += 1;
                        false
                    }
                    Err(e) => {
                        timing.uncomparable += 1;
                        last_err = Some(format!("uncomparable: {}", e.msg));
                        false
                    }
                }
            };
            if real {
                verdict = Some(Verdict::NotEquivalent(describe(s, &tables, clocked.then_some(clock))));
            }
        }
        if let Err(e) = s.exec("ROLLBACK") {
            return Verdict::Error(e.msg);
        }
        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
        if let Some(v) = verdict {
            return v;
        }
    }
    match (ok_trials, last_err) {
        (0, Some(e)) => Verdict::Error(e),
        (_, Some(e)) => Verdict::NoCounterexamplePartial { ok: ok_trials, last_err: e },
        (_, None) => Verdict::NoCounterexample,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(sql: &str) -> Query {
        match read_query(sql).map(|side| side.stmt) {
            Ok(Statement::Query(q)) => *q,
            other => panic!("{sql}: {other:?}"),
        }
    }

    fn refusal(sql: &str) -> String {
        match read_query(sql) {
            Err(v) => v.label(),
            Ok(_) => panic!("{sql} was read"),
        }
    }

    #[test]
    fn a_side_is_one_select_over_the_pairs_own_tables() {
        for sql in [
            "SELECT a, b FROM t LIMIT 1, 2",
            "SELECT `a` FROM `t` WHERE b = \"x\" AND c <=> NULL",
            "WITH q AS (SELECT a FROM t) SELECT * FROM q",
            "(SELECT a FROM t) UNION ALL (SELECT b FROM u) ORDER BY 1 LIMIT 3",
            "SELECT IFNULL(a, 0), IF(a > 1, 'x', 'y'), a DIV 2, DATE_ADD(d, INTERVAL 1 DAY) FROM t",
        ] {
            assert!(read_query(sql).is_ok(), "{sql}: {:?}", read_query(sql).err().map(|v| v.label()));
        }
        for (sql, why) in [
            ("SELECT a FROM other.t", "a table named with its database"),
            ("SELECT other.f(a) FROM t", "a function named with its database"),
            ("SELECT a FROM t WHERE a = ?", "parameters"),
            ("SELECT a INTO @v FROM t", "session"),
            ("SELECT @@sql_mode", "session"),
            ("SELECT a FROM t FOR UPDATE", "a locking clause"),
            ("SELECT a FROM t INTO OUTFILE '/tmp/x'", "writes a file"),
            ("SELECT a FROM t; SELECT b FROM t", "2 statements"),
            ("DELETE FROM t", "not a query"),
            ("WITH q AS (SELECT 1) DELETE FROM t", "not a query"),
            ("EXPLAIN SELECT a FROM t", "explain"),
            ("SELECT a COLLATE utf8mb4_general_ci FROM t", "collation"),
            ("SELECT CONVERT(a USING latin1) FROM t", "collation"),
            ("SELECT _latin1'x' FROM t", "collation"),
            ("SELECT N'x' FROM t", "collation"),
            ("SELECT DATABASE() FROM t", "session"),
            ("SELECT CURRENT_USER FROM t", "session"),
            ("SELECT /*! STRAIGHT_JOIN */ a FROM t", "lex"),
        ] {
            let got = refusal(sql);
            assert!(got.starts_with("NOT-COMPARABLE") && got.contains(why), "{sql}: {got}");
        }
        for sql in ["SELECT RAND() FROM t", "SELECT a FROM t WHERE d < SYSDATE()", "SELECT UUID()"] {
            assert_eq!(refusal(sql), "NONDET-SKIP", "{sql}");
        }
        // A column or a string of such a name is no call.
        assert!(read_query("SELECT `rand`, 'uuid()', version FROM t").is_ok());
    }

    #[test]
    fn a_side_is_handed_over_without_the_semicolon_that_ends_it() {
        let body = |sql: &str| read_query(sql).unwrap().body;
        assert_eq!(body("SELECT a FROM t;"), "SELECT a FROM t");
        assert_eq!(body("  SELECT a FROM t ; -- done\n"), "SELECT a FROM t");
        assert_eq!(body("SELECT ';' FROM t -- note"), "SELECT ';' FROM t -- note");
        assert!(!read_query("SELECT a FROM t -- note").unwrap().clocked);
        assert!(read_query("SELECT a FROM t WHERE d < NOW()").unwrap().clocked);
        assert!(read_query("SELECT a FROM t WHERE d < CURRENT_DATE").unwrap().clocked);
    }

    #[test]
    fn only_a_pairs_own_tables_are_created() {
        let ok = "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(10)) ENGINE=InnoDB;\n\
                  CREATE UNIQUE INDEX i ON t (s);\nALTER TABLE t ADD COLUMN n INT;\nDROP TABLE IF EXISTS u";
        assert_eq!(read_ddl(ok).unwrap().len(), 4);
        // A column may be called what a table option is called.
        assert!(read_ddl("CREATE TABLE t (directory INT, connection VARCHAR(5), data DECIMAL(4,1) DEFAULT 1.5)").is_ok());
        for ddl in [
            "CREATE TABLE other.t (id INT)",
            "CREATE TEMPORARY TABLE t (id INT)",
            "CREATE TABLE t AS SELECT 1",
            "CREATE TABLE t LIKE u",
            "CREATE VIEW v AS SELECT 1",
            "DROP DATABASE mysql",
            "ALTER TABLE t RENAME TO other.t",
            "DROP TABLE other.t",
            "CREATE INDEX i ON other.t (a)",
            "USE mysql",
            "CREATE TABLE t (id INT); INSERT INTO t VALUES (1)",
            "SET GLOBAL sql_mode = ''",
            "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW SET NEW.a = 1",
            "CREATE TABLE t (id INT, FOREIGN KEY (id) REFERENCES other.u (id))",
            "CREATE TABLE t (id INT) DATA DIRECTORY = '/var/tmp'",
            "CREATE TABLE t (id INT) ENGINE=FEDERATED CONNECTION='mysql://host/db/t'",
            "CREATE TABLE t (id INT DEFAULT (@x))",
            "CREATE TABLE t (id INT) /*!50100 PARTITION BY HASH (id) */",
        ] {
            match read_ddl(ddl) {
                Err(Verdict::NotComparable(why)) => assert!(why.starts_with("ddl: "), "{ddl}: {why}"),
                other => panic!("{ddl}: {:?}", other.map_err(|v| v.label())),
            }
        }
    }

    #[test]
    fn an_aggregate_in_an_order_of_its_own_is_determined() {
        let choice = |sql: &str| arbitrary_aggregates(&query(sql));
        assert_eq!(choice("SELECT a, COUNT(*) FROM t GROUP BY a"), Choice::Determined);
        assert_eq!(
            choice("SELECT d, GROUP_CONCAT(DISTINCT p ORDER BY p SEPARATOR ',') FROM t GROUP BY d"),
            Choice::Determined
        );
        assert_eq!(choice("SELECT GROUP_CONCAT(p ORDER BY p DESC) FROM t"), Choice::Determined);
        // No order, or an order of something else: the text is open, the row is there.
        assert_eq!(choice("SELECT d, GROUP_CONCAT(p) FROM t GROUP BY d"), Choice::Cardinality);
        assert_eq!(choice("SELECT GROUP_CONCAT(p ORDER BY q) FROM t"), Choice::Cardinality);
        assert_eq!(choice("SELECT d, ANY_VALUE(p) FROM t GROUP BY d"), Choice::Cardinality);
        // Read by anything but the select list, it can decide which rows there are.
        assert_eq!(choice("SELECT d FROM t GROUP BY d HAVING GROUP_CONCAT(p) = 'a,b'"), Choice::Unbounded);
        assert_eq!(choice("SELECT DISTINCT ANY_VALUE(p) FROM t GROUP BY d"), Choice::Unbounded);
        assert_eq!(
            choice("SELECT x FROM (SELECT ANY_VALUE(p) AS x FROM t GROUP BY d) q WHERE x = 'a'"),
            Choice::Unbounded
        );
    }

    /// A session on the server [`URL_VAR`] names, or `None` where there is none: these tests are
    /// skipped then, unless `SQLEQ_MYSQL_REQUIRED` is set, as `tests/fuzz/mysql_engine.rs` is.
    fn live() -> Option<Session> {
        match Server::connect().and_then(|server| server.session()) {
            Ok(session) => Some(session),
            Err(e) if std::env::var_os("SQLEQ_MYSQL_REQUIRED").is_none() => {
                eprintln!("skipped, no MySQL {SERIES}: {e}");
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    /// The server's own reading, whatever this crate read: `PREPARE` takes one statement.
    #[test]
    fn the_server_takes_one_statement_of_a_pairs_text() {
        let Some(mut s) = live() else { return };
        s.fresh_database().unwrap();
        s.exec("CREATE TABLE t (id INT)").unwrap();
        let e = s.prepare(SIDE_A, "SELECT id FROM t; DROP TABLE t").unwrap_err();
        assert_eq!(e.code, Some(1064), "{e:?}");
        // The table is still there.
        s.prepare(SIDE_A, "SELECT id FROM t").unwrap();
        assert!(s.run(SIDE_A).unwrap().is_empty());
        // A quote, a backslash and a line break in the text reach the server as written.
        s.prepare(SIDE_B, "SELECT 'it''s', 'a\\\\b', 'c\\'d', \"e\"\n, 'f\ng' -- '").unwrap();
        let text = |v: &str| Some(v.to_string());
        assert_eq!(
            s.texts(&format!("EXECUTE {SIDE_B}")).unwrap(),
            [[text("it's"), text("a\\b"), text("c'd"), text("e"), text("f\ng")]]
        );
        // An error names no database of this engine's.
        let e = s.prepare(SIDE_A, "SELECT id FROM nowhere").unwrap_err();
        assert_eq!(e.msg, "Table 'nowhere' doesn't exist");
        s.close_database();
        assert!(s.current.is_none() && s.prepared.is_empty());
    }

    /// Every setting the module says a session has, it has, whatever the server's own are.
    #[test]
    fn a_session_holds_the_settings_it_was_given() {
        let Some(mut s) = live() else { return };
        for (name, value) in PINNED {
            let got = s.texts(&format!("SELECT @@SESSION.{name}")).unwrap().remove(0).remove(0);
            assert_eq!(got.as_deref(), Some(value.trim_matches('\'')), "{name}");
        }
        for name in ["character_set_client", "character_set_connection", "character_set_results"] {
            let got = s.texts(&format!("SELECT @@SESSION.{name}")).unwrap().remove(0).remove(0);
            assert_eq!(got.as_deref(), Some("utf8mb4"), "{name}");
        }
        let got = s.texts("SELECT @@SESSION.collation_connection").unwrap().remove(0).remove(0);
        assert_eq!(got.as_deref(), Some(COLLATION));
        // A database made for a pair gives its tables that collation, and a literal has it.
        s.fresh_database().unwrap();
        s.exec("CREATE TABLE t (s VARCHAR(5), e ENUM('a'), x TEXT)").unwrap();
        let collations = s
            .texts(
                "SELECT DISTINCT COLLATION_NAME FROM information_schema.COLUMNS \
                 WHERE TABLE_SCHEMA = DATABASE() UNION SELECT COLLATION('a')",
            )
            .unwrap();
        assert_eq!(collations, [[Some(COLLATION.to_string())]]);
        s.close_database();
    }

    #[test]
    fn a_database_is_owned_by_the_lock_in_its_name() {
        assert_eq!(owner("sqleq_fz_1a2bx3cx0_7"), Some("1a2bx3cx0"));
        assert_eq!(owner("sqleq_fz_"), None);
        assert_eq!(owner("sqleq_fz_x"), None);
        assert_eq!(owner("someone_elses"), None);
        assert_eq!(owner("sqleq_fz_a';DROP_1"), None);
    }

    #[test]
    fn literals_are_written_as_mysql_reads_them() {
        assert_eq!(ql(r"it's a \ b"), r"'it''s a \\ b'");
        assert_eq!(qi("a`b"), "`a``b`");
        assert_eq!(enum_labels("enum('a','it''s','')"), ["a", "it's", ""]);
        assert!(enum_labels("varchar(3)").is_empty());
    }
}
