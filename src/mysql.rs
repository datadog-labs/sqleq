// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! MySQL 8.4, as far as the frontend reads it ([`crate::Dialect::MySql`]).
//!
//! The reference is a MySQL 8.4 server under its default `sql_mode`, with every string in
//! `utf8mb4_0900_bin`, so that `=` on strings is identity and their order is that of the code
//! points, and with table names held as written (`lower_case_table_names = 0`). That is the server
//! `sqleq-fuzz --engine mysql` judges a pair on.
//!
//! ## Sound by refusal
//!
//! The lowering is PostgreSQL's. A pair written in MySQL goes through it only where the two
//! dialects give the text one meaning, and that is decided twice, by two lists of what is read,
//! not of what is refused:
//!
//! * `read`, before the lowering, takes the text apart with sqlparser's MySQL grammar and admits
//!   a statement only if every token and every node of it is on the list: `CREATE TABLE` over a
//!   few column types, and `SELECT` over joins with `ON`, `WHERE`, `GROUP BY`, `HAVING`, set
//!   operations, `ORDER BY` with `LIMIT`, subqueries, the comparisons, `+`, `-`, `*`, `CASE`,
//!   `COALESCE`, `LIKE` and the aggregates `COUNT`, `SUM`, `MIN` and `MAX`. What it admits it
//!   rewrites into the spelling that means the same to PostgreSQL: a name in backticks, a string in
//!   double quotes, a column name in any case, `NULL`s first in an ascending order.
//! * `check_plan`, after it, reads the plan the provers are about to get and admits it only if
//!   every operation in it is one MySQL computes as the plan says. The lowering converts between
//!   types where PostgreSQL does, and MySQL converts elsewhere and otherwise: a string compared
//!   with a number is a number to MySQL, and a condition is the integer 1 or 0. So a comparison is
//!   admitted between two values of one kind (two numbers, two strings, two dates), a condition
//!   where a condition stands, and no conversion at all. And MySQL brings two numbers it joins on
//!   to one `DECIMAL` type, which may hold neither whole, so two numbers are compared only where
//!   they are of one scale, or one of them is a constant.
//!
//! Everything else is refused by name: `/`, `DIV`, `%`, `||`, `AVG`, a window, `IFNULL`, a string
//! against a number, a number where a condition stands. A refusal costs a proof and nothing else.
//!
//! ## What a string literal is
//!
//! PostgreSQL reads `'1'` at the type of whatever it meets, and the lowering follows it
//! (`types::is_string_literal`). To MySQL a string literal is a string, so in this dialect
//! the lowering reads it as a string too, and the conversion PostgreSQL never needed shows in the
//! plan, where `check_plan` refuses it.
//!
//! ## Names
//!
//! MySQL matches a column name in any case and a table name, on the reference server, exactly. So
//! a column name is folded to lower case wherever it is written, and a table name, an alias of a
//! table and a `WITH` name are kept as written; each is handed on in double quotes, which is how
//! the lowering reads a name exactly. A name is ASCII letters, digits and `_`, not beginning with
//! a digit, and outside backticks not one of [`RESERVED`].
//!
//! MySQL names a select item without an alias after its text, where PostgreSQL names a call after
//! its function and most other things not at all. Nothing may refer to such an item under one
//! dialect's name and not under the other's, so `read` gives every such item but a column a name
//! no reference can spell, and refuses the ones MySQL names with a word a query can write: a
//! string, `NULL`, `TRUE` and `FALSE`, and whatever follows a unary `+`, which MySQL drops. And
//! MySQL looks for a name of `GROUP BY`, `HAVING` or `ORDER BY` among the select aliases in places
//! PostgreSQL does not, and for a name inside a subquery of the select list among the aliases of
//! that list. So an alias named in one of those places, other than as a whole `GROUP BY` or
//! `ORDER BY` key, is refused.
//!
//! ## Values the plan has no word for
//!
//! Three things MySQL does to a value are not something a plan states, and each is refused where it
//! could happen. A whole number past a `BIGINT`'s and below 2^64 is unsigned, and compared with a
//! signed one by its bits in places. A `DECIMAL` holds 65 digits, and a sum, a difference, a `SUM`
//! or a column of two `DECIMAL`s that needs more loses the rest (`check_plan` follows the digits a
//! number may have). And `IS NULL` finds the zero date `0000-00-00` in a `DATE` or `DATETIME`
//! column declared `NOT NULL`, where `INSERT IGNORE` can put one.

use core::ops::ControlFlow;
use std::cell::Cell;
use std::collections::BTreeSet;

use serde_json::{json, Value};
use sqlparser::ast::{
    visit_expressions, BinaryOperator, CaseWhen, CharacterLength, ColumnDef, ColumnOption, ColumnOptionDef,
    CreateTable, Cte, DataType, Distinct, DuplicateTreatment, ExactNumberInfo, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArgumentList, FunctionArguments, GroupByExpr, Ident, InTarget, IndexColumn, Join,
    JoinConstraint, JoinOperator, KeyOrIndexDisplay, LimitClause, NullsDistinctOption, ObjectName, ObjectNamePart,
    Offset, OffsetRows, OrderBy, OrderByExpr, OrderByKind, OrderByOptions, OrderBySort, PrimaryKeyConstraint, Query,
    Select, SelectFlavor, SelectItem, SelectItemQualifiedWildcardKind, SetExpr, SetOperator, SetQuantifier,
    Statement, TableAlias, TableConstraint, TableFactor, TableWithJoins, TimezoneInfo, TypedString, UnaryOperator,
    UniqueConstraint, Value as SqlValue, WildcardAdditionalOptions, With,
};
use sqlparser::dialect::{MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Token, TokenWithSpan, Tokenizer, Whitespace};

use crate::error::{unsupported, FrontendError, Result};
use crate::ir::{self, AggCall, JoinKind, Relation, Type};

/// The reserved words of MySQL 8.4 (`information_schema.KEYWORDS` where `RESERVED = 1`, on
/// 8.4.13), in upper case and in order. One of them is a name only in backticks.
pub const RESERVED: &[&str] = &[
    "ACCESSIBLE", "ADD", "ALL", "ALTER", "ANALYZE", "AND", "AS", "ASC", "ASENSITIVE", "BEFORE",
    "BETWEEN", "BIGINT", "BINARY", "BLOB", "BOTH", "BY", "CALL", "CASCADE", "CASE", "CHANGE",
    "CHAR", "CHARACTER", "CHECK", "COLLATE", "COLUMN", "CONDITION", "CONSTRAINT", "CONTINUE",
    "CONVERT", "CREATE", "CROSS", "CUBE", "CUME_DIST", "CURRENT_DATE", "CURRENT_TIME",
    "CURRENT_TIMESTAMP", "CURRENT_USER", "CURSOR", "DATABASE", "DATABASES", "DAY_HOUR",
    "DAY_MICROSECOND", "DAY_MINUTE", "DAY_SECOND", "DEC", "DECIMAL", "DECLARE", "DEFAULT",
    "DELAYED", "DELETE", "DENSE_RANK", "DESC", "DESCRIBE", "DETERMINISTIC", "DISTINCT",
    "DISTINCTROW", "DIV", "DOUBLE", "DROP", "DUAL", "EACH", "ELSE", "ELSEIF", "EMPTY",
    "ENCLOSED", "ESCAPED", "EXCEPT", "EXISTS", "EXIT", "EXPLAIN", "FALSE", "FETCH",
    "FIRST_VALUE", "FLOAT", "FLOAT4", "FLOAT8", "FOR", "FORCE", "FOREIGN", "FROM", "FULLTEXT",
    "FUNCTION", "GENERATED", "GET", "GRANT", "GROUP", "GROUPING", "GROUPS", "HAVING",
    "HIGH_PRIORITY", "HOUR_MICROSECOND", "HOUR_MINUTE", "HOUR_SECOND", "IF", "IGNORE", "IN",
    "INDEX", "INFILE", "INNER", "INOUT", "INSENSITIVE", "INSERT", "INT", "INT1", "INT2", "INT3",
    "INT4", "INT8", "INTEGER", "INTERSECT", "INTERVAL", "INTO", "IO_AFTER_GTIDS",
    "IO_BEFORE_GTIDS", "IS", "ITERATE", "JOIN", "JSON_TABLE", "KEY", "KEYS", "KILL", "LAG",
    "LAST_VALUE", "LATERAL", "LEAD", "LEADING", "LEAVE", "LEFT", "LIKE", "LIMIT", "LINEAR",
    "LINES", "LOAD", "LOCALTIME", "LOCALTIMESTAMP", "LOCK", "LONG", "LONGBLOB", "LONGTEXT",
    "LOOP", "LOW_PRIORITY", "MATCH", "MAXVALUE", "MEDIUMBLOB", "MEDIUMINT", "MEDIUMTEXT",
    "MIDDLEINT", "MINUTE_MICROSECOND", "MINUTE_SECOND", "MOD", "MODIFIES", "NATURAL", "NOT",
    "NO_WRITE_TO_BINLOG", "NTH_VALUE", "NTILE", "NULL", "NUMERIC", "OF", "ON", "OPTIMIZE",
    "OPTIMIZER_COSTS", "OPTION", "OPTIONALLY", "OR", "ORDER", "OUT", "OUTER", "OUTFILE", "OVER",
    "PARTITION", "PERCENT_RANK", "PRECISION", "PRIMARY", "PROCEDURE", "PURGE", "QUALIFY",
    "RANGE", "RANK", "READ", "READS", "READ_WRITE", "REAL", "RECURSIVE", "REFERENCES", "REGEXP",
    "RELEASE", "RENAME", "REPEAT", "REPLACE", "REQUIRE", "RESIGNAL", "RESTRICT", "RETURN",
    "REVOKE", "RIGHT", "RLIKE", "ROW", "ROWS", "ROW_NUMBER", "SCHEMA", "SCHEMAS",
    "SECOND_MICROSECOND", "SELECT", "SENSITIVE", "SEPARATOR", "SET", "SHOW", "SIGNAL",
    "SMALLINT", "SPATIAL", "SPECIFIC", "SQL", "SQLEXCEPTION", "SQLSTATE", "SQLWARNING",
    "SQL_BIG_RESULT", "SQL_CALC_FOUND_ROWS", "SQL_SMALL_RESULT", "SSL", "STARTING", "STORED",
    "STRAIGHT_JOIN", "SYSTEM", "TABLE", "TABLESAMPLE", "TERMINATED", "THEN", "TINYBLOB",
    "TINYINT", "TINYTEXT", "TO", "TRAILING", "TRIGGER", "TRUE", "UNDO", "UNION", "UNIQUE",
    "UNLOCK", "UNSIGNED", "UPDATE", "USAGE", "USE", "USING", "UTC_DATE", "UTC_TIME",
    "UTC_TIMESTAMP", "VALUES", "VARBINARY", "VARCHAR", "VARCHARACTER", "VARYING", "VIRTUAL",
    "WHEN", "WHERE", "WHILE", "WINDOW", "WITH", "WRITE", "XOR", "YEAR_MONTH", "ZEROFILL",
];

