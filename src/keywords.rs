// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The words PostgreSQL never reads as a name.

/// The keywords Postgres's `ColId` does not take as a name: its reserved and `type_func_name`
/// keywords, `pg_get_keywords()` categories R and T, as of Postgres 17. The `col_name` keywords
/// (`timestamp`, `time`, `values`, …) are names there. Treating a word as reserved when it is not
/// can only refuse a text, or keep two spellings apart. Lower case and sorted, for the binary
/// search.
const RESERVED: &[&str] = &[
    "all", "analyse", "analyze", "and", "any", "array", "as", "asc", "asymmetric", "authorization",
    "binary", "both", "case", "cast", "check", "collate", "collation", "column", "concurrently",
    "constraint", "create", "cross", "current_catalog", "current_date", "current_role",
    "current_schema", "current_time", "current_timestamp", "current_user", "default", "deferrable",
    "desc", "distinct", "do", "else", "end", "except", "false", "fetch", "for", "foreign", "freeze",
    "from", "full", "grant", "group", "having", "ilike", "in", "initially", "inner", "intersect",
    "into", "is", "isnull", "join", "lateral", "leading", "left", "like", "limit", "localtime",
    "localtimestamp", "natural", "not", "notnull", "null", "offset", "on", "only", "or", "order",
    "outer", "overlaps", "placing", "primary", "references", "returning", "right", "select",
    "session_user", "similar", "some", "symmetric", "system_user", "table", "tablesample", "then",
    "to", "trailing", "true", "union", "unique", "user", "using", "variadic", "verbose", "when",
    "where", "window", "with",
];

/// The reserved words that are a value by themselves where an expression stands: a session value
/// (`current_user`), a clock reading (`current_date`), a constant (`null`), or `default` in a
/// `VALUES` row or a `SET`. PostgreSQL reads none of them as a column either, but an unquoted one
/// in an expression is PostgreSQL's own reading, not a name the parser made up. Sorted.
const VALUES: &[&str] = &[
    "current_catalog", "current_date", "current_role", "current_schema", "current_time",
    "current_timestamp", "current_user", "default", "false", "localtime", "localtimestamp", "null",
    "session_user", "system_user", "true", "user",
];

/// Whether the lower-case `word`, unquoted, is one PostgreSQL does not take for a name.
pub(crate) fn reserved(word: &str) -> bool {
    RESERVED.binary_search(&word).is_ok()
}

/// Whether the lower-case `word` is a reserved word PostgreSQL reads as a value in an expression.
pub(crate) fn a_value(word: &str) -> bool {
    VALUES.binary_search(&word).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_are_sorted_and_one_holds_the_other() {
        assert!(RESERVED.windows(2).all(|w| w[0] < w[1]));
        assert!(VALUES.windows(2).all(|w| w[0] < w[1]));
        assert!(RESERVED.iter().all(|k| k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')));
        assert_eq!(RESERVED.len(), 101);
        assert!(VALUES.iter().all(|w| reserved(w)));
        assert!(reserved("from") && !a_value("from"));
        // `col_name` keywords are names.
        assert!(!reserved("timestamp") && !reserved("values") && !reserved("between"));
    }
}
