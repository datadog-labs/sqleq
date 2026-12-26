// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The statement as Postgres's lexer sees it: tokens with their byte ranges.
//!
//! A regular expression over raw SQL cannot tell `$1` from the same two characters inside a string
//! literal, or `now()` in a query from `'now()'` in a comment. The tokenizer can, so the questions
//! whose answers decide a verdict — which placeholders a statement has, which functions it calls,
//! where a clock is read — are answered here or on the parse, and the remaining text-level patterns
//! run over [`mask`]ed text, in which literals and comments no longer hold anything to match.

use sqlparser::dialect::{Dialect, MySqlDialect, PostgreSqlDialect, SQLiteDialect};
use sqlparser::tokenizer::{Location, Span, Token, TokenWithSpan, Tokenizer, Whitespace};

/// One token and the byte range `start..end` it spans in the statement.
#[derive(Clone, Debug)]
pub struct Tok {
    pub token: Token,
    pub start: usize,
    pub end: usize,
    /// The tokenizer's own location, for handing the token back to a parser.
    pub span: Span,
}

impl Tok {
    /// The token as the parser takes it.
    pub fn with_span(&self) -> TokenWithSpan {
        TokenWithSpan {
            token: self.token.clone(),
            span: self.span,
        }
    }

    /// Whitespace and comments: what separates tokens rather than being one.
    pub fn is_blank(&self) -> bool {
        matches!(self.token, Token::Whitespace(_))
    }

    /// A literal whose *contents* are data, never SQL.
    fn is_literal(&self) -> bool {
        is_literal_token(&self.token)
    }

    fn is_comment(&self) -> bool {
        matches!(
            self.token,
            Token::Whitespace(Whitespace::SingleLineComment { .. })
                | Token::Whitespace(Whitespace::MultiLineComment(_))
        )
    }
}

/// Every quoted-string form the tokenizer knows: a literal whose contents are data, never SQL.
pub fn is_literal_token(t: &Token) -> bool {
    matches!(
        t,
        Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::TripleSingleQuotedString(_)
            | Token::TripleDoubleQuotedString(_)
            | Token::DollarQuotedString(_)
            | Token::SingleQuotedByteStringLiteral(_)
            | Token::DoubleQuotedByteStringLiteral(_)
            | Token::TripleSingleQuotedByteStringLiteral(_)
            | Token::TripleDoubleQuotedByteStringLiteral(_)
            | Token::SingleQuotedRawStringLiteral(_)
            | Token::DoubleQuotedRawStringLiteral(_)
            | Token::TripleSingleQuotedRawStringLiteral(_)
            | Token::TripleDoubleQuotedRawStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::QuoteDelimitedStringLiteral(_)
            | Token::NationalQuoteDelimitedStringLiteral(_)
            | Token::EscapedStringLiteral(_)
            | Token::UnicodeStringLiteral(_)
            | Token::HexStringLiteral(_)
    )
}

/// Tokenize `sql` with the crate's dialect, every token carrying its byte range, or `None` if the
/// tokenizer rejects it (an unterminated literal, say).
pub fn lex(sql: &str) -> Option<Vec<Tok>> {
    lex_or_why(sql).ok()
}

/// [`lex`], with the tokenizer's message when it rejects `sql`.
///
/// The tokenizer reports 1-based line and *character* columns; tokens arrive in source order, so
/// one forward walk converts them all.
pub fn lex_or_why(sql: &str) -> Result<Vec<Tok>, String> {
    lex_with(&PostgreSqlDialect {}, sql)
}

/// [`lex_or_why`], with the tokenizer of `dialect`.
fn lex_with(dialect: &dyn Dialect, sql: &str) -> Result<Vec<Tok>, String> {
    let tokens = Tokenizer::new(dialect, sql)
        .tokenize_with_location()
        .map_err(|e| e.to_string())?;
    let mut cur = Cursor::new(sql);
    let mut out = Vec::with_capacity(tokens.len());
    for t in tokens {
        if matches!(t.token, Token::EOF) {
            continue;
        }
        let misplaced = || format!("cannot place the token {} in the text", t.token);
        let start = cur.seek(t.span.start).ok_or_else(misplaced)?;
        let end = cur.seek(t.span.end).ok_or_else(misplaced)?;
        out.push(Tok {
            token: t.token,
            start,
            end,
            span: t.span,
        });
    }
    Ok(out)
}

