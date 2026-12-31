#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Every table of tables.py, recomputed by hand for a made-up pass of four made-up tools.

    python3 -I bench/suite/tests/test_tables.py
"""
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
import record   # noqa: E402
import replay   # noqa: E402
import tables   # noqa: E402

TOOLS = {"prover_a": "a", "prover_a2": "a", "prover_b": "b", "refuter": "r"}   # tool -> family
E, U, N, B = "EQ", "UNKNOWN", "NEQ", "BOUNDED"
ROWS = ["INSERT INTO t VALUES (1)"]
# case: (the suite's label, what each tool did, the engine's word on the refuter's rows).
# A status stands where a tool gave no verdict; (N, ROWS) is a counterexample, N a claim without rows;
# (verdict, {...}) is a verdict with what the tool's driver adds to it (the record's `more`).
ALPHA = {
    "p1/1.sql": (None, (E, E, E, U), None),                                        # two constructions
    "p1/2.sql": (None, (E, E, U, U), None),                                        # one construction, twice
    "p1/3.sql": (("equivalent", "source"), (U, U, "timeout", B), None),
    "p1/4.sql": (("not-equivalent", "engine-witness"), (E, U, U, (N, ROWS)), "differ"),
    "p2/1.sql": (None, (E, U, U, (N, ROWS)), "differ"),
    "p2/2.sql": (("not-equivalent", "source"), (E, U, U, U), None),
    "p2/3.sql": (("not-equivalent", "source"), (U, U, U, N), None),
    "p2/4.sql": (("equivalent", "source"), (U, U, U, (N, ROWS)), "differ"),
    "p2/5.sql": (None, (E, U, E, (N, ROWS)), "equal"),
    "p2/6.sql": (None, ("not-applicable", "crash", "out-of-memory", "engine-refused"), None),
    "p2/7.sql": (None, (E, "harness-error", "UNSUPPORTED", N), None),
    "p2/8.sql": (None, (E, E, E, U), None),                                        # one text twice
    "p2/9.sql": (None, (U, U, U, (N, ROWS)), "no-case"),                           # rows the replay could not run
}
BETA = {
    "b1.sql": (None, (E, U, U, (N, ROWS)), None),                                  # never replayed
    "b2.sql": (("equivalent", "source"), (U, U, U, U), None),
}
# A proof of the rows alone, by the reason sqleq gives for it: one query alone ends in an ORDER BY
# (the suite compares no order there), both do, or the row has no reason.
O1, OD, ON = ("EQ-UNORDERED", {"order": "one-side"}), ("EQ-UNORDERED", {"order": "differs"}), ("EQ-UNORDERED", {"order": None})
GAMMA = {
    "g1/01.sql": (None, (O1, U, U, U), None),                                        # all the suite asks of the pair
    "g1/02.sql": (None, (O1, U, E, U), None),                                        # and a proof of another construction
    "g1/03.sql": (None, (OD, U, U, U), None),                                        # the order is not shown: the pair stays open
    "g1/04.sql": (None, (OD, U, E, U), None),
    "g1/05.sql": (None, (O1, U, U, (N, ROWS)), "differ"),                            # two bags that differ are not the same rows
    "g1/06.sql": (None, (OD, U, U, (N, ROWS)), "differ"),
    "g2/07.sql": (("not-equivalent", "source"), (O1, U, U, U), None),                # the label is of the rows: no order is compared
    "g2/08.sql": (("not-equivalent", "source"), (OD, U, U, U), None),                # the label may be of the order
    "g2/09.sql": (None, (OD, U, U, (N, ROWS)), "differ-in-order"),                   # one bag in two orders contradicts nothing
    "g2/10.sql": (("not-equivalent", "engine-witness"), (ON, U, U, U), None),
    "g2/11.sql": (None, (ON, U, U, U), None),                                        # no reason: as where both end in an ORDER BY
}


def table(path):
    with open(path, encoding="utf-8") as f:
        head, *rows = [line.rstrip("\n").split("\t") for line in f]
    return [dict(zip(head, row)) for row in rows]


def build(tmp, sets, replayed):
    """A suite and a pass of made-up records under `tmp`: (the pass's directory, {set: the witnesses its replay was asked})."""
    suite, pass_dir = os.path.join(tmp, "suite"), os.path.join(tmp, "pass")
    os.makedirs(pass_dir)
    with open(os.path.join(pass_dir, "run.toml"), "w") as f:
        f.write(f'suite = "{suite}"\ntools = {json.dumps(list(TOOLS))}\n[settings]\n')
    with open(os.path.join(pass_dir, "tools.toml"), "w") as f:
        f.writelines(f'[{tool}]\nfamily = "{family}"\n' for tool, family in TOOLS.items())
    for name, pairs in sets.items():
        root = os.path.join(suite, "sets", name)
        for case in pairs:
            os.makedirs(os.path.dirname(os.path.join(root, "cases", case)), exist_ok=True)
            with open(os.path.join(root, "cases", case), "w") as f:
                second = "SELECT a\n  FROM t ;" if case == "p2/8.sql" else "SELECT a + 0 FROM t;"
                dialect = "mysql" if case == "b2.sql" else "postgres"
                f.write(f"-- dialect: {dialect}\nCREATE TABLE t (a INT);\nSELECT a FROM t;\n{second}\n")
        with open(os.path.join(root, "manifest.jsonl"), "w") as f:
            for case, (label, _, _) in pairs.items():
                f.write(json.dumps({"path": case, **({"truth": label[0], "truth_from": label[1]} if label else {})}) + "\n")
        os.makedirs(os.path.join(pass_dir, "runs", name))
        for n, tool in enumerate(TOOLS):
            with open(os.path.join(pass_dir, "runs", name, tool + ".jsonl"), "w") as f:
                for case, (_, did, _) in pairs.items():
                    said, with_it = did[n] if isinstance(did[n], tuple) else (did[n], None)
                    cex, more = (with_it, None) if isinstance(with_it, list) else (None, with_it)
                    if said == "not-applicable":
                        rec = record.not_applicable(name, tool, case, "made up")
                    else:
                        status = said if said in record.STATUSES else "ok"
                        rec = {"set": name, "case": case, "tool": tool, "status": status, "verdict": said if status == "ok" else None,
                               "k": 3 if said == B else None, "said": said, "seconds": 1.0, "wall_seconds": 2.0, "cpu_seconds": 1.5,
                               "peak_kb": 1000, "cex": cex, "changed": [], "note": "", "slot": "s00", **({"more": more} if more else {})}
                    assert record.problems(rec) == [], rec
                    f.write(json.dumps(rec) + "\n")
    # the replay of a set, as the suite's validate.py would write it of replay.py's witnesses
    os.makedirs(os.path.join(pass_dir, "replay"))
    asked = {}
    for name in replayed:
        asked[name] = replay.witnesses(os.path.join(pass_dir, "runs", name))
        with open(os.path.join(pass_dir, "replay", name + ".witnesses.jsonl"), "w") as f:
            f.writelines(json.dumps(w) + "\n" for w in asked[name])
        with open(os.path.join(pass_dir, "replay", name + ".jsonl"), "w") as f:
            for key, w in enumerate(asked[name]):
                f.write(json.dumps({"key": key, "case": w["case"], "tool": w["tool"], "outcome": sets[name][w["case"]][2], "detail": "made up"}) + "\n")
    return pass_dir, asked


class Tables(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="suite-tables-test-")
        cls.addClassCleanup(shutil.rmtree, cls.tmp, ignore_errors=True)
        cls.pass_dir, asked = build(cls.tmp, {"alpha": ALPHA, "beta": BETA}, ["alpha"])   # beta has no replay
        cls.asked = asked["alpha"]
        assert tables.main([cls.pass_dir]) == 0
        cls.out = os.path.join(cls.pass_dir, "tables")

    def test_the_replay_is_asked_every_counterexample_with_rows_and_no_other_claim(self):
        self.assertEqual([(w["case"], w["tool"], w["witness"]) for w in self.asked],
                         [(c, "refuter", ROWS) for c in ("p1/4.sql", "p2/1.sql", "p2/4.sql", "p2/5.sql", "p2/9.sql")])

    def test_a_pair_is_graded_by_the_strongest_evidence_there_is(self):
        got = {r["set"]: {g: int(r[g]) for g in tables.GRADES} | {"pairs": int(r["pairs"])} for r in table(os.path.join(self.out, "truth.tsv"))}
        self.assertEqual(got["alpha"], {"pairs": 13, "neq-witness": 1, "neq-confirmed": 2, "neq-label": 1, "eq-proved-2": 3,
                                        "eq-proved-1": 2, "eq-label": 1, "disputed": 1, "open": 2})
        self.assertEqual(got["beta"], {"pairs": 2, "neq-witness": 0, "neq-confirmed": 0, "neq-label": 0, "eq-proved-2": 0,
                                       "eq-proved-1": 1, "eq-label": 1, "disputed": 0, "open": 0})
        self.assertEqual(got["*"], {k: got["alpha"][k] + got["beta"][k] for k in got["alpha"]})

    def test_what_a_tool_did_is_filed_by_cause(self):
        got = {(r["set"], r["tool"]): {o: int(r[o]) for o in tables.OUTCOMES if int(r[o])} | {"pairs": int(r["pairs"])}
               for r in table(os.path.join(self.out, "outcomes.tsv"))}
        self.assertEqual(got[("alpha", "prover_a")], {"pairs": 13, "proof": 5, "proof-against-witness": 2, "proof-against-label": 1,
                                                      "unknown": 4, "not-applicable": 1})
        self.assertEqual(got[("alpha", "prover_a2")], {"pairs": 13, "proof": 3, "unknown": 8, "crash": 1, "harness-error": 1})
        self.assertEqual(got[("alpha", "prover_b")], {"pairs": 13, "proof": 3, "unknown": 7, "unsupported": 1, "timeout": 1, "out-of-memory": 1})
        self.assertEqual(got[("alpha", "refuter")], {"pairs": 13, "counterexample-confirmed": 3, "counterexample-not-confirmed": 1,
                                                     "counterexample-not-replayed": 1,   # the replay could not run the pair
                                                     "no-counterexample-given": 2, "bounded": 1, "unknown": 4, "engine-refused": 1})
        self.assertEqual(got[("beta", "refuter")], {"pairs": 2, "counterexample-not-replayed": 1, "unknown": 1})
        self.assertEqual(got[("*", "refuter")], {"pairs": 15, "counterexample-confirmed": 3, "counterexample-not-confirmed": 1,
                                                 "counterexample-not-replayed": 2, "no-counterexample-given": 2, "bounded": 1, "unknown": 5,
                                                 "engine-refused": 1})
        # every status but ok needs a column of its own
        self.assertLessEqual(set(record.STATUSES) - {"ok"}, set(tables.OUTCOMES))

    def test_every_count_is_a_sum_of_the_cross_table(self):
        cross = table(os.path.join(self.out, "cross.tsv"))
        for r in table(os.path.join(self.out, "outcomes.tsv")):
            for o in tables.OUTCOMES:
                self.assertEqual(sum(int(c["pairs"]) for c in cross if (c["set"], c["tool"], c["outcome"]) == (r["set"], r["tool"], o)), int(r[o]))
        for r in table(os.path.join(self.out, "truth.tsv")):
            for g in tables.GRADES:   # every tool has every pair, so one tool's rows give the grades
                self.assertEqual(sum(int(c["pairs"]) for c in cross if (c["set"], c["tool"], c["grade"]) == (r["set"], "refuter", g)), int(r[g]))
        self.assertIn({"set": "alpha", "tool": "refuter", "outcome": "bounded", "grade": "eq-label", "pairs": "1"}, cross)

    def test_every_contradicted_answer_is_listed_for_a_person(self):
        got = [(d["set"], d["case"], d["kind"], d["tool"], d["against"]) for d in tables.lines(os.path.join(self.out, "disagreements.jsonl"))]
        self.assertEqual(got, [
            ("alpha", "p1/4.sql", "proof-against-witness", "prover_a", "the suite's witness and a counterexample of refuter confirmed on the engine"),
            ("alpha", "p2/1.sql", "proof-against-witness", "prover_a", "a counterexample of refuter confirmed on the engine"),
            ("alpha", "p2/2.sql", "proof-against-label", "prover_a", "the source says not equivalent"),
            ("alpha", "p2/4.sql", "label-against-witness", None, "a counterexample of refuter is confirmed on the engine"),
            ("alpha", "p2/5.sql", "counterexample-not-confirmed", "refuter", "the engine: equal"),
            ("alpha", "p2/7.sql", "claim-against-proof", "refuter", "proved by prover_a"),
            ("beta", "b1.sql", "claim-against-proof", "refuter", "proved by prover_a"),
        ])

    def test_a_set_in_directories_is_counted_by_directory_too(self):
        got = {(r["directory"], r["tool"]): (int(r["pairs"]), int(r["decided"])) for r in table(os.path.join(self.out, "problems.tsv"))}
        self.assertEqual({k: v for k, v in got.items() if k[1] in ("prover_a", "refuter")},
                         {("p1", "prover_a"): (4, 2), ("p2", "prover_a"): (9, 3), ("p1", "refuter"): (4, 1), ("p2", "refuter"): (9, 2)})
        stats = {r["tool"]: r for r in table(os.path.join(self.out, "problem_stats.tsv"))}
        self.assertEqual({r["set"] for r in stats.values()}, {"alpha"})   # beta lies in no directories
        self.assertEqual([stats["prover_a"][k] for k in ("directories", "with_a_decided_pair", "decided_throughout",
                                                         "share_of_pairs_decided", "mean_share_a_directory")], ["2", "2", "0", "0.3846", "0.4167"])
        self.assertEqual((stats["refuter"]["share_of_pairs_decided"], stats["refuter"]["mean_share_a_directory"]), ("0.2308", "0.2361"))

    def test_pairs_of_one_text_are_counted_apart(self):
        got = {(r["set"], r["tool"]): r for r in table(os.path.join(self.out, "identical.tsv"))}
        self.assertEqual((got[("alpha", "prover_b")]["pairs"], got[("alpha", "prover_b")]["identical"], got[("alpha", "prover_b")]["proof"]), ("13", "1", "1"))
        self.assertEqual((got[("alpha", "refuter")]["unknown"], got[("beta", "refuter")]["identical"]), ("1", "0"))

    def test_pairs_are_counted_by_the_dialect_they_are_written_in(self):
        got = {(r["set"], r["dialect"], r["tool"]): r for r in table(os.path.join(self.out, "dialects.tsv"))}
        self.assertEqual(sorted({(s, d) for s, d, _ in got}),
                         [("*", "mysql"), ("*", "postgres"), ("alpha", "postgres"), ("beta", "mysql"), ("beta", "postgres")])
        self.assertEqual((got[("beta", "mysql", "refuter")]["pairs"], got[("beta", "mysql", "refuter")]["unknown"]), ("1", "1"))
        self.assertEqual((got[("*", "postgres", "prover_a")]["pairs"], got[("*", "mysql", "prover_a")]["pairs"]), ("14", "1"))
        outcomes = {(r["set"], r["tool"]): r for r in table(os.path.join(self.out, "outcomes.tsv"))}
        for tool in TOOLS:   # and the dialects of a set add up to the set
            for o in tables.OUTCOMES:
                self.assertEqual(sum(int(r[o]) for (s, _, t), r in got.items() if s == "*" and t == tool), int(outcomes[("*", tool)][o]), (tool, o))

    def test_time_and_memory_are_of_the_pairs_a_tool_was_run_on(self):
        got = {(r["set"], r["tool"]): r for r in table(os.path.join(self.out, "resources.tsv"))}
        self.assertEqual(got[("alpha", "prover_a")], {"set": "alpha", "tool": "prover_a", "run": "12", "answered": "12", "seconds_sum": "12",
                                                      "seconds_median": "1", "seconds_p90": "1", "seconds_max": "1",
                                                      "wall_seconds_sum": "24", "cpu_seconds_sum": "18", "peak_kb_max": "1000"})
        self.assertEqual((got[("alpha", "prover_b")]["run"], got[("alpha", "prover_b")]["answered"]), ("13", "11"))

    def test_the_tables_are_recomputed_from_the_records_and_a_changed_record_is_told(self):
        self.assertEqual(tables.main([self.pass_dir, "--check"]), 0)
        path = os.path.join(self.pass_dir, "runs", "beta", "prover_b.jsonl")
        with open(path) as f:
            kept = f.read()
        try:
            with open(path, "w") as f:
                f.write(kept.replace('"verdict": "UNKNOWN", "k": null, "said": "UNKNOWN"', '"verdict": "EQ", "k": null, "said": "EQ"', 1))
            self.assertEqual(tables.main([self.pass_dir, "--check"]), 1)
        finally:
            with open(path, "w") as f:
                f.write(kept)

    def test_the_replays_word_on_other_rows_than_the_records_have_is_not_counted(self):
        # a step run again after the replay (--redo): the tool has other rows for p2/1.sql now, and the
        # engine's old "differ" is no word on them
        path = os.path.join(self.pass_dir, "runs", "alpha", "refuter.jsonl")
        with open(path) as f:
            kept = f.read()
        other = ["INSERT INTO t VALUES (7)"]
        registry = {tool: {"family": family} for tool, family in TOOLS.items()}
        fresh = tempfile.mkdtemp(prefix="suite-tables-test-")
        self.addCleanup(shutil.rmtree, fresh, ignore_errors=True)
        try:
            with open(path, "w") as f:
                for line in kept.splitlines():
                    rec = json.loads(line)
                    if rec["case"] == "p2/1.sql":
                        self.assertEqual((rec["verdict"], rec["cex"]), (N, ROWS))
                        rec["cex"] = other
                    f.write(json.dumps(rec) + "\n")
            alpha = tables.Set(self.pass_dir, os.path.join(self.tmp, "suite"), "alpha", registry)
            self.assertEqual(alpha.stale, 1)
            self.assertEqual(alpha.outcome("refuter", "p2/1.sql"), "counterexample-not-replayed")
            self.assertNotIn("refuter", alpha.confirmed.get("p2/1.sql", []))
            self.assertEqual(alpha.outcome("refuter", "p2/4.sql"), "counterexample-confirmed")   # the same rows as were run
            self.assertEqual(alpha.grade("p2/1.sql"), "eq-proved-1")                                 # no longer neq-confirmed
            tables.compute(self.pass_dir, fresh)
            got = {(r["set"], r["tool"]): r for r in table(os.path.join(fresh, "outcomes.tsv"))}
            was = {(r["set"], r["tool"]): r for r in table(os.path.join(self.out, "outcomes.tsv"))}
            self.assertEqual(int(got[("alpha", "refuter")]["counterexample-not-replayed"]),
                             int(was[("alpha", "refuter")]["counterexample-not-replayed"]) + 1)
            self.assertEqual(tables.main([self.pass_dir, "--check"]), 1)   # and the kept tables are told to be old
        finally:
            with open(path, "w") as f:
                f.write(kept)
        self.assertEqual(tables.main([self.pass_dir, "--check"]), 0)
        # a replay without the rows it ran is no replay
        os.rename(os.path.join(self.pass_dir, "replay", "alpha.witnesses.jsonl"), os.path.join(fresh, "kept.jsonl"))
        try:
            self.assertFalse(tables.Set(self.pass_dir, os.path.join(self.tmp, "suite"), "alpha", registry).replayed)
        finally:
            os.rename(os.path.join(fresh, "kept.jsonl"), os.path.join(self.pass_dir, "replay", "alpha.witnesses.jsonl"))


class RowsAlone(unittest.TestCase):
    """A proof of the rows alone (EQ-UNORDERED): an outcome of its own, and a proof of the pair only
    where the suite compares no order."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="suite-tables-test-")
        cls.addClassCleanup(shutil.rmtree, cls.tmp, ignore_errors=True)
        cls.pass_dir, _ = build(cls.tmp, {"gamma": GAMMA}, ["gamma"])
        assert tables.main([cls.pass_dir]) == 0
        cls.out = os.path.join(cls.pass_dir, "tables")

    def test_it_grades_a_pair_only_where_one_query_alone_ends_in_an_order_by(self):
        got = {r["set"]: {g: int(r[g]) for g in tables.GRADES} | {"pairs": int(r["pairs"])} for r in table(os.path.join(self.out, "truth.tsv"))}
        self.assertEqual(got["gamma"], {"pairs": 11, "neq-witness": 1, "neq-confirmed": 2, "neq-label": 1, "eq-proved-2": 1,
                                        "eq-proved-1": 2, "eq-label": 0, "disputed": 1, "open": 3})
        gamma = tables.Set(self.pass_dir, os.path.join(self.tmp, "suite"), "gamma", {tool: {"family": family} for tool, family in TOOLS.items()})
        self.assertEqual({case: gamma.grade(case) for case in GAMMA}, {
            "g1/01.sql": "eq-proved-1", "g1/02.sql": "eq-proved-2", "g1/03.sql": "open", "g1/04.sql": "eq-proved-1",   # g04: prover_b alone
            "g1/05.sql": "neq-confirmed", "g1/06.sql": "neq-confirmed", "g2/07.sql": "disputed", "g2/08.sql": "neq-label",
            "g2/09.sql": "open", "g2/10.sql": "neq-witness", "g2/11.sql": "open"})
        self.assertEqual(sorted(gamma.proved["g1/02.sql"]), ["prover_a", "prover_b"])
        self.assertEqual(sorted(gamma.proved["g1/04.sql"]), ["prover_b"])

    def test_it_is_an_outcome_of_its_own_whatever_the_reason(self):
        got = {(r["set"], r["tool"]): {o: int(r[o]) for o in tables.OUTCOMES if int(r[o])} | {"pairs": int(r["pairs"])}
               for r in table(os.path.join(self.out, "outcomes.tsv"))}
        self.assertEqual(got[("gamma", "prover_a")], {"pairs": 11, "proof-unordered": 7, "proof-against-witness": 3, "proof-against-label": 1})
        self.assertEqual(got[("gamma", "prover_b")], {"pairs": 11, "proof": 2, "unknown": 9})
        self.assertEqual(got[("gamma", "refuter")], {"pairs": 11, "counterexample-confirmed": 2, "counterexample-not-confirmed": 1, "unknown": 8})
        gamma = tables.Set(self.pass_dir, os.path.join(self.tmp, "suite"), "gamma", {tool: {"family": family} for tool, family in TOOLS.items()})
        self.assertEqual({case: gamma.outcome("prover_a", case) for case in GAMMA}, {
            "g1/01.sql": "proof-unordered", "g1/02.sql": "proof-unordered", "g1/03.sql": "proof-unordered", "g1/04.sql": "proof-unordered",
            "g1/05.sql": "proof-against-witness", "g1/06.sql": "proof-against-witness",
            "g2/07.sql": "proof-against-label",    # the source's "not equivalent" is of the rows
            "g2/08.sql": "proof-unordered",        # it may be of the order
            "g2/09.sql": "proof-unordered",        # the engine's one bag in two orders is no word against the same rows
            "g2/10.sql": "proof-against-witness", "g2/11.sql": "proof-unordered"})
        self.assertIn("proof-unordered", tables.DECIDED)

    def test_it_counts_as_decided_and_the_sums_close(self):
        cross = table(os.path.join(self.out, "cross.tsv"))
        for r in table(os.path.join(self.out, "outcomes.tsv")):
            for o in tables.OUTCOMES:
                self.assertEqual(sum(int(c["pairs"]) for c in cross if (c["set"], c["tool"], c["outcome"]) == (r["set"], r["tool"], o)), int(r[o]))
        self.assertIn({"set": "gamma", "tool": "prover_a", "outcome": "proof-unordered", "grade": "open", "pairs": "3"}, cross)
        self.assertIn({"set": "gamma", "tool": "prover_a", "outcome": "proof-unordered", "grade": "neq-label", "pairs": "1"}, cross)
        # decided: a proof nothing contradicts, of the pair or of its rows alone, or a confirmed counterexample
        got = {(r["directory"], r["tool"]): (int(r["pairs"]), int(r["decided"])) for r in table(os.path.join(self.out, "problems.tsv"))}
        self.assertEqual(got, {("g1", "prover_a"): (6, 4), ("g2", "prover_a"): (5, 3), ("g1", "prover_a2"): (6, 0), ("g2", "prover_a2"): (5, 0),
                               ("g1", "prover_b"): (6, 2), ("g2", "prover_b"): (5, 0), ("g1", "refuter"): (6, 2), ("g2", "refuter"): (5, 0)})
        self.assertEqual(tables.main([self.pass_dir, "--check"]), 0)

    def test_what_contradicts_it_is_listed_in_its_own_words(self):
        got = [(d["set"], d["case"], d["kind"], d["tool"], d["what"]) for d in tables.lines(os.path.join(self.out, "disagreements.jsonl"))]
        rows_alone = "it says the same rows (their order not shown)"
        self.assertEqual(got, [
            ("gamma", "g1/05.sql", "proof-against-witness", "prover_a", rows_alone),
            ("gamma", "g1/06.sql", "proof-against-witness", "prover_a", rows_alone),
            ("gamma", "g2/07.sql", "proof-against-label", "prover_a", rows_alone),
            ("gamma", "g2/09.sql", "counterexample-not-confirmed", "refuter", "it says not equivalent"),
            ("gamma", "g2/10.sql", "proof-against-witness", "prover_a", rows_alone),
        ])


if __name__ == "__main__":
    unittest.main()
