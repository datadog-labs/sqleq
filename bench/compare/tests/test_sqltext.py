#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Where a statement ends, in each dialect, and what a case file holds. No engine is needed.

    python3 -I bench/compare/tests/test_sqltext.py
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from lib import casefile, sqltext, suites   # noqa: E402


class Suites(unittest.TestCase):
    def test_every_suite_names_an_engine_this_harness_has(self):
        table = suites.load()
        self.assertEqual((table["leetcode"]["engine"], table["spider"]["engine"], table["calcite"]["engine"]),
                         ("mysql", "sqlite", "postgres"))
        for name, s in table.items():
            self.assertNotIn(s["engine"], s["also"], name)


class Statements(unittest.TestCase):
    def test_a_semicolon_in_quotes_or_a_comment_ends_nothing(self):
        sql = "SELECT 'a;b' -- c;\n; /* d; /* e; */ */ SELECT $$f; g$$, E'h\\';i';"
        self.assertEqual(sqltext.statements(sql, "postgres"), ["SELECT 'a;b'", "SELECT $$f; g$$, E'h\\';i'"])

    def test_postgres_reads_a_backslash_only_in_an_e_string(self):
        self.assertEqual(sqltext.statements("SELECT 'a\\'; SELECT 2", "postgres"), ["SELECT 'a\\'", "SELECT 2"])
        self.assertEqual(sqltext.statements("SELECT 'a\\'; SELECT 2'", "mysql"), ["SELECT 'a\\'; SELECT 2'"])

    def test_mysql_quotes_strings_with_double_quotes_and_names_with_backticks(self):
        sql = 'SELECT "a;b", `c;d` FROM t; # e;\nSELECT 1 --f\n-- g;\n;'
        self.assertEqual(sqltext.statements(sql, "mysql"), ['SELECT "a;b", `c;d` FROM t', "SELECT 1 --f"])

    def test_sqlite_quotes_names_four_ways(self):
        sql = 'SELECT "a;b", `c;d`, [e;f], \'g;h\' FROM t; SELECT 2'
        self.assertEqual(len(sqltext.statements(sql, "sqlite")), 2)

    def test_a_dollar_parameter_is_no_dollar_quote(self):
        self.assertEqual(sqltext.statements("SELECT $1; SELECT $2", "postgres"), ["SELECT $1", "SELECT $2"])

    def test_a_semicolon_in_parentheses_ends_nothing(self):
        sql = "CREATE RULE r AS ON INSERT TO t DO (DELETE FROM u; DELETE FROM v); SELECT 1"
        self.assertEqual(len(sqltext.statements(sql, "postgres")), 2)

    def test_text_that_does_not_lex_is_refused(self):
        for sql, dialect in (("SELECT 'unterminated; SELECT 1", "postgres"), ("SELECT 1 /* open", "mysql"),
                             ("SELECT `a FROM t", "mysql"), ("SELECT $x$ body", "postgres"),
                             ("SELECT [a FROM t", "sqlite")):
            with self.assertRaises(ValueError, msg=sql):
                sqltext.statements(sql, dialect)
        with self.assertRaises(ValueError):
            sqltext.statements("SELECT 1", "oracle")

    def test_single_wants_one_statement(self):
        self.assertEqual(sqltext.single("INSERT INTO t VALUES (1);", "postgres"), "INSERT INTO t VALUES (1)")
        for sql in ("", "INSERT INTO t VALUES (1); DROP TABLE t"):
            with self.assertRaises(ValueError):
                sqltext.single(sql, "postgres")


class Queries(unittest.TestCase):
    def test_what_is_a_query(self):
        for sql in ("SELECT 1", "with c as (select 1) select * from c", "(SELECT 1) UNION (SELECT 2)", "VALUES (1)"):
            self.assertTrue(sqltext.is_query(sql, "postgres"), sql)
        for sql in ("INSERT INTO t VALUES (1)", "CREATE TABLE t (a int)", "'select'"):
            self.assertFalse(sqltext.is_query(sql, "postgres"), sql)

    def test_the_outermost_order_by(self):
        yes = ("SELECT a FROM t ORDER BY a", "SELECT a FROM t UNION SELECT a FROM u order by 1 LIMIT 3",
               "WITH c AS (SELECT 1) SELECT * FROM c ORDER BY 1", "(SELECT a FROM t ORDER BY a)")
        no = ("SELECT a FROM (SELECT a FROM t ORDER BY a) s", "SELECT rank() OVER (ORDER BY a) FROM t",
              "SELECT GROUP_CONCAT(a ORDER BY a) FROM t", "SELECT 'order by' FROM t",
              "(SELECT a FROM t ORDER BY a) UNION (SELECT a FROM u)", "SELECT a FROM t -- order by a")
        for sql in yes:
            self.assertTrue(sqltext.outermost_order_by(sql, "mysql"), sql)
        for sql in no:
            self.assertFalse(sqltext.outermost_order_by(sql, "mysql"), sql)

    def test_mentions_errs_towards_yes(self):
        self.assertTrue(sqltext.mentions('SELECT * FROM "Shops" s', "shops"))
        self.assertTrue(sqltext.mentions("SELECT 'shops'", "SHOPS"))
        self.assertFalse(sqltext.mentions("SELECT * FROM workshops", "shops"))
        self.assertFalse(sqltext.mentions("SELECT * FROM shops_2", "shops"))


class CaseFiles(unittest.TestCase):
    PAIR = ("-- dialect: mysql\n-- truth: not-equivalent\n\n"
            "CREATE TABLE `shops` (`id` INT NOT NULL, `city` VARCHAR(255), PRIMARY KEY (`id`));\n"
            "SELECT city FROM shops;\nSELECT DISTINCT city FROM shops;\n")

    def test_the_last_two_statements_are_the_pair(self):
        c = casefile.parse(self.PAIR)
        self.assertEqual((c.dialect, c.lexer, c.header["truth"]), ("mysql", "mysql", "not-equivalent"))
        self.assertEqual(len(c.schema), 1)
        self.assertEqual(c.queries, ("SELECT city FROM shops", "SELECT DISTINCT city FROM shops"))

    def test_a_case_is_postgres_unless_it_says_otherwise(self):
        c = casefile.parse('CREATE TABLE "t" ("a" INTEGER);\nSELECT a FROM t;\nSELECT a FROM t;')
        self.assertEqual(c.dialect, "postgres")
        self.assertEqual(casefile.parse("SELECT `a;b` FROM t; SELECT 1", lexer="sqlite").lexer, "sqlite")

    def test_a_suite_s_other_dialects_are_cut_by_the_lexer_that_quotes_as_they_do(self):
        for dialect, lexer in (("sqlite", "sqlite"), ("spark", "mysql"), ("calcite", "postgres"),
                               ("cockroach", "postgres"), ("tsql", "sqlite"), ("standard", "postgres")):
            c = casefile.parse(f"-- dialect: {dialect}\nSELECT 1; SELECT 2;")
            self.assertEqual((c.dialect, c.lexer), (dialect, lexer))

    def test_what_is_no_case_is_refused(self):
        for text in ("SELECT 1;", "-- dialect: oracle\nSELECT 1; SELECT 2;", "SELECT 1; INSERT INTO t VALUES (1);",
                     "-- dialect: mysql\n-- dialect: mysql\nSELECT 1; SELECT 2;", "SELECT 'open; SELECT 2;"):
            with self.assertRaises(casefile.CaseError, msg=text):
                casefile.parse(text)


if __name__ == "__main__":
    unittest.main()
