# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""A case file: the one input every tool of the comparison starts from.

It is the file `sqleq-check` reads (docs/check.md): a comment block, the schema as `CREATE TABLE`
statements, and two queries. For a made-up pair:

    -- dialect: mysql
    -- truth: not-equivalent

    CREATE TABLE `shops` (`id` INT NOT NULL, `city` VARCHAR(255), PRIMARY KEY (`id`));
    SELECT city FROM shops;
    SELECT DISTINCT city FROM shops;

    case = read("pair.sql")
    case.dialect      # "mysql": the header's, PostgreSQL when the file has none
    case.lexer        # "mysql": how the text is cut into statements
    case.schema       # ["CREATE TABLE `shops` (...)"]
    case.queries      # ("SELECT city FROM shops", "SELECT DISTINCT city FROM shops")

The last two statements are the pair, and what stands before them is the schema. `-- dialect:` is
spelled as `sqleq-check` wants it, once, in the comment block the file opens with; the other
`-- key: value` lines of that block are kept in `header`.

`lexer` says how the text is cut into statements when that is not the header's dialect: a suite
written for SQLite has no header `sqleq-check` would take, and is read with SQLite's quoting.
"""
import re
from dataclasses import dataclass, field

from . import sqltext

# The dialects a case file can name, and the lexer that cuts each one's text into statements. The
# first two are the ones `sqleq-check` reads; the others are a benchmark suite's, which it passes
# over (docs/check.md). Spark SQL quotes like MySQL; Calcite, CockroachDB and SQL written for no
# one engine (`standard`) like PostgreSQL; T-SQL's […] and "…" names are SQLite's.
LEXER = {"postgres": "postgres", "mysql": "mysql", "sqlite": "sqlite", "spark": "mysql",
         "calcite": "postgres", "cockroach": "postgres", "tsql": "sqlite", "standard": "postgres"}

DIALECT_LINE = re.compile(r"^-- dialect: ([a-z]+)$")
HEADER_LINE = re.compile(r"^--\s*([A-Za-z][A-Za-z0-9 _-]*?):\s*(.*)$")


class CaseError(ValueError):
    """The file is not a case: it does not lex, or it does not end in two queries."""


@dataclass
class Case:
    path: str
    dialect: str
    lexer: str
    schema: list
    queries: tuple
    header: dict = field(default_factory=dict)

    def text(self):
        """Both queries, for asking which tables they name."""
        return self.queries[0] + "\n" + self.queries[1]


def read(path, lexer=None):
    with open(path, encoding="utf-8") as f:
        return parse(f.read(), path, lexer)


def parse(text, path="<text>", lexer=None):
    header, dialect = {}, None
    for line in text.split("\n"):
        s = line.strip()
        if not s:
            continue
        if not s.startswith("--"):
            break
        m = DIALECT_LINE.match(s)
        if m:
            if dialect is not None:
                raise CaseError(f"{path}: two `-- dialect:` lines")
            dialect = m.group(1)
            continue
        m = HEADER_LINE.match(s)
        if m:
            header.setdefault(m.group(1).strip().lower(), m.group(2).strip())
    dialect = dialect or "postgres"
    if dialect not in LEXER:
        raise CaseError(f"{path}: dialect {dialect!r}: one of {', '.join(LEXER)}")
    lexer = lexer or LEXER[dialect]
    try:
        st = sqltext.statements(text, lexer)
    except ValueError as e:
        raise CaseError(f"{path}: {e}") from None
    if len(st) < 2:
        raise CaseError(f"{path}: {len(st)} statements: a case ends in two queries")
    a, b = st[-2], st[-1]
    for i, q in enumerate((a, b), 1):
        if not sqltext.is_query(q, lexer):
            raise CaseError(f"{path}: statement {i} of the pair is not a query")
    return Case(path=path, dialect=dialect, lexer=lexer, schema=st[:-2], queries=(a, b), header=header)