/// Whether `word` is one of [`RESERVED`], in any case.
fn reserved(word: &str) -> bool {
    RESERVED.binary_search(&word.to_ascii_uppercase().as_str()).is_ok()
}

/// Whether `name` is ASCII letters, digits and `_`, not beginning with a digit.
fn ordinary(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The statements of `src`, a pair written in MySQL: each one admitted, and rewritten into the
/// spelling the lowering reads as MySQL means it (see the module docs). `Err` names the first thing
/// in the text that is not on the list.
pub(crate) fn read(src: &str) -> Result<Vec<Statement>> {
    DECLARED.with(|d| d.set(Digits::NONE));
    let tokens = guard(src)?;
    let mut statements = Parser::new(&MySqlDialect {})
        .with_recursion_limit(crate::depth::MAX_DEPTH)
        .with_tokens_with_locations(tokens)
        .parse_statements()
        .map_err(|e| FrontendError::Parse(e.to_string()))?;
    // Before the walk below, which recurses on the tree.
    crate::depth::check(&mut statements)?;
    let mut tables = BTreeSet::new();
    let mut out = Vec::with_capacity(statements.len());
    for statement in statements {
        out.push(match statement {
            Statement::CreateTable(table) => create_table(&table, &mut tables)?,
            Statement::Query(mut q) => {
                Admit { tables: &tables }.query(&mut q)?;
                Statement::Query(q)
            }
            other => {
                let text = other.to_string();
                let word = text.split_whitespace().next().unwrap_or("a statement");
                return Err(unsupported(format!(
                    "{word}: the MySQL dialect reads CREATE TABLE and a pair of SELECT statements"
                )));
            }
        });
    }
    Ok(out)
}

/// The tokens of `src` for the parser, once every one of them is on the list.
///
/// The list is of what MySQL and sqlparser's MySQL grammar are known to cut alike: names and
/// keywords, plain numbers, strings without a backslash, the comparison signs, `+`, `-`, `*`,
/// parentheses, `.`, `,` and `;`. A token of any other kind is refused before the parser sees it,
/// which is where `||`, `&&`, `!`, `<=>`, `/`, `%`, `:=`, a placeholder, a hexadecimal or national
/// string and a number with an exponent stop.
fn guard(src: &str) -> Result<Vec<TokenWithSpan>> {
    // MySQL runs the text of `/*! ... */` as SQL and reads `/*+ ... */` as a hint. Wherever one
    // stands, a string included, the text is refused: sqlparser does not hand either on as a comment.
    for (mark, what) in [
        ("/*!", "a comment that begins `/*!`, whose text MySQL runs as SQL"),
        ("/*+", "a comment that begins `/*+`, an optimizer hint"),
    ] {
        if src.contains(mark) {
            return Err(unsupported(what));
        }
    }
    // MySQL ends a `--` or `#` comment at a NUL as at the end of its line, and the statement with it.
    if src.contains('\0') {
        return Err(unsupported("a NUL character, where MySQL ends a comment and the statement"));
    }
    let lex = |unescape: bool| {
        Tokenizer::new(&MySqlDialect {}, src)
            .with_unescape(unescape)
            .tokenize_with_location()
            .map_err(|e| FrontendError::Parse(ParserError::from(e).to_string()))
    };
    // Twice: as the parser reads them, and with each string as it is written, which is where a
    // backslash still shows.
    let tokens = lex(true)?;
    let written = lex(false)?;
    if tokens.len() != written.len() {
        return Err(unsupported("internal: the text does not cut into the same tokens twice"));
    }
    // The token before this one, and the one before it that is not blank or a comment.
    let mut last: Option<&Token> = None;
    let mut before: Option<&Token> = None;
    for (i, (t, w)) in tokens.iter().zip(&written).enumerate() {
        let token = &t.token;
        match token {
            Token::Whitespace(Whitespace::Space | Whitespace::Newline | Whitespace::Tab) => {}
            // `--` begins a comment to MySQL before a blank or a control character, which it tells
            // byte by byte; to sqlparser before any character Unicode calls white space. A no-break
            // space is the second and not the first: after `--` MySQL reads it as the start of a
            // name, and the rest of the line as SQL.
            Token::Whitespace(Whitespace::SingleLineComment { prefix, comment }) => {
                let after = comment.chars().next();
                if prefix == "--" && !matches!(after, None | Some(' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C')) {
                    return Err(unsupported(
                        "`--` before a character that is a blank to the parser and not to MySQL, which reads \
                         the line as SQL",
                    ));
                }
            }
            // MySQL ends a comment at the first `*/`; whether one may hold a `/*` it does not say.
            Token::Whitespace(Whitespace::MultiLineComment(text)) => {
                if text.contains("/*") {
                    return Err(unsupported("a comment inside a comment"));
                }
            }
            Token::Word(word) => {
                if !matches!(word.quote_style, None | Some('`')) || !ordinary(&word.value) {
                    return Err(unsupported(format!(
                        "the name {token}: the MySQL dialect reads a name of ASCII letters, digits and `_` that \
                         does not begin with a digit"
                    )));
                }
                // MySQL reads `COUNT (` as a name and not a call (`IGNORE_SPACE` is off).
                let aggregate = word.quote_style.is_none()
                    && ["COUNT", "SUM", "MIN", "MAX"].iter().any(|a| word.value.eq_ignore_ascii_case(a));
                let blank = matches!(tokens.get(i + 1).map(|t| &t.token), Some(Token::Whitespace(_)));
                let call = tokens[i + 1..]
                    .iter()
                    .map(|t| &t.token)
                    .find(|t| !matches!(t, Token::Whitespace(_)))
                    .is_some_and(|t| *t == Token::LParen);
                if aggregate && blank && call {
                    return Err(unsupported(format!(
                        "{} followed by a blank and `(`: MySQL reads a call only where `(` follows the name \
                         directly",
                        word.value
                    )));
                }
            }
            Token::Number(text, long) => {
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                let plain = match text.split_once('.') {
                    None => digits(text),
                    Some((int, frac)) => (digits(int) && (frac.is_empty() || digits(frac))) || (int.is_empty() && digits(frac)),
                };
                if *long || !plain {
                    return Err(unsupported(format!(
                        "the number {text}: the MySQL dialect reads digits with at most one `.`"
                    )));
                }
                // A DECIMAL holds 65 digits, 30 of them after the point, and a literal within that is
                // the number it spells. A longer one is a value no column and no result of MySQL
                // holds: it keeps 81 digits of it while it computes, cuts the literal past that (two
                // of 82 digits that differ in the last are one number), and rounds it where it is
                // stored.
                let (int, frac) = text.split_once('.').unwrap_or((text.as_str(), ""));
                if int.len() + frac.len() > DECIMAL_DIGITS || frac.len() > DECIMAL_SCALE {
                    return Err(unsupported(format!(
                        "the number {text}: more digits than a DECIMAL of MySQL holds, \
                         {DECIMAL_DIGITS} and {DECIMAL_SCALE} of them after the point"
                    )));
                }
                // A whole number past a BIGINT's and below 2^64 is unsigned to MySQL, and it compares
                // an unsigned value with a signed one by their bits in places: in `IN` over a list
                // that is not all constants, in `CASE x WHEN`. From 2^64 on the number is a DECIMAL.
                let unsigned = frac.is_empty()
                    && !text.contains('.')
                    && int.trim_start_matches('0').parse::<u128>().is_ok_and(|n| (1 << 63..1 << 64).contains(&n));
                if unsigned {
                    return Err(unsupported(format!(
                        "the number {text}: past a BIGINT's and below 2^64 it is unsigned to MySQL, which compares \
                         it with a signed value by its bits in places"
                    )));
                }
            }
            Token::SingleQuotedString(_) | Token::DoubleQuotedString(_) => {
                let (Token::SingleQuotedString(text) | Token::DoubleQuotedString(text)) = &w.token else {
                    return Err(unsupported("internal: a string that is not one as written"));
                };
                if text.contains('\\') {
                    return Err(unsupported(
                        "a backslash in a string: MySQL reads it as an escape, and in a LIKE pattern twice",
                    ));
                }
                // After a name, a number, a string or `)`, a string is an alias to MySQL, or the
                // name before it is a character set (`_utf8mb4'x'`), or the two strings are one.
                let follows = match before {
                    None => true,
                    Some(Token::Word(word)) => {
                        word.quote_style.is_none()
                            && BEFORE_A_STRING.iter().any(|k| word.value.eq_ignore_ascii_case(k))
                    }
                    Some(
                        Token::LParen
                        | Token::Comma
                        | Token::SemiColon
                        | Token::Eq
                        | Token::Neq
                        | Token::Lt
                        | Token::Gt
                        | Token::LtEq
                        | Token::GtEq
                        | Token::Plus
                        | Token::Minus
                        | Token::Mul,
                    ) => true,
                    Some(_) => false,
                };
                if !follows {
                    return Err(unsupported(format!(
                        "the string {token} after {}: MySQL reads an alias there, or a character set before \
                         the string, or one string of two; an alias is read after `AS`",
                        before.map(ToString::to_string).unwrap_or_default()
                    )));
                }
            }
            // `--` begins a comment in MySQL only before a blank or a control character, and
            // sqlparser's rule may be another: two signs with nothing between them are refused.
            Token::Minus if last == Some(&Token::Minus) => {
                return Err(unsupported("`--` with nothing after it that makes it a comment to MySQL"));
            }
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
            | Token::Plus
            | Token::Minus
            | Token::Mul
            | Token::EOF => {}
            other => return Err(unsupported(format!("`{other}`: {}", not_read(other)))),
        }
        last = Some(token);
        if !matches!(token, Token::Whitespace(_)) {
            before = Some(token);
        }
    }
    Ok(tokens)
}

/// The keywords a string may follow: the ones an expression follows, `AS`, and the two that begin
/// a typed literal. `DEFAULT` and `COMMENT` are a column's, in `CREATE TABLE`.
/// The digits a DECIMAL of MySQL holds, and how many of them may stand after the point: the bounds
/// of a column's type, and of a literal that is read as the number it spells.
const DECIMAL_DIGITS: usize = 65;
const DECIMAL_SCALE: usize = 30;

const BEFORE_A_STRING: [&str; 20] = [
    "AND", "AS", "BETWEEN", "BY", "CASE", "COMMENT", "DATE", "DEFAULT", "DISTINCT", "ELSE", "HAVING", "LIKE", "NOT",
    "ON", "OR", "SELECT", "THEN", "TIMESTAMP", "WHEN", "WHERE",
];

/// Why a token the list does not hold is not read, for the ones MySQL gives a meaning of its own.
fn not_read(token: &Token) -> &'static str {
    match token {
        Token::Div => "MySQL divides two integers into a decimal, which the plan has no operator for",
        Token::Mod => "MySQL's remainder is not read",
        Token::StringConcat | Token::Pipe => "to MySQL `||` is OR, and `|` an operation on bits",
        Token::Overlap | Token::Ampersand => "to MySQL `&&` is AND, and `&` an operation on bits",
        Token::ExclamationMark => "MySQL's `!` binds tighter than NOT",
        Token::Spaceship => "MySQL's null-safe `<=>` is not read",
        Token::Placeholder(_) | Token::AtSign | Token::Assignment | Token::Colon => {
            "a parameter or a user variable is not read in the MySQL dialect"
        }
        Token::DoubleEq => "MySQL has no `==`",
        _ => "not a token the MySQL dialect reads",
    }
}

