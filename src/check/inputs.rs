// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Which files are cases, what each is called, and whether a pair is `x` against `x`.
//!
//! Many pairs reach the prover as `x` against `x`: the preprocessor's normalizations are themselves
//! equivalence-preserving rewrites, and on some pairs the rewrite they undo *is* the optimization
//! under test. The end-to-end claim stays sound -- normalize soundly, then prove -- but the credit
//! does not belong to the prover, so a raw "proved N/M" can overstate capability badly. Every
//! report therefore carries the split.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use crate::corpus::Row;

/// A corpus row, shared rather than copied: every axis that reads the pair itself needs it.
#[derive(Clone)]
pub struct CorpusRow(pub Arc<Row>);

impl std::fmt::Debug for CorpusRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CorpusRow({})", self.0.name())
    }
}

impl CorpusRow {
    /// The row as a one-row corpus CSV: `a,b,ddl`, quoted as the corpus readers expect. Handed to
    /// a backend's own corpus mode, it is lowered, fuzzed or checked exactly as a row of the whole
    /// file would be, by the same code.
    pub fn csv(&self) -> String {
        let mut w = csv::WriterBuilder::new().has_headers(false).from_writer(Vec::new());
        let r = &self.0;
        let _ = w.write_record([r.a.as_str(), r.b.as_str(), r.ddl.as_deref().unwrap_or("")]);
        String::from_utf8(w.into_inner().unwrap_or_default()).unwrap_or_default()
    }

    /// Write [`CorpusRow::csv`] to `dir/file` and return its path.
    ///
    /// Every backend gets a file of its own. Under `--portfolio` the backends of a case start at
    /// once, and writing a file truncates it before it writes it again, so a backend reading a file
    /// another one is rewriting can see the row empty or cut short: its DDL without the statements
    /// after the cut, or a prefix of its second query, which can lower to a proof the whole row
    /// does not support.
    pub fn write_csv(&self, dir: &Path, file: &str) -> std::io::Result<PathBuf> {
        let p = dir.join(file);
        std::fs::write(&p, self.csv())?;
        Ok(p)
    }
}

/// The name a backend's corpus mode gives row 0 -- the only row of a one-row corpus -- from the
/// frontend's own naming, so this file never spells it.
pub fn first_row_name() -> String {
    Row { index: 0, a: String::new(), b: String::new(), ddl: None }.name()
}

/// One case to run: a pair file, or a row of a corpus.
#[derive(Clone, Debug)]
pub struct Item {
    /// The pair file, or the corpus a row came from.
    pub path: PathBuf,
    pub name: String,
    pub row: Option<CorpusRow>,
    /// The SQL the pair is written in ([`dialect_of`]).
    pub dialect: crate::Dialect,
}

/// Dialects a benchmark names in a pair's `-- dialect:` header that `sqleq-check` has no reading
/// of. A pair written in one is passed over, not an error: a suite of pairs in several dialects
/// is then one input, of which each tool reads its part.
pub const OTHER_DIALECTS: [&str; 5] = ["spark", "calcite", "cockroach", "tsql", "standard"];

/// What a pair file's dialect makes of it: read in a dialect, or passed over as written in one
/// of [`OTHER_DIALECTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    Read(crate::Dialect),
    Other(&'static str),
}

