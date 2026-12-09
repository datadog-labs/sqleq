#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The two converters on made-up input, with no download and no tool: CI runs it.

    python3 -I bench/verieql-comparison/test_converters.py
"""

import importlib.util
import os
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


if __name__ == "__main__":
    unittest.main(verbosity=2)