/// The tokens that are not whitespace or comments.
pub fn significant(sql: &str) -> Option<Vec<Tok>> {
    lex(sql).map(|ts| ts.into_iter().filter(|t| !t.is_blank()).collect())
}

/// `sql` with the contents of every string literal and every comment replaced by spaces, byte for
/// byte, so a byte offset into the result is the same offset into `sql`. The quotes of a literal
/// stay, so a pattern that expects a literal in some position still finds one there. `None` if the
/// tokenizer rejects the statement.
pub fn mask(sql: &str) -> Option<String> {
    let mut bytes = sql.as_bytes().to_vec();
    for t in lex(sql)? {
        let (from, to) = if t.is_literal() {
            // Keep the delimiting byte at each end; everything between is data.
            (t.start + 1, t.end.saturating_sub(1))
        } else if t.is_comment() {
            (t.start, t.end)
        } else {
            continue;
        };
        for b in bytes.iter_mut().take(to).skip(from) {
            *b = b' ';
        }
    }
    // Only ASCII spaces were written, and only over whole literal or comment bodies, whose bytes
    // are entire characters; any multi-byte character inside one became that many spaces.
    String::from_utf8(bytes).ok()
}

/// Converts the tokenizer's (line, char column) locations to byte offsets, in one forward pass.
struct Cursor<'a> {
    sql: &'a str,
    line: u64,
    col: u64,
    byte: usize,
}

impl<'a> Cursor<'a> {
    fn new(sql: &'a str) -> Self {
        Cursor {
            sql,
            line: 1,
            col: 1,
            byte: 0,
        }
    }

    /// Advance to `l` and return its byte offset; `None` for a location behind the cursor, past the
    /// end, or the `0:0` "no location" sqlparser reports for a synthetic token.
    fn seek(&mut self, l: Location) -> Option<usize> {
        if l.line == 0 || l.column == 0 || (l.line, l.column) < (self.line, self.col) {
            return None;
        }
        while (self.line, self.col) < (l.line, l.column) {
            let c = self.sql[self.byte..].chars().next()?;
            self.byte += c.len_utf8();
            if c == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        Some(self.byte)
    }
}

/// [`lex_or_why`], refusing the tokens where sqlparser's tokenizer and Postgres's lexer may read
/// different text as a literal or a comment, and so would cut a statement or a list elsewhere:
/// - an operator that runs into `--` or `/*`: Postgres ends the operator there and reads a comment
///   (`a >-- x; y` is `a >` and a comment), sqlparser makes it one operator and reads the `;`;
/// - a backslash in `X'…'`: no escape to Postgres, an escaped quote to sqlparser;
/// - a dollar-quote tag that starts with a digit, which Postgres reads as a parameter (`$1$`);
/// - any other `$` placeholder than `$` and digits, which Postgres may read as the start of a
///   dollar-quoted body whose tag sqlparser does not take for one (`$€$`), or rejects.
pub fn lex_as_postgres(sql: &str) -> Result<Vec<Tok>, String> {
    let toks = lex_or_why(sql)?;
    for t in &toks {
        let text = &sql[t.start..t.end];
        let why = match &t.token {
            Token::CustomBinaryOperator(op) if op.contains("--") || op.contains("/*") => {
                format!("the operator `{op}` runs into a comment, where Postgres ends it")
            }
            Token::HexStringLiteral(_) if text.contains('\\') => {
                "a backslash in an X'…' string, which Postgres does not read as an escape"
                    .to_string()
            }
            Token::DollarQuotedString(d) => match d.tag.as_deref() {
                Some(tag) if tag.starts_with(|c: char| c.is_ascii_digit()) => {
                    format!("the dollar-quote tag `${tag}$`, which Postgres reads as a parameter")
                }
                _ => continue,
            },
            Token::Placeholder(p)
                if p.strip_prefix('$')
                    .is_some_and(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit())) =>
            {
                format!("`{p}`, which Postgres does not read as a parameter")
            }
            _ => continue,
        };
        return Err(why);
    }
    Ok(toks)
}

