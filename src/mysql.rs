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
//!   few column types, and `SELECT` over joins, `WHERE`, `GROUP BY`, `HAVING`, set
//!   operations, `ORDER BY` with `LIMIT`, subqueries, the comparisons, `+`, `-`, `*`, `CASE`,
//!   `COALESCE`, `LIKE` and the aggregates `COUNT`, `SUM`, `MIN` and `MAX`. What it admits it
//!   rewrites into the spelling that means the same to PostgreSQL: a name in backticks, a string in
//!   double quotes, a column name in any case, `NULL`s first in an ascending order, and the
//!   spellings only MySQL has for what both have: `IFNULL`, `IF`, `ISNULL`, `<=>`, `CONCAT` over
//!   strings, `JOIN` without `ON`, `LIMIT a, b`. And where MySQL reads a condition as a value, or
//!   a value as a condition, it writes that reading out (below).
//! * `check_plan`, after it, reads the plan the provers are about to get and admits it only if
//!   every operation in it is one MySQL computes as the plan says. The lowering converts between
//!   types where PostgreSQL does, and MySQL converts elsewhere and otherwise: a string compared
//!   with a number is a number to MySQL, and a condition is the integer 1 or 0. So a comparison is
//!   admitted between two values of one kind (two numbers, two strings, two dates), a condition
//!   where a condition stands, and no conversion at all. And MySQL converts within a kind where it
//!   runs a comparison through a join or a key: two numbers it joins on to one `DECIMAL` type,
//!   which may hold neither whole, and a constant to the type of the column whose key it reads. So
//!   two numbers are compared only where they are of one scale, two dates and times where they
//!   keep the same digits of a second, and a column with a constant only where the column's type
//!   holds the constant as written. A string MySQL may compute before it reads a row is such a
//!   constant though the plan has none there (a subquery, a column whose derived table spells
//!   the string), and is compared with a column only where no string column is shorter.
//!
//! Everything else is refused by name: `/`, `DIV`, `%`, `||`, `AVG`, a window, `ROUND`, a string
//! against a number, a string where a condition stands. A refusal costs a proof and nothing else.
//!
//! ## What a string literal is
//!
//! PostgreSQL reads `'1'` at the type of whatever it meets, and the lowering follows it
//! (`types::is_string_literal`). To MySQL a string literal is a string, so in this dialect
//! the lowering reads it as a string too, and the conversion PostgreSQL never needed shows in the
//! plan, where `check_plan` refuses it.
//!
//! ## A condition and a number
//!
//! To MySQL a condition is a value, the integer 1 where it holds, 0 where it fails and NULL where
//! it is unknown, and a value is a condition, true where it is not 0. The plan keeps the two
//! apart, so `read` writes out each place where one stands for the other. A condition where a
//! value is read becomes `CASE WHEN c THEN 1 WHEN NOT (c) THEN 0 ELSE NULL END` (`as_integer`;
//! `TRUE` and `FALSE` become 1 and 0), and a value where a condition is read becomes `v <> 0`
//! (`as_condition`), which `check_plan` reads as any other comparison: of a string or a date it is
//! a conversion, and refused. Two readings are refused besides. A condition that is the operand of
//! another operator without parentheses (`a = b = c`, `a = 1 IS NULL`): the two grammars group the
//! chains that were probed alike, and neither states a table of precedences to lean on
//! (`grouped`). And `TRUE` or `FALSE` as a whole key of `GROUP BY` or `ORDER BY`, which MySQL
//! reads as a constant, where the 1 it is elsewhere would be a position (`truth_as_key`).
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
//! A column's name is looked up in another order as well. PostgreSQL rejects a name two tables of
//! a query have, written without its table, so the lowering never had to choose between them and
//! takes the first. MySQL rejects it in `WHERE`, in `ON` and in the select list, and elsewhere
//! reads the select item of that name. And a name in `HAVING` MySQL looks up among the select
//! items, then among the `GROUP BY` keys, then in the queries around, and never among the columns
//! of the query's own tables, where the lowering looks first. Those are refused where the name is
//! resolved: a bare name two tables in reach have (`scope::Scope::try_resolve`), and a
//! column of the query's own tables in `HAVING` that is not the one column of that name among the
//! select items and the keys (`lower::mysql_having_names`).
//!
//! ## Values the plan has no word for
//!
//! Three things MySQL does to a value are not something a plan states, and each is refused where it
//! could happen. A whole number past a `BIGINT`'s and below 2^64 is unsigned, and compared with a
//! signed one by its bits in places. A `DECIMAL` holds 65 digits, and a sum, a difference, a `SUM`
//! or a column of two `DECIMAL`s that needs more loses the rest (`check_plan` follows the digits a
//! number may have). And the zero date `0000-00-00`, which `INSERT IGNORE` can put in any `DATE`
//! or `DATETIME` column, is NULL to MySQL in three places and a date in the rest: `IS NULL` finds
//! it in a column declared `NOT NULL`, an expression that a scalar subquery returns it into reads
//! NULL, and so does a comparison of what a `CASE` or `COALESCE` (an `IF`, an `IFNULL`) returns
//! of it where it is the value of `MIN` or `MAX`.
//!
//! ## Where MySQL's optimizer returns other rows
//!
//! Two of MySQL's optimizations change what a query returns, and `check_plan` refuses the forms
//! they apply to. MySQL merges a derived table or a `WITH` query into the query around it and
//! folds what it can of a column of it to a constant, and on a row an outer join fills with NULL
//! it then reads the constant, not NULL. So on the side of an outer join that may be NULL, a
//! query MySQL merges selects columns only. And it removes the duplicates of a `UNION` by a
//! unique key on its columns, off which it reads `x IS NULL OR x = 0` as one row at most. So a
//! null test of such a column, `<=>` among them, stands only as a condition of its own.

use core::ops::ControlFlow;
use std::cell::Cell;
use std::collections::BTreeSet;

