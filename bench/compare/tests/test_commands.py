#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""validate.py and engine_accepts.py from end to end, on SQLite, over made-up cases.

    python3 -I bench/compare/tests/test_commands.py
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCHEMA = "CREATE TABLE t (a INTEGER, b VARCHAR(20));\n"
CASES = {
    "one/distinct.sql": SCHEMA + "SELECT a FROM t;\nSELECT DISTINCT a FROM t;\n",
    "one/rejected.sql": SCHEMA + "SELECT a FROM t;\nSELECT nosuch FROM t;\n",
    "two/update.sql": SCHEMA + "UPDATE t SET a = 1;\nUPDATE t SET a = 2;\n",
}
WITNESSES = [
    {"case": "one/distinct.sql", "witness": ["INSERT INTO t VALUES (1, 'x')", "INSERT INTO t VALUES (1, 'y')"], "tool": "a"},
    {"case": "one/distinct.sql", "witness": ["INSERT INTO t VALUES (1, 'x')"], "tool": "b"},
    {"case": "one/distinct.sql", "verdict": "no counterexample"},
    {"case": "one/missing.sql", "witness": []},
    {"case": "two/update.sql", "witness": []},
]


def lines(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(l) for l in f]


class Commands(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = self.tmp.name
        for name, text in CASES.items():
            path = os.path.join(self.dir, "cases", name)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
        with open(os.path.join(self.dir, "w.jsonl"), "w", encoding="utf-8") as f:
            for w in WITNESSES:
                f.write(json.dumps(w) + "\n")

    def tearDown(self):
        self.tmp.cleanup()

    def run_command(self, script, *args):
        p = subprocess.run([sys.executable, "-I", os.path.join(HERE, script), "--cases", os.path.join(self.dir, "cases"),
                            *args], capture_output=True, text=True)
        self.assertEqual(p.returncode, 0, p.stderr)
        return p.stderr

    def test_validate_answers_each_line_that_has_a_witness(self):
        out = os.path.join(self.dir, "out.jsonl")
        self.run_command("validate.py", "--engine", "sqlite", os.path.join(self.dir, "w.jsonl"), out)
        rows = lines(out)
        self.assertEqual([(r["key"], r["outcome"]) for r in rows],
                         [(0, "differ"), (1, "equal"), (3, "no-case"), (4, "no-case")])
        self.assertEqual((rows[0]["tool"], rows[0]["case"]), ("a", "one/distinct.sql"))
        self.assertNotIn("witness", rows[0])
        with open(out + ".meta.json", encoding="utf-8") as f:
            meta = json.load(f)
        self.assertEqual((meta["engine"], meta["items"], meta["this_run"]["differ"]), ("sqlite", 4, 1))

    def test_validate_takes_the_engine_from_the_suite_and_resumes(self):
        out = os.path.join(self.dir, "out.jsonl")
        with open(out, "w", encoding="utf-8") as f:
            f.write(json.dumps({"key": 0, "outcome": "kept"}) + "\n" + '{"key": 1, "outc')
        err = self.run_command("validate.py", "--suite", "spider", "--resume", os.path.join(self.dir, "w.jsonl"), out)
        self.assertIn("sqlite", err)
        with open(out, encoding="utf-8") as f:
            rows = [json.loads(l) for l in f.read().split("\n") if l.startswith("{") and l.endswith("}")]
        self.assertEqual([(r["key"], r["outcome"]) for r in rows],
                         [(0, "kept"), (1, "equal"), (3, "no-case"), (4, "no-case")])

    def test_engine_accepts_walks_the_cases(self):
        out = os.path.join(self.dir, "accepts.jsonl")
        self.run_command("engine_accepts.py", "--engine", "sqlite", out)
        rows = {r["case"]: r for r in lines(out)}
        self.assertEqual(sorted(rows), sorted(CASES))
        self.assertTrue(rows["one/distinct.sql"]["accepts"])
        self.assertFalse(rows["one/rejected.sql"]["accepts"])
        self.assertIsNone(rows["one/rejected.sql"]["queries"][0])
        self.assertIn("nosuch", rows["one/rejected.sql"]["queries"][1]["error"])
        self.assertEqual(rows["two/update.sql"]["outcome"], "no-case")

    def test_an_engine_or_a_suite_must_be_named(self):
        p = subprocess.run([sys.executable, "-I", os.path.join(HERE, "validate.py"), "--cases", self.dir, "a", "b"],
                           capture_output=True, text=True)
        self.assertEqual(p.returncode, 2)


if __name__ == "__main__":
    unittest.main()