/// The dialect a pair file is written in: the one its `-- dialect:` header names, else `default`
/// (`--dialect`), else PostgreSQL. A header always wins, because it states what that one pair is.
/// A name that is no dialect is an error, where reading the pair as PostgreSQL would be a guess.
/// One of [`OTHER_DIALECTS`] is read as `other` (`--other-dialects-as`) when that is given, and
/// is otherwise [`Written::Other`], for the caller to pass the pair over.
/// So is a line that names a dialect and is not the header (`names_a_dialect`): the pair would
/// be read, and judged, as the SQL of another server than the one its author wrote it for.
///
/// A `.json` plan is not SQL: it names its dialect itself, and is read as it says
/// ([`crate::ir::dialect`]).
pub fn dialect_of(
    path: &Path,
    default: Option<crate::Dialect>,
    other: Option<crate::Dialect>,
) -> Result<Written, String> {
    if suffix(path) != ".sql" {
        return Ok(Written::Read(crate::Dialect::Postgres));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(match header_dialect(&text, path)? {
        None => Written::Read(default.unwrap_or_default()),
        Some(Written::Other(name)) => other.map_or(Written::Other(name), Written::Read),
        Some(read) => read,
    })
}

/// What a pair's own text says it is written in: its `-- dialect:` header, and `None` where it
/// has none. The one reader of that header, for `sqleq-check` ([`dialect_of`]) and for each tool
/// that is handed a pair file itself ([`single_file`]): were there two, a file could be one
/// dialect to the tool that lowers it and another to the tool that judges the plan.
///
/// `shown` is the file's name, for the two errors: a header that names no dialect, and a line
/// that names a dialect and is not the header (`names_a_dialect`).
pub fn header_dialect(text: &str, shown: &Path) -> Result<Option<Written>, String> {
    let h = crate::check::suite::parse_header(text);
    let header = h.lines.get("dialect").copied();
    if let Some(i) = (0..).zip(text.lines()).find_map(|(i, line)| (Some(i) != header && names_a_dialect(line)).then_some(i)) {
        return Err(format!(
            "{}: line {} names a dialect and is not the header that is read: that is `-- dialect: <name>`, spelled so, \
             once, in the comment block the file opens with",
            shown.display(),
            i + 1
        ));
    }
    if header.is_none() {
        return Ok(None);
    }
    if let Some(d) = crate::Dialect::parse(&h.dialect) {
        return Ok(Some(Written::Read(d)));
    }
    if let Some(name) = OTHER_DIALECTS.iter().find(|n| **n == h.dialect) {
        return Ok(Some(Written::Other(name)));
    }
    Err(format!(
        "{}: `dialect: {}` is not one of {}, nor a dialect that is passed over ({})",
        shown.display(),
        h.dialect,
        crate::Dialect::NAMES.join(", "),
        OTHER_DIALECTS.join(", ")
    ))
}

/// The dialect a tool that is handed one pair file reads it in (`sqleq-frontend`, `sqleq-fuzz
/// file`): the one its header names, else the one its option names, else `default`.
///
/// `option` is the tool's option for the dialect (`--dialect`, `--engine`), and `given` is its
/// value where the command line has it, with the dialect that value stands for. An option that
/// names another dialect than the header is an error that names both: the two are statements
/// about the same file, and one of them is wrong. A header of [`OTHER_DIALECTS`] is read as the
/// option says, and is an error without one: the tool has no reading of that dialect, and to read
/// the pair as PostgreSQL unasked would be an answer about a pair its author did not write.
///
/// `default` is what a file that says nothing is, to a command line that says nothing:
/// PostgreSQL, or what the tool's environment names (`$SQLEQ_FUZZ_ENGINE`). It is a default and
/// no statement about this file, so a header wins over it without an error, and it reads no
/// header of [`OTHER_DIALECTS`].
pub fn single_file(
    text: &str,
    shown: &Path,
    option: &str,
    given: Option<(&str, crate::Dialect)>,
    default: crate::Dialect,
) -> Result<crate::Dialect, String> {
    match (header_dialect(text, shown)?, given) {
        (None, None) => Ok(default),
        (None | Some(Written::Other(_)), Some((_, d))) => Ok(d),
        (Some(Written::Read(h)), None) => Ok(h),
        (Some(Written::Read(h)), Some((_, d))) if h == d => Ok(h),
        (Some(Written::Read(h)), Some((value, d))) => Err(format!(
            "{}: the header says `dialect: {}`, and `{option} {value}` is for a pair written in {}: one of the two is \
             wrong (a file with a header needs no `{option}`)",
            shown.display(),
            h.name(),
            d.name()
        )),
        (Some(Written::Other(name)), None) => Err(format!(
            "{}: `dialect: {name}` is a dialect there is no reading of; `{option}` says what to read the pair as",
            shown.display()
        )),
    }
}

/// The catalog a pair's own text asks to be lowered against: the name its `-- catalog:` header
/// gives, and `None` where it has no such line. The one reader of that line, for `sqleq-check`
/// ([`crate::check::case::catalog_flags`]) and for `sqleq-frontend` handed the file itself
/// ([`single_file_catalog`]): were there two, the plan lowered by hand could be another than the
/// plan `sqleq-check` judged, of the same file.
///
/// The name is one of [`crate::check::suite::CATALOGS`]. Any other is an error, where lowering
/// against the declared catalog would be a plan the pair's author did not ask for. `shown` is the
/// file's name, for that error.
pub fn header_catalog(text: &str, shown: &Path) -> Result<Option<&'static str>, String> {
    let h = crate::check::suite::parse_header(text);
    if !h.lines.contains_key("catalog") {
        return Ok(None);
    }
    let names = crate::check::suite::CATALOGS.map(|(name, _)| name);
    match names.iter().find(|name| **name == h.catalog) {
        Some(name) => Ok(Some(name)),
        None => Err(not_a_catalog(shown, &h.catalog, &names)),
    }
}

