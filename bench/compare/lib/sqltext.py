# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SQL text, read only as far as the harness needs: where a statement ends, and what a query's
last clause is.

    statements("SELECT 'a;b'; SELECT 2;", "postgres")   # ["SELECT 'a;b'", "SELECT 2"]
    outermost_order_by("SELECT a FROM t ORDER BY a", "postgres")   # True

Which `;` ends a statement depends on how the dialect quotes text, so every function takes the
dialect's name:

| dialect    | strings                          | quoted names        | comments                         |
|------------|----------------------------------|---------------------|----------------------------------|
| `postgres` | '…' (`''`), E'…' (backslash), $tag$…$tag$ | "…"        | `--`, `/* */` (they nest)        |
| `mysql`    | '…' and "…" (`''`, backslash)    | `…`                 | `-- ` (a blank after), `#`, `/* */` |
| `sqlite`   | '…' (`''`)                       | "…", `…`, […]       | `--`, `/* */`                    |

Text that does not lex (an unterminated string, name or comment) raises `ValueError`. It is never
cut by a guess: cut in the wrong place, one statement becomes two, and the pieces can be read as
another schema or another pair.

This is a lexer, not a parser. sqleq's own splitter (`src/split.rs`) reads the PostgreSQL case with
sqlparser's tokenizer; this one agrees with it on the text the benchmark converters write, and
refuses rather than guesses on the rest.
"""

DIALECTS = ("postgres", "mysql", "sqlite")


def _word_char(c):
    return c.isalnum() or c == "_" or c == "$" or ord(c) > 127


def tokens(text, dialect):
    """(kind, start, end) for each token of `text`: `space`, `comment`, `string`, `name` (a quoted
    name), `word` or `punct`. A MySQL "…" is a `string`, as MySQL reads it by default."""
    if dialect not in DIALECTS:
        raise ValueError(f"unknown dialect {dialect!r}: one of {', '.join(DIALECTS)}")
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        two = text[i:i + 2]
        if c.isspace():
            j = i + 1
            while j < n and text[j].isspace():
                j += 1
            yield "space", i, j
        elif two == "--" and (dialect != "mysql" or i + 2 >= n or text[i + 2].isspace() or ord(text[i + 2]) < 32):
            j = text.find("\n", i)
            j = n if j < 0 else j
            yield "comment", i, j
        elif c == "#" and dialect == "mysql":
            j = text.find("\n", i)
            j = n if j < 0 else j
            yield "comment", i, j
        elif two == "/*":
            j = _comment_end(text, i, nested=dialect == "postgres")
            yield "comment", i, j
        elif c == "'":
            escapes = dialect == "mysql" or (dialect == "postgres" and _is_e_string(text, i))
            j = _quoted_end(text, i, "'", escapes, "string")
            yield "string", i, j
        elif c == '"':
            kind = "string" if dialect == "mysql" else "name"
            j = _quoted_end(text, i, '"', dialect == "mysql", "quoted name" if kind == "name" else "string")
            yield kind, i, j
        elif c == "`" and dialect in ("mysql", "sqlite"):
            j = _quoted_end(text, i, "`", False, "quoted name")
            yield "name", i, j
        elif c == "[" and dialect == "sqlite":
            j = text.find("]", i)
            if j < 0:
                raise ValueError(f"unterminated [name] at offset {i}")
            j += 1
            yield "name", i, j
        elif c == "$" and dialect == "postgres" and (i == 0 or not _word_char(text[i - 1])) and _dollar_tag(text, i):
            tag = _dollar_tag(text, i)
            j = text.find(tag, i + len(tag))
            if j < 0:
                raise ValueError(f"unterminated {tag} body at offset {i}")
            j += len(tag)
            yield "string", i, j
        elif _word_char(c):
            j = i + 1
            while j < n and _word_char(text[j]):
                j += 1
            yield "word", i, j
        else:
            j = i + 1
            yield "punct", i, j
        i = j


def _is_e_string(text, i):
    """Whether the ' at `i` opens an E'…' string, the one PostgreSQL reads backslashes in."""
    return i >= 1 and text[i - 1] in "eE" and (i == 1 or not _word_char(text[i - 2]))


