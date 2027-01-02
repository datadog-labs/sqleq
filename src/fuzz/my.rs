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
//! (`COLLATE`, `CONVERT`, `_utf8mb4'…'`, `N'…'`) is not run. Nor is one whose strings get another
//! collation unnamed: `CAST(… AS NCHAR)`, and the string of a JSON value.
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
//! statement is MySQL's reading and not only this crate's (`Session::prepare`); it is prepared
//! anew for each instance, since MySQL 8.4 may return other rows the second time it runs a
//! prepared statement than the first (a `WITH` query read in `FROM` and under `NOT IN` loses
//! some), so every `EXECUTE` is its statement's first. So this engine
//! compares query pairs only: no mutations, no parameters, no views, routines or triggers. And a
//! side calls only a function known to return what its arguments determine (`KNOWN_FUNCS`),
//! whatever quotes its name is in: a server registers functions of its own, some of which write
//! to it.
//!
//! **A side is read as MySQL reads it.** What is read of a side is read off sqlparser's tree,
//! where `||` and `XOR` bind tighter than `=`; to MySQL they bind looser than `AND`. The parser
//! is handed `OR` for `||`, which is what it is, and a side with an `XOR` is not compared
//! (`read_query`).
//!
//! **The rows are MySQL's to accept.** The tables are read back from `information_schema` once
//! the DDL has run, rows are drawn for every one of them, parents of a foreign key first, and
//! each row MySQL rejects (a key, a `CHECK`, a foreign key, a value its strict mode will not
//! store) is left out, so every instance is one the DDL allows. Each trial runs in a transaction
//! that is rolled back; a table that is not InnoDB would keep its rows, and is not loaded.
//!
//! **A table whose constraints no drawn row meets gets rows of its own.** Where the DDL has a
//! `CHECK` that holds a column against constants, or a foreign key, a last `--trials / 4` trials
//! draw a held column from the values its `CHECK` accepts and fill a foreign key from a row
//! MySQL accepted into the table it references ([`crate::fuzz::constraints`]). They count
//! toward nothing: a pair can only gain a counterexample by them.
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
//! `1 = '1.0'` holds. A `FLOAT` or a `DOUBLE` is compared as a number and to a tolerance
//! (`float_bags`): `-0` equals `0` and is another row to `EXCEPT ALL`, and the last digits of a
//! sum or a variance are the order's the rows were read in.
//!
//! **A choice among tied rows is no difference**, as on the other engines
//! ([`crate::fuzz::limits`]), with one rule of MySQL's own: an equality between a string and a
//! number pins neither ([`limits::Equality::Coercing`]). `GROUP_CONCAT` in an order its own
//! `ORDER BY` does not settle, `ANY_VALUE`, `JSON_ARRAYAGG` and `JSON_OBJECTAGG` leave only the
//! number of rows to compare where they are read by the select list alone, and nothing anywhere
//! else (`arbitrary_aggregates`). And a column MySQL returns of a group through an equality that
//! converts, a string held equal to a number, is whichever string it met: such a pair is
//! `NONDET-SKIP` (`coerced_dependence`).
//!
//! **A pair ends.** A `SELECT` has ten seconds, which MySQL keeps; any statement has a minute
//! (`STATEMENT_WAIT`) and a pair two (`PAIR_BUDGET`), which the engine keeps, since a `CHECK`
//! can hold an `INSERT` for as long as it likes. A connection that is lost is opened again and
//! the pair tested once more ([`test_pair_mysql`]).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use mysql::consts::ColumnType;
use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder};
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{RngExt, SeedableRng};
use sqlparser::ast::{
    visit_relations, AlterTableOperation, BinaryOperator, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentClause, FunctionArguments, GroupByExpr, InTarget, JoinConstraint, JoinOperator, ObjectName,
    ObjectNamePart, ObjectType, OrderByKind, Query, Select, SelectItem, SetExpr, Statement, TableFactor,
    TableWithJoins, UnaryOperator, Value, Visit, Visitor,
};
use sqlparser::dialect::MySqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, TokenWithSpan};

use crate::fuzz::constraints::{self, Fk, Pool};
use crate::fuzz::gen::{beyond, randval, Val};
use crate::fuzz::lex::{is_literal_token, lex_as_mysql, split_statements_mysql, Tok};
use crate::fuzz::limits::{self, Choice, Equality, Family};
use crate::fuzz::literals;
use crate::fuzz::pair::{order_broken, order_witness, small_size, Config, Verdict, SMALL_STREAM};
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
/// engine's own limits. Each is set on every connection, so that a server started with other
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
    // The engine's own: a `SELECT` is given ten seconds, as a statement is on Postgres, a row
    // lock two, and a lock on a table or a database five (a database a killed connection still
    // holds is left to the sweep, not waited a year for).
    ("max_execution_time", "10000"),
    ("innodb_lock_wait_timeout", "2"),
    ("lock_wait_timeout", "5"),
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
/// And the constraint trials', apart from every other as well.
const CONSTRAINT_STREAM: u64 = 0xc0a5_7a1e_5eed_3306;

/// The server's error for a `SELECT` that ran past `max_execution_time`.
const ER_QUERY_TIMEOUT: u16 = 3024;
/// The server's error for the operands of a set operation that differ in width.
const ER_WRONG_NUMBER_OF_COLUMNS_IN_SELECT: u16 = 1222;

/// How long the client waits for the server's answer to one statement. A `SELECT` is cut off by
/// the server long before ([`PINNED`]); this is for the statements the server gives no limit to, an
/// `INSERT` whose `CHECK` constraint is as slow as its author made it.
const STATEMENT_WAIT: Duration = Duration::from_secs(60);

/// How long a pair's trials may run. One that is not through by then is answered on the trials it
/// did run.
const PAIR_BUDGET: Duration = Duration::from_secs(120);

/// What became of the connection a statement failed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// Up: the server answered, with an error of its own.
    Up,
    /// Down: the server went away, or sent what the client could not read.
    Down,
    /// No answer within [`STATEMENT_WAIT`]. The server may still be at work on the statement.
    Silent,
}

/// What the server raised: its error number, where it is the server's, the first line of its
/// message, bounded like the other engines', and what became of the connection.
#[derive(Clone, Debug)]
struct Raised {
    code: Option<u16>,
    msg: String,
    line: Line,
}

fn raised(e: mysql::Error) -> Raised {
    raised_in(e, None)
}

/// [`raised`], without the name of the pair's database: it is made up here and differs from one
/// run to the next, and a verdict's text should not.
fn raised_in(e: mysql::Error, database: Option<&str>) -> Raised {
    use std::io::ErrorKind;
    let (code, text, line) = match e {
        mysql::Error::MySqlError(m) => (Some(m.code), m.message, Line::Up),
        mysql::Error::IoError(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            (None, format!("no answer from the server in {} s", STATEMENT_WAIT.as_secs()), Line::Silent)
        }
        other => (None, other.to_string(), Line::Down),
    };
    let mut first = text.lines().next().unwrap_or("").to_string();
    if let Some(db) = database {
        first = first.replace(&format!("{db}."), "");
    }
    Raised { code, msg: first.chars().take(240).collect(), line }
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
        let opts: Opts = OptsBuilder::from_opts(opts)
            .db_name(None::<String>)
            .read_timeout(Some(STATEMENT_WAIT))
            .write_timeout(Some(STATEMENT_WAIT))
            .into();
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
        let (conn, token) = open(&self.opts)?;
        Ok(Session {
            conn,
            opts: self.opts.clone(),
            token,
            made: 0,
            current: None,
            prepared: Vec::new(),
            trips: 0,
            line: Line::Up,
        })
    }
}