/// `CREATE TABLE` as the catalog reads it, in PostgreSQL's spelling: the table's name as written, its
/// columns in lower case under the types MySQL's stand for, and the keys MySQL enforces.
///
/// The statement is built from what is read, never edited: a clause that is not read cannot reach
/// the catalog. A foreign key and a `CHECK` are left out, which costs what a prover could have
/// made of them; an index that is not unique says nothing about the rows.
fn create_table(table: &CreateTable, tables: &mut BTreeSet<String>) -> Result<Statement> {
    let mut name = match table.name.0.as_slice() {
        [ObjectNamePart::Identifier(id)] => id.clone(),
        _ => return Err(unsupported(format!("CREATE TABLE {}: a table named with its database", table.name))),
    };
    table_name(&mut name)?;
    if !tables.insert(name.value.clone()) {
        return Err(unsupported(format!("CREATE TABLE {}: the table is created twice", name.value)));
    }
    let mut columns: Vec<(String, &'static str, String, bool)> = Vec::new();
    let mut keys: Vec<(bool, Vec<String>)> = Vec::new();
    for ColumnDef { name: column, data_type, options } in &table.columns {
        let mut column = column.clone();
        column_name(&mut column)?;
        if columns.iter().any(|(c, ..)| *c == column.value) {
            return Err(unsupported(format!("CREATE TABLE {}: two columns named {}", name.value, column.value)));
        }
        let (ty, modifier) = column_type(data_type)?;
        let mut not_null = false;
        for ColumnOptionDef { name: constraint, option } in options {
            if constraint.is_some() {
                return Err(unsupported("a named column constraint"));
            }
            match option {
                ColumnOption::Null | ColumnOption::Default(_) | ColumnOption::Comment(_) => {}
                ColumnOption::NotNull => not_null = true,
                ColumnOption::PrimaryKey(PrimaryKeyConstraint {
                    name: None,
                    index_name: None,
                    index_type: None,
                    columns: key,
                    include,
                    index_options,
                    characteristics: None,
                }) if key.is_empty() && include.is_empty() && index_options.is_empty() => {
                    not_null = true;
                    keys.push((true, vec![column.value.clone()]));
                }
                ColumnOption::Unique(UniqueConstraint {
                    name: None,
                    index_name: None,
                    index_type_display: KeyOrIndexDisplay::None | KeyOrIndexDisplay::Key,
                    index_type: None,
                    columns: key,
                    include,
                    index_options,
                    characteristics: None,
                    nulls_distinct: NullsDistinctOption::None,
                }) if key.is_empty() && include.is_empty() && index_options.is_empty() => {
                    keys.push((false, vec![column.value.clone()]));
                }
                other => {
                    return Err(unsupported(format!(
                        "the column option {other}: the MySQL dialect reads NULL, NOT NULL, DEFAULT, PRIMARY KEY \
                         and UNIQUE"
                    )))
                }
            }
        }
        columns.push((column.value, ty, modifier, not_null));
    }
    for constraint in &table.constraints {
        let (primary, key) = match constraint {
            TableConstraint::PrimaryKey(PrimaryKeyConstraint {
                name: _,
                index_name: _,
                index_type: None,
                columns: key,
                include,
                index_options,
                characteristics: None,
            }) if include.is_empty() && index_options.is_empty() => (true, key),
            TableConstraint::Unique(UniqueConstraint {
                name: _,
                index_name: _,
                index_type_display: _,
                index_type: None,
                columns: key,
                include,
                index_options,
                characteristics: None,
                nulls_distinct: NullsDistinctOption::None,
            }) if include.is_empty() && index_options.is_empty() => (false, key),
            TableConstraint::Index(_) | TableConstraint::ForeignKey(_) | TableConstraint::Check(_) => continue,
            other => return Err(unsupported(format!("the table constraint {other}"))),
        };
        let mut names = Vec::with_capacity(key.len());
        for IndexColumn { column, operator_class } in key {
            // A key over the first characters of a column, `(name(3))`, is not a key of the column.
            let OrderByExpr {
                expr: Expr::Identifier(id),
                options: OrderByOptions { sort: None | Some(OrderBySort::Asc), nulls_first: None },
                with_fill: None,
            } = column
            else {
                return Err(unsupported(format!("a key over {column}, which is not a column by its name")));
            };
            if operator_class.is_some() {
                return Err(unsupported("a key with an operator class"));
            }
            let mut id = id.clone();
            column_name(&mut id)?;
            let Some(declared) = columns.iter_mut().find(|(c, ..)| *c == id.value) else {
                return Err(unsupported(format!("a key over {}, which is not a column of {}", id.value, name.value)));
            };
            declared.3 |= primary;
            names.push(id.value);
        }
        keys.push((primary, names));
    }
    // One primary key, as MySQL has it: a second is an error there.
    if keys.iter().filter(|(primary, _)| *primary).count() > 1 {
        return Err(unsupported(format!("CREATE TABLE {}: two primary keys", name.value)));
    }
    let quoted = |n: &str| format!("\"{n}\"");
    let mut parts: Vec<String> = columns
        .iter()
        .map(|(c, ty, modifier, not_null)| {
            format!("{} {ty}{modifier}{}", quoted(c), if *not_null { " NOT NULL" } else { "" })
        })
        .collect();
    for (primary, key) in &keys {
        let key: Vec<String> = key.iter().map(|c| quoted(c)).collect();
        parts.push(format!("{} ({})", if *primary { "PRIMARY KEY" } else { "UNIQUE" }, key.join(", ")));
    }
    let text = format!("CREATE TABLE {} ({})", quoted(&name.value), parts.join(", "));
    let read = Parser::parse_sql(&PostgreSqlDialect {}, &text)
        .map_err(|e| unsupported(format!("internal: the table as read does not parse: {e}")))?;
    let [Statement::CreateTable(read)] = read.as_slice() else {
        return Err(unsupported("internal: the table as read is not one CREATE TABLE"));
    };
    // Whatever else the statement says: with the name, the columns and the constraints read above
    // put aside, it has to be the bare statement. An option of the table (an engine, a character
    // set, a collation), `IF NOT EXISTS`, `TEMPORARY`, `LIKE`, `AS SELECT` and the rest are not.
    let mut rest = table.clone();
    rest.name = read.name.clone();
    rest.columns = read.columns.clone();
    rest.constraints = read.constraints.clone();
    if rest != *read {
        return Err(unsupported(format!(
            "CREATE TABLE {}: the MySQL dialect reads a name, columns and keys, and this states something \
             more (a table option, IF NOT EXISTS, TEMPORARY, LIKE or AS SELECT)",
            name.value
        )));
    }
    Ok(Statement::CreateTable(read.clone()))
}

/// The PostgreSQL type a MySQL column type stands for, and its modifier.
///
/// The integer types are `INT` whatever their width: MySQL computes on them in 64 bits and fails
/// past that, as the plan's unbounded integers do past any bound. `DATETIME` is a `TIMESTAMP`, a
/// date and a time of day with no zone. `DECIMAL` keeps its precision and scale, MySQL's defaults
/// written out.
fn column_type(ty: &DataType) -> Result<(&'static str, String)> {
    Ok(match ty {
        DataType::TinyInt(_)
        | DataType::SmallInt(_)
        | DataType::MediumInt(_)
        | DataType::Int(_)
        | DataType::Integer(_)
        | DataType::BigInt(_) => ("INT", String::new()),
        DataType::Varchar(Some(CharacterLength::IntegerLength { length, unit: None })) => {
            ("VARCHAR", format!("({length})"))
        }
        DataType::Text => ("TEXT", String::new()),
        DataType::Date => ("DATE", String::new()),
        DataType::Datetime(None | Some(0..=6)) => ("TIMESTAMP", String::new()),
        DataType::Decimal(info) | DataType::Numeric(info) | DataType::Dec(info) => {
            let (precision, scale) = match *info {
                ExactNumberInfo::None => (10, 0),
                ExactNumberInfo::Precision(p) => (p, 0),
                ExactNumberInfo::PrecisionAndScale(p, s) => (p, s),
            };
            if !(1..=DECIMAL_DIGITS as _).contains(&precision)
                || !(0..=DECIMAL_SCALE as _).contains(&scale)
                || scale as u64 > precision
            {
                return Err(unsupported(format!("the column type {ty}: not a DECIMAL of MySQL")));
            }
            // For the plan check, which follows the digits a number may have ([`Digits`]).
            let declared = Digits { int: (precision - scale as u64) as u32, frac: scale as u32, least: scale as u32 };
            DECLARED.with(|d| d.set(d.get().either(declared)));
            ("NUMERIC", format!("({precision},{scale})"))
        }
        other => {
            return Err(unsupported(format!(
                "the column type {other}: the MySQL dialect reads the integer types, VARCHAR(n), TEXT, DATE, \
                 DATETIME and DECIMAL"
            )))
        }
    })
}

/// Check a name and hand it on in double quotes, which is how the lowering reads one exactly.
/// `as_string` admits the quotes of a string, which MySQL reads around a column alias.
fn name(id: &mut Ident, as_string: bool) -> Result<()> {
    match id.quote_style {
        // MySQL takes one after a `.` too (`t.order`); the dialect does not.
        None if reserved(&id.value) => {
            return Err(unsupported(format!(
                "{} as a name: it is a reserved word of MySQL 8.4, and the dialect reads one as a name only in \
                 backticks",
                id.value
            )))
        }
        None | Some('`') => {}
        Some('\'' | '"') if as_string => {}
        Some(q) => return Err(unsupported(format!("a name in {q} quotes"))),
    }
    if !ordinary(&id.value) {
        return Err(unsupported(format!(
            "the name {}: the MySQL dialect reads a name of ASCII letters, digits and `_` that does not begin \
             with a digit",
            id.value
        )));
    }
    if id.value.len() > NAME_LENGTH {
        return Err(unsupported(format!(
            "the name {}: longer than the {NAME_LENGTH} characters MySQL takes for a table or a column",
            id.value
        )));
    }
    id.quote_style = Some('"');
    Ok(())
}

/// The longest name MySQL takes for a table or a column. An alias of a column may be longer there,
/// and is not read past this either.
const NAME_LENGTH: usize = 64;

/// A table's name, an alias of one, or a `WITH` name: kept as written.
fn table_name(id: &mut Ident) -> Result<()> {
    name(id, false)
}

/// A column's name: MySQL matches it in any case, so it is folded.
fn column_name(id: &mut Ident) -> Result<()> {
    name(id, false)?;
    id.value.make_ascii_lowercase();
    Ok(())
}

/// A name that stands for nothing a statement can write: [`ordinary`] refuses it everywhere.
const NO_NAME: &str = "?column?";

/// Whether `text` is a date as MySQL and PostgreSQL both write it back: `YYYY-MM-DD`, of a day
/// there is, from the year 1000 on.
fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let number = |s: &str| s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
    let (Some(y), Some(m), Some(d)) = (number(&text[..4]), number(&text[5..7]), number(&text[8..])) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    y >= 1000 && (1..=days).contains(&d)
}

