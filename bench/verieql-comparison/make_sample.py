#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""make_sample.py SET N SEED: N pairs of SET drawn at random, the same draw on every machine.

    python3 -I make_sample.py leetcode 2000 20261124

Writes, in the order drawn (runners go in this order, so a run cut short is still a random sample):
  $RUNS/SET/sample.txt         case paths, as in target/verieql/SET/manifest.jsonl
  $RUNS/SET/sample.positions   their line numbers in manifest.jsonl (= in VeriEQL's benchmark file)
  $RUNS/SET/sample.seed        SEED, which run.sh checks against the one asked for
  $CASES_ROOT/SET-sample/cases/   a copy of those case files, for sqleq-check; and of cases-mysql/,
                                  where the set has that rendering
"""
import json, os, random, shutil, sys

SET, N, SEED = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
ROOT, RUNS = os.environ["CASES_ROOT"], os.environ["RUNS"]   # set by config.sh
cases = [json.loads(l)["case"] for l in open(f"{ROOT}/{SET}/manifest.jsonl") if l.strip()]
pos = list(range(len(cases)))
random.Random(SEED).shuffle(pos)
pos = pos[:N]
os.makedirs(f"{RUNS}/{SET}", exist_ok=True)
with open(f"{RUNS}/{SET}/sample.txt", "w") as f:
    f.writelines(cases[p] + "\n" for p in pos)
with open(f"{RUNS}/{SET}/sample.positions", "w") as f:
    f.writelines(f"{p}\n" for p in pos)
with open(f"{RUNS}/{SET}/sample.seed", "w") as f:
    f.write(f"{SEED}\n")
for rendering in ("cases", "cases-mysql"):
    if not os.path.isdir(f"{ROOT}/{SET}/{rendering}"):
        continue
    dst = f"{ROOT}/{SET}-sample/{rendering}"
    shutil.rmtree(dst, ignore_errors=True)
    for p in pos:
        os.makedirs(os.path.dirname(f"{dst}/{cases[p]}"), exist_ok=True)
        shutil.copyfile(f"{ROOT}/{SET}/{rendering}/{cases[p]}", f"{dst}/{cases[p]}")
dst = f"{ROOT}/{SET}-sample/cases"
print(f"{SET}: {N} of {len(cases)} pairs, seed {SEED}, into {RUNS}/{SET}/sample.txt and {dst}")