/// A connection with the session pinned, and the token of the lock it holds, which names its
/// databases.
fn open(opts: &Opts) -> Result<(Conn, String), String> {
    let mut conn = Conn::new(opts.clone()).map_err(|e| raised(e).msg)?;
    let sets: Vec<String> = PINNED.iter().map(|(name, value)| format!("SESSION {name} = {value}")).collect();
    conn.query_drop(format!("SET {}", sets.join(", "))).map_err(|e| raised(e).msg)?;
    conn.query_drop(format!("SET NAMES utf8mb4 COLLATE {COLLATION}")).map_err(|e| raised(e).msg)?;
    for (name, want) in HELD {
        let got: Option<String> = conn.query_first(format!("SELECT @@{name}")).map_err(|e| raised(e).msg)?;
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
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let token = format!(
        "{:x}x{:x}x{:x}",
        std::process::id(),
        nanos,
        SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let locked: Option<Option<i64>> =
        conn.query_first(format!("SELECT GET_LOCK('{DB_PREFIX}{token}', 0)")).map_err(|e| raised(e).msg)?;
    if locked != Some(Some(1)) {
        return Err(format!("cannot take the lock {DB_PREFIX}{token}"));
    }
    Ok((conn, token))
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
    /// What the connection was opened with, to open another by ([`Session::reconnect`]).
    opts: Opts,
    token: String,
    made: u64,
    current: Option<String>,
    /// The statements of the pair's own text the server holds prepared, by name.
    prepared: Vec<&'static str>,
    trips: usize,
    /// What became of the connection on the last statement that failed on it.
    line: Line,
}

/// The rows of a result, in the order the server sent them, which of its columns are `FLOAT` or
/// `DOUBLE`, and how the values of each are told apart ([`Kind`]).
struct Answer {
    rows: Vec<Row>,
    floats: Vec<bool>,
    kinds: Vec<Kind>,
}

/// How two values of one result column are told apart by what the server sends for them, where
/// the two lists a pair returns are read place by place ([`out_of_order`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A `FLOAT` or a `DOUBLE`: as numbers, to the tolerance two bags of them are compared to
    /// ([`FLOAT_TOLERANCE`]).
    Float,
    /// A type the server sends one text for each value of, within one column: an integer, a
    /// decimal, a date or a time, and a string, which this engine holds to a binary collation
    /// (see the module). Two texts are two values, and sort apart.
    Exact,
    /// Any other (`JSON`, whose `1` and `1.0` are one value; `BIT`; a geometry): not read.
    Other,
}

impl Kind {
    fn of(ty: ColumnType) -> Kind {
        use ColumnType::*;
        match ty {
            MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => Kind::Float,
            MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_INT24 | MYSQL_TYPE_LONG | MYSQL_TYPE_LONGLONG
            | MYSQL_TYPE_YEAR | MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL | MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE
            | MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 | MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2
            | MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 | MYSQL_TYPE_VARCHAR | MYSQL_TYPE_VAR_STRING
            | MYSQL_TYPE_STRING | MYSQL_TYPE_ENUM | MYSQL_TYPE_SET | MYSQL_TYPE_TINY_BLOB
            | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BLOB => Kind::Exact,
            _ => Kind::Other,
        }
    }
}

impl Session {
    /// Note what an error says of the connection, and hand it on.
    fn note(&mut self, e: Raised) -> Raised {
        if e.line != Line::Up {
            self.line = e.line;
        }
        e
    }

    /// Run a statement this engine wrote.
    fn exec(&mut self, sql: &str) -> Result<(), Raised> {
        self.trips += 1;
        let database = self.current.clone();
        let done = self.conn.query_drop(sql).map_err(|e| raised_in(e, database.as_deref()));
        done.map_err(|e| self.note(e))
    }

    /// The first result set of a statement this engine wrote.
    fn answer(&mut self, sql: &str) -> Result<Answer, Raised> {
        self.trips += 1;
        let database = self.current.clone();
        let read = read_answer(&mut self.conn, sql).map_err(|e| raised_in(e, database.as_deref()));
        read.map_err(|e| self.note(e))
    }

    /// The rows of the first result set of a statement this engine wrote.
    fn rows(&mut self, sql: &str) -> Result<Vec<Row>, Raised> {
        self.answer(sql).map(|a| a.rows)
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

    /// The result of the statement prepared under `name`, on the tables as they are now.
    fn run(&mut self, name: &'static str) -> Result<Answer, Raised> {
        self.answer(&format!("EXECUTE {name}"))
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

    /// Whether the session has no connection to run a pair on: the last one went down, or gave
    /// no answer, and no other could be opened. A worker that finds this stops, so that the pairs
    /// it would have drawn are left without a verdict rather than given an error for one.
    pub fn lost(&self) -> bool {
        self.line != Line::Up
    }

    /// Open another connection in place of one that went down or gave no answer, and drop the
    /// database the pair that was on it had.
    ///
    /// The old connection is closed without a word to it: after a wait that ran out, the server
    /// may still be at work on its statement, and would be waited for again. It is killed from the
    /// new one instead, which ends the statement and frees the database it held.
    fn reconnect(&mut self) -> Result<(), String> {
        let (conn, token) = open(&self.opts)?;
        let old = std::mem::replace(&mut self.conn, conn);
        let old_id = old.connection_id();
        drop(old);
        self.token = token;
        self.made = 0;
        self.prepared.clear();
        self.line = Line::Up;
        let _ = self.conn.query_drop(format!("KILL {old_id}"));
        if let Some(name) = self.current.take() {
            // Held by the old connection's statement until the kill reaches it; a database still
            // held when the wait for it runs out is left to the next run's sweep.
            let _ = self.conn.query_drop(format!("DROP DATABASE IF EXISTS {}", qi(&name)));
        }
        Ok(())
    }
}

/// The first result set of `sql` on `conn`: each value as the bytes the server sends for it, and
/// what the server types each column.
fn read_answer(conn: &mut Conn, sql: &str) -> Result<Answer, mysql::Error> {
    let mut result = conn.query_iter(sql)?;
    let mut answer = Answer { rows: Vec::new(), floats: Vec::new(), kinds: Vec::new() };
    if let Some(set) = result.iter() {
        answer.kinds = set.columns().as_ref().iter().map(|c| Kind::of(c.column_type())).collect();
        answer.floats = answer.kinds.iter().map(|k| *k == Kind::Float).collect();
        for row in set {
            answer.rows.push(
                row?.unwrap()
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
    Ok(answer)
}

impl Drop for Session {
    fn drop(&mut self) {
        // A connection that is down has nothing to be told, and one that gave no answer would be
        // waited for again.
        if self.line == Line::Up {
            self.close_database();
        }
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
    /// Its foreign keys, column by column.
    references: Vec<Reference>,
}

/// A foreign key as `information_schema` names it: the table it references, and each of its
/// columns with the column referenced.
#[derive(Clone, Debug)]
struct Reference {
    constraint: String,
    parent: String,
    columns: Vec<(String, String)>,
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
        tables.push(Loaded {
            name,
            cols: Vec::new(),
            model: Table::default(),
            parents: BTreeSet::new(),
            references: Vec::new(),
        });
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
            "SELECT TABLE_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, CONSTRAINT_NAME, \
                    COLUMN_NAME, REFERENCED_COLUMN_NAME \
             FROM information_schema.KEY_COLUMN_USAGE \
             WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION",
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
            let column = (text(&r[4]), text(&r[5]));
            match t.references.last_mut() {
                Some(last) if last.constraint == text(&r[3]) => last.columns.push(column),
                _ => t.references.push(Reference {
                    constraint: text(&r[3]),
                    parent: text(&r[2]),
                    columns: vec![column],
                }),
            }
        }
    }
    Ok(parents_first(tables))
}

/// Each table's foreign keys by the place of their tables and columns in `tables`, for
/// [`constraints::refer`]. One that names a table or a column that is not there is left out.
fn foreign_keys(tables: &[Loaded]) -> Vec<Vec<Fk>> {
    let place = |t: &Loaded, name: &str| t.cols.iter().position(|c| c.name.eq_ignore_ascii_case(name));
    let key = |t: &Loaded, r: &Reference| {
        let parent = tables.iter().position(|p| p.name.eq_ignore_ascii_case(&r.parent))?;
        let cols: Option<Vec<usize>> = r.columns.iter().map(|(c, _)| place(t, c)).collect();
        let to: Option<Vec<usize>> = r.columns.iter().map(|(_, c)| place(&tables[parent], c)).collect();
        Some(Fk { cols: cols?, parent, to: to? })
    };
    tables.iter().map(|t| t.references.iter().filter_map(|r| key(t, r)).collect()).collect()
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

/// The aggregate functions among [`KNOWN_FUNCS`]: a column inside a call of one is not a column of
/// the row a grouped query returns ([`coerced_dependence`]).
const AGGREGATES: &[&str] = &[
    "any_value",
    "avg",
    "bit_and",
    "bit_or",
    "bit_xor",
    "count",
    "group_concat",
    "max",
    "min",
    "std",
    "stddev",
    "stddev_pop",
    "stddev_samp",
    "sum",
    "var_pop",
    "var_samp",
    "variance",
];

/// The functions a side may call: the built-in ones of MySQL 8.4 that are a function of their
/// arguments, of the session as [`PINNED`] sets it and of the clock `SET timestamp` holds, and
/// whose strings are of the connection's character set and collation.
///
/// It is a list of what is known and not of what is feared, because a name MySQL resolves is not
/// only a built-in function's: a stock server registers functions of its components that write to
/// its own tables, and a name in backticks before a `(` is still a call. A function that is not
/// here makes the pair `NOT-COMPARABLE`; one of [`NONDET_FUNCS`] makes it `NONDET-SKIP`.
///
/// Left out on purpose: the JSON functions, whose strings are of `utf8mb4_bin`, which pads;
/// `CHAR()` and `CONVERT()`, which can name a character set; the functions of
/// [`SESSION_FUNCS`]; and whatever reads or changes the server (locks, files, replication, the
/// performance schema).
const KNOWN_FUNCS: &[&str] = &[
    // Flow of control and comparison.
    "coalesce",
    "greatest",
    "if",
    "ifnull",
    "isnull",
    "least",
    "nullif",
    "row",
    "strcmp",
    // Numbers.
    "abs",
    "acos",
    "asin",
    "atan",
    "atan2",
    "bit_count",
    "ceil",
    "ceiling",
    "conv",
    "cos",
    "cot",
    "crc32",
    "degrees",
    "exp",
    "floor",
    "ln",
    "log",
    "log10",
    "log2",
    "mod",
    "pi",
    "pow",
    "power",
    "radians",
    "round",
    "sign",
    "sin",
    "sqrt",
    "tan",
    "truncate",
    // Strings.
    "ascii",
    "bin",
    "bit_length",
    "char_length",
    "character_length",
    "concat",
    "concat_ws",
    "elt",
    "export_set",
    "field",
    "find_in_set",
    "format",
    "from_base64",
    "hex",
    "insert",
    "instr",
    "lcase",
    "left",
    "length",
    "locate",
    "lower",
    "lpad",
    "ltrim",
    "make_set",
    "md5",
    "mid",
    "oct",
    "octet_length",
    "ord",
    "position",
    "quote",
    "regexp_instr",
    "regexp_like",
    "regexp_replace",
    "regexp_substr",
    "repeat",
    "replace",
    "reverse",
    "right",
    "rpad",
    "rtrim",
    "sha",
    "sha1",
    "sha2",
    "soundex",
    "space",
    "substr",
    "substring",
    "substring_index",
    "to_base64",
    "trim",
    "ucase",
    "unhex",
    "upper",
    // Dates and times. The readings of the clock are held by `SET timestamp`.
    "adddate",
    "addtime",
    "convert_tz",
    "curdate",
    "current_date",
    "current_time",
    "current_timestamp",
    "curtime",
    "date",
    "date_add",
    "date_format",
    "date_sub",
    "datediff",
    "day",
    "dayname",
    "dayofmonth",
    "dayofweek",
    "dayofyear",
    "extract",
    "from_days",
    "from_unixtime",
    "get_format",
    "hour",
    "last_day",
    "localtime",
    "localtimestamp",
    "makedate",
    "maketime",
    "microsecond",
    "minute",
    "month",
    "monthname",
    "now",
    "period_add",
    "period_diff",
    "quarter",
    "sec_to_time",
    "second",
    "str_to_date",
    "subdate",
    "subtime",
    "time",
    "time_format",
    "time_to_sec",
    "timediff",
    "timestamp",
    "timestampadd",
    "timestampdiff",
    "to_days",
    "to_seconds",
    "unix_timestamp",
    "utc_date",
    "utc_time",
    "utc_timestamp",
    "week",
    "weekday",
    "weekofyear",
    "year",
    "yearweek",
    // Aggregates ([`AGGREGATES`]) and `GROUPING`.
    "any_value",
    "avg",
    "bit_and",
    "bit_or",
    "bit_xor",
    "count",
    "group_concat",
    "grouping",
    "max",
    "min",
    "std",
    "stddev",
    "stddev_pop",
    "stddev_samp",
    "sum",
    "var_pop",
    "var_samp",
    "variance",
    // Window functions.
    "cume_dist",
    "dense_rank",
    "first_value",
    "lag",
    "last_value",
    "lead",
    "nth_value",
    "ntile",
    "percent_rank",
    "rank",
    "row_number",
    // Values of other kinds, each a function of its argument.
    "bin_to_uuid",
    "inet6_aton",
    "inet6_ntoa",
    "inet_aton",
    "inet_ntoa",
    "is_ipv4",
    "is_ipv6",
    "is_uuid",
    "uuid_to_bin",
];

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
            Token::Arrow | Token::LongArrow => {
                return Err(refuse(
                    "collation: `->` and `->>` give a JSON value's string, which is compared with padding"
                        .to_string(),
                ))
            }
            _ => {}
        }
        // A call, whatever quotes the name is in: MySQL resolves `` `rand`() `` to `RAND()`.
        let called = matches!(next, Some(Token::LParen));
        if let (true, Token::Word(name)) = (called, &t.token) {
            let name = name.value.to_lowercase();
            if NONDET_FUNCS.contains(&name.as_str()) {
                return Err(Verdict::NondetSkip);
            }
            if SESSION_FUNCS.contains(&name.as_str()) {
                return Err(refuse(format!("session: `{name}` reads the session or the server, not the tables")));
            }
        }
        let Some(w) = word(t) else { continue };
        if w.starts_with('@') {
            return Err(refuse(format!("session: `{w}` is a variable of the session or the server")));
        }
        if w.starts_with('_') && next.is_some_and(is_literal_token) {
            return Err(refuse(format!("collation: `{w}'…'` is a string of another character set")));
        }
        if w == "current_user" || w == "current_role" {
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
            // `CAST(s AS NCHAR)` is a string of `utf8mb3_general_ci`, under which `'a' = 'A'`.
            "nchar" | "national" => {
                return Err(refuse("collation: `NCHAR` is a string of another character set".to_string()))
            }
            // `XOR` binds between `AND` and `OR` in MySQL, and above `=` as read here, where no
            // operator binds between those two: `id = 1 AND b = 2 XOR c = 1` would be read as a
            // statement that holds `id = 1`.
            "xor" => {
                return Err(refuse(
                    "precedence: `XOR`, which this engine's parser binds tighter than MySQL does".to_string(),
                ))
            }
            // `TABLE t` is `SELECT * FROM t` under a name no check on a `SELECT`'s tables sees.
            "table" => return Err(refuse("`TABLE`: the MySQL engine compares SELECT statements".to_string())),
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
    /// Whether it holds two literals side by side: `'a' 'b'` is the string `'ab'`, which MySQL
    /// calls `a` where it is a column with no alias, and the tree read here holds as `'ab'`.
    glued: bool,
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
    // To MySQL `||` is `OR` (no `PIPES_AS_CONCAT` in the session's `sql_mode`), and binds as `OR`
    // does, below `AND`. To the parser read here it is a concatenation, which binds above `=`:
    // `id = 1 AND b = 2 || c = 1` would be read as a statement that holds `id = 1`. So the parser
    // is handed `OR` where the text has `||`, and reads what MySQL reads. The server is handed the
    // text as written.
    let as_mysql_reads: Vec<TokenWithSpan> = lex_as_mysql(sql)
        .map_err(|e| Verdict::NotComparable(format!("lex: {e}")))?
        .iter()
        .map(|t| match t.token {
            Token::StringConcat => TokenWithSpan { token: Token::make_keyword("OR"), span: t.span },
            _ => t.with_span(),
        })
        .collect();
    let mut parser = Parser::new(&MySqlDialect {}).with_tokens_with_locations(as_mysql_reads);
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
        return Err(refuse("not a query: the MySQL engine compares SELECT statements"));
    };
    /// What the tree of a side says against running it: why it is not run, or that it calls a
    /// function of [`NONDET_FUNCS`].
    #[derive(Default)]
    struct Shape {
        why: Option<String>,
        nondet: bool,
    }
    /// Whether every arm of a query's body is a query: `TABLE t` is an arm that is a table's
    /// name, which no walk of the relations of a statement visits.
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
            if !q.locks.is_empty() {
                self.why = Some("a locking clause (FOR UPDATE, FOR SHARE)".to_string());
            }
            if !arms_are_queries(&q.body) {
                self.why = Some("not a query: the MySQL engine compares SELECT statements".to_string());
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_select(&mut self, sel: &Select) -> ControlFlow<()> {
            if sel.into.is_some() {
                self.why = Some("SELECT … INTO, which stores what it reads".to_string());
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<()> {
            if !matches!(
                t,
                TableFactor::Table { args: None, .. } | TableFactor::Derived { .. } | TableFactor::NestedJoin { .. }
            ) {
                self.why = Some("a table that is a function's result, not one of the pair's".to_string());
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            let Expr::Function(f) = e else { return ControlFlow::Continue(()) };
            let name = lower_name(&f.name);
            if f.name.0.len() != 1 {
                // A stored function is some database's, and may do anything a statement does.
                self.why = Some("a function named with its database, which is not the pair's".to_string());
            } else if NONDET_FUNCS.contains(&name.as_str()) {
                self.nondet = true;
            } else if SESSION_FUNCS.contains(&name.as_str()) {
                self.why = Some(format!("session: `{name}` reads the session or the server, not the tables"));
            } else if !KNOWN_FUNCS.contains(&name.as_str()) {
                self.why = Some(format!(
                    "the function `{name}`: not one the MySQL engine knows to be a function of its arguments"
                ));
            }
            ControlFlow::Continue(())
        }
    }
    let mut shape = Shape::default();
    let _ = q.visit(&mut shape);
    if let Some(why) = shape.why {
        return Err(Verdict::NotComparable(why));
    }
    if shape.nondet {
        return Err(Verdict::NondetSkip);
    }
    let mut qualified = false;
    let _ = visit_relations(&stmt, |name: &ObjectName| {
        qualified |= name.0.len() != 1;
        ControlFlow::<()>::Continue(())
    });
    if qualified {
        return Err(refuse("a table named with its database, which is not the pair's"));
    }
    let glued = toks.windows(2).any(|pair| is_literal_token(&pair[0].token) && is_literal_token(&pair[1].token));
    Ok(Side { stmt, body, clocked, glued })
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
        let mut stmts = crate::parse::sql(&MySqlDialect {}, piece).map_err(|e| refuse(format!("parse: {e}")))?;
        crate::depth::check(&mut stmts).map_err(|e| refuse(e.to_string()))?;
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

/// The DDL as the parser reads it, for the values its `CHECK`s hold a column to
/// ([`constraints::checks`]) and nothing else: MySQL runs the text as the pair wrote it.
fn parsed_ddl(statements: &[String]) -> Vec<Statement> {
    let read = |text: &String| {
        let mut parsed = crate::parse::sql(&MySqlDialect {}, text).ok()?;
        crate::depth::check(&mut parsed).ok()?;
        Some(parsed)
    };
    statements.iter().filter_map(read).flatten().collect()
}

/// What the aggregates of [`ARBITRARY_AGGREGATES`] leave determined in `q`'s result.
///
/// A `GROUP_CONCAT` whose `ORDER BY` lists every expression it concatenates is determined: rows
/// that tie in that order concatenate the same text. Any other call leaves a value open. Read by
/// the statement's own select list alone, with no `DISTINCT` there and no `HAVING`, which MySQL
/// lets name a column of the select list, the open value is one cell of a row that is there
/// whatever it holds: [`Choice::Cardinality`]. Read anywhere else (a subquery in `FROM`, under a
/// set operation, a subquery of the select list, whose alias a `GROUP BY` may name and so make
/// one group or two of), it can decide which rows there are: [`Choice::Unbounded`].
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

/// Whether MySQL may return, of a group of `q`, a value it chose among several: some level of `q`
/// that is grouped returns a column it does not group by, and some equality of `q` holds between
/// values MySQL converts to compare them.
///
/// Under `ONLY_FULL_GROUP_BY` MySQL accepts a column that is in no aggregate and not grouped by
/// when it is a function of the grouped ones: through a key of its table, or through an equality
/// of the query's conditions with a grouped column or with a constant. The second is so of values
/// compared as they are. Between a string and a number the equality is one of numbers, under
/// which `'a'`, `'b'` and `'0'` all equal `0`: the group then holds several strings, and MySQL
/// returns whichever it met. `SELECT s FROM t WHERE s = k GROUP BY k` is accepted, and its answer
/// is the plan's.
///
/// The equalities MySQL 8.4 takes, as the server answers: `x = y` and what it rewrites to one
/// (`NOT (x <> y)`, `x IN (y)`, `NOT (x NOT IN (y))`, `x BETWEEN c AND c`), between rows as
/// between values, where `x` is a column and `y` a column or anything that reads no column of
/// the level (a literal, an expression of literals, a column of an outer query, a subquery over
/// no table); in a `WHERE` or an `ON`, of the level itself or of a derived table under it; and
/// the columns of a `USING` or a `NATURAL` join. Not `<=>`, `LIKE`, a pair of inequalities, or an
/// equality under an `OR`.
///
/// Both halves are read of the statement as a whole and wide, so that no dependence has to be
/// followed through an alias, a derived table or a subquery:
///
/// - **a level relies on a dependence** when it is grouped (a `GROUP BY`, a `HAVING`, an
///   aggregate) and names, outside every aggregate of its own, in its select list, `HAVING`,
///   `ORDER BY` or `WINDOW`, a column that its `GROUP BY` does not list as it is written, or
///   returns `*`. A dependence on a key is one, which is what makes this half wide.
/// - **an equality may convert** when an `=`, `<>`, one-element `IN` or `BETWEEN` in a `WHERE` or
///   an `ON` compares a column with what [`Names`] does not know it to compare with as it is, or
///   a join is `NATURAL`, or `USING` such a column. An equality with an expression that names a
///   table of its own level is none MySQL takes, and is passed over.
///
/// The answer costs a verdict and never gives a wrong one. It stands for a side MySQL takes,
/// where every name is some column's: `run_pair` asks MySQL to prepare both sides before it
/// acts on the answer, and a side MySQL rejects is an error.
fn coerced_dependence(q: &Query, schema: &Schema, glued: bool) -> bool {
    struct Levels<'a> {
        names: &'a Names<'a>,
        relies: bool,
        converts: bool,
    }
    impl Visitor for Levels<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
            // The `ORDER BY` of a `SELECT` is the query's: read with the level it sorts.
            if let (SetExpr::Select(sel), Some(order_by)) = (&*q.body, &q.order_by) {
                if let OrderByKind::Expressions(items) = &order_by.kind {
                    let order: Vec<&Expr> = items.iter().map(|o| &o.expr).collect();
                    self.relies |= relies_on_dependence(sel, &order, self.names);
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_select(&mut self, sel: &Select) -> ControlFlow<()> {
            self.relies |= relies_on_dependence(sel, &[], self.names);
            self.converts |= may_convert(sel, self.names);
            ControlFlow::Continue(())
        }
    }
    let names = Names::read(q, schema, glued);
    let mut levels = Levels { names: &names, relies: false, converts: false };
    let _ = q.visit(&mut levels);
    levels.relies && levels.converts
}

/// The path a column is written by, lower-cased: `["t", "a"]` for `t.a`, `["a"]` for `a`.
fn column_path(e: &Expr) -> Option<Vec<String>> {
    match e {
        Expr::Nested(inner) => column_path(inner),
        Expr::Identifier(id) => Some(vec![id.value.to_lowercase()]),
        Expr::CompoundIdentifier(parts) => Some(parts.iter().map(|id| id.value.to_lowercase()).collect()),
        _ => None,
    }
}

/// The name of the column `e` is, without the table it is of.
fn column_name(e: &Expr) -> Option<String> {
    column_path(e).and_then(|mut path| path.pop())
}

/// What a column's name says of its values, for a statement read without resolving its names.
///
/// A name is taken for every column that could be called it: the columns of that name in the
/// pair's tables, whichever table they are of, and everything the statement itself gives the
/// name to (a select list's alias, an unnamed item's own name, a derived table's or a CTE's
/// column list, the first arm of a set operation, which names the columns of the others). What
/// it is given to is read as a [`Says`], and a name is of a family where every one of those
/// is: the largest such reading, so that `MIN(d) AS d`, and `m AS d` over `d AS m`, leave `d`
/// what the table's `d` is.
///
/// Only a name that is an ordinary word says anything. MySQL names an item that has no alias
/// and is no column by its text, which is not read here, and such a name has to be quoted to be
/// used; the names that need no quotes are a string's (`'abc'` is called `abc`) and a keyword's
/// (`TRUE`, `CURRENT_DATE`), which are read.
struct Names<'a> {
    schema: &'a Schema,
    /// The names of the statement's CTEs: a table called one is not the pair's.
    ctes: BTreeSet<String>,
    /// Each name the statement gives, with what it gives it to.
    given: BTreeMap<String, Vec<Says>>,
    /// What each name holds; no entry for a name nothing is called.
    families: BTreeMap<String, Held>,
    /// A set operation whose columns could not be named, or a statement not read to its end: no
    /// name says anything.
    opaque: bool,
}

/// What an expression says of the family of its value, read off the way it is written. Each rule
/// is one MySQL 8.4 answered to (the type it gives a column of `CREATE TABLE … AS SELECT`).
#[derive(Clone, Debug, PartialEq)]
enum Says {
    /// Nothing that is read here.
    Nothing,
    /// A value of this family whatever it is computed from: a literal, a count, a sum, a rank,
    /// a comparison, an arithmetic operation (a number, even of dates and of strings), a cast.
    Is(Family),
    /// Whatever a column of this name holds.
    Column(String),
    /// What every one of these holds, where they hold one family: `MIN`, `MAX` and `LAG` of
    /// one, a `CASE`'s results, the arguments of `IFNULL` and `COALESCE`. A mix is a string to
    /// MySQL or a number, by rules not followed here. A `NULL` among them changes nothing and is
    /// left out.
    All(Vec<Says>),
    /// A date moved by an interval: a `DATE` stays one when the interval is of whole days
    /// (`true`), a `DATETIME` or a `TIMESTAMP` is a `DATETIME`, and anything else is a string.
    Moved(Box<Says>, bool),
}

/// What is read of a name, or of what it is given to: `Open` until something is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Open,
    Family(Family),
    Unknown,
}

impl Held {
    fn and(self, other: Held) -> Held {
        match (self, other) {
            (Held::Open, held) | (held, Held::Open) => held,
            (Held::Family(f), Held::Family(g)) if f == g => Held::Family(f),
            _ => Held::Unknown,
        }
    }
}

/// The functions that return a number whatever they are given.
const NUMBER_FUNCS: &[&str] = &[
    "abs", "avg", "ceil", "ceiling", "char_length", "count", "datediff", "day", "dayofmonth", "dense_rank", "floor",
    "length", "month", "rank", "round", "row_number", "sum", "year",
];

/// The functions that return a value of their first argument: one of those they were given.
const PICKING_FUNCS: &[&str] = &["first_value", "last_value", "max", "min"];

/// The unnamed arguments of a call, where all of them are plain expressions.
fn plain_arguments(f: &Function) -> Option<Vec<&Expr>> {
    let FunctionArguments::List(list) = &f.args else { return None };
    list.args
        .iter()
        .map(|arg| match arg {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
            _ => None,
        })
        .collect()
}

/// The `SELECT`s a query's body is of, the one that names its columns first; `false` where
/// an arm is not one.
fn select_arms<'q>(body: &'q SetExpr, out: &mut Vec<&'q Select>) -> bool {
    match body {
        SetExpr::Select(sel) => {
            out.push(sel);
            true
        }
        SetExpr::Query(q) => select_arms(&q.body, out),
        SetExpr::SetOperation { left, right, .. } => select_arms(left, out) && select_arms(right, out),
        _ => false,
    }
}

/// The expression of a select list's item that is one.
fn item_expr(item: &SelectItem) -> Option<&Expr> {
    match item {
        SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
        _ => None,
    }
}

fn says(e: &Expr) -> Says {
    use sqlparser::ast::{CastKind, DataType, DateTimeField};
    let all = |of: &[&Expr]| {
        Says::All(
            of.iter()
                .filter(|e| !matches!(unwrapped(e), Expr::Value(v) if v.value == Value::Null))
                .map(|e| says(e))
                .collect(),
        )
    };
    let moved = |date: &Expr, by: &Expr| match unwrapped(by) {
        Expr::Interval(interval) => {
            let whole_days = matches!(
                interval.leading_field,
                Some(
                    DateTimeField::Day
                        | DateTimeField::Week(None)
                        | DateTimeField::Month
                        | DateTimeField::Quarter
                        | DateTimeField::Year
                )
            ) && interval.last_field.is_none();
            Says::Moved(Box::new(says(date)), whole_days)
        }
        _ => Says::Nothing,
    };
    let number = Says::Is(Family::Number);
    match e {
        Expr::Nested(inner) => says(inner),
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => column_name(e).map_or(Says::Nothing, Says::Column),
        Expr::Value(v) => match &v.value {
            Value::Number(..) | Value::Boolean(_) => number,
            Value::SingleQuotedString(_) | Value::DoubleQuotedString(_) => Says::Is(Family::Text),
            _ => Says::Nothing,
        },
        Expr::UnaryOp { op: UnaryOperator::Minus | UnaryOperator::Plus | UnaryOperator::Not, .. } => number,
        Expr::BinaryOp { left, op, right } => {
            let interval = |e: &Expr| matches!(unwrapped(e), Expr::Interval(_));
            match op {
                BinaryOperator::Plus if interval(right) => moved(left, right),
                BinaryOperator::Plus if interval(left) => moved(right, left),
                BinaryOperator::Minus if interval(right) => moved(left, right),
                _ if interval(left) || interval(right) => Says::Nothing,
                BinaryOperator::Plus
                | BinaryOperator::Minus
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Modulo
                | BinaryOperator::MyIntegerDivide
                | BinaryOperator::Eq
                | BinaryOperator::NotEq
                | BinaryOperator::Lt
                | BinaryOperator::LtEq
                | BinaryOperator::Gt
                | BinaryOperator::GtEq
                | BinaryOperator::Spaceship
                | BinaryOperator::And
                | BinaryOperator::Or => number,
                _ => Says::Nothing,
            }
        }
        Expr::IsNull(_) | Expr::IsNotNull(_) | Expr::Between { .. } | Expr::In { .. } | Expr::Exists { .. } => number,
        Expr::Cast { kind: CastKind::Cast, data_type, .. } => match data_type {
            DataType::Date => Says::Is(Family::Date),
            DataType::Datetime(_) => Says::Is(Family::Timestamp),
            DataType::Signed
            | DataType::SignedInteger
            | DataType::Unsigned
            | DataType::UnsignedInteger
            | DataType::Decimal(_) => number,
            _ => Says::Nothing,
        },
        Expr::Case { conditions, else_result, .. } => {
            let results: Vec<&Expr> =
                conditions.iter().map(|when| &when.result).chain(else_result.iter().map(|e| &**e)).collect();
            all(&results)
        }
        // A subquery that is a value is its one column's, of every arm.
        Expr::Subquery(q) => {
            let mut arms = Vec::new();
            if !select_arms(&q.body, &mut arms) {
                return Says::Nothing;
            }
            let items: Option<Vec<&Expr>> = arms
                .iter()
                .map(|arm| match arm.projection.as_slice() {
                    [only] => item_expr(only),
                    _ => None,
                })
                .collect();
            items.map_or(Says::Nothing, |items| all(&items))
        }
        Expr::Function(f) => {
            let name = lower_name(&f.name);
            if NUMBER_FUNCS.contains(&name.as_str()) {
                return number;
            }
            let Some(args) = plain_arguments(f) else { return Says::Nothing };
            match (name.as_str(), args.as_slice()) {
                (name, [of]) if PICKING_FUNCS.contains(&name) => all(&[of]),
                ("lag" | "lead", [of] | [of, _]) => all(&[of]),
                ("lag" | "lead", [of, _, otherwise]) => all(&[of, otherwise]),
                ("ifnull" | "coalesce", of) if !of.is_empty() => all(of),
                ("if", [_, then, otherwise]) => all(&[then, otherwise]),
                ("date", [_]) => Says::Is(Family::Date),
                ("date_add" | "date_sub" | "adddate" | "subdate", [date, by]) => moved(date, by),
                _ => Says::Nothing,
            }
        }
        _ => Says::Nothing,
    }
}

/// Whether `name` is one a column can be called without quotes: letters, digits, `_` and `$`,
/// and no digit first.
fn ordinary(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

impl<'a> Names<'a> {
    /// The readings of a statement's names it takes to give up on them.
    const READINGS: usize = 64;

    /// `glued`: the statement holds two strings side by side, which MySQL reads as one string
    /// and names by the first. The tree holds the one string, so no name is read of it.
    fn read(q: &Query, schema: &'a Schema, glued: bool) -> Names<'a> {
        #[derive(Default)]
        struct Reader {
            given: BTreeMap<String, Vec<Says>>,
            ctes: BTreeSet<String>,
            opaque: bool,
        }
        impl Reader {
            fn give(&mut self, name: &str, to: Says) {
                self.given.entry(name.to_lowercase()).or_default().push(to);
            }
            /// The name MySQL gives an item, where it is one that needs no quotes or is a
            /// column's: `Err` for an item that is not one column (`*`).
            fn name(item: &SelectItem) -> Result<Option<String>, ()> {
                match item {
                    SelectItem::ExprWithAlias { alias, .. } => Ok(Some(alias.value.to_lowercase())),
                    SelectItem::UnnamedExpr(e) => Ok(match (column_name(e), unwrapped(e)) {
                        (Some(name), _) => Some(name),
                        // A string is called what it holds, less the blanks it starts with.
                        (None, Expr::Value(v)) => match &v.value {
                            Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => Some(
                                s.trim_start_matches(|c: char| c.is_whitespace() || c.is_control()).to_lowercase(),
                            ),
                            other => Some(other.to_string().to_lowercase()),
                        },
                        // Anything else by its text, which is an ordinary word only where it
                        // is one word (`CURRENT_DATE`).
                        (None, other) => Some(other.to_string().to_lowercase()).filter(|text| ordinary(text)),
                    }),
                    _ => Err(()),
                }
            }
            /// A set operation's columns are named by its first arm and hold every arm's values.
            fn set_operation(&mut self, body: &SetExpr) {
                let mut arms = Vec::new();
                if !select_arms(body, &mut arms) {
                    self.opaque = true;
                    return;
                }
                let Ok(names) = arms[0].projection.iter().map(Self::name).collect::<Result<Vec<_>, ()>>() else {
                    self.opaque = true;
                    return;
                };
                for arm in &arms[1..] {
                    // An arm that is not read (`SELECT *`): what its columns hold is not known.
                    let items = arm.projection.iter().map(item_expr).collect::<Option<Vec<_>>>();
                    let items = items.filter(|items| items.len() == names.len());
                    for (i, name) in names.iter().enumerate() {
                        if let Some(name) = name {
                            self.give(name, items.as_ref().map_or(Says::Nothing, |items| says(items[i])));
                        }
                    }
                }
            }
            /// A column list (`WITH c (x, y) AS (…)`, `(…) AS d (x, y)`) names the columns of
            /// every arm of the query it is of, in their order.
            fn renamed(&mut self, columns: &[sqlparser::ast::TableAliasColumnDef], body: &SetExpr) {
                let mut arms = Vec::new();
                let mut lined_up = select_arms(body, &mut arms);
                let mut items: Vec<Vec<&Expr>> = Vec::new();
                for arm in &arms {
                    match arm.projection.iter().map(item_expr).collect::<Option<Vec<_>>>() {
                        Some(of) if of.len() == columns.len() => items.push(of),
                        _ => lined_up = false,
                    }
                }
                for (i, column) in columns.iter().enumerate() {
                    if lined_up {
                        for arm in &items {
                            self.give(&column.name.value, says(arm[i]));
                        }
                    } else {
                        self.give(&column.name.value, Says::Nothing);
                    }
                }
            }
        }
        impl Visitor for Reader {
            type Break = ();
            fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<()> {
                for cte in q.with.iter().flat_map(|with| &with.cte_tables) {
                    self.ctes.insert(cte.alias.name.value.to_lowercase());
                    self.renamed(&cte.alias.columns, &cte.query.body);
                }
                if matches!(&*q.body, SetExpr::SetOperation { .. }) {
                    self.set_operation(&q.body);
                }
                ControlFlow::Continue(())
            }
            fn pre_visit_select(&mut self, sel: &Select) -> ControlFlow<()> {
                for item in &sel.projection {
                    if let (Ok(Some(name)), Some(e)) = (Self::name(item), item_expr(item)) {
                        self.give(&name, says(e));
                    }
                }
                ControlFlow::Continue(())
            }
            fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<()> {
                match t {
                    TableFactor::Derived { subquery, alias: Some(alias), .. } => {
                        self.renamed(&alias.columns, &subquery.body);
                    }
                    TableFactor::Table { alias: Some(alias), .. } | TableFactor::NestedJoin { alias: Some(alias), .. } => {
                        for column in &alias.columns {
                            self.give(&column.name.value, Says::Nothing);
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            }
        }
        let mut reader = Reader::default();
        let _ = q.visit(&mut reader);
        let mut names = Names {
            schema,
            ctes: reader.ctes,
            given: reader.given,
            families: BTreeMap::new(),
            opaque: reader.opaque || glued,
        };
        if !names.opaque {
            names.settle();
        }
        names
    }

    /// Reads every name at once: each starts open, and is narrowed by the columns of the pair's
    /// tables called it and by what the statement gives it to, until a reading changes nothing.
    /// A name is then of a family only where everything called it is, however the statement
    /// passes it from one name to another and back.
    fn settle(&mut self) {
        let schema = self.schema;
        let columns = || schema.values().flat_map(|t| &t.cols);
        let mut held: BTreeMap<String, Held> = columns()
            .map(|c| c.name.clone())
            .chain(self.given.keys().cloned())
            .map(|name| (name, Held::Open))
            .collect();
        for _ in 0..Self::READINGS {
            let mut next = BTreeMap::new();
            for name in held.keys() {
                // A name that has to be quoted may be an unnamed item's, which is not read.
                let mut of = if ordinary(name) { Held::Open } else { Held::Unknown };
                for column in columns().filter(|c| &c.name == name) {
                    of = of.and(match limits::family(column.vt) {
                        Some(f) if !column.array => Held::Family(f),
                        _ => Held::Unknown,
                    });
                }
                for says in self.given.get(name).into_iter().flatten() {
                    of = of.and(Self::held(says, &held));
                }
                next.insert(name.clone(), of);
            }
            if next == held {
                self.families = held;
                return;
            }
            held = next;
        }
        // A reading that is not the last is too wide to stand on.
        self.opaque = true;
    }

    /// What a value of `says` holds, the names being as `names` reads them.
    fn held(says: &Says, names: &BTreeMap<String, Held>) -> Held {
        match says {
            Says::Nothing => Held::Unknown,
            Says::Is(f) => Held::Family(*f),
            Says::Column(column) => names.get(column).copied().unwrap_or(Held::Unknown),
            // A `CASE` of nothing but `NULL`s is of no family.
            Says::All(of) if of.is_empty() => Held::Unknown,
            Says::All(of) => of.iter().fold(Held::Open, |all, says| all.and(Self::held(says, names))),
            Says::Moved(date, whole_days) => match (Self::held(date, names), whole_days) {
                (Held::Open, _) => Held::Open,
                (Held::Family(Family::Date), true) => Held::Family(Family::Date),
                (Held::Family(Family::Timestamp), _) => Held::Family(Family::Timestamp),
                _ => Held::Unknown,
            },
        }
    }

    /// The family every column that could be called `name` is of, as
    /// [`limits::Equality::Coercing`] compares within one; `None` where they are of several, of
    /// none, or not all known.
    fn family(&self, name: &str) -> Option<Family> {
        match self.families.get(name) {
            Some(Held::Family(f)) if !self.opaque && ordinary(name) => Some(*f),
            _ => None,
        }
    }

    /// The family of the value of an expression, where the way it is written says it.
    fn family_of(&self, e: &Expr) -> Option<Family> {
        if let Some(name) = column_name(e) {
            return self.family(&name);
        }
        match Self::held(&says(e), &self.families) {
            Held::Family(f) if !self.opaque => Some(f),
            _ => None,
        }
    }

    /// Whether `name` can only be the one alias the statement gives it as: no column of the
    /// pair's tables is called it, and nothing else in the statement is. MySQL reads a name in a
    /// `GROUP BY` or a `HAVING` as a column of the `FROM` clause before it reads it as an alias.
    fn only_an_alias(&self, name: &str) -> bool {
        !self.opaque
            && ordinary(name)
            && self.given.get(name).is_some_and(|given| given.len() == 1)
            && !self.schema.values().flat_map(|t| &t.cols).any(|c| c.name == name)
    }
}

fn is_aggregate(e: &Expr) -> bool {
    matches!(e, Expr::Function(f) if f.over.is_none() && AGGREGATES.contains(&lower_name(&f.name).as_str()))
}

/// The columns a level names outside every aggregate of its own, by their paths. A column inside
/// a subquery is taken whatever it is inside of there: it may be a column of this level.
#[derive(Default)]
struct Bare {
    inner: usize,
    in_aggregate: usize,
    paths: BTreeSet<Vec<String>>,
}

impl Visitor for Bare {
    type Break = ();
    fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
        self.inner += 1;
        ControlFlow::Continue(())
    }
    fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
        self.inner -= 1;
        ControlFlow::Continue(())
    }
    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if self.inner == 0 && is_aggregate(e) {
            self.in_aggregate += 1;
        } else if self.in_aggregate == 0 && !matches!(e, Expr::Nested(_)) {
            self.paths.extend(column_path(e));
        }
        ControlFlow::Continue(())
    }
    fn post_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if self.inner == 0 && is_aggregate(e) {
            self.in_aggregate -= 1;
        }
        ControlFlow::Continue(())
    }
}

/// Whether `sel` is grouped and returns, or sorts by (`order`, the `ORDER BY` of the query it is
/// the body of), a column it does not group by: see [`coerced_dependence`].
fn relies_on_dependence(sel: &Select, order: &[&Expr], names: &Names) -> bool {
    fn item(item: &SelectItem) -> Option<&Expr> {
        match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
            _ => None,
        }
    }
    let items: Vec<&Expr> = sel.projection.iter().filter_map(item).collect();
    let everything = items.len() != sel.projection.len();
    let listed: &[Expr] = match &sel.group_by {
        GroupByExpr::Expressions(keys, _) => keys,
        GroupByExpr::All(_) => &[],
    };
    let mut aggregated = false;
    for e in items.iter().copied().chain(&sel.having).chain(order.iter().copied()) {
        let _ = sqlparser::ast::visit_expressions(e, |x: &Expr| {
            aggregated |= is_aggregate(x);
            ControlFlow::<()>::Continue(())
        });
    }
    let grouped = aggregated
        || sel.having.is_some()
        || !matches!(&sel.group_by, GroupByExpr::Expressions(keys, _) if keys.is_empty());
    if !grouped {
        return false;
    }
    if everything {
        return true;
    }
    // The aliases of this select list that can be nothing else, each with what it names.
    let aliases: BTreeMap<String, &Expr> = sel
        .projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { expr, alias } => Some((alias.value.to_lowercase(), expr)),
            _ => None,
        })
        .collect();
    let alias_of = |path: &[String]| match path {
        [name] if names.only_an_alias(name) => aliases.get(name).copied(),
        _ => None,
    };
    // What the level groups by, as written: a column, a position in the select list, an alias.
    let mut keys: Vec<Vec<String>> = Vec::new();
    for key in listed {
        match unwrapped(key) {
            Expr::Value(v) => {
                if let Value::Number(n, _) = &v.value {
                    let at = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1));
                    keys.extend(at.and_then(|i| items.get(i)).and_then(|e| column_path(e)));
                }
            }
            key => {
                if let Some(path) = column_path(key) {
                    keys.extend(alias_of(&path).and_then(column_path));
                    keys.push(path);
                }
            }
        }
    }
    let mut named = Bare::default();
    for e in &items {
        let _ = e.visit(&mut named);
    }
    let _ = sel.named_window.visit(&mut named);
    // A `HAVING` names an alias only where the name can be nothing else; an `ORDER BY` reads a
    // name as an alias first.
    let mut later = Bare::default();
    if let Some(having) = &sel.having {
        let _ = having.visit(&mut later);
    }
    named.paths.extend(later.paths.into_iter().filter(|path| alias_of(path).is_none()));
    let mut sorted = Bare::default();
    for e in order {
        let _ = e.visit(&mut sorted);
    }
    let an_alias = |path: &[String]| matches!(path, [name] if aliases.contains_key(name));
    named.paths.extend(sorted.paths.into_iter().filter(|path| !an_alias(path)));
    // Over one table a column is the table's however it is written.
    let one_table = matches!(sel.from.as_slice(), [only] if only.joins.is_empty()
        && matches!(only.relation, TableFactor::Table { .. } | TableFactor::Derived { .. }));
    let grouped_by = |path: &Vec<String>| keys.iter().any(|key| key == path || (one_table && key.last() == path.last()));
    !named.paths.iter().all(grouped_by)
}

/// `e` without the parentheses around it.
fn unwrapped(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(inner) => unwrapped(inner),
        e => e,
    }
}

