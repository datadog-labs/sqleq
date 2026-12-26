#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The slots of run_slots.sh on made-up input, with no tool, no engine and no cgroup: CI runs it.

    python3 -I bench/verieql-comparison/test_slots.py
"""

import contextlib
import csv
import io
import json
import os
import random
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import merge_slots   # noqa: E402
import slots         # noqa: E402
import stability     # noqa: E402


def machine(sockets=2, cores=24, threads=2):
    """[(cpu, core, node)] as Linux numbers them: every first hyperthread, then every second."""
    n = sockets * cores
    return [(t * n + s * cores + c, (s, c), s) for t in range(threads) for s in range(sockets) for c in range(cores)]


class Table(unittest.TestCase):
    def test_two_sockets_of_24_cores(self):
        reserved, table = slots.table(machine(), 2, 2)
        self.assertEqual(reserved, [0, 1, 24, 25, 48, 49, 72, 73])
        self.assertEqual(len(table), 22)
        self.assertEqual(table[0], ("s00", [2, 3, 50, 51], 0))
        self.assertEqual(table[11], ("s11", [26, 27, 74, 75], 1))
        used = [c for _, cpus, _ in table for c in cpus]
        self.assertEqual(sorted(used + reserved), list(range(96)))   # every CPU once

    def test_a_slot_is_whole_cores_on_one_node(self):
        cpus = machine()
        core_of = {c: core for c, core, _ in cpus}
        node_of = {c: node for c, _, node in cpus}
        _, table = slots.table(cpus, 3, 0)
        for _, mine, node in table:
            self.assertEqual({node_of[c] for c in mine}, {node})
            self.assertEqual(len({core_of[c] for c in mine}), 3)
            self.assertEqual(len(mine), 6)

    def test_cores_that_fill_no_slot_are_reserved(self):
        reserved, table = slots.table(machine(1, 5, 2), 2, 0)   # five cores, two a slot
        self.assertEqual(len(table), 2)
        self.assertEqual(reserved, [4, 9])

    def test_cpu_lists(self):
        self.assertEqual(slots.parse_cpus("0-2,7,9-10\n"), [0, 1, 2, 7, 9, 10])


class Deal(unittest.TestCase):
    def test_every_pair_in_one_slot(self):
        shares = slots.deal(1000, 7, 22)
        self.assertEqual(sorted(p for s in shares for p in s), list(range(1000)))
        self.assertLessEqual(max(map(len, shares)) - min(map(len, shares)), 1)

    def test_a_sample_is_make_sample_s_draw(self):
        pos = list(range(500))
        random.Random(20261124).shuffle(pos)   # make_sample.py's draw
        shares = slots.deal(500, 20261124, 4, sample=60)
        self.assertEqual(sorted(p for s in shares for p in s), sorted(pos[:60]))


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


class SliceAndMerge(unittest.TestCase):
    """A set of ten pairs, three slots, each slot's results written as the runners write them."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root, self.run = self.tmp.name + "/cases-root", self.tmp.name + "/pass"
        self.cases = [f"all/{i:05d}.sql" for i in range(10)]
        write(f"{self.root}/toy/manifest.jsonl",
              "".join(json.dumps({"index": 100 + i, "case": c}) + "\n" for i, c in enumerate(self.cases)))
        for c in self.cases:
            write(f"{self.root}/toy/cases/{c}", "select 1;\nselect 1;\n")
        write(f"{self.run}/slots.tsv", "reserved\t0\t-\ns00\t1\t0\ns01\t2\t0\ns02\t3\t0\n")
        self.names = slots.slot_names(self.run)
        per_slot = slots.slice_set(self.root, self.run, "toy", 5, self.names)
        write(f"{self.run}/slices.json", json.dumps({"seed": 5, "slots": 3, "sets": {"toy": {"pairs": 10, "sample": None,
                                                                                         "per_slot": per_slot}}}))
        os.environ["CASES_ROOT"] = self.root
        for n in self.names:
            d = f"{self.run}/{n}/runs/toy"
            mine = [l.strip() for l in open(f"{d}/sample.txt")]
            pos = [int(l) for l in open(f"{d}/sample.positions")]
            # sqleq-check: names below the directory the slot's inputs share, here cases/all
            write(f"{d}/cvc5.jsonl", "".join(json.dumps({"name": os.path.basename(c)}) + "\n" for c in mine))
            write(f"{d}/polygon.jsonl", "".join(json.dumps({"case": c, "verdict": "UNKNOWN"}) + "\n" for c in mine))
            with open(f"{d}/sqlsolver_original.csv", "w", newline="") as f:
                csv.writer(f).writerows([["name", "truth", "verdict", "bucket", "ms", "note"]]
                                        + [[c[:-4], "", "EQ", "proved", "12", "a, b"] for c in mine])
            write(f"{d}/verieql.out", "".join(json.dumps({"position": p, "index": 100 + p, "states": ["EQU", "NEQ"],
                                                          "wall": 1.5}) + "\n" for p in sorted(pos)))
            write(f"{d}/cvc5.log", f"log of {n}\n")

    def tearDown(self):
        self.tmp.cleanup()

    def merge(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = merge_slots.main(self.run)
        return rc, out.getvalue()

    def test_slices(self):
        seen = []
        for n in self.names:
            mine = [l.strip() for l in open(f"{self.run}/{n}/runs/toy/sample.txt")]
            pos = [int(l) for l in open(f"{self.run}/{n}/runs/toy/sample.positions")]
            self.assertEqual(mine, [self.cases[p] for p in pos])
            for c in mine:
                self.assertTrue(os.path.exists(f"{self.run}/{n}/cases/toy/cases/{c}"))
            seen += mine
        self.assertEqual(sorted(seen), self.cases)

    def test_merge_has_one_row_a_pair(self):
        rc, said = self.merge()
        self.assertEqual(rc, 0, said)
        m = f"{self.run}/merged/runs/toy"
        self.assertEqual(sorted(merge_slots.key("toy", json.loads(l)["name"]) for l in open(f"{m}/cvc5.jsonl")), self.cases)
        self.assertEqual(sorted(json.loads(l)["case"] for l in open(f"{m}/polygon.jsonl")), self.cases)
        rows = list(csv.DictReader(open(f"{m}/sqlsolver_original.csv", newline="")))
        self.assertEqual(sorted(r["name"] + ".sql" for r in rows), self.cases)
        self.assertEqual(rows[0]["note"], "a, b")
        self.assertEqual([json.loads(l)["position"] for l in open(f"{m}/verieql.out")], list(range(10)))
        self.assertEqual([json.loads(l)["case"] for l in open(f"{m}/verieql.jsonl")], self.cases)
        self.assertEqual(open(f"{m}/cvc5.log").read().count("== s0"), 3)

    def test_a_missing_row_and_half_a_line_are_reported(self):
        p = f"{self.run}/s01/runs/toy/polygon.jsonl"
        lines = open(p).readlines()
        write(p, "".join(lines[:-1]) + '{"case": "all/000')   # a runner killed in the middle of a row
        rc, said = self.merge()
        self.assertEqual(rc, 1)
        self.assertIn("toy polygon: 1 line(s) that are not a row", said)
        self.assertIn("toy polygon: no row for 1 pair(s)", said)
        merged = open(f"{self.run}/merged/runs/toy/polygon.jsonl").read()
        self.assertEqual(len([json.loads(l) for l in merged.splitlines()]), 9)   # what is left parses

    def test_a_pair_answered_twice_is_reported(self):
        p = f"{self.run}/s00/runs/toy/cvc5.jsonl"
        write(p, open(p).read() + open(p).readline())
        rc, said = self.merge()
        self.assertEqual(rc, 1)
        self.assertIn("toy cvc5: two rows for 1 pair(s)", said)

    def test_key_is_compare_s(self):
        os.environ.update(RUNS=f"{self.run}/merged/runs", DATA=f"{self.run}/merged/data")
        argv, sys.argv = sys.argv, [sys.argv[0]]
        try:
            import compare
        finally:
            sys.argv = argv
        for set_, name in (("leetcode", "175/00012.sql"), ("leetcode", "175/00012"), ("calcite", "00012.sql"),
                           ("calcite", "all/00012"), ("spider", "x/00003.sql")):
            self.assertEqual(merge_slots.key(set_, name), compare.key(set_, name))

    def test_compare_reads_a_proof_of_the_rows_alone_by_the_engines_rule(self):
        os.environ.update(RUNS=f"{self.run}/merged/runs", DATA=f"{self.run}/merged/data")
        argv, sys.argv = sys.argv, [sys.argv[0]]
        try:
            import compare
        finally:
            sys.argv = argv

        def row(reason, **more):
            return {"lowered": True, "order": {"finding": "unordered", "reason": reason}, **more}
        for f, field, word in ((compare.ans_sqleq_solver, "s_bucket", "proved-unordered"),
                               (compare.ans_sqleq_solver, "s_bucket", "proved-literal-unordered"),
                               (compare.ans_qed, "status", "provable-unordered"),
                               (compare.ans_cvc5, "c_bucket", "proved-unordered"),
                               (compare.ans_bounded, "b_bucket", "proved-literal-unordered")):
            # one query alone ends in an ORDER BY: the engines compare no order there
            self.assertEqual(f(row("one-side", **{field: word}))[0], "proved", word)
            self.assertEqual(f(row("differs", **{field: word}))[0], "unknown", word)
            self.assertEqual(f(row("not-compared", **{field: word}))[0], "unknown", word)
            self.assertEqual(f({"lowered": True, field: word})[0], "unknown", word)
        self.assertEqual(compare.ans_sqleq_solver(row("differs", s_bucket="proved"))[0], "proved")
        self.assertEqual(compare.ans_cvc5(row("one-side", c_bucket="model"))[0], "refuted")

    def test_a_leetcode_slice_in_one_directory_is_refused(self):
        write(f"{self.root}/leetcode/manifest.jsonl",
              "".join(json.dumps({"index": i, "case": f"175/{i:05d}.sql"}) + "\n" for i in range(6)))
        for i in range(6):
            write(f"{self.root}/leetcode/cases/175/{i:05d}.sql", "select 1;\nselect 1;\n")
        with self.assertRaises(SystemExit):
            slots.slice_set(self.root, self.run, "leetcode", 5, self.names)


class SqlutionStart(unittest.TestCase):
    """sqlution_run.py's JVM, played by a script: what a JVM says before READY is not a failed start."""

    def start(self, script):
        with tempfile.TemporaryDirectory() as tmp:
            write(f"{tmp}/sqlution/bin/sqleq-sqlution", "#!/bin/sh\n" + script)
            os.chmod(f"{tmp}/sqlution/bin/sqleq-sqlution", 0o755)
            os.environ.update(CASES_ROOT=tmp, RUNS=tmp, T="10", J="1", SQLUTION_DIR=tmp, SQLUTION_BOUND="2")
            argv, sys.argv = sys.argv, [sys.argv[0], "toy"]
            try:
                import importlib.util
                spec = importlib.util.spec_from_file_location("sqlution_run", os.path.join(HERE, "sqlution_run.py"))
                run = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(run)
            finally:
                sys.argv = argv
            run.START = 5
            with contextlib.redirect_stderr(io.StringIO()) as said:
                jvm = run.Jvm()
                jvm.kill()
            return said.getvalue()

    def test_a_warning_before_ready(self):
        said = self.start("echo '[0.001s][warning][perf,memops] Cannot use file /tmp/hsperfdata_x/1 because it is locked'\n"
                          "echo READY\nsleep 30\n")
        self.assertIn("before READY: [0.001s][warning]", said)

    def test_no_ready_at_all(self):
        with self.assertRaises(RuntimeError):
            self.start("echo oops\n")


class Stability(unittest.TestCase):
    def test_changes_between_passes(self):
        a = {"toy": {"x": {"p1": ["proved", 2.0], "p2": ["proved", 9.0], "p3": ["unknown", 1.0], "p4": ["refuted", 1.0]}}}
        b = {"toy": {"x": {"p1": ["proved", 3.0], "p2": ["timeout", 11.0], "p3": ["timeout", 10.0], "p4": ["proved", 1.0]}}}
        f = stability.compare_passes([a, b])["toy"]["x"]
        self.assertEqual((f["pairs"], f["same"], f["some"], f["opposite"], f["other"]), (4, 1, 1, 1, 1))
        self.assertEqual(f["changes"]["proved / timeout"], 1)
        self.assertEqual(f["time"][0]["pairs"], 1)
        self.assertAlmostEqual(f["time"][0]["p50"], 1.5)


if __name__ == "__main__":
    unittest.main(warnings="ignore")