/// Whether `text` is a date and a time of day as both write it back: `YYYY-MM-DD HH:MM:SS`, with up
/// to six digits of a second's fraction.
fn is_datetime(text: &str) -> bool {
    let Some((date, time)) = text.split_once(' ') else { return false };
    let (clock, fraction) = time.split_once('.').map_or((time, None), |(c, f)| (c, Some(f)));
    let b = clock.as_bytes();
    if !is_date(date) || b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return false;
    }
    let below = |s: &str, limit: u32| {
        s.bytes().all(|c| c.is_ascii_digit()) && s.parse::<u32>().is_ok_and(|n| n < limit)
    };
    below(&clock[..2], 24)
        && below(&clock[3..5], 60)
        && below(&clock[6..], 60)
        && fraction.is_none_or(|f| (1..=6).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()))
}

/// The walk that admits a query and rewrites it. `tables` are the tables created so far.
struct Admit<'a> {
    tables: &'a BTreeSet<String>,
}

impl Admit<'_> {
    fn query(&self, q: &mut Query) -> Result<()> {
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
        if !locks.is_empty() {
            return Err(unsupported("a locking clause (FOR UPDATE, FOR SHARE)"));
        }
        if !pipe_operators.is_empty() {
            return Err(unsupported("a pipe operator"));
        }
        if let Some(with) = with {
            self.with(with)?;
        }
        self.body(body)?;
        // The aliases MySQL may read a name of this query's clauses as; see the module docs.
        let aliases = match body.as_ref() {
            SetExpr::Select(s) => aliases(s),
            _ => BTreeSet::new(),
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
                // MySQL has no `NULLS FIRST`, and sorts a NULL below every value: first in an
                // ascending order and last in a descending one. Written out, so that the lowering
                // does not read PostgreSQL's default, which is the other way round.
                let descending = match sort {
                    None | Some(OrderBySort::Asc) => false,
                    Some(OrderBySort::Desc) => true,
                    Some(OrderBySort::Using(_)) => return Err(unsupported("ORDER BY ... USING")),
                };
                if nulls_first.is_some() {
                    return Err(unsupported("NULLS FIRST or NULLS LAST, which MySQL does not have"));
                }
                *nulls_first = Some(!descending);
                self.expr(expr)?;
                refuse_alias(expr, &aliases, "ORDER BY", true)?;
            }
        }
        match limit_clause {
            None => {}
            Some(LimitClause::LimitOffset { limit: Some(limit), offset, limit_by }) if limit_by.is_empty() => {
                let count = |e: &Expr| matches!(e, Expr::Value(v) if matches!(&v.value, SqlValue::Number(n, false) if n.bytes().all(|b| b.is_ascii_digit())));
                let plain = match offset {
                    None => true,
                    Some(Offset { value, rows: OffsetRows::None }) => count(value),
                    Some(_) => false,
                };
                if !count(limit) || !plain {
                    return Err(unsupported("LIMIT or OFFSET of anything but a whole number"));
                }
            }
            Some(LimitClause::OffsetCommaLimit { .. }) => {
                return Err(unsupported("LIMIT with two numbers (`LIMIT offset, count`): write LIMIT count OFFSET offset"))
            }
            Some(_) => return Err(unsupported("OFFSET without LIMIT, or LIMIT ... BY")),
        }
        Ok(())
    }

    fn with(&self, with: &mut With) -> Result<()> {
        let With { with_token: _, recursive, cte_tables } = with;
        if *recursive {
            return Err(unsupported("WITH RECURSIVE"));
        }
        let mut names: Vec<String> = Vec::new();
        for Cte { alias, query, from, materialized, closing_paren_token: _ } in cte_tables {
            if from.is_some() || materialized.is_some() {
                return Err(unsupported("a WITH query with FROM or MATERIALIZED"));
            }
            self.table_alias(alias)?;
            // On the reference server a name of a WITH query is matched as a table's is, exactly.
            // Whether that holds between two names that differ in case only is not relied on.
            let name = &alias.name.value;
            let near = |other: &String| other != name && other.eq_ignore_ascii_case(name);
            if self.tables.iter().any(near) || names.iter().any(near) {
                return Err(unsupported(format!(
                    "the WITH query {name}, whose name is another table's or WITH query's in another case"
                )));
            }
            names.push(name.clone());
            self.query(query)?;
        }
        Ok(())
    }

    /// An alias of a table, a derived table or a `WITH` query: a name, and no list of columns.
    fn table_alias(&self, alias: &mut TableAlias) -> Result<()> {
        let TableAlias { explicit: _, name, columns, at } = alias;
        if !columns.is_empty() || at.is_some() {
            return Err(unsupported(format!("the alias {name} with a list of column names")));
        }
        table_name(name)
    }

    fn body(&self, body: &mut SetExpr) -> Result<()> {
        match body {
            SetExpr::Select(s) => self.select(s),
            SetExpr::Query(q) => self.query(q),
            SetExpr::SetOperation { left, op, set_quantifier, right } => {
                if !matches!(op, SetOperator::Union | SetOperator::Intersect | SetOperator::Except) {
                    return Err(unsupported(format!("the set operation {op}")));
                }
                if !matches!(set_quantifier, SetQuantifier::None | SetQuantifier::All | SetQuantifier::Distinct) {
                    return Err(unsupported(format!("{op} {set_quantifier}")));
                }
                self.body(left)?;
                self.body(right)
            }
            SetExpr::Values(_) => Err(unsupported("VALUES as a query")),
            SetExpr::Table(_) => Err(unsupported("TABLE as a query")),
            _ => Err(unsupported("a statement that changes data, as a query")),
        }
    }

    fn select(&self, s: &mut Select) -> Result<()> {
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
        if !optimizer_hints.is_empty() || select_modifiers.is_some() {
            return Err(unsupported("a hint or a modifier after SELECT (HIGH_PRIORITY, SQL_CALC_FOUND_ROWS, ...)"));
        }
        if !matches!(distinct, None | Some(Distinct::Distinct | Distinct::All)) {
            return Err(unsupported("DISTINCT ON"));
        }
        if into.is_some() {
            return Err(unsupported("SELECT ... INTO"));
        }
        if !named_window.is_empty() {
            return Err(unsupported("a WINDOW clause"));
        }
        if top.is_some()
            || *top_before_distinct
            || exclude.is_some()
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
            return Err(unsupported("a clause of another dialect in SELECT (TOP, QUALIFY, a FROM-first query, ...)"));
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
                    | JoinOperator::LeftOuter(JoinConstraint::On(on))
                    | JoinOperator::Right(JoinConstraint::On(on))
                    | JoinOperator::RightOuter(JoinConstraint::On(on)) => self.expr(on)?,
                    JoinOperator::CrossJoin(JoinConstraint::None) => {}
                    JoinOperator::Join(JoinConstraint::None) | JoinOperator::Inner(JoinConstraint::None) => {
                        return Err(unsupported("JOIN without ON: write CROSS JOIN"))
                    }
                    // To MySQL `FULL` there is the alias of the table before it.
                    JoinOperator::FullOuter(_) => {
                        return Err(unsupported("FULL JOIN, which MySQL does not have: it reads FULL as an alias"))
                    }
                    JoinOperator::StraightJoin(_) => return Err(unsupported("STRAIGHT_JOIN")),
                    _ => {
                        return Err(unsupported(
                            "a join that is not [INNER] JOIN ... ON, LEFT or RIGHT [OUTER] JOIN ... ON, or CROSS \
                             JOIN (NATURAL and USING are not read)",
                        ))
                    }
                }
            }
        }
        for item in projection.iter_mut() {
            self.item(item)?;
        }
        if let Some(e) = selection {
            self.expr(e)?;
        }
        let aliases = aliases_of(projection);
        // A subquery in the select list sees the aliases of that list, before a column of a query
        // further out: in `SELECT u.b AS x, (SELECT COUNT(*) FROM v WHERE v.c = x)` the `x` is
        // `u.b` to MySQL. The lowering looks no alias up from in there.
        let items = || {
            projection.iter().filter_map(|item| match item {
                SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
                _ => None,
            })
        };
        for e in items() {
            let mut found = ControlFlow::Continue(());
            shallow(e, &mut |_| {}, &mut |q| {
                if found.is_continue() {
                    found = named_in(q, &aliases);
                }
            });
            if let ControlFlow::Break(alias) = found {
                return Err(unsupported(format!(
                    "the select alias {alias} named in a subquery of its select list: MySQL reads the alias there, \
                     where PostgreSQL reads a column"
                )));
            }
        }
        let grouped = match group_by {
            GroupByExpr::Expressions(keys, modifiers) if modifiers.is_empty() => {
                for key in keys.iter_mut() {
                    self.expr(key)?;
                    refuse_alias(key, &aliases, "GROUP BY", true)?;
                }
                !keys.is_empty()
            }
            _ => return Err(unsupported("GROUP BY ALL, or GROUP BY with a modifier (WITH ROLLUP)")),
        };
        if let Some(e) = having {
            self.expr(e)?;
            refuse_alias(e, &aliases, "HAVING", false)?;
            // Without `GROUP BY` and without an aggregate of its own, the query is not a grouped
            // one to MySQL: `HAVING` then filters its rows, one by one. To PostgreSQL, and in the
            // plan, `HAVING` alone makes one group of them. An aggregate inside a subquery does
            // not count here, though to MySQL one over a column of this query does.
            if !grouped && !items().chain([&*e]).any(aggregates) {
                return Err(unsupported(
                    "HAVING in a query with no GROUP BY and no aggregate of its own: MySQL filters the rows with \
                     it, where the plan makes one group of them",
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
                table_name(id)?;
                alias.as_mut().map_or(Ok(()), |a| self.table_alias(a))
            }
            TableFactor::Table { name, .. } => Err(unsupported(format!(
                "the table {name} with a hint, a partition, an index directive or arguments"
            ))),
            TableFactor::Derived { lateral: false, subquery, alias: Some(alias), sample: None } => {
                self.table_alias(alias)?;
                self.query(subquery)
            }
            TableFactor::Derived { lateral: true, .. } => Err(unsupported("LATERAL")),
            TableFactor::Derived { .. } => Err(unsupported("a derived table without an alias")),
            TableFactor::NestedJoin { .. } => Err(unsupported("a join in parentheses")),
            _ => Err(unsupported("a FROM item that is not a table or a derived table")),
        }
    }

    fn item(&self, item: &mut SelectItem) -> Result<()> {
        match item {
            SelectItem::UnnamedExpr(e) => {
                self.expr(e)?;
                // MySQL names an item with no alias after its text, less the parentheses around it:
                // `(c)` is `c`, `'x'` is `x`, `NULL` is `NULL`, `c + 1` is `c + 1`, `MAX(c)` is
                // `MAX(c)`. A name elsewhere in the query, in `ORDER BY`, in `HAVING`, in the query
                // around a derived table, then means that item to MySQL where it can spell it. The
                // lowering names the item as PostgreSQL does, `max` for the call and nothing for
                // most of the rest, so the same name may be another thing there, a column of that
                // name or nothing at all. Three cases keep the two apart:
                //  * a column is named after itself by both, once the parentheses are gone;
                //  * a string, `NULL`, `TRUE` and `FALSE` are named by MySQL with a word a query can
                //    write (`x`, `` `null` ``): refused, an alias settles it;
                //  * the text of anything else holds a sign, a blank, a parenthesis or a leading
                //    digit, which no name the dialect reads has ([`ordinary`]). It gets [`NO_NAME`],
                //    which nothing can spell either, so no reference resolves to it in the plan.
                let mut inner = &*e;
                while let Expr::Nested(x) = inner {
                    inner = x;
                }
                match inner {
                    Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
                        while let Expr::Nested(x) = e {
                            *e = std::mem::replace(&mut **x, Expr::Value(SqlValue::Null.into()));
                        }
                    }
                    Expr::Value(v)
                        if matches!(v.value, SqlValue::SingleQuotedString(_) | SqlValue::Null | SqlValue::Boolean(_)) =>
                    {
                        return Err(unsupported(format!(
                            "the select item {inner} without an alias: MySQL names it after its text, a name the \
                             rest of the query can then mean; give it an alias"
                        )))
                    }
                    _ => {
                        let expr = std::mem::replace(e, Expr::Value(SqlValue::Null.into()));
                        *item = SelectItem::ExprWithAlias { expr, alias: Ident::with_quote('"', NO_NAME) };
                    }
                }
                Ok(())
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                self.expr(expr)?;
                name(alias, true)?;
                alias.value.make_ascii_lowercase();
                Ok(())
            }
            SelectItem::ExprWithAliases { .. } => Err(unsupported("a select item with several aliases")),
            SelectItem::Wildcard(options) => plain_wildcard(options),
            SelectItem::QualifiedWildcard(kind, options) => {
                plain_wildcard(options)?;
                let SelectItemQualifiedWildcardKind::ObjectName(ObjectName(parts)) = kind else {
                    return Err(unsupported("`.*` after an expression"));
                };
                let [ObjectNamePart::Identifier(id)] = parts.as_mut_slice() else {
                    return Err(unsupported("`.*` after a table named with its database"));
                };
                table_name(id)
            }
        }
    }

    fn expr(&self, e: &mut Expr) -> Result<()> {
        match e {
            Expr::Identifier(id) => column_name(id),
            Expr::CompoundIdentifier(parts) => match parts.as_mut_slice() {
                [table, column] => {
                    table_name(table)?;
                    column_name(column)
                }
                _ => Err(unsupported("a column named with its database")),
            },
            Expr::Value(v) => {
                match &mut v.value {
                    SqlValue::Number(_, false) | SqlValue::SingleQuotedString(_) | SqlValue::Null | SqlValue::Boolean(_) => {}
                    // A string to MySQL, where PostgreSQL reads a name.
                    SqlValue::DoubleQuotedString(text) => v.value = SqlValue::SingleQuotedString(std::mem::take(text)),
                    other => return Err(unsupported(format!("the literal {other}"))),
                }
                Ok(())
            }
            Expr::Nested(x) => self.expr(x),
            Expr::UnaryOp { op: UnaryOperator::Minus | UnaryOperator::Not, expr } => self.expr(expr),
            // MySQL drops a `+` before a value and reads what follows as if it stood alone: `+2` in
            // `ORDER BY` is the second select item, and the select item `+c` is named `c`. The
            // lowering keeps the sign, so `+2` is the number there and `+c` has no name.
            Expr::UnaryOp { op: UnaryOperator::Plus, .. } => Err(unsupported(
                "a `+` before a value: MySQL drops it, so that `ORDER BY +2` is the second select item and the \
                 select item `+c` is named c",
            )),
            Expr::UnaryOp { op, .. } => Err(unsupported(format!("the operator {op}"))),
            Expr::BinaryOp { left, op, right } => {
                use BinaryOperator::*;
                if !matches!(op, And | Or | Eq | NotEq | Lt | LtEq | Gt | GtEq | Plus | Minus | Multiply) {
                    return Err(unsupported(match op {
                        Divide | MyIntegerDivide | Modulo => format!(
                            "the operator {op}: MySQL's division and remainder are not read (`/` of two integers \
                             is a decimal there)"
                        ),
                        _ => format!("the operator {op}"),
                    }));
                }
                self.expr(left)?;
                self.expr(right)
            }
            Expr::IsNull(x)
            | Expr::IsNotNull(x)
            | Expr::IsTrue(x)
            | Expr::IsNotTrue(x)
            | Expr::IsFalse(x)
            | Expr::IsNotFalse(x) => self.expr(x),
            Expr::Between { expr, negated: _, low, high } => {
                self.expr(expr)?;
                self.expr(low)?;
                self.expr(high)
            }
            Expr::In { expr, target: InTarget::List(list), negated: _, global: false } if !list.is_empty() => {
                self.expr(expr)?;
                list.iter_mut().try_for_each(|x| self.expr(x))
            }
            Expr::In { expr, target: InTarget::Subquery(q), negated: _, global: false } => {
                self.expr(expr)?;
                // MySQL does not run it ("LIMIT & IN/ALL/ANY/SOME subquery"); a derived table inside
                // the subquery may have one.
                if limited(q) {
                    return Err(unsupported("LIMIT in the subquery of IN, which MySQL does not run"));
                }
                self.query(q)
            }
            Expr::Exists { subquery, negated: _ } => self.query(subquery),
            Expr::Subquery(q) => self.query(q),
            Expr::Case { case_token: _, end_token: _, operand, conditions, else_result } => {
                if let Some(x) = operand {
                    self.expr(x)?;
                }
                for CaseWhen { condition, result } in conditions {
                    self.expr(condition)?;
                    self.expr(result)?;
                }
                else_result.as_mut().map_or(Ok(()), |x| self.expr(x))
            }
            Expr::Like { negated: _, any: false, expr, pattern, escape_char: None } => {
                self.expr(expr)?;
                self.expr(pattern)
            }
            Expr::Like { .. } => Err(unsupported("LIKE with ESCAPE or ANY")),
            Expr::Function(f) => self.call(f),
            // A date or a date and time written as both dialects write it back. Any other text
            // MySQL may still read, by rules of its own.
            Expr::TypedString(TypedString { data_type, value, uses_odbc_syntax: false }) => {
                let admitted = match (&*data_type, &value.value) {
                    (DataType::Date, SqlValue::SingleQuotedString(text)) => is_date(text),
                    (DataType::Timestamp(None, TimezoneInfo::None), SqlValue::SingleQuotedString(text)) => {
                        is_datetime(text)
                    }
                    _ => false,
                };
                if admitted {
                    Ok(())
                } else {
                    Err(unsupported(format!(
                        "the literal {e}: the MySQL dialect reads DATE 'YYYY-MM-DD' and TIMESTAMP 'YYYY-MM-DD \
                         HH:MM:SS', of a day there is"
                    )))
                }
            }
            Expr::Tuple(_) => Err(unsupported("a row of several values")),
            Expr::Cast { .. } | Expr::Convert { .. } => Err(unsupported("CAST or CONVERT")),
            Expr::Interval(_) => Err(unsupported("INTERVAL")),
            other => Err(unsupported(format!("the expression {other}: not a form the MySQL dialect reads"))),
        }
    }

    /// A call: one of the four aggregates, over one argument or `*`, or `COALESCE`. MySQL has its
    /// own function for most other names, and reads none of them here.
    fn call(&self, f: &mut Function) -> Result<()> {
        let Function { name, uses_odbc_syntax, parameters, args, within_group, filter, null_treatment, over } = f;
        let function = match name.0.as_slice() {
            [ObjectNamePart::Identifier(id)] if id.quote_style.is_none() => id.value.to_ascii_uppercase(),
            _ => return Err(unsupported(format!("the function {name}"))),
        };
        if over.is_some() {
            return Err(unsupported(format!("the window function {function} ... OVER")));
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
        let distinct = matches!(duplicate_treatment, Some(DuplicateTreatment::Distinct));
        let star = matches!(args.as_slice(), [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)]);
        let admitted = match function.as_str() {
            "COUNT" => (star && duplicate_treatment.is_none()) || (!star && args.len() == 1),
            "SUM" | "MIN" | "MAX" => !star && args.len() == 1,
            "COALESCE" => !star && !args.is_empty() && duplicate_treatment.is_none(),
            _ => {
                return Err(unsupported(format!(
                    "the function {function}: the MySQL dialect reads COUNT, SUM, MIN, MAX and COALESCE"
                )))
            }
        };
        if !admitted {
            return Err(unsupported(format!(
                "{function} over {} argument(s){}",
                args.len(),
                if distinct { " with DISTINCT" } else { "" }
            )));
        }
        for arg in args {
            match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => self.expr(x)?,
                FunctionArg::Unnamed(FunctionArgExpr::Wildcard) if star => {}
                _ => return Err(unsupported(format!("{function} over a named argument or `t.*`"))),
            }
        }
        Ok(())
    }
}

