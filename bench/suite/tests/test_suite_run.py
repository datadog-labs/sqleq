#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Whole passes of run_suite.py over a made-up suite with a made-up tool (tests/made_up/).

    python3 -I bench/suite/tests/test_suite_run.py

No tool, engine or cgroup is needed: the slots are not pinned, and the tool's driver does what a
pair's first query says.
"""
import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "drivers"))
import items          # noqa: E402
import pin            # noqa: E402
import record         # noqa: E402
import rows           # noqa: E402
import run_suite      # noqa: E402
import slot_worker    # noqa: E402

MADE_UP = os.path.join(HERE, "made_up")

# set -> [(case, dialect, what its first query says)]
SETS = {
    "alpha": [("p1/a.sql", "postgres", "EQ"), ("p1/b.sql", "mysql", "NEQ"), ("p1/c.sql", "sqlite", "EQ"),
              ("p1/d.sql", "calcite", "BOUNDED"), ("p2/a.sql", "postgres", "UNKNOWN"), ("p2/b.sql", "postgres", "UNSUPPORTED"),
              ("p2/c.sql", "postgres", "TIMEOUT"), ("p2/d.sql", "postgres", "ERROR"), ("p2/e.sql", "postgres", "slow"),
              ("p2/f.sql", "postgres", "raise"), ("p2/g.sql", "mysql", "EQ"), ("p2/h.sql", "postgres", "ENGINE-REFUSED")],
    "beta": [(f"{i:02d}.sql", "postgres", "EQ") for i in range(9)],
}


def lines(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def write_counters(cgroup, usec, kills):
    """The counters of a slot's cgroup as the kernel writes them: totals since it was made."""
    with open(os.path.join(cgroup, "cpu.stat"), "w") as f:
        f.write(f"usage_usec {usec}\nuser_usec 1\n")
    with open(os.path.join(cgroup, "memory.events"), "w") as f:
        f.write(f"low 0\noom 0\noom_kill {kills}\n")