/// Whether a condition of `sel` (its `WHERE`, the `ON`, `USING` and `NATURAL` of its joins) may
/// hold between values MySQL converts to compare: see [`coerced_dependence`].
fn may_convert(sel: &Select, names: &Names) -> bool {
    /// The tables of a `FROM` clause by the names its columns are qualified with, and the
    /// conditions of its joins; `open` where a join's columns are not read.
    #[derive(Default)]
    struct Joined<'q> {
        tables: Vec<String>,
        conditions: Vec<&'q Expr>,
        open: bool,
    }
    /// The columns of a table of the pair's, by name; `None` for anything else in a `FROM`.
    fn columns<'n>(t: &TableFactor, names: &'n Names) -> Option<BTreeSet<&'n str>> {
        let TableFactor::Table { name, alias, .. } = t else { return None };
        let name = lower_name(name);
        if names.ctes.contains(&name) || alias.as_ref().is_some_and(|a| !a.columns.is_empty()) {
            return None;
        }
        names.schema.get(&name).map(|table| table.cols.iter().map(|c| c.name.as_str()).collect())
    }
    impl<'q> Joined<'q> {
        fn factor(&mut self, t: &'q TableFactor, names: &Names) {
            let alias = match t {
                TableFactor::Table { name, alias, .. } => {
                    if alias.is_none() {
                        self.tables.push(lower_name(name));
                    }
                    alias
                }
                TableFactor::Derived { alias, .. } => alias,
                TableFactor::NestedJoin { table_with_joins, alias } => {
                    self.joined(table_with_joins, names);
                    alias
                }
                _ => {
                    self.open = true;
                    return;
                }
            };
            self.tables.extend(alias.iter().map(|a| a.name.value.to_lowercase()));
        }
        fn joined(&mut self, from: &'q TableWithJoins, names: &Names) {
            self.factor(&from.relation, names);
            // The columns to the left of a join, where every table there is one of the pair's.
            let mut left = columns(&from.relation, names);
            for join in &from.joins {
                self.factor(&join.relation, names);
                let right = columns(&join.relation, names);
                let shared: Option<Vec<&str>> = match (&left, &right) {
                    (Some(l), Some(r)) => Some(l.intersection(r).copied().collect()),
                    _ => None,
                };
                left = match (left, right) {
                    (Some(mut l), Some(r)) => {
                        l.extend(r);
                        Some(l)
                    }
                    _ => None,
                };
                use JoinOperator::*;
                let constraint = match &join.join_operator {
                    Join(c) | Inner(c) | Left(c) | LeftOuter(c) | Right(c) | RightOuter(c) | CrossJoin(c)
                    | StraightJoin(c) => c,
                    _ => {
                        self.open = true;
                        continue;
                    }
                };
                match constraint {
                    JoinConstraint::On(e) => self.conditions.push(e),
                    JoinConstraint::None => {}
                    // `USING (c)` is `left.c = right.c`.
                    JoinConstraint::Using(columns) => {
                        self.open |= columns.iter().any(|c| names.family(&lower_name(c)).is_none());
                    }
                    // `NATURAL` is `USING` every column the two sides share: read where both
                    // are tables of the pair's, whose columns are known.
                    JoinConstraint::Natural => match shared {
                        Some(shared) => self.open |= shared.iter().any(|c| names.family(c).is_none()),
                        None => self.open = true,
                    },
                    _ => self.open = true,
                }
            }
        }
    }
    /// The equalities of a condition, outside its subqueries, which are levels of their own.
    struct Equalities<'a> {
        tables: &'a [String],
        names: &'a Names<'a>,
        inner: usize,
        found: bool,
    }
    impl Equalities<'_> {
        fn pair(&mut self, x: &Expr, y: &Expr) {
            match (unwrapped(x), unwrapped(y)) {
                (Expr::Tuple(xs), Expr::Tuple(ys)) if xs.len() == ys.len() => {
                    for (x, y) in xs.iter().zip(ys) {
                        self.pair(x, y);
                    }
                }
                // A row against what is not written as one: any column of it may be converted.
                (Expr::Tuple(row), _) | (_, Expr::Tuple(row)) => {
                    self.found |= row.iter().any(|e| column_path(e).is_some());
                }
                (x, y) => self.found |= self.converts(x, y) || self.converts(y, x),
            }
        }
        /// Whether `column = other` is an equality MySQL may take that `column`, if it is one,
        /// is not known to be compared in as it is.
        fn converts(&self, column: &Expr, other: &Expr) -> bool {
            let Some(name) = column_name(column) else { return false };
            let family = self.names.family(&name);
            if let Some(other) = column_name(other) {
                return family.is_none() || family != self.names.family(&other);
            }
            let literal = match other {
                Expr::Value(v) => Some(&v.value),
                Expr::UnaryOp { op: UnaryOperator::Minus | UnaryOperator::Plus, expr } => match &**expr {
                    Expr::Value(v) if matches!(v.value, Value::Number(..)) => Some(&v.value),
                    _ => None,
                },
                _ => None,
            };
            match (literal, family) {
                (Some(Value::Number(..) | Value::Boolean(_)), Some(Family::Number)) => false,
                (Some(Value::SingleQuotedString(_) | Value::DoubleQuotedString(_)), Some(f)) => f == Family::Number,
                (Some(_), _) => true,
                // An expression that names a table of this level is no constant, and MySQL takes
                // no equality with one. Any other may be one, and converts nothing where it is of
                // the column's own family.
                (None, _) => {
                    !self.reads_this_level(other) && (family.is_none() || family != self.names.family_of(other))
                }
            }
        }
        fn reads_this_level(&self, e: &Expr) -> bool {
            struct Local<'a> {
                tables: &'a [String],
                inner: usize,
                found: bool,
            }
            impl Visitor for Local<'_> {
                type Break = ();
                fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
                    self.inner += 1;
                    ControlFlow::Continue(())
                }
                fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
                    self.inner -= 1;
                    ControlFlow::Continue(())
                }
                fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
                    if let (0, Expr::CompoundIdentifier(parts)) = (self.inner, e) {
                        if let [.., table, _] = parts.as_slice() {
                            self.found |= self.tables.contains(&table.value.to_lowercase());
                        }
                    }
                    ControlFlow::Continue(())
                }
            }
            let mut local = Local { tables: self.tables, inner: 0, found: false };
            let _ = e.visit(&mut local);
            local.found
        }
    }
    impl Visitor for Equalities<'_> {
        type Break = ();
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            self.inner += 1;
            ControlFlow::Continue(())
        }
        fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            self.inner -= 1;
            ControlFlow::Continue(())
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
            if self.inner > 0 {
                return ControlFlow::Continue(());
            }
            match e {
                Expr::BinaryOp { left, op: BinaryOperator::Eq | BinaryOperator::NotEq, right } => {
                    self.pair(left, right)
                }
                Expr::In { expr, target: InTarget::List(list), .. } => {
                    if let [only] = list.as_slice() {
                        self.pair(expr, only);
                    }
                }
                Expr::Between { expr, low, high, .. } => {
                    self.pair(expr, low);
                    self.pair(expr, high);
                }
                _ => {}
            }
            ControlFlow::Continue(())
        }
    }
    let mut from = Joined::default();
    for joined in &sel.from {
        from.joined(joined, names);
    }
    if from.open {
        return true;
    }
    let mut equalities = Equalities { tables: &from.tables, names, inner: 0, found: false };
    for condition in from.conditions.iter().copied().chain(&sel.selection) {
        let _ = condition.visit(&mut equalities);
    }
    equalities.found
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
///   collation tells from `a` and MySQL's default one does not; strings MySQL reads as numbers
///   in a comparison with one, where `'01' = 1` and `'1.0' = 1` hold and `'01' = '1'` does not;
///   and one of more bytes than characters, which `LENGTH` and `CHAR_LENGTH` tell apart.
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
            strs(&["", "A", "a ", "ab", "1", "01", "1.0", "é"])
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

