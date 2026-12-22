#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The converters on made-up input, with no download, no tool and no engine: CI runs it.

    python3 -I bench/verieql-comparison/test_converters.py
"""

import importlib.util
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    """A fresh copy of a script here: make_cases.py keeps the chosen set's rules in globals."""
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def v(name):
    return {"value": name}


# A made-up line of VeriEQL's LeetCode file: its fields, none of its content.
LINE = {
    "index": 7, "file": "made-up/1999.csv", "states": ["EQU", "EQU", "TMO"], "times": [[0.5, 0.25], [1.0, 0.25], None],
    "schema": {"SHOPS": {"ID": "INT", "CITY": "VARCHAR"},
               "SALES": {"ID": "INT", "SHOPID": "INT", "AMOUNT": "INT", "SOLD": "DATE"}},
    "constraint": [{"foreign": [v("SALES__SHOPID"), v("SHOPS__ID")]},   # before the key it names
                   {"primary": [v("SHOPS__ID")]}, {"primary": [v("SALES__ID")]},
                   {"gt": [v("SALES__AMOUNT"), 0]},
                   {"imply": [v("SALES__AMOUNT"), v("SALES__ID")]},
                   {"foreign": [v("SHOPS__CITY"), v("SALES__AMOUNT")]}],   # to no key
    "pair": ["SELECT CITY FROM SHOPS WHERE ID NOT IN (SELECT SHOPID FROM SALES);",
             "SELECT CITY FROM SHOPS WHERE NOT EXISTS (SELECT 1 FROM SALES WHERE SALES.SHOPID = SHOPS.ID)"],
}

CASE = """\
-- VeriEQL LeetCode pair 7, problem 1999.
-- VeriEQL answered TMO in 2.00s.
-- Constraints VeriEQL assumes that this schema does not state:
--   imply {"imply":[{"value":"SALES__AMOUNT"},{"value":"SALES__ID"}]} (no CREATE TABLE states it)
--   foreign {"foreign":[{"value":"SHOPS__CITY"},{"value":"SALES__AMOUNT"}]} (SALES.AMOUNT is not a key of its own; SHOPS.CITY is still NOT NULL)

create table "shops" (
  "id" INTEGER NOT NULL,
  "city" VARCHAR NOT NULL,
  PRIMARY KEY ("id")
);
create table "sales" (
  "id" INTEGER NOT NULL,
  "shopid" INTEGER NOT NULL,
  "amount" INTEGER NOT NULL,
  "sold" DATE,
  PRIMARY KEY ("id"),
  FOREIGN KEY ("shopid") REFERENCES "shops" ("id"),
  CHECK ("amount" > 0)
);
SELECT CITY FROM SHOPS WHERE ID NOT IN (SELECT SHOPID FROM SALES);
SELECT CITY FROM SHOPS WHERE NOT EXISTS (SELECT 1 FROM SALES WHERE SALES.SHOPID = SHOPS.ID);
"""

# Made-up DDL in the dialects SQLution's sets use.
DDL = """\
CREATE TABLE shop (id INT PRIMARY KEY, city TEXT NOT NULL, CHECK (id > 0));
CREATE TABLE sale ("Id" INTEGER, shop_id INT REFERENCES shop(id), amount DECIMAL(10,2), note BLOB,
  UNIQUE (shop_id, amount));
CREATE UNIQUE INDEX s1 ON sale (Id);
CREATE VIEW v AS SELECT 1;
"""

SCHEMA = """\
create table "shop" (
  "id" INTEGER NOT NULL,
  "city" VARCHAR NOT NULL,
  PRIMARY KEY ("id")
);
create table "sale" (
  "id" INTEGER,
  "shop_id" INTEGER,
  "amount" NUMERIC,
  "note" VARCHAR,
  UNIQUE ("shop_id", "amount"),
  UNIQUE ("id"),
  FOREIGN KEY ("shop_id") REFERENCES "shop" ("id")
);"""