class Pass(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="suite-run-test-")
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.suite = os.path.join(self.tmp, "suite")
        os.makedirs(os.path.join(self.suite, "export"))
        shutil.copy(os.path.join(MADE_UP, "to_made_up.py"), os.path.join(self.suite, "export"))
        self.log = os.path.join(self.tmp, "reached.log")

    def a_set(self, name, cases):
        root = os.path.join(self.suite, "sets", name)
        for case, dialect, word in cases:
            os.makedirs(os.path.dirname(os.path.join(root, "cases", case)), exist_ok=True)
            with open(os.path.join(root, "cases", case), "w") as f:
                f.write(f"-- dialect: {dialect}\nCREATE TABLE t (a INT);\nSELECT '{word}' FROM `t`;\nSELECT a FROM t;\n")
        with open(os.path.join(root, "manifest.jsonl"), "w") as f:
            f.writelines(json.dumps({"id": f"{name}/{case}", "path": case}) + "\n" for case, _, _ in cases)

    def a_run(self, sets, tools, slots=3, t=1, sample=0, selection="", **more):
        for name in sets:
            self.a_set(name, SETS[name] if isinstance(SETS.get(name), list) else more.pop(name))
        path = os.path.join(self.tmp, "run.toml")
        with open(path, "w") as f:
            f.write(f'suite = "{self.suite}"\nsets = {json.dumps(sets)}\ntools = {json.dumps(tools)}\nt = {t}\ngrace = 0.5\n'
                    f'seed = 7\nsample = {sample}\nselection = "{selection}"\n[slots]\ncores = 1\nreserve = 0\ncount = {slots}\nmemory = "1G"\npin = "none"\n'
                    f'tmp = "{self.tmp}/slot-tmp"\n[settings]\nMADE_UP_LOG = "{self.log}"\n')
        return path

    def go(self, run, *args, pass_dir="pass"):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = run_suite.main([run, os.path.join(self.tmp, pass_dir), "--tools", os.path.join(MADE_UP, "tools.toml"), *args])
        return rc, out.getvalue()

    def records(self, set_name, tool, pass_dir="pass"):
        return lines(os.path.join(self.tmp, pass_dir, "runs", set_name, tool + ".jsonl"))

    def test_a_pass_gives_every_pair_one_record_for_every_tool_in_the_manifests_order(self):
        rc, said = self.go(self.a_run(["alpha", "beta"], ["made_up", "made_up_reader"]))
        self.assertEqual(rc, 0, said)
        for set_name, cases in SETS.items():
            for tool in ("made_up", "made_up_reader"):
                got = self.records(set_name, tool)
                self.assertEqual([r["case"] for r in got], [c for c, _, _ in cases])
                self.assertEqual({(r["set"], r["tool"]) for r in got}, {(set_name, tool)})
                self.assertEqual([w for r in got for w in record.problems(r)], [])

    def test_a_record_has_the_harnesss_word_apart_from_the_tools(self):
        rc, said = self.go(self.a_run(["alpha"], ["made_up"]))
        self.assertEqual(rc, 0, said)
        got = {r["case"]: r for r in self.records("alpha", "made_up")}
        self.assertEqual({c: (r["status"], r["verdict"], r["said"]) for c, r in got.items()}, {
            "p1/a.sql": ("ok", "EQ", "EQ"),
            "p1/b.sql": ("ok", "NEQ", "NEQ"),
            "p1/c.sql": ("not-applicable", None, None),
            "p1/d.sql": ("ok", "BOUNDED", "BOUNDED"),
            "p2/a.sql": ("ok", "UNKNOWN", "UNKNOWN"),
            "p2/b.sql": ("ok", "UNSUPPORTED", "UNSUPPORTED"),
            "p2/c.sql": ("timeout", None, "TIMEOUT"),
            "p2/d.sql": ("crash", None, "ERROR"),
            "p2/e.sql": ("timeout", None, "EQ"),          # an answer past the limit is no answer
            "p2/f.sql": ("harness-error", None, "ERROR"),  # the driver's fault is not the tool's
            "p2/g.sql": ("ok", "EQ", "EQ"),
            "p2/h.sql": ("engine-refused", None, "ENGINE-REFUSED"),
        })
        self.assertEqual(got["p1/c.sql"]["note"], "the made-up tool reads no SQLite")
        self.assertEqual(got["p1/b.sql"]["cex"], ["INSERT INTO t VALUES (1)"])
        self.assertEqual(got["p1/b.sql"]["changed"], ["a backtick written as a double quote"])
        self.assertEqual(got["p1/a.sql"]["changed"], [])
        self.assertEqual(got["p1/d.sql"]["k"], 3)
        self.assertGreater(got["p2/e.sql"]["seconds"], 1)
        self.assertIn("asked to raise", got["p2/f.sql"]["note"])
        self.assertTrue(all(r["wall_seconds"] is not None for r in got.values() if r["status"] != "not-applicable"))

    def test_a_tool_with_no_exporter_is_run_on_the_dialects_its_entry_names(self):
        rc, said = self.go(self.a_run(["alpha"], ["made_up_reader"]))
        self.assertEqual(rc, 0, said)
        got = {r["case"]: r for r in self.records("alpha", "made_up_reader")}
        self.assertEqual({c for c, r in got.items() if r["status"] == "not-applicable"}, {"p1/b.sql", "p1/c.sql", "p2/g.sql"})
        self.assertEqual(got["p1/b.sql"]["note"], "written in mysql, a dialect the tool does not read")
        self.assertEqual(got["p1/d.sql"]["changed"], ["written in calcite and read as postgres"])
        self.assertEqual(got["p1/d.sql"]["verdict"], "BOUNDED")

    def test_a_pair_is_in_the_same_slot_for_every_tool_and_every_slot_has_its_share(self):
        rc, said = self.go(self.a_run(["beta"], ["made_up", "made_up_reader"]))
        self.assertEqual(rc, 0, said)
        a, b = ({r["case"]: r["slot"] for r in self.records("beta", tool)} for tool in ("made_up", "made_up_reader"))
        self.assertEqual(a, b)
        self.assertEqual(sorted(list(a.values()).count(s) for s in set(a.values())), [3, 3, 3])
        reached = [line.split() for line in read(self.log).splitlines()]
        self.assertEqual(sorted(c for tool, _, c in reached if tool == "made_up"), sorted(a))   # each pair once
        self.assertEqual({(slot, case) for _, slot, case in reached}, set((s, c) for c, s in a.items()))

    def test_a_pair_that_ends_the_driver_is_tried_again_and_then_given_a_row(self):
        cases = [("a.sql", "postgres", "EQ"), ("b.sql", "postgres", "die"), ("c.sql", "postgres", "NEQ"),
                 ("d.sql", "postgres", "die-once"), ("e.sql", "postgres", "EQ")]
        rc, said = self.go(self.a_run(["gamma"], ["made_up"], slots=1, gamma=cases))
        self.assertEqual(rc, 0, said)
        got = {r["case"]: r for r in self.records("gamma", "made_up")}
        self.assertEqual([got[c]["status"] for c, _, _ in cases], ["ok", "harness-error", "ok", "ok", "ok"])
        self.assertIn("ended 2 times on this pair: exit 7", got["b.sql"]["note"])
        reached = [line.split()[2] for line in read(self.log).splitlines()]
        self.assertEqual({c: reached.count(c) for c, _, _ in cases}, {"a.sql": 1, "b.sql": 2, "c.sql": 1, "d.sql": 2, "e.sql": 1})
        done = json.loads(read(os.path.join(self.tmp, "pass", "slots", "gamma", "made_up", "s00", "done.json")))
        self.assertEqual((done["items"], done["rows"], done["starts"], done["died"]), (5, 5, 4, 1))

    def test_a_pair_that_never_answers_is_stopped_and_the_rest_are_answered(self):
        cases = [("a.sql", "postgres", "EQ"), ("b.sql", "postgres", "hang"), ("c.sql", "postgres", "EQ")]
        run = self.a_run(["gamma"], ["made_up"], slots=1, t=0.2, gamma=cases)
        self.addCleanup(setattr, slot_worker, "SILENCE", slot_worker.SILENCE)
        self.addCleanup(setattr, slot_worker, "WARM_UP", slot_worker.WARM_UP)
        slot_worker.SILENCE, slot_worker.WARM_UP = 0.3, 0.5
        rc, said = self.go(run, "--stages", "items")
        self.assertEqual(rc, 0, said)
        d = os.path.join(self.tmp, "step")
        os.makedirs(d)
        todo = lines(os.path.join(self.tmp, "pass", "items", "gamma", "made_up.jsonl"))
        with open(os.path.join(d, "in.jsonl"), "w") as f:
            f.writelines(json.dumps(i) + "\n" for i in todo)
        with open(os.path.join(d, "step.json"), "w") as f:
            json.dump({"command": [sys.executable, "-I", os.path.join(MADE_UP, "drivers", "made_up.py")], "slot": "s00", "pin": "none",
                       "cpus": [], "t": 0.2, "grace": 0.5, "env": {"T": "0.2", "TMPDIR": os.path.join(self.tmp, "slot-tmp", "s00")}}, f)
        self.assertEqual(slot_worker.run(d), 0)
        got = {r["case"]: r for r in lines(os.path.join(d, "out.jsonl"))}
        self.assertEqual([r["case"] for r in lines(os.path.join(d, "out.jsonl"))], [i["case"] for i in todo])
        self.assertEqual((got["a.sql"]["verdict"], got["c.sql"]["verdict"]), ("EQ", "EQ"))
        self.assertTrue(got["b.sql"]["died"])
        self.assertIn("no row for", got["b.sql"]["note"])
        self.assertEqual(record.of("gamma", "made_up", todo[0], got["b.sql"], "s00", 0.2)["status"], "harness-error")
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "slot-tmp", "s00")))   # nothing of a step is left in the slot

    def test_a_pass_that_stopped_goes_on_where_it_stopped(self):
        run = self.a_run(["beta"], ["made_up"], slots=1)
        rc, said = self.go(run)
        self.assertEqual(rc, 0, said)
        before = self.records("beta", "made_up")
        d = os.path.join(self.tmp, "pass", "slots", "beta", "made_up", "s00")
        kept = read(os.path.join(d, "out.jsonl")).splitlines(keepends=True)[:4]
        with open(os.path.join(d, "out.jsonl"), "w") as f:
            f.writelines(kept + ['{"case": "a torn li'])
        os.remove(os.path.join(d, "done.json"))
        os.remove(os.path.join(self.tmp, "pass", "steps", "beta.made_up.done"))
        rc, said = self.go(run)
        self.assertEqual(rc, 0, said)
        after = self.records("beta", "made_up")
        self.assertEqual([r["case"] for r in after], [r["case"] for r in before])
        reached = [line.split()[2] for line in read(self.log).splitlines()]
        order = [i["case"] for i in lines(os.path.join(d, "in.jsonl"))]
        self.assertEqual({c: reached.count(c) for c in order}, {c: 1 if i < 4 else 2 for i, c in enumerate(order)})
        rc, said = self.go(run)   # and a pass that finished runs nothing again
        self.assertEqual(rc, 0, said)
        self.assertEqual(len(read(self.log).splitlines()), len(reached))
        starts = json.loads(read(os.path.join(self.tmp, "pass", "provenance.json")))["starts"]   # what each start ran on
        self.assertEqual(len(starts), 3)
        self.assertEqual(starts[0]["tools"]["made_up"]["values"], {"MADE_UP_LOG": self.log})
        self.assertEqual((starts[0]["run"]["seed"], starts[0]["run"]["slots"]["pin"], len(starts[0]["slots"]["table"])), (7, "none", 1))
        self.assertEqual(starts[0]["sqleq"], starts[2]["sqleq"])
        self.assertNotIn("MYSQL_URL", json.dumps(starts))

    def test_a_step_during_which_the_machine_paused_is_spoiled_until_it_is_redone(self):
        run = self.a_run(["beta"], ["made_up"])
        self.addCleanup(setattr, run_suite, "PAUSE", run_suite.PAUSE)
        run_suite.PAUSE = -1   # every look is a gap
        rc, said = self.go(run)
        self.assertEqual(rc, 3, said)
        self.assertIn("--redo beta.made_up", said)
        run_suite.PAUSE = 60
        rc, said = self.go(run)
        self.assertEqual(rc, 2, said)
        self.assertIn("spoiled steps", said)
        rc, said = self.go(run, "--redo", "beta.made_up")
        self.assertEqual(rc, 0, said)
        self.assertEqual(len(self.records("beta", "made_up")), 9)

    def test_a_tool_that_does_not_start_stops_the_pass(self):
        rc, said = self.go(self.a_run(["beta"], ["made_up_absent", "made_up"]))
        self.assertEqual(rc, 5, said)
        self.assertIn("the driver answered no pair", said)
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "pass", "runs")))
        self.assertFalse(os.path.exists(self.log))   # and the next tool was not started

    def test_a_sample_is_a_share_of_every_directory_or_a_number_of_pairs(self):
        rc, said = self.go(self.a_run(["alpha", "beta"], ["made_up"], sample=0.25))
        self.assertEqual(rc, 0, said)
        got = [r["case"] for r in self.records("alpha", "made_up")]
        self.assertEqual(sorted(os.path.dirname(c) for c in got), ["p1", "p2", "p2"])   # 4 and 8 pairs: 1 and 2
        self.assertEqual(len(self.records("beta", "made_up")), 2)
        cases = [c for c, _, _ in SETS["alpha"]]
        slots = ["s00", "s01"]
        self.assertEqual(run_suite.deal(cases, 7, "alpha", 0.25, slots), run_suite.deal(cases, 7, "alpha", 0.25, slots))
        self.assertEqual(sorted(run_suite.deal(cases, 7, "alpha", 0, slots)), sorted(cases))
        self.assertEqual(len(run_suite.deal(cases, 7, "alpha", 5, slots)), 5)
        self.assertNotEqual(list(run_suite.deal(cases, 7, "alpha", 0, slots)), list(run_suite.deal(cases, 8, "alpha", 0, slots)))

    def a_selection(self, name, pairs):
        os.makedirs(os.path.join(self.suite, "selections"), exist_ok=True)
        with open(os.path.join(self.suite, "selections", name + ".jsonl"), "w") as f:
            f.writelines(json.dumps({"id": f"{s}/{case[:-4]}", "set": s, "path": case}) + "\n" for s, case in pairs)

    def test_a_selection_is_the_pairs_it_names_handed_to_every_tool_as_written(self):
        self.a_selection("core", [("alpha", "p1/a.sql"), ("alpha", "p1/c.sql"), ("alpha", "p2/g.sql"), ("gamma", "x.sql")])
        rc, said = self.go(self.a_run(["alpha", "beta"], ["made_up", "made_up_reader"], selection="core"))
        self.assertEqual(rc, 0, said)
        self.assertIn("items alpha: 3 of 3 pairs of the selection", said)
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "pass", "runs", "beta")))   # none of its pairs is named
        got = {r["case"]: r for r in self.records("alpha", "made_up")}
        self.assertEqual(list(got), ["p1/a.sql", "p1/c.sql", "p2/g.sql"])   # the manifest's order
        # the exporter refuses SQLite, and was asked to hand the pair over as it is written
        self.assertEqual((got["p1/c.sql"]["status"], got["p1/c.sql"]["verdict"]), ("ok", "EQ"))
        self.assertEqual(got["p1/c.sql"]["changed"], ["written in sqlite, which the made-up tool does not read: handed over as written"])
        # a tool that reads the case files reads the dialects its entry names, as in any run
        reader = {r["case"]: r["status"] for r in self.records("alpha", "made_up_reader")}
        self.assertEqual(reader, {"p1/a.sql": "ok", "p1/c.sql": "not-applicable", "p2/g.sql": "not-applicable"})
        # and a sample is a sample of the selection
        rc, said = self.go(self.a_run(["alpha"], ["made_up"], selection="core", sample=2), pass_dir="two")
        self.assertEqual((rc, len(self.records("alpha", "made_up", "two"))), (0, 2), said)

    def test_a_selection_the_suite_does_not_have_or_that_names_other_pairs_is_refused(self):
        for name, pairs, word in (("core", None, "the suite has no selections/core.jsonl"),
                                  ("../x", None, "the name of a file under the suite's selections/"),
                                  ("core", [("alpha", "p9/z.sql")], "alpha has no pair p9/z.sql"),
                                  ("core", [("gamma", "x.sql")], "it names no pair of the run's sets")):
            if pairs is not None:
                self.a_selection(name, pairs)
            rc, said = self.go(self.a_run(["alpha"], ["made_up"], selection=name), pass_dir="never")
            self.assertEqual(rc, 2, said)
            self.assertIn(word, said)

    def test_a_run_file_says_everything_and_nothing_else(self):
        run = self.a_run(["beta"], ["made_up"])
        text = read(run)
        for change, word in ((text.replace("seed = 7\n", ""), "no seed"), (text.replace("cores = 1\n", ""), "no slots.cores"),
                             (text.replace('selection = ""\n', ""), "no selection"),
                             ("threads = 4\n" + text, "unknown: threads"), (text.replace('pin = "none"', 'pin = "loosely"'), "slots.pin"),
                             (text.replace('MADE_UP_LOG = "', 'MADE_UP_LOG = 3 # "'), "settings.MADE_UP_LOG"),
                             (text.replace('["beta"]', '["delta"]'), "no such set"), (text.replace('["made_up"]', '["z4"]'), "no tool z4")):
            with open(run, "w") as f:
                f.write(change)
            rc, said = self.go(run, pass_dir="never")
            self.assertEqual(rc, 2, said)
            self.assertIn(word, said)
        with open(run, "w") as f:   # what a tool needs said is said, or the tool is not run
            f.write(text.replace(f'MADE_UP_LOG = "{self.log}"\n', ""))
        rc, said = self.go(run, pass_dir="never")
        self.assertEqual(rc, 2, said)
        self.assertIn("MADE_UP_LOG is not set (settings, in the run file)", said)

    def test_the_run_file_of_a_full_pass_names_every_tool_and_says_what_each_wants_said(self):
        suite = os.path.dirname(HERE)
        run = run_suite.load_run(os.path.join(suite, "run.toml"))
        with open(os.path.join(suite, "tools.toml"), "rb") as f:
            registry = run_suite.tomllib.load(f)
        self.assertEqual(sorted(run["tools"]), sorted(registry))
        wanted = {v for tool in registry.values() for v in tool.get("settings", [])}
        self.assertEqual(wanted - set(run["settings"]), set())
        self.assertEqual((run["sample"], run["selection"], run["slots"]["pin"]), (0, "", "cgroup"))
        self.assertEqual(run["sets"], sorted(set(run["sets"])))   # each set once, by name
        self.assertNotIn("examples", run["sets"])                 # which shows the format, and is no benchmark
        for name, tool in registry.items():   # and an entry has what run_suite.py and the tables read
            self.assertTrue({"driver", "python", "needs", "answers", "family", "starts", "startup_in_limit"} <= set(tool), name)
            self.assertTrue(os.path.exists(os.path.join(suite, "drivers", tool["driver"])), name)
            self.assertTrue(("exporter" in tool) != ("reads" in tool), name)
            self.assertEqual("BOUNDED" in tool["answers"], "k" in tool, name)

    def test_the_run_file_of_the_shared_core_is_the_full_pass_with_a_selection(self):
        suite = os.path.dirname(HERE)
        full, core = (run_suite.load_run(os.path.join(suite, name)) for name in ("run.toml", "run-core.toml"))
        self.assertEqual(core, {**full, "selection": "core"})

    def test_a_pass_has_one_run_file(self):
        run = self.a_run(["beta"], ["made_up"])
        self.assertEqual(self.go(run, "--stages", "items")[0], 0)
        with open(run, "a") as f:
            f.write("# another run\n")
        rc, said = self.go(run, "--stages", "items")
        self.assertEqual(rc, 2, said)
        self.assertIn("the pass of another run file", said)


