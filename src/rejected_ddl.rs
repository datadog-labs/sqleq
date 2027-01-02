// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! What a raw-DDL statement the parser rejected may have done to the catalog, read off its first
//! words.
//!
//! Raw DDL is parsed one statement at a time, and a statement sqlparser cannot read is reported
//! rather than read (`pgddl::parse_reporting`). While the catalog read nothing but `CREATE TABLE`,
//! losing another statement cost nothing. It reads what follows a `CREATE TABLE` now, and losing one
//! of those can be unsound: pg_dump's `ALTER TABLE … ALTER COLUMN id ADD GENERATED … (SEQUENCE NAME
//! …)` leaves an identity column read as one with no default, and a rejected `DROP INDEX
//! CONCURRENTLY` a key the database no longer has.
//!
//! So a rejected statement is read as far as its head names what it touches, and only ever as a loss
//! of facts about that, which costs proofs and cannot make one. A head that names nothing readable
//! loses the facts of everything of its kind.

use sqlparser::ast::{Ident, ObjectName, ObjectNamePart};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::tokenizer::{Span, Token, Tokenizer};

/// One loss of facts a rejected statement may have caused, read by `catalog::build`.
#[derive(Clone, Debug, PartialEq)]
pub enum Rejection {
    /// `CREATE TABLE` or `CREATE VIEW` of this name: a relation whose columns are not known.
    Created(ObjectName),
    /// The same, of a `TEMP` or `TEMPORARY` one: a relation the session finds by its bare name
    /// before any other of that name.
    CreatedTemp(ObjectName),
    /// `ALTER TABLE` of this table in a way that may change its columns: they are not known.
    Altered(ObjectName),
    /// `ALTER TABLE … ALTER COLUMN c ADD GENERATED` or `SET DEFAULT`: the column's default may be a
    /// function of the row's position.
    Default(ObjectName, Ident),
    /// `CREATE TABLE … INHERITS (p)` or `ALTER TABLE … INHERIT p`: a scan of `p` reads another
    /// table's rows too.
    Inherited(ObjectName),
    /// `CREATE TRIGGER … ON t`, or a rule on `t` for an event other than `SELECT`: DML on the table
    /// may store or touch other rows than it writes.
    Trigger(ObjectName),
    /// `ALTER INDEX`: the index's key may be gone.
    Index(ObjectName),
    /// `CREATE [UNIQUE] INDEX … ON [ONLY] t`: no loss, and no key either, but the statement names
    /// its table, by a qualified name where it wrote one (`Catalog::also`). Whether it says
    /// `UNIQUE`: such an index holds the table's rows to something the reader did not read
    /// (`catalog::Stated`).
    IndexOn(ObjectName, bool),
    /// A statement that holds the rows of this table to something the reader did not read: an
    /// `ALTER TABLE … ADD CONSTRAINT` or `… SET NOT NULL` the parser rejects, and the partition an
    /// `ATTACH PARTITION` names, whose rows are within its bound from then on. No fact is lost, and
    /// none is read either (`catalog::Stated`).
    Constrained(ObjectName),
    /// `ALTER TABLE parent ATTACH PARTITION partition`, as (parent, partition): from then on a
    /// statement that alters the parent alters the partition with it (`catalog::Builder::attached`).
    Attached(ObjectName, ObjectName),
    /// The same, of a table whose name is not readable: any of them may be the one.
    ConstrainedAny,
    /// `CREATE DOMAIN` the parser rejects: a column of this type may be held to the domain's
    /// `NOT NULL` or `CHECK`.
    CreatedDomain(ObjectName),
    /// `ALTER DOMAIN`: the domain's default may have changed.
    Domain(ObjectName),
    /// A statement of one of these kinds whose name is not readable: every table, index, domain or
    /// trigger.
    AnyTable,
    AnyIndex,
    AnyDomain,
    AnyTrigger,
    /// A statement that sets the search path, or the role whose schema leads it: from here on a
    /// bare name is looked up in an order this reader does not follow.
    SearchPath,
}

/// The first two words of `sql`, a statement the parser rejected, upper-cased: what kind of
/// statement it is. Comments before and between them are skipped. Of text that does not even
/// tokenize, the words are the ones blanks cut.
pub fn head(sql: &str) -> [Option<String>; 2] {
    let words: Vec<String> = match Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() {
        Ok(toks) => toks
            .into_iter()
            .filter(|t| !matches!(t, Token::Whitespace(_)))
            .take(2)
            .map_while(|t| match t {
                Token::Word(w) if w.quote_style.is_none() => Some(w.value.to_ascii_uppercase()),
                _ => None,
            })
            .collect(),
        Err(_) => sql.split_whitespace().take(2).map(|w| w.trim_end_matches(';').to_ascii_uppercase()).collect(),
    };
    let mut words = words.into_iter();
    [words.next(), words.next()]
}

/// The words of `sql`, a statement the parser rejected, upper-cased and one blank apart, its
/// comments left out: what a phrase is looked up in where no reader knows the clause it is in
/// (`catalog::Elsewhere`). `None` for text that does not tokenize, which may say anything.
pub(crate) fn words(sql: &str) -> Option<String> {
    let toks = Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize().ok()?;
    let words: Vec<String> =
        toks.iter().filter(|t| !matches!(t, Token::Whitespace(_))).map(|t| t.to_string().to_ascii_uppercase()).collect();
    Some(words.join(" "))
}

