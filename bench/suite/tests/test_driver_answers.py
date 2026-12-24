#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What the drivers of VeriEQL, Polygon, SQLSolver and SQLution make of their tools' answers.

    python3 -I bench/suite/tests/test_driver_answers.py

No tool is needed: these are the drivers' own functions, on made-up answers.
"""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "drivers"))
import case_names   # noqa: E402
import polygon      # noqa: E402
import sqlsolver    # noqa: E402
import sqlution     # noqa: E402
import verieql      # noqa: E402

CASE = """-- dialect: mysql
-- id: made-up/1
CREATE TABLE `PERSON` (
  `PERSONID` INT NOT NULL,
  `Last Name` VARCHAR(255) DEFAULT 'a;b, (c',   -- a comment, with a comma
  `KEY` BOOLEAN,
  PRIMARY KEY (`PERSONID`),
  UNIQUE KEY `u` (`Last Name`, `KEY`),
  CONSTRAINT `c` CHECK (`PERSONID` > 0 AND `PERSONID` IN (1, 2))
);
create table if not exists Address (AddressId int, "city" varchar(20), born DATE, check (AddressId > 0));
SELECT 'CREATE TABLE no (a INT);' FROM PERSON;
SELECT 1 FROM Address;
"""


class CaseNames(unittest.TestCase):
    def setUp(self):
        self.names = case_names.Names(CASE)

    def test_a_tables_and_its_columns_names_are_read_as_the_case_file_writes_them(self):
        self.assertEqual(case_names.tables(CASE), [("`PERSON`", ["`PERSONID`", "`Last Name`", "`KEY`"]),
                                                   ("Address", ["AddressId", '"city"', "born"])])
        self.assertEqual(self.names.columns("person"), ["`PERSONID`", "`Last Name`", "`KEY`"])

    def test_a_row_is_written_in_the_case_files_names_whatever_spelling_the_tool_has(self):
        self.assertEqual(self.names.insert("person", None, ["1", "'x'", "TRUE"]),
                         "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (1, 'x', TRUE)")
        self.assertEqual(self.names.insert('"ADDRESS"', ["CITY", '"addressid"'], ["'y'", "2"]),
                         "INSERT INTO Address (\"city\", AddressId) VALUES ('y', 2)")
        self.assertEqual(self.names.insert("db.Person", ["`key`"], ["NULL"]), "INSERT INTO `PERSON` (`KEY`) VALUES (NULL)")

    def test_a_name_the_case_file_does_not_have_is_no_row(self):
        for table, columns, values, word in (("orders", None, ["1"], "no table orders"), ("person", ["age"], ["1"], "no column age"),
                                             ("person", None, ["1"], "1 values for the 3 columns"),
                                             ("address", ["city"], ["1", "2"], "2 values for 1 columns")):
            with self.assertRaises(case_names.Unknown) as raised:
                self.names.insert(table, columns, values)
            self.assertIn(word, str(raised.exception))
        twice = case_names.Names('CREATE TABLE "t" (a INT, "A" INT);\nCREATE TABLE T (b INT);\nCREATE TABLE u (a INT, "A" INT);')
        with self.assertRaises(case_names.Unknown) as raised:
            twice.insert("t", None, ["1"])
        self.assertIn("two tables t", str(raised.exception))
        with self.assertRaises(case_names.Unknown) as raised:
            twice.insert("u", ["a"], ["1"])
        self.assertIn("two columns a", str(raised.exception))
        self.assertEqual(twice.insert("u", None, ["1", "2"]), 'INSERT INTO u (a, "A") VALUES (1, 2)')   # by place, no name is asked

    def test_values_are_cut_at_the_commas_that_are_theirs(self):
        self.assertEqual(case_names.values("1, 'a, b', NULL, f(2, 3), 'it''s', -4.5"), ["1", "'a, b'", "NULL", "f(2, 3)", "'it''s'", "-4.5"])


class VeriEQL(unittest.TestCase):
    LINE = {"index": 0, "schema": {"PERSON": {"PERSONID": "INT", "LAST NAME": "VARCHAR", "KEY": "BOOLEAN"},
                                   "ADDRESS": {"ADDRESSID": "INT", "CITY": "VARCHAR", "BORN": "DATE"}}}
    TEXT = ("CREATE TABLE PERSON (\n\tPERSONID INTEGER,\n\tLAST_NAME VARCHAR(20),\n\tKEY INTEGER\n);\n"
            "INSERT INTO PERSON VALUES (0, '2147483648', 1);\nINSERT INTO PERSON VALUES (1, NULL, 0);\n\n"
            "CREATE TABLE ADDRESS (\n\tADDRESSID INTEGER,\n\tCITY VARCHAR(20),\n\tBORN DATE\n);\n"
            "INSERT INTO ADDRESS VALUES (1, 'a, b', '1970-01-01');\n")

    def test_its_counterexample_is_written_in_the_case_files_names_and_a_boolean_as_one(self):
        self.assertEqual(verieql.inserts(self.TEXT, self.LINE, case_names.Names(CASE)), [
            "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (0, '2147483648', TRUE)",
            "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (1, NULL, FALSE)",
            "INSERT INTO Address (AddressId, \"city\", born) VALUES (1, 'a, b', '1970-01-01')"])
        self.assertEqual(verieql.written(self.TEXT)[0], "INSERT INTO PERSON VALUES (0, '2147483648', 1)")

    def test_a_counterexample_over_a_table_the_case_file_has_not_is_not_rewritten(self):
        with self.assertRaises(case_names.Unknown):
            verieql.inserts(self.TEXT.replace("ADDRESS", "ORDERS"), self.LINE, case_names.Names(CASE))


class Polygon(unittest.TestCase):
    SCHEMA = [{"TableName": "person", "PKeys": [], "FKeys": [], "Others": [
        {"Name": "personid", "Type": "int"}, {"Name": "last name", "Type": "varchar"}, {"Name": "key", "Type": "boolean"}]},
        {"TableName": "address", "PKeys": [], "FKeys": [], "Others": [
            {"Name": "addressid", "Type": "int"}, {"Name": "city", "Type": "varchar"}, {"Name": "born", "Type": "date"}]}]

    def test_its_counterexample_is_one_insert_a_row_in_the_case_files_names(self):
        cex = {"address": [["addressid", "born", "city"], [1, "1970-01-06", "it's"], [2, None, 7]],
               "person": [["personid", "last name", "key"], [3, "x", 1], [4, "y", False]]}
        self.assertEqual(polygon.inserts(cex, self.SCHEMA, case_names.Names(CASE)), [
            "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (3, 'x', TRUE)",
            "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (4, 'y', FALSE)",
            "INSERT INTO Address (AddressId, born, \"city\") VALUES (1, '1970-01-06', 'it''s')",
            "INSERT INTO Address (AddressId, born, \"city\") VALUES (2, NULL, '7')"])
        self.assertEqual(polygon.inserts({"person": [["personid", "last name", "key"]]}, self.SCHEMA, case_names.Names(CASE)), [])
        with self.assertRaises(case_names.Unknown):
            polygon.inserts({"person": [["id"], [1]]}, self.SCHEMA, case_names.Names(CASE))

    def test_the_bound_and_k_are_its_authors_for_their_sets_and_the_runs_for_any_other(self):
        keep = {k: os.environ.get(k) for k in ("SUITE_SET", "POLYGON_BOUND", "POLYGON_K", "POLYGON_K_ORDER_BY")}
        self.addCleanup(lambda: [os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v) for k, v in keep.items()])
        os.environ.update(POLYGON_BOUND="7", POLYGON_K="8", POLYGON_K_ORDER_BY="9")
        for name, case, want in (("verieql-literature", "00001.sql", (3, 4, 4)), ("verieql-calcite", "00001.sql", (2, 16, 16)),
                                 ("verieql-leetcode", "175/00001.sql", (2, 4, 2)), ("verieql-leetcode", "596/00001.sql", (5, 4, 2)),
                                 ("verieql-leetcode", "1661/00001.sql", (4, 4, 2))):
            os.environ["SUITE_SET"] = name
            self.assertEqual(polygon.settings(case), want + ("Polygon's runner for the set",))
        os.environ["SUITE_SET"] = "sqleq-mysql"
        self.assertEqual(polygon.settings("596/00001.sql")[:3], (7, 8, 9))
        self.assertIn("the run's", polygon.settings("a.sql")[3])
        del os.environ["POLYGON_K"]
        with self.assertRaises(RuntimeError):
            polygon.settings("a.sql")


class SQLSolver(unittest.TestCase):
    def test_its_neq_is_no_counterexample_and_no_answer_is_told_by_what_it_printed(self):
        read = sqlsolver.read
        self.assertEqual(read(["EQ"], [], 0), ("EQ", {"raw": "EQ"}))
        self.assertEqual(read(["NEQ"], ["a log line"], 0)[0], "UNKNOWN")
        self.assertEqual(read(["NEQ"], [], 0)[1]["raw"], "NEQ")
        self.assertEqual(read(["UNKNOWN"], ["Verifying pair 1", "1 UNKNOWN"], 0)[0], "UNKNOWN")
        self.assertIn("does not say which", read(["UNKNOWN"], [], 0)[1]["note"])
        self.assertEqual(read(["TIMEOUT"], [], 0), ("TIMEOUT", {"raw": "TIMEOUT"}))
        self.assertEqual(read(["MAYBE"], [], 0)[0], "ERROR")
        self.assertEqual(read(["EQ", "EQ"], [], 0)[0], "ERROR")
        verdict, more = read([], ["Exception in thread \"main\" java.lang.RuntimeException: org.apache.calcite.sql.parser.SqlParseException: "
                                  "Encountered \"t.$f\" at line 1, column 67.", "\tat sqlsolver.Foo.bar(Foo.java:1)"], 1)
        self.assertEqual(verdict, "UNSUPPORTED")
        self.assertIn("exit 1: Exception in thread", more["note"])
        self.assertEqual(read([], ["Exception in thread \"main\" java.lang.NullPointerException", "\tat sqlsolver.Foo.bar(Foo.java:1)"], 1)[0], "ERROR")
        self.assertEqual(read([], [], 137), ("ERROR", {"raw": None, "note": "exit 137"}))


class SQLution(unittest.TestCase):
    def test_a_bounded_answer_says_why_the_next_bound_gave_none(self):
        self.assertEqual(sqlution.stopped(3, ""), {"stopped": "time"})
        self.assertEqual(sqlution.stopped(3, "bound 4 unfinished at the time limit; 1 CHECK dropped"), {"stopped": "time"})
        self.assertEqual(sqlution.stopped(40, "the bound cap, 40"), {"stopped": "cap"})
        self.assertEqual(sqlution.stopped(2, "bound 3: java.lang.UnsupportedOperationException: unsupported function"),
                         {"stopped": "failed", "failed_bound": 3})
        self.assertEqual(sqlution.stopped(1, "out of memory at bound 2"), {"stopped": "memory", "failed_bound": 2})

    def test_its_counterexample_is_written_in_the_case_files_names(self):
        cex = ['INSERT INTO "person" ("personid", "last name", "key") VALUES (7, \'a, b\', true);',
               'INSERT INTO "address" ("addressid", "city", "born") VALUES (1, \'x\', \'1970-01-02\');']
        self.assertEqual(sqlution.inserts(cex, case_names.Names(CASE)), [
            "INSERT INTO `PERSON` (`PERSONID`, `Last Name`, `KEY`) VALUES (7, 'a, b', true)",
            "INSERT INTO Address (AddressId, \"city\", born) VALUES (1, 'x', '1970-01-02')"])
        with self.assertRaises(case_names.Unknown):
            sqlution.inserts(['INSERT INTO "orders" ("id") VALUES (1);'], case_names.Names(CASE))
        with self.assertRaises(case_names.Unknown):
            sqlution.inserts(["DELETE FROM person"], case_names.Names(CASE))


if __name__ == "__main__":
    unittest.main()