class Record(unittest.TestCase):
    def of(self, **row):
        return record.of("s", "t", {"case": "c.sql", "changed": ["x"]}, {"case": "c.sql", "verdict": "EQ", "seconds": 1.0, **row}, "s00", 10)

    def test_the_status_is_the_harnesss_and_the_verdict_the_tools(self):
        self.assertEqual((self.of()["status"], self.of()["verdict"], self.of()["changed"]), ("ok", "EQ", ["x"]))
        for row, status in (({"oom_kills": 1}, "out-of-memory"), ({"oom_kills": 1, "verdict": "ERROR"}, "out-of-memory"),
                            ({"seconds": 10.01}, "timeout"), ({"verdict": "NEQ", "seconds": 11}, "timeout"),
                            ({"verdict": "TIMEOUT"}, "timeout"), ({"verdict": "ERROR"}, "crash"), ({"verdict": "maybe"}, "crash"),
                            ({"verdict": "ENGINE-REFUSED"}, "engine-refused"), ({"verdict": "ENGINE-REFUSED", "seconds": 10.4}, "timeout"),
                            ({"verdict": "ENGINE-REFUSED", "oom_kills": 1}, "out-of-memory"),
                            ({"verdict": "ERROR", "driver_error": True}, "harness-error"), ({"verdict": "ERROR", "died": True}, "harness-error")):
            rec = self.of(**row)
            self.assertEqual((rec["status"], rec["verdict"]), (status, None), row)
            self.assertEqual(record.problems(rec), [])
        # a tool that searches bound after bound answers when its time is up: that one answer stands after the limit
        self.assertEqual(self.of(verdict="BOUNDED", k=2, seconds=10.4)["status"], "ok")
        for late in ("UNKNOWN", "UNSUPPORTED", "EQ-UNORDERED"):
            self.assertEqual((self.of(verdict=late, seconds=10.4)["status"], self.of(verdict=late, seconds=9.9)["status"]), ("timeout", "ok"))
        # a proof of the rows alone is a verdict, and why the order is not shown goes with it
        rec = self.of(verdict="EQ-UNORDERED", order="one-side")
        self.assertEqual((rec["status"], rec["verdict"], rec["more"], record.problems(rec)), ("ok", "EQ-UNORDERED", {"order": "one-side"}, []))
        self.assertEqual(self.of(verdict="ERROR", seconds=10.4)["status"], "crash")

    def test_what_a_driver_adds_of_its_tools_own_is_kept(self):
        rec = self.of(raw_status="proved", bound_means="rows a table")
        self.assertEqual(rec["more"], {"raw_status": "proved", "bound_means": "rows a table"})
        self.assertNotIn("more", self.of())

    def test_a_record_that_is_none_is_told(self):
        self.assertEqual(record.problems({**self.of(), "status": "fine"}), ["no status 'fine'"])
        self.assertEqual(record.problems({**self.of(), "verdict": "TIMEOUT"}), ["status ok with the verdict 'TIMEOUT'"])
        self.assertEqual(record.problems({**record.not_applicable("s", "t", "c.sql", "why"), "verdict": "EQ"}), ["a verdict with the status not-applicable"])