fn not_a_catalog(shown: &Path, value: &str, names: &[&str]) -> String {
    format!("{}: `catalog: {value}` is not one of {}", shown.display(), names.join(", "))
}

/// The catalog `sqleq-frontend` lowers one pair file against: the one its header names, else the
/// one its option asks for (`--infer`, `--infer-seeded`), else the declared one.
///
/// `given` is that option where the command line has it, with the catalog it stands for. An
/// option for another catalog than the header's is an error that names both, as it is for the
/// dialect ([`single_file`]): the two are statements about the same file, and one of them is
/// wrong. That holds for a header that says `declared` too: it is the author saying the pair is
/// to be read with its keys and its `NOT NULL`s, which neither inferred catalog of a file without
/// the line would be told.
pub fn single_file_catalog(
    text: &str,
    shown: &Path,
    given: Option<(&str, crate::CatalogSource)>,
) -> Result<crate::CatalogSource, String> {
    use crate::check::suite::{catalog_source, CATALOGS};
    let Some(name) = header_catalog(text, shown)? else {
        return Ok(given.map_or(crate::CatalogSource::Declared, |(_, c)| c));
    };
    let names = CATALOGS.map(|(name, _)| name);
    let Some(header) = catalog_source(name) else {
        return Err(not_a_catalog(shown, name, &names));
    };
    match given {
        Some((option, c)) if c != header => {
            let asked = names.iter().find(|n| catalog_source(n) == Some(c)).copied().unwrap_or(option);
            Err(format!(
                "{}: the header says `catalog: {name}`, and `{option}` asks for the {asked} catalog: one of the two \
                 is wrong (a file with a header needs no `{option}`)",
                shown.display()
            ))
        }
        _ => Ok(header),
    }
}

/// Whether `line` says `dialect:` in a comment, as the header does: in any case, with any blanks,
/// after `--`, `/*` or `#`, and with `=` for the colon. The header itself is such a line; any
/// other is one its author meant as the header and the reader ([`crate::check::suite`]) takes for
/// prose: `-- Dialect: mysql`, `--dialect: mysql`, `-- dialect:mysql`, `/* dialect: mysql */`, a
/// second header, a header below the first statement.
fn names_a_dialect(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.match_indices("dialect").any(|(at, word)| {
        let before = lower[..at].trim_end();
        let after = lower[at + word.len()..].trim_start();
        // `#` opens a comment in MySQL and is an operator in PostgreSQL, where `a # dialect = 1`
        // is an expression: after it only the colon counts.
        let dashes = before.ends_with("--") || before.ends_with("/*");
        (dashes && after.starts_with([':', '='])) || (before.ends_with('#') && after.starts_with(':'))
    })
}

/// The rows of a corpus CSV as cases, named `pair{index:04}` by the frontend's own reader -- so a
/// name here is the name every other tool gives the same row. `only`, when given, keeps the named
/// rows; it filters after naming, so names never renumber.
pub fn corpus_items(corpus: &Path, only: Option<&HashSet<String>>) -> Result<Vec<Item>, String> {
    let rows = crate::corpus::read(corpus)?;
    Ok(rows
        .into_iter()
        .map(|r| Item {
            path: corpus.to_path_buf(),
            name: r.name(),
            row: Some(CorpusRow(Arc::new(r))),
            // A corpus row is read by each backend's corpus mode, and those read PostgreSQL.
            dialect: crate::Dialect::Postgres,
        })
        .filter(|i| only.is_none_or(|o| o.contains(&i.name)))
        .collect())
}

/// A names file: one name per line, blank lines ignored.
pub fn read_names(path: &Path) -> Result<HashSet<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
}

/// The statements of a pair file as compact text ([`crate::split::compact`]: each run of
/// whitespace and comments one space, literals as written), declarations dropped. `None` if the
/// text does not lex.
///
/// Cut by the frontend's own splitter, at the `;`s Postgres would end a statement at: a `;` inside a
/// literal, a quoted name, a dollar-quoted body or a comment ends none, and cut there instead, the
/// pieces of two different queries can compare equal, and the case is reported `x` against `x`.
pub fn statements(sql: &str) -> Option<Vec<String>> {
    let st = crate::split::statements(sql).ok()?;
    let st: Vec<String> = st.into_iter().map(crate::split::compact).collect::<Result<_, _>>().ok()?;
    Some(
        st.into_iter()
            .filter(|st| {
                let head = st.to_lowercase();
                !["create ", "declare ", "drop ", "set ", "insert "].iter().any(|p| head.starts_with(p))
            })
            .collect(),
    )
}