/// The losses `sql`, a statement the parser rejected, may have caused.
pub fn read(sql: &str) -> Vec<Rejection> {
    let toks: Vec<Token> = match Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() {
        Ok(t) => t.into_iter().filter(|t| !matches!(t, Token::Whitespace(_))).collect(),
        // Not even its words are readable: its kind is all there is.
        Err(_) => return any_of_kind(sql),
    };
    let mut r = Reader { toks: &toks, i: 0 };
    // `ALTER FOREIGN TABLE` takes `ALTER TABLE`'s operations, `INHERIT` among them.
    let read = if r.words(&["ALTER", "TABLE"]) || r.words(&["ALTER", "FOREIGN", "TABLE"]) {
        r.alter_table()
    } else if r.words(&["ALTER", "INDEX"]) {
        r.skip(&["IF", "EXISTS"]);
        Some(vec![r.name().map_or(Rejection::AnyIndex, Rejection::Index)])
    } else if r.words(&["ALTER", "DOMAIN"]) {
        Some(vec![r.name().map_or(Rejection::AnyDomain, Rejection::Domain)])
    } else if r.words(&["CREATE"]) {
        r.create()
    } else if r.sets_search_path() {
        Some(vec![Rejection::SearchPath])
    } else if let Some(made) = r.select_into() {
        Some(vec![made])
    } else {
        Some(Vec::new())
    };
    read.unwrap_or_else(|| vec![Rejection::AnyTable])
}

/// The refusal of a DDL for a statement that drops, renames or moves something. `what` names the
/// statement by its first words.
pub(crate) fn changes_what_was_declared(what: &str) -> String {
    format!("{what} in the DDL: a statement that drops, renames or moves what the DDL declared is not read")
}

/// The refusal of a DDL for an `ALTER TABLE IF EXISTS`. Whether Postgres ran it turns on whether
/// the name finds a table there, which is not a lookup this reader makes as Postgres does: it
/// reads a qualifier the DDL does not declare as none (#368).
pub(crate) fn runs_only_where_its_table_exists(what: &str) -> String {
    format!("{what} in the DDL: a statement that runs only where its table exists is not read")
}

/// The refusal of a DDL for a statement that runs code, which may do anything a statement can.
fn runs_code(what: &str) -> String {
    format!("{what} in the DDL: a statement that runs code is not read")
}

/// Why a DDL that holds the statement `sql` is not read at all, if it is not: `sql` drops, renames
/// or moves something, or runs code (`DO`, `CALL`), or is an `ALTER TABLE IF EXISTS`.
/// `catalog::build` refuses such a DDL rather than follow what the statement did.
///
/// `sql` is a statement the parser rejected, or the text of one it parsed into a node the catalog
/// looks no closer at. It is read off its words, and errs towards refusing: an `ALTER` with the
/// word `RENAME` outside parentheses is taken for a rename, whatever the word is there.
pub fn unsupported(sql: &str) -> Option<String> {
    // Each token as the unquoted word it is, upper-cased, or as what stands between words. Text
    // that does not tokenize is cut at its blanks, every piece a word.
    let toks: Vec<Result<String, Token>> = match Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() {
        Ok(toks) => toks
            .into_iter()
            .filter(|t| !matches!(t, Token::Whitespace(_)))
            .map(|t| match t {
                Token::Word(w) if w.quote_style.is_none() => Ok(w.value.to_ascii_uppercase()),
                t => Err(t),
            })
            .collect(),
        Err(_) => sql.split_whitespace().map(|w| Ok(w.trim_end_matches(';').to_ascii_uppercase())).collect(),
    };
    let word = |i: usize| toks.get(i).and_then(|t| t.as_deref().ok());
    // The kind of object a `DROP` or an `ALTER` names, and where the words after it start.
    let kind = match (word(1), word(2)) {
        (Some(a @ ("MATERIALIZED" | "FOREIGN")), Some(b)) => (format!("{a} {b}"), 3),
        (Some(a), _) => (a.to_string(), 2),
        (None, _) => (String::new(), 1),
    };
    match word(0)? {
        "DROP" => Some(changes_what_was_declared(format!("DROP {}", kind.0).trim_end())),
        // MySQL's `RENAME TABLE`, which the parser reads.
        "RENAME" => Some(changes_what_was_declared("RENAME")),
        w @ ("DO" | "CALL") => Some(runs_code(w)),
        "ALTER" => {
            let (kind, after) = kind;
            let mut depth = 0i32;
            for (i, t) in toks.iter().enumerate().skip(after) {
                match t {
                    Err(Token::LParen) => depth += 1,
                    Err(Token::RParen) => depth -= 1,
                    Ok(w) if depth == 0 => {
                        let next = word(i + 1);
                        let op = match w.as_str() {
                            "RENAME" => Some("RENAME"),
                            "SET" if next == Some("SCHEMA") => Some("SET SCHEMA"),
                            // `ALTER COLUMN c DROP NOT NULL` and its like drop no object.
                            "DROP" => match next {
                                Some("NOT" | "DEFAULT" | "IDENTITY" | "EXPRESSION") => None,
                                Some("CONSTRAINT") => Some("DROP CONSTRAINT"),
                                Some("COLUMN") => Some("DROP COLUMN"),
                                _ => Some("DROP"),
                            },
                            _ => None,
                        };
                        if let Some(op) = op {
                            return Some(changes_what_was_declared(&format!("ALTER {kind} ... {op}")));
                        }
                    }
                    _ => {}
                }
            }
            let conditional = kind.ends_with("TABLE") && word(after) == Some("IF") && word(after + 1) == Some("EXISTS");
            conditional.then(|| runs_only_where_its_table_exists(&format!("ALTER {kind} IF EXISTS")))
        }
        _ => None,
    }
}