/// The statements of `src`, in order, cut where Postgres cuts them: at each `;` the tokenizer reads
/// as one, so a `;` inside a string literal (`E'…'` with its backslash escapes too), a quoted
/// identifier, a dollar-quoted body or a comment (`/* … */` ones nest) ends nothing; and, as psql
/// does, only at a `;` outside parentheses (a rule's actions are a parenthesised list of statements)
/// and outside the `BEGIN ATOMIC … END` body of a `CREATE FUNCTION` or `CREATE PROCEDURE`.
///
/// Each statement is the text from its first token to its last, so a caller's `CREATE` test sees
/// the keyword rather than the `--` line above it, and text that is only comments is no statement.
/// `Err` with the tokenizer's message when it rejects `src`, never a guess: cut by a cruder rule,
/// one statement becomes two, and a refutation can be made of the pieces.
///
/// File mode splits a pair file with it, [`crate::fuzz::schema`] the DDL it cannot parse whole, and
/// `PREPARE` is handed a side only when it is one statement by it.
///
/// The frontend has a splitter built the same way (`crate::split`). This one is a copy on
/// purpose: sqleq-fuzz is an oracle independent of the frontend, and does not depend on it. The
/// table `tests/data/statement_splits.json` holds the two to the same cuts.
pub fn split_statements(src: &str) -> Result<Vec<&str>, String> {
    let toks = lex_as_postgres(src)?;
    let mut out = Vec::new();
    let mut st = Statement::default();
    for t in toks.iter().filter(|t| !t.is_blank()) {
        if matches!(t.token, Token::SemiColon) && st.depth == 0 && st.begins == 0 {
            out.extend(st.span.map(|(s, e)| &src[s..e]));
            st = Statement::default();
            continue;
        }
        st.read(&t.token);
        st.span = Some(st.span.map_or((t.start, t.end), |(s, _)| (s, t.end)));
    }
    out.extend(st.span.map(|(s, e)| &src[s..e]));
    Ok(out)
}

/// The tokens of `sql` as MySQL 8.4 reads it under its default `sql_mode`: a backslash escapes in a
/// string, `"…"` is a string, `` `…` `` an identifier, `#` and `-- ` start a comment and a
/// `/* … */` one does not nest. `Err` where sqlparser's tokenizer and MySQL's lexer may read
/// different text as SQL, so that a statement could be cut, or read, otherwise than MySQL does:
/// - `/*! … */`: MySQL runs what is inside, or not, by the version number that follows the `!`;
///   sqlparser reads it as SQL whatever the number. And `/*+ … */`, an optimizer hint, which is a
///   comment to sqlparser and can set a session variable for the statement (`SET_VAR`). Either
///   is looked for in the text, so one spelled inside a string literal is refused as well;
/// - a dollar-quoted string, which MySQL has none of: `$` is a letter of an identifier there;
/// - `--` before a space that is not ASCII (a no-break space, say). To MySQL `--` starts a comment
///   only before an ASCII space or control character, and those two dashes are two minus signs;
///   sqlparser takes any Unicode space, and would read the rest of the line as a comment.
pub fn lex_as_mysql(sql: &str) -> Result<Vec<Tok>, String> {
    if sql.contains("/*!") {
        return Err("`/*! … */`, which MySQL runs or skips by its version number".to_string());
    }
    if sql.contains("/*+") {
        return Err("`/*+ … */`, an optimizer hint, which can set a session variable".to_string());
    }
    let toks = lex_with(&MySqlDialect {}, sql)?;
    for t in &toks {
        match &t.token {
            Token::DollarQuotedString(_) => {
                return Err("a `$…$` string, which MySQL does not have".to_string());
            }
            Token::Whitespace(Whitespace::SingleLineComment { comment, prefix })
                if prefix == "--" && comment.chars().next().is_some_and(|c| !c.is_ascii()) =>
            {
                return Err("`--` before a space that is not ASCII, which starts no comment in MySQL".to_string());
            }
            _ => {}
        }
    }
    Ok(toks)
}