/// `*` with nothing after it.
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

/// Whether `q` has a `LIMIT` of its own: on the query, or on a query that is its whole body or a
/// side of its set operation.
fn limited(q: &Query) -> bool {
    fn body(b: &SetExpr) -> bool {
        match b {
            SetExpr::Query(q) => limited(q),
            SetExpr::SetOperation { left, right, .. } => body(left) || body(right),
            _ => false,
        }
    }
    q.limit_clause.is_some() || q.fetch.is_some() || body(&q.body)
}

/// Walk `e`, an expression [`Admit::expr`] admitted, as far as its own query goes: `each` is given
/// every expression in it that is not inside a subquery, and `subquery` every subquery, unopened.
fn shallow<'a>(e: &'a Expr, each: &mut dyn FnMut(&'a Expr), subquery: &mut dyn FnMut(&'a Query)) {
    each(e);
    let mut go = |x: &'a Expr| shallow(x, each, subquery);
    match e {
        Expr::Nested(x)
        | Expr::UnaryOp { expr: x, .. }
        | Expr::IsNull(x)
        | Expr::IsNotNull(x)
        | Expr::IsTrue(x)
        | Expr::IsNotTrue(x)
        | Expr::IsFalse(x)
        | Expr::IsNotFalse(x) => go(x),
        Expr::BinaryOp { left, right, .. } => {
            go(left);
            go(right);
        }
        Expr::Between { expr, low, high, .. } => {
            go(expr);
            go(low);
            go(high);
        }
        Expr::Like { expr, pattern, .. } => {
            go(expr);
            go(pattern);
        }
        Expr::In { expr, target, .. } => {
            go(expr);
            match target {
                InTarget::List(list) => list.iter().for_each(go),
                InTarget::Subquery(q) => subquery(q),
                _ => {}
            }
        }
        Expr::Exists { subquery: q, .. } | Expr::Subquery(q) => subquery(q),
        Expr::Case { operand, conditions, else_result, .. } => {
            operand.iter().for_each(|x| go(x));
            for CaseWhen { condition, result } in conditions {
                go(condition);
                go(result);
            }
            else_result.iter().for_each(|x| go(x));
        }
        Expr::Function(Function { args: FunctionArguments::List(FunctionArgumentList { args, .. }), .. }) => {
            for arg in args {
                if let FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) = arg {
                    go(x);
                }
            }
        }
        _ => {}
    }
}