/// What a statement does to a function a query can call ([`function`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionDdl {
    /// `CREATE [OR REPLACE] FUNCTION`.
    Create,
    /// `CREATE [OR REPLACE] AGGREGATE`.
    CreateAggregate,
    /// `ALTER FUNCTION`, `ALTER ROUTINE` or `ALTER AGGREGATE`.
    Alter,
}

/// What `sql`, the text of a DDL statement, does to a function a query can call, and the last
/// part of the function's name as written; `None` for a statement of another kind, and for an
/// `ALTER … OWNER TO`, which changes nothing a call reads. The name is `None` where it is not
/// readable: there is a function, and nothing says which.
///
/// Read off the statement's first words, as [`read`] reads, so that it answers for a statement
/// the parser rejected and for one it parsed into a node nobody looks into. Text that does not
/// tokenize is cut at its blanks, and the name is what stands before the first `(`.
pub fn function(sql: &str) -> Option<(FunctionDdl, Option<String>)> {
    let kind = |create: bool, word: &str| match (create, word) {
        (true, "FUNCTION") => Some(FunctionDdl::Create),
        (true, "AGGREGATE") => Some(FunctionDdl::CreateAggregate),
        (false, "FUNCTION" | "ROUTINE" | "AGGREGATE") => Some(FunctionDdl::Alter),
        _ => None,
    };
    let toks: Vec<Token> = match Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() {
        Ok(t) => t.into_iter().filter(|t| !matches!(t, Token::Whitespace(_))).collect(),
        Err(_) => {
            let words: Vec<&str> = sql.split_whitespace().collect();
            let upper: Vec<String> = words.iter().map(|w| w.to_ascii_uppercase()).collect();
            let (create, at) = match upper.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["CREATE", "OR", "REPLACE", ..] => (true, 3),
                ["CREATE", ..] => (true, 1),
                ["ALTER", ..] => (false, 1),
                _ => return None,
            };
            let kind = kind(create, upper.get(at)?)?;
            let name = words
                .get(at + 1)
                .and_then(|w| w.split('(').next())
                .and_then(|w| w.rsplit('.').next())
                .map(|w| w.trim_matches('"').to_string())
                .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$'));
            return Some((kind, name));
        }
    };
    let mut r = Reader { toks: &toks, i: 0 };
    let create = if r.words(&["CREATE"]) {
        r.skip(&["OR", "REPLACE"]);
        true
    } else if r.words(&["ALTER"]) {
        false
    } else {
        return None;
    };
    let Some(Token::Word(w)) = r.toks.get(r.i) else { return None };
    let kind = kind(create, &w.value.to_ascii_uppercase()).filter(|_| w.quote_style.is_none())?;
    r.i += 1;
    let name = r.name().and_then(|n| n.0.last().and_then(|p| p.as_ident()).map(|id| id.value.clone()));
    // `ALTER FUNCTION f(integer) OWNER TO role`, which a dump writes after every function it
    // creates, changes nothing a call reads. Any other `ALTER` may.
    if kind == FunctionDdl::Alter && name.is_some() {
        let mut depth = 0i32;
        while let Some(t) = r.toks.get(r.i) {
            match t {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ if depth == 0 => break,
                _ => {}
            }
            r.i += 1;
        }
        if r.words(&["OWNER", "TO"]) {
            return None;
        }
    }
    Some((kind, name))
}

/// The loss a statement whose words are not readable may have caused, by the kind its text starts
/// with.
fn any_of_kind(sql: &str) -> Vec<Rejection> {
    let head: Vec<String> = sql
        .split_whitespace()
        .map(str::to_ascii_uppercase)
        .filter(|w| !CREATE_MODIFIERS.contains(&w.as_str()))
        .take(2)
        .collect();
    match head.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["ALTER" | "DROP", "INDEX"] => vec![Rejection::AnyIndex],
        ["ALTER" | "CREATE", "DOMAIN"] => vec![Rejection::AnyDomain],
        ["CREATE", "UNIQUE"] => vec![Rejection::ConstrainedAny],
        ["ALTER" | "DROP", "TABLE"] | ["CREATE", "TABLE" | "VIEW" | "RULE"] => vec![Rejection::AnyTable],
        ["CREATE", "TRIGGER"] => vec![Rejection::AnyTrigger],
        _ => Vec::new(),
    }
}

/// The words that may stand between `CREATE` and `TABLE`, `VIEW`, `TRIGGER` or `RULE`.
const CREATE_MODIFIERS: [&str; 11] = [
    "OR", "REPLACE", "GLOBAL", "LOCAL", "TEMP", "TEMPORARY", "UNLOGGED", "FOREIGN", "MATERIALIZED", "RECURSIVE",
    "CONSTRAINT",
];

struct Reader<'a> {
    toks: &'a [Token],
    i: usize,
}

/// Whether `t` is the unquoted keyword `k`.
fn is_word(t: Option<&Token>, k: &str) -> bool {
    matches!(t, Some(Token::Word(w)) if w.quote_style.is_none() && w.value.eq_ignore_ascii_case(k))
}