/// The statements of `src`, in order, cut where MySQL cuts them ([`lex_as_mysql`]): at each `;`
/// outside a string, a quoted identifier, a comment and parentheses. Each statement is the text
/// from its first token to its last, as [`split_statements`] gives it.
///
/// A statement whose body is a compound statement (`CREATE PROCEDURE … BEGIN … END`, a trigger, an
/// event) holds a `;` after each statement in the body, and where its body ends is not read here:
/// `Err` for a `CREATE` with a `BEGIN` outside parentheses, never a guess at the cut.
pub fn split_statements_mysql(src: &str) -> Result<Vec<&str>, String> {
    let toks = lex_as_mysql(src)?;
    let mut out = Vec::new();
    let mut span: Option<(usize, usize)> = None;
    let mut depth = 0usize;
    let mut creates = false;
    for t in toks.iter().filter(|t| !t.is_blank()) {
        match &t.token {
            Token::SemiColon if depth == 0 => {
                out.extend(span.take().map(|(s, e)| &src[s..e]));
                creates = false;
                continue;
            }
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            Token::Word(w) if w.quote_style.is_none() => {
                if span.is_none() {
                    creates = w.value.eq_ignore_ascii_case("create");
                } else if creates && depth == 0 && w.value.eq_ignore_ascii_case("begin") {
                    return Err("a `CREATE` with a `BEGIN … END` body, which is not cut here".to_string());
                }
            }
            _ => {}
        }
        span = Some(span.map_or((t.start, t.end), |(s, _)| (s, t.end)));
    }
    out.extend(span.map(|(s, e)| &src[s..e]));
    Ok(out)
}

/// The tokens of `sql` as SQLite reads it: a quote is doubled inside a string and nothing else
/// escapes it, `"…"`, `` `…` `` and `[…]` are names, `--` starts a comment whatever follows it and
/// a `/* … */` one does not nest. `Err` where sqlparser's tokenizer and SQLite's may read
/// different text as SQL, so that a statement could be cut, or read, otherwise than SQLite does:
/// - a string with a letter before its quote that sqlparser reads as part of the literal (`N'…'`,
///   and any other such form): to SQLite the letter is a name and the string follows it;
/// - a dollar-quoted string, which SQLite has none of: `$` there starts a parameter's name;
/// - a byte order mark outside a string, a name in quotes and a comment: SQLite reads it as a
///   space wherever it stands, and sqlparser as a letter of a name.
pub fn lex_as_sqlite(sql: &str) -> Result<Vec<Tok>, String> {
    let toks = lex_with(&SQLiteDialect {}, sql)?;
    for t in &toks {
        match &t.token {
            Token::DollarQuotedString(_) => {
                return Err("a `$…$` string, which SQLite does not have".to_string());
            }
            Token::SingleQuotedString(_) | Token::HexStringLiteral(_) => {}
            other if is_literal_token(other) => {
                return Err(format!(
                    "`{}`: a string with a letter before its quote, which SQLite reads as a name and a string",
                    sql[t.start..t.end].chars().take(24).collect::<String>()
                ));
            }
            Token::Word(w) if w.quote_style.is_none() && w.value.contains('\u{feff}') => {
                return Err("a byte order mark inside the statement, which SQLite reads as a space".to_string());
            }
            _ => {}
        }
    }
    Ok(toks)
}

