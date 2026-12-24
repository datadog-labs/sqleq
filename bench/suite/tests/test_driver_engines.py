#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What the drivers of SQLWitness, ParSEval and LASSO do with a counterexample and with the
MySQL server's password.

    python3 -I bench/suite/tests/test_driver_engines.py

No tool or engine is needed: these are the drivers' own functions, on made-up answers.
"""
import datetime
import decimal
import importlib.util
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
DRIVERS = os.path.join(os.path.dirname(HERE), "drivers")
sys.path.insert(0, DRIVERS)
import case_names   # noqa: E402
import engines      # noqa: E402


def driver(name):
    """A driver's file as a module: it has its tool's name, so it is not imported by that name."""
    spec = importlib.util.spec_from_file_location("driver_" + name, os.path.join(DRIVERS, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CASE = """-- dialect: mysql
CREATE TABLE `Person` (`PersonId` INT NOT NULL, `Last Name` VARCHAR(255), PRIMARY KEY (`PersonId`));
CREATE TABLE EMP (EMPNO INTEGER NOT NULL, "Hired" DATE);
SELECT 1 FROM Person;
SELECT 2 FROM EMP;
"""


class Respelled(unittest.TestCase):
    def setUp(self):
        self.names = case_names.Names(CASE)

    def test_a_tools_insert_gets_the_case_files_names_and_keeps_its_values(self):
        for said, want in (
                # ParSEval: every name quoted, a PostgreSQL table with its schema
                ('INSERT INTO "public"."emp" ("empno", "hired") VALUES (1, CAST(\'2020-01-31\' AS DATE))',
                 'INSERT INTO EMP (EMPNO, "Hired") VALUES (1, CAST(\'2020-01-31\' AS DATE))'),
                # LASSO: double quotes whatever the engine, several rows, a `;` at the end
                ('INSERT INTO "Person" ("PersonId", "Last Name") VALUES (1, \'a;\nb\'), (2, NULL);',
                 "INSERT INTO `Person` (`PersonId`, `Last Name`) VALUES (1, 'a;\nb'), (2, NULL)"),
                ("insert into `person` (`last name`)\nvalues ('x (VALUES (1))')",
                 "INSERT INTO `Person` (`Last Name`) values ('x (VALUES (1))')")):
            self.assertEqual(engines.respelled(said, self.names), want)

    def test_what_is_no_insert_of_the_case_files_tables_is_told(self):
        for said, word in (('INSERT INTO "orders" ("id") VALUES (1)', "no table orders"),
                           ('INSERT INTO "emp" ("salary") VALUES (1)', "no column salary"),
                           ("INSERT INTO emp VALUES (1, NULL)", "not `INSERT INTO t"),
                           ("PRAGMA foreign_keys = ON", "not `INSERT INTO t")):
            with self.assertRaises(case_names.Unknown) as raised:
                engines.respelled(said, self.names)
            self.assertIn(word, str(raised.exception))


class Password(unittest.TestCase):
    def setUp(self):
        before = os.environ.get("SQLEQ_MYSQL_URL")
        self.addCleanup(lambda: os.environ.pop("SQLEQ_MYSQL_URL", None) if before is None else os.environ.update(SQLEQ_MYSQL_URL=before))
        os.environ["SQLEQ_MYSQL_URL"] = "mysql://root:p%40ss%2Fw0rd@127.0.0.1:3307/fuzz"

    def test_the_server_is_read_from_the_url_and_a_tools_url_is_made_of_it(self):
        self.assertEqual(engines.mysql_server(), {"host": "127.0.0.1", "port": 3307, "user": "root", "password": "p@ss/w0rd"})
        self.assertEqual(engines.mysql_url("mysql+pymysql", "scratch_s03"), "mysql+pymysql://root:p%40ss%2Fw0rd@127.0.0.1:3307/scratch_s03")

    def test_the_password_is_taken_out_of_what_a_tool_printed_in_either_spelling(self):
        said = "Access denied (using password 'p@ss/w0rd') for mysql://root:p%40ss%2Fw0rd@127.0.0.1"
        self.assertEqual(engines.masked(said), "Access denied (using password '***') for mysql://root:***@127.0.0.1")
        del os.environ["SQLEQ_MYSQL_URL"]
        self.assertEqual(engines.masked(said), said)   # no server, nothing to hide

    def test_a_scratch_database_has_the_slots_name(self):
        before = os.environ.get("SUITE_SLOT")
        self.addCleanup(lambda: os.environ.pop("SUITE_SLOT", None) if before is None else os.environ.update(SUITE_SLOT=before))
        os.environ["SUITE_SLOT"] = "s03"
        self.assertEqual(engines.tag(), "s03")
        os.environ["SUITE_SLOT"] = "a-b.c"
        self.assertEqual(engines.tag(), "a_b_c")
        os.environ["SUITE_SLOT"] = "a-slot-with-a-very-long-name-01"   # a database's name has 64 characters on MySQL
        long = engines.tag()
        self.assertEqual((len(long), long[:12]), (20, "a_slot_with_"))
        os.environ["SUITE_SLOT"] = "a-slot-with-a-very-long-name-02"
        self.assertNotEqual(engines.tag(), long)


class Sqlwitness(unittest.TestCase):
    def test_a_value_is_a_literal_of_the_pairs_engine(self):
        d = driver("sqlwitness")
        values = [None, True, 3, decimal.Decimal("1.50"), 0.5, float("inf"), datetime.date(2020, 1, 31),
                  datetime.datetime(2020, 1, 31, 12, 0, 5), "it's a\\b"]
        self.assertEqual([d.literal(v, "postgresql") for v in values],
                         ["NULL", "true", "3", "1.50", "0.5", "'inf'::float8", "'2020-01-31'", "'2020-01-31 12:00:05'", "'it''s a\\b'"])
        self.assertEqual([d.literal(v, "mysql") for v in values],
                         ["NULL", "true", "3", "1.50", "0.5", "NULL", "'2020-01-31'", "'2020-01-31 12:00:05'", "'it''s a\\\\b'"])
        self.assertEqual([d.literal(v, "sqlite") for v in values],
                         ["NULL", "1", "3", "1.50", "0.5", "9e999", "'2020-01-31'", "'2020-01-31 12:00:05'", "'it''s a\\b'"])

    def test_its_database_becomes_rows_of_the_case_files_tables_in_the_cases_order(self):
        d = driver("sqlwitness")
        data = {"emp": [["hired", "empno"], [datetime.date(2020, 1, 31), 1]], "person": [["personid", "last name"]]}
        got = d.tables(data, {"person": ["personid", "last name"], "emp": ["empno", "hired"]}, "mysql")
        self.assertEqual(got, [{"table": "emp", "columns": ["hired", "empno"], "rows": [["'2020-01-31'", "1"]]}])   # no row, no table
        names = case_names.Names(CASE)
        self.assertEqual([names.insert(t["table"], t["columns"], row) for t in got for row in t["rows"]],
                         ['INSERT INTO EMP ("Hired", EMPNO) VALUES (\'2020-01-31\', 1)'])

    def test_its_process_id_carries_the_slots_name_where_it_names_a_database(self):
        d = driver("sqlwitness")
        seen = d._Os("s03")
        self.assertEqual(str(seen.getpid()), "s03_%d" % os.getpid())
        self.assertEqual("worker_db_%s" % seen.getpid(), "worker_db_s03_%d" % os.getpid())
        self.assertEqual(f"PID {seen.getpid()}", "PID s03_%d" % os.getpid())
        self.assertIs(seen.path, os.path)   # and the rest of os is os


class Lasso(unittest.TestCase):
    def test_its_dataset_is_cut_at_the_semicolons_that_end_a_statement(self):
        d = driver("lasso")
        self.assertEqual(d.statements('INSERT INTO "t" ("a") VALUES (\'x;\ny\');\nINSERT INTO "t" ("a") VALUES (\'it\'\'s\');\n'),
                         ['INSERT INTO "t" ("a") VALUES (\'x;\ny\');', 'INSERT INTO "t" ("a") VALUES (\'it\'\'s\');'])
        self.assertEqual(d.statements(""), [])


if __name__ == "__main__":
    unittest.main()