/// Whether `e` holds a call of an aggregate that is this query's own: one of the four the dialect
/// reads, and not inside a subquery.
fn aggregates(e: &Expr) -> bool {
    let mut found = false;
    shallow(
        e,
        &mut |x| {
            if let Expr::Function(Function { name: ObjectName(parts), .. }) = x {
                if let [ObjectNamePart::Identifier(id)] = parts.as_slice() {
                    found |= ["COUNT", "SUM", "MIN", "MAX"].iter().any(|a| id.value.eq_ignore_ascii_case(a));
                }
            }
        },
        &mut |_| {},
    );
    found
}

/// The first of `aliases` that `q` names without a qualifier, anywhere in it.
fn named_in(q: &Query, aliases: &BTreeSet<String>) -> ControlFlow<String> {
    if aliases.is_empty() {
        return ControlFlow::Continue(());
    }
    visit_expressions(q, |x| match x {
        Expr::Identifier(id) if aliases.contains(&id.value) => ControlFlow::Break(id.value.clone()),
        _ => ControlFlow::Continue(()),
    })
}

/// The aliases a select gives to anything but the column of that name, as [`Admit`] left them: in
/// lower case.
fn aliases(s: &Select) -> BTreeSet<String> {
    aliases_of(&s.projection)
}

fn aliases_of(projection: &[SelectItem]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for item in projection {
        let SelectItem::ExprWithAlias { expr, alias } = item else { continue };
        let mut inner = expr;
        while let Expr::Nested(x) = inner {
            inner = x;
        }
        let itself = match inner {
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

/// Refuse `e`, a key or a condition of `clause`, where it names one of `aliases` without a
/// qualifier.
///
/// MySQL looks such a name up among the select items as well as among the columns of `FROM`, in an
/// order of its own for each of `GROUP BY`, `HAVING` and `ORDER BY` (in `HAVING` a select item comes
/// before a column that is not grouped), wherever in the expression the name stands. PostgreSQL
/// reads an alias only where the name is the whole key of `GROUP BY` or
/// `ORDER BY`, and there in MySQL's order; that case is `whole`, and it is left to the lowering.
/// Everywhere else the two may read the name as two things, the alias and a column of this query
/// or of an enclosing one. A subquery inside `e` is looked through as well: the name may be the
/// alias from in there too.
fn refuse_alias(e: &Expr, aliases: &BTreeSet<String>, clause: &str, whole: bool) -> Result<()> {
    if aliases.is_empty() || (whole && matches!(e, Expr::Identifier(_))) {
        return Ok(());
    }
    let found = visit_expressions(e, |x| match x {
        Expr::Identifier(id) if aliases.contains(&id.value) => ControlFlow::Break(id.value.clone()),
        _ => ControlFlow::Continue(()),
    });
    match found {
        ControlFlow::Break(alias) => Err(unsupported(format!(
            "the select alias {alias} named in {clause}: MySQL may read the alias where PostgreSQL reads a \
             column"
        ))),
        ControlFlow::Continue(()) => Ok(()),
    }
}

/// The kinds of value a plan of this dialect holds. Two values meet, in a comparison, in the
/// branches of a `CASE` or in the columns of a set operation, only within one kind: across two,
/// MySQL converts one of them by rules the plan does not state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// An integer or a `DECIMAL`, both exact.
    Number,
    Text,
    Date,
    DateTime,
}

impl Kind {
    fn of(ty: Type) -> Option<Kind> {
        match ty {
            Type::Integer | Type::Real => Some(Kind::Number),
            Type::Varchar => Some(Kind::Text),
            Type::Date => Some(Kind::Date),
            Type::Timestamp => Some(Kind::DateTime),
            Type::Boolean | Type::Varbinary | Type::Time | Type::Interval => None,
        }
    }
}

/// How many digits a number may have, before the point and after it.
///
/// MySQL computes on a `DECIMAL` exactly while the result is one a `DECIMAL` holds
/// ([`DECIMAL_DIGITS`], [`DECIMAL_SCALE`]). Past that it keeps what fits: `a + b` over a
/// `DECIMAL(65,0)` and a `DECIMAL(65,30)` loses the digits after the point, and the column a set
/// operation makes of the two cuts the digits before it. The plan's numbers are exact, so an
/// operation whose result may need more is refused. The count is an upper bound: of a column, the
/// widest `DECIMAL` the pair declares; of a sum or a difference, one digit more than its operands;
/// of `SUM`, 22 more, which is what MySQL gives it.
///
/// Only a value the plan types `REAL` is followed. MySQL computes on integers in 64 bits and fails
/// past that, a `SUM` of them is a `DECIMAL` far wider than a sum of 64-bit values gets, and
/// neither has a digit after the point to lose: where one meets a decimal it counts as
/// [`Digits::WHOLE`].
///
/// # The scale
///
/// MySQL compares two numbers exactly where it compares the two values. Where it joins on the
/// comparison, or looks one of them up among the rows of a subquery, it compares them at one type,
/// of the larger precision and the larger scale of the two, and cuts a value that type does not
/// hold: an `INT` joined with a `DECIMAL(10,2)` finds `123456789 = 99999999.99`. Which of the two
/// it does is its optimizer's choice. Two numbers of one scale are held by the type whatever their
/// precisions, so beside the upper bound `frac` of the digits after the point there is a lower
/// one, `least`: the scale is known where the two are one number ([`Digits::scale`]), and a
/// comparison of two numbers that are not constants is read only between two of one known scale.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Digits {
    int: u32,
    frac: u32,
    /// The fewest digits after the point the number may be declared with; `frac` is the most.
    least: u32,
}

impl Digits {
    /// The digits of a whole number: a `BIGINT`'s, and one to spare.
    const WHOLE: Digits = Digits { int: 20, frac: 0, least: 0 };

    /// No decimal at all: what [`Digits::either`] of nothing is.
    const NONE: Digits = Digits { int: 0, frac: 0, least: u32::MAX };

    /// The digits of a value that is one of two: a column among the columns in sight.
    fn either(self, other: Digits) -> Digits {
        Digits { int: self.int.max(other.int), frac: self.frac.max(other.frac), least: self.least.min(other.least) }
    }

    /// The digits of the value MySQL makes of two: a sum before its carry, a `CASE` of two
    /// results. Its scale is the larger of the two scales.
    fn of_both(self, other: Digits) -> Digits {
        Digits { int: self.int.max(other.int), frac: self.frac.max(other.frac), least: self.least.max(other.least) }
    }

    /// The scale, where it is known.
    fn scale(self) -> Option<u32> {
        (self.least == self.frac).then_some(self.frac)
    }

    /// Whether a `DECIMAL` holds every number of these digits.
    fn fits(self) -> bool {
        self.int + self.frac <= DECIMAL_DIGITS as u32 && self.frac <= DECIMAL_SCALE as u32
    }

    /// The digits of a literal as it is written. Text that is not digits around one point counts
    /// as more than any `DECIMAL` holds.
    fn of(text: &str) -> Digits {
        let text = text.strip_prefix('-').unwrap_or(text);
        let (int, frac) = text.split_once('.').unwrap_or((text, ""));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if !digits(int) || !digits(frac) || (int.is_empty() && frac.is_empty()) {
            return Digits { int: 4 * DECIMAL_DIGITS as u32, frac: 0, least: 0 };
        }
        let frac = frac.len() as u32;
        Digits { int: int.trim_start_matches('0').len().max(1) as u32, frac, least: frac }
    }
}

thread_local! {
    /// The digits of the `DECIMAL` columns of the pair [`read`] last read on this thread, taken
    /// together, for [`check_plan`]: the plan says `REAL` of every one of them.
    static DECLARED: Cell<Digits> = const { Cell::new(Digits::NONE) };
}

/// What the columns an expression can name may hold: the digits of the widest decimal among them
/// (the columns the plan types `REAL`), and whether one of them is a `DATE` or a `DATETIME`
/// declared `NOT NULL`.
///
/// The plan names a column by its position, in its source or in a query further out, and this
/// check does not follow positions. It takes every decimal in sight to be the widest one, of a
/// scale that is known only where all of them have one, and every date in sight to be of a
/// `NOT NULL` column if one is. That refuses more than it must, and never less.
#[derive(Clone, Copy, Debug)]
struct Sight {
    digits: Digits,
    zero_date: bool,
}

impl Sight {
    /// No column at all.
    const NONE: Sight = Sight { digits: Digits::NONE, zero_date: false };

    fn with(self, other: Sight) -> Sight {
        Sight { digits: self.digits.either(other.digits), zero_date: self.zero_date || other.zero_date }
    }
}

/// A value as the check follows it: its kind, the digits it may have where it is a number, and
/// where it is a date, whether it may be the zero date of a column declared `NOT NULL`.
#[derive(Clone, Copy, Debug)]
struct Read {
    kind: Kind,
    digits: Digits,
    zero_date: bool,
}

impl Read {
    const WHOLE: Read = Read { kind: Kind::Number, digits: Digits::WHOLE, zero_date: false };

    fn of(kind: Kind) -> Read {
        Read { kind, digits: Digits::default(), zero_date: false }
    }

    /// What a column of type `ty` that holds this value adds to the columns in sight.
    fn seen(self, ty: Type) -> Sight {
        let digits = if ty == Type::Real { self.digits } else { Digits::NONE };
        Sight { digits, zero_date: self.zero_date }
    }

    /// The value one of `self` and `other`, of one kind, may be: a branch of a `CASE`, an
    /// argument of `COALESCE`.
    fn or(self, other: Read) -> Read {
        Read { kind: self.kind, digits: self.digits.of_both(other.digits), zero_date: self.zero_date || other.zero_date }
    }
}

/// Admit the plan `input`, lowered from a pair [`read`] admitted, and mark it as MySQL's.
///
/// The second list of the module docs. It reads the plan as the provers do ([`crate::ir`]) and
/// follows each expression by what it is: a value, of one [`Kind`], or a condition. A condition is
/// a comparison, a null test, `LIKE`, `EXISTS`, `IN`, or `AND`, `OR` and `NOT` over conditions, and
/// stands only where one is read: in a filter, in a join, in the `WHEN` of a `CASE`. MySQL has no
/// such thing: there a comparison is the integer 1 or 0 and any number is a condition. The two
/// readings agree while a condition is only ever read as one, so a condition used as a value, and
/// a value used as a condition, are refused.
///
/// Beside its kind, a value is followed by what the plan does not state and MySQL acts on: the
/// digits a number may have and its scale ([`Digits`]), and whether a date may be the zero date of
/// a column declared `NOT NULL` ([`Sight`]).
pub(crate) fn check_plan(input: &mut Value) -> Result<()> {
    let plan = ir::Input::parse(input)
        .map_err(|e| unsupported(format!("internal: the plan does not read back: {e}")))?;
    let check = Plan { schemas: &plan.schemas, declared: DECLARED.with(Cell::get) };
    for q in &plan.queries {
        check.relation(q, Sight::NONE)?;
        check.kinds(q)?;
    }
    input["dialect"] = json!(crate::Dialect::MySql.name());
    Ok(())
}

struct Plan<'a> {
    schemas: &'a [ir::Schema],
    /// The digits of the `DECIMAL` columns the pair declares, taken together: of the widest, at
    /// a scale that is known where they all have one.
    declared: Digits,
}

