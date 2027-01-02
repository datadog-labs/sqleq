#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What drivers/sqleq.py, qed.py and spes.py make of their tools' words, without the tools.

    python3 -I bench/suite/tests/test_drivers_sqleq_qed_spes.py
"""
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "drivers"))
import qed      # noqa: E402
import rows     # noqa: E402
import spes     # noqa: E402
import sqleq    # noqa: E402

# a suite's reader of a case's schema, as much of it as drivers/sqleq.py asks for
CASEFILE = '''
import re
class Case:
    def __init__(self, schema): self.schema = schema
def read(path):
    with open(path) as f:
        text = " ".join(line for line in f.read().splitlines() if not line.startswith("--"))
    st = [s.strip() for s in text.split(";") if s.strip()]
    return Case(st[:-2])
'''
DDL = '''
import re
NAME = r'(?:"(?:[^"]|"")+"|`(?:[^`]|``)+`|[\\w$]+)'
CREATE_TABLE = rf"(?is)create\\s+table\\s+({NAME})\\s*\\((.*)\\)[^)]*$"
def unquote(name): return name[1:-1] if name[0] in '"`' else name
class Column:
    def __init__(self, type): self.type = type
class Table:
    def __init__(self, columns): self.columns = columns
class Schema:
    def __init__(self): self.tables = {}
def read(case):
    s = Schema()
    for st in case.schema:
        m = re.match(CREATE_TABLE, st)
        s.tables[unquote(m.group(1))] = Table([Column(" ".join(c.split()[1:]).upper()) for c in m.group(2).split(",")])
    return s
'''


def lowered(**more):
    return {"name": "pair.sql", "status": "lowered", "lowered": True, "lower_wall": 0.25, **more}


class Sqleq(unittest.TestCase):
    def test_a_pair_the_frontend_does_not_lower_is_not_taken_by_a_prover(self):
        refused = {"status": "refused", "lowered": False, "lower_wall": 0.01, "refuse_kind": "unsupported",
                   "message": "unsupported: window function (OVER)\nmore"}
        for axis in ("sqleq-solver", "cvc5", "cvc5-bounded"):
            verdict, seconds, more = sqleq.answer_of(axis, refused)
            self.assertEqual((verdict, seconds, more["raw"]), ("UNSUPPORTED", 0.01, "frontend refused"))
            self.assertEqual(more["note"], "unsupported: window function (OVER)")
        # a kind the message does not begin with goes before it
        self.assertEqual(sqleq.unlowered({**refused, "refuse_kind": "parse", "message": "expected FROM"})[2]["note"], "parse: expected FROM")
        self.assertEqual(sqleq.unlowered({**refused, "refuse_kind": "schema", "message": ""})[2]["note"], "schema")
        self.assertEqual(sqleq.answer_of("cvc5", {"status": "timeout", "lowered": False, "lower_wall": 10.0})[0], "TIMEOUT")
        self.assertEqual(sqleq.answer_of("cvc5", {"status": "panic", "lowered": False})[0], "ERROR")
        # the fuzzer reads the pair itself
        self.assertEqual(sqleq.answer_of("fuzz", {**refused, "f_verdict": "counterexample", "f_ms": 200, "f_note": "t=[('1')]"})[0], "NEQ")

    def test_a_counterexample_of_a_further_round_says_which(self):
        found = {"f_verdict": "counterexample", "f_ms": 4200, "f_note": "t=[('1')]",
                 "f_raw": {"label": "NOT-EQUIVALENT", "budget_s": 8.0, "further": "round 3 (24 rows, 24 trials)"}}
        verdict, seconds, more = sqleq.answer_of("fuzz", found)
        self.assertEqual((verdict, seconds, more["further"]), ("NEQ", 4.2, "round 3 (24 rows, 24 trials)"))
        # and one of the fixed trials says nothing of a round, with a budget or without
        for raw in ({"label": "NOT-EQUIVALENT", "budget_s": 8.0}, {"label": "NOT-EQUIVALENT"}, None):
            self.assertNotIn("further", sqleq.answer_of("fuzz", {**found, "f_raw": raw})[2])

    def test_the_seconds_are_the_lowering_and_the_axiss_own(self):
        self.assertEqual(sqleq.answer_of("sqleq-solver", lowered(s_bucket="proved", s_ms=500))[:2], ("EQ", 0.75))
        self.assertEqual(sqleq.answer_of("cvc5", lowered(c_bucket="proved", c_ms=1000))[:2], ("EQ", 1.25))
        self.assertEqual(sqleq.answer_of("cvc5-bounded", lowered(b_bucket="no-model", b_ms=250, b_raw={"bound": 40}))[:2], ("BOUNDED", 0.5))
        self.assertEqual(sqleq.answer_of("fuzz", lowered(f_verdict="no-counterexample", f_ms=1500))[:2], ("UNKNOWN", 1.5))

    def test_each_axis_words_are_the_verdicts_of_december(self):
        def said(axis, **row):
            verdict, _, more = sqleq.answer_of(axis, lowered(**row))
            return verdict, more["raw"]
        self.assertEqual([said("sqleq-solver", s_bucket=b)[0] for b in ("proved", "proved-literal", "no-proof", "timeout", "unsupported", "error", None)],
                         ["EQ", "EQ", "UNKNOWN", "TIMEOUT", "UNSUPPORTED", "ERROR", "ERROR"])
        self.assertEqual(said("sqleq-solver", s_bucket="proved-literal"), ("EQ", "proved-literal"))
        self.assertEqual([said("cvc5", c_bucket=b)[0] for b in ("proved", "proved-literal", "model", "timeout", "no-proof", "unknown", "unsupported", "error")],
                         ["EQ", "EQ", "NEQ", "TIMEOUT", "UNKNOWN", "UNKNOWN", "UNSUPPORTED", "ERROR"])
        self.assertEqual(said("cvc5", c_bucket="error", c_note="TIMEOUT after the grace")[0], "TIMEOUT")
        self.assertEqual([said("cvc5-bounded", b_bucket=b, b_raw={"bound": 2})[0] for b in ("model", "proved-literal", "no-model", "timeout", "unknown", "unsupported", "error")],
                         ["NEQ", "EQ", "BOUNDED", "BOUNDED", "BOUNDED", "UNSUPPORTED", "ERROR"])
        # out of time before any size of database was ruled out is no bound
        self.assertEqual([said("cvc5-bounded", b_bucket=b, b_raw={"bound": 0})[0] for b in ("timeout", "unknown")], ["TIMEOUT", "UNKNOWN"])
        self.assertEqual(said("cvc5-bounded", b_bucket="timeout")[0], "TIMEOUT")
        self.assertEqual(sqleq.answer_of("cvc5-bounded", lowered(b_bucket="timeout", b_raw={"bound": 7}))[2]["k"], 7)
        # k is of BOUNDED alone: a model found at size 2 bounds nothing
        found = sqleq.answer_of("cvc5-bounded", lowered(b_bucket="model", b_raw={"bound": 2}))[2]
        self.assertEqual((found["k"], found["bound"]), (None, 2))
        self.assertEqual([said("fuzz", f_verdict=w)[0] for w in ("counterexample", "no-counterexample", "timeout", "error", "no-tables", "nondet-skip", "counterexample-gather", None)],
                         ["NEQ", "UNKNOWN", "TIMEOUT", "ERROR", "UNSUPPORTED", "UNSUPPORTED", "UNSUPPORTED", "ERROR"])
        verdict, _, more = sqleq.answer_of("fuzz", lowered(f_verdict="error", f_note="relation t does not exist", f_raw={"label": "ERROR: relation t does not exist"}))
        self.assertEqual((verdict, more["raw"], more["note"]), ("ERROR", "error", "relation t does not exist"))

    def test_the_fuzzers_error_says_who_did_not_take_the_pair(self):
        # what the real fuzzer says of real pairs: tests/fuzz/cli.rs holds it to the same rows
        with open(os.path.join(HERE, "../../../tests/data/fuzz_errors.json"), encoding="utf-8") as f:
            cases = json.load(f)
        self.assertEqual({c["driver"] for c in cases}, {"ENGINE-REFUSED", "UNSUPPORTED", "ERROR"})
        for c in cases:
            verdict, _, more = sqleq.answer_of("fuzz", {"f_verdict": "error", "f_note": c["f_note"], "f_raw": c["f_raw"]})
            self.assertEqual((verdict, more["raw"], more["note"]), (c["driver"], "error", c["f_note"]), c["why"])
            self.assertIn(verdict, rows.VERDICTS)

    def test_an_error_nobody_refused_or_declined_stays_an_error(self):
        for note in ("error: cannot run /nonexistent/postgres: No such file or directory (os error 2)",
                     "error: the MySQL engine is not in this build", "error: cannot read pair.sql: Permission denied",
                     "sqleq-fuzz exit 101", "panic: boom", 'ddl: column "zz" does not exist', "canceling statement due to statement timeout", "", None):
            self.assertEqual(sqleq.answer_of("fuzz", {"f_verdict": "error", "f_note": note, "f_raw": None})[0], "ERROR", note)
        # a function of the pair can raise the words the fuzzer declines a pair with
        raised = {"f_verdict": "error", "f_note": "error: cannot cut it", "f_raw": {"label": "ERROR:error: cannot cut it"}}
        self.assertEqual(sqleq.answer_of("fuzz", raised)[0], "ERROR")

    def test_a_proof_of_the_rows_alone_is_a_verdict_of_its_own_whatever_the_reason(self):
        def said(axis, reason, **row):
            order = {"finding": "unordered", **({"reason": reason} if reason else {})}
            verdict, _, more = sqleq.answer_of(axis, lowered(order=order, **row))
            return verdict, more["raw"], more["note"], more["order"]
        proofs = [("sqleq-solver", {"s_bucket": "proved-unordered"}), ("sqleq-solver", {"s_bucket": "proved-literal-unordered"}),
                  ("cvc5", {"c_bucket": "proved-unordered"}),
                  ("cvc5", {"c_bucket": "proved-literal-unordered"}), ("cvc5-bounded", {"b_bucket": "proved-literal-unordered"})]
        self.assertIn("EQ-UNORDERED", rows.VERDICTS)
        for axis, row in proofs:
            word = next(iter(row.values()))
            # one query alone ends in an ORDER BY, or both do and the order is not shown: the same
            # verdict, and the reason beside it for the tables
            for reason in ("one-side", "differs", "not-compared"):
                verdict, raw, note, order = said(axis, reason, **row)
                self.assertEqual((verdict, raw, order), ("EQ-UNORDERED", word, reason), axis)
                self.assertTrue(note.startswith(f"{word} ({reason})"), note)
            self.assertIn("the suite compares no order there", said(axis, "one-side", **row)[2])
            # a row that does not say why has the verdict and no reason
            self.assertEqual(said(axis, None, **row)[::3], ("EQ-UNORDERED", None), axis)
            verdict, _, more = sqleq.answer_of(axis, lowered(**row))
            self.assertEqual((verdict, more["order"]), ("EQ-UNORDERED", None), axis)
            self.assertIn("no reason given", more["note"])
        # a word of the rows alone bounds nothing
        self.assertIsNone(sqleq.answer_of("cvc5-bounded", lowered(b_bucket="proved-literal-unordered", b_raw={"bound": 3},
                                                                 order={"finding": "unordered", "reason": "one-side"}))[2]["k"])
        # the solver's own note stays
        self.assertIn("by the literal rule", said("sqleq-solver", "differs", s_bucket="proved-literal-unordered", s_note="by the literal rule")[2])
        # every other word is as it was, whatever the row's order, and has no reason beside it
        for axis, reason, row, want in (("sqleq-solver", "differs", {"s_bucket": "no-proof"}, ("UNKNOWN", "no-proof")),
                                        ("cvc5", "one-side", {"c_bucket": "model"}, ("NEQ", "model"))):
            verdict, _, more = sqleq.answer_of(axis, lowered(order={"finding": "unordered", "reason": reason}, **row))
            self.assertEqual((verdict, more["raw"]), want)
            self.assertNotIn("order", more)
        self.assertEqual(sqleq.answer_of("sqleq-solver", lowered(s_bucket="proved", order={"finding": "same"}))[0], "EQ")
        # the fuzzer found no rows that differ, and says it did not compare their order
        verdict, _, more = sqleq.answer_of("fuzz", lowered(f_verdict="no-counterexample-unordered", f_ms=10,
                                                           f_raw={"order": {"finding": "unordered", "reason": "differs"}}))
        self.assertEqual((verdict, more["raw"]), ("UNKNOWN", "no-counterexample-unordered"))
        self.assertIn("not their order (differs)", more["note"])
        self.assertEqual(sqleq.answer_of("fuzz", lowered(f_verdict="no-counterexample-unordered"))[0], "UNKNOWN")

    def test_a_plan_with_the_sort_keys_in_it_is_a_proof_of_the_lists_and_its_model_no_answer(self):
        keys = {"finding": "keys"}
        # the plan carries the values the two queries sort by: a proof of it is of the two lists
        for axis, row in (("sqleq-solver", {"s_bucket": "proved"}), ("cvc5", {"c_bucket": "proved"}),
                          ("cvc5-bounded", {"b_bucket": "proved-literal", "b_raw": {"bound": 3}})):
            self.assertEqual(sqleq.answer_of(axis, lowered(order=keys, **row))[0], "EQ", axis)
        self.assertEqual(sqleq.answer_of("sqleq-solver", lowered(order=keys, s_bucket="no-proof"))[0], "UNKNOWN")
        self.assertEqual(sqleq.answer_of("cvc5-bounded", lowered(order=keys, b_bucket="no-model", b_raw={"bound": 3}))[0], "BOUNDED")
        # a model of it may differ in a sort key alone: no instance on which the two results differ
        for axis, row in (("cvc5", {"c_bucket": "model", "c_note": "t=[(1)]"}), ("cvc5-bounded", {"b_bucket": "model", "b_note": "t=[(1)]", "b_raw": {"bound": 1}})):
            verdict, _, more = sqleq.answer_of(axis, lowered(order=keys, **row))
            self.assertEqual((verdict, more["raw"]), ("UNKNOWN", "model"), axis)
            self.assertTrue(more["note"].startswith("model of the plan with the pair's sort keys as columns"), more["note"])
            self.assertTrue(more["note"].endswith("t=[(1)]"), more["note"])
            # under any other finding a model is the answer it was
            for order in ({"finding": "same"}, {"finding": "unordered", "reason": "differs"}, None):
                self.assertEqual(sqleq.answer_of(axis, lowered(order=order, **row) if order else lowered(**row))[0], "NEQ", axis)
        self.assertIsNone(sqleq.answer_of("cvc5-bounded", lowered(order=keys, b_bucket="model", b_raw={"bound": 1}))[2]["k"])

    def test_the_same_rows_in_another_order_refute_where_the_suite_compares_the_order(self):
        cex = "order: the same rows, and B's are not in the order of A's ORDER BY (column 1 of the result)  |  t=[('1'); ('2')]"

        def said(order):
            raw = {"order": order} if order else {}
            verdict, _, more = sqleq.answer_of("fuzz", lowered(f_verdict="counterexample-order", f_ms=10, f_note=cex, f_raw=raw))
            return verdict, more["raw"], more["note"]

        # both queries end in an ORDER BY: the suite compares the two lists, and they differ
        for order in ({"finding": "unordered", "reason": "differs"}, {"finding": "unordered", "reason": "not-compared"},
                      {"finding": "same"}, None):
            self.assertEqual(said(order), ("NEQ", "counterexample-order", ""), order)
        # one query alone does: the suite compares no order, and the rows were the same
        verdict, raw, note = said({"finding": "unordered", "reason": "one-side"})
        self.assertEqual((verdict, raw), ("UNKNOWN", "counterexample-order"))
        self.assertTrue(note.startswith("counterexample-order (one-side)") and note.endswith(cex), note)
        # the instance is the counterexample, without the sentence that says what it shows
        self.assertEqual(sqleq.order_instance(cex), "t=[('1'); ('2')]")
        self.assertEqual(sqleq.fuzz_cex(sqleq.order_instance(cex), {"t": ("t", ["INT"])}, False),
                         ["INSERT INTO t VALUES ('1')", "INSERT INTO t VALUES ('2')"])
        self.assertEqual(sqleq.order_instance("t=[('1')]"), "t=[('1')]")

    def test_sqleq_check_is_asked_as_run_sqleq_sh_asks_it(self):
        env = {"SQLEQ_BIN": "/b", "CVC5_BOUND": "40", "FUZZ_BUDGET": "8"}
        head = ["/b/sqleq-check", "--expect", "report-only", "--no-retry", "-q", "-t"]
        self.assertEqual(sqleq.command("sqleq-solver", env), head + ["10", "-j", "1", "--axes", "frontend,sqleq-solver", "--bin-dir", "/b",
                                                                    "--sqleq-solver-bin", "/b/sqleq-solver", "--sqleq-solver-jobs", "1"])
        self.assertEqual(sqleq.command("cvc5", env)[5:], ["-t", "10.5", "-j", "1", "--axes", "frontend,cvc5", "--bin-dir", "/b", "--cvc5-bin", "/b/sqleq-cvc5"])
        self.assertEqual(sqleq.command("cvc5-bounded", env)[-2:], ["--cvc5-bound", "40"])
        fuzz = ["-t", "10", "-j", "1", "--axes", "fuzz", "--bin-dir", "/b"]
        self.assertEqual(sqleq.command("fuzz", env)[5:], fuzz + ["--fuzz-budget", "8"])
        self.assertEqual(sqleq.command("fuzz", {**env, "FUZZ_BUDGET": "7.5"})[-2:], ["--fuzz-budget", "7.5"])
        self.assertEqual(sqleq.command("fuzz", {**env, "FUZZ_BUDGET": "0"})[5:], fuzz)   # its fixed trials alone
        with self.assertRaises(KeyError):
            sqleq.command("cvc5-bounded", {**env, "CVC5_BOUND": ""})   # a bound nobody said is no bound
        with self.assertRaises(KeyError):
            sqleq.command("fuzz", {**env, "FUZZ_BUDGET": ""})           # nor a budget
        for over in ("10", "12", "-1", "nan"):   # sqleq-check ends the fuzzer at T with no answer at all
            with self.assertRaises(ValueError):
                sqleq.command("fuzz", {**env, "FUZZ_BUDGET": over})

    def test_cvc5s_own_limit_is_the_limit_of_the_run(self):
        def own(budget):   # src/check/axes/cvc5.rs, budget
            ms = int(budget * 1000)
            return ms - 2 * min(max(ms // 20, 50), 250)
        for t in (0.2, 0.899, 0.9, 1, 2, 4.499, 4.5, 10, 16, 20, 60, 600):
            self.assertEqual(own(sqleq.cvc5_budget(t)), round(t * 1000), t)
        self.assertEqual(sqleq.cvc5_budget(10), 10.5)
        self.assertEqual(sqleq.cvc5_budget(1), 1.11)
        self.assertEqual(sqleq.cvc5_budget(0.2), 0.3)

    def test_a_cvc5_model_is_written_as_rows_by_each_columns_type(self):
        tables = {"emp": ('"Emp"', ["INT", "VARCHAR", "BOOLEAN", "NUMERIC", "DATE", "TIME"]), "dept": ("DEPT", ["INTEGER"])}
        model = {"tables": [{"name": "emp", "rows": [[["-1", "'it's'", "true", "3/2", "-2", "3600"], 2], [[None, "''", None, "1.5", None, None], 1]]},
                            {"name": "dept", "rows": []}]}
        self.assertEqual(sqleq.model_cex(model, tables, False), [
            """INSERT INTO "Emp" VALUES (-1, 'it''s', true, (3::numeric / 2), (DATE '1970-01-01' + -2), (TIME '00:00:00' + 3600 * INTERVAL '1 second'))"""] * 2 + [
            """INSERT INTO "Emp" VALUES (NULL, '', NULL, 1.5, NULL, NULL)"""])
        tables["emp"] = ("`Emp`", tables["emp"][1])
        model["tables"][0]["rows"] = [[["7", "'a\\b'", "false", "3/2", "1", "59"], 1]]
        self.assertEqual(sqleq.model_cex(model, tables, True), [
            "INSERT INTO `Emp` VALUES (7, 'a\\\\b', false, (3 / 2), DATE_ADD('1970-01-01', INTERVAL 1 DAY), SEC_TO_TIME(59))"])
        # sqleq-cvc5 writes every character of a string as it is; MySQL's text holds U+0000, which a statement spells \0
        self.assertEqual(sqleq.text_literal("a\0", True), "'a\\0'")
        self.assertEqual(sqleq.text_literal("a\x01", False), "'a\x01'")
        self.assertEqual(sqleq.model_cex({"tables": []}, tables, False), [])   # the empty database

    def test_a_cvc5_model_of_a_sqlite_pair_is_written_as_typed_rows(self):
        # In the SQLite dialect a column declared a date holds a string, an integer type of any name 64 bits, a VARCHAR any length
        tables = {"t": ("t", ["INTEGER", "SMALLINT", "VARCHAR(3)", "TEXT", "DATE", "DATETIME"])}
        model = {"tables": [{"name": "t", "rows": [[["-1", "70000", "'it's long'", "'a\\b'", "'2020-01-02'", "''"], 1], [[None] * 6, 2]]}]}
        self.assertEqual(sqleq.model_cex(model, tables, False, True), [
            """INSERT INTO t VALUES (-1, 70000, 'it''s long', 'a\\b', '2020-01-02', '')"""] + [
            "INSERT INTO t VALUES (NULL, NULL, NULL, NULL, NULL, NULL)"] * 2)
        # A string SQLite stores as a number in a column declared a date is no typed row, and a float has no value in a model
        for value, ty, word in (("'2020'", "DATE", "stores as a number"), ("' -1.5e3 '", "DATETIME", "stores as a number"),
                                ("'.5'", "TIMESTAMP", "stores as a number"), ("12", "DATE", "the type DATE"),
                                ("x!1", "REAL", "the type REAL"), ("'a'", "INTEGER", "the type INTEGER"), ("1", "TEXT", "the type TEXT")):
            with self.assertRaises(sqleq.NoStatements) as e:
                sqleq.model_value(value, ty, False, True)
            self.assertIn(word, str(e.exception))
        self.assertEqual(sqleq.model_value("'0x10'", "DATE", False, True), "'0x10'")   # not a number to SQLite

    def test_a_model_that_cannot_be_written_for_certain_is_not_written(self):
        tables = {"t": ("t", ["TIMESTAMP"]), "u": ("u", ["INT", "INT"])}
        for model, word in (({"tables": [{"name": "t", "rows": [[["12"], 1]]}]}, "the type TIMESTAMP"),
                            ({"tables": [{"name": "u", "rows": [[["1"], 1]]}]}, "1 values for the 2 columns"),
                            ({"tables": [{"name": "u", "rows": [[["1", "x!1"], 1]]}]}, "the value x!1"),
                            ({"tables": [{"name": "v", "rows": []}]}, "none of the case's"),
                            ({"tables": [{"name": "u", "rows": [[["1", "2"], 10 ** 9]]}]}, "more than 10000 rows")):
            with self.assertRaises(sqleq.NoStatements) as e:
                sqleq.model_cex(model, tables, False)
            self.assertIn(word, str(e.exception))
        with self.assertRaises(sqleq.NoStatements):
            sqleq.model_value("86400", "TIME", False)

    def test_the_fuzzers_counterexample_is_read_as_tables_of_literals(self):
        text = "dept=[('2','c;)'); ('0','it''s')]  emp=[('2',NULL,'2020-01-03','true')]  bonus=[]"
        self.assertEqual(sqleq.fuzz_tables(text, False), [("dept", [["'2'", "'c;)'"], ["'0'", "'it''s'"]]),
                                                          ("emp", [["'2'", "NULL", "'2020-01-03'", "'true'"]]), ("bonus", [])])
        self.assertEqual(sqleq.fuzz_tables("t=[(1,-2.5,'a\\'b','c\\\\'); (3,1e-05,NULL,'')]", True),
                         [("t", [["1", "-2.5", "'a\\'b'", "'c\\\\'"], ["3", "1e-05", "NULL", "''"]])])
        for other in ("clock: 2020-01-01 00:00:00 UTC  |  t=[('1')]", "params: $1='3'  |  t=[('1')]", "t=[cannot be read back: gone]",
                      "t=[(now())]", "t=[('1') ('2')]", "t=[('1'", "t=[('1)]"):
            with self.assertRaises(sqleq.NoStatements, msg=other):
                sqleq.fuzz_tables(other, False)
        tables = {"dept": ("DEPT", ["INT", "VARCHAR"]), "emp": ('"emp"', ["INT"] * 4), "bonus": ("bonus", ["INT"])}
        self.assertEqual(sqleq.fuzz_cex(text, tables, False), ["INSERT INTO DEPT VALUES ('2', 'c;)')", "INSERT INTO DEPT VALUES ('0', 'it''s')",
                                                             """INSERT INTO "emp" VALUES ('2', NULL, '2020-01-03', 'true')"""])
        with self.assertRaises(sqleq.NoStatements):
            sqleq.fuzz_cex("dept=[('2')]", tables, False)

    def test_a_table_the_counterexample_names_in_quotes_is_the_cases_table(self):
        # sqleq-fuzz writes a table no query names as the schema spells it, quotes and all
        tables = {"dept": ('"Dept"', ["INT", "VARCHAR"]), "order lines": ('"Order Lines"', ["INT"]), 'a"b': ('"a""b"', ["INT"]),
                  "emp": ("`Emp`", ["INT"])}
        text = """"Dept"=[('2','c')]  "Order Lines"=[('1'); ('2')]  "a""b"=[]  emp=[('7')]"""
        self.assertEqual(sqleq.fuzz_tables(text, False), [('"Dept"', [["'2'", "'c'"]]), ('"Order Lines"', [["'1'"], ["'2'"]]),
                                                          ('"a""b"', []), ("emp", [["'7'"]])])
        self.assertEqual(sqleq.fuzz_cex(text, tables, False), ["""INSERT INTO "Dept" VALUES ('2', 'c')""", """INSERT INTO "Order Lines" VALUES ('1')""",
                                                             """INSERT INTO "Order Lines" VALUES ('2')""", "INSERT INTO `Emp` VALUES ('7')"])
        self.assertEqual(sqleq.fuzz_cex("`Emp`=[(7)]  `Order Lines`=[(1)]", tables, True),
                         ["INSERT INTO `Emp` VALUES (7)", """INSERT INTO "Order Lines" VALUES (1)"""])
        self.assertEqual(sqleq.model_cex({"tables": [{"name": '"Dept"', "rows": [[["1", "'x'"], 1]]}]}, tables, False),
                         ["""INSERT INTO "Dept" VALUES (1, 'x')"""])
        for other in ('"Dept=[]', '""=[]', '"Staff"=[]'):
            with self.assertRaises(sqleq.NoStatements, msg=other):
                sqleq.fuzz_cex(other, tables, False)

    def test_a_counterexample_names_the_tables_as_the_case_file_spells_them(self):
        tmp = tempfile.mkdtemp(prefix="suite-driver-test-")
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        os.mkdir(os.path.join(tmp, "lib"))
        for name, text in (("__init__.py", ""), ("casefile.py", CASEFILE), ("ddl.py", DDL)):
            with open(os.path.join(tmp, "lib", name), "w") as f:
                f.write(text)
        case = os.path.join(tmp, "case.sql")
        with open(case, "w") as f:
            f.write('-- dialect: calcite\nCREATE TABLE EMP (EMPNO INTEGER, ENAME VARCHAR);\nCREATE TABLE "Dept" (DEPTNO INT);\nSELECT 1;\nSELECT 2;\n')
        os.environ["SUITE_SUITE"] = tmp
        self.addCleanup(os.environ.pop, "SUITE_SUITE")
        self.addCleanup(sys.path.remove, tmp)
        item = {"case": "case.sql", "path": case, "dialect": "calcite", "as": "postgres"}
        self.assertEqual(sqleq.tables_of(case, tmp), {"emp": ("EMP", ["INTEGER", "VARCHAR"]), "dept": ('"Dept"', ["INT"])})
        model = {"tables": [{"name": "emp", "rows": [[["1", "'A'"], 1]]}, {"name": "dept", "rows": [[["3"], 1]]}]}
        row = {"c_raw": {"model": model, "model_exact": True}, "b_raw": {"model": model, "model_exact": False},
               "f_note": "emp=[('1','A')]  dept=[]"}
        self.assertEqual(sqleq.counterexample("cvc5", row, item), {"cex": ["INSERT INTO EMP VALUES (1, 'A')", 'INSERT INTO "Dept" VALUES (3)'], "model": model})
        got = sqleq.counterexample("cvc5-bounded", row, item)
        self.assertEqual((got["cex"], got["model"]), (None, model))
        self.assertIn("exact: it values a symbol that is no table", got["no_cex"])
        # The driver's own reason, where it gives one: a constraint the plan lacks (sqleq#462).
        lacks = {"b_raw": {"model": model, "model_exact": False, "model_inexact": "the plan lacks emp: CHECK (a > 0)"}}
        got = sqleq.counterexample("cvc5-bounded", lacks, item)
        self.assertEqual((got["cex"], got["no_cex"]),
                         (None, "sqleq-cvc5 does not call the model exact: the plan lacks emp: CHECK (a > 0)"))
        self.assertEqual(sqleq.counterexample("fuzz", row, item), {"cex": ["INSERT INTO EMP VALUES ('1', 'A')"], "model": row["f_note"]})
        self.assertIn("no counterexample", sqleq.counterexample("cvc5", {"c_raw": {}}, item)["no_cex"])
        os.environ["SUITE_SUITE"] = os.path.join(tmp, "nowhere")
        got = sqleq.counterexample("fuzz", row, item)   # without the suite's reader the text is all there is
        self.assertEqual((got["cex"], got["model"]), (None, row["f_note"]))


class Qed(unittest.TestCase):
    def test_the_parsers_record_is_found_among_what_the_jvm_prints(self):
        out = 'WARNING: a preview feature\n{"note": 1}\n{"path": "p.sql", "ok": true, "seconds": 1.25, "error": ""}\n'
        self.assertEqual(qed.parsed(out)["seconds"], 1.25)
        self.assertIsNone(qed.parsed("Error: could not find the class\n"))

    def test_a_pair_the_parser_gives_no_json_for_does_not_reach_the_prover(self):
        ok = {"ok": True, "seconds": 0.5, "error": ""}
        self.assertIsNone(qed.after_parse(ok, False, 0))
        self.assertEqual(qed.after_parse(None, True, -9)[0], "timeout")
        self.assertEqual(qed.after_parse(None, False, 1), ("error", "the parser's JVM ended without an answer (exit 1)"))
        self.assertEqual(qed.after_parse({"ok": False, "seconds": 0.4, "error": "No match found for function signature F"}, False, 0),
                         ("unsupported", "No match found for function signature F"))
        self.assertEqual(qed.after_parse({"ok": False, "seconds": 10.0, "error": "parse timed out after 10.0 s"}, False, 0)[0], "timeout")
        self.assertEqual(qed.after_parse({"ok": False, "seconds": 0.4, "error": ""}, False, 0), ("unsupported", "the parser wrote no JSON"))
        self.assertEqual(qed.after_parse({"ok": False, "seconds": 0.4, "error": "x\ny"}, False, 0, lambda text: text.upper())[1], "X\nY")

    def test_a_json_the_prover_cannot_read_is_a_pair_qed_does_not_take(self):
        self.assertEqual(qed.after_prove("error", "prover could not read the JSON: unknown variant"), "unsupported")
        self.assertEqual(qed.after_prove("error", "exit 101: panicked at src/x.rs"), "error")
        self.assertEqual(qed.after_prove("proved", ""), "proved")
        self.assertEqual({qed.VERDICT[w] for w in ("proved", "not-proved", "unsupported", "timeout", "error")},
                         {"EQ", "UNKNOWN", "UNSUPPORTED", "TIMEOUT", "ERROR"} & set(rows.VERDICTS))


class Spes(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="suite-driver-test-")
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)

    def wrote(self, **files):
        for file, _ in spes.FILES:
            with open(os.path.join(self.tmp, file), "w") as f:
                f.write(files.get(file.split(".")[0], ""))

    def test_the_file_that_names_the_pair_is_the_answer(self):
        pair = {"name": "testJoin", "q1": "SELECT * FROM EMP", "q2": "SELECT * FROM EMP"}
        div = 'Exception in thread "main" java.lang.ArithmeticException: / by zero\n\tat SimpleQueryTests.SimpleAnalysis.main(SimpleAnalysis.java:155)\n'
        self.wrote(calciteProve="testJoin\n")
        self.assertEqual(spes.read(self.tmp, pair, "what is the number:1\n" + div, 1), ("proved", ""))
        self.wrote(cannotProve="testJoin\nLogicalProject(EMPNO=[$0])\n\nLogicalProject(EMPNO=[$0])\n")
        self.assertEqual(spes.read(self.tmp, pair, div, 1), ("not proved", ""))
        self.wrote(bug="testJoin\n---------------------------------------------------\njava.lang.IndexOutOfBoundsException: Index 3\nAlgeNode.x(A.java:1)\n")
        self.assertEqual(spes.read(self.tmp, pair, "buggy in code\n" + div, 1), ("bug", "java.lang.IndexOutOfBoundsException: Index 3"))
        self.wrote(cannotCompile="testJoin\n-----\norg.apache.calcite.sql.parser.SqlParseException: Encountered \"x\"\n")
        self.assertEqual(spes.read(self.tmp, pair, "fail compile\n" + div, 1)[0], "not compiled")
        self.wrote(calciteProve="testJoinOther\ntestJoin2\n")   # a name's line stands alone
        self.assertEqual(spes.read(self.tmp, pair, div, 1)[0], "no answer")
        self.wrote(calciteProve="testJoin\n", cannotProve="testJoin\n")
        self.assertEqual(spes.read(self.tmp, pair, div, 1)[0], "no answer")

    def test_a_pair_spes_names_nowhere_was_not_compiled_or_passed_over_or_is_an_error(self):
        pair = {"name": "t", "q1": "SELECT * FROM EMP", "q2": "SELECT * FROM EMP"}
        div = 'Exception in thread "main" java.lang.ArithmeticException: / by zero\n\tat SimpleQueryTests.SimpleAnalysis.main(SimpleAnalysis.java:155)\n'
        self.wrote()
        what, note = spes.read(self.tmp, pair, "fail compile\n" + div, 1)   # the runner ends before it writes why
        self.assertEqual(what, "not compiled")
        self.assertIn("before it writes why", note)
        what, note = spes.read(self.tmp, {**pair, "q2": "SELECT * FROM EMP WHERE EXISTS (SELECT 1 FROM DEPT)"}, div, 1)
        self.assertEqual((what, note), ("passed over", "SPES's runner passes over a pair whose q2 has EXISTS"))
        self.assertEqual(spes.passed_over({**pair, "q1": "SELECT * FROM EMP WHERE DEPTNO IN (1, 2)"}), "SPES's runner passes over a pair whose q1 has IN")
        self.assertIsNone(spes.passed_over({**pair, "q1": "select * from emp order by 1"}))   # SPES looks for the words as written
        thrown = 'Exception in thread "main" java.lang.AssertionError: Field ordinal 9 is invalid\n\tat org.apache.calcite.X.y(X.java:1)\n\tat SimpleQueryTests.SimpleAnalysis.main(SimpleAnalysis.java:146)\n'
        what, note = spes.read(self.tmp, pair, thrown, 1)
        self.assertEqual(what, "no answer")
        self.assertIn("java.lang.AssertionError: Field ordinal 9 is invalid", note)
        self.assertEqual(spes.VERDICT.get(what, "ERROR"), "ERROR")
        self.assertEqual({spes.VERDICT[w] for _, w in spes.FILES} | {spes.VERDICT["passed over"]}, {"EQ", "UNKNOWN", "UNSUPPORTED", "ERROR"})


if __name__ == "__main__":
    unittest.main()
