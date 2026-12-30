#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""merge_slots.py PASS: the slots' results of run_slots.sh as one RUNS directory, PASS/merged/runs.

    python3 -I merge_slots.py ~/runs/pass1        # CASES_ROOT from config.sh

For each set the pass sliced, every solver's rows from every slot go into one file, under the name
compare.py and witnesses.py read: the .jsonl files end to end, SQLSolver's CSV under one header,
VeriEQL's raw output in the order of its positions and normalized again. Logs are joined too.

A merge is good when every pair has one row for every solver that ran. It says so, or lists the
pairs with no row, the pairs with two, the rows of no pair, and the lines that are not JSON (a
runner that was killed leaves half a line; compare.py would stop at it), and exits 1.

A LeetCode sample (SAMPLE, in PASS/slices.json) is merged as run.sh keeps one: make_sample.py
writes its sample.txt and the sample's case files, which the replay reads.
"""
import csv, glob, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import slots   # noqa: E402

# "qed" is sqleq_qed, a step no pass runs any more (sqleq-check has no QED prover): a pass that
# ran it still merges with its rows
JSONL = ["fuzz", "sqleq-solver", "qed", "cvc5", "cvc5-bounded", "qed_original",
         "polygon", "sqlution", "sqlwitness", "parseval"]


def key(set_, name):
    """A pair's name as compare.py's key() makes it: sqleq-check drops the directory its inputs share."""
    name = name if name.endswith(".sql") else name + ".sql"
    return name if set_ == "leetcode" or name.startswith("all/") else "all/" + os.path.basename(name)


def check(what, keys, expected, problems):
    """One row for every expected pair: note what is missing, doubled, or of no pair."""
    seen, twice = set(), set()
    for k in keys:
        (twice if k in seen else seen).add(k)
    for word, bad in (("no row for", expected - seen), ("two rows for", twice), ("rows of no pair:", seen - expected)):
        if bad:
            problems.append(f"{what}: {word} {len(bad)} pair(s), e.g. {', '.join(sorted(bad)[:3])}")


def merge_set(pass_dir, root, set_, names, sample, seed, problems):
    out = f"{pass_dir}/merged/runs/{set_}"
    os.makedirs(out, exist_ok=True)
    manifest = [json.loads(l)["case"] for l in open(f"{root}/{set_}/manifest.jsonl") if l.strip()]
    positions = []   # what the slots were dealt (a slot with no pair of the set has no file)
    for n in names:
        p = f"{pass_dir}/{n}/runs/{set_}/sample.positions"
        if os.path.exists(p):
            positions += [int(l) for l in open(p) if l.strip()]
    if sample:   # as run.sh keeps a sample: sample.txt, sample.positions, and the sample's own case files
        env = dict(os.environ, RUNS=f"{pass_dir}/merged/runs", CASES_ROOT=root)
        subprocess.run([sys.executable, "-I", f"{HERE}/make_sample.py", set_, str(sample), str(seed)],
                       env=env, check=True, stdout=subprocess.DEVNULL)
    expected = {manifest[p] for p in positions}
    if len(expected) != len(positions):
        problems.append(f"{set_}: a pair was dealt to two slots")
    report = []
    for name in JSONL:
        lines, keys, torn = [], [], 0
        for n in names:
            p = f"{pass_dir}/{n}/runs/{set_}/{name}.jsonl"
            if not os.path.exists(p):
                continue
            for l in open(p, errors="replace"):
                if not l.strip():
                    continue
                try:
                    r = json.loads(l)
                    keys.append(key(set_, r["name"] if "name" in r else r["case"]))
                except (ValueError, KeyError, TypeError):
                    torn += 1
                    continue
                lines.append(l if l.endswith("\n") else l + "\n")
        if not lines and not torn:
            continue   # a solver this pass did not run
        with open(f"{out}/{name}.jsonl", "w") as w:
            w.writelines(lines)
        if torn:
            problems.append(f"{set_} {name}: {torn} line(s) that are not a row")
        check(f"{set_} {name}", keys, expected, problems)
        report.append(f"{name} {len(lines)}")
    # SQLSolver: one header, then every slot's rows
    rows, header = [], None
    for n in names:
        p = f"{pass_dir}/{n}/runs/{set_}/sqlsolver_original.csv"
        if os.path.exists(p):
            got = list(csv.reader(open(p, newline="")))
            if got:
                header, rows = got[0], rows + got[1:]
    if header:
        with open(f"{out}/sqlsolver_original.csv", "w", newline="") as w:
            csv.writer(w).writerows([header] + rows)
        check(f"{set_} sqlsolver_original", [key(set_, r[0]) for r in rows], expected, problems)
        report.append(f"sqlsolver_original {len(rows)}")
    # VeriEQL: its raw rows carry their position; in that order, then normalized as verieql_run.sh does
    raw = {}
    for n in names:
        p = f"{pass_dir}/{n}/runs/{set_}/verieql.out"
        for l in (open(p, errors="replace") if os.path.exists(p) else []):
            try:
                raw.setdefault(json.loads(l)["position"], []).append(l if l.endswith("\n") else l + "\n")
            except (ValueError, KeyError, TypeError):
                problems.append(f"{set_} verieql: a line of {p} is not a row")
    if raw:
        with open(f"{out}/verieql.out", "w") as w:
            w.writelines(raw[p][-1] for p in sorted(raw))
        subprocess.run([sys.executable, "-I", f"{HERE}/verieql_normalize.py", f"{out}/verieql.out",
                        f"{root}/{set_}/manifest.jsonl", f"{out}/verieql.jsonl"], check=True)
        check(f"{set_} verieql", [manifest[p] for p in raw for _ in raw[p]], expected, problems)
        report.append(f"verieql {len(raw)}")
    # the logs, slot after slot
    logs = sorted({os.path.basename(p) for n in names for p in glob.glob(f"{pass_dir}/{n}/runs/{set_}/*.log")})
    for log in logs:
        with open(f"{out}/{log}", "w") as w:
            for n in names:
                p = f"{pass_dir}/{n}/runs/{set_}/{log}"
                if os.path.exists(p):
                    w.write(f"== {n}\n" + open(p, errors="replace").read())
    print(f"{set_}: {len(expected)} pairs; rows: {', '.join(report) or 'none'}")


def main(pass_dir):
    root = os.environ["CASES_ROOT"]
    slices = json.load(open(f"{pass_dir}/slices.json"))
    names = slots.slot_names(pass_dir)
    problems = []
    for set_, s in slices["sets"].items():
        merge_set(pass_dir, root, set_, names, s.get("sample"), slices["seed"], problems)
    for p in problems:
        print("merge_slots.py:", p)
    print(f"merged into {pass_dir}/merged/runs: " + ("every pair has one row for every solver" if not problems
                                                     else f"{len(problems)} problem(s)"))
    return 1 if problems else 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1].rstrip("/")))
