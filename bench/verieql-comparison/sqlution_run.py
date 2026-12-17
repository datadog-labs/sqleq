#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Run SQLution's bounded verification on one set's case files, into $RUNS/SET/sqlution.jsonl.

    python3 -I sqlution_run.py literature      # run_sqlution.sh sets the environment

$J workers, each of which starts a JVM (`bin/sqleq-sqlution` of the patched checkout) for every
pair, hands it that pair's case path, and ends it once it has answered. A JVM a pair because
SQLution's answer for a pair depends on the pairs the same JVM ran before it (#440). Whether it
finds two plans identical follows the identity hash codes the JVM hands out, which every pair
before uses up: the same pair is `EQ` at one place in a sequence and, the plans not found
identical, refused for its ORDER BY at another. So a row is what a JVM started on that pair alone
answers, whatever $J and the order of the pairs. A JVM need not hand out the same hash codes at
every start, so config.sh starts this one with a counter for them ($SQLUTION_JVM_OPTS,
-XX:hashCode=3): a pair then has one answer on every machine (#446).
The JVM steps the bound 1, 2, ... and answers at $T seconds at the latest (one second more if Z3
is slow to stop); a pair with no answer at T + 5 s is a TIMEOUT.
One line a pair, appended as it finishes; cases already in the file are skipped:

    {"case": "all/00012.sql", "verdict": "BOUNDED", "k": 3, "seconds": 10.02, "cex": null, "note": ""}

`seconds` runs from handing the JVM the path to its answer: the JVM's start and warm-up, once a
pair, are not in it. `k` is null unless the verdict is NEQ or BOUNDED.
"""
import json, os, queue, select, signal, subprocess, sys, threading, time

SET = sys.argv[1]
ROOT, RUNS = os.environ["CASES_ROOT"], os.environ["RUNS"]   # set by config.sh
T, J = float(os.environ["T"]), int(os.environ["J"])
TOOL = os.path.join(os.environ["SQLUTION_DIR"], "sqlution")   # set by run_sqlution.sh
ARGS = [os.path.join(TOOL, "bin", "sqleq-sqlution"), f"--timeout={T:g}", f"--max-bound={os.environ['SQLUTION_BOUND']}"]
GRACE = 5      # seconds past T before a pair is killed
START = 300    # seconds for a JVM to start and warm up
OUT = f"{RUNS}/{SET}/sqlution.jsonl"


class Jvm:
    def __init__(self):
        # SQLution reads sqlsolver.properties from the working directory, as in its own runs
        self.p = subprocess.Popen(ARGS, cwd=TOOL, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
                                  start_new_session=True)
        self.buf = b""
        t0 = time.monotonic()
        # What comes before READY is the JVM's own: two JVMs that start at the same moment can meet
        # over /tmp/hsperfdata_USER, and the one that finds a file locked says so on stdout first.
        while True:
            said = self.line(START - (time.monotonic() - t0))
            if said == "READY":
                break
            if said is None:
                self.kill()
                raise RuntimeError("bin/sqleq-sqlution did not start")
            print(f"jvm {self.p.pid} before READY: {said}", file=sys.stderr, flush=True)
        print(f"jvm {self.p.pid} ready in {time.monotonic() - t0:.1f}s", file=sys.stderr, flush=True)

    def line(self, secs):
        """The next line of the JVM's stdout, or None at EOF or after secs seconds."""
        end = time.monotonic() + secs
        while b"\n" not in self.buf:
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.p.stdout], [], [], left)[0]:
                return None
            b = os.read(self.p.stdout.fileno(), 65536)
            if not b:
                return None
            self.buf += b
        line, self.buf = self.buf.split(b"\n", 1)
        return line.decode().strip()

    def kill(self):
        try:
            os.killpg(self.p.pid, signal.SIGKILL)
        except OSError:   # gone already (macOS may say EPERM)
            pass
        self.p.wait()


def run_one(case):
    """The row of one case, from a JVM that is started for it and ended after it."""
    jvm = Jvm()
    try:
        t0 = time.monotonic()
        try:
            jvm.p.stdin.write(f"{ROOT}/{SET}/cases/{case}\n".encode())
            line = jvm.line(T + GRACE)
        except BrokenPipeError:
            line = None
        secs = round(time.monotonic() - t0, 3)
        row = {"case": case, "verdict": "TIMEOUT", "k": None, "seconds": secs, "cex": None, "note": ""}
        if line is None:
            if jvm.p.poll() is not None:
                row.update(verdict="ERROR", note=f"the JVM exited ({jvm.p.returncode})")
            return row
        d = json.loads(line)
        k = d["k"] if d["verdict"] in ("NEQ", "BOUNDED") else None
        row.update(verdict=d["verdict"], k=k, cex=d["cex"], note=d["note"])
        return row
    finally:
        jvm.kill()   # answered or not: a bound still running in it cannot be stopped any other way


def worker(todo, write):
    while True:
        case = todo.get()
        if case is None:
            break
        write(run_one(case))


def main():
    sample = f"{RUNS}/{SET}/sample.txt"   # a sample's cases, in the order drawn (make_sample.py)
    if os.path.exists(sample):
        cases = [l.strip() for l in open(sample) if l.strip()]
    else:
        cases = [json.loads(l)["case"] for l in open(f"{ROOT}/{SET}/manifest.jsonl") if l.strip()]
    rows = []
    if os.path.exists(OUT):
        for l in open(OUT):
            try:
                rows.append(json.loads(l))
            except ValueError:
                pass   # a line cut off by an interrupted run
        with open(OUT, "w") as w:
            w.writelines(json.dumps(r) + "\n" for r in rows)
    done = {r["case"] for r in rows}
    todo = queue.Queue()
    left = [c for c in cases if c not in done]
    for c in left:
        todo.put(c)
    for _ in range(J):
        todo.put(None)
    print(f"sqlution {SET}: {len(cases)} pairs, {len(done)} done, {len(left)} to run, T={T:g}s, J={J}",
          file=sys.stderr, flush=True)
    lock = threading.Lock()
    written = []
    with open(OUT, "a") as out:
        def write(row):
            with lock:
                out.write(json.dumps(row) + "\n")
                out.flush()
                written.append(row["case"])
        threads = [threading.Thread(target=worker, args=(todo, write), daemon=True) for _ in range(min(J, len(left)))]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
    if len(written) < len(left):   # a worker that died took its pair, and with J=1 every pair after it
        sys.exit(f"sqlution {SET}: {len(left) - len(written)} of {len(left)} pairs have no row; run it again")


if __name__ == "__main__":
    main()