/// The statements of `src`, in order, cut where SQLite cuts them ([`lex_as_sqlite`]): at each `;`
/// outside a string, a quoted name and a comment. Each statement is the text from its first token
/// to its last, as [`split_statements`] gives it. SQLite ends a statement at a `;` inside
/// parentheses too, and calls what it is left with a syntax error; the cut here is made there as
/// well, so that each piece is one SQLite is handed whole.
///
/// The body of a `CREATE TRIGGER` holds a `;` after each of its statements, and where it ends is
/// not read here: `Err` for a `CREATE` with a `BEGIN` after it, never a guess at the cut.
pub fn split_statements_sqlite(src: &str) -> Result<Vec<&str>, String> {
    let toks = lex_as_sqlite(src)?;
    let mut out = Vec::new();
    let mut span: Option<(usize, usize)> = None;
    let mut creates = false;
    for t in toks.iter().filter(|t| !t.is_blank()) {
        match &t.token {
            Token::SemiColon => {
                out.extend(span.take().map(|(s, e)| &src[s..e]));
                creates = false;
                continue;
            }
            Token::Word(w) if w.quote_style.is_none() => {
                if span.is_none() {
                    creates = w.value.eq_ignore_ascii_case("create");
                } else if creates && w.value.eq_ignore_ascii_case("begin") {
                    return Err("a `CREATE` with a `BEGIN … END` body, which is not cut here".to_string());
                }
            }
            _ => {}
        }
        span = Some(span.map_or((t.start, t.end), |(s, _)| (s, t.end)));
    }
    out.extend(span.map(|(s, e)| &src[s..e]));
    Ok(out)
}

/// What psql (`psqlscan.l`) tracks about the statement it is reading, to tell whether a `;` ends it.
#[derive(Default)]
struct Statement {
    span: Option<(usize, usize)>,
    /// Open parentheses.
    depth: usize,
    /// Open `BEGIN` (and, inside one, `CASE`) blocks of a routine body.
    begins: usize,
    /// How many words the statement has had, and the first letter of each of its first four that
    /// is `create`, `or`, `replace`, `function` or `procedure` (0 for any other word).
    words: usize,
    heads: [u8; 4],
}