impl Reader<'_> {
    /// Consume `ks` if they come next, in order.
    fn words(&mut self, ks: &[&str]) -> bool {
        let all = ks.iter().enumerate().all(|(j, k)| is_word(self.toks.get(self.i + j), k));
        if all {
            self.i += ks.len();
        }
        all
    }

    fn skip(&mut self, ks: &[&str]) {
        self.words(ks);
    }

    fn at(&self, k: &str) -> bool {
        is_word(self.toks.get(self.i), k)
    }

    /// A possibly qualified name, its parts as written.
    fn name(&mut self) -> Option<ObjectName> {
        let mut parts = Vec::new();
        loop {
            let Some(Token::Word(w)) = self.toks.get(self.i) else { return None };
            parts.push(ObjectNamePart::Identifier(Ident {
                value: w.value.clone(),
                quote_style: w.quote_style,
                span: Span::empty(),
            }));
            self.i += 1;
            if self.toks.get(self.i) != Some(&Token::Period) {
                return Some(ObjectName(parts));
            }
            self.i += 1;
        }
    }

    /// Comma-separated names.
    fn names(&mut self) -> Option<Vec<ObjectName>> {
        let mut out = vec![self.name()?];
        while self.toks.get(self.i) == Some(&Token::Comma) {
            self.i += 1;
            out.push(self.name()?);
        }
        Some(out)
    }

    /// Whether a comma follows outside parentheses: an `ALTER TABLE` with more than one operation.
    fn more_than_one(&self) -> bool {
        let mut depth = 0i32;
        for t in &self.toks[self.i..] {
            match t {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                Token::Comma if depth == 0 => return true,
                _ => {}
            }
        }
        false
    }

    /// The parent of each `INHERIT` among an `ALTER TABLE`'s operations, from the first operation
    /// on: the word where an operation starts, so neither `NO INHERIT` nor a column of that name.
    /// `None` for a parent whose name is not readable.
    fn inherit_parents(&mut self) -> Option<Vec<ObjectName>> {
        let mut parents = Vec::new();
        let (mut depth, mut starts) = (0i32, true);
        while self.i < self.toks.len() {
            if starts && self.words(&["INHERIT"]) {
                parents.push(self.name()?);
                starts = false;
                continue;
            }
            starts = false;
            match &self.toks[self.i] {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                Token::Comma if depth == 0 => starts = true,
                _ => {}
            }
            self.i += 1;
        }
        Some(parents)
    }

    /// `ALTER TABLE`, after its first two words. `None` for a table name that is not readable.
    fn alter_table(&mut self) -> Option<Vec<Rejection>> {
        self.skip(&["IF", "EXISTS"]);
        self.skip(&["ONLY"]);
        let table = self.name()?;
        if self.toks.get(self.i) == Some(&Token::Mul) {
            self.i += 1;
        }
        let altered = || Some(vec![Rejection::Altered(table.clone())]);
        if self.more_than_one() {
            // The operations are not read one by one: the table is altered. An `INHERIT` among them
            // is about another table, the parent, and is read wherever it stands.
            let parents = self.inherit_parents()?;
            return Some(
                std::iter::once(Rejection::Altered(table)).chain(parents.into_iter().map(Rejection::Inherited)).collect(),
            );
        }
        if self.words(&["ALTER"]) {
            self.skip(&["COLUMN"]);
            let Some(ObjectNamePart::Identifier(col)) = self.name().and_then(|n| n.0.into_iter().next()) else {
                return altered();
            };
            if self.words(&["ADD", "GENERATED"]) || self.words(&["SET", "DEFAULT"]) {
                return Some(vec![Rejection::Default(table, col)]);
            }
            // A fact the reader does not read, which the engine holds every row to.
            if self.words(&["SET", "NOT", "NULL"]) {
                return Some(vec![Rejection::Constrained(table)]);
            }
            // What leaves the column's values, nullability and default as they were: storage and
            // statistics, and an identity column's sequence options. `DROP IDENTITY` and `DROP
            // EXPRESSION` leave a column with no default where it had a generated one, so reading it
            // as still generated only loses a fact. `SET NOT NULL` adds one, which is not read.
            const KEEP: [&str; 13] = [
                "STATISTICS", "STORAGE", "COMPRESSION", "GENERATED", "INCREMENT", "START", "MINVALUE",
                "MAXVALUE", "NO", "CYCLE", "CACHE", "RESTART", "NOT",
            ];
            let set_keeps = self.at("SET")
                && (KEEP.iter().any(|k| is_word(self.toks.get(self.i + 1), k))
                    || self.toks.get(self.i + 1) == Some(&Token::LParen));
            if set_keeps
                || self.at("RESET")
                || self.at("RESTART")
                || self.words(&["DROP", "IDENTITY"])
                || self.words(&["DROP", "EXPRESSION"])
            {
                return Some(Vec::new());
            }
            return altered();
        }
        if self.words(&["INHERIT"]) {
            return Some(vec![Rejection::Inherited(self.name()?)]);
        }
        // An added constraint only adds facts, which a rejection does not read: the table's rows
        // are held to one the plan will not carry.
        if self.at("ADD") {
            const CONSTRAINT: [&str; 6] = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN", "EXCLUDE"];
            if CONSTRAINT.iter().any(|k| is_word(self.toks.get(self.i + 1), k)) {
                return Some(vec![Rejection::Constrained(table)]);
            }
            return altered();
        }
        // The partition's rows are within its bound from here on; the partitioned table's own
        // keys and NOT NULLs already cover them.
        if self.words(&["ATTACH", "PARTITION"]) {
            let partition = self.name()?;
            return Some(vec![Rejection::Constrained(partition.clone()), Rejection::Attached(table, partition)]);
        }
        // What changes neither the table's columns nor what they hold: clustering, storage,
        // partitions (whose rows a partitioned table's own keys and NOT NULLs already cover),
        // ownership, triggers and policies.
        const KEEP: [&[&str]; 13] = [
            &["CLUSTER", "ON"],
            &["SET", "WITHOUT"],
            &["SET", "TABLESPACE"],
            &["SET", "ACCESS"],
            &["SET", "LOGGED"],
            &["SET", "UNLOGGED"],
            &["DETACH", "PARTITION"],
            &["OWNER", "TO"],
            &["REPLICA", "IDENTITY"],
            &["VALIDATE", "CONSTRAINT"],
            &["NO", "INHERIT"],
            &["ENABLE"],
            &["DISABLE"],
        ];
        let set_options = self.at("SET") && self.toks.get(self.i + 1) == Some(&Token::LParen);
        if set_options || self.at("RESET") || self.at("FORCE") || self.words(&["NO", "FORCE"]) {
            return Some(Vec::new());
        }
        if KEEP.iter().any(|ks| self.words(ks)) {
            return Some(Vec::new());
        }
        altered()
    }

    /// `CREATE TRIGGER name … ON table`, after `TRIGGER`: the table, past the timing and the events
    /// (`UPDATE OF a, b`), none of which says `ON` outside parentheses.
    fn trigger_table(&mut self) -> Option<ObjectName> {
        self.name()?;
        let toks = self.toks;
        let mut depth = 0i32;
        while self.i < toks.len() {
            match &toks[self.i] {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ if depth == 0 && self.at("ON") => {
                    self.i += 1;
                    return self.name();
                }
                _ => {}
            }
            self.i += 1;
        }
        None
    }

    /// `CREATE [UNIQUE] INDEX [CONCURRENTLY] [[IF NOT EXISTS] name] ON [ONLY] table`, after `INDEX`:
    /// the table. `None` for one whose table is not readable.
    fn index_table(&mut self) -> Option<ObjectName> {
        self.skip(&["CONCURRENTLY"]);
        self.skip(&["IF", "NOT", "EXISTS"]);
        // An index needs no name, and `ON` is reserved: unquoted here, it is the keyword.
        if !self.at("ON") {
            self.name()?;
        }
        if !self.words(&["ON"]) {
            return None;
        }
        self.skip(&["ONLY"]);
        self.name()
    }

    /// `CREATE RULE name AS ON event TO table`, after `RULE`. A rule `ON SELECT` makes the table a
    /// view, whose columns are not known; any other rewrites the DML statements on it. `None` for a
    /// rule whose table is not readable.
    fn rule(&mut self) -> Option<Vec<Rejection>> {
        self.name()?;
        if !self.words(&["AS", "ON"]) {
            return None;
        }
        let select = self.at("SELECT");
        self.i += 1;
        if !self.words(&["TO"]) {
            return None;
        }
        let table = self.name()?;
        Some(vec![if select { Rejection::Altered(table) } else { Rejection::Trigger(table) }])
    }

    /// `SELECT … INTO name`, which makes a table of the query's columns as `CREATE TABLE name AS`
    /// does: a relation whose columns are not known, temporary where it says so. Only the `INTO`
    /// of the statement's own `SELECT`, outside every parenthesis, and not the one of an `INSERT`
    /// or a `MERGE` a `WITH` leads to. A name that is not readable is any table's.
    fn select_into(&mut self) -> Option<Rejection> {
        if !(self.at("SELECT") || self.at("WITH")) {
            return None;
        }
        let mut depth = 0i32;
        while self.i < self.toks.len() {
            match &self.toks[self.i] {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ if depth == 0 && self.at("INTO") => {
                    let writes = self.i.checked_sub(1).map(|j| &self.toks[j]);
                    if is_word(writes, "INSERT") || is_word(writes, "MERGE") {
                        return None;
                    }
                    self.i += 1;
                    let mut temporary = false;
                    while ["TEMPORARY", "TEMP", "UNLOGGED", "TABLE"].iter().any(|k| self.at(k)) {
                        temporary |= self.at("TEMP") || self.at("TEMPORARY");
                        self.i += 1;
                    }
                    return Some(match self.name() {
                        Some(name) if temporary => Rejection::CreatedTemp(name),
                        Some(name) => Rejection::Created(name),
                        None => Rejection::AnyTable,
                    });
                }
                _ => {}
            }
            self.i += 1;
        }
        None
    }

    /// Whether the statement changes the order a bare name is looked up in: `SET [SESSION | LOCAL]
    /// search_path` or `SCHEMA`; `SET ROLE` and `SET SESSION AUTHORIZATION`, since the path starts
    /// with the schema named after the user; `ALTER ROLE`, `USER`, `DATABASE` or `SYSTEM … SET
    /// search_path`, which later sessions start with; and `set_config('search_path', …)`. Not
    /// `ALTER FUNCTION … SET search_path`, which is the function's own, nor a `set_config` to the
    /// empty path, pg_dump's: under it no bare name is found at all, so none changes its meaning.
    fn sets_search_path(&mut self) -> bool {
        let word = |t: &Token, k: &str| is_word(Some(t), k);
        if self.words(&["SET"]) {
            self.skip(&["SESSION"]);
            self.skip(&["LOCAL"]);
            return ["search_path", "SCHEMA", "ROLE", "AUTHORIZATION"].iter().any(|k| self.at(k));
        }
        if self.words(&["ALTER"]) {
            return ["ROLE", "USER", "DATABASE", "SYSTEM"].iter().any(|k| self.at(k))
                && self.toks[self.i..].iter().any(|t| word(t, "search_path"));
        }
        self.at("SELECT")
            && self.toks.windows(5).any(|w| {
                word(&w[0], "set_config")
                    && w[1] == Token::LParen
                    && matches!(&w[2], Token::SingleQuotedString(s) if s.eq_ignore_ascii_case("search_path"))
                    && w[3] == Token::Comma
                    && !matches!(&w[4], Token::SingleQuotedString(path) if path.trim().is_empty())
            })
    }

    /// `CREATE`, after its first word: a table or view whose columns are not known, and the tables
    /// it inherits from. `None` for such a statement whose name is not readable.
    fn create(&mut self) -> Option<Vec<Rejection>> {
        let mut temporary = false;
        while CREATE_MODIFIERS.iter().any(|k| self.at(k)) {
            temporary |= self.at("TEMP") || self.at("TEMPORARY");
            self.i += 1;
        }
        if self.words(&["TRIGGER"]) {
            return Some(vec![self.trigger_table().map_or(Rejection::AnyTrigger, Rejection::Trigger)]);
        }
        if self.words(&["RULE"]) {
            return self.rule();
        }
        let unique = self.words(&["UNIQUE", "INDEX"]);
        if unique || self.words(&["INDEX"]) {
            return Some(match self.index_table() {
                Some(t) => vec![Rejection::IndexOn(t, unique)],
                // A unique index holds the rows of its table apart, whichever table that is.
                None if unique => vec![Rejection::ConstrainedAny],
                None => Vec::new(),
            });
        }
        if self.words(&["DOMAIN"]) {
            return Some(vec![self.name().map_or(Rejection::AnyDomain, Rejection::CreatedDomain)]);
        }
        if !(self.words(&["TABLE"]) || self.words(&["VIEW"])) {
            return Some(Vec::new());
        }
        self.skip(&["IF", "NOT", "EXISTS"]);
        let name = self.name()?;
        let mut out = vec![if temporary { Rejection::CreatedTemp(name) } else { Rejection::Created(name) }];
        let mut depth = 0i32;
        while self.i < self.toks.len() {
            match &self.toks[self.i] {
                Token::LParen => depth += 1,
                Token::RParen => depth -= 1,
                _ if depth == 0 && self.at("INHERITS") => {
                    self.i += 1;
                    if self.toks.get(self.i) != Some(&Token::LParen) {
                        return None;
                    }
                    self.i += 1;
                    out.extend(self.names()?.into_iter().map(Rejection::Inherited));
                    if self.toks.get(self.i) != Some(&Token::RParen) {
                        return None;
                    }
                }
                _ => {}
            }
            self.i += 1;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> ObjectName {
        ObjectName(s.split('.').map(|p| ObjectNamePart::Identifier(Ident::new(p))).collect())
    }

    /// A `CREATE INDEX` the parser rejects costs nothing and names its table (#91).
    #[test]
    fn a_rejected_index_names_its_table() {
        for (sql, table, unique) in [
            ("CREATE INDEX i ON ONLY s.t USING btree (a)", "s.t", false),
            ("CREATE UNIQUE INDEX i ON ONLY s.t USING btree (a)", "s.t", true),
            ("CREATE INDEX CONCURRENTLY IF NOT EXISTS i ON ONLY t (a) TABLESPACE fast", "t", false),
            ("CREATE INDEX ON ONLY db.s.t (a)", "db.s.t", false),
            ("create unique index i on only s.t (a)", "s.t", true),
        ] {
            assert_eq!(read(sql), [Rejection::IndexOn(name(table), unique)], "{sql}");
        }
        for sql in ["CREATE INDEX i ON ONLY (a)", "CREATE INDEX i USING btree (a)", "CREATE INDEX 42 ON t (a)"] {
            assert_eq!(read(sql), [], "{sql}");
        }
    }

    #[test]
    fn pg_dumps_identity_column_is_a_default_of_its_column() {
        assert_eq!(
            read(
                "ALTER TABLE ONLY public.t ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (\n\
                   SEQUENCE NAME public.t_id_seq START WITH 1 INCREMENT BY 1 NO MINVALUE CACHE 1)"
            ),
            [Rejection::Default(name("public.t"), Ident::new("id"))]
        );
    }

    #[test]
    fn an_alter_table_that_may_change_columns_loses_the_table() {
        for sql in [
            "ALTER TABLE t SET SCHEMA s",
            "ALTER TABLE IF EXISTS ONLY t * ADD COLUMN c int GENERATED ALWAYS AS (a) VIRTUAL",
            "ALTER TABLE t ALTER COLUMN a TYPE int USING a::int, ADD COLUMN b int",
            "ALTER TABLE t ALTER COLUMN a SET STATISTICS 100, DROP COLUMN b",
            "ALTER TABLE t OF some_type_we_do_not_know AND MORE",
        ] {
            assert_eq!(read(sql), [Rejection::Altered(name("t"))], "{sql}");
        }
    }

    #[test]
    fn an_alter_table_that_keeps_columns_and_contents_is_nothing() {
        for sql in [
            "ALTER TABLE t CLUSTER ON t_pkey",
            "ALTER TABLE ONLY t ALTER COLUMN a SET STATISTICS 100",
            "ALTER TABLE t ALTER a SET STORAGE PLAIN",
            "ALTER TABLE t ALTER COLUMN id DROP IDENTITY IF EXISTS",
            "ALTER TABLE t SET (fillfactor = 70)",
            "ALTER TABLE t NO INHERIT p",
            "ALTER TABLE p DETACH PARTITION c",
        ] {
            assert_eq!(read(sql), [], "{sql}");
        }
    }

    /// A statement that only adds a fact the reader does not read still holds a table's rows to
    /// it: the table is named, for a model that holds a row of it (#462).
    #[test]
    fn a_rejected_constraint_names_the_table_it_holds() {
        assert_eq!(
            read("ALTER TABLE ONLY p ATTACH PARTITION c FOR VALUES FROM (1) TO (10)"),
            [Rejection::Constrained(name("c")), Rejection::Attached(name("p"), name("c"))]
        );
        for (sql, table) in [
            ("ALTER TABLE t ADD CONSTRAINT nn NOT NULL a", "t"),
            ("ALTER TABLE t ADD CONSTRAINT k UNIQUE (a) WITH (fillfactor=70) USING INDEX TABLESPACE x", "t"),
            ("ALTER TABLE ONLY s.t ADD PRIMARY KEY (a) WITH (fillfactor = '90')", "s.t"),
            ("ALTER TABLE t ADD FOREIGN KEY (a, b) REFERENCES p (a, b) ON DELETE SET NULL (a)", "t"),
            ("ALTER TABLE t ALTER COLUMN a SET NOT NULL", "t"),
        ] {
            assert_eq!(read(sql), [Rejection::Constrained(name(table))], "{sql}");
        }
        assert_eq!(read("CREATE DOMAIN s.d AS integer NOT NULL"), [Rejection::CreatedDomain(name("s.d"))]);
    }

    #[test]
    fn inheritance_and_indexes_are_read_by_name() {
        assert_eq!(read("ALTER TABLE c INHERIT s.p"), [Rejection::Inherited(name("s.p"))]);
        // Among several operations: the table is altered, and each parent is still read.
        assert_eq!(
            read("ALTER TABLE c INHERIT s.p, ALTER COLUMN a TYPE int"),
            [Rejection::Altered(name("c")), Rejection::Inherited(name("s.p"))]
        );
        assert_eq!(
            read("ALTER TABLE c ALTER COLUMN a TYPE numeric(4, 2), INHERIT p, INHERIT q"),
            [Rejection::Altered(name("c")), Rejection::Inherited(name("p")), Rejection::Inherited(name("q"))]
        );
        // Only where an operation starts: not `NO INHERIT`, nor a column of that name.
        assert_eq!(
            read("ALTER TABLE c NO INHERIT p, INHERIT q"),
            [Rejection::Altered(name("c")), Rejection::Inherited(name("q"))]
        );
        assert_eq!(read("ALTER TABLE c ALTER COLUMN inherit TYPE int, DROP COLUMN b"), [Rejection::Altered(name("c"))]);
        // A foreign table inherits as a table does.
        assert_eq!(read("ALTER FOREIGN TABLE f INHERIT p"), [Rejection::Inherited(name("p"))]);
        assert_eq!(read("ALTER FOREIGN TABLE f OPTIONS (ADD x 'y')"), [Rejection::Altered(name("f"))]);
        assert_eq!(
            read("CREATE TABLE c (LIKE o INCLUDING ALL, b int) INHERITS (p, s.q)"),
            [
                Rejection::Created(name("c")),
                Rejection::Inherited(name("p")),
                Rejection::Inherited(name("s.q"))
            ]
        );
        // A drop is not read as a loss: the DDL is refused for it.
        assert!(unsupported("DROP INDEX CONCURRENTLY IF EXISTS s.i, j").is_some_and(|why| why.starts_with("DROP INDEX")));
        assert_eq!(read("ALTER INDEX public.i ATTACH PARTITION public.j"), [Rejection::Index(name("public.i"))]);
        assert_eq!(read("ALTER DOMAIN d SET DEFAULT nextval('s')"), [Rejection::Domain(name("d"))]);
        assert_eq!(read("CREATE FOREIGN TABLE f (a int) SERVER s"), [Rejection::Created(name("f"))]);
        // A temporary relation is told apart: Postgres keeps it beside another of its name.
        assert_eq!(read("CREATE TEMP TABLE c (LIKE o INCLUDING ALL)"), [Rejection::CreatedTemp(name("c"))]);
        assert_eq!(read("CREATE OR REPLACE TEMPORARY VIEW v AS SELECT 1 !!"), [Rejection::CreatedTemp(name("v"))]);
        assert_eq!(read("CREATE UNLOGGED TABLE c (LIKE o INCLUDING ALL)"), [Rejection::Created(name("c"))]);
        // `SELECT … INTO` makes a table too.
        assert_eq!(read("SELECT 1 AS id INTO p"), [Rejection::Created(name("p"))]);
        assert_eq!(read("SELECT a, b INTO TEMP TABLE s.p FROM t WHERE a > 0"), [Rejection::CreatedTemp(name("s.p"))]);
        assert_eq!(read("WITH x AS (SELECT 1 AS id) SELECT id INTO UNLOGGED p FROM x"), [Rejection::Created(name("p"))]);
        // Not one inside parentheses, nor the `INTO` of a statement that writes rows.
        assert_eq!(read("SELECT (SELECT 1 INTO p)"), []);
        assert_eq!(read("WITH x AS (SELECT 1 AS id) INSERT INTO p SELECT id FROM x"), []);
        assert_eq!(read("SELECT 1"), []);
        assert_eq!(read("CREATE SEQUENCE s AS integer START WITH 1 INCREMENT BY 1"), []);
        assert_eq!(read("ALTER SEQUENCE s OWNED BY t.id"), []);
    }

    #[test]
    fn a_trigger_or_rule_names_its_table() {
        assert_eq!(
            read(
                "CREATE CONSTRAINT TRIGGER tr AFTER INSERT OR UPDATE OF a, b ON s.t FROM u \
                 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE PROCEDURE f()"
            ),
            [Rejection::Trigger(name("s.t"))]
        );
        assert_eq!(
            read("CREATE OR REPLACE RULE r AS ON INSERT TO t DO INSTEAD NOTHING"),
            [Rejection::Trigger(name("t"))]
        );
        assert_eq!(read("CREATE RULE r AS ON UPDATE TO t DO ALSO NOTIFY t"), [Rejection::Trigger(name("t"))]);
        // A rule `ON SELECT` makes the table a view.
        assert_eq!(
            read(r#"CREATE RULE "_RETURN" AS ON SELECT TO v DO INSTEAD SELECT 1 AS a"#),
            [Rejection::Altered(name("v"))]
        );
        assert_eq!(read("CREATE TRIGGER tr BEFORE INSERT ON"), [Rejection::AnyTrigger]);
        assert_eq!(read("CREATE TRIGGER tr BEFORE INSERT ON t WHEN (a = 'unterminated"), [Rejection::AnyTrigger]);
        assert_eq!(read("CREATE RULE r AS ON INSERT DO NOTHING"), [Rejection::AnyTable]);
    }

    #[test]
    fn a_name_that_is_not_readable_loses_its_whole_kind() {
        assert_eq!(read("ALTER TABLE 'oops' ADD COLUMN c int"), [Rejection::AnyTable]);
        assert_eq!(read("ALTER INDEX 42 SET (fillfactor = 70)"), [Rejection::AnyIndex]);
        assert_eq!(read("ALTER TABLE t ADD CONSTRAINT c CHECK (a = 'unterminated"), [Rejection::AnyTable]);
        assert_eq!(read("CREATE TEMP TABLE 'oops' (a int"), [Rejection::AnyTable]);
        assert_eq!(read("CREATE FUNCTION f() RETURNS int AS $$ unterminated"), []);
        assert_eq!(read("GRANT SELECT ON t TO u"), []);
    }

    #[test]
    fn a_statement_about_a_function_is_read_by_its_words() {
        use FunctionDdl::*;
        let named = |k, n: &str| Some((k, Some(n.to_string())));
        assert_eq!(function("CREATE FUNCTION f(integer) RETURNS integer COST 5 AS 'SELECT 1'"), named(Create, "f"));
        let quoted = "create or replace function Public.\"Mixed\"() returns int as 'x'";
        assert_eq!(function(quoted), named(Create, "Mixed"));
        let aggregate = "/* c */ CREATE -- c\n AGGREGATE s.total (integer) (SFUNC = int4pl)";
        assert_eq!(function(aggregate), named(CreateAggregate, "total"));
        assert_eq!(function("ALTER FUNCTION f(integer) VOLATILE"), named(Alter, "f"));
        assert_eq!(function("ALTER ROUTINE f STRICT"), named(Alter, "f"));
        assert_eq!(function("ALTER AGGREGATE total(integer) SET SCHEMA s"), named(Alter, "total"));
        // What a dump writes after each function it creates.
        assert_eq!(function("ALTER FUNCTION public.f(integer, text) OWNER TO postgres"), None);
        assert_eq!(function("ALTER FUNCTION f OWNER TO postgres"), None);
        // Not statements about a function a query calls.
        for sql in ["CREATE PROCEDURE f() LANGUAGE sql AS 'SELECT 1'", "CREATE TABLE function (a int)", "SELECT 1"] {
            assert_eq!(function(sql), None, "{sql}");
        }
        // `"function"` is a name, not the keyword.
        assert_eq!(function("CREATE \"function\" f()"), None);
        // A name that is not readable is said to be one.
        assert_eq!(function("CREATE FUNCTION (integer) RETURNS integer"), Some((Create, None)));
        // Text that does not tokenize is cut at its blanks.
        assert_eq!(function("CREATE FUNCTION s.f(integer) RETURNS int AS $$ unterminated"), named(Create, "f"));
        assert_eq!(function("CREATE OR REPLACE FUNCTION f() RETURNS int AS $$ unterminated"), named(Create, "f"));
        assert_eq!(function("ALTER FUNCTION f() OWNER TO 'unterminated"), named(Alter, "f"));
        assert_eq!(function("CREATE FUNCTION ( RETURNS int AS $$ unterminated"), Some((Create, None)));
    }
}
