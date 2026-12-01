# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Run VeriEQL's timeout-mode checker on a benchmark file, one pair at a time per worker.

    VQ_FILE=<jsonlines> VQ_TIMEOUT=<s> [VQ_POSITIONS=<file>] python verieql_run.py <cores> <raw.out> [fork|spawn]

It calls VeriEQL's own `parallel.cli_within_timeout.process_ends_with_max_timeout` unchanged: the
bound goes 1, 2, ... in a fresh process each, until a bound is not EQU or `timeout` seconds have
passed since the first bound started. What differs from their `train()`:

- pairs go to workers from a shared queue, not in fixed contiguous chunks (their LeetCode file is
  ordered by problem, so fixed chunks leave most cores idle at the end);
- each result also records `wall`, the seconds around that call (process starts included), and
  `position`, the pair's line number in the input;
- results are appended as they finish, so an interrupted run resumes where it stopped.

VeriEQL's code reads `args` (argparse) at import, so VQ_FILE/VQ_TIMEOUT are passed by environment:
a spawned child re-imports this module and must see the same arguments.
"""

import json
import multiprocessing as mp
import os
import sys
import time

VERIEQL = os.environ["VERIEQL_DIR"]   # set by config.sh
sys.path.insert(0, VERIEQL)
os.chdir(VERIEQL)
_argv = sys.argv
sys.argv = ["cli_within_timeout", "-f", os.environ["VQ_FILE"], "-t", os.environ["VQ_TIMEOUT"], "-c", "1",
            "-o", os.devnull]
import parallel.cli_within_timeout as cli  # noqa: E402

sys.argv = _argv


def load(path):
    params = []
    with open(path) as reader:
        for line in reader:
            if not line.strip():
                continue
            c = json.loads(line)
            constraint = None if c.get("contain_unsupported_constraints", False) else c.get("constraint", None)
            file_path = c.get("file", c.get("name", c.get("benchmark")))
            # As their train(): index, schema, constraint, q1, q2, bound_size, states, time_cost, file.
            params.append([c["index"], c["schema"], constraint, *c["pair"], cli.args.bound_size, None, None, file_path])
    return params


def worker(params, tasks, part, timeout):
    with open(part, "a") as writer:
        while True:
            pos = tasks.get()
            if pos is None:
                return
            p = list(params[pos])
            file_path = p.pop(-1)
            manager = mp.Manager()
            queue = manager.Queue()
            t0 = time.time()
            out = cli.process_ends_with_max_timeout(*p, timeout, queue)
            out["wall"] = round(time.time() - t0, 6)
            manager.shutdown()
            out["position"] = pos
            out["timeout"] = timeout
            out["file"] = file_path
            writer.write(json.dumps(out, ensure_ascii=False) + "\n")
            writer.flush()


def main():
    cores, raw = int(sys.argv[1]), sys.argv[2]
    start = sys.argv[3] if len(sys.argv) > 3 else "fork"
    mp.set_start_method(start, force=True)
    timeout = int(os.environ["VQ_TIMEOUT"])
    params = load(os.environ["VQ_FILE"])
    parts = [f"{raw}.part{i}" for i in range(cores)]
    done = {}
    for part in [p for p in os.listdir(os.path.dirname(raw) or ".") if p.startswith(os.path.basename(raw) + ".part")]:
        with open(os.path.join(os.path.dirname(raw), part)) as r:
            for line in r:
                try:
                    o = json.loads(line)
                except ValueError:
                    continue  # a line cut off by an interrupted run
                if o.get("timeout") != timeout:
                    sys.exit(f"{part} holds results at timeout {o.get('timeout')}s, not {timeout}s: "
                             f"delete {raw}.part* to start over")
                done[o["position"]] = o
    # VQ_POSITIONS: a file of line numbers, the only pairs to run, in that order (a sample)
    chosen = list(range(len(params)))
    if os.environ.get("VQ_POSITIONS"):
        chosen = [int(l) for l in open(os.environ["VQ_POSITIONS"]) if l.strip()]
    todo = [i for i in chosen if i not in done]
    print(f"{len(params)} pairs, {len(done)} already done, {len(todo)} to run, timeout {timeout}s, "
          f"{cores} workers, start method {start}", file=sys.stderr, flush=True)
    tasks = mp.Queue()
    for i in todo:
        tasks.put(i)
    for _ in range(cores):
        tasks.put(None)
    t0 = time.time()
    procs = [mp.Process(target=worker, args=(params, tasks, parts[i], timeout)) for i in range(cores)]
    for p in procs:
        p.start()
    for p in procs:
        p.join()
    for part in [p for p in os.listdir(os.path.dirname(raw) or ".") if p.startswith(os.path.basename(raw) + ".part")]:
        with open(os.path.join(os.path.dirname(raw), part)) as r:
            for line in r:
                try:
                    o = json.loads(line)
                except ValueError:
                    continue
                done[o["position"]] = o
    missing = [i for i in chosen if i not in done]
    with open(raw, "w") as w:
        for i in range(len(params)):
            if i in done:
                w.write(json.dumps(done[i], ensure_ascii=False) + "\n")
    print(f"wrote {raw}: {len(done)} pairs, {len(missing)} missing, this run {time.time() - t0:.0f}s",
          file=sys.stderr, flush=True)
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