impl Statement {
    fn read(&mut self, t: &Token) {
        match t {
            Token::LParen => self.depth += 1,
            Token::RParen => self.depth = self.depth.saturating_sub(1),
            // A quoted identifier is no keyword, to psql as to Postgres.
            Token::Word(w) if w.quote_style.is_none() => {
                let w = w.value.to_ascii_lowercase();
                if let Some(h) = self.heads.get_mut(self.words) {
                    *h = match w.as_str() {
                        "create" | "or" | "replace" | "function" | "procedure" => w.as_bytes()[0],
                        _ => 0,
                    };
                }
                self.words += 1;
                // `CREATE [OR REPLACE] FUNCTION|PROCEDURE`, whose body may be `BEGIN ATOMIC … END`
                // with a `;` after each statement in it.
                let h = self.heads;
                let routine = h[0] == b'c'
                    && (matches!(h[1], b'f' | b'p')
                        || (h[1] == b'o' && h[2] == b'r' && matches!(h[3], b'f' | b'p')));
                if routine && self.depth == 0 {
                    match w.as_str() {
                        "begin" => self.begins += 1,
                        // `CASE` ends in `END` too; it matters only inside a `BEGIN`.
                        "case" if self.begins > 0 => self.begins += 1,
                        "end" => self.begins = self.begins.saturating_sub(1),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_ranges_cover_each_token_exactly() {
        let sql = "SELECT 'é$1', \"x\" -- c $2\nFROM t WHERE a = $3";
        let toks = lex(sql).unwrap();
        for t in &toks {
            let text = &sql[t.start..t.end];
            match &t.token {
                Token::Placeholder(p) => assert_eq!(text, p),
                Token::SingleQuotedString(s) => assert_eq!(text, format!("'{s}'")),
                _ => {}
            }
        }
        let ph: Vec<&str> = toks
            .iter()
            .filter(|t| matches!(t.token, Token::Placeholder(_)))
            .map(|t| &sql[t.start..t.end])
            .collect();
        assert_eq!(ph, vec!["$3"]);
    }

    /// The inputs `tests/data/statement_splits.json` holds, and how each is cut, or that it is an
    /// error: the table the frontend's splitter is held to as well.
    #[test]
    fn the_shared_table_of_cuts() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../tests/data/statement_splits.json")).unwrap();
        assert!(cases.len() > 30);
        for c in &cases {
            let (why, sql) = (c["why"].as_str().unwrap(), c["sql"].as_str().unwrap());
            match (split_statements(sql), c.get("statements")) {
                (Ok(got), Some(want)) => {
                    let want: Vec<&str> = want
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|s| s.as_str().unwrap())
                        .collect();
                    assert_eq!(got, want, "{why}: {sql:?}");
                }
                (Err(_), None) if c["error"] == true => {}
                (got, _) => panic!("{why}: {sql:?} gave {got:?}"),
            }
        }
    }

    /// The shape of `examples/*.sql`: a comment above the DDL used to hide `CREATE` from the
    /// classifier, so the schema was counted as a third query and the file was rejected.
    #[test]
    fn leading_comment_does_not_hide_the_keyword() {
        let src = "-- Schema for the pair.\ncreate table \"t\" (\"id\" INTEGER);\n\
                   -- A: one way\nSELECT 1;\n-- B: the other\nSELECT 1;\n";
        let stmts = split_statements(src).unwrap();
        assert_eq!(stmts.len(), 3);
        assert!(stmts[0].to_uppercase().starts_with("CREATE"));
        assert_eq!(stmts[1], "SELECT 1");
        assert_eq!(stmts[2], "SELECT 1");
    }

    /// MySQL's lexical rules, where they differ from Postgres's: each of these would be cut
    /// elsewhere, or not at all, by the Postgres reading.
    #[test]
    fn mysql_statements_are_cut_as_mysql_cuts_them() {
        let cut = |src: &'static str| split_statements_mysql(src).unwrap();
        // A backslash escapes the quote, in either kind of string, and `"…"` is a string.
        assert_eq!(cut(r#"SELECT 'it\'s; one'; SELECT 2"#), [r#"SELECT 'it\'s; one'"#, "SELECT 2"]);
        assert_eq!(cut(r#"SELECT "a\"; b"; SELECT 2"#), [r#"SELECT "a\"; b""#, "SELECT 2"]);
        assert_eq!(cut("SELECT `a;b` FROM t; SELECT 2"), ["SELECT `a;b` FROM t", "SELECT 2"]);
        // `#` starts a comment; `--` does only before whitespace, so `1--1; SELECT 2` is two.
        assert_eq!(cut("SELECT 1 # one; still one\n; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        assert_eq!(cut("SELECT 1--1; SELECT 2"), ["SELECT 1--1", "SELECT 2"]);
        assert_eq!(cut("SELECT 1 -- one; still one\n; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        // A comment ends at the first `*/`.
        assert_eq!(cut("SELECT 1 /* a /* b */; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        // Parentheses hold a `;` no statement of this engine has, and a table's columns their own.
        assert_eq!(
            cut("CREATE TABLE t (`begin` INT, c INT); SELECT c FROM t"),
            ["CREATE TABLE t (`begin` INT, c INT)", "SELECT c FROM t"]
        );
    }

    #[test]
    fn mysql_text_that_may_be_read_two_ways_is_refused() {
        for src in [
            "SELECT /*!90000 1, */ 2",
            "SELECT /*+ SET_VAR(sql_mode = '') */ 1",
            "CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END",
            "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.a = 1; END",
            "SELECT 'unterminated",
            // To MySQL the two dashes are minus signs, and `DROP TABLE t` a second statement.
            "SELECT 1 --\u{a0}x ; DROP TABLE t",
        ] {
            assert!(split_statements_mysql(src).is_err(), "{src}");
        }
        // The comments MySQL reads as comments hide what they hide there.
        for src in ["SELECT 1 -- x ; y", "SELECT 1 --\tx ; y", "SELECT 1 # x ; y", "SELECT 1 /* ; */"] {
            assert_eq!(split_statements_mysql(src).unwrap().len(), 1, "{src}");
        }
    }

    /// SQLite's lexical rules, where they differ from the other two: nothing escapes in a
    /// string, a name is in double quotes, backticks or brackets, and a statement ends at a `;`
    /// whatever parentheses are open.
    #[test]
    fn sqlite_statements_are_cut_as_sqlite_cuts_them() {
        let cut = |src: &'static str| split_statements_sqlite(src).unwrap();
        // A backslash is a character, and a quote is doubled.
        assert_eq!(cut(r"SELECT 'a\'; SELECT 2"), [r"SELECT 'a\'", "SELECT 2"]);
        assert_eq!(cut("SELECT 'it''s; one'; SELECT 2"), ["SELECT 'it''s; one'", "SELECT 2"]);
        assert_eq!(cut(r#"SELECT "a;b", `c;d`, [e;f] FROM t; SELECT 2"#), [r#"SELECT "a;b", `c;d`, [e;f] FROM t"#, "SELECT 2"]);
        // `--` starts a comment whatever follows it, `#` does not, and `/* … */` does not nest.
        assert_eq!(cut("SELECT 1 --x; still one\n; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        assert_eq!(cut("SELECT 1--1; SELECT 2\n; SELECT 3"), ["SELECT 1", "SELECT 3"]);
        assert_eq!(cut("SELECT 1 /* a /* b */; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        // And one that is not closed runs to the end of the text, which SQLite takes.
        assert_eq!(cut("SELECT 1; SELECT 2 /* to the end; of it"), ["SELECT 1", "SELECT 2"]);
        assert_eq!(cut("  ;; SELECT 1 ;\n;"), ["SELECT 1"]);
        assert_eq!(cut("CREATE TABLE t (\"begin\" INT, [end] INT); SELECT 1"), ["CREATE TABLE t (\"begin\" INT, [end] INT)", "SELECT 1"]);
        // A `;` inside parentheses ends the statement all the same, as it does to SQLite.
        assert_eq!(cut("SELECT (1; 2)"), ["SELECT (1", "2)"]);
        // A word with a letter of another script is one word.
        assert_eq!(cut("SELECT é FROM t; SELECT 2"), ["SELECT é FROM t", "SELECT 2"]);
    }

    #[test]
    fn sqlite_text_that_may_be_read_two_ways_is_refused() {
        for src in [
            "SELECT 'unterminated",
            "SELECT \"unterminated",
            "CREATE TRIGGER g AFTER INSERT ON t BEGIN DELETE FROM t; END",
            "create trigger g after insert on t begin select 1; end",
            // A byte order mark inside a statement is a space to SQLite and a letter here.
            "SELECT a\u{feff}b FROM t",
        ] {
            assert!(split_statements_sqlite(src).is_err(), "{src}");
        }
        // `BEGIN` is a word like any other outside a `CREATE`.
        assert_eq!(split_statements_sqlite("SELECT begin FROM t; SELECT 2").unwrap().len(), 2);
        let toks = lex_as_sqlite("SELECT x'41', 'a' -- c").unwrap();
        assert_eq!(toks.iter().filter(|t| t.is_literal()).count(), 2);
        assert_eq!(toks.iter().filter(|t| t.is_comment()).count(), 1);
    }

    #[test]
    fn mask_blanks_literals_and_comments_in_place() {
        let sql = "SELECT 'a$1b', x /* $2 */ FROM t -- $3\nWHERE y = $4";
        let m = mask(sql).unwrap();
        assert_eq!(m.len(), sql.len());
        assert_eq!(m.matches('$').count(), 1, "{m}");
        assert!(m.contains("'    '"), "{m}");
        assert!(m.ends_with("y = $4"));
    }
}
