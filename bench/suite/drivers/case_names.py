# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""A tool's counterexample as INSERT statements in the names of the pair's case file.

A tool is handed an exporter's spelling of a schema (upper case for one tool, lower case for
another, another kind of quotes), and names its counterexample's tables and columns in that
spelling. The engine that replays the rows reads the case file's CREATE TABLEs, and there a
name is the case file's: `PERSON` in backticks is no table `person` to MySQL. So a row is
written with each name as the case file writes it, quotes and all:

    names = case_names.of_item(item)                       # the case file of a driver's item
    names.insert("person", ["personid", "lastname"], ["1", "'a'"])
    -> "INSERT INTO `PERSON` (`PERSONID`, `LASTNAME`) VALUES (1, 'a')"

A table or column is found by its name without quotes, whatever its case. `Unknown` is raised
for a name the case file does not have, or has twice under that reading: the caller then gives
no INSERTs and says why. Values are the caller's, already SQL.

This file is Python's standard library and nothing else, and no newer than 3.8.
"""
import os
import re

NAME = r'`(?:[^`]|``)*`|"(?:[^"]|"")*"|\[[^\]]*\]|[A-Za-z_][A-Za-z0-9_$]*'
CREATE = re.compile(r"(?is)\s*CREATE\s+(?:(?:GLOBAL\s+|LOCAL\s+)?TEMP(?:ORARY)?\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?"
                    r"((?:%s)(?:\s*\.\s*(?:%s))*)\s*\(" % (NAME, NAME))
QUALIFIED = re.compile(r"\s*(?:(?:%s)\s*\.\s*)*(%s)\s*$" % (NAME, NAME))
NO_COLUMN = {"PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "CONSTRAINT", "KEY", "INDEX", "FULLTEXT", "SPATIAL", "EXCLUDE", "LIKE", "PERIOD"}


class Unknown(Exception):
    """A name the case file does not have, or has twice when case and quotes are not told apart."""


def fold(token):
    """A name without its quotes and in lower case; of `a.b`, the last part. What is no name as
    SQL writes one (a tool's bare `last name`) is taken whole."""
    m = QUALIFIED.match(token)
    if not m:
        return token.strip().lower()
    last = m.group(1)
    if last[0] == "`":
        last = last[1:-1].replace("``", "`")
    elif last[0] == '"':
        last = last[1:-1].replace('""', '"')
    elif last[0] == "[":
        last = last[1:-1]
    return last.lower()


def _pieces(sql, at):
    """`sql` cut at each top-level occurrence of the character `at`, with comments left out;
    quotes, backticks and parentheses keep what they hold together."""
    out, cur, depth, i, n = [], [], 0, 0, len(sql)
    while i < n:
        ch = sql[i]
        if ch == "-" and sql[i + 1:i + 2] == "-":
            while i < n and sql[i] != "\n":
                i += 1
            cur.append("\n")
        elif ch == "/" and sql[i + 1:i + 2] == "*":
            end = sql.find("*/", i + 2)
            i = n if end < 0 else end + 1
            cur.append(" ")
        elif ch in "'\"`":
            j = i + 1
            while j < n:
                if sql[j] == "\\" and ch == "'":
                    j += 2
                    continue
                if sql[j] == ch:
                    if sql[j + 1:j + 2] == ch:
                        j += 2
                        continue
                    break
                j += 1
            cur.append(sql[i:min(j + 1, n)])
            i = j
        elif ch == at and depth == 0:
            out.append("".join(cur))
            cur = []
        else:
            depth += (ch == "(") - (ch == ")")
            cur.append(ch)
        i += 1
    out.append("".join(cur))
    return out


def tables(sql):
    """[(the table's name as written, [its columns' names as written])] of a case file's text."""
    out = []
    for statement in _pieces(sql, ";"):
        m = CREATE.match(statement)
        if not m:
            continue
        body, depth = statement[m.end():], 1
        for end, ch in enumerate(body):   # to the parenthesis that closes the table's
            depth += (ch == "(") - (ch == ")")
            if depth == 0:
                body = body[:end]
                break
        columns = []
        for part in _pieces(body, ","):
            first = re.match(r"\s*(%s)" % NAME, part)
            if first and not (first.group(1).upper() in NO_COLUMN and first.group(1)[0].isalpha()):
                columns.append(first.group(1))
        out.append((m.group(1).strip(), columns))
    return out


class Names:
    def __init__(self, sql):
        self.tables, self.twice = {}, set()
        for token, columns in tables(sql):
            key = fold(token)
            if key in self.tables:
                self.twice.add(key)
            by_name, twice = {}, set()
            for c in columns:
                if fold(c) in by_name:
                    twice.add(fold(c))
                by_name[fold(c)] = c
            self.tables[key] = (token, columns, by_name, twice)

    def table(self, name):
        key = fold(name)
        if key in self.twice:
            raise Unknown("the case file has two tables %s" % key)
        if key not in self.tables:
            raise Unknown("the case file has no table %s" % key)
        return self.tables[key]

    def columns(self, table):
        """The table's columns as written, in the case file's order."""
        return list(self.table(table)[1])

    def insert(self, table, columns, values):
        """One INSERT in the case file's names. `columns` None: the values are in the table's order."""
        token, written, by_name, twice = self.table(table)
        if columns is None:
            if len(values) != len(written):
                raise Unknown("%d values for the %d columns of %s" % (len(values), len(written), fold(table)))
            head = written
        else:
            if len(values) != len(columns):
                raise Unknown("%d values for %d columns of %s" % (len(values), len(columns), fold(table)))
            head = []
            for c in columns:
                key = fold(c)
                if key in twice:
                    raise Unknown("the case file's table %s has two columns %s" % (fold(table), key))
                if key not in by_name:
                    raise Unknown("the case file's table %s has no column %s" % (fold(table), key))
                head.append(by_name[key])
        return "INSERT INTO %s (%s) VALUES (%s)" % (token, ", ".join(head), ", ".join(values))


def of_item(item):
    """The names of the case file a driver's item is a pair of ($SUITE_SUITE, $SUITE_SET)."""
    path = os.path.join(os.environ["SUITE_SUITE"], "sets", os.environ["SUITE_SET"], "cases", item["case"])
    with open(path, encoding="utf-8") as f:
        return Names(f.read())


def values(body):
    """The values of an INSERT's `VALUES (…)`, as written: cut at the top-level commas."""
    return [v.strip() for v in _pieces(body, ",")]
