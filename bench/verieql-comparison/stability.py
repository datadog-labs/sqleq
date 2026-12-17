#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""stability.py PASS PASS...: what changes from one pass of run_slots.sh to the next.

    python3 -I stability.py ~/runs/pass1 ~/runs/pass2 ~/runs/pass3 [--json out.json]   # after config.sh

Every limit is wall clock, so a pair a solver answers near the limit is answered in one pass and
timed out in another. For each set and solver, over the pairs every pass has:
  same       pairs with the same answer class in every pass (proved, refuted, bounded, unknown,
             timeout, unsupported, error, as compare.py reads them, a late answer as a timeout)
  some       pairs proved or refuted in some passes and not in all: answers the limit decides
  opposite   pairs proved in one pass and refuted in another
  other      any other change (unknown against timeout, and the like)
  time       for the pairs proved or refuted in the first pass and in a later one, that pass's
             seconds over the first's: the median, and the 10th and 90th percentiles

The answers are read from each pass's merged results by compare.py's own loaders.
"""
import json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
DECIDED = ("proved", "refuted")


def dump(pass_dir):
    """{set: {solver: {pair: [class, seconds]}}} of one pass, read in a process of its own."""
    m = f"{pass_dir}/merged"
    env = dict(os.environ, RUNS=f"{m}/runs", DATA=f"{m}/data")
    r = subprocess.run([sys.executable, "-I", __file__, "--dump"], env=env, capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"stability.py: {pass_dir}: {r.stderr.strip()[-400:]}")
    return json.loads(r.stdout)


def dump_here():
    sys.argv = [sys.argv[0], os.environ.get("T", "10")]   # compare.py reads the limit there
    sys.path.insert(0, HERE)
    import compare
    out = {}
    for set_ in compare.SETS:
        A = compare.load(set_)
        out[set_] = {s: {n: [a[0], a[1]] for n, a in rows.items()} for s, rows in A.items()}
    json.dump(out, sys.stdout)


def quantile(xs, q):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(q * len(xs)))] if xs else None


def compare_passes(passes):
    """passes: [{set: {solver: {pair: [class, seconds]}}}] -> {set: {solver: figures}}."""
    out = {}
    for set_ in passes[0]:
        if any(set_ not in p for p in passes):
            continue
        out[set_] = {}
        for solver in passes[0][set_]:
            runs = [p[set_].get(solver) for p in passes]
            if any(r is None for r in runs):
                continue
            pairs = set(runs[0]).intersection(*runs[1:])
            fig = {"pairs": len(pairs), "same": 0, "some": 0, "opposite": 0, "other": 0, "changes": {}, "time": []}
            for n in pairs:
                classes = [r[n][0] for r in runs]
                if len(set(classes)) == 1:
                    fig["same"] += 1
                    continue
                kind = "opposite" if {"proved", "refuted"} <= set(classes) else \
                       "some" if any(c in DECIDED for c in classes) else "other"
                fig[kind] += 1
                word = " / ".join(classes)
                fig["changes"][word] = fig["changes"].get(word, 0) + 1
            for r in runs[1:]:
                ratios = [r[n][1] / runs[0][n][1] for n in pairs
                          if runs[0][n][0] in DECIDED and r[n][0] == runs[0][n][0] and runs[0][n][1] and r[n][1]]
                fig["time"].append({"pairs": len(ratios), "p10": quantile(ratios, 0.1), "p50": quantile(ratios, 0.5),
                                    "p90": quantile(ratios, 0.9)})
            out[set_][solver] = fig
    return out


def show(figures, names):
    for set_, solvers in figures.items():
        print(f"== {set_}: {' '.join(names)}")
        print(f"  {'solver':20} {'pairs':>6} {'same':>6} {'some':>5} {'opposite':>8} {'other':>5}   time against the first pass: p50 (p10..p90)")
        for s, f in solvers.items():
            t = "; ".join("-" if not x["pairs"] else f"{x['p50']:.2f} ({x['p10']:.2f}..{x['p90']:.2f}), {x['pairs']} pairs"
                          for x in f["time"])
            print(f"  {s:20} {f['pairs']:6} {f['same']:6} {f['some']:5} {f['opposite']:8} {f['other']:5}   {t}")
            for word, n in sorted(f["changes"].items(), key=lambda kv: -kv[1])[:4]:
                print(f"  {'':20} {n:6} x {word}")


if __name__ == "__main__":
    args = sys.argv[1:]
    if args == ["--dump"]:
        dump_here()
        sys.exit(0)
    out = None
    if "--json" in args:
        i = args.index("--json")
        out = args[i + 1]
        del args[i:i + 2]
    if len(args) < 2:
        sys.exit(__doc__)
    args = [a.rstrip("/") for a in args]
    figures = compare_passes([dump(a) for a in args])
    show(figures, [os.path.basename(a) for a in args])
    if out:
        json.dump({"passes": args, "figures": figures}, open(out, "w"), indent=1)
