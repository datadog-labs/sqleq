// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Every statement of a text, or an error: the one way this crate asks sqlparser for statements.
//!
//! sqlparser's own loop (`Parser::parse_statements`, and `Parser::parse_sql`, which calls it) stops
//! at an unquoted `END` that stands where a statement should have ended, and returns the statements
//! before it with no error. The rule is there for a caller that parses the body of a
//! `BEGIN … END` block, and this crate is not one. To it the stop is text dropped without a word:
//! PostgreSQL and MySQL both take `end` for a column label, so `SELECT 1 end FROM t` is
//! `SELECT 1 AS "end" FROM t`, one row for each row of `t`, and the loop read `SELECT 1` and
//! nothing after it. That was one plan with `SELECT 1`, and a proof of two queries that differ
//! (#420). A statement after the cut went with it.
//!
//! [`to_the_end`] is that loop without the stop: a token left over after a statement is an error,
//! whatever the token. Nothing in the crate calls sqlparser's two methods, which `clippy.toml`
//! disallows, so that a new reader of SQL text cannot bring the cut back.

use sqlparser::ast::Statement;
use sqlparser::dialect::Dialect;
use sqlparser::parser::{Parser, ParserError};
use sqlparser::tokenizer::Token;

/// The statements `parser` has yet to read, all of them: each one ends at a `;` or at the end of
/// the text, and anything else there is an error. Empty statements between `;` are skipped, as
/// sqlparser's loop skips them.
pub(crate) fn to_the_end(parser: &mut Parser) -> Result<Vec<Statement>, ParserError> {
    let mut statements = Vec::new();
    loop {
        while parser.consume_token(&Token::SemiColon) {}
        if parser.peek_token().token == Token::EOF {
            return Ok(statements);
        }
        statements.push(parser.parse_statement()?);
        match parser.peek_token().token {
            Token::SemiColon | Token::EOF => {}
            _ => return parser.expected("end of statement", parser.peek_token()),
        }
    }
}

/// The statements of `sql` under `dialect`: `Parser::parse_sql`, read to the end.
pub(crate) fn sql(dialect: &dyn Dialect, sql: &str) -> Result<Vec<Statement>, ParserError> {
    to_the_end(&mut Parser::new(dialect).try_with_sql(sql)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlparser::dialect::{MySqlDialect, PostgreSqlDialect};

    #[test]
    fn a_word_left_after_a_statement_is_an_error_and_not_the_end() {
        for dialect in [&PostgreSqlDialect {} as &dyn Dialect, &MySqlDialect {}] {
            // The cut: sqlparser's loop returns `SELECT 1` for each of these.
            for text in ["SELECT 1 end FROM t", "SELECT a FROM t; SELECT 1 end FROM t; SELECT 2", "SELECT 1 END"] {
                let e = sql(dialect, text).expect_err(text);
                assert!(e.to_string().contains("end of statement"), "{text}: {e}");
            }
        }
    }

    #[test]
    fn what_the_loop_read_before_is_read_as_before() {
        for dialect in [&PostgreSqlDialect {} as &dyn Dialect, &MySqlDialect {}] {
            for (text, n) in [
                ("", 0),
                (";;", 0),
                ("SELECT 1", 1),
                ("SELECT 1;", 1),
                (";SELECT 1;; SELECT 2;", 2),
                ("SELECT CASE WHEN a THEN 1 END FROM t; SELECT 1 AS \"end\" FROM t", 2),
                ("SELECT 1 AS end FROM t", 1),
            ] {
                let ours = sql(dialect, text).unwrap_or_else(|e| panic!("{text}: {e}"));
                assert_eq!(ours.len(), n, "{text}");
                // The same statements sqlparser's own loop gives where it reads to the end.
                #[allow(clippy::disallowed_methods)]
                let theirs = Parser::parse_sql(dialect, text).unwrap();
                assert_eq!(ours, theirs, "{text}");
            }
            assert!(sql(dialect, "SELECT 1 SELECT 2").is_err());
        }
    }
}