fn refuse<T>(what: impl std::fmt::Display) -> Result<T> {
    Err(unsupported(format!("in the MySQL dialect, {what}")))
}

const AS_VALUE: &str = "a condition read as a value: to MySQL it is the integer 1 or 0";
const AS_CONDITION: &str = "a value read as a condition: to MySQL a number is one, true where it is not 0";
const TOO_WIDE: &str = "of more digits together than a DECIMAL holds: MySQL drops digits of the result";
const ACROSS_SCALES: &str = "two numbers that are not known to be of one scale (an integer and a DECIMAL(10,2), say), \
                             neither of them a constant: where MySQL joins on it or looks one up among the rows of a \
                             subquery, it compares them at one DECIMAL type and cuts the value that type does not hold";

/// Whether MySQL holds two numbers of these digits at one type without cutting either: both are
/// of one scale, and that scale is known.
fn one_scale(a: Digits, b: Digits) -> bool {
    matches!((a.scale(), b.scale()), (Some(x), Some(y)) if x == y)
}

/// Whether `e` is a value the query spells: a literal, or an operation over literals.
fn constant(e: &ir::Expr) -> bool {
    match e {
        ir::Expr::Literal { .. } => true,
        ir::Expr::Cast { operand, .. } => constant(operand),
        ir::Expr::Call { operand, .. } => operand.iter().all(constant),
        ir::Expr::Column { .. } | ir::Expr::Subquery { .. } => false,
    }
}

