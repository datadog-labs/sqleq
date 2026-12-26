#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The executor: one tool on one slot's share of one set, the same way for every tool.

    python3 -I slot_worker.py STEP_DIR        # run_suite.py starts one a slot

STEP_DIR holds `step.json` (the command of the tool's driver, its environment's additions, the
slot and how it is pinned, the limits) and `in.jsonl`, the slot's items in the order to answer
them. The driver's rows go to `out.jsonl` (drivers/rows.py), its output to `log`, and what
happened to `done.json`: the exit status is 0 when every item has a row.

This process stays outside the slot. It starts the driver inside it, and then, whatever the tool:

- **a pair has `t` seconds, and is the driver's to stop at `t + grace`.** A row later than
  `t + grace + 60` s after the one before it (900 s more before a driver's first row, for the
  start and warm-up of a tool that has one) is not waited for: the driver is stopped with
  everything in the slot, and started again on the pairs that have no row;
- **a pair that ends its driver twice gets a row from here**, `ERROR` with `died` set, and the
  driver goes on with the next: no pair stops a run;
- **nothing outlives a step**: every process left in the slot is stopped, and the slot's
  temporary directory removed (a tmpfs there is the slot's memory).
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pin   # noqa: E402

SILENCE = 60     # seconds past t + grace without a row before the driver is stopped
WARM_UP = 900    # more, before a driver's first row
DEATHS = 2       # times a pair may end its driver before it gets a row from here
STARTS = 40      # times a driver is started for one step before the step is given up


def rows(path):
    """(the rows written so far, whether a torn last line was dropped)."""
    got = []
    if os.path.exists(path):
        with open(path, encoding="utf-8") as f:
            for line in f:
                try:
                    got.append(json.loads(line))
                except ValueError:
                    return got, True
    return got, False


def rewrite(path, got):
    with open(path + ".part", "w", encoding="utf-8") as f:
        f.writelines(json.dumps(r, ensure_ascii=False) + "\n" for r in got)
    os.replace(path + ".part", path)


def stop(proc, how, slot):
    """End the driver and everything it started."""
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except OSError:
        pass
    pin.clear(how, slot)
    proc.wait()
    if how == "cgroup":   # a process in a session of its own is found by the cgroup alone
        for _ in range(100):
            if not pin._read(f"{pin.cgroup_of(slot)}/cgroup.procs"):
                break
            pin.clear(how, slot)
            time.sleep(0.1)


def start(step, d, todo, log):
    with open(f"{d}/todo.jsonl", "w", encoding="utf-8") as f:
        f.writelines(json.dumps(i, ensure_ascii=False) + "\n" for i in todo)
    env = dict(os.environ)
    env.update(step["env"])
    how, slot = step["pin"], step["slot"]
    os.makedirs(env["TMPDIR"], exist_ok=True)
    cmd = step["command"] + [f"{d}/todo.jsonl", f"{d}/out.jsonl"]
    if how == "cgroup":
        env["SUITE_CGROUP"] = pin.cgroup_of(slot)
        cmd = ["sh", "-c", 'echo $$ > "$0/cgroup.procs" && exec "$@"', pin.cgroup_of(slot)] + cmd
    elif how == "taskset":
        cmd = ["taskset", "-c", ",".join(map(str, step["cpus"]))] + cmd
    return subprocess.Popen(cmd, cwd=d, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)


class Tail:
    """How many whole lines a file has, read on from where the last look stopped."""
    def __init__(self, path):
        self.path, self.at, self.lines = path, 0, 0

    def count(self):
        try:
            with open(self.path, "rb") as f:
                f.seek(self.at)
                chunk = f.read()
        except OSError:
            return self.lines
        whole = chunk.rfind(b"\n") + 1
        self.lines += chunk.count(b"\n", 0, whole)
        self.at += whole
        return self.lines


def run(d):
    with open(f"{d}/step.json") as f:
        step = json.load(f)
    with open(f"{d}/in.jsonl", encoding="utf-8") as f:
        items = [json.loads(line) for line in f if line.strip()]
    how, slot, out = step["pin"], step["slot"], f"{d}/out.jsonl"
    limit = step["t"] + step["grace"] + SILENCE
    deaths, last_words, starts, t0 = {}, {}, 0, time.time()
    with open(f"{d}/log", "a") as log:
        def say(text):
            log.write(f"--- slot_worker: {text}\n")
            log.flush()
        while True:
            got, torn = rows(out)
            good = 0   # the rows that are the items' own, in order: nothing else is kept
            while good < min(len(got), len(items)) and got[good].get("case") == items[good]["case"]:
                good += 1
            if torn or good < len(got):
                got = got[:good]
                rewrite(out, got)
            todo = items[len(got):]
            if not todo:
                break
            case = todo[0]["case"]
            if deaths.get(case, 0) >= DEATHS:
                got.append({"case": case, "verdict": "ERROR", "k": None, "seconds": None, "cex": None, "died": True,
                            "note": f"the driver ended {DEATHS} times on this pair: {last_words[case]}"})
                rewrite(out, got)
                continue
            if starts >= STARTS:
                say(f"given up after {starts} starts")
                break
            starts += 1
            say(f"start {starts}, {len(todo)} pairs to go, from {case}")
            proc = start(step, d, todo, log)
            try:
                tail = Tail(out)
                have, last, why = tail.count(), time.time(), None
                before = have
                while proc.poll() is None:
                    time.sleep(0.2)
                    n = tail.count()
                    if n > have:
                        have, last = n, time.time()
                    elif time.time() - last > limit + (WARM_UP if n == before else 0):
                        why = f"no row for {time.time() - last:.0f} s"
                        break
                code = proc.poll()
            finally:   # also when this process is told to stop: the driver does not outlive it
                stop(proc, how, slot)
            got, _ = rows(out)
            if len(got) < len(items):
                culprit = items[len(got)]["case"]
                deaths[culprit] = deaths.get(culprit, 0) + 1
                last_words[culprit] = why or f"exit {code}"
                say(f"the driver ended at {culprit}: {last_words[culprit]}")
    shutil.rmtree(step["env"]["TMPDIR"], ignore_errors=True)
    got, _ = rows(out)
    # the step's peak is its largest pair's. Do not start memory.peak afresh for the step as well:
    # drivers/rows.py does so for every pair, and on Linux 6.12 to 7.3 one restart lowers the other's peak
    peaks = [r["peak_kb"] * 1024 for r in got if isinstance(r.get("peak_kb"), int)]
    done = {"items": len(items), "rows": len(got), "starts": starts, "died": sum(1 for r in got if r.get("died")),
            "peak_bytes": max(peaks, default=None), "seconds": round(time.time() - t0, 1)}
    with open(f"{d}/done.json", "w") as f:
        json.dump(done, f)
    return 0 if len(got) == len(items) else 9


def _stopped(signum, _frame):
    raise SystemExit(128 + signum)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, _stopped)
    sys.exit(run(sys.argv[1]))
