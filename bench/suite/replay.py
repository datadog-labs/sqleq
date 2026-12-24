#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Replay every counterexample of a pass on the engine that judges its set.

    python3 -I bench/suite/replay.py PASS [-j N] [--sets SET ...]

A tool's word that two queries differ counts for nothing until the set's engine runs both on the
tool's rows and gives two results. The engine and the judging are the benchmark suite's own
(`check/validate.py`, the one that made the suite's labels), so a tool's counterexample and the
suite's witness are held to one standard. For every set of the pass:

    PASS/replay/SET.witnesses.jsonl   {"case", "tool", "witness": [INSERT ...]}: every record of
                                      PASS/runs/SET/ whose `cex` is a list of statements, whatever
                                      its status (a counterexample found after the limit is no
                                      answer of the tool's, and is still a fact about the pair)
    PASS/replay/SET.jsonl             the suite's line for each: `outcome` (`differ` is the only one
                                      that says not equivalent) and `detail`
    PASS/replay/SET.jsonl.meta.json   the engine, its version and settings

A set that was replayed is not replayed again while its counterexamples are the same.
"""
import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import run_suite   # noqa: E402


def witnesses(runs):
    """The counterexamples of a set's records, as the suite's validator reads them."""
    out = []
    for name in sorted(os.listdir(runs)):
        if not name.endswith(".jsonl"):
            continue
        with open(os.path.join(runs, name), encoding="utf-8") as f:
            for line in f:
                rec = json.loads(line)
                cex = rec.get("cex")
                if isinstance(cex, list) and all(isinstance(s, str) for s in cex):
                    out.append({"case": rec["case"], "tool": rec["tool"], "witness": cex})
    return out


def replay(suite, set_name, pass_dir, jobs, env):
    """Replay the set's counterexamples; (how many, the validator's exit status)."""
    out = os.path.join(pass_dir, "replay")
    os.makedirs(out, exist_ok=True)
    want = "".join(json.dumps(w, ensure_ascii=False) + "\n" for w in witnesses(os.path.join(pass_dir, "runs", set_name)))
    src, dst = os.path.join(out, set_name + ".witnesses.jsonl"), os.path.join(out, set_name + ".jsonl")
    meta = dst + ".meta.json"
    if os.path.exists(src) and os.path.exists(meta):
        with open(src, encoding="utf-8") as f, open(meta, encoding="utf-8") as m:
            if f.read() == want and not json.load(m).get("unfinished"):
                return want.count("\n"), 0
    for old in (dst, meta):
        if os.path.exists(old):
            os.remove(old)
    with open(src, "w", encoding="utf-8") as f:
        f.write(want)
    if not want:   # nothing to ask the engine
        open(dst, "w").close()
        with open(meta, "w") as f:
            json.dump({"command": "validate", "set": set_name, "items": 0}, f)
        return 0, 0
    cmd = [sys.executable, "-I", os.path.join(suite, "check", "validate.py"), "--set", set_name, "--root", os.path.join(suite, "sets"),
           "--cases", os.path.join(suite, "sets", set_name, "cases"), "-j", str(jobs), src, dst]
    return want.count("\n"), subprocess.run(cmd, cwd=suite, env=env, stdin=subprocess.DEVNULL).returncode


def main(argv):
    ap = argparse.ArgumentParser(usage="replay.py PASS [-j N] [--sets SET ...]")
    ap.add_argument("pass_dir")
    ap.add_argument("-j", "--jobs", type=int, default=4)
    ap.add_argument("--sets", nargs="*")
    args = ap.parse_args(argv)
    pass_dir = os.path.abspath(args.pass_dir)
    run = run_suite.read_run(os.path.join(pass_dir, "run.toml"))
    runs = os.path.join(pass_dir, "runs")
    sets = args.sets or sorted(s for s in os.listdir(runs) if os.path.isdir(os.path.join(runs, s)))
    env = run_suite.config_env(run["settings"])   # where the engines are, as for the run
    bad = 0
    for set_name in sets:
        n, rc = replay(run["suite"], set_name, pass_dir, args.jobs, env)
        run_suite.say(pass_dir, f"replay {set_name}: {n} counterexamples" + (f"; the suite's validate.py ended with {rc}" if rc else ""))
        bad += rc != 0
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