class Rows(unittest.TestCase):
    def test_a_row_has_what_the_slots_cgroup_counted_since_the_row_before(self):
        tmp = tempfile.mkdtemp(prefix="suite-rows-test-")
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        write_counters(tmp, usec=1_000_000, kills=2)
        os.environ["SUITE_CGROUP"] = tmp
        self.addCleanup(os.environ.pop, "SUITE_CGROUP")
        out = rows.Rows(os.path.join(tmp, "out.jsonl"))
        write_counters(tmp, usec=1_500_000, kills=2)
        out.emit("a.sql", "EQ", 0.4)
        write_counters(tmp, usec=4_000_000, kills=3)
        out.emit("b.sql", "ERROR", 2.0, note="killed\nand more")
        a, b = lines(os.path.join(tmp, "out.jsonl"))
        self.assertEqual((a["cpu_seconds"], a["oom_kills"], a["peak_kb"]), (0.5, 0, None))
        self.assertEqual((b["cpu_seconds"], b["oom_kills"], b["note"]), (2.5, 1, "killed"))
        self.assertEqual(record.of("s", "t", {"case": "b.sql"}, b, "s00", 10)["status"], "out-of-memory")
        with self.assertRaises(ValueError):
            out.emit("c.sql", "PROVED", 0.1)
        out.out.close()