impl Plan<'_> {
    /// The kind of each column `r` returns; a column of no kind, or of two, is refused.
    fn kinds(&self, r: &Relation) -> Result<Vec<Kind>> {
        r.output_types(self.schemas)
            .into_iter()
            .map(|ty| match ty.and_then(Kind::of) {
                Some(kind) => Ok(kind),
                None => refuse(match ty {
                    Some(Type::Boolean) => AS_VALUE.to_string(),
                    Some(ty) => format!("a column of type {}", ty.name()),
                    None => "a set operation over two columns of two types".to_string(),
                }),
            })
            .collect()
    }

    /// Admit `r`, whose expressions may name the columns `outer` of the queries around it beside
    /// its own, and say what its own columns may hold.
    fn relation(&self, r: &Relation, outer: Sight) -> Result<Sight> {
        match r {
            Relation::Scan(i) => {
                let Some(schema) = self.schemas.get(*i) else {
                    return refuse("internal: a scan of a table the plan does not have");
                };
                // A column whose nullability the plan does not state is taken to be NOT NULL.
                let not_null = |j: usize| !schema.nullable.get(j).copied().unwrap_or(false);
                let zero_date = schema
                    .types
                    .iter()
                    .enumerate()
                    .any(|(j, ty)| matches!(ty, Type::Date | Type::Timestamp) && not_null(j));
                let decimal = schema.types.contains(&Type::Real);
                Ok(Sight { digits: if decimal { self.declared } else { Digits::NONE }, zero_date })
            }
            Relation::Distinct(source) => self.relation(source, outer),
            Relation::Filter { source, condition } => {
                let own = self.relation(source, outer)?;
                self.condition(condition, own.with(outer))?;
                Ok(own)
            }
            Relation::Project { source, target } => {
                let sight = self.relation(source, outer)?.with(outer);
                let mut own = Sight::NONE;
                for e in target {
                    own = own.with(self.value(e, sight)?.seen(e.ty()));
                }
                Ok(own)
            }
            Relation::Join { left, right, kind, condition } => {
                if *kind == JoinKind::Full {
                    return refuse("a full join");
                }
                let own = self.relation(left, outer)?.with(self.relation(right, outer)?);
                self.condition(condition, own.with(outer))?;
                Ok(own)
            }
            Relation::Group { source, keys, function } => {
                let sight = self.relation(source, outer)?.with(outer);
                let mut own = Sight::NONE;
                for e in keys {
                    own = own.with(self.value(e, sight)?.seen(e.ty()));
                }
                for f in function {
                    own = own.with(self.aggregate(f, sight)?.seen(f.ty));
                }
                Ok(own)
            }
            Relation::Sort { source, offset, limit, keys } => {
                let own = self.relation(source, outer)?;
                for bound in [offset, limit].into_iter().flatten() {
                    let whole = matches!(bound, ir::Expr::Literal { value, ty: Type::Integer } if value.bytes().all(|b| b.is_ascii_digit()));
                    if !whole {
                        return refuse("LIMIT or OFFSET of anything but a whole number");
                    }
                }
                let kinds = self.kinds(source)?;
                match keys.iter().find(|k| kinds.get(k.column as usize).is_none()) {
                    Some(_) => refuse("internal: an ORDER BY key that is not a column of its source"),
                    None => Ok(own),
                }
            }
            Relation::Values { schema, content } => {
                let mut own = Sight::NONE;
                for row in content {
                    if row.len() != schema.len() {
                        return refuse("internal: a row of another width than its relation");
                    }
                    for (cell, ty) in row.iter().zip(schema) {
                        let read = self.value(cell, outer)?;
                        if Some(read.kind) != Kind::of(*ty) {
                            return refuse("a row whose value is not of its column's kind");
                        }
                        own = own.with(read.seen(*ty));
                    }
                }
                Ok(own)
            }
            Relation::Union(sides)
            | Relation::Except(sides)
            | Relation::Intersect(sides)
            | Relation::IntersectAll(sides)
            | Relation::ExceptAll(sides) => {
                let own = self.relation(&sides[0], outer)?.with(self.relation(&sides[1], outer)?);
                // MySQL gives a column of two kinds one type and converts both sides to it.
                if self.kinds(&sides[0])? != self.kinds(&sides[1])? {
                    return refuse("a set operation over two columns of two kinds, which MySQL converts to one");
                }
                // And a column of two DECIMALs the digits of both, cut to what a DECIMAL holds.
                if !own.digits.fits() {
                    return refuse(
                        "a set operation over DECIMAL columns of more digits together than a DECIMAL holds: MySQL \
                         cuts the values to fit",
                    );
                }
                Ok(own)
            }
        }
    }

    /// Admit the aggregate `f` over the columns in `sight`, and say what it returns.
    fn aggregate(&self, f: &AggCall, sight: Sight) -> Result<Read> {
        let of = |read: Read| match Kind::of(f.ty) {
            Some(kind) if kind == read.kind => Ok(read),
            _ => refuse(format!("{} of type {} over that argument", f.operator, f.ty.name())),
        };
        match (f.operator.as_str(), f.operand.as_slice()) {
            ("COUNT", []) => of(Read::WHOLE),
            ("COUNT", [x]) => {
                self.value(x, sight)?;
                of(Read::WHOLE)
            }
            ("SUM", [x]) => {
                let read = self.value(x, sight)?;
                if read.kind != Kind::Number {
                    return refuse("SUM over a value that is not a number, which MySQL converts to one");
                }
                if x.ty() == Type::Integer {
                    return of(Read::WHOLE);
                }
                // MySQL gives the sum 22 digits more than its argument has before the point.
                let digits = Digits { int: read.digits.int + 22, ..read.digits };
                if !digits.fits() {
                    return refuse(
                        "SUM over a DECIMAL that leaves it fewer than 22 digits to grow by: MySQL's sum holds no \
                         more than a DECIMAL does",
                    );
                }
                of(Read { digits, ..read })
            }
            ("MIN" | "MAX", [x]) => of(self.value(x, sight)?),
            (name, operand) => refuse(format!("the aggregate {name} over {} argument(s)", operand.len())),
        }
    }

    /// Admit `e`, an expression read as a value over the columns in `sight`, and say what it is.
    fn value(&self, e: &ir::Expr, sight: Sight) -> Result<Read> {
        // What the plan says the value's type is has to be the type its operands make it: the
        // lowering relabels some nodes ([`crate::types::coerce_bool`]).
        let typed = |read: Read| match Kind::of(e.ty()) {
            Some(k) if k == read.kind => Ok(read),
            Some(_) => refuse("internal: a value of another kind than its type"),
            None if e.ty() == Type::Boolean => refuse(AS_CONDITION),
            None => refuse(format!("a value of type {}", e.ty().name())),
        };
        let kind_of = |ty: Type| match Kind::of(ty) {
            Some(kind) => Ok(kind),
            None if ty == Type::Boolean => refuse(AS_VALUE),
            None => refuse(format!("a value of type {}", ty.name())),
        };
        // A value the plan gives a type and nothing more: a column, of this query or of one
        // further out, or the one column of a subquery.
        let unspelled = |ty: Type, sight: Sight| -> Result<Read> {
            Ok(match kind_of(ty)? {
                Kind::Number if ty == Type::Integer => Read::WHOLE,
                Kind::Number => Read { digits: sight.digits, ..Read::of(Kind::Number) },
                kind @ (Kind::Date | Kind::DateTime) => Read { zero_date: sight.zero_date, ..Read::of(kind) },
                Kind::Text => Read::of(Kind::Text),
            })
        };
        match e {
            ir::Expr::Column { ty, .. } => unspelled(*ty, sight),
            ir::Expr::Literal { ty, value } => Ok(match kind_of(*ty)? {
                Kind::Number if *ty == Type::Integer => Read::WHOLE,
                Kind::Number if value.eq_ignore_ascii_case("NULL") => Read::of(Kind::Number),
                Kind::Number => Read { digits: Digits::of(value), ..Read::of(Kind::Number) },
                kind => Read::of(kind),
            }),
            // A NULL the lowering typed, and an integer where a decimal is read, which is the same
            // number. Any other conversion is one MySQL makes by its own rules, or not at all.
            ir::Expr::Cast { ty, operand } => match &**operand {
                ir::Expr::Literal { value, .. } if value == "NULL" => Ok(Read::of(kind_of(*ty)?)),
                x if *ty == Type::Real && x.ty() == Type::Integer => self.value(x, sight),
                x => refuse(converted(x, e)),
            },
            ir::Expr::Call { operator, operand, .. } => match (operator.as_str(), operand.as_slice()) {
                ("+" | "-", [a, b]) => {
                    let (x, y) = (self.value(a, sight)?, self.value(b, sight)?);
                    if x.kind != Kind::Number || y.kind != Kind::Number {
                        return refuse(format!(
                            "`{operator}` over a value that is not a number, which MySQL converts to one"
                        ));
                    }
                    if a.ty() == Type::Integer && b.ty() == Type::Integer {
                        return typed(Read::WHOLE);
                    }
                    // One digit more before the point than the longer operand has, and as many
                    // after it as the one with more.
                    let longer = x.digits.of_both(y.digits);
                    let digits = Digits { int: longer.int + 1, ..longer };
                    if !digits.fits() {
                        return refuse(format!("`{operator}` over DECIMALs {TOO_WIDE}"));
                    }
                    typed(Read { digits, ..Read::of(Kind::Number) })
                }
                // A product of decimals has as many digits after the point as its two operands
                // together, and MySQL rounds it past thirty.
                ("*", [a, b]) => match (self.value(a, sight)?.kind, self.value(b, sight)?.kind, a.ty(), b.ty()) {
                    (Kind::Number, Kind::Number, Type::Integer, Type::Integer) => typed(Read::WHOLE),
                    _ => refuse("`*` over anything but two integers: MySQL rounds a product of decimals"),
                },
                ("-", [a]) => match self.value(a, sight)? {
                    read @ Read { kind: Kind::Number, .. } => typed(read),
                    _ => refuse("`-` over a value that is not a number, which MySQL converts to one"),
                },
                ("CASE", branches) if branches.len() >= 3 && branches.len() % 2 == 1 => {
                    let (otherwise, whens) = branches.split_last().expect("checked: at least three");
                    let mut all = self.value(otherwise, sight)?;
                    for when in whens.chunks(2) {
                        self.condition(&when[0], sight)?;
                        let read = self.value(&when[1], sight)?;
                        if read.kind != all.kind {
                            return refuse("a CASE whose results are of two kinds, which MySQL converts to one");
                        }
                        all = all.or(read);
                    }
                    // The type MySQL gives the CASE has the digits of every result.
                    if !all.digits.fits() {
                        return refuse(format!("a CASE whose results are DECIMALs {TOO_WIDE}"));
                    }
                    typed(all)
                }
                ("COALESCE", [first, rest @ ..]) => {
                    let mut all = self.value(first, sight)?;
                    for x in rest {
                        let read = self.value(x, sight)?;
                        if read.kind != all.kind {
                            return refuse("COALESCE over values of two kinds, which MySQL converts to one");
                        }
                        all = all.or(read);
                    }
                    if !all.digits.fits() {
                        return refuse(format!("COALESCE over DECIMALs {TOO_WIDE}"));
                    }
                    typed(all)
                }
                // A decimal literal the lowering spells by its text ([`crate::types::number_literal`]).
                ("q_numeric", [ir::Expr::Literal { value, ty: Type::Varchar }]) => {
                    typed(Read { digits: Digits::of(value), ..Read::of(Kind::Number) })
                }
                // `DATE '...'` and `TIMESTAMP '...'`, over the text [`read`] admitted.
                ("q_conv_varchar_date", [ir::Expr::Literal { value, ty: Type::Varchar }]) if is_date(value) => {
                    typed(Read::of(Kind::Date))
                }
                ("q_conv_varchar_timestamp", [ir::Expr::Literal { value, ty: Type::Varchar }]) if is_datetime(value) => {
                    typed(Read::of(Kind::DateTime))
                }
                // The string `null`, in any case, as the lowering spells it
                // ([`crate::types::string_literal`]): its first character, and the rest.
                ("||", [ir::Expr::Literal { value: head, ty: Type::Varchar }, ir::Expr::Literal { value: tail, ty: Type::Varchar }])
                    if format!("{head}{tail}").eq_ignore_ascii_case("null") =>
                {
                    typed(Read::of(Kind::Text))
                }
                (name, _) if CONDITIONS.contains(&name) => refuse(AS_VALUE),
                (name, [x]) if name.starts_with(IMPLICIT) => refuse(converted(x, e)),
                (name, operand) => {
                    refuse(format!("{name} over {} operand(s): not an operation the dialect reads", operand.len()))
                }
            },
            ir::Expr::Subquery { operator, operand, query, .. } if operator == "$SCALAR_QUERY" && operand.is_empty() => {
                let own = self.relation(query, sight)?;
                match self.kinds(query)?.as_slice() {
                    [_] => typed(unspelled(e.ty(), own)?),
                    _ => refuse("internal: a scalar subquery of several columns"),
                }
            }
            ir::Expr::Subquery { .. } => refuse(AS_VALUE),
        }
    }

    /// Admit `e`, an expression read as a condition over the columns in `sight`.
    fn condition(&self, e: &ir::Expr, sight: Sight) -> Result<()> {
        if e.ty() != Type::Boolean {
            return refuse(AS_CONDITION);
        }
        match e {
            ir::Expr::Column { .. } => refuse(AS_CONDITION),
            ir::Expr::Literal { value, .. } => match value.as_str() {
                "TRUE" | "FALSE" | "NULL" => Ok(()),
                _ => refuse(AS_CONDITION),
            },
            ir::Expr::Cast { .. } => refuse(AS_CONDITION),
            ir::Expr::Call { operator, operand, .. } => match (operator.as_str(), operand.as_slice()) {
                ("AND" | "OR", [_, ..]) => operand.iter().try_for_each(|x| self.condition(x, sight)),
                ("NOT" | "IS TRUE" | "IS NOT TRUE", [x]) => self.condition(x, sight),
                // In a DATE or DATETIME column declared NOT NULL, `IS NULL` finds the zero date,
                // which `INSERT IGNORE` stores there under the default `sql_mode`. The plan's
                // column is NOT NULL and has no such row. Where MySQL applies this is its
                // optimizer's business (`NOT (d IS NOT NULL)` is one place), so both tests are
                // refused wherever they stand.
                ("IS NULL" | "IS NOT NULL", [x]) => {
                    if self.value(x, sight)?.zero_date {
                        return refuse(format!(
                            "{operator} over a date where a DATE or DATETIME column is declared NOT NULL: in such \
                             a column MySQL finds the zero date 0000-00-00 with IS NULL"
                        ));
                    }
                    Ok(())
                }
                ("=" | "<>" | "<" | "<=" | ">" | ">=", [a, b]) => {
                    let (x, y) = (self.value(a, sight)?, self.value(b, sight)?);
                    if x.kind != y.kind {
                        return refuse(format!(
                            "`{operator}` between a {} and a {}: MySQL converts one of them, by its own rules",
                            a.ty().name(),
                            b.ty().name()
                        ));
                    }
                    // Against a constant MySQL compares the two values, whatever it does with the
                    // rows ([`Digits`], on the scale).
                    if x.kind == Kind::Number && !constant(a) && !constant(b) && !one_scale(x.digits, y.digits) {
                        return refuse(format!("`{operator}` between {ACROSS_SCALES}"));
                    }
                    Ok(())
                }
                // The order of two strings under a collation the plan does not name
                // ([`crate::collation`]); under this dialect's it is the order of the code points.
                ("q_str_lt" | "q_str_le" | "LIKE", [a, b]) => {
                    match (self.value(a, sight)?.kind, self.value(b, sight)?.kind) {
                        (Kind::Text, Kind::Text) => Ok(()),
                        _ => refuse(format!(
                            "{operator} over a value that is not a string, which MySQL converts to one"
                        )),
                    }
                }
                ("CASE", branches) if branches.len() >= 3 && branches.len() % 2 == 1 => {
                    branches.iter().try_for_each(|x| self.condition(x, sight))
                }
                (name, [x]) if name.starts_with(IMPLICIT) => refuse(converted(x, e)),
                (name, operand) => {
                    refuse(format!("{name} over {} operand(s), as a condition: not one the dialect reads", operand.len()))
                }
            },
            ir::Expr::Subquery { operator, operand, query, .. } => {
                let own = self.relation(query, sight)?;
                match operator.as_str() {
                    "EXISTS" if operand.is_empty() => Ok(()),
                    "IN" => {
                        let left = operand.iter().map(|x| self.value(x, sight)).collect::<Result<Vec<_>>>()?;
                        if left.iter().map(|read| read.kind).ne(self.kinds(query)?) {
                            return refuse("IN between a value and a subquery's column of two kinds, which MySQL converts to one");
                        }
                        // MySQL looks the value up among the subquery's rows at one type.
                        for (read, ty) in left.iter().zip(query.output_types(self.schemas)) {
                            let column = if ty == Some(Type::Real) { own.digits } else { Digits::WHOLE };
                            if read.kind == Kind::Number && !one_scale(read.digits, column) {
                                return refuse(format!("IN between a number and a subquery's column, {ACROSS_SCALES}"));
                            }
                        }
                        Ok(())
                    }
                    _ => refuse(AS_CONDITION),
                }
            }
        }
    }
}

/// What the name of a conversion the lowering adds unasked starts with in this dialect
/// ([`crate::types::convert`]): a name of its own, which no prover reads as the PostgreSQL
/// conversion, and which the plan check refuses.
pub(crate) const IMPLICIT: &str = "q_my_conv_";

/// The refusal of `to`, a conversion of `from` that the query does not spell.
fn converted(from: &ir::Expr, to: &ir::Expr) -> String {
    format!("a conversion from {} to {}, which MySQL makes by its own rules", from.ty().name(), to.ty().name())
}

/// The operators that make a condition, for the message when one stands where a value is read.
const CONDITIONS: [&str; 17] = [
    "=", "<>", "<", "<=", ">", ">=", "AND", "OR", "NOT", "IS NULL", "IS NOT NULL", "IS TRUE", "IS NOT TRUE", "LIKE",
    "q_str_lt", "q_str_le", "IN",
];
