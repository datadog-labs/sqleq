#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The tables of a pass, from its raw records, its replay and the suite's manifests and case files, and nothing else.

    python3 -I bench/suite/tables.py PASS            # writes PASS/tables/
    python3 -I bench/suite/tables.py PASS --check    # recomputes them and compares: 1 if they differ

**What a pair is** (`grade`), from the strongest evidence there is:

    neq-witness     the suite has a counterexample confirmed on the set's engine
    neq-confirmed   a counterexample of this pass is confirmed on the set's engine (replay.py)
    neq-label       the source says not equivalent; nothing confirms it, and no tool proved otherwise
    eq-proved-2     proved by provers of different construction (two `family`s of tools.toml)
    eq-proved-1     proved by one prover, or by several of one construction
    eq-label        the source says equivalent; no tool proved it
    disputed        the source says not equivalent, a tool proved the pair, and nothing is confirmed
    open            no label, no proof, no confirmed counterexample

A confirmed counterexample outranks everything: it is two results of the engine. A proof never
makes a pair equivalent against one.

A proof of the rows alone (the verdict EQ-UNORDERED: a query ends in an `ORDER BY`, and the tool
does not show the two results come in one order) proves the pair as the suite compares it only
where one query alone ends in an `ORDER BY` (the record's `more.order` is `one-side`), since the
suite compares no order there. There it grades the pair as a proof does. Where both queries end
in one it grades nothing.

**What a tool did with a pair** (`outcome`), by cause:

    proof                          it says equivalent, and nothing says otherwise
    proof-unordered                it says the same rows and nothing about their order (EQ-UNORDERED),
                                   and nothing says otherwise: an outcome of its own, whatever the
                                   reason, so a reader may count it with the proofs or apart
    proof-against-witness          it says equivalent, or the same rows, and a counterexample is
                                   confirmed (two results that differ as bags)
    proof-against-label            it says equivalent, and the source says not (nothing confirmed);
                                   of a proof of the rows alone only where one query alone ends in
                                   an `ORDER BY`: where both do, the source's label may be about
                                   the order, which such a proof does not speak of
    counterexample-confirmed       it says not equivalent, and the engine gives two results on its rows
    counterexample-not-confirmed   it says not equivalent, and the engine does not (disagreements.jsonl has its reason)
    counterexample-not-replayed    it says not equivalent with rows, and the engine was not asked: the set was
                                   not replayed, the replay could not run the pair (it is not two queries), or
                                   the replay ran other rows (the step was run again since: replay.py again)
    no-counterexample-given        it says not equivalent, and gives no rows to check
    bounded, unknown, unsupported  its verdict
    timeout, out-of-memory, engine-refused, crash, harness-error, not-applicable   the record's status

**Files** (tab-separated; a set of `*` is every set of the pass together, where a pair that two
sets have is counted in both):

    truth.tsv               set, pairs, and the pairs of each grade
    outcomes.tsv            set, tool, pairs, and the pairs of each outcome
    cross.tsv               set, tool, outcome, grade, pairs: every other count is a sum of these
    resources.tsv           set, tool: time and memory of the pairs the tool answered
    problems.tsv            for a set whose pairs lie in directories (LeetCode's problems): set,
                            directory, tool, pairs, decided (a proof nothing contradicts, of
                            the pair or of its rows alone, or a confirmed counterexample)
    problem_stats.tsv       set, tool: directories, those with a decided pair, those decided
                            throughout, the share of pairs decided, and the mean share a directory
    identical.tsv           set, tool: the pairs whose two queries are one text, by outcome
    dialects.tsv            set, dialect, tool, pairs, and the pairs of each outcome: the pairs by
                            the dialect their case file names. Where every tool is handed the
                            same text (a pass of a selection of the suite), it shows what a tool
                            does with pairs written in a dialect that is not its own
    disagreements.jsonl     every answer something contradicts, for a person to close: a proof
                            against a witness or a label, a counterexample the engine does not
                            confirm, a label a confirmed counterexample contradicts, a claim of a
                            difference without confirmed rows against a proof
"""
import argparse
import collections
import filecmp
import json
import os
import statistics
import sys
import tempfile
import tomllib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import items   # noqa: E402

GRADES = ("neq-witness", "neq-confirmed", "neq-label", "eq-proved-2", "eq-proved-1", "eq-label", "disputed", "open")
OUTCOMES = ("proof", "proof-unordered", "proof-against-witness", "proof-against-label", "counterexample-confirmed",
            "counterexample-not-confirmed", "counterexample-not-replayed", "no-counterexample-given", "bounded", "unknown",
            "unsupported", "timeout", "out-of-memory", "engine-refused", "crash", "harness-error", "not-applicable")
DECIDED = ("proof", "proof-unordered", "counterexample-confirmed")
ROWS_ALONE = "EQ-UNORDERED"   # the verdict of a proof of the rows alone (record.py)
# What the replay says of rows the engine was never asked about: it has no line for them, the pair is
# not two queries (validate.py reads no other), or the replay itself failed.
NOT_ASKED = ("not-replayed", "no-case", "harness-error")


def one_side(rec):
    """Whether a proof of the rows alone is of a pair where one query alone ends in an `ORDER BY`:
    the suite compares no order there, so the rows are all it asks of the pair."""
    return (rec.get("more") or {}).get("order") == "one-side"


def proves(rec):
    """Whether the record proves its pair as the suite compares it."""
    return rec["status"] == "ok" and (rec["verdict"] == "EQ" or (rec["verdict"] == ROWS_ALONE and one_side(rec)))


FILES = ("truth.tsv", "outcomes.tsv", "cross.tsv", "resources.tsv", "problems.tsv", "problem_stats.tsv", "identical.tsv",
         "dialects.tsv", "disagreements.jsonl")


def lines(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def statements(cex):
    return isinstance(cex, list) and all(isinstance(s, str) for s in cex)


class Set:
    """A set of the pass: its pairs in the manifest's order, each tool's record of each, the replay."""

    def __init__(self, pass_dir, suite, name, tools):
        self.name = name
        self.records = {}   # tool -> {case: record}
        for tool in tools:
            path = os.path.join(pass_dir, "runs", name, tool + ".jsonl")
            if os.path.exists(path):
                self.records[tool] = {r["case"]: r for r in lines(path)}
        orders = {tuple(recs) for recs in self.records.values()}
        if len(orders) != 1:
            raise SystemExit(f"tables.py: {name}: its tools' files do not have the same pairs")
        self.cases = list(orders.pop())
        self.label = {}     # case -> (truth, truth_from)
        for row in lines(os.path.join(suite, "sets", name, "manifest.jsonl")):
            self.label[row["path"]] = (row.get("truth"), row.get("truth_from"))
        missing = [c for c in self.cases if c not in self.label]
        if missing:
            raise SystemExit(f"tables.py: {name}: {missing[0]} is not in the suite's manifest")
        replay, asked = (os.path.join(pass_dir, "replay", name + end) for end in (".jsonl", ".witnesses.jsonl"))
        self.replayed = os.path.exists(replay) and os.path.exists(asked)
        # The engine's word is about the rows it was given (`asked`). A step run again after the
        # replay (`run_suite.py --redo`) may have other rows for a pair: the old word says nothing
        # of them, and until replay.py runs again the engine was not asked about that pair.
        self.replay, self.stale = {}, 0
        if self.replayed:
            given = {(w["case"], w["tool"]): w["witness"] for w in lines(asked)}
            for r in lines(replay):
                key = (r["case"], r["tool"])
                rec = self.records.get(key[1], {}).get(key[0])
                if rec is not None and statements(rec.get("cex")) and key in given and given[key] == rec["cex"]:
                    self.replay[key] = (r["outcome"], r.get("detail", ""))
                else:
                    self.stale += 1
        self.confirmed = collections.defaultdict(list)   # case -> the tools whose counterexample the engine confirms
        for (case, tool), (outcome, _) in sorted(self.replay.items()):
            if outcome == "differ":
                self.confirmed[case].append(tool)
        self.proved = collections.defaultdict(dict)       # case -> {tool: family}
        for tool, recs in self.records.items():
            for case, r in recs.items():
                if proves(r):
                    self.proved[case][tool] = tools[tool]["family"]

    def grade(self, case):
        truth, source = self.label[case]
        if truth == "not-equivalent" and source == "engine-witness":
            return "neq-witness"
        if self.confirmed.get(case):
            return "neq-confirmed"
        families = set(self.proved.get(case, {}).values())
        if truth == "not-equivalent":
            return "disputed" if families else "neq-label"
        if families:
            return "eq-proved-2" if len(families) > 1 else "eq-proved-1"
        return "eq-label" if truth == "equivalent" else "open"

    def outcome(self, tool, case):
        r = self.records[tool][case]
        if r["status"] != "ok":
            return r["status"]
        if r["verdict"] == "EQ":
            grade = self.grade(case)
            return {"neq-witness": "proof-against-witness", "neq-confirmed": "proof-against-witness",
                    "disputed": "proof-against-label"}.get(grade, "proof")
        if r["verdict"] == ROWS_ALONE:
            # A confirmed counterexample is two results that differ in their rows (the engine's
            # `differ`; one bag in two orders is its `differ-in-order`), which the same rows cannot
            # be. A source's "not equivalent" contradicts the rows alone only where the suite
            # compares no order (`one_side`); elsewhere it may be about the order.
            grade = self.grade(case)
            if grade in ("neq-witness", "neq-confirmed"):
                return "proof-against-witness"
            return "proof-against-label" if grade == "disputed" and one_side(r) else "proof-unordered"
        if r["verdict"] == "NEQ":
            if not statements(r.get("cex")):
                return "no-counterexample-given"
            if not self.replayed:
                return "counterexample-not-replayed"
            engine = self.replay.get((case, tool), ("not-replayed",))[0]
            if engine in NOT_ASKED:
                return "counterexample-not-replayed"
            return "counterexample-confirmed" if engine == "differ" else "counterexample-not-confirmed"
        return {"BOUNDED": "bounded", "UNKNOWN": "unknown", "UNSUPPORTED": "unsupported"}[r["verdict"]]

    def disagreements(self):
        for case in self.cases:
            grade = self.grade(case)
            truth, source = self.label[case]
            if truth == "equivalent" and self.confirmed.get(case):
                yield {"set": self.name, "case": case, "kind": "label-against-witness", "tool": None, "grade": grade,
                       "what": "the source says equivalent", "against": f"a counterexample of {', '.join(self.confirmed[case])} is confirmed on the engine"}
            for tool in self.records:
                out, r = self.outcome(tool, case), self.records[tool][case]
                row = {"set": self.name, "case": case, "kind": out, "tool": tool, "grade": grade}
                says = "it says the same rows (their order not shown)" if r.get("verdict") == ROWS_ALONE else "it says equivalent"
                if out == "proof-against-witness":
                    by = self.confirmed.get(case)
                    against = (["the suite's witness"] if source == "engine-witness" else []) + \
                        ([f"a counterexample of {', '.join(by)} confirmed on the engine"] if by else [])
                    yield {**row, "what": says, "against": " and ".join(against)}
                elif out == "proof-against-label":
                    yield {**row, "what": says, "against": "the source says not equivalent"}
                elif out == "counterexample-not-confirmed":
                    outcome, detail = self.replay[case, tool]
                    yield {**row, "what": "it says not equivalent", "against": f"the engine: {outcome}", "detail": detail}
                elif r["status"] == "ok" and r["verdict"] == "NEQ" and grade in ("eq-proved-1", "eq-proved-2"):
                    yield {**row, "kind": "claim-against-proof", "what": f"it says not equivalent ({out})",
                           "against": f"proved by {', '.join(sorted(self.proved[case]))}"}


def identical(suite, set_name, cases):
    """The pairs whose two queries are one text, white space and a last semicolon apart."""
    same = set()
    for case in cases:
        with open(os.path.join(suite, "sets", set_name, "cases", case), encoding="utf-8") as f:
            cut = items.statements(f.read())
        if len(cut) >= 2 and " ".join(cut[-2].split()) == " ".join(cut[-1].split()):
            same.add(case)
    return same


def number(x):
    return "" if x is None else f"{x:.4f}".rstrip("0").rstrip(".") if isinstance(x, float) else str(x)


def tsv(path, header, rows):
    with open(path, "w", encoding="utf-8") as f:
        f.write("\t".join(header) + "\n")
        f.writelines("\t".join(number(v) for v in row) + "\n" for row in rows)


def compute(pass_dir, out):
    with open(os.path.join(pass_dir, "run.toml"), "rb") as f:
        run = tomllib.load(f)
    run["suite"] = os.path.abspath(os.path.expanduser(run["suite"]))
    with open(os.path.join(pass_dir, "tools.toml"), "rb") as f:
        registry = tomllib.load(f)
    tools = {name: registry[name] for name in run["tools"]}
    runs = os.path.join(pass_dir, "runs")
    sets = [Set(pass_dir, run["suite"], name, tools) for name in sorted(os.listdir(runs)) if os.path.isdir(os.path.join(runs, name))]
    for s in sets:
        if s.stale:
            print(f"tables.py: {s.name}: the replay's word on {s.stale} counterexample(s) is of other rows than the records have now, "
                  "and is not counted: run replay.py again", file=sys.stderr)
    os.makedirs(out, exist_ok=True)

    grades = {s.name: collections.Counter(s.grade(c) for c in s.cases) for s in sets}
    grades["*"] = sum(grades.values(), collections.Counter())
    tsv(os.path.join(out, "truth.tsv"), ("set", "pairs") + GRADES,
        [(name, sum(g.values())) + tuple(g[k] for k in GRADES) for name, g in grades.items()])

    cross = collections.Counter()   # (set, tool, outcome, grade) -> pairs
    for s in sets:
        for tool in s.records:
            for case in s.cases:
                key = (tool, s.outcome(tool, case), s.grade(case))
                cross[(s.name,) + key] += 1
                cross[("*",) + key] += 1
    names = [s.name for s in sets] + ["*"]
    tsv(os.path.join(out, "cross.tsv"), ("set", "tool", "outcome", "grade", "pairs"),
        [(n, t, o, g, cross[(n, t, o, g)]) for n in names for t in tools for o in OUTCOMES for g in GRADES if cross[(n, t, o, g)]])
    by = collections.Counter()
    for (n, t, o, _), k in cross.items():
        by[(n, t, o)] += k
    tsv(os.path.join(out, "outcomes.tsv"), ("set", "tool", "pairs") + OUTCOMES,
        [(n, t, sum(by[(n, t, o)] for o in OUTCOMES)) + tuple(by[(n, t, o)] for o in OUTCOMES)
         for n in names for t in tools if any(by[(n, t, o)] for o in OUTCOMES)])

    rows = []
    for s in sets:
        for tool, recs in s.records.items():
            ok = [r for r in recs.values() if r["status"] == "ok"]
            secs = sorted(r["seconds"] for r in ok if r.get("seconds") is not None)
            ran = [r for r in recs.values() if r["status"] != "not-applicable"]
            total = lambda key: round(sum(r.get(key) or 0 for r in ran), 3)   # noqa: E731
            peaks = [r["peak_kb"] for r in ran if r.get("peak_kb") is not None]
            rows.append((s.name, tool, len(ran), len(ok), round(sum(secs), 3), statistics.median(secs) if secs else None,
                         secs[min(len(secs) - 1, int(len(secs) * 0.9))] if secs else None, secs[-1] if secs else None,
                         total("wall_seconds"), total("cpu_seconds"), max(peaks) if peaks else None))
    tsv(os.path.join(out, "resources.tsv"), ("set", "tool", "run", "answered", "seconds_sum", "seconds_median", "seconds_p90",
                                             "seconds_max", "wall_seconds_sum", "cpu_seconds_sum", "peak_kb_max"), rows)

    problems, stats = [], []
    for s in sets:
        where = collections.defaultdict(list)
        for case in s.cases:
            where[os.path.dirname(case)].append(case)
        if len(where) < 2:
            continue
        for tool in s.records:
            shares = []
            for directory in sorted(where):
                decided = sum(s.outcome(tool, case) in DECIDED for case in where[directory])
                problems.append((s.name, directory, tool, len(where[directory]), decided))
                shares.append(decided / len(where[directory]))
            stats.append((s.name, tool, len(shares), sum(x > 0 for x in shares), sum(x == 1 for x in shares),
                          sum(p[4] for p in problems[-len(shares):]) / len(s.cases), sum(shares) / len(shares)))
    tsv(os.path.join(out, "problems.tsv"), ("set", "directory", "tool", "pairs", "decided"), problems)
    tsv(os.path.join(out, "problem_stats.tsv"), ("set", "tool", "directories", "with_a_decided_pair", "decided_throughout",
                                                 "share_of_pairs_decided", "mean_share_a_directory"), stats)

    rows = []
    for s in sets:
        same = identical(run["suite"], s.name, s.cases)
        for tool in s.records:
            got = collections.Counter(s.outcome(tool, case) for case in s.cases if case in same)
            rows.append((s.name, tool, len(s.cases), len(same)) + tuple(got[o] for o in OUTCOMES))
    tsv(os.path.join(out, "identical.tsv"), ("set", "tool", "pairs", "identical") + OUTCOMES, rows)

    written = collections.Counter()   # (set, dialect, tool, outcome) -> pairs
    for s in sets:
        for case in s.cases:
            dialect = items.dialect(os.path.join(run["suite"], "sets", s.name, "cases", case))
            for tool in s.records:
                outcome = s.outcome(tool, case)
                written[(s.name, dialect, tool, outcome)] += 1
                written[("*", dialect, tool, outcome)] += 1
    tsv(os.path.join(out, "dialects.tsv"), ("set", "dialect", "tool", "pairs") + OUTCOMES,
        [(n, d, t, sum(written[(n, d, t, o)] for o in OUTCOMES)) + tuple(written[(n, d, t, o)] for o in OUTCOMES)
         for n in names for d in sorted({k[1] for k in written if k[0] == n}) for t in tools
         if any(written[(n, d, t, o)] for o in OUTCOMES)])

    with open(os.path.join(out, "disagreements.jsonl"), "w", encoding="utf-8") as f:
        for s in sets:
            f.writelines(json.dumps(d, ensure_ascii=False) + "\n" for d in s.disagreements())


def main(argv):
    ap = argparse.ArgumentParser(usage="tables.py PASS [--check]")
    ap.add_argument("pass_dir")
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args(argv)
    pass_dir = os.path.abspath(args.pass_dir)
    kept = os.path.join(pass_dir, "tables")
    if not args.check:
        compute(pass_dir, kept)
        print(f"tables.py: {kept}")
        return 0
    with tempfile.TemporaryDirectory(prefix="suite-tables-") as fresh:
        compute(pass_dir, fresh)
        differ = [name for name in FILES if not os.path.exists(os.path.join(kept, name))
                  or not filecmp.cmp(os.path.join(kept, name), os.path.join(fresh, name), shallow=False)]
    print("tables.py: " + (f"the tables of {kept} are not what the records give: {', '.join(differ)}" if differ
                           else f"the tables of {kept} are what the records give"))
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