class Stats(unittest.TestCase):
    """The lines of stats.tsv. A plain directory stands for the slot's cgroup, and slot_worker.run is called in
    this process. It finds a row for every pair, so it starts no driver."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="suite-stats-test-")
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.cgroup = os.path.join(self.tmp, "s00")
        os.makedirs(self.cgroup)
        write_counters(self.cgroup, usec=1_000_000, kills=2)   # what the slot had counted before the first step
        with open(os.path.join(self.cgroup, "memory.peak"), "w") as f:
            f.write("8000000000\n")   # the slot's peak of all time, which is no step's
        self.addCleanup(setattr, pin, "CG", pin.CG)
        self.addCleanup(setattr, run_suite, "subprocess", run_suite.subprocess)
        pin.CG = self.tmp

    def step(self, tool, answers, usec=1_000_000, kills=2, slots=("s00",)):
        """Run a step whose rows are `answers` in every slot and which leaves the slot's counters at `usec` and `kills`."""
        def worker(command, **_):
            step_dir = command[-1]
            write_counters(os.path.join(self.tmp, os.path.basename(step_dir)), usec, kills)
            run_suite.write_lines(os.path.join(step_dir, "out.jsonl"), [{"case": str(i), **row} for i, row in enumerate(answers)])
            rc = slot_worker.run(step_dir)
            return types.SimpleNamespace(returncode=rc, poll=lambda: rc)
        run_suite.subprocess = types.SimpleNamespace(Popen=worker, DEVNULL=None)
        run = {"suite": self.tmp, "t": 1, "grace": 0, "slots": {"pin": "cgroup", "tmp": os.path.join(self.tmp, "slot-tmp")}}
        run_suite.write_lines(os.path.join(self.tmp, "items", "set", tool + ".jsonl"),
                              [{"case": str(i), "slot": slot} for slot in slots for i in range(len(answers))])
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(run_suite.try_step(run, self.tmp, "set", tool, [], {}, dict.fromkeys(slots, []), 1, {}), [])

    def figures(self):
        """[(tool, peak memory, out-of-memory kills, CPU time)] of the lines of stats.tsv."""
        stats = [line.split("\t") for line in read(os.path.join(self.tmp, "stats.tsv")).splitlines()]
        return [(line[1], *line[10:]) for line in stats]

    def test_a_step_after_one_with_a_kill_has_a_line_of_its_own_figures(self):
        self.step("killed", [{"peak_kb": 2000}], usec=6_000_000, kills=4)
        self.step("calm", [{"peak_kb": 10}], usec=6_020_000, kills=4)
        self.assertEqual(self.figures(), [("killed", "2048000", "2", "5000000"), ("calm", "10240", "0", "20000")])

    def test_the_peak_of_a_step_is_the_largest_of_its_rows_that_have_one(self):
        self.step("some", [{"peak_kb": 1}, {"peak_kb": None}, {"died": True}, {"peak_kb": "damaged"}, {"peak_kb": 3}, {"peak_kb": 2}])
        self.step("none", [{"peak_kb": None}, {"died": True}])
        self.assertEqual(self.figures(), [("some", "3072", "0", "0"), ("none", "-", "0", "0")])

    def test_every_slot_has_its_own_figures(self):
        os.makedirs(os.path.join(self.tmp, "s01"))
        write_counters(os.path.join(self.tmp, "s01"), usec=0, kills=0)
        self.step("both", [{"peak_kb": 1}], usec=6_000_000, kills=4, slots=("s00", "s01"))
        self.assertEqual(self.figures(), [("both", "1024", "2", "5000000"), ("both", "1024", "4", "6000000")])

    def test_a_counter_missing_before_or_after_a_step_has_no_figure(self):
        os.remove(os.path.join(self.cgroup, "memory.events"))
        self.step("first", [{}], usec=1_500_000)
        self.assertEqual(self.figures(), [("first", "-", "-", "500000")])
        before = pin.counters("cgroup", "s00")
        shutil.rmtree(self.cgroup)
        self.assertEqual(pin.counted_since("cgroup", "s00", before), (None, None))