class VeriEQL(unittest.TestCase):
    def test_a_line_becomes_a_case_file(self):
        mc = load("make_cases")
        mc.choose("leetcode")
        body, entry = mc.convert(LINE)
        self.assertEqual(body, CASE)
        self.assertEqual(entry["problem"], "1999")
        self.assertEqual(entry["verieql"], "TMO")
        self.assertEqual([d.split(" ")[0] for d in entry["dropped"]], ["imply", "foreign"])

    def test_calcite_keeps_booleans_and_not_null(self):
        mc = load("make_cases")
        mc.choose("calcite")
        line = dict(LINE, schema={"T": {"A": "BOOLEAN", "B": "INT"}}, constraint=[{"not_null": v("T__B")}],
                    pair=["SELECT A FROM T", "SELECT A FROM T WHERE B = B"])
        body, _ = mc.convert(line)
        self.assertIn('"a" BOOLEAN,\n  "b" INTEGER NOT NULL\n', body)
        self.assertTrue(body.startswith("-- VeriEQL pair 7, made-up/1999.csv.\n"))


    def test_a_query_the_record_has_wrong_is_written_as_the_benchmark_file_has_it(self):
        import hashlib
        import json
        mc = load("make_cases")
        mc.choose("calcite")
        wrong, right = "SELECT A FROM T FROM B = B", "SELECT A FROM T WHERE B = B"
        sha = lambda q: hashlib.sha256(q.encode()).hexdigest()
        mc.CORRECTIONS = {("calcite", 7): (1, sha(wrong), 16, "FROM", "WHERE", sha(right))}
        line = dict(LINE, schema={"T": {"A": "INT", "B": "INT"}}, constraint=[], pair=["SELECT A FROM T", wrong])
        for spelling in ("postgres", "mysql"):
            body, entry = mc.convert(line, spelling)
            self.assertTrue(body.endswith(f"SELECT A FROM T;\n{right};\n"))
            self.assertIn("\n-- Corrected, query 2: FROM at character 16 of the record's text is WHERE, as VeriEQL's "
                          "benchmarks/calcite/calcite2.jsonlines has it.\n", body)
            self.assertEqual(entry["corrected"][:8], "query 2:")
        self.assertEqual(line["pair"][1], wrong)   # the line it was given is as it was
        # another text at that place is not the one the correction is for, and no other line has one
        for other in (dict(line, pair=["SELECT A FROM T", "SELECT B FROM T FROM A = A"]), dict(line, index=8)):
            body, entry = mc.convert(other)
            self.assertTrue(body.endswith(other["pair"][1] + ";\n"))
            self.assertNotIn("corrected", entry)
            self.assertNotIn("Corrected", body)
        # the check against the file VeriEQL is run on: the corrected text is what it compares
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "benchmark.jsonlines")
            with open(path, "w") as f:
                f.write(json.dumps({"index": 7, "pair": ["SELECT A FROM T", right]}) + "\n")
            mc.check([line], path)
            with self.assertRaises(SystemExit) as e:
                mc.check([dict(line, pair=["SELECT A FROM T", "SELECT A FROM T"])], path)
            self.assertIn("1 pair(s) with other queries", str(e.exception))
            with self.assertRaises(SystemExit):
                mc.check([line, line], path)   # another number of pairs