/// True when the two queries are the same text as [`statements`] gives it: the same tokens, in the
/// same order. Weaker than the IR test -- it misses alias-only and quoting differences -- and used
/// only when there is no IR to look at.
pub fn triviality_from_text(sql: &str) -> Option<bool> {
    let qs = statements(sql)?;
    (qs.len() == 2).then(|| qs[0] == qs[1])
}

/// True when the two lowered query plans are structurally equal, i.e. the prover was handed `x`
/// against `x` and equivalence is reflexivity. This is the definition that matters: it is exactly
/// what the prover sees, so it also catches pairs that differ only in aliases, quoting or
/// whitespace.
pub fn triviality_from_ir(plan: &Value) -> Option<bool> {
    match plan.get("queries") {
        Some(Value::Array(qs)) if qs.len() == 2 => Some(qs[0] == qs[1]),
        _ => None,
    }
}

const INPUT_EXTS: [&str; 2] = [".sql", ".json"];

/// The extension as Python's `Path.suffix` spells it: `.sql`, or empty.
pub fn suffix(p: &Path) -> String {
    p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        // Symlinked directories are not followed, as `Path.rglob` does not follow them.
        let is_link_dir = p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) && p.is_dir();
        if p.is_dir() && !is_link_dir {
            walk(&p, ext, out);
        } else if p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(ext)) {
            out.push(p);
        }
    }
}

/// Collect `.sql` and `.json` inputs. When a `.sql` and a `.json` share the same directory and
/// stem (i.e. the `.json` was generated from that `.sql`), keep only the `.sql` so the same case is
/// not run twice. Returns the files and a warning per argument that was skipped.
pub fn collect_inputs(paths: &[String]) -> (Vec<PathBuf>, Vec<String>) {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut warnings = Vec::new();
    let resolve = |p: &Path| p.canonicalize().unwrap_or_else(|_| crate::check::util::abspath(p));
    for p in paths {
        let pp = Path::new(p);
        if pp.is_dir() {
            for ext in INPUT_EXTS {
                let mut fs = Vec::new();
                walk(pp, ext, &mut fs);
                for f in fs {
                    if seen.insert(resolve(&f)) {
                        found.push(f);
                    }
                }
            }
        } else if pp.is_file() && INPUT_EXTS.contains(&suffix(pp).as_str()) {
            if seen.insert(resolve(pp)) {
                found.push(pp.to_path_buf());
            }
        } else {
            warnings.push(format!("warning: skipping unsupported input: {p}"));
        }
    }
    let key = |f: &Path| (resolve(f).parent().map(Path::to_path_buf), f.file_stem().map(|s| s.to_os_string()));
    let sql_stems: HashSet<_> = found.iter().filter(|f| suffix(f) == ".sql").map(|f| key(f)).collect();
    let mut deduped: Vec<PathBuf> =
        found.into_iter().filter(|f| !(suffix(f) == ".json" && sql_stems.contains(&key(f)))).collect();
    deduped.sort_by_key(|f| f.to_string_lossy().to_lowercase());
    (deduped, warnings)
}

/// The deepest directory (or file) every input lies under.
pub fn common_root(files: &[PathBuf]) -> PathBuf {
    let resolved: Vec<PathBuf> =
        files.iter().map(|f| f.canonicalize().unwrap_or_else(|_| crate::check::util::abspath(f))).collect();
    let Some(first) = resolved.first() else { return PathBuf::from(".") };
    let mut root: Vec<_> = first.components().collect();
    for p in &resolved[1..] {
        let n = root.iter().zip(p.components()).take_while(|(a, b)| **a == *b).count();
        root.truncate(n);
    }
    root.iter().collect()
}

