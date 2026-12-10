#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Each outcome an engine can give, on made-up pairs, on every engine this machine has.

    python3 -I bench/compare/tests/test_engines.py

SQLite always runs. PostgreSQL runs when its binaries are found (`$SQLEQ_PG_BIN`, `$PG_BIN` or
`PATH`), MySQL when a client is named (`$BENCH_MYSQL_CLIENT` or `$SQLEQ_MYSQL_URL`); without them
those tests are skipped, and say so. The pairs are written in the SQL all three engines read.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from lib import casefile, engines   # noqa: E402

PLAIN = "CREATE TABLE t (a INTEGER, b VARCHAR(20));\n"
KEYED = ("CREATE TABLE p (id INTEGER NOT NULL, PRIMARY KEY (id));\n"
         "CREATE TABLE c (id INTEGER NOT NULL, pid INTEGER, PRIMARY KEY (id), FOREIGN KEY (pid) REFERENCES p (id));\n")
GUARDED = ("CREATE TABLE p (id INTEGER NOT NULL, PRIMARY KEY (id), CHECK (id > 0));\n"
           "CREATE TABLE c (id INTEGER NOT NULL, pid INTEGER, PRIMARY KEY (id), FOREIGN KEY (pid) REFERENCES p (id));\n")


def rows(table, *values):
    return [f"INSERT INTO {table} VALUES {v}" for v in values]