class Items(unittest.TestCase):
    def test_sqlutions_file_is_the_exporters_text_or_the_item_says_why_not(self):
        schema = "CREATE TABLE `t` (`a` INT, `b` VARCHAR(20));\nCREATE TABLE `u` (`a` INT);\n"
        file, why = items.sqlution_file(schema, "SELECT a FROM t WHERE b = 'x;y'", "SELECT a FROM u WHERE a = ';'")
        self.assertIsNone(why)
        self.assertIn("other statements", items.sqlution_file(schema, "SELECT a FROM t", "SELECT a FROM u -- a comment")[1])
        self.assertEqual(items.statements(file)[:2], ["CREATE TABLE `t` (`a` INT, `b` VARCHAR(20))", "CREATE TABLE `u` (`a` INT)"])
        self.assertEqual(len(items.statements(file)), 4)
        for other, word in (('CREATE TABLE "t" (a INT);', "backtick"), ("CREATE TABLE t (a VARCHAR);", "VARCHAR of no length"),
                            ("CREATE TABLE t (a INT, CHECK (a > 0));", "CHECK"), ("CREATE TABLE t (a INT); INSERT INTO t VALUES (1);", "no CREATE")):
            self.assertIn(word, items.sqlution_file(other, "SELECT 1", "SELECT 2")[1])

    def test_an_export_that_does_not_cover_the_set_is_refused(self):
        tmp = tempfile.mkdtemp(prefix="suite-items-test-")
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        cases = os.path.join(tmp, "sets", "one", "cases")
        os.makedirs(cases)
        os.makedirs(os.path.join(tmp, "export"))
        shutil.copy(os.path.join(MADE_UP, "to_made_up.py"), os.path.join(tmp, "export"))
        for name in ("a.sql", "b.sql"):
            with open(os.path.join(cases, name), "w") as f:
                f.write("CREATE TABLE t (a INT);\nSELECT 'EQ' FROM t;\nSELECT a FROM t;\n")
        tool = {"exporter": "to_made_up.py", "items": "lines"}
        applicable, not_applicable = items.of(tmp, "one", tool, os.path.join(tmp, "out"))
        self.assertEqual(([i["case"] for i in applicable], not_applicable), (["a.sql", "b.sql"], []))
        self.assertEqual(applicable[0]["line"], {"q1": "SELECT 'EQ' FROM t;", "q2": "SELECT a FROM t;"})
        with open(os.path.join(tmp, "sets", "one", "manifest.jsonl"), "w") as f:   # the set has a pair the export has not
            f.writelines(json.dumps({"path": name}) + "\n" for name in ("a.sql", "b.sql", "c.sql"))
        with self.assertRaises(items.Failed):
            items.of(tmp, "one", tool, os.path.join(tmp, "out"))
        with self.assertRaises(items.Failed):   # and an exporter that fails is no export
            items.of(tmp, "one", {"exporter": "to_nothing.py", "items": "lines"}, os.path.join(tmp, "out2"))


if __name__ == "__main__":
    unittest.main()