use serde_json::{json, Value};
use sqlparser::ast::helpers::attached_token::AttachedToken;
use sqlparser::ast::{
    visit_expressions, BinaryOperator, CaseWhen, CharacterLength, ColumnDef, ColumnOption, ColumnOptionDef,
    CreateTable, Cte, DataType, Distinct, DuplicateTreatment, ExactNumberInfo, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArgumentList, FunctionArguments, GroupByExpr, Ident, InTarget, IndexColumn,
    IndexConstraint, Join, JoinConstraint, JoinOperator, KeyOrIndexDisplay, LimitClause, NullsDistinctOption,
    ObjectName, ObjectNamePart,
    Offset, OffsetRows, OrderBy, OrderByExpr, OrderByKind, OrderByOptions, OrderBySort, PrimaryKeyConstraint, Query,
    Select, SelectFlavor, SelectItem, SelectItemQualifiedWildcardKind, SetExpr, SetOperator, SetQuantifier,
    Statement, TableAlias, TableConstraint, TableFactor, TableWithJoins, TimezoneInfo, TypedString, UnaryOperator,
    UniqueConstraint, Value as SqlValue, WildcardAdditionalOptions, With,
};
use sqlparser::dialect::{MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::{Token, TokenWithSpan, Tokenizer, Whitespace, Word};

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
    DECLARED.with(|d| d.set(Declared::NONE));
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
/// keywords, plain numbers, strings without a backslash, the comparison signs and `<=>`, `+`, `-`,
/// `*`, parentheses, `.`, `,` and `;`. A token of any other kind is refused before the parser sees
/// it, which is where `||`, `&&`, `!`, `/`, `%`, `:=`, a placeholder, a hexadecimal or national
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
                // The parser reads `1e` and `1.e` as a number and its alias. MySQL reads the first as
                // one name and the second as nothing.
                if matches!(last, Some(Token::Number(..))) {
                    return Err(unsupported(format!(
                        "the name {token} right after a number: MySQL reads the two as one name, or as a number \
                         in another notation"
                    )));
                }
                // The parser reads `LIMIT ALL` as no limit.
                let keyword = |w: &Word, name: &str| w.quote_style.is_none() && w.value.eq_ignore_ascii_case(name);
                if keyword(word, "ALL") && matches!(before, Some(Token::Word(w)) if keyword(w, "LIMIT")) {
                    return Err(unsupported("LIMIT ALL, which MySQL does not have"));
                }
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
                        | Token::Spaceship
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
            | Token::Spaceship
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
    // The columns that say `NULL`.
    let mut nullable: BTreeSet<String> = BTreeSet::new();
    let mut keys: Vec<(bool, Vec<String>)> = Vec::new();
    for ColumnDef { name: column, data_type, options } in &table.columns {
        let mut column = column.clone();
        column_name(&mut column)?;
        if columns.iter().any(|(c, ..)| *c == column.value) {
            return Err(unsupported(format!("CREATE TABLE {}: two columns named {}", name.value, column.value)));
        }
        let (ty, modifier) = column_type(data_type)?;
        let mut not_null = false;
        let mut null = false;
        for ColumnOptionDef { name: constraint, option } in options {
            if constraint.is_some() {
                return Err(unsupported("a named column constraint"));
            }
            match option {
                ColumnOption::Default(_) | ColumnOption::Comment(_) => {}
                ColumnOption::Null => null = true,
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
        // `NOT NULL NULL` is a nullable column to MySQL and `NULL NOT NULL` one that is not: the
        // last one said. `NULL PRIMARY KEY` it rejects. Neither is read.
        if null && not_null {
            return Err(unsupported(format!(
                "CREATE TABLE {}: the column {} says NULL and also NOT NULL or PRIMARY KEY",
                name.value, column.value
            )));
        }
        if null {
            nullable.insert(column.value.clone());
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
            }) if include.is_empty() && index_options.is_empty() => (Some(true), key),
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
            }) if include.is_empty() && index_options.is_empty() => (Some(false), key),
            // An index that is not unique says nothing about the rows, and is over columns all the
            // same: MySQL reads an expression of a query that is the expression of a key
            // (`KEY ((x + 0))`) off the key, as the column it is not to the plan check.
            TableConstraint::Index(IndexConstraint { columns: key, .. }) => (None, key),
            TableConstraint::ForeignKey(_) | TableConstraint::Check(_) => continue,
            other => return Err(unsupported(format!("the table constraint {other}"))),
        };
        let mut names = Vec::with_capacity(key.len());
        for IndexColumn { column, operator_class } in key {
            // A key over the first characters of a column, `(name(3))`, is not a key of the column,
            // and one over an expression, `((a + b))`, is a key of no column.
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
            if primary == Some(true) {
                // MySQL rejects a primary key over a column that says `NULL`.
                if nullable.contains(&id.value) {
                    return Err(unsupported(format!(
                        "CREATE TABLE {}: the column {} says NULL and is in the primary key",
                        name.value, id.value
                    )));
                }
                declared.3 = true;
            }
            names.push(id.value);
        }
        if let Some(primary) = primary {
            keys.push((primary, names));
        }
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
///
/// What the plan's type does not say of the column, and MySQL acts on, is kept for the plan check
/// ([`Declared`]).
fn column_type(ty: &DataType) -> Result<(&'static str, String)> {
    let declare = |held: Declared| DECLARED.with(|d| d.set(d.get().with(held)));
    Ok(match ty {
        DataType::TinyInt(_)
        | DataType::SmallInt(_)
        | DataType::MediumInt(_)
        | DataType::Int(_)
        | DataType::Integer(_)
        | DataType::BigInt(_) => {
            // One digit fewer than the type's largest value has: every number of that many.
            let integer = match ty {
                DataType::TinyInt(_) => 2,
                DataType::SmallInt(_) => 4,
                DataType::MediumInt(_) => 6,
                DataType::BigInt(_) => 18,
                _ => 9,
            };
            declare(Declared { integer, ..Declared::NONE });
            ("INT", String::new())
        }
        DataType::Varchar(Some(CharacterLength::IntegerLength { length, unit: None })) => {
            let chars = u32::try_from(*length).unwrap_or(u32::MAX);
            declare(Declared { chars, longest: chars, ..Declared::NONE });
            ("VARCHAR", format!("({length})"))
        }
        DataType::Text => {
            declare(Declared { chars: TEXT_CHARS, longest: TEXT_BYTES, ..Declared::NONE });
            ("TEXT", String::new())
        }
        DataType::Date => ("DATE", String::new()),
        DataType::Datetime(fraction @ (None | Some(0..=6))) => {
            let kept = fraction.unwrap_or(0) as u32;
            declare(Declared { seconds: Digits { int: 0, frac: kept, least: kept }, ..Declared::NONE });
            ("TIMESTAMP", String::new())
        }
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
            let whole = (precision - scale as u64) as u32;
            let decimal = Digits { int: whole, frac: scale as u32, least: scale as u32 };
            declare(Declared { decimal, whole, ..Declared::NONE });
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

/// The bytes a `TEXT` column holds, and so the characters of its longest string, of one byte each.
const TEXT_BYTES: u32 = 65_535;

/// The characters a `TEXT` column holds whatever they are: [`TEXT_BYTES`], of characters of up to
/// four.
const TEXT_CHARS: u32 = TEXT_BYTES / 4;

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
                truth_as_key(expr, "ORDER BY")?;
                self.expr(expr)?;
                refuse_alias(expr, &aliases, "ORDER BY", true)?;
            }
        }
        // `LIMIT a, b` is `LIMIT b OFFSET a`.
        if let Some(LimitClause::OffsetCommaLimit { offset, limit }) = limit_clause {
            let null = || Expr::Value(SqlValue::Null.into());
            let (value, limit) = (std::mem::replace(offset, null()), std::mem::replace(limit, null()));
            *limit_clause = Some(LimitClause::LimitOffset {
                limit: Some(limit),
                offset: Some(Offset { value, rows: OffsetRows::None }),
                limit_by: Vec::new(),
            });
        }
        match limit_clause {
            None => {}
            Some(LimitClause::LimitOffset { limit: Some(limit), offset, limit_by }) if limit_by.is_empty() => {
                let count = |e: &Expr| matches!(e, Expr::Value(v) if matches!(&v.value, SqlValue::Number(n, false) if is_count(n)));
                let plain = match offset {
                    None => true,
                    Some(Offset { value, rows: OffsetRows::None }) => count(value),
                    Some(_) => false,
                };
                if !count(limit) || !plain {
                    return Err(unsupported(NOT_A_COUNT));
                }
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
            if names.contains(name) {
                return Err(unsupported(format!("two WITH queries named {name} in one WITH")));
            }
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
                    | JoinOperator::RightOuter(JoinConstraint::On(on)) => self.condition(on)?,
                    JoinOperator::CrossJoin(JoinConstraint::None) => {}
                    // To MySQL `JOIN`, `INNER JOIN` and `CROSS JOIN` are one join, with `ON` or
                    // without it, and it reads a chain of them from the left, as the parser does.
                    JoinOperator::Join(JoinConstraint::None) | JoinOperator::Inner(JoinConstraint::None) => {
                        *join_operator = JoinOperator::CrossJoin(JoinConstraint::None);
                    }
                    JoinOperator::CrossJoin(JoinConstraint::On(on)) => {
                        self.condition(on)?;
                        let on = std::mem::replace(on, Expr::Value(SqlValue::Null.into()));
                        *join_operator = JoinOperator::Inner(JoinConstraint::On(on));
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
        // MySQL takes no two tables of one name in a `FROM`. A table and a derived table of one
        // name it does take, and which of the two a column is then read off it does not say.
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
        for item in projection.iter_mut() {
            self.item(item)?;
        }
        // `SELECT a, * FROM t` is not a statement of MySQL.
        if projection.iter().skip(1).any(|item| matches!(item, SelectItem::Wildcard(_))) {
            return Err(unsupported(
                "`*` after another select item: MySQL takes it only first, or with its table (`t.*`)",
            ));
        }
        if let Some(e) = selection {
            self.condition(e)?;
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
                    truth_as_key(key, "GROUP BY")?;
                    self.expr(key)?;
                    refuse_alias(key, &aliases, "GROUP BY", true)?;
                    // The lowering reads `(2)` as the constant; a bare `2` it refuses.
                    let mut inner = &*key;
                    while let Expr::Nested(e) = inner {
                        inner = e;
                    }
                    if matches!(inner, Expr::Value(v) if matches!(v.value, SqlValue::Number(..))) && inner != &*key {
                        return Err(unsupported(
                            "a number in parentheses as a GROUP BY key: MySQL reads it as a position in the select list",
                        ));
                    }
                }
                !keys.is_empty()
            }
            _ => return Err(unsupported("GROUP BY ALL, or GROUP BY with a modifier (WITH ROLLUP)")),
        };
        if let Some(e) = having {
            self.condition(e)?;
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
            // `a JOIN b JOIN c ON x` among them: MySQL reads it from the left, `(a JOIN b) JOIN c
            // ON x`, and the parser as `a JOIN (b JOIN c ON x)`.
            TableFactor::NestedJoin { .. } => Err(unsupported(
                "a join in parentheses, or a join with no ON right before another join, which the parser reads as \
                 one in parentheses",
            )),
            _ => Err(unsupported("a FROM item that is not a table or a derived table")),
        }
    }

    fn item(&self, item: &mut SelectItem) -> Result<()> {
        match item {
            SelectItem::UnnamedExpr(e) => {
                // Before the walk, which writes `TRUE` as the number it is.
                let mut inner = &*e;
                while let Expr::Nested(x) = inner {
                    inner = x;
                }
                if let Expr::Value(v) = inner {
                    // A string in double quotes too, which the walk writes in single quotes.
                    if matches!(
                        v.value,
                        SqlValue::SingleQuotedString(_)
                            | SqlValue::DoubleQuotedString(_)
                            | SqlValue::Null
                            | SqlValue::Boolean(_)
                    ) {
                        return Err(unsupported(format!(
                            "the select item {inner} without an alias: MySQL names it after its text, a name the \
                             rest of the query can then mean; give it an alias"
                        )));
                    }
                }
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

    /// Admit `e`, which stands where MySQL reads a value, and put the integer MySQL makes of a
    /// condition in the place of one ([`as_integer`]).
    fn expr(&self, e: &mut Expr) -> Result<()> {
        if let Expr::Nested(x) = e {
            return self.expr(x);
        }
        self.walk(e)?;
        if is_condition(e) {
            *e = as_integer(std::mem::replace(e, Expr::Value(SqlValue::Null.into())));
        }
        Ok(())
    }

    /// Admit `e`, which stands where MySQL reads a condition (`WHERE`, `ON`, `HAVING`, `WHEN`, the
    /// first argument of `IF`, the operands of `AND`, `OR`, `NOT` and `IS TRUE`), and put the
    /// test MySQL makes of a value in the place of one ([`as_condition`]).
    fn condition(&self, e: &mut Expr) -> Result<()> {
        if let Expr::Nested(x) = e {
            return self.condition(x);
        }
        self.walk(e)?;
        if !is_condition(e) && !is_null(e) {
            *e = as_condition(std::mem::replace(e, Expr::Value(SqlValue::Null.into())));
        }
        Ok(())
    }

    /// Admit `e` and what is under it, each part where MySQL reads it, as a value or as a
    /// condition.
    fn walk(&self, e: &mut Expr) -> Result<()> {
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
            Expr::UnaryOp { op: UnaryOperator::Not, expr } => self.condition(expr),
            Expr::UnaryOp { op: UnaryOperator::Minus, expr } => {
                grouped(expr, "-")?;
                self.expr(expr)
            }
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
                if matches!(op, And | Or) {
                    self.condition(left)?;
                    return self.condition(right);
                }
                grouped(left, &op.to_string())?;
                grouped(right, &op.to_string())?;
                // `a <=> b` is 1 where the two are one value or both NULL, and 0 elsewhere, never
                // NULL: `a IS NOT DISTINCT FROM b`.
                if matches!(op, Spaceship) {
                    self.expr(left)?;
                    self.expr(right)?;
                    let null = || Expr::Value(SqlValue::Null.into());
                    let (a, b) = (std::mem::replace(&mut **left, null()), std::mem::replace(&mut **right, null()));
                    // In parentheses, as each spelling [`Admit::call`] puts in a call's place is:
                    // where it stands it is one value, whatever binds how in PostgreSQL's order.
                    *e = Expr::Nested(Box::new(Expr::IsNotDistinctFrom(Box::new(a), Box::new(b))));
                    return Ok(());
                }
                if !matches!(op, Eq | NotEq | Lt | LtEq | Gt | GtEq | Plus | Minus | Multiply) {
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
            Expr::IsNull(x) | Expr::IsNotNull(x) => {
                grouped(x, "IS NULL")?;
                self.expr(x)
            }
            Expr::IsTrue(x) | Expr::IsNotTrue(x) | Expr::IsFalse(x) | Expr::IsNotFalse(x) => self.condition(x),
            Expr::Between { expr, negated: _, low, high } => {
                for x in [&**expr, &**low, &**high] {
                    grouped(x, "BETWEEN")?;
                }
                self.expr(expr)?;
                self.expr(low)?;
                self.expr(high)
            }
            Expr::In { expr, target: InTarget::List(list), negated: _, global: false } if !list.is_empty() => {
                grouped(expr, "IN")?;
                self.expr(expr)?;
                list.iter_mut().try_for_each(|x| self.expr(x))
            }
            Expr::In { expr, target: InTarget::Subquery(q), negated: _, global: false } => {
                grouped(expr, "IN")?;
                self.expr(expr)?;
                // MySQL does not run it ("LIMIT & IN/ALL/ANY/SOME subquery"); a derived table inside
                // the subquery may have one.
                if limited(q) {
                    return Err(unsupported("LIMIT in the subquery of IN, which MySQL does not run"));
                }
                self.query(q)
            }
            Expr::Exists { subquery, negated: _ } => {
                self.query(subquery)?;
                // MySQL 8.4 answers `EXISTS (SELECT DISTINCT x FROM t LIMIT 1 OFFSET 1)`, and the
                // same under a `GROUP BY`, as if every row were distinct: it drops the `DISTINCT`
                // of a subquery it only asks for a row, and keeps the `OFFSET`. Which queries it
                // does that to is not followed: none that skips rows is read.
                if skips(subquery) {
                    return Err(unsupported(
                        "OFFSET in the subquery of EXISTS: MySQL 8.4 skips the rows of a subquery whose DISTINCT or \
                         GROUP BY it has dropped",
                    ));
                }
                Ok(())
            }
            Expr::Subquery(q) => self.query(q),
            // `CASE x WHEN v` compares `x` with each `v`, values; `CASE WHEN c` tests `c`.
            Expr::Case { case_token: _, end_token: _, operand, conditions, else_result } => {
                let simple = operand.is_some();
                if let Some(x) = operand {
                    self.expr(x)?;
                }
                for CaseWhen { condition, result } in conditions {
                    if simple {
                        self.expr(condition)?;
                    } else {
                        self.condition(condition)?;
                    }
                    self.expr(result)?;
                }
                else_result.as_mut().map_or(Ok(()), |x| self.expr(x))
            }
            Expr::Like { negated: _, any: false, expr, pattern, escape_char: None } => {
                grouped(expr, "LIKE")?;
                grouped(pattern, "LIKE")?;
                self.expr(expr)?;
                self.expr(pattern)
            }
            Expr::Like { .. } => Err(unsupported("LIKE with ESCAPE or ANY")),
            Expr::Function(f) => {
                if let Some(spelled) = self.call(f)? {
                    *e = spelled;
                }
                Ok(())
            }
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

    /// A call: one of the four aggregates, over one argument or `*`, `COALESCE`, or one of four
    /// functions of MySQL that another spelling says whole. `IFNULL(a, b)` is `COALESCE(a, b)`,
    /// `IF(c, a, b)` is `CASE WHEN c THEN a ELSE b END`, `ISNULL(a)` is `a IS NULL`, and `CONCAT`
    /// of two values or more is `||` over them, NULL where one of them is. `Some` is that
    /// spelling, to stand where the call stood. MySQL has its own function for most other names,
    /// and reads none of them here.
    fn call(&self, f: &mut Function) -> Result<Option<Expr>> {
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
        let plain = !star && duplicate_treatment.is_none();
        let admitted = match function.as_str() {
            "COUNT" => (star && duplicate_treatment.is_none()) || (!star && args.len() == 1),
            "SUM" | "MIN" | "MAX" => !star && args.len() == 1,
            "COALESCE" => plain && !args.is_empty(),
            "IFNULL" => plain && args.len() == 2,
            "IF" => plain && args.len() == 3,
            "ISNULL" => plain && args.len() == 1,
            // Of one value MySQL's is the value as a string, named after the call.
            "CONCAT" => plain && args.len() >= 2,
            _ => {
                return Err(unsupported(format!(
                    "the function {function}: the MySQL dialect reads COUNT, SUM, MIN, MAX, COALESCE, IFNULL, IF, \
                     ISNULL and CONCAT"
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
        for (i, arg) in args.iter_mut().enumerate() {
            match arg {
                // `IF` tests its first argument.
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) if function == "IF" && i == 0 => self.condition(x)?,
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => self.expr(x)?,
                FunctionArg::Unnamed(FunctionArgExpr::Wildcard) if star => {}
                _ => return Err(unsupported(format!("{function} over a named argument or `t.*`"))),
            }
        }
        if function == "IFNULL" {
            *name = ObjectName(vec![ObjectNamePart::Identifier(Ident::new("COALESCE"))]);
        }
        if !matches!(function.as_str(), "IF" | "ISNULL" | "CONCAT") {
            return Ok(None);
        }
        // The call's values, each admitted above, for the spelling that takes its place.
        let mut values: Vec<Expr> = std::mem::take(args)
            .into_iter()
            .filter_map(|arg| match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => Some(x),
                _ => None,
            })
            .collect();
        let internal = || unsupported(format!("internal: {function} over another number of values than it was read with"));
        let spelled = match function.as_str() {
            "IF" => {
                let [condition, result, otherwise] = <[Expr; 3]>::try_from(values).map_err(|_| internal())?;
                Expr::Case {
                    case_token: AttachedToken::empty(),
                    end_token: AttachedToken::empty(),
                    operand: None,
                    conditions: vec![CaseWhen { condition, result }],
                    else_result: Some(Box::new(otherwise)),
                }
            }
            "ISNULL" => Expr::IsNull(Box::new(values.pop().ok_or_else(internal)?)),
            _ => values
                .into_iter()
                .reduce(|left, right| Expr::BinaryOp {
                    left: Box::new(left),
                    op: BinaryOperator::StringConcat,
                    right: Box::new(right),
                })
                .ok_or_else(internal)?,
        };
        Ok(Some(Expr::Nested(Box::new(spelled))))
    }
}

/// Whether MySQL reads `e` as a condition, in parentheses or not: a comparison, `<=>`, a test
/// (`IS`, `IN`, `BETWEEN`, `LIKE`, `EXISTS`), `AND`, `OR`, `NOT`, `TRUE` or `FALSE`. Anything else
/// but `NULL` is a value to it, a condition only where it is tested ([`as_condition`]).
fn is_condition(e: &Expr) -> bool {
    use BinaryOperator::*;
    match e {
        Expr::Nested(x) => is_condition(x),
        Expr::BinaryOp { op, .. } => matches!(op, And | Or | Eq | NotEq | Lt | LtEq | Gt | GtEq | Spaceship),
        Expr::UnaryOp { op: UnaryOperator::Not, .. } => true,
        Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::IsTrue(_)
        | Expr::IsNotTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsNotFalse(_)
        | Expr::IsDistinctFrom(..)
        | Expr::IsNotDistinctFrom(..)
        | Expr::Between { .. }
        | Expr::In { .. }
        | Expr::Exists { .. }
        | Expr::Like { .. } => true,
        Expr::Value(v) => matches!(v.value, SqlValue::Boolean(_)),
        _ => false,
    }
}

/// Whether `e` is `NULL`, in parentheses or not: the one value that is the same as a condition.
fn is_null(e: &Expr) -> bool {
    match e {
        Expr::Nested(x) => is_null(x),
        Expr::Value(v) => matches!(v.value, SqlValue::Null),
        _ => false,
    }
}

/// Refuse a condition that is the operand of `operator` without parentheses, as the parser handed
/// it on. The two grammars bind `=`, `IS`, `IN`, `BETWEEN`, `LIKE` and `<=>` alike in the chains
/// that were probed, and not by one table: this reader does not lean on either. In parentheses, or
/// standing whole (`EXISTS (…)`, `TRUE`), a condition is one operand whoever groups the rest.
/// `NOT EXISTS (…)` does not stand whole: the parser folds the `NOT` into the node before it looks
/// at the operator after it, so it reads `NOT EXISTS (q) IS NULL` as `(NOT EXISTS (q)) IS NULL`,
/// and MySQL's `NOT` takes the whole of `EXISTS (q) IS NULL`.
fn grouped(e: &Expr, operator: &str) -> Result<()> {
    if matches!(e, Expr::Nested(_) | Expr::Exists { negated: false, .. } | Expr::Value(_)) || !is_condition(e) {
        return Ok(());
    }
    Err(unsupported(format!(
        "the condition {e} as an operand of {operator} without parentheses: MySQL may group it otherwise than the \
         parser; write it in parentheses"
    )))
}

/// `c`, a condition where MySQL reads a value: the integer MySQL makes of it, 1 where it holds, 0
/// where it does not, and NULL where it is neither. `TRUE` and `FALSE` are 1 and 0.
fn as_integer(c: Expr) -> Expr {
    let number = |n: &str| Expr::Value(SqlValue::Number(n.to_string(), false).into());
    let mut inner = &c;
    while let Expr::Nested(x) = inner {
        inner = x;
    }
    if let Expr::Value(v) = inner {
        if let SqlValue::Boolean(b) = v.value {
            return number(if b { "1" } else { "0" });
        }
    }
    let not = Expr::UnaryOp { op: UnaryOperator::Not, expr: Box::new(Expr::Nested(Box::new(c.clone()))) };
    Expr::Nested(Box::new(Expr::Case {
        case_token: AttachedToken::empty(),
        end_token: AttachedToken::empty(),
        operand: None,
        conditions: vec![CaseWhen { condition: c, result: number("1") }, CaseWhen { condition: not, result: number("0") }],
        else_result: Some(Box::new(Expr::Value(SqlValue::Null.into()))),
    }))
}

/// `v`, a value where MySQL reads a condition: true where it is not 0. A string or a date MySQL
/// converts to a number first, and the plan check refuses that comparison with 0.
fn as_condition(v: Expr) -> Expr {
    Expr::Nested(Box::new(Expr::BinaryOp {
        left: Box::new(v),
        op: BinaryOperator::NotEq,
        right: Box::new(Expr::Value(SqlValue::Number("0".to_string(), false).into())),
    }))
}

/// Refuse `TRUE` or `FALSE` as a whole key of `clause`. To MySQL it is the constant there, and the
/// number it is elsewhere would be a position in the select list.
fn truth_as_key(key: &Expr, clause: &str) -> Result<()> {
    let mut inner = key;
    while let Expr::Nested(x) = inner {
        inner = x;
    }
    if matches!(inner, Expr::Value(v) if matches!(v.value, SqlValue::Boolean(_))) {
        return Err(unsupported(format!(
            "{inner} as a key of {clause}: MySQL reads it as a constant, and the number it is elsewhere as a position"
        )));
    }
    Ok(())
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

const NOT_A_COUNT: &str = "LIMIT or OFFSET of anything but a whole number MySQL reads (digits, below 2^64)";

/// Whether `text` is a count as MySQL reads one after `LIMIT` or `OFFSET`: digits and nothing
/// else, a number below 2^64. One past that is a syntax error there.
fn is_count(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) && text.parse::<u64>().is_ok()
}

/// Whether `q` skips rows: an `OFFSET` other than 0 on the query, or on a query that is its whole
/// body or a side of its set operation.
fn skips(q: &Query) -> bool {
    fn body(b: &SetExpr) -> bool {
        match b {
            SetExpr::Query(q) => skips(q),
            SetExpr::SetOperation { left, right, .. } => body(left) || body(right),
            _ => false,
        }
    }
    let zero = |e: &Expr| matches!(e, Expr::Value(v) if matches!(&v.value, SqlValue::Number(n, false) if n.bytes().all(|b| b == b'0')));
    let own = match &q.limit_clause {
        None => false,
        Some(LimitClause::LimitOffset { offset: None, .. }) => false,
        Some(LimitClause::LimitOffset { offset: Some(Offset { value, .. }), .. }) => !zero(value),
        Some(LimitClause::OffsetCommaLimit { .. }) => true,
    };
    own || body(&q.body)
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
        Expr::BinaryOp { left, right, .. } | Expr::IsNotDistinctFrom(left, right) => {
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
/// `ORDER BY`, and there in MySQL's order where one table of the query has the name at most; that
/// case is `whole`, and it is left to the lowering, which refuses a name two tables have
/// ([`crate::scope::Scope::try_resolve`]).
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
///
/// # The digits of a second
///
/// A `DATETIME(n)` keeps `n` digits of a second's fraction, and a value with more is not one the
/// column holds. Where MySQL looks such a value up by a key on the column it rounds it to the
/// column's digits first: over `x DATETIME, KEY (x)`, `x = TIMESTAMP '2020-01-01 00:00:00.5'`
/// finds the row of `00:00:01`. The plan's type for all of them is one `TIMESTAMP`, so the digits
/// of a date and time are followed in the same two counts, `frac` and `least` (and no `int`), and
/// two that are not constants are compared only where both keep one known number of them.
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

/// What the columns of a pair are declared to hold, taken together: what a plan's type does not
/// say of a column, and MySQL acts on.
///
/// Of the `DECIMAL` columns and of the `DATETIME` columns, the [`Digits`] of all of them. And what
/// every column of a kind holds, whichever it is: the digits of an integer column, the digits
/// before the point of a `DECIMAL` column, the characters of a string column. A constant within
/// those is one the column holds as it is written ([`Plan::held`]). And the characters the longest
/// string column holds (`longest`), which no string read off a column is longer than.
#[derive(Clone, Copy, Debug)]
struct Declared {
    decimal: Digits,
    seconds: Digits,
    integer: u32,
    whole: u32,
    chars: u32,
    longest: u32,
}

impl Declared {
    /// No column at all.
    const NONE: Declared = Declared {
        decimal: Digits::NONE,
        seconds: Digits::NONE,
        integer: u32::MAX,
        whole: u32::MAX,
        chars: u32::MAX,
        longest: 0,
    };

    fn with(self, other: Declared) -> Declared {
        Declared {
            decimal: self.decimal.either(other.decimal),
            seconds: self.seconds.either(other.seconds),
            integer: self.integer.min(other.integer),
            whole: self.whole.min(other.whole),
            chars: self.chars.min(other.chars),
            longest: self.longest.max(other.longest),
        }
    }
}

thread_local! {
    /// What the columns of the pair [`read`] last read on this thread are declared to hold, for
    /// [`check_plan`]: the plan says `REAL` of every `DECIMAL`, and `TIMESTAMP` of every
    /// `DATETIME`.
    static DECLARED: Cell<Declared> = const { Cell::new(Declared::NONE) };
}

/// Whether a date may be the zero date, `0000-00-00`, and of what column: one a `DATE` or a
/// `DATETIME` column holds where `INSERT IGNORE` put it there, under the default `sql_mode` too.
///
/// MySQL reads it as a date in most places and as NULL in three. `IS NULL` finds it in a column
/// declared `NOT NULL`. Where a scalar subquery returns it into an expression (a comparison,
/// `COALESCE`, `MIN`, an `ORDER BY` key), the expression reads NULL, though the same subquery as a
/// select item gives the date, and so does a join on the same rows. And where `MIN` or `MAX`
/// takes it, a comparison of what a `CASE` or `COALESCE` returns of that value (and an `IF` or
/// `IFNULL`, which [`read`] spells as them) reads NULL on some
/// of MySQL's paths and the date on others: `HAVING CASE WHEN TRUE THEN MIN(d) END < DATE
/// '2000-01-01'` holds of no group whose least `d` is the zero date, and the same `CASE` as a
/// select item, or under `IS NULL`, is the date. It does so through a derived table, whose
/// condition MySQL moves into the query under it, and the result of a grouped query differs with
/// the keys of its table. The aggregate compared without a `CASE`, and a `CASE` over a column,
/// read the date ([`Read::summed`]).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Zero {
    No,
    Nullable,
    NotNull,
}

/// What the columns an expression can name may hold: the digits of the widest decimal among them
/// (the columns the plan types `REAL`), the digits of a second the dates and times among them
/// keep (the ones it types `TIMESTAMP`), whether one of them is a `DATE` or a `DATETIME`, and
/// one declared `NOT NULL`, the characters the longest string among them may have, and the
/// characters of the longest that MySQL may compute once ([`Read::once`]).
///
/// The plan names a column by its position, in its source or in a query further out, and this
/// check does not follow positions. It takes every decimal in sight to be the widest one, of a
/// scale that is known only where all of them have one, every date in sight to be of a
/// `NOT NULL` column if one is, and the value of `MIN` or `MAX` if one is, and every string in
/// sight to be as long as the longest, and one MySQL computes once if any is. That refuses more
/// than it must, and never less.
#[derive(Clone, Copy, Debug)]
struct Sight {
    digits: Digits,
    seconds: Digits,
    zero: Zero,
    /// Whether a date among them may be the zero date as the value of `MIN` or `MAX`
    /// ([`Read::summed`]).
    summed: bool,
    /// Whether one of them may be a column of a `UNION` that removes duplicates
    /// ([`Read::deduped`]).
    deduped: bool,
    /// 0 where none of them is a string.
    chars: u32,
    /// 0 where none of them is a string MySQL may compute once.
    once: u32,
}

impl Sight {
    /// No column at all.
    const NONE: Sight = Sight {
        digits: Digits::NONE,
        seconds: Digits::NONE,
        zero: Zero::No,
        summed: false,
        deduped: false,
        chars: 0,
        once: 0,
    };

    fn with(self, other: Sight) -> Sight {
        Sight {
            digits: self.digits.either(other.digits),
            seconds: self.seconds.either(other.seconds),
            zero: self.zero.max(other.zero),
            summed: self.summed || other.summed,
            deduped: self.deduped || other.deduped,
            chars: self.chars.max(other.chars),
            once: self.once.max(other.once),
        }
    }
}

/// A value as the check follows it: its kind, the digits it may have where it is a number or a
/// date and time, where it is a date, whether it may be the zero date of a column, and where it is
/// a string, the characters it may have at most.
///
/// # The length of a string
///
/// `CONCAT` is NULL to MySQL where its result would be longer than `max_allowed_packet`, 64 MB on
/// the reference server, and the plan's `||` is the whole string. A column holds 65,535 bytes at
/// most ([`TEXT_BYTES`]), so it takes a `CONCAT` of a `CONCAT`, ten deep through derived tables, or
/// one over a thousand values, to get there. The check follows characters, as an upper bound: a
/// `TEXT` may have 65,535 of them, of one byte each, and a `||` whose result may have more than
/// [`CONCAT_CHARS`], 16 MB where each is four bytes, is refused. That refuses a `CONCAT` that
/// doubles a `TEXT` seven times, which is 8 MB at most.
#[derive(Clone, Copy, Debug)]
struct Read {
    kind: Kind,
    digits: Digits,
    zero: Zero,
    /// Of a date that may be the zero date, whether it may be the value of `MIN` or `MAX`, of the
    /// query it stands in or of one under it ([`Zero`]): a `CASE` or `COALESCE` that returns such
    /// a date is refused.
    summed: bool,
    /// Whether the value may be a column of a `UNION` that removes duplicates, or of a query over
    /// one: a null test of such a column is read only as a condition of its own
    /// ([`Plan::clause`]).
    deduped: bool,
    chars: u32,
    /// Of a string, the characters it may have where MySQL may compute it once, before it reads
    /// a row of the query the value stands in, and 0 where it never does: the length of a string
    /// the query spells, the most a subquery returns, and of a column what the query under it
    /// put there. A column of a table is read with its row. MySQL computes a subquery once
    /// where it names no column of the queries around it, which is not followed: every
    /// subquery counts. And it puts the query of a derived table in the place of the table, so
    /// `d.c` is the string that `(SELECT g, s, 'abcdefgh' AS c FROM k) d` spells.
    once: u32,
}

/// The characters a `||` may make: at four bytes each, a quarter of the 64 MB at which MySQL's
/// `CONCAT` is NULL.
const CONCAT_CHARS: u32 = 1 << 22;

impl Read {
    const WHOLE: Read = Read {
        kind: Kind::Number,
        digits: Digits::WHOLE,
        zero: Zero::No,
        summed: false,
        deduped: false,
        chars: 0,
        once: 0,
    };

    fn of(kind: Kind) -> Read {
        Read { kind, digits: Digits::default(), zero: Zero::No, summed: false, deduped: false, chars: 0, once: 0 }
    }

    /// A string of `chars` characters at most, and of `once` where MySQL may compute it once.
    fn text(chars: u32, once: u32) -> Read {
        Read { chars, once, ..Read::of(Kind::Text) }
    }

    /// What a column of type `ty` that holds this value adds to the columns in sight.
    fn seen(self, ty: Type) -> Sight {
        let none = Digits::NONE;
        let (digits, seconds) = match ty {
            Type::Real => (self.digits, none),
            Type::Timestamp => (none, self.digits),
            _ => (none, none),
        };
        // A string column counts as one character at least, so that 0 says there is none.
        let (chars, once) = if ty == Type::Varchar { (self.chars.max(1), self.once) } else { (0, 0) };
        Sight { digits, seconds, zero: self.zero, summed: self.summed, deduped: self.deduped, chars, once }
    }

    /// The value one of `self` and `other`, of one kind, may be: a branch of a `CASE`, an
    /// argument of `COALESCE`.
    fn or(self, other: Read) -> Read {
        Read {
            kind: self.kind,
            digits: self.digits.of_both(other.digits),
            zero: self.zero.max(other.zero),
            summed: self.summed || other.summed,
            deduped: self.deduped || other.deduped,
            chars: self.chars.max(other.chars),
            once: self.once.max(other.once),
        }
    }
}

/// Admit the plan `input`, lowered from a pair [`read`] admitted, and mark it as MySQL's.
///
/// The second list of the module docs. It reads the plan as the provers do ([`crate::ir`]) and
/// follows each expression by what it is: a value, of one [`Kind`], or a condition. A condition is
/// a comparison, a null test, `LIKE`, `EXISTS`, `IN`, or `AND`, `OR` and `NOT` over conditions, and
/// stands only where one is read: in a filter, in a join, in the `WHEN` of a `CASE`. MySQL has no
/// such thing: there a comparison is the integer 1 or 0 and any number is a condition. The two
/// readings agree while a condition is only ever read as one. [`read`] writes out each place where
/// the pair crosses them, so a condition used as a value, or a value used as a condition, that
/// still reaches this check is refused.
///
/// Beside its kind, a value is followed by what the plan does not state and MySQL acts on: the
/// digits a number may have and its scale, the digits of a second a date and time keeps
/// ([`Digits`]), whether a date may be the zero date of a column ([`Zero`]), and the characters a
/// string may have, in all and where MySQL may compute it once ([`Read::once`]).
///
/// # Two values in a comparison
///
/// MySQL compares two values as the values they are where it reads both and compares them. Where
/// it reads one of them off a key (a lookup, a range, the least or the greatest value under a
/// bound, one row for each group) it converts the other to the key's type first, and several of
/// those paths keep the converted value where the conversion changed it: `2.5` rounded for an
/// `INT`, a string cut to the length of a `VARCHAR(5)`, a number past the type's range, a second's
/// fraction rounded for a `DATETIME`. Which path it takes is its optimizer's choice, so the same
/// comparison, written `BETWEEN` and written `>= AND <=`, can return two results. A comparison is
/// therefore read where no conversion can change a value ([`Plan::met`]): between two values that
/// are not constants, of one scale where they are numbers and of one number of digits of a second
/// where they are dates and times; and between a column and a constant that every column of that
/// kind in the pair holds as written ([`Plan::held`]).
///
/// A string is a constant to MySQL in more places than the plan has one: a subquery it runs once,
/// and a column of a derived table whose query spells the string, since MySQL reads that query in
/// the table's place. Over `s VARCHAR(3), KEY (g, s)`, `SELECT DISTINCT g … WHERE s IN
/// ((SELECT w FROM e WHERE id = 3), 'abd')` loses the group of `'abd'` where the subquery's string
/// has more than three characters. So a column is compared with a string MySQL may compute once
/// only where no string column of the pair is shorter than that string may be ([`Plan::cut`]).
/// A number or a date computed once is compared as the value it is on those paths.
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
    /// What the pair's columns are declared to hold, taken together.
    declared: Declared,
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
const ACROSS_SECONDS: &str = "two dates and times that are not known to keep the same digits of a second (a DATETIME \
                              and a DATETIME(6), say): where MySQL looks one up by a key on the other, it rounds it to \
                              the key's digits";
const NOT_HELD: &str = "a constant that not every such column of the pair holds as written (2.5 for an INT, a string \
                        longer than a VARCHAR(5), a second's fraction for a DATETIME): where MySQL reads the column off \
                        a key, it converts the constant to the column's type first, and keeps what it rounded or cut";
const NOT_HELD_ONCE: &str = "a string MySQL may compute once (a subquery, a CASE over one, a column a derived table \
                             spells) that may be longer than some string column of the pair holds: where MySQL \
                             reads the column off a key, it cuts the string to the column's length first, as it \
                             does a constant";
const NO_TABLE: &str = "a subquery that reads no table: MySQL puts what it selects in the subquery's place, and that is \
                        followed only where the subquery is `(SELECT x)` and nothing more";
const ZERO_SUBQUERY: &str = "a scalar subquery that returns a DATE or a DATETIME off a column: such a column may hold \
                             the zero date 0000-00-00, which MySQL reads as NULL where the subquery stands in an \
                             expression, and as the date in a select item or a join";
const ZERO_SUMMED: &str = "whose result is a DATE or a DATETIME that may be the value of MIN or MAX over a column: such a \
                           column may hold the zero date 0000-00-00, and where MySQL compares what a CASE, IF, \
                           COALESCE or IFNULL returns of an aggregate's zero date it reads NULL on some paths and the \
                           date on others";
const NULLED: &str = "a derived table or WITH query on the side of an outer join that may be NULL, with a column that \
                      is neither a column of the query under it nor NULL (a constant, `n + 1`, a CASE): MySQL merges \
                      such a query into the one around it, folds what it can of the column to a constant (`1 + 1`, \
                      `n IS NULL` of a NOT NULL `n`, a literal it joins on), and on a row the join fills with NULL \
                      reads that constant, not NULL";
const DEDUPED: &str = "over a column of a UNION that removes duplicates, or of a query over one, other than as a \
                       condition of its own in a WHERE, an ON or a HAVING (`x IS NULL OR x = 0`): MySQL removes the \
                       duplicates by a key on the union's columns, and reads `IS NULL OR =` off that key as one row at \
                       most, though the NULL and the value may be two";

/// Whether MySQL holds two numbers of these digits at one type without cutting either: both are
/// of one scale, and that scale is known. Of two dates and times: both keep one known number of
/// digits of a second.
fn one_scale(a: Digits, b: Digits) -> bool {
    matches!((a.scale(), b.scale()), (Some(x), Some(y)) if x == y)
}

/// The one row of no columns a `SELECT` with no `FROM` reads.
fn no_table(r: &Relation) -> bool {
    matches!(r, Relation::Values { schema, content } if schema.is_empty() && content.len() == 1)
}

/// Whether `r` reads no table at all.
fn tableless(r: &Relation) -> bool {
    match r {
        Relation::Scan(_) => false,
        Relation::Values { .. } => true,
        Relation::Distinct(source)
        | Relation::Filter { source, .. }
        | Relation::Project { source, .. }
        | Relation::Group { source, .. }
        | Relation::Sort { source, .. } => tableless(source),
        Relation::Join { left, right, .. } => tableless(left) && tableless(right),
        Relation::Union(sides)
        | Relation::Except(sides)
        | Relation::Intersect(sides)
        | Relation::IntersectAll(sides)
        | Relation::ExceptAll(sides) => sides.iter().all(|side| tableless(side)),
    }
}

/// What MySQL reads in the place of `e`. Of `(SELECT x)`, with no `FROM` and nothing more, that is
/// `x`: it puts the expression where the subquery stands, so `(SELECT 2.5)` is the constant and
/// `(SELECT t.v)` the column. The lowering makes one row of values of the first and a projection
/// of no table of the second.
fn bare(e: &ir::Expr) -> &ir::Expr {
    let ir::Expr::Subquery { operator, operand, query, .. } = e else { return e };
    if operator != "$SCALAR_QUERY" || !operand.is_empty() {
        return e;
    }
    match &**query {
        Relation::Project { source, target } if no_table(source) => match target.as_slice() {
            [x] => bare(x),
            _ => e,
        },
        Relation::Values { schema, content } if schema.len() == 1 => match content.as_slice() {
            [row] => row.first().map_or(e, bare),
            _ => e,
        },
        _ => e,
    }
}

/// Whether `e` is a value the query spells: a literal, or an operation over literals.
fn constant(e: &ir::Expr) -> bool {
    match bare(e) {
        ir::Expr::Literal { .. } => true,
        ir::Expr::Cast { operand, .. } => constant(operand),
        ir::Expr::Call { operand, .. } => operand.iter().all(constant),
        ir::Expr::Column { .. } | ir::Expr::Subquery { .. } => false,
    }
}

/// Whether `e` holds a subquery over no table other than [`bare`]'s: MySQL puts a constant or a
/// column in the place of those too (`(SELECT 2.5 LIMIT 1)`, `(SELECT t.v UNION SELECT t.v)`), and
/// which of the two is not followed.
fn murky(e: &ir::Expr) -> bool {
    match bare(e) {
        ir::Expr::Column { .. } | ir::Expr::Literal { .. } => false,
        ir::Expr::Cast { operand, .. } => murky(operand),
        ir::Expr::Call { operand, .. } => operand.iter().any(murky),
        ir::Expr::Subquery { operand, query, .. } => tableless(query) || operand.iter().any(murky),
    }
}

/// Whether MySQL may read `e` off a key: a column, as far as the plan says. A value the query
/// computes (`v + 0`, `COALESCE(v, 0)`, a subquery over a table) is in no key, and MySQL compares
/// it with a constant as the two values they are.
fn stored(e: &ir::Expr) -> bool {
    match bare(e) {
        ir::Expr::Column { .. } => true,
        ir::Expr::Cast { operand, .. } => stored(operand),
        ir::Expr::Literal { .. } | ir::Expr::Call { .. } | ir::Expr::Subquery { .. } => false,
    }
}

/// Admit `r`, the side of an outer join that may be NULL. MySQL merges a derived table or a `WITH`
/// query into the query around it where it can, and folds what it can of a column of it to a
/// constant: `1 + 1`, `-1`, `CONCAT('a', 'b')`, `n IS NULL` of a `NOT NULL` `n`, and a literal
/// where it joins on the column or looks it up. On a row the join fills with NULL it then reads
/// the constant, not NULL: in `WHERE`, in `HAVING`, in the `ON` of a later join, in `IN` and
/// `EXISTS`. `t LEFT JOIN (SELECT k, 1 + 1 AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL` loses
/// every row of `t` no `u` matches. Which columns it folds is its optimizer's business, so a query
/// it merges here selects columns and NULL only. It does not merge a query that groups or removes
/// duplicates, has a `LIMIT`, is a set operation or reads no table. The plan writes a grouping's select list as a
/// projection over it where the list is more than its keys and aggregates, and the select list of
/// a query over a grouped derived table alike, so such a projection is held to the rule too.
fn nulled(r: &Relation) -> Result<()> {
    let column = |e: &ir::Expr| match e {
        ir::Expr::Column { .. } => true,
        ir::Expr::Literal { value, .. } => value == "NULL",
        ir::Expr::Cast { operand, .. } => matches!(&**operand, ir::Expr::Literal { value, .. } if value == "NULL"),
        ir::Expr::Call { .. } | ir::Expr::Subquery { .. } => false,
    };
    match r {
        Relation::Project { source, .. } if no_table(source) => Ok(()),
        Relation::Project { source, target } => match target.iter().all(column) {
            true => nulled(source),
            false => refuse(NULLED),
        },
        Relation::Filter { source, .. } | Relation::Sort { source, offset: None, limit: None, .. } => nulled(source),
        Relation::Join { left, right, .. } => nulled(left).and_then(|()| nulled(right)),
        Relation::Scan(_)
        | Relation::Values { .. }
        | Relation::Group { .. }
        | Relation::Sort { .. }
        | Relation::Distinct(_)
        | Relation::Union(_)
        | Relation::Except(_)
        | Relation::Intersect(_)
        | Relation::IntersectAll(_)
        | Relation::ExceptAll(_) => Ok(()),
    }
}

/// How wide a constant is, as the query spells it: the digits of a number before its point and
/// after it (of a date and time, the digits of its second's fraction), the characters of a string.
#[derive(Clone, Copy, Debug, Default)]
struct Width {
    int: u32,
    frac: u32,
    chars: u32,
}

impl Width {
    fn of(digits: Digits) -> Width {
        Width { int: digits.int, frac: digits.frac, chars: 0 }
    }

    fn or(self, other: Width) -> Width {
        Width { int: self.int.max(other.int), frac: self.frac.max(other.frac), chars: self.chars.max(other.chars) }
    }
}

/// The width of the constant `e`, an upper bound; `None` of one whose width is not followed.
fn width(e: &ir::Expr) -> Option<Width> {
    let chars = |s: &str| Width { chars: s.chars().count() as u32, ..Width::default() };
    let widest = |es: &mut dyn Iterator<Item = &ir::Expr>| {
        let mut all = Width::default();
        for e in es {
            all = all.or(width(e)?);
        }
        Some(all)
    };
    match bare(e) {
        ir::Expr::Literal { value, .. } if value.eq_ignore_ascii_case("NULL") => Some(Width::default()),
        ir::Expr::Literal { value, ty: Type::Integer | Type::Real } => Some(Width::of(Digits::of(value))),
        ir::Expr::Literal { value, ty: Type::Varchar } => Some(chars(value)),
        ir::Expr::Literal { .. } | ir::Expr::Column { .. } | ir::Expr::Subquery { .. } => None,
        ir::Expr::Cast { operand, .. } => width(operand),
        ir::Expr::Call { operator, operand, .. } => match (operator.as_str(), operand.as_slice()) {
            ("q_numeric", [ir::Expr::Literal { value, ty: Type::Varchar }]) => Some(Width::of(Digits::of(value))),
            ("q_conv_varchar_date", [ir::Expr::Literal { .. }]) => Some(Width::default()),
            ("q_conv_varchar_timestamp", [ir::Expr::Literal { value, ty: Type::Varchar }]) => {
                Some(Width { frac: fraction(value), ..Width::default() })
            }
            // `CONCAT` of two constants, and the string `null`, which the lowering spells in two
            // halves.
            ("||", [a, b]) => Some(Width { chars: width(a)?.chars + width(b)?.chars, ..Width::default() }),
            ("-", [x]) => width(x),
            ("+" | "-", [a, b]) => {
                let w = width(a)?.or(width(b)?);
                Some(Width { int: w.int + 1, ..w })
            }
            ("*", [a, b]) => {
                let (x, y) = (width(a)?, width(b)?);
                Some(Width { int: x.int + y.int, frac: x.frac + y.frac, chars: 0 })
            }
            ("CASE", branches) if branches.len() >= 3 && branches.len() % 2 == 1 => {
                let (otherwise, whens) = branches.split_last().expect("checked: at least three");
                widest(&mut whens.chunks(2).map(|when| &when[1]).chain([otherwise]))
            }
            ("COALESCE", [_, ..]) => widest(&mut operand.iter()),
            _ => None,
        },
    }
}

/// The digits of a second's fraction in a date and time [`is_datetime`] admitted.
fn fraction(text: &str) -> u32 {
    text.split_once('.').map_or(0, |(_, fraction)| fraction.len() as u32)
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
                let zero = schema
                    .types
                    .iter()
                    .enumerate()
                    .filter(|(_, ty)| matches!(ty, Type::Date | Type::Timestamp))
                    .map(|(j, _)| if not_null(j) { Zero::NotNull } else { Zero::Nullable })
                    .max()
                    .unwrap_or(Zero::No);
                let has = |ty: Type, digits: Digits| if schema.types.contains(&ty) { digits } else { Digits::NONE };
                // Of a string column where no table was read with one, which is not expected, any
                // length.
                let chars = match (schema.types.contains(&Type::Varchar), self.declared.longest) {
                    (false, _) => 0,
                    (true, 0) => u32::MAX,
                    (true, longest) => longest,
                };
                Ok(Sight {
                    digits: has(Type::Real, self.declared.decimal),
                    seconds: has(Type::Timestamp, self.declared.seconds),
                    zero,
                    summed: false,
                    deduped: false,
                    chars,
                    // A column of a table is read with its row.
                    once: 0,
                })
            }
            // How the lowering spells a `UNION` that removes duplicates (`SELECT DISTINCT` is a
            // grouping). MySQL removes them by a key on the union's columns.
            Relation::Distinct(source) => Ok(Sight { deduped: true, ..self.relation(source, outer)? }),
            Relation::Filter { source, condition } => {
                let own = self.relation(source, outer)?;
                self.clause(condition, own.with(outer))?;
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
                match kind {
                    JoinKind::Full => return refuse("a full join"),
                    JoinKind::Left => nulled(right)?,
                    JoinKind::Right => nulled(left)?,
                    JoinKind::Inner => {}
                }
                let own = self.relation(left, outer)?.with(self.relation(right, outer)?);
                self.clause(condition, own.with(outer))?;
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
                    let whole = matches!(bound, ir::Expr::Literal { value, ty: Type::Integer } if is_count(value));
                    if !whole {
                        return refuse(NOT_A_COUNT);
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
            ("MIN" | "MAX", [x]) => {
                let read = self.value(x, sight)?;
                of(Read { summed: read.zero != Zero::No, ..read })
            }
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
            // Of a column with none of its kind in sight, which is not expected, any digits.
            let known = |digits: Digits, any: Digits| if digits == Digits::NONE { any } else { digits };
            let read = match kind_of(ty)? {
                Kind::Number if ty == Type::Integer => Read::WHOLE,
                Kind::Number => {
                    let any = Digits { int: DECIMAL_DIGITS as u32, frac: DECIMAL_SCALE as u32, least: 0 };
                    Read { digits: known(sight.digits, any), ..Read::of(Kind::Number) }
                }
                Kind::Date => Read { zero: sight.zero, summed: sight.summed, ..Read::of(Kind::Date) },
                Kind::DateTime => {
                    let any = Digits { int: 0, frac: 6, least: 0 };
                    let digits = known(sight.seconds, any);
                    Read { digits, zero: sight.zero, summed: sight.summed, ..Read::of(Kind::DateTime) }
                }
                // Of a string with none in sight, which is not expected, any length.
                Kind::Text => Read::text(if sight.chars == 0 { u32::MAX } else { sight.chars }, sight.once),
            };
            Ok(Read { deduped: sight.deduped, ..read })
        };
        match e {
            ir::Expr::Column { ty, .. } => unspelled(*ty, sight),
            ir::Expr::Literal { ty, value } => Ok(match kind_of(*ty)? {
                Kind::Number if *ty == Type::Integer => Read::WHOLE,
                Kind::Number if value.eq_ignore_ascii_case("NULL") => Read::of(Kind::Number),
                Kind::Number => Read { digits: Digits::of(value), ..Read::of(Kind::Number) },
                // A NULL is no string: the lowering spells the string `null` in two halves.
                Kind::Text if value.eq_ignore_ascii_case("NULL") => Read::of(Kind::Text),
                Kind::Text => {
                    let chars = value.chars().count() as u32;
                    Read::text(chars, chars)
                }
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
                    if all.summed {
                        return refuse(format!("a CASE or IF {ZERO_SUMMED}"));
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
                    if all.summed {
                        return refuse(format!("a COALESCE or IFNULL {ZERO_SUMMED}"));
                    }
                    // MySQL takes a COALESCE for NOT NULL where one of its values is (a date
                    // written out, say), and finds the zero date of it with IS NULL, as of a column
                    // declared NOT NULL: `COALESCE(n, DATE '2020-01-01')` in a derived table, over
                    // an `n` that holds `0000-00-00`. So one that may return the zero date is held
                    // to the rule of such a column ([`Plan::null_test`]).
                    if all.zero != Zero::No {
                        all.zero = Zero::NotNull;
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
                    let kept = fraction(value);
                    typed(Read { digits: Digits { int: 0, frac: kept, least: kept }, ..Read::of(Kind::DateTime) })
                }
                // `CONCAT` over two strings, as [`read`] spelled it: NULL where one of them is, to
                // MySQL and in the plan, and of the characters of both. The lowering spells the
                // string `null` with it too ([`crate::types::string_literal`]). Over a number or a
                // date MySQL's `CONCAT` writes the value out by its own rules.
                ("||", [a, b]) => match (self.value(a, sight)?, self.value(b, sight)?) {
                    (x @ Read { kind: Kind::Text, .. }, y @ Read { kind: Kind::Text, .. }) => {
                        let chars = x.chars.saturating_add(y.chars);
                        if chars > CONCAT_CHARS {
                            return refuse(
                                "CONCAT whose result may be longer than MySQL makes a string: past \
                                 max_allowed_packet it is NULL",
                            );
                        }
                        // MySQL computes it once where it does both. A part it reads with a row
                        // adds nothing here, which takes the rest for the whole: more than it is.
                        typed(Read::text(chars, x.once.saturating_add(y.once)))
                    }
                    _ => refuse("CONCAT over a value that is not a string, which MySQL converts to one"),
                },
                (name, _) if CONDITIONS.contains(&name) => refuse(AS_VALUE),
                (name, [x]) if name.starts_with(IMPLICIT) => refuse(converted(x, e)),
                (name, operand) => {
                    refuse(format!("{name} over {} operand(s): not an operation the dialect reads", operand.len()))
                }
            },
            ir::Expr::Subquery { operator, operand, query, .. } if operator == "$SCALAR_QUERY" && operand.is_empty() => {
                let own = self.relation(query, sight)?;
                match self.kinds(query)?.as_slice() {
                    [Kind::Date | Kind::DateTime] if own.zero != Zero::No => refuse(ZERO_SUBQUERY),
                    [_] => {
                        let read = unspelled(e.ty(), own)?;
                        // What a subquery returns is in no key.
                        typed(Read { once: read.chars, deduped: false, ..read })
                    }
                    _ => refuse("internal: a scalar subquery of several columns"),
                }
            }
            ir::Expr::Subquery { .. } => refuse(AS_VALUE),
        }
    }

    /// Admit `e`, the condition of a filter or a join over the columns in `sight`: `WHERE`, `ON`,
    /// `HAVING`. Of its conjuncts, a null test may stand alone over a column of a `UNION` that
    /// removes duplicates, and nowhere else: MySQL removes the duplicates by a key on the union's
    /// columns, and where it reads `x IS NULL OR x = 0` off that key (a `WITH` query named twice,
    /// a `LIMIT`, the `ON` of an outer join, a join on `x = y OR x IS NULL`) it reads one row at
    /// most, though the NULL and the 0 are two. It finds that form in `0 = x OR x IS NULL` and in
    /// `NOT (x IS NOT NULL AND x <> 0)` as well, so a null test of such a column in any other
    /// place is refused.
    fn clause(&self, e: &ir::Expr, sight: Sight) -> Result<()> {
        match e {
            ir::Expr::Call { operator, operand, ty: Type::Boolean } => match (operator.as_str(), operand.as_slice()) {
                ("AND", [_, ..]) => operand.iter().try_for_each(|x| self.clause(x, sight)),
                ("IS NULL" | "IS NOT NULL", [x]) => self.null_test(operator, x, sight, true),
                ("IS NOT DISTINCT FROM" | "IS DISTINCT FROM", [a, b]) => self.compare(operator, a, b, sight, true),
                _ => self.condition(e, sight),
            },
            _ => self.condition(e, sight),
        }
    }

    /// Admit `operator`, `IS NULL` or `IS NOT NULL`, over `x`; `alone` where it is a conjunct of
    /// a filter or a join ([`Plan::clause`]).
    fn null_test(&self, operator: &str, x: &ir::Expr, sight: Sight, alone: bool) -> Result<()> {
        let read = self.value(x, sight)?;
        // In a DATE or DATETIME column declared NOT NULL, `IS NULL` finds the zero date, which
        // `INSERT IGNORE` stores there under the default `sql_mode`. The plan's column is NOT
        // NULL and has no such row. Where MySQL applies this is its optimizer's business
        // (`NOT (d IS NOT NULL)` is one place), so both tests are refused wherever they stand.
        if read.zero == Zero::NotNull {
            return refuse(format!(
                "{operator} over a date where a DATE or DATETIME column is declared NOT NULL: in such a column \
                 MySQL finds the zero date 0000-00-00 with IS NULL"
            ));
        }
        if read.deduped && !alone && stored(x) {
            return refuse(format!("{operator} {DEDUPED}"));
        }
        Ok(())
    }

    /// Admit the comparison `operator` of `a` and `b`; `alone` where it is a conjunct of a filter
    /// or a join ([`Plan::clause`]). `<=>` is a null test where one side is NULL, and MySQL finds
    /// `x <=> NULL OR x = 0` off a union's key as it finds `x IS NULL OR x = 0`, so it stands alone
    /// over such a column as a null test does.
    fn compare(&self, operator: &str, a: &ir::Expr, b: &ir::Expr, sight: Sight, alone: bool) -> Result<()> {
        let (x, y) = (self.value(a, sight)?, self.value(b, sight)?);
        if x.kind != y.kind {
            return refuse(format!(
                "`{operator}` between a {} and a {}: MySQL converts one of them, by its own rules",
                a.ty().name(),
                b.ty().name()
            ));
        }
        let null_safe = matches!(operator, "IS NOT DISTINCT FROM" | "IS DISTINCT FROM");
        if null_safe && !alone && ((x.deduped && stored(a)) || (y.deduped && stored(b))) {
            return refuse(format!("`<=>` {DEDUPED}"));
        }
        self.met(&format!("`{operator}`"), (a, x), (b, y))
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
                // Not a conjunct of its own ([`Plan::clause`]).
                ("IS NULL" | "IS NOT NULL", [x]) => self.null_test(operator, x, sight, false),
                // `<=>` and its negation among them: MySQL runs it through a key as it runs `=`.
                ("=" | "<>" | "<" | "<=" | ">" | ">=" | "IS NOT DISTINCT FROM" | "IS DISTINCT FROM", [a, b]) => {
                    self.compare(operator, a, b, sight, false)
                }
                // The order of two strings under a collation the plan does not name
                // ([`crate::collation`]); under this dialect's it is the order of the code points.
                ("q_str_lt" | "q_str_le" | "LIKE", [a, b]) => {
                    match (self.value(a, sight)?, self.value(b, sight)?) {
                        (x @ Read { kind: Kind::Text, .. }, y @ Read { kind: Kind::Text, .. }) => {
                            let what = if operator == "LIKE" { "LIKE" } else { "a comparison" };
                            self.met(what, (a, x), (b, y))
                        }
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
                        for ((x, read), ty) in operand.iter().zip(&left).zip(query.output_types(self.schemas)) {
                            if murky(x) {
                                return refuse(format!("IN over {NO_TABLE}"));
                            }
                            let column = match ty {
                                Some(Type::Real) => own.digits,
                                Some(Type::Timestamp) => own.seconds,
                                _ => Digits::WHOLE,
                            };
                            match read.kind {
                                Kind::Number if !one_scale(read.digits, column) => {
                                    return refuse(format!("IN between a number and a subquery's column, {ACROSS_SCALES}"));
                                }
                                Kind::DateTime if !one_scale(read.digits, column) => {
                                    return refuse(format!(
                                        "IN between a date and time and a subquery's column, {ACROSS_SECONDS}"
                                    ));
                                }
                                // The subquery's column may be one MySQL looks the value up in by
                                // a key.
                                Kind::Text if !constant(x) && read.once > self.declared.chars => {
                                    return refuse(format!("IN between a subquery's column and {NOT_HELD_ONCE}"));
                                }
                                _ => {}
                            }
                            let integer = ty == Some(Type::Integer);
                            if constant(x) && !self.holds(x, read.kind, integer, column) {
                                return refuse(format!("IN between a subquery's column and {NOT_HELD}"));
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

impl Plan<'_> {
    /// Admit a comparison (`what`) of `a` and `b`, two values of one kind: one in which no
    /// conversion MySQL may make of either changes it ([`check_plan`], on two values in a
    /// comparison).
    fn met(&self, what: &str, (a, x): (&ir::Expr, Read), (b, y): (&ir::Expr, Read)) -> Result<()> {
        if murky(a) || murky(b) {
            return refuse(format!("{what} over {NO_TABLE}"));
        }
        match (constant(a), constant(b)) {
            // MySQL computes it once, on the two values.
            (true, true) => Ok(()),
            (true, false) => self.held(what, a, (b, y)),
            (false, true) => self.held(what, b, (a, x)),
            (false, false) => match x.kind {
                Kind::Number if !one_scale(x.digits, y.digits) => refuse(format!("{what} between {ACROSS_SCALES}")),
                Kind::DateTime if !one_scale(x.digits, y.digits) => {
                    refuse(format!("{what} between {ACROSS_SECONDS}"))
                }
                Kind::Text if self.cut(a, y) || self.cut(b, x) => {
                    refuse(format!("{what} between a column and {NOT_HELD_ONCE}"))
                }
                _ => Ok(()),
            },
        }
    }

    /// Whether MySQL may cut a string to the length of `column` before it compares the two:
    /// `column` is one it may read off a key, and the string, read as `value`, one it may compute
    /// once ([`Read::once`]: a subquery over a table, a `CASE` over an `EXISTS`, a column a
    /// derived table spells) and longer than some string column of the pair holds. Between two
    /// values that both change from row to row, two columns of two lengths in a join, MySQL
    /// compares the values.
    fn cut(&self, column: &ir::Expr, value: Read) -> bool {
        stored(column) && value.once > self.declared.chars
    }

    /// Admit a comparison of the constant `c` with `other`, which is not one: with a value the
    /// query computes, or with a column that holds the constant as it is written.
    fn held(&self, what: &str, c: &ir::Expr, (other, read): (&ir::Expr, Read)) -> Result<()> {
        // The integer under a decimal the lowering reads it as is the column to MySQL.
        let mut column = bare(other);
        while let ir::Expr::Cast { operand, .. } = column {
            column = bare(operand);
        }
        if !stored(other) || self.holds(c, read.kind, column.ty() == Type::Integer, read.digits) {
            return Ok(());
        }
        refuse(format!("{what} between a column and {NOT_HELD}"))
    }

    /// Whether every column of `kind` the pair declares holds the constant `c` as written: an
    /// integer column where `integer`, else a `DECIMAL`; `digits` are the ones the column may have.
    fn holds(&self, c: &ir::Expr, kind: Kind, integer: bool, digits: Digits) -> bool {
        width(c).is_some_and(|w| match kind {
            Kind::Number if integer => w.frac == 0 && w.int <= self.declared.integer,
            Kind::Number => w.frac <= digits.least && w.int <= self.declared.whole,
            Kind::DateTime => w.frac <= digits.least,
            Kind::Text => w.chars <= self.declared.chars,
            Kind::Date => true,
        })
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
const CONDITIONS: [&str; 19] = [
    "=", "<>", "<", "<=", ">", ">=", "AND", "OR", "NOT", "IS NULL", "IS NOT NULL", "IS TRUE", "IS NOT TRUE", "LIKE",
    "q_str_lt", "q_str_le", "IN", "IS NOT DISTINCT FROM", "IS DISTINCT FROM",
];