class Outcomes:
    """The tests, shared by the three engines: a subclass names the engine."""
    engine_name = None
    engine = None

    @classmethod
    def setUpClass(cls):
        try:
            cls.engine = engines.start(cls.engine_name, timeout=20)
        except engines.EngineError as e:
            raise unittest.SkipTest(f"{cls.engine_name}: {e}") from None
        cls.session = cls.engine.session()

    @classmethod
    def tearDownClass(cls):
        if cls.engine:
            cls.engine.stop()

    def case(self, schema, a, b):
        return casefile.parse(f"{schema}{a};\n{b};\n", lexer=self.engine_name)

    def judge(self, schema, a, b, witness):
        return engines.judge(self.session, self.case(schema, a, b), witness)

    def outcome(self, schema, a, b, witness, want, detail=None):
        got = self.judge(schema, a, b, witness)
        if isinstance(want, dict):
            want = want[self.engine_name]
        self.assertEqual(got["outcome"], want, got)
        if detail:
            self.assertIn(detail, got["detail"], got)

    # --- the two results

    def test_a_duplicate_tells_distinct_apart(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT DISTINCT a FROM t", rows("t", "(1, 'x')", "(1, 'y')"), "differ")

    def test_without_one_the_results_are_one_bag(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT DISTINCT a FROM t", rows("t", "(1, 'x')", "(2, 'y')"), "equal")

    def test_the_empty_database_is_a_database(self):
        self.outcome(PLAIN, "SELECT count(*) FROM t", "SELECT 1 FROM t", [], "differ")

    def test_a_null_matches_a_null(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT a FROM t WHERE a IS NULL OR a IS NOT NULL",
                     rows("t", "(NULL, 'x')", "(1, 'y')"), "equal")

    def test_equal_values_that_print_differently_are_equal(self):
        self.outcome(PLAIN, "SELECT 2.0 FROM t", "SELECT 2.00 FROM t", rows("t", "(1, 'x')"), "equal")

    def test_two_numbers_of_columns_differ(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT a, a FROM t", rows("t", "(1, 'x')"), "differ", "columns")

    def test_an_integer_against_a_text(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT b FROM t", rows("t", "(1, 'x')"),
                     {"postgres": "incomparable", "mysql": "differ", "sqlite": "differ"})

    # --- order

    def test_two_sorts_that_disagree(self):
        self.outcome(PLAIN, "SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC",
                     rows("t", "(1, 'x')", "(2, 'y')"), "differ-in-order")

    def test_an_order_among_ties_is_no_difference(self):
        self.outcome(PLAIN, "SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a, b DESC",
                     rows("t", "(1, 'x')", "(1, 'y')"), "equal", "leaves it open")

    def test_a_sort_inside_a_subquery_is_not_the_querys(self):
        self.outcome(PLAIN, "SELECT a FROM (SELECT a FROM t ORDER BY a LIMIT 5) s", "SELECT a FROM t",
                     rows("t", "(2, 'x')", "(1, 'y')"), "equal")

    def test_a_limit_with_no_order_confirms_nothing(self):
        self.outcome(PLAIN, "SELECT a FROM t LIMIT 1", "SELECT MIN(a) FROM t", rows("t", "(1, 'x')", "(2, 'y')"),
                     "nondeterministic")

    # --- the dialects part here: the same text, another answer

    def test_integer_division(self):
        self.outcome(PLAIN, "SELECT 1 / 2 FROM t", "SELECT 0 FROM t", rows("t", "(1, 'x')"),
                     {"postgres": "equal", "sqlite": "equal", "mysql": "differ"})

    def test_where_a_null_sorts(self):
        self.outcome(PLAIN, "SELECT a FROM t ORDER BY a LIMIT 1", "SELECT MIN(a) FROM t",
                     rows("t", "(NULL, 'x')", "(1, 'y')"), {"postgres": "equal", "sqlite": "differ", "mysql": "differ"})

    # --- the rows

    def test_a_duplicate_key(self):
        self.outcome(KEYED, "SELECT id FROM c", "SELECT DISTINCT id FROM c", rows("c", "(1, NULL)", "(1, NULL)"),
                     "breaks-constraint")

    def test_a_null_in_a_not_null_column(self):
        # not a key column: SQLite fills a NULL in an INTEGER PRIMARY KEY with a number of its own
        self.outcome("CREATE TABLE t (a INTEGER, b VARCHAR(20) NOT NULL);\n", "SELECT a FROM t",
                     "SELECT DISTINCT a FROM t", rows("t", "(1, NULL)"), "breaks-constraint")

    def test_a_check(self):
        self.outcome(GUARDED, "SELECT id FROM p", "SELECT DISTINCT id FROM p", rows("p", "(-1)"), "breaks-constraint")

    def test_a_row_with_no_parent_in_a_table_the_queries_read(self):
        self.outcome(KEYED, "SELECT c.id FROM c JOIN p ON p.id = c.pid", "SELECT id FROM c", rows("c", "(1, 7)"),
                     "breaks-constraint", "refer to no row of p")

    def test_rows_may_come_in_any_order(self):
        self.outcome(KEYED, "SELECT c.id FROM c JOIN p ON p.id = c.pid", "SELECT id FROM c",
                     rows("c", "(1, 7)", "(2, NULL)") + rows("p", "(7)"), "differ")

    def test_a_parent_no_query_reads_can_be_given_its_rows(self):
        self.outcome(KEYED, "SELECT pid FROM c", "SELECT DISTINCT pid FROM c", rows("c", "(1, 7)", "(2, 7)"),
                     "differ", "not checked")

    def test_unless_that_parent_has_a_check(self):
        self.outcome(GUARDED, "SELECT pid FROM c", "SELECT DISTINCT pid FROM c", rows("c", "(1, 7)", "(2, 7)"),
                     "breaks-constraint")

    def test_rows_of_no_such_table(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT DISTINCT a FROM t", ["INSERT INTO nosuch VALUES (1)"],
                     "not-loadable")

    def test_only_single_inserts_are_run(self):
        for w in (["DELETE FROM t"], ["INSERT INTO t VALUES (1, 'x'); DROP TABLE t"], ["INSERT INTO t VALUES (1, 'x"]):
            self.outcome(PLAIN, "SELECT a FROM t", "SELECT DISTINCT a FROM t", w, "not-loadable")

    # --- the pair

    def test_a_query_that_fails(self):
        self.outcome(PLAIN, "SELECT a FROM t", "SELECT nosuch FROM t", rows("t", "(1, 'x')"), "query-fails", "query 2")

    def test_a_schema_that_fails(self):
        self.outcome("CREATE TABLE t (a INTEGER,, b INTEGER);\n", "SELECT a FROM t", "SELECT a FROM t", [],
                     "schema-fails")

    def test_accepts(self):
        ok = self.session.accepts(self.case(KEYED, "SELECT id FROM c", "SELECT DISTINCT id FROM c"))
        self.assertEqual((ok["accepts"], ok["schema"], ok["queries"]), (True, None, [None, None]))
        one = self.session.accepts(self.case(PLAIN, "SELECT a FROM t", "SELECT nosuch FROM t"))
        self.assertFalse(one["accepts"])
        self.assertIsNone(one["queries"][0])
        self.assertTrue(one["queries"][1]["error"])
        both = self.session.accepts(self.case(PLAIN, "SELECT nosuch FROM t", "SELECT a FROM nosuch"))
        self.assertTrue(both["queries"][0]["error"] and both["queries"][1]["error"])
        self.assertNotEqual(both["queries"][0]["error"], both["queries"][1]["error"])
        bad = self.session.accepts(self.case("CREATE TABLE t (a INTEGER,, b INTEGER);\n", "SELECT 1", "SELECT 2"))
        self.assertFalse(bad["accepts"])
        self.assertTrue(bad["schema"]["error"])


class Sqlite(Outcomes, unittest.TestCase):
    engine_name = "sqlite"


class Postgres(Outcomes, unittest.TestCase):
    engine_name = "postgres"


class Mysql(Outcomes, unittest.TestCase):
    engine_name = "mysql"


if __name__ == "__main__":
    unittest.main()