/// A value past the small domain for column `j` of `t`, and another each time
/// ([`crate::fuzz::gen::beyond`], counted by `past`): what a further round gives a row that
/// repeats an earlier one on a key ([`Table::widen`]). `None` for a column MySQL computes and
/// for an `enum`, which holds its labels alone.
fn past_domain(t: &Loaded, j: usize, past: &mut usize) -> Option<Val> {
    let (c, m) = (&t.cols[j], &t.model.cols[j]);
    if c.generated || !c.labels.is_empty() {
        return None;
    }
    // An `AUTO_INCREMENT` column's 0 is written as 3 ([`lit`]), the first value past the domain.
    let v = beyond(m.vt, *past + usize::from(c.auto_increment))?;
    *past += 1;
    Some(v)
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
/// table; `None` where the connection went or `until` came first, since an `INSERT` is as slow as
/// the `CHECK` constraints and generated columns of the pair's DDL make it.
fn load(s: &mut Session, tables: &[Loaded], rows: &[Vec<Vec<Val>>], until: Instant) -> Option<Vec<usize>> {
    let mut kept = vec![0usize; tables.len()];
    let mut waiting: Vec<(usize, usize)> = Vec::new();
    let over = |s: &Session| s.lost() || Instant::now() >= until;
    for (i, t) in tables.iter().enumerate() {
        let all: Vec<&Vec<Val>> = rows[i].iter().collect();
        let Some(sql) = insert_sql(t, &all) else { continue };
        if s.exec(&sql).is_ok() {
            kept[i] = all.len();
            continue;
        }
        for (j, row) in rows[i].iter().enumerate() {
            if over(s) {
                return None;
            }
            match insert_sql(t, &[row]).map(|sql| s.exec(&sql)) {
                Some(Ok(())) => kept[i] += 1,
                Some(Err(_)) => waiting.push((i, j)),
                None => {}
            }
        }
    }
    for (i, j) in waiting {
        if over(s) {
            return None;
        }
        if insert_sql(&tables[i], &[&rows[i][j]]).is_some_and(|sql| s.exec(&sql).is_ok()) {
            kept[i] += 1;
        }
    }
    (!over(s)).then_some(kept)
}

/// Draw and insert the rows of a constraint trial, table by table, a referenced table before
/// the ones that reference it: each column from its pool or its small domain, and each foreign
/// key from a row MySQL has just accepted into the table it references
/// ([`constraints::refer`]). A table's rows go in as one statement, and one by one where MySQL
/// rejects that. The rows drawn and the rows kept, per table; `None` as [`load`] gives it.
fn load_referring(
    s: &mut Session,
    tables: &[Loaded],
    pools: &[Vec<Pool<Val>>],
    fks: &[Vec<Fk>],
    cfg: Config,
    rng: &mut StdRng,
    until: Instant,
) -> Option<(Vec<usize>, Vec<usize>)> {
    let mut kept: Vec<Vec<Vec<Val>>> = vec![Vec::new(); tables.len()];
    let mut drawn = vec![0usize; tables.len()];
    let over = |s: &Session| s.lost() || Instant::now() >= until;
    for (ti, t) in tables.iter().enumerate() {
        let nullable: Vec<bool> = t.model.cols.iter().map(|m| !m.notnull).collect();
        let mut rows: Vec<Vec<Val>> = Vec::with_capacity(cfg.nrows);
        let mut past = 0usize;
        for _ in 0..cfg.nrows {
            let mut row: Vec<Val> = t
                .cols
                .iter()
                .zip(&t.model.cols)
                .enumerate()
                .map(|(j, (c, m))| {
                    let v = pools[ti][j].cell(!m.notnull, &Val::Null, rng).unwrap_or_else(|| draw(c, m, rng));
                    // As the `INSERT` writes it ([`lit`]), so that a row that references it names it.
                    if c.auto_increment && v == Val::Int(0) { Val::Int(3) } else { v }
                })
                .collect();
            constraints::refer(&mut row, &fks[ti], ti, &kept, &rows, &nullable, &Val::Null, rng);
            if cfg.further.is_some() {
                t.model.widen(&rows, &mut row, &Val::Null, rng, |j| past_domain(t, j, &mut past));
            }
            if fresh(&t.model, &rows, &row) {
                rows.push(row);
            }
        }
        drawn[ti] = rows.len();
        let Some(sql) = insert_sql(t, &rows.iter().collect::<Vec<_>>()) else { continue };
        if s.exec(&sql).is_ok() {
            kept[ti] = rows;
            continue;
        }
        for row in rows {
            if over(s) {
                return None;
            }
            if insert_sql(t, &[&row]).is_some_and(|sql| s.exec(&sql).is_ok()) {
                kept[ti].push(row);
            }
        }
    }
    (!over(s)).then(|| (drawn, kept.iter().map(Vec::len).collect()))
}

/// A bag of rows, in an order of its own: two bags are the same text when these are equal. The
/// bytes are compared as sent, so a NULL is no string and two values of a binary column that are
/// not the same bytes are not the same text.
fn sorted(rows: &[Row]) -> Vec<&Row> {
    let mut bag: Vec<&Row> = rows.iter().collect();
    bag.sort();
    bag
}

/// How far apart two values of a `FLOAT` or `DOUBLE` column may be and still be one value, as a
/// part of the larger of them, or of 1 where both are smaller: see [`float_bags`].
const FLOAT_TOLERANCE: f64 = 1e-9;

/// What two bags of rows with `FLOAT` or `DOUBLE` columns are to each other.
#[derive(Debug, PartialEq, Eq)]
enum Floats {
    /// The same rows, a float's last digits aside.
    Same,
    /// Two different bags: of two sizes, or a float of one is not a float of the other.
    Differ,
    /// Another column's text differs, which is the server's to judge. `exact` is whether its
    /// judgement can be taken: the server tells two floats apart by their bits, so it is taken
    /// only where no float of one bag is a neighbour of one of the other, that is, where the two
    /// bags hold the same floats to the digit and no `-0`.
    Unsettled { exact: bool },
}

/// Compare two bags of rows that have a `FLOAT` or `DOUBLE` column (`floats` says which).
///
/// A float is not compared by its text, nor by the server's `EXCEPT ALL`, which both tell apart
/// two values that are one to `=`, and two results of one computation. `-0` prints as `-0`, is
/// another row to `EXCEPT ALL`, and equals `0`. A sum, an average or a variance of floats is
/// accumulated in the order the rows are read in, which two statements need not share, so its
/// last digits are the plan's: `VAR_POP` over `1, 2, 1` is `0.2222222222222222` and over
/// `1, 1, 2` it is `0.22222222222222224`, and a sum whose terms cancel is `0` in one order and
/// `2.8e-17` in another. So each float is read as a number, the rows are put in an order that
/// ignores its last digits, and two rows are one when every float of one is within
/// [`FLOAT_TOLERANCE`] of the other's and every other cell is the same bytes. A NULL is within
/// that of a NULL alone.
///
/// What this gives up is a difference smaller than the tolerance, which is then not reported.
fn float_bags(a: &[Row], b: &[Row], floats: &[bool]) -> Floats {
    if a.len() != b.len() {
        return Floats::Differ;
    }
    let number =
        |cell: &Option<Vec<u8>>| -> Option<f64> { std::str::from_utf8(cell.as_deref()?).ok()?.parse::<f64>().ok() };
    // A row with each float at twelve significant digits, and `0` for `-0` and for what is
    // within the tolerance of it: what the order is by.
    let key = |row: &Row| -> Row {
        row.iter()
            .enumerate()
            .map(|(j, cell)| match (floats.get(j), number(cell)) {
                (Some(true), Some(x)) => {
                    Some(format!("{:.11e}", if x.abs() <= FLOAT_TOLERANCE { 0.0 } else { x }).into_bytes())
                }
                _ => cell.clone(),
            })
            .collect()
    };
    let ordered = |rows: &[Row]| -> Vec<(Row, usize)> {
        let mut keyed: Vec<(Row, usize)> = rows.iter().enumerate().map(|(i, r)| (key(r), i)).collect();
        keyed.sort();
        keyed
    };
    let (mut floats_differ, mut others_differ) = (false, false);
    for ((_, i), (_, j)) in ordered(a).into_iter().zip(ordered(b)) {
        if a[i].len() != b[j].len() {
            return Floats::Differ;
        }
        for (k, (x, y)) in a[i].iter().zip(&b[j]).enumerate() {
            match (floats.get(k), number(x), number(y)) {
                (Some(true), Some(x), Some(y)) => {
                    floats_differ |= (x - y).abs() > FLOAT_TOLERANCE * x.abs().max(y.abs()).max(1.0);
                }
                // A number where the other row has none.
                (Some(true), Some(_), None) | (Some(true), None, Some(_)) => floats_differ = true,
                _ => others_differ |= x != y,
            }
        }
    }
    match (floats_differ, others_differ) {
        (false, false) => Floats::Same,
        // With every other cell the same, the rows are paired as they are, and a float that is
        // not within the tolerance of its pair is another value.
        (true, false) => Floats::Differ,
        (_, true) => {
            let texts = |rows: &[Row]| -> BTreeSet<Option<Vec<u8>>> {
                rows.iter()
                    .flat_map(|r| r.iter().enumerate().filter(|(k, _)| floats.get(*k) == Some(&true)))
                    .map(|(_, cell)| cell.clone())
                    .collect()
            };
            let (ta, tb) = (texts(a), texts(b));
            Floats::Unsettled { exact: ta == tb && !ta.contains(&Some(b"-0".to_vec())) }
        }
    }
}

/// Whether `theirs`, one side's rows as the server sent them, holds at some place another value
/// than `own`, the other side's, in the columns `own`'s query sorts by (`keys`): see
/// [`order_broken`]. The two lists hold the same rows, text for text but for a float's last
/// digits, which the caller has checked; `kinds` are each side's columns, `own`'s first.
///
/// Nothing is asked of the server. With the same texts in both lists, two cells of a column that
/// are two texts are two values of the column `own` sorts by, where its type prints each value
/// one way ([`Kind::Exact`]); a float is read as a number, and two that are within the tolerance
/// of each other are taken for tied. The columns are read up to the first of a type that is not
/// read that way, on either side, and no further than the first float: what sorts after a float
/// is in the order of its last digits, which are no part of the value here. A list sorted by `a,
/// b` is sorted by `a`, so reading fewer columns claims less.
///
/// Two things are taken for a tie that the server may sort apart, which claims less as well. A
/// zero with a sign: `TIME('-00:00:00')` prints `-00:00:00` and `-t` of that time `-0`, and each
/// is the value of its unsigned spelling ([`unsigned_zero`]). And a list with a cell longer than
/// [`SORTED_IN_FULL`] is not read at all.
fn out_of_order(own: &[Row], theirs: &[Row], keys: &crate::SortKeys, kinds: [&[Kind]; 2]) -> bool {
    let kind = |k: usize| match (kinds[0].get(k), kinds[1].get(k)) {
        (Some(x), Some(y)) if x == y => *x,
        _ => Kind::Other,
    };
    let mut columns = Vec::new();
    for &k in &keys.columns {
        match kind(k) {
            Kind::Other => break,
            Kind::Exact => columns.push(k),
            Kind::Float => {
                columns.push(k);
                break;
            }
        }
    }
    if columns.is_empty() {
        return false;
    }
    let read = crate::SortKeys { columns, width: keys.width };
    let long = |rows: &[Row]| {
        rows.iter().any(|r| read.columns.iter().any(|&k| r.get(k).and_then(|c| c.as_ref()).is_some_and(|c| c.len() > SORTED_IN_FULL)))
    };
    if long(own) || long(theirs) {
        return false;
    }
    let number = |cell: &Option<Vec<u8>>| -> Option<f64> { std::str::from_utf8(cell.as_deref()?).ok()?.parse::<f64>().ok() };
    let differ = |k: usize, x: &Option<Vec<u8>>, y: &Option<Vec<u8>>| match kind(k) {
        _ if x == y => false,
        Kind::Float => match (number(x), number(y)) {
            (Some(x), Some(y)) => (x - y).abs() > FLOAT_TOLERANCE * x.abs().max(y.abs()).max(1.0),
            // A number where the other list has a NULL; two texts that are no numbers say nothing.
            (Some(_), None) | (None, Some(_)) => x.is_none() || y.is_none(),
            (None, None) => false,
        },
        _ => match (x, y) {
            (Some(x), Some(y)) => unsigned_zero(x) != unsigned_zero(y),
            _ => true,
        },
    };
    order_broken(own, theirs, &read, differ).is_some()
}

/// The longest cell, in bytes, of a column whose order is read ([`out_of_order`]): the server's
/// default `max_sort_length`. A sort that reads no more of a string than that many bytes ties
/// two that differ further on; the server documents it of the padding collations alone, which
/// this engine does not run, and a list that long is left unread all the same.
const SORTED_IN_FULL: usize = 1024;

/// A cell less the sign of a zero: `-0`, `-0.00` and `-00:00:00` are the values `0`, `0.00` and
/// `00:00:00`, and sort with them. Any other cell is itself. Of a string column the two are two
/// values, and reading them as one only takes two rows for tied.
fn unsigned_zero(cell: &[u8]) -> &[u8] {
    match cell.split_first() {
        Some((b'-', rest)) if !rest.is_empty() && rest.iter().all(|c| matches!(c, b'0' | b'.' | b':')) => rest,
        _ => cell,
    }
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
/// `Ok(true)` when it does, `Err` when it cannot say. The two statements that ask are prepared
/// for the call, so that each is run once (see the trials' loop in [`test_pair_mysql`]).
///
/// Each side goes on lines of its own between its parentheses, since it may end in a `--`
/// comment that would swallow the rest of a line.
fn differ_on_server(s: &mut Session, a: &Side, b: &Side) -> Result<bool, Raised> {
    for (name, x, y) in [(A_LESS_B, a, b), (B_LESS_A, b, a)] {
        match s.prepare(name, &format!("(\n{}\n) EXCEPT ALL (\n{}\n) LIMIT 1", x.body, y.body)) {
            Ok(()) => {}
            // Rows of two widths are not the same rows.
            Err(e) if e.code == Some(ER_WRONG_NUMBER_OF_COLUMNS_IN_SELECT) => return Ok(true),
            Err(e) => return Err(e),
        }
    }
    for name in [A_LESS_B, B_LESS_A] {
        if !s.run(name)?.rows.is_empty() {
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
///
/// A pair whose connection goes down is run once more on another, since a connection can go for
/// reasons that are not the pair's. One the server gave no answer to within a minute
/// (`STATEMENT_WAIT`) is not: that is the pair's own doing, and its verdict. Either way the
/// session is left with a connection for the next pair, or [`Session::lost`].
pub fn test_pair_mysql(s: &mut Session, a: &str, b: &str, ddl: &str, cfg: Config) -> Outcome {
    test_pair_mysql_sorted(s, a, b, ddl, cfg, &[None, None])
}

/// [`test_pair_mysql`], for a pair whose final orderings the caller has read: `sort` is the
/// returned columns each query sorts by, `a`'s then `b`'s ([`crate::Orderings::sorted`]).
///
/// On a trial where the two queries return the same rows, each list is then held against the
/// other's ordering (`out_of_order`), and a list that breaks it makes the pair's verdict
/// [`Verdict::NotEquivalentOrder`], unless a later trial tells the rows apart. Nothing is read of
/// the order on a trial that compares the number of rows alone, nor on one whose two results MySQL
/// calls the same rows where their texts differ (`2.0` and `2.00`).
pub fn test_pair_mysql_sorted(
    s: &mut Session,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
) -> Outcome {
    let no_connection = |why: String| Outcome {
        verdict: Verdict::Error(format!("no connection to the MySQL server: {why}")),
        timing: Timing::default(),
    };
    if s.lost() {
        if let Err(why) = s.reconnect() {
            return no_connection(why);
        }
    }
    let mut outcome = attempt(s, a, b, ddl, cfg, sort);
    if s.line == Line::Down {
        match s.reconnect() {
            Ok(()) => outcome = attempt(s, a, b, ddl, cfg, sort),
            Err(why) => return no_connection(why),
        }
    }
    if s.lost() {
        // Down a second time, or silent: the verdict stands, and the next pair gets a connection
        // of its own if one can be had.
        let _ = s.reconnect();
    }
    outcome
}

fn attempt(s: &mut Session, a: &str, b: &str, ddl: &str, cfg: Config, sort: &[Option<crate::SortKeys>; 2]) -> Outcome {
    s.trips = 0;
    let mut timing = Timing::default();
    let verdict = run_pair(s, a, b, ddl, cfg, sort, &mut timing);
    if !s.lost() {
        // Timed, since a caller that counts a pair's time counts this too (`sqleq-fuzz --budget`).
        let put_away = Instant::now();
        s.close_database();
        timing.down_ms = put_away.elapsed().as_secs_f64() * 1000.0;
        // What a further round gave a `SELECT` is not the next pair's.
        if cfg.further.is_some() {
            let pinned = PINNED.iter().find(|(name, _)| *name == "max_execution_time");
            if let Some((name, value)) = pinned {
                let _ = s.exec(&format!("SET SESSION {name} = {value}"));
            }
        }
    }
    timing.round_trips = s.trips;
    Outcome { verdict, timing }
}

fn run_pair(
    s: &mut Session,
    a: &str,
    b: &str,
    ddl: &str,
    cfg: Config,
    sort: &[Option<crate::SortKeys>; 2],
    timing: &mut Timing,
) -> Verdict {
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
    // A column MySQL returns as a function of its group, and that is one only up to a conversion.
    let dependence = match (qa, qb) {
        (Statement::Query(x), Statement::Query(y)) => {
            coerced_dependence(x, &schema, side_a.glued) || coerced_dependence(y, &schema, side_b.glued)
        }
        _ => true,
    };

    // --- the two sides, prepared here and again for every instance after the first ---
    // What MySQL rejects here (a column that is not there, a select list `ONLY_FULL_GROUP_BY`
    // forbids, a second statement) it would reject on every instance, and is an error whatever
    // else is so of the pair: a side MySQL does not take has no result to be undetermined.
    for (name, side) in [(SIDE_A, &side_a), (SIDE_B, &side_b)] {
        if let Err(e) = s.prepare(name, &side.body) {
            // An error without a number is the connection's.
            timing.engine_refused = e.code.is_some();
            return Verdict::Error(e.msg);
        }
    }
    if choice == Choice::Unbounded || dependence || cuts.iter().any(|c| !c.counted && open(c)) {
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

    // --- the rows the schema's own constraints let in (`constraints`) ---
    // A column a `CHECK` holds against constants draws the values the `CHECK` accepts, and the
    // pair's literals for it as far as the `CHECK` leaves room; a foreign key is filled from a
    // row of the table it references. Where the schema has either, another `--trials / 4`
    // trials, after every other and from a stream of their own, draw so. They count toward
    // nothing: a pair can only gain a counterexample.
    let checks = constraints::checks(&parsed_ddl(&statements));
    let fks = foreign_keys(&tables);
    let negative = |v: &Val| matches!(v, Val::Int(i) if *i < 0) || matches!(v, Val::Dbl(d) if *d < 0.0);
    let constraint_pools: Vec<Vec<Pool<Val>>> = tables
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let checked = checks.get(&t.name.to_lowercase());
            t.cols
                .iter()
                .zip(&t.model.cols)
                .enumerate()
                .map(|(j, (c, m))| {
                    if !c.labels.is_empty() || c.generated {
                        return Pool::default();
                    }
                    let held = checked.and_then(|h| h.get(&m.name)).map_or(&[][..], Vec::as_slice);
                    let mut values = constraints::values(m.vt, range_name(&c.data_type), held);
                    values.retain(|v| fits(c, v) && !(c.unsigned && negative(v)));
                    let room = constraints::room(m.vt, held);
                    let takes = |v: &Val| room.takes(constraints::measure(m.vt, v));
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
    let mut constraint_rng = StdRng::seed_from_u64(cfg.seed ^ CONSTRAINT_STREAM);
    let small_trials = cfg.trials / 4;
    // Set once a special trial has run into the statement timeout: the rest of them are skipped.
    // And the same for the constraint trials.
    let mut special_over = false;
    let mut constraint_over = false;
    // What the trials before the constraint trials found, which those leave as it is.
    let mut before: Option<(Option<String>, usize, usize, usize)> = None;
    let mut last_err: Option<String> = None;
    let mut ok_trials = 0usize;
    // The first instance on which the two sides returned the same rows as two lists, where the
    // caller says how each is sorted (`sort`).
    let mut unordered: Option<String> = None;

    // Whether the sides are as prepared above, and not yet run.
    let mut sides_fresh = true;
    // A further round is over at its own time, where that is sooner ([`crate::fuzz::Further`]).
    let until = Instant::now() + PAIR_BUDGET;
    let until = cfg.further.and_then(|f| f.until).map_or(until, |t| t.min(until));
    let out_of_time =
        || format!("the pair's trials were not through in {} s: the rest were not run", PAIR_BUDGET.as_secs());

    for i in 0..timing.trials + constraint_trials {
        let literal = (ordinary..ordinary + literal_trials).contains(&i);
        let special = (ordinary + literal_trials..timing.trials).contains(&i);
        // A constraint trial counts toward nothing the verdict rests on: it is not one of the
        // trials that ran, what it raises is not reported, and where it cannot go on, the pair
        // is answered as the trials before it left it. None is begun where a special trial ran
        // into the statement timeout, since a statement one value keeps running may be kept
        // running by another, nor where no trial ran both sides: the pair's verdict is then the
        // error those raised, which is no verdict to turn into a counterexample.
        let constraint = i >= timing.trials;
        if special && special_over {
            continue;
        }
        if constraint && (special_over || constraint_over || ok_trials == 0) {
            continue;
        }
        if Instant::now() >= until {
            if !constraint {
                last_err = Some(out_of_time());
            }
            break;
        }
        if constraint && before.is_none() {
            before = Some((last_err.clone(), ok_trials, timing.uncomparable, timing.eq_agreed));
        }
        let small = i < ordinary && i % 5 == 4 && i / 5 < small_trials;
        let t_trial = Instant::now();
        // By the trial's number, not the generator, so every value drawn is the one it would be.
        let (instant, clock) = CLOCKS[i % CLOCKS.len()];
        // A further round gives a `SELECT` less time than the session does, and no more than is
        // left of the round. The session's own limit is put back when the pair is through
        // ([`attempt`]).
        let limit = cfg
            .statement_limit()
            .map(|limit| format!("SET max_execution_time = {}; ", limit.as_millis().max(1)))
            .unwrap_or_default();
        if let Err(e) = s.exec(&format!("{limit}SET timestamp = {instant}; START TRANSACTION")) {
            if constraint {
                break;
            }
            return Verdict::Error(e.msg);
        }
        let rng: &mut StdRng = if constraint {
            &mut constraint_rng
        } else if special {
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
        let loaded = if constraint {
            load_referring(s, &tables, &constraint_pools, &fks, cfg, rng, until)
        } else {
            let rowdata: Vec<Vec<Vec<Val>>> = tables
                .iter()
                .enumerate()
                .map(|(ti, t)| {
                    let size = if small { small_size(rng, cfg.nrows) } else { cfg.nrows };
                    let mut rows: Vec<Vec<Val>> = Vec::with_capacity(size);
                    let mut past = 0usize;
                    for _ in 0..size {
                        let mut row: Vec<Val> = t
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
                        if cfg.further.is_some() {
                            t.model.widen(&rows, &mut row, &Val::Null, rng, |j| past_domain(t, j, &mut past));
                        }
                        if fresh(&t.model, &rows, &row) {
                            rows.push(row);
                        }
                    }
                    rows
                })
                .collect();
            load(s, &tables, &rowdata, until).map(|kept| (rowdata.iter().map(Vec::len).collect(), kept))
        };
        let Some((drawn, kept)): Option<(Vec<usize>, Vec<usize>)> = loaded else {
            if constraint {
                let _ = s.exec("ROLLBACK");
                break;
            }
            if s.lost() {
                return Verdict::Error(match s.line {
                    Line::Silent => format!(
                        "no answer from the server in {} s to an INSERT of the trial's rows",
                        STATEMENT_WAIT.as_secs()
                    ),
                    _ => "the connection to the server went down".to_string(),
                });
            }
            let _ = s.exec("ROLLBACK");
            last_err = Some(out_of_time());
            break;
        };
        // A constraint trial's rows are not among the ones the verdict rests on. They are among
        // a table's own: a table these trials got a row into was not empty on every instance
        // the pair was run on ([`Timing::caveat`]).
        if !constraint {
            timing.rows_tried += drawn.iter().sum::<usize>();
            timing.rows_kept += kept.iter().sum::<usize>();
        }
        for (ti, t) in tables.iter().enumerate() {
            let e = timing.rows_by_table.entry(t.name.clone()).or_default();
            e.0 += drawn[ti];
            e.1 += kept[ti];
        }

        // MySQL 8.4 may return other rows the second time it runs a prepared statement than the
        // first (a `WITH` query read in `FROM` and under `NOT IN` loses some), so each instance is
        // read by statements prepared for it: every `EXECUTE` is its statement's first, the
        // comparison's too ([`differ_on_server`]).
        let prepared = if sides_fresh {
            Ok(())
        } else {
            [(SIDE_A, &side_a), (SIDE_B, &side_b)].into_iter().try_for_each(|(name, side)| s.prepare(name, &side.body))
        };
        sides_fresh = false;
        let sides = prepared.and_then(|()| s.run(SIDE_A)).and_then(|ra| s.run(SIDE_B).map(|rb| (ra, rb)));
        let (ra, rb) = match sides {
            Ok(both) => both,
            // Nothing more is said on a connection that is down, or that gave no answer.
            Err(_) if s.lost() && constraint => break,
            Err(e) if s.lost() => return Verdict::Error(e.msg),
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
                    // And so can a value a `CHECK` lets in, far from the small domains.
                    if constraint {
                        constraint_over = true;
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
        // A column is a float where either side's is: `EXCEPT ALL` would compare it as one.
        let floats: Vec<bool> = if ra.floats.len() == rb.floats.len() {
            ra.floats.iter().zip(&rb.floats).map(|(x, y)| *x || *y).collect()
        } else {
            Vec::new()
        };
        let (kinds_a, kinds_b) = (ra.kinds, rb.kinds);
        let (ra, rb) = (ra.rows, rb.rows);
        let mut verdict = None;
        let same_text = sorted(&ra) == sorted(&rb);
        // Whether the trial shows the two sides to return the same rows, text for text but for a
        // float's last digits. Not where it compares their number alone.
        let mut same_rows = same_text && !nondet;
        // A trial that may not compare the values still compares how many rows there are.
        let sizes_alone = nondet && ra.len() == rb.len();
        if !same_text && !sizes_alone {
            // The text differs. Two sizes are a difference whatever the values; one size may
            // still hold the same values. That is MySQL's to say, but for a float, which is
            // compared here ([`float_bags`]).
            let by_floats = if floats.contains(&true) {
                float_bags(&ra, &rb, &floats)
            } else {
                Floats::Unsettled { exact: true }
            };
            same_rows = !nondet && ra.len() == rb.len() && by_floats == Floats::Same;
            let real = match by_floats {
                _ if ra.len() != rb.len() => true,
                Floats::Same => false,
                Floats::Differ => true,
                Floats::Unsettled { exact } => match differ_on_server(s, &side_a, &side_b) {
                    Ok(true) if exact => true,
                    Ok(true) => {
                        timing.uncomparable += 1;
                        last_err = Some(
                            "uncomparable: a FLOAT or DOUBLE column whose last digits differ, beside \
                             other values that differ"
                                .to_string(),
                        );
                        false
                    }
                    Ok(false) => {
                        timing.eq_agreed += 1;
                        false
                    }
                    Err(e) => {
                        timing.uncomparable += 1;
                        last_err = Some(format!("uncomparable: {}", e.msg));
                        false
                    }
                },
            };
            if real {
                verdict = Some(Verdict::NotEquivalent(describe(s, &tables, clocked.then_some(clock))));
            }
        }
        // The same rows: are they the same list? Read once per pair, on the first trial that
        // tells the two lists apart; the trials go on, since one that tells the rows apart is the
        // stronger finding.
        if same_rows && unordered.is_none() {
            let sides = [
                ("A", "B", &sort[0], &ra, &rb, [&kinds_a[..], &kinds_b[..]]),
                ("B", "A", &sort[1], &rb, &ra, [&kinds_b[..], &kinds_a[..]]),
            ];
            for (sorted_side, other, keys, own, theirs, kinds) in sides {
                let Some(keys) = keys else { continue };
                if out_of_order(own, theirs, keys, kinds) {
                    let instance = describe(s, &tables, clocked.then_some(clock));
                    unordered = Some(order_witness(sorted_side, other, keys, &instance));
                    break;
                }
            }
        }
        if let Err(e) = s.exec("ROLLBACK") {
            if constraint && verdict.is_none() {
                break;
            }
            return Verdict::Error(e.msg);
        }
        timing.trial_ms.push(t_trial.elapsed().as_secs_f64() * 1000.0);
        if let Some(v) = verdict {
            return v;
        }
    }
    // A constraint trial adds a counterexample or nothing: what the earlier trials found stands.
    if let Some((err, ok, uncomparable, eq_agreed)) = before {
        (last_err, ok_trials) = (err, ok);
        (timing.uncomparable, timing.eq_agreed) = (uncomparable, eq_agreed);
    }
    // No trial told the rows apart, and one told the two lists apart.
    if let Some(witness) = unordered {
        return Verdict::NotEquivalentOrder(witness);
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
            ("SELECT a FROM t WHERE a = 1 XOR b = 2", "precedence"),
            ("SELECT a FROM t UNION TABLE u", "`TABLE`"),
            ("TABLE t", "`TABLE`"),
            ("SELECT CAST(a AS NCHAR) FROM t", "collation"),
            ("SELECT a->'$.b' FROM t", "collation"),
            ("SELECT a->>'$.b' FROM t", "collation"),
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

    #[test]
    fn two_bars_are_the_or_they_are_to_mysql() {
        let bars = query("SELECT y FROM t WHERE id = 1 AND b = 2 || c = 1");
        let or = query("SELECT y FROM t WHERE id = 1 AND b = 2 OR c = 1");
        assert_eq!(bars.to_string(), or.to_string());
        assert_eq!(bars.to_string(), "SELECT y FROM t WHERE id = 1 AND b = 2 OR c = 1");
        // The server is handed the text as it was written.
        assert_eq!(read_query("SELECT a || b FROM t;").unwrap().body, "SELECT a || b FROM t");
    }

    #[test]
    fn a_call_is_one_whatever_quotes_its_name_is_in() {
        for sql in [
            "SELECT `rand`() FROM t",
            "SELECT `uuid` () FROM t",
            "SELECT a FROM t WHERE `sleep`(2) = 0",
            "SELECT `release_all_locks`() FROM t",
            "SELECT `connection_id`() FROM t",
        ] {
            assert_eq!(refusal(sql), "NONDET-SKIP", "{sql}");
        }
        for (sql, why) in [
            ("SELECT `database`() FROM t", "session"),
            ("SELECT `version`() FROM t", "session"),
            // Only what is known to be a function of its arguments is called: no function a
            // server or a plugin registers under a name of its own, and none with a document's
            // string for a result.
            ("SELECT my_udf(a) FROM t", "the function `my_udf`"),
            ("SELECT `my_udf`(a) FROM t", "the function `my_udf`"),
            ("SELECT JSON_EXTRACT(a, '$.b') FROM t", "the function `json_extract`"),
            ("SELECT a FROM t WHERE a IN (SELECT asynchronous_connection_failover_reset())", "the function"),
        ] {
            let got = refusal(sql);
            assert!(got.starts_with("NOT-COMPARABLE") && got.contains(why), "{sql}: {got}");
        }
        for sql in [
            "SELECT COALESCE(a, 0), ABS(a), CONCAT(s, 'x'), CHAR_LENGTH(s), DATEDIFF(d, '2020-01-01') FROM t",
            "SELECT COUNT(*), SUM(a), GROUP_CONCAT(s ORDER BY s), ROW_NUMBER() OVER (ORDER BY a) FROM t",
            "SELECT `count`(*), `left`(s, 1) FROM t",
        ] {
            assert!(read_query(sql).is_ok(), "{sql}: {:?}", read_query(sql).err().map(|v| v.label()));
        }
    }

    #[test]
    fn a_side_nested_too_deep_to_walk_is_refused() {
        let sql = format!("SELECT a FROM t WHERE a = 1{}", " + 1".repeat(1100));
        let got = refusal(&sql);
        assert!(got.starts_with("NOT-COMPARABLE") && got.contains("nested more than"), "{got}");
        let ddl = format!("CREATE TABLE t (a INT, CHECK (a > 1{}))", " + 1".repeat(1100));
        match read_ddl(&ddl) {
            Err(Verdict::NotComparable(why)) => assert!(why.contains("nested more than"), "{why}"),
            other => panic!("{:?}", other.map_err(|v| v.label())),
        }
    }

    fn row(cells: &[Option<&str>]) -> Row {
        cells.iter().map(|c| c.map(|s| s.as_bytes().to_vec())).collect()
    }

    #[test]
    fn a_float_is_compared_as_a_number_to_a_tolerance() {
        let floats = [false, true];
        let one = [row(&[Some("1"), Some("0.2222222222222222")]), row(&[Some("2"), Some("-0")])];
        // Another order, the last digit of a variance, and `0` for `-0`.
        let same = [row(&[Some("2"), Some("0")]), row(&[Some("1"), Some("0.22222222222222224")])];
        assert_eq!(float_bags(&one, &same, &floats), Floats::Same);
        // A sum whose terms cancel, in two orders.
        let cancelled = [row(&[Some("1"), Some("2.7755575615628914e-17")])];
        let nothing = [row(&[Some("1"), Some("0")])];
        assert_eq!(float_bags(&cancelled, &nothing, &floats), Floats::Same);
        // Another number is another row, and so is a NULL.
        let other = [row(&[Some("1"), Some("0.2222223")]), row(&[Some("2"), Some("0")])];
        assert_eq!(float_bags(&one, &other, &floats), Floats::Differ);
        let null = [row(&[Some("1"), None]), row(&[Some("2"), Some("0")])];
        assert_eq!(float_bags(&one, &null, &floats), Floats::Differ);
        assert_eq!(float_bags(&null, &null, &floats), Floats::Same);
        assert_eq!(float_bags(&one, &one[..1], &floats), Floats::Differ);
        // Where a cell that is no float differs the server is asked, and believed only where
        // the floats of the two bags are the same texts: it tells two floats apart by their bits.
        let renamed = [row(&[Some("1"), Some("0.2222222222222222")]), row(&[Some("3"), Some("-0")])];
        assert_eq!(float_bags(&one, &renamed, &floats), Floats::Unsettled { exact: false });
        let plain = [row(&[Some("1"), Some("0.5")]), row(&[Some("2"), Some("1")])];
        let moved = [row(&[Some("1"), Some("0.5")]), row(&[Some("3"), Some("1")])];
        assert_eq!(float_bags(&plain, &moved, &floats), Floats::Unsettled { exact: true });
        let digits = [row(&[Some("1"), Some("0.5000000000000001")]), row(&[Some("3"), Some("1")])];
        assert_eq!(float_bags(&plain, &digits, &floats), Floats::Unsettled { exact: false });
    }

    /// Two lists of the same rows are two orders where a column one of them is sorted by holds
    /// two values at one place, read as the column's type prints its values.
    #[test]
    fn two_lists_are_two_orders_where_a_sort_column_holds_two_values_at_one_place() {
        let keys = |columns: &[usize], width: usize| crate::SortKeys { columns: columns.to_vec(), width };
        let exact: &[Kind] = &[Kind::Exact, Kind::Exact];
        let up = [row(&[Some("1"), Some("x")]), row(&[Some("2"), Some("y")])];
        let down = [row(&[Some("2"), Some("y")]), row(&[Some("1"), Some("x")])];
        assert!(out_of_order(&up, &down, &keys(&[0], 2), [exact, exact]));
        assert!(out_of_order(&down, &up, &keys(&[1], 2), [exact, exact]));
        assert!(!out_of_order(&up, &up, &keys(&[0, 1], 2), [exact, exact]));
        // Rows that tie on the columns read may come in either order.
        let tied = [row(&[Some("1"), Some("x")]), row(&[Some("1"), Some("y")])];
        let swapped = [row(&[Some("1"), Some("y")]), row(&[Some("1"), Some("x")])];
        assert!(!out_of_order(&tied, &swapped, &keys(&[0], 2), [exact, exact]));
        assert!(out_of_order(&tied, &swapped, &keys(&[0, 1], 2), [exact, exact]));
        // A NULL is no value of the column, and two NULLs tie.
        let nulls = [row(&[None, Some("x")]), row(&[Some("1"), Some("y")])];
        let nulls_last = [row(&[Some("1"), Some("y")]), row(&[None, Some("x")])];
        assert!(out_of_order(&nulls, &nulls_last, &keys(&[0], 2), [exact, exact]));
        assert!(!out_of_order(&nulls, &nulls, &keys(&[0], 2), [exact, exact]));
        // A zero with a sign is the zero without one.
        let signed = [row(&[Some("-00:00:00"), Some("-0.00")]), row(&[Some("00:00:00"), Some("0.00")])];
        let unsigned = [row(&[Some("00:00:00"), Some("0.00")]), row(&[Some("-00:00:00"), Some("-0.00")])];
        assert!(!out_of_order(&signed, &unsigned, &keys(&[0, 1], 2), [exact, exact]));
        assert_eq!(unsigned_zero(b"-0"), b"0");
        assert_eq!(unsigned_zero(b"-0.10"), b"-0.10");
        assert_eq!(unsigned_zero(b"-"), b"-");
        // A float is a number: its last digits tie, and no column after it is read.
        let floats: &[Kind] = &[Kind::Float, Kind::Exact];
        let digits = [row(&[Some("0.2222222222222222"), Some("x")]), row(&[Some("-0"), Some("y")])];
        let others = [row(&[Some("0.22222222222222224"), Some("y")]), row(&[Some("0"), Some("x")])];
        assert!(!out_of_order(&digits, &others, &keys(&[0, 1], 2), [floats, floats]));
        let apart = [row(&[Some("-0"), Some("y")]), row(&[Some("0.2222222222222222"), Some("x")])];
        assert!(out_of_order(&digits, &apart, &keys(&[0, 1], 2), [floats, floats]));
        // A column the two sides type differently, or of a type whose values print in more than
        // one way, ends the reading; with none read there is nothing to tell apart.
        let other: &[Kind] = &[Kind::Other, Kind::Exact];
        assert!(!out_of_order(&up, &down, &keys(&[0, 1], 2), [other, other]));
        assert!(!out_of_order(&up, &down, &keys(&[0], 2), [exact, floats]));
        assert!(out_of_order(&up, &down, &keys(&[1, 0], 2), [other, other]));
        // Nor is a list read whose cell may be longer than the server sorts by, or whose rows
        // are not of the width the columns were counted against.
        let long = "x".repeat(SORTED_IN_FULL + 1);
        let long_up = [row(&[Some("1"), Some(long.as_str())]), row(&[Some("2"), Some("y")])];
        let long_down = [row(&[Some("2"), Some("y")]), row(&[Some("1"), Some(long.as_str())])];
        assert!(out_of_order(&long_up, &long_down, &keys(&[0], 2), [exact, exact]));
        assert!(!out_of_order(&long_up, &long_down, &keys(&[0, 1], 2), [exact, exact]));
        assert!(!out_of_order(&up, &down, &keys(&[0], 3), [exact, exact]));
        assert!(!out_of_order(&up, &down[..1], &keys(&[0], 2), [exact, exact]));
    }

    /// `t (id, s, k, d)`, `u (id, name, n)` and `w (k, n)`: `k` is a number in `t` and a string
    /// in `w`.
    fn tables() -> Schema {
        let column = |name: &str, vt: VType| Column {
            name: name.to_string(),
            vt,
            notnull: false,
            array: false,
            sequenced: false,
        };
        let table = |cols: Vec<Column>| Table { cols, ..Table::default() };
        BTreeMap::from([
            (
                "t".to_string(),
                table(vec![
                    column("id", VType::Integer),
                    column("s", VType::Varchar),
                    column("k", VType::Integer),
                    column("d", VType::Date),
                ]),
            ),
            (
                "u".to_string(),
                table(vec![column("id", VType::Integer), column("name", VType::Varchar), column("n", VType::Integer)]),
            ),
            ("w".to_string(), table(vec![column("k", VType::Varchar), column("n", VType::Integer)])),
        ])
    }

    #[test]
    fn a_value_mysql_chose_of_a_group_is_seen() {
        let schema = tables();
        let chosen = |sql: &str| coerced_dependence(&query(sql), &schema, false);
        for sql in [
            // A string held equal to a number, by every spelling MySQL takes for an equality.
            "SELECT s FROM t WHERE s = k GROUP BY k",
            "SELECT s FROM t WHERE k = s GROUP BY k",
            "SELECT s FROM t WHERE s = 0 GROUP BY k",
            "SELECT s, COUNT(*) FROM t WHERE s = 0",
            "SELECT s FROM t WHERE s IN (k) GROUP BY k",
            "SELECT s FROM t WHERE (s, id) = (k, 1) GROUP BY k",
            "SELECT s FROM t WHERE (s, id) IN ((k, 1)) GROUP BY k",
            "SELECT s FROM t WHERE NOT (s <> k) GROUP BY k",
            "SELECT s FROM t WHERE s BETWEEN 0 AND 0 GROUP BY k",
            "SELECT s FROM t WHERE s = 1 - 1 GROUP BY k",
            "SELECT s FROM t WHERE s = (SELECT 0) GROUP BY k",
            "SELECT s FROM t WHERE s = TRUE GROUP BY k",
            "SELECT (SELECT s FROM t WHERE s = o.n GROUP BY k LIMIT 1) FROM u o",
            // In a join, of either side and of any kind.
            "SELECT u.name FROM t JOIN u ON u.name = t.k GROUP BY t.k",
            "SELECT u.name FROM t LEFT JOIN u ON u.name = t.k GROUP BY t.k",
            "SELECT t.s FROM u RIGHT JOIN t ON t.s = u.n GROUP BY u.n",
            "SELECT t.s FROM u JOIN (t JOIN w ON t.s = w.n) ON TRUE GROUP BY w.n",
            "SELECT w.k FROM t JOIN w USING (k) GROUP BY t.k",
            "SELECT w.k FROM t NATURAL JOIN w GROUP BY t.k",
            // Through a string that is equal to it as strings are.
            "SELECT t.s FROM t JOIN u ON t.s = u.name WHERE u.name = t.k GROUP BY t.k",
            // Under a derived table, a CTE, another name.
            "SELECT s FROM (SELECT s, k FROM t WHERE s = k) q GROUP BY k",
            "SELECT z FROM (SELECT s AS z, k FROM t WHERE s = k) q GROUP BY k",
            "SELECT z FROM (SELECT s, k FROM t) q (z, k) WHERE z = k GROUP BY k",
            "WITH q AS (SELECT s, k FROM t WHERE s = k) SELECT s FROM q GROUP BY k",
            "SELECT q.s FROM u, LATERAL (SELECT s FROM t WHERE t.s = u.n) q GROUP BY u.n",
            // A column of a set operation holds what every arm gives it.
            "SELECT q.id FROM (SELECT id FROM t UNION SELECT name FROM u) q JOIN t ON q.id = t.id GROUP BY t.id",
            // Returned by any other clause of the level, or as `*`.
            "SELECT k FROM t WHERE s = 0 GROUP BY k HAVING s <> 'x'",
            "SELECT k FROM t WHERE s = 0 GROUP BY k ORDER BY s",
            "SELECT k, RANK() OVER w FROM t WHERE s = 0 GROUP BY k WINDOW w AS (ORDER BY s)",
            "SELECT k, (SELECT MAX(u.id) FROM u WHERE u.name = t.s) FROM t WHERE s = 0 GROUP BY k",
            "SELECT k, (SELECT MAX(u.id + t.s) FROM u) FROM t WHERE s = 0 GROUP BY k",
            "SELECT * FROM t WHERE s = 0 GROUP BY k",
            // A name of the `GROUP BY` is a column of the tables before it is an alias.
            "SELECT s AS k, k AS w FROM t WHERE s = k GROUP BY k",
            // The same name in another table is another column.
            "SELECT u.id FROM t JOIN u ON u.name = t.id GROUP BY t.id",
            // A name given to what is of another family than the column, or of none read here.
            "SELECT s FROM t JOIN (SELECT d + 1 AS next FROM t) q ON t.d = q.next GROUP BY k",
            "SELECT s FROM t JOIN (SELECT d + INTERVAL 1 HOUR AS later FROM t) q ON t.d = q.later GROUP BY k",
            "SELECT s FROM t JOIN (SELECT COUNT(*) AS c FROM t) q ON t.s = q.c GROUP BY k",
            "SELECT s FROM t WHERE d = DATE_ADD('2020-01-01', INTERVAL 1 DAY) GROUP BY k",
            "SELECT s FROM t WHERE s = (SELECT MAX(n) FROM u) GROUP BY k",
            // An arm that is `*` gives the column it is under something not read.
            "SELECT s FROM t WHERE s = 'a' GROUP BY k UNION SELECT * FROM (SELECT name FROM u) q",
            // A table that is a CTE's name is not the pair's table.
            "WITH u AS (SELECT name AS id FROM u) SELECT t.s FROM t NATURAL JOIN u GROUP BY t.id",
        ] {
            assert!(chosen(sql), "{sql}");
        }
        // Two strings side by side are one string to MySQL, named by the first: no name is read.
        assert!(coerced_dependence(&query("SELECT s FROM t WHERE id = 1 GROUP BY k"), &schema, true));
        for sql in [
            // No level returns a column it does not group by.
            "SELECT s FROM t WHERE s = k",
            "SELECT k, COUNT(*) FROM t WHERE s = 0 GROUP BY k",
            "SELECT k, MAX(s) FROM t WHERE s = 0 GROUP BY k",
            "SELECT s, COUNT(*) FROM t WHERE id = '1' GROUP BY 1",
            "SELECT s AS z, COUNT(*) FROM t WHERE id = '1' GROUP BY z",
            "SELECT k, COUNT(*) AS c FROM t WHERE id = '1' GROUP BY k HAVING c > 1",
            "SELECT k, MAX(s) AS top FROM t WHERE id = '1' GROUP BY k ORDER BY top",
            "SELECT t.k, COUNT(*) FROM t WHERE id = '1' GROUP BY k",
            // No equality is between values MySQL converts.
            "SELECT s FROM t WHERE s = 'a' GROUP BY k",
            "SELECT s FROM t WHERE id = -1 AND d = '2020-01-01' GROUP BY k",
            "SELECT u.name, COUNT(*) FROM t JOIN u ON u.id = t.id GROUP BY u.id",
            "SELECT u.name, COUNT(*) FROM t JOIN u USING (id) GROUP BY u.id",
            "SELECT z, COUNT(*) FROM (SELECT id AS z, s FROM t) q JOIN u ON u.id = q.z GROUP BY u.id, s",
            // An equality MySQL does not take: with an expression of the level's own columns,
            // under `<=>`, in a `HAVING`.
            "SELECT u.name FROM t JOIN u ON u.id = t.id + 1 AND u.name = CONCAT(t.s, 'x') GROUP BY u.id",
            "SELECT s FROM t WHERE s <=> 0 GROUP BY id",
            "SELECT s FROM t GROUP BY id HAVING s = 0",
            // A name given to what is of the column's own family: the least of it, a rank, a
            // date moved by days, a count, a comparison, a subquery's one column.
            "SELECT s FROM t JOIN (SELECT MIN(d) AS first FROM t) q ON t.d = q.first GROUP BY k",
            "SELECT s FROM (SELECT s, k, RANK() OVER (ORDER BY id) AS r FROM t) q WHERE r = 1 GROUP BY k",
            "SELECT s FROM t JOIN (SELECT d + INTERVAL 1 DAY AS next FROM t) q ON t.d = q.next GROUP BY k",
            "SELECT s FROM t JOIN (SELECT id + 1 AS above FROM t) q ON t.id = q.above GROUP BY k",
            "SELECT s FROM (SELECT s, k, id > 1 AS big FROM t) q WHERE big = TRUE GROUP BY k",
            "SELECT s FROM t WHERE id = (SELECT MAX(n) FROM u) GROUP BY k",
            "SELECT s FROM t WHERE id = 1 - 1 GROUP BY k",
            // A name passed to another and back, and one given by a column list.
            "SELECT m AS id, name FROM (SELECT id AS m, name FROM u) q WHERE m = 1 GROUP BY 1",
            "WITH q (z, c) AS (SELECT id, COUNT(*) FROM t GROUP BY id) SELECT s FROM t JOIN q ON t.id = q.z GROUP BY k",
            // An arm that is `*` says nothing of a name that is not the set operation's.
            "SELECT s FROM t WHERE id = 1 GROUP BY k UNION SELECT * FROM (SELECT name FROM u) q",
            // The columns two tables of the pair share, of one family.
            "SELECT u.name FROM t NATURAL JOIN u GROUP BY t.id",
        ] {
            assert!(!chosen(sql), "{sql}");
        }
    }

    #[test]
    fn a_name_says_what_every_column_called_it_holds() {
        let schema = tables();
        let family = |sql: &str, name: &str| Names::read(&query(sql), &schema, false).family(name);
        let plain = "SELECT id FROM t";
        assert_eq!(family(plain, "id"), Some(Family::Number));
        assert_eq!(family(plain, "s"), Some(Family::Text));
        assert_eq!(family(plain, "d"), Some(Family::Date));
        // A string in one table and a number in another; no column at all.
        assert_eq!(family(plain, "k"), None);
        assert_eq!(family(plain, "nowhere"), None);
        // An alias is what it names, and nothing where it names what is not read.
        assert_eq!(family("SELECT s AS z FROM t", "z"), Some(Family::Text));
        assert_eq!(family("SELECT s AS z FROM (SELECT id AS s FROM t) q", "z"), None);
        assert_eq!(family("SELECT s AS id FROM t", "id"), None);
        assert_eq!(family("SELECT CONCAT(s, 'x') AS z FROM t", "z"), None);
        // A column list names the columns of the query it is of.
        assert_eq!(family("SELECT 1 FROM (SELECT s FROM t) q (z)", "z"), Some(Family::Text));
        assert_eq!(family("WITH q (z) AS (SELECT s FROM t) SELECT 1 FROM q", "z"), Some(Family::Text));
        assert_eq!(family("WITH q (z) AS (SELECT s FROM t UNION SELECT id FROM t) SELECT 1 FROM q", "z"), None);
        assert_eq!(family("WITH q (z) AS (SELECT * FROM t) SELECT 1 FROM q", "z"), None);
        // A string names the column it is selected as, less the blanks it starts with.
        assert_eq!(family("SELECT 1 FROM (SELECT 'id' FROM t) q", "id"), None);
        assert_eq!(family("SELECT 1 FROM (SELECT (' d') FROM t) q", "d"), None);
        assert_eq!(family("SELECT 1 FROM (SELECT 'fresh' FROM t) q", "fresh"), Some(Family::Text));
        // The first arm of a set operation names what the others give.
        assert_eq!(family("SELECT name FROM u UNION SELECT s FROM t", "name"), Some(Family::Text));
        assert_eq!(family("SELECT name FROM u UNION SELECT id FROM t", "name"), None);
        assert_eq!(family("SELECT name FROM u UNION SELECT CONCAT(s, 'x') FROM t", "name"), None);
        assert_eq!(family("SELECT name FROM u UNION SELECT * FROM t", "name"), None);
        assert_eq!(family("SELECT name FROM u UNION SELECT * FROM t", "s"), Some(Family::Text));
        assert_eq!(family("SELECT CONCAT(name, 'x') FROM u UNION SELECT s FROM t", "s"), Some(Family::Text));
        assert_eq!(family("SELECT * FROM u UNION SELECT * FROM u", "s"), None);

        // What an expression is of, by the way it is written.
        let all = "SELECT MIN(d) AS a, MAX(s) AS b, COUNT(*) AS c, SUM(s) AS e, RANK() OVER (ORDER BY id) AS f, \
                   d + INTERVAL 1 DAY AS g, d + INTERVAL 1 HOUR AS h, d + 1 AS i, DATE_ADD(s, INTERVAL 1 DAY) AS j, \
                   DATE_SUB(d, INTERVAL 2 MONTH) AS l, IFNULL(s, 'x') AS m, IFNULL(s, 0) AS o, \
                   CASE WHEN id > 1 THEN d END AS p, IF(id > 1, d, NULL) AS r, COALESCE(NULL, NULL) AS v, \
                   LAG(d) OVER (ORDER BY id) AS x, LAG(d, 1, '2020-01-01') OVER (ORDER BY id) AS y, \
                   (SELECT MAX(n) FROM u) AS aa, (SELECT name FROM u LIMIT 1) AS ab, (SELECT 1 UNION SELECT 'zz') AS ac, \
                   CAST(s AS DATE) AS ad, CAST(s AS SIGNED) AS ae, CAST(id AS CHAR) AS af, id > 1 AS ag, \
                   -s AS ah, 'x' AS ai, 1.5 AS aj, NULL AS ak, CONCAT(s) AS al FROM t";
        for (name, of) in [
            ("a", Some(Family::Date)),
            ("b", Some(Family::Text)),
            ("c", Some(Family::Number)),
            ("e", Some(Family::Number)),
            ("f", Some(Family::Number)),
            ("g", Some(Family::Date)),
            ("h", None),
            ("i", Some(Family::Number)),
            ("j", None),
            ("l", Some(Family::Date)),
            ("m", Some(Family::Text)),
            ("o", None),
            ("p", Some(Family::Date)),
            ("r", Some(Family::Date)),
            ("v", None),
            ("x", Some(Family::Date)),
            ("y", None),
            ("aa", Some(Family::Number)),
            ("ab", Some(Family::Text)),
            ("ac", None),
            ("ad", Some(Family::Date)),
            ("ae", Some(Family::Number)),
            ("af", None),
            ("ag", Some(Family::Number)),
            ("ah", Some(Family::Number)),
            ("ai", Some(Family::Text)),
            ("aj", Some(Family::Number)),
            ("ak", None),
            ("al", None),
        ] {
            assert_eq!(family(all, name), of, "{name}");
        }
        // A name the statement gives to itself is what the table's column is; a name passed to
        // another and back is too; and one given to nothing else is nothing.
        assert_eq!(family("SELECT MIN(d) AS d FROM t", "d"), Some(Family::Date));
        assert_eq!(family("SELECT MIN(d) + 1 AS d FROM t", "d"), None);
        assert_eq!(family("SELECT m AS id FROM (SELECT id AS m FROM t) q", "m"), Some(Family::Number));
        assert_eq!(family("SELECT m AS id FROM (SELECT id AS m FROM t) q", "id"), Some(Family::Number));
        assert_eq!(family("SELECT a AS b FROM (SELECT b AS a FROM t) q", "a"), None);
        // A name that has to be quoted may be the text of an item MySQL named: not read.
        assert_eq!(family("SELECT 1 AS `a b` FROM t", "a b"), None);
        assert_eq!(family("SELECT 1 FROM (SELECT MIN(d) FROM t) q", "min(d)"), None);
        // Two strings side by side, and a name passed on more times than is followed.
        assert_eq!(Names::read(&query("SELECT 'a' 'b' FROM t"), &schema, true).family("id"), None);
        assert!(read_query("SELECT 'a' 'b' FROM t").unwrap().glued);
        assert!(read_query("SELECT 'a' /* and */ \"b\" FROM t").unwrap().glued);
        assert!(!read_query("SELECT 'a', 'b' FROM t").unwrap().glued);
        let passed_on = |times: usize| {
            let items: Vec<String> = (0..times).map(|i| format!("c{i} AS c{}", i + 1)).collect();
            format!("SELECT id AS c0, {} FROM t", items.join(", "))
        };
        assert_eq!(family(&passed_on(20), "c20"), Some(Family::Number));
        let chain = passed_on(80);
        assert_eq!(family(&chain, "c3"), None);
        assert_eq!(family(&chain, "id"), None);
    }

    #[test]
    fn a_string_column_is_given_a_letter_of_two_bytes() {
        let col = Col {
            name: "s".to_string(),
            unsigned: false,
            max_len: Some(5),
            scale: 0,
            auto_increment: false,
            generated: false,
            labels: Vec::new(),
            data_type: "varchar".to_string(),
        };
        let given = specials(&col, VType::Varchar);
        assert!(given.iter().any(|v| matches!(v, Val::Str(s) if s.chars().count() != s.len())), "{given:?}");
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
        assert!(s.run(SIDE_A).unwrap().rows.is_empty());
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

    /// A further round gives a `SELECT` a second ([`crate::fuzz::Further`]), in the session. The
    /// pair after it is given what every pair is: the session's own limit is back.
    #[test]
    fn a_further_round_leaves_the_sessions_limit_as_it_was() {
        let Some(mut s) = live() else { return };
        let limit = |s: &mut Session| s.texts("SELECT @@SESSION.max_execution_time").unwrap().remove(0).remove(0);
        let own = limit(&mut s);
        assert_eq!(own.as_deref(), Some("10000"));
        let ddl = "CREATE TABLE staff (id INT PRIMARY KEY, boss INT, pay INT NOT NULL)";
        let (a, b) = ("SELECT boss FROM staff WHERE pay > 0", "SELECT boss FROM staff WHERE NOT pay <= 0");
        let round = Config::default().round(1, None);
        let o = test_pair_mysql(&mut s, a, b, ddl, round);
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{}", o.verdict.label());
        assert_eq!(limit(&mut s), own);
        // And after one that was over before its first trial.
        let over = Config::default().round(1, Some(Instant::now()));
        let o = test_pair_mysql(&mut s, a, b, ddl, over);
        assert!(o.timing.trial_ms.is_empty(), "{} trials ran", o.timing.trial_ms.len());
        assert_eq!(limit(&mut s), own);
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