/// A case's display name: its path relative to the common root, or its file name when it *is* the
/// root (a single input).
pub fn display_name(f: &Path, root: &Path) -> String {
    let abs = f.canonicalize().unwrap_or_else(|_| crate::check::util::abspath(f));
    match abs.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().into_owned(),
        _ => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn declarations_are_dropped() {
        let sql = "create table \"t\" (\"a\" INTEGER);\n\
                   declare scalar function f(INTEGER) returns INTEGER;\n\
                   select \"a\" from \"t\";\nselect \"a\" from \"t\";";
        assert_eq!(statements(sql).unwrap(), ["select \"a\" from \"t\"", "select \"a\" from \"t\""]);
    }

    #[test]
    fn whitespace_is_normalized() {
        assert_eq!(statements("select   1\n  +\t2; select 1 + 2;").unwrap(), ["select 1 + 2", "select 1 + 2"]);
    }

    #[test]
    fn semicolon_inside_a_string_literal_does_not_split() {
        assert_eq!(statements("select ';' ; select ';';").unwrap(), ["select ';'", "select ';'"]);
    }

    #[test]
    fn semicolon_inside_a_quoted_identifier_does_not_split() {
        assert_eq!(statements("select \"a;b\" from \"t\"; select 1;").unwrap(), ["select \"a;b\" from \"t\"", "select 1"]);
    }

    #[test]
    fn doubled_quote_is_an_escape_not_a_terminator() {
        // If the doubled quote ended the literal, the `;` after it would split.
        assert_eq!(statements("select 'it''s; fine'; select 2;").unwrap(), ["select 'it''s; fine'", "select 2"]);
    }

    #[test]
    fn line_comment_hides_a_semicolon() {
        assert_eq!(statements("select 1 -- ; not a split\n; select 1;").unwrap(), ["select 1", "select 1"]);
    }

    #[test]
    fn block_comment_hides_a_semicolon() {
        assert_eq!(statements("select /* ; */ 1; select 1;").unwrap(), ["select 1", "select 1"]);
    }

    #[test]
    fn text_that_does_not_lex_is_undetermined() {
        // Where its statements end is not known, so the case is reported undetermined rather than
        // guessed at.
        assert_eq!(triviality_from_text("select 1; /* unterminated"), None);
        assert_eq!(triviality_from_text("select 'a; select 'a"), None);
        assert_eq!(triviality_from_text("select $$a; select $$a"), None);
    }

    /// Issue #93: each query was cut at the `;` inside its dollar-quoted literal, the halves that
    /// start with `set ` were dropped as declarations, and the two halves left were equal, so two
    /// different queries were reported `x` against `x`.
    #[test]
    fn a_semicolon_in_a_dollar_quoted_literal_does_not_make_two_queries_one() {
        let sql = "create table \"t\" (\"id\" INTEGER PRIMARY KEY, \"s\" TEXT);\n\
                   SELECT \"id\" FROM \"t\" WHERE \"s\" = $$x; set y$$;\n\
                   SELECT \"id\" FROM \"t\" WHERE \"s\" = $$x; set z$$;";
        assert_eq!(statements(sql).unwrap().len(), 2);
        assert_eq!(triviality_from_text(sql), Some(false));
        let same = sql.replace("set z", "set y");
        assert_eq!(triviality_from_text(&same), Some(true));
    }

    #[test]
    fn a_function_body_before_the_pair_is_one_statement() {
        let sql = "create function \"inc\"(\"x\" INTEGER) returns INTEGER language sql immutable \
                   as $$ SELECT \"x\" + 1; $$;\nSELECT 1;\nSELECT 1;";
        assert_eq!(triviality_from_text(sql), Some(true));
    }

    #[test]
    fn e_strings_and_nested_comments_are_read_as_postgres_reads_them() {
        assert_eq!(statements(r"select E'a\';b'; select 1;").unwrap(), [r"select E'a\';b'", "select 1"]);
        assert_eq!(
            statements("select /* outer /* inner */ still a comment; */ 1; select 1;").unwrap(),
            ["select 1", "select 1"]
        );
    }

    #[test]
    fn whitespace_inside_a_literal_is_its_value() {
        // Normalizing it would make two different queries one.
        assert_eq!(triviality_from_text("select 'a  b'; select 'a b';"), Some(false));
        assert_eq!(triviality_from_text("select 'a  b'; select  'a  b' ;"), Some(true));
    }

    #[test]
    fn identical_modulo_whitespace() {
        let sql = "create table \"t\" (\"a\" INTEGER);\nselect  \"a\"  from \"t\";\nselect \"a\" from \"t\";";
        assert_eq!(triviality_from_text(sql), Some(true));
    }

    #[test]
    fn different() {
        assert_eq!(triviality_from_text("select \"a\" from \"t\"; select \"b\" from \"t\";"), Some(false));
    }

    #[test]
    fn wrong_statement_count_is_undetermined() {
        assert_eq!(triviality_from_text("select 1;"), None);
        assert_eq!(triviality_from_text("select 1; select 2; select 3;"), None);
    }

    #[test]
    fn the_text_test_is_blind_to_aliasing() {
        // Both sides mean the same thing and lower to the same plan, but the text differs. This is
        // exactly why the IR test is preferred when there is an IR to look at.
        assert_eq!(triviality_from_text("select \"a\" as \"x\" from \"t\"; select \"a\" as \"y\" from \"t\";"), Some(false));
    }

    #[test]
    fn structurally_equal_plans() {
        assert_eq!(triviality_from_ir(&json!({"queries": [{"scan": 0}, {"scan": 0}], "schemas": []})), Some(true));
    }

    #[test]
    fn structurally_different_plans() {
        assert_eq!(triviality_from_ir(&json!({"queries": [{"scan": 0}, {"scan": 1}], "schemas": []})), Some(false));
    }

    #[test]
    fn key_order_does_not_matter() {
        // The plan is a tree, not a serialization.
        let a = json!({"project": {"cols": [0, 1], "input": {"scan": 0}}});
        let b = json!({"project": {"input": {"scan": 0}, "cols": [0, 1]}});
        assert_eq!(triviality_from_ir(&json!({"queries": [a, b]})), Some(true));
    }

    #[test]
    fn list_order_does_matter() {
        let a = json!({"project": {"cols": [0, 1], "input": {"scan": 0}}});
        let b = json!({"project": {"cols": [1, 0], "input": {"scan": 0}}});
        assert_eq!(triviality_from_ir(&json!({"queries": [a, b]})), Some(false));
    }

    #[test]
    fn malformed_plans_are_undetermined() {
        assert_eq!(triviality_from_ir(&json!({})), None);
        assert_eq!(triviality_from_ir(&json!({"queries": [{"scan": 0}]})), None);
        assert_eq!(triviality_from_ir(&json!({"queries": "not a list"})), None);
    }

    #[test]
    fn a_json_beside_its_sql_is_the_same_case() {
        let d = crate::check::util::TempDir::new("sqleq-inputs-test-").unwrap();
        for f in ["a.sql", "a.json", "b.json", "sub/C.sql", "notes.txt"] {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let (files, warnings) = collect_inputs(&[d.path().to_string_lossy().into_owned()]);
        let names: Vec<String> = files.iter().map(|f| display_name(f, &common_root(&files))).collect();
        assert_eq!(names, ["a.sql", "b.json", "sub/C.sql"]);
        assert!(warnings.is_empty());
        let one = vec![d.path().join("a.sql")];
        assert_eq!(display_name(&one[0], &common_root(&one)), "a.sql");
        let (_, w) = collect_inputs(&[d.path().join("notes.txt").to_string_lossy().into_owned()]);
        assert_eq!(w.len(), 1);
    }

    const PAIR: &str = "CREATE TABLE t (a INT);\nSELECT a FROM t;\nSELECT a FROM t;\n";

    fn headed(dialect: &str) -> String {
        format!("-- a pair\n-- dialect: {dialect}\n{PAIR}")
    }

    fn one(text: &str, given: Option<(&str, crate::Dialect)>) -> Result<crate::Dialect, String> {
        single_file(text, Path::new("p.sql"), "--dialect", given, crate::Dialect::Postgres)
    }

    #[test]
    fn a_header_is_what_the_text_says_and_no_header_is_none() {
        use crate::Dialect::*;
        let of = |text: &str| header_dialect(text, Path::new("p.sql"));
        assert_eq!(of(PAIR), Ok(None));
        for d in [Postgres, MySql, Sqlite] {
            assert_eq!(of(&headed(d.name())), Ok(Some(Written::Read(d))));
        }
        for name in OTHER_DIALECTS {
            assert_eq!(of(&headed(name)), Ok(Some(Written::Other(name))));
        }
    }

    #[test]
    fn a_file_alone_is_read_as_its_header_says_then_as_the_option_says_then_as_postgres() {
        use crate::Dialect::*;
        assert_eq!(one(PAIR, None), Ok(Postgres));
        for d in [Postgres, MySql, Sqlite] {
            assert_eq!(one(PAIR, Some((d.name(), d))), Ok(d), "no header, the option names {}", d.name());
            assert_eq!(one(&headed(d.name()), None), Ok(d), "the header names {}", d.name());
            assert_eq!(one(&headed(d.name()), Some((d.name(), d))), Ok(d), "both name {}", d.name());
        }
    }

    #[test]
    fn an_option_against_the_header_is_an_error_that_names_both() {
        use crate::Dialect::*;
        for (h, d) in [(Sqlite, MySql), (Sqlite, Postgres), (MySql, Sqlite), (MySql, Postgres), (Postgres, MySql), (Postgres, Sqlite)] {
            let e = one(&headed(h.name()), Some((d.name(), d))).unwrap_err();
            assert!(e.starts_with("p.sql: "), "{e}");
            assert!(e.contains(&format!("`dialect: {}`", h.name())), "{e}");
            assert!(e.contains(&format!("`--dialect {}`", d.name())), "{e}");
        }
        // The value is shown as it was written, beside the dialect it stands for.
        let e = single_file(&headed("sqlite"), Path::new("p.sql"), "--engine", Some(("duckdb", Postgres)), Postgres).unwrap_err();
        assert!(e.contains("`--engine duckdb` is for a pair written in postgres"), "{e}");
    }

    #[test]
    fn a_default_is_for_a_file_that_says_nothing_and_is_no_statement_about_one_that_does() {
        use crate::Dialect::*;
        let with = |text: &str, given, default| single_file(text, Path::new("p.sql"), "--engine", given, default);
        assert_eq!(with(PAIR, None, MySql), Ok(MySql));
        // The option names the file's dialect; the default is what it was to be otherwise.
        assert_eq!(with(PAIR, Some(("sqlite", Sqlite)), MySql), Ok(Sqlite));
        // A header wins over it, and that is no error: the default was set for no file at all.
        assert_eq!(with(&headed("sqlite"), None, MySql), Ok(Sqlite));
        assert_eq!(with(&headed("postgres"), None, MySql), Ok(Postgres));
        // And it does not stand in for the option where the header names no dialect that is read.
        assert!(with(&headed("spark"), None, MySql).is_err());
    }

    #[test]
    fn a_dialect_there_is_no_reading_of_is_read_as_the_option_says_and_not_without_one() {
        use crate::Dialect::*;
        for name in OTHER_DIALECTS {
            for d in [Postgres, MySql, Sqlite] {
                assert_eq!(one(&headed(name), Some((d.name(), d))), Ok(d));
            }
            let e = one(&headed(name), None).unwrap_err();
            assert!(e.contains(&format!("`dialect: {name}` is a dialect there is no reading of")), "{e}");
            assert!(e.contains("`--dialect`"), "{e}");
        }
    }

    #[test]
    fn a_header_that_names_nothing_or_is_misspelled_is_an_error_with_or_without_the_option() {
        use crate::Dialect::*;
        for given in [None, Some(("mysql", MySql))] {
            let e = one(&headed("mysqll"), given).unwrap_err();
            assert!(e.contains("`dialect: mysqll` is not one of postgres, mysql, sqlite"), "{e}");
            for text in [
                format!("-- Dialect: mysql\n{PAIR}"),
                format!("--dialect: mysql\n{PAIR}"),
                format!("/* dialect: mysql */\n{PAIR}"),
                format!("{PAIR}-- dialect: mysql\n"),
                format!("-- dialect: mysql\n-- dialect: mysql\n{PAIR}"),
            ] {
                let e = one(&text, given).unwrap_err();
                assert!(e.contains("names a dialect and is not the header that is read"), "{text:?}: {e}");
            }
        }
    }

    #[test]
    fn the_check_reads_the_same_header_and_fills_in_its_own_defaults() {
        use crate::Dialect::*;
        let d = crate::check::util::TempDir::new("sqleq-inputs-test-").unwrap();
        let file = |name: &str, text: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        let plain = file("plain.sql", PAIR);
        assert_eq!(dialect_of(&plain, None, None), Ok(Written::Read(Postgres)));
        assert_eq!(dialect_of(&plain, Some(MySql), Some(Sqlite)), Ok(Written::Read(MySql)));
        // A header wins over the run's default, without a word: `--dialect` of a run is for the
        // files that say nothing.
        let lite = file("lite.sql", &headed("sqlite"));
        assert_eq!(dialect_of(&lite, Some(MySql), None), Ok(Written::Read(Sqlite)));
        let spark = file("spark.sql", &headed("spark"));
        assert_eq!(dialect_of(&spark, Some(MySql), None), Ok(Written::Other("spark")));
        assert_eq!(dialect_of(&spark, None, Some(Postgres)), Ok(Written::Read(Postgres)));
        // A plan names its dialect itself.
        assert_eq!(dialect_of(&file("plan.json", "{}"), Some(MySql), None), Ok(Written::Read(Postgres)));
    }

    fn lowered_against(catalog: &str) -> String {
        format!("-- a pair\n-- catalog: {catalog}\n{PAIR}")
    }

    /// The frontend's two options, as its command line has them.
    const OPTIONS: [(&str, crate::CatalogSource); 2] =
        [("--infer", crate::CatalogSource::Inferred), ("--infer-seeded", crate::CatalogSource::InferredSeeded)];

    fn catalog(text: &str, given: Option<(&str, crate::CatalogSource)>) -> Result<crate::CatalogSource, String> {
        single_file_catalog(text, Path::new("p.sql"), given)
    }

    #[test]
    fn a_catalog_header_is_what_the_text_says_and_no_header_is_none() {
        let of = |text: &str| header_catalog(text, Path::new("p.sql"));
        assert_eq!(of(PAIR), Ok(None));
        for (name, _) in crate::check::suite::CATALOGS {
            assert_eq!(of(&lowered_against(name)), Ok(Some(name)));
        }
        // Beside a dialect header, in either order.
        assert_eq!(of(&format!("-- dialect: sqlite\n-- catalog: inferred\n{PAIR}")), Ok(Some("inferred")));
        assert_eq!(of(&format!("-- catalog: inferred\n-- dialect: sqlite\n{PAIR}")), Ok(Some("inferred")));
        // What `sqleq-check` does not read as the header is not one here either.
        assert_eq!(of(&format!("{PAIR}-- catalog: inferred\n")), Ok(None));
        assert_eq!(of(&format!("-- Catalog: inferred\n{PAIR}")), Ok(None));
    }

    #[test]
    fn a_file_alone_is_lowered_against_its_header_then_its_option_then_the_declared_catalog() {
        use crate::CatalogSource::*;
        assert_eq!(catalog(PAIR, None), Ok(Declared));
        for (option, c) in OPTIONS {
            assert_eq!(catalog(PAIR, Some((option, c))), Ok(c), "no header, {option}");
        }
        for (name, c) in [("declared", Declared), ("inferred", Inferred), ("inferred-seeded", InferredSeeded)] {
            assert_eq!(catalog(&lowered_against(name), None), Ok(c), "the header names {name}");
        }
        // The header's own option says nothing new, and is no error.
        assert_eq!(catalog(&lowered_against("inferred"), Some(OPTIONS[0])), Ok(Inferred));
        assert_eq!(catalog(&lowered_against("inferred-seeded"), Some(OPTIONS[1])), Ok(InferredSeeded));
    }

    #[test]
    fn an_option_against_the_catalog_header_is_an_error_that_names_both() {
        for (name, given, asked) in [
            ("inferred", OPTIONS[1], "inferred-seeded"),
            ("inferred-seeded", OPTIONS[0], "inferred"),
            // A header that says `declared` is a statement about the file like the other two.
            ("declared", OPTIONS[0], "inferred"),
            ("declared", OPTIONS[1], "inferred-seeded"),
        ] {
            let option = given.0;
            let e = catalog(&lowered_against(name), Some(given)).unwrap_err();
            assert!(e.starts_with("p.sql: "), "{e}");
            assert!(e.contains(&format!("`catalog: {name}`")), "{e}");
            assert!(e.contains(&format!("`{option}` asks for the {asked} catalog")), "{e}");
            assert!(e.contains(&format!("needs no `{option}`")), "{e}");
        }
    }

    #[test]
    fn a_catalog_header_that_names_no_catalog_is_an_error_with_or_without_the_option() {
        for given in [None, Some(OPTIONS[0]), Some(OPTIONS[1])] {
            let e = catalog(&lowered_against("guessed"), given).unwrap_err();
            assert_eq!(e, "p.sql: `catalog: guessed` is not one of declared, inferred, inferred-seeded");
        }
    }

    #[test]
    fn the_check_names_the_frontend_the_flags_of_the_catalog_the_same_reader_finds() {
        use crate::check::case::catalog_flags;
        let d = crate::check::util::TempDir::new("sqleq-inputs-test-").unwrap();
        let file = |name: &str, text: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        let none: Vec<String> = Vec::new();
        let plain = file("plain.sql", PAIR);
        assert_eq!(catalog_flags(&plain, None), Ok(none.clone()));
        assert_eq!(catalog_flags(&plain, Some("inferred-seeded")), Ok(vec!["--infer-seeded".to_string()]));
        // A header wins over the run's `--catalog`, without a word, and its flags are the ones the
        // frontend takes beside that header.
        for (name, flags) in crate::check::suite::CATALOGS {
            let p = file(&format!("{name}.sql"), &lowered_against(name));
            let flags: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
            assert_eq!(catalog_flags(&p, Some("inferred")), Ok(flags.clone()), "{name}");
            let given = OPTIONS.iter().find(|(o, _)| flags.iter().any(|f| f == o)).copied();
            assert_eq!(catalog(&lowered_against(name), given), Ok(crate::check::suite::catalog_source(name).unwrap()));
        }
        let e = catalog_flags(&file("guessed.sql", &lowered_against("guessed")), None).unwrap_err();
        assert!(e.ends_with("guessed.sql: `catalog: guessed` is not one of declared, inferred, inferred-seeded"), "{e}");
        // A plan has no header: the run's catalog, which no frontend is run with anyway.
        assert_eq!(catalog_flags(&file("plan.json", "{}"), Some("inferred")), Ok(vec!["--infer".to_string()]));
    }
}