def _quoted_end(text, i, q, escapes, what):
    j, n = i + 1, len(text)
    while j < n:
        c = text[j]
        if escapes and c == "\\":
            j += 2
        elif c == q:
            if text[j + 1:j + 2] == q:
                j += 2
            else:
                return j + 1
        else:
            j += 1
    raise ValueError(f"unterminated {what} at offset {i}")


def _comment_end(text, i, nested):
    depth, j, n = 1, i + 2, len(text)
    while j < n:
        two = text[j:j + 2]
        if two == "*/":
            depth -= 1
            j += 2
            if depth == 0:
                return j
        elif two == "/*" and nested:
            depth += 1
            j += 2
        else:
            j += 1
    raise ValueError(f"unterminated comment at offset {i}")


def _dollar_tag(text, i):
    """The `$tag$` that opens at `i`, or None: `$1` is a parameter, not a tag."""
    j, n = i + 1, len(text)
    while j < n and (text[j].isalnum() or text[j] == "_" or ord(text[j]) > 127):
        j += 1
    if j < n and text[j] == "$" and not text[i + 1:i + 2].isdigit():
        return text[i:j + 1]
    return None


def statements(text, dialect):
    """The statements of `text`, in order, each from its first token to its last. A `;` ends one
    outside quotes, comments and parentheses. Comments around a statement are not part of it."""
    out, first, last, depth = [], None, None, 0
    for kind, a, b in tokens(text, dialect):
        if kind in ("space", "comment"):
            continue
        if kind == "punct":
            c = text[a]
            if c == "(":
                depth += 1
            elif c == ")":
                depth = max(0, depth - 1)
            elif c == ";" and depth == 0:
                if first is not None:
                    out.append(text[first:last])
                first = last = None
                continue
        if first is None:
            first = a
        last = b
    if first is not None:
        out.append(text[first:last])
    return out


def single(text, dialect):
    """`text` as the one statement it holds, without its `;`. `ValueError` if it holds none or
    several: a counterexample's INSERT, or a query, is one statement or it is not run."""
    st = statements(text, dialect)
    if len(st) != 1:
        raise ValueError(f"{len(st)} statements where one is expected")
    return st[0]


def _significant(text, dialect):
    return [(k, text[a:b]) for k, a, b in tokens(text, dialect) if k not in ("space", "comment")]


def first_words(text, dialect, n=2):
    """The first `n` words of a statement in lower case, past any opening parentheses."""
    out = []
    for kind, s in _significant(text, dialect):
        if kind == "punct" and s == "(" and not out:
            continue
        if kind != "word":
            break
        out.append(s.lower())
        if len(out) == n:
            break
    return out


def is_query(text, dialect):
    """Whether a statement returns rows and changes nothing, by its first word."""
    w = first_words(text, dialect, 1)
    return bool(w) and w[0] in ("select", "with", "values", "table")


def outermost_order_by(query, dialect):
    """Whether the query's own last clauses include an ORDER BY: one outside every parenthesis,
    so not a subquery's, a window's or an aggregate's. A query wholly in parentheses is read
    without them."""
    toks = _significant(query, dialect)
    while len(toks) >= 2 and toks[0] == ("punct", "(") and _closes_at_end(toks):
        toks = toks[1:-1]
    depth = 0
    for i, (kind, s) in enumerate(toks):
        if kind == "punct" and s == "(":
            depth += 1
        elif kind == "punct" and s == ")":
            depth -= 1
        elif depth == 0 and kind == "word" and s.lower() == "order":
            if i + 1 < len(toks) and toks[i + 1][0] == "word" and toks[i + 1][1].lower() == "by":
                return True
    return False


def _closes_at_end(toks):
    depth = 0
    for i, (kind, s) in enumerate(toks):
        if kind == "punct" and s == "(":
            depth += 1
        elif kind == "punct" and s == ")":
            depth -= 1
            if depth == 0:
                return i == len(toks) - 1
    return False


def mentions(text, name):
    """Whether `name` occurs in `text` as a word, in any case and inside any quotes. It errs
    towards yes: a table named in a string literal counts as read."""
    low, want = text.lower(), name.lower()
    if not want:
        return False
    i = low.find(want)
    while i >= 0:
        before = low[i - 1] if i else " "
        after = low[i + len(want)] if i + len(want) < len(low) else " "
        if not _word_char(before) and not _word_char(after):
            return True
        i = low.find(want, i + 1)
    return False