class Engines(unittest.TestCase):
    """The set's engine, the case files in its spelling, and counterexamples in that spelling too."""

    def test_the_engine_is_the_suite_tables_unless_overridden(self):
        se = load("suite_engine")
        old = os.environ.pop("ENGINE_OVERRIDES", None)
        try:
            self.assertEqual([se.engine_of(s) for s in ("leetcode", "calcite", "spider")], ["mysql", "postgres", "postgres"])
            os.environ["ENGINE_OVERRIDES"] = "calcite=mysql"
            self.assertEqual([se.engine_of(s) for s in ("calcite", "spider")], ["mysql", "sqlite"])
        finally:
            os.environ.pop("ENGINE_OVERRIDES", None)
            if old is not None:
                os.environ["ENGINE_OVERRIDES"] = old
        self.assertEqual([se.rendering(e) for e in ("mysql", "postgres", "sqlite")], ["cases-mysql", "cases", "cases"])

    def test_a_line_is_written_in_mysqls_spelling_too(self):
        mc = load("make_cases")
        mc.choose("leetcode")
        body, entry = mc.convert(LINE, "mysql")
        self.assertTrue(body.startswith("-- dialect: mysql\n-- VeriEQL LeetCode pair 7, problem 1999.\n"))
        for line in ("create table `SHOPS` (", "  `CITY` VARCHAR(255) NOT NULL,", "  `AMOUNT` INT NOT NULL,",
                     "  FOREIGN KEY (`SHOPID`) REFERENCES `SHOPS` (`ID`),", "  CHECK (`AMOUNT` > 0)"):
            self.assertIn(line + "\n", body)
        self.assertNotIn('"', body.split("create table", 1)[1])
        # the same pair, the same constraints stated and dropped
        self.assertEqual(body.split("\n")[-3:], CASE.split("\n")[-3:])
        self.assertEqual(entry, mc.convert(LINE)[1])
        # and bench/compare reads it as a MySQL case
        sys.path.insert(0, load("suite_engine").COMPARE)
        from lib import casefile
        case = casefile.parse(body)
        self.assertEqual((case.dialect, len(case.schema)), ("mysql", 2))

    def test_a_tools_insert_is_respelled_for_mysql(self):
        w = load("witnesses")
        self.assertEqual(w.mysql_names('INSERT INTO "shops" ("id", "city") VALUES (1, \'a "b" c\')'),
                         "INSERT INTO `SHOPS` (`ID`, `CITY`) VALUES (1, 'a \"b\" c')")
        self.assertEqual(w.mysql_names("INSERT INTO t VALUES ('open"), "INSERT INTO t VALUES ('open")

    def test_verieqls_integers_in_a_boolean_column_are_booleans_to_postgres(self):
        w = load("witnesses")
        cols = {"EMP": {"ID": "INTEGER", "SLACKER": "BOOLEAN", "NAME": "VARCHAR"}, "DEPT": {"ID": "INTEGER"}}
        self.assertEqual(w.verieql_booleans("INSERT INTO EMP VALUES (1, 0, 'a, (b)')", cols),
                         "INSERT INTO EMP VALUES (1, FALSE, 'a, (b)')")
        self.assertEqual(w.verieql_booleans("INSERT INTO emp VALUES (0, 1, NULL)", cols), "INSERT INTO emp VALUES (0, TRUE, NULL)")
        for same in ("INSERT INTO DEPT VALUES (1)", "INSERT INTO EMP VALUES (1, 0)", "INSERT INTO NOSUCH VALUES (1, 0, 'a')",
                     "INSERT INTO EMP (ID) VALUES (1)", "INSERT INTO EMP VALUES (1, 0, 'open)"):
            self.assertEqual(w.verieql_booleans(same, cols), same)

    def test_a_cvc5_model_becomes_inserts_in_either_spelling(self):
        w = load("witnesses")
        cols = {"SALES": {"ID": "INTEGER", "SOLD": "DATE", "AT": "TIME", "NOTE": "VARCHAR", "PRICE": "NUMERIC", "N": None}}
        model = [{"name": "sales", "rows": [[["1", "3", "60", "x'y", "1/3", None], "2"]]}]
        self.assertEqual(w.model_inserts(model, cols, False),
                         ["""INSERT INTO "sales" VALUES (1, (DATE '1970-01-01' + 3), (TIME '00:00:00' + 60 * INTERVAL """
                          """'1 second'), 'x''y', (1::numeric / 3), NULL)"""] * 2)
        self.assertEqual(w.model_inserts(model, cols, True),
                         ["""INSERT INTO `SALES` VALUES (1, DATE_ADD('1970-01-01', INTERVAL 3 DAY), SEC_TO_TIME(60), """
                          """'x''y', (1 / 3), NULL)"""] * 2)
        with self.assertRaises(ValueError):
            w.model_inserts([{"name": "sales", "rows": [[["1", "soon", "0", "", "1", None], "1"]]}], cols, False)


class SQLution(unittest.TestCase):
    def test_ddl_is_read_as_the_case_file_writes_it(self):
        sq = load("make_cases_sqlution")
        s = sq.read_ddl(DDL)
        self.assertEqual(s.ddl(), SCHEMA)
        self.assertEqual(s.dropped, ["CHECK on shop", "sale.note of type BLOB, read as VARCHAR",
                                     "a statement other than CREATE TABLE: CREATE VIEW v"])

    def test_verieql_is_told_at_least_the_case_files_constraints(self):
        schema, cons, more = load("make_cases_sqlution").read_ddl(DDL).verieql()
        self.assertEqual(schema["SALE"], {"ID": "INT", "SHOP_ID": "INT", "AMOUNT": "NUMERIC", "NOTE": "VARCHAR"})
        self.assertIn({"primary": [v("SALE__SHOP_ID"), v("SALE__AMOUNT")]}, cons)
        self.assertIn({"foreign": [v("SALE__SHOP_ID"), v("SHOP__ID")]}, cons)
        self.assertEqual(more, ["UNIQUE sale (shop_id, amount) NOT NULL, as VeriEQL reads a key",
                                "UNIQUE sale (id) NOT NULL, as VeriEQL reads a key",
                                "sale.shop_id NOT NULL, as VeriEQL reads a reference"])

    def test_a_case_file_reads_back(self):
        sq = load("make_cases_sqlution")
        queries = ["SELECT count(*) FROM shop WHERE city = 'Oslo'", "SELECT count(id) FROM shop WHERE city = 'Oslo'"]
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "00007.sql")
            with open(path, "w") as f:
                f.write("-- a made-up pair.\n\n" + sq.read_ddl(DDL).ddl() + "\n"
                        + "\n".join(q + ";" for q in queries) + "\n")
            schema, pair = sq.read_case(path)
        self.assertEqual(schema.ddl(), SCHEMA)
        self.assertEqual(pair, queries)

    def test_a_quoted_name_of_the_schema_is_lower_cased(self):
        sq = load("make_cases_sqlution")
        q, n = sq.requote('SELECT "YEAR", "Other" FROM t WHERE x = \'"YEAR"\'', {"year"}, '"')
        self.assertEqual((q, n), ('SELECT "year", "Other" FROM t WHERE x = \'"YEAR"\'', 1))


class ParSEval(unittest.TestCase):
    def test_its_inserts_are_split_outside_quotes_and_name_no_schema(self):
        pv = load("parseval_run")
        script = ('INSERT INTO "public"."t" ("a", "b") VALUES (1, \'x;\'\'y -- z\');\n'
                  'INSERT INTO "public"."public" ("a") VALUES (\'INSERT INTO "public"."t"\');')
        self.assertEqual([pv.unqualified(i) + ";" for i in pv.split(script, comments=False)],
                         ['INSERT INTO "t" ("a", "b") VALUES (1, \'x;\'\'y -- z\');',
                          'INSERT INTO "public" ("a") VALUES (\'INSERT INTO "public"."t"\');'])

    def test_a_case_file_is_its_statements_without_comment_lines(self):
        pv = load("parseval_run")
        self.assertEqual(pv.split("-- a pair\nCREATE TABLE t (a INT);\nSELECT a FROM t;\n  -- x\nSELECT 'a;b' FROM t\n"),
                         ["CREATE TABLE t (a INT)", "SELECT a FROM t", "SELECT 'a;b' FROM t"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
