#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""qed_original: QED's own parser (qed-solver/parser) and prover (~/qed) on sqleq's VeriEQL cases.

    python3 -I qed_original.py SET TIMEOUT_SECONDS JOBS [--keep-fk] [--sample K]   # SET: calcite | literature | leetcode

Reads $CASES_ROOT/SET/cases/**.sql (create table DDL, then the two queries). Each case
is copied into cache/SET/ with its FOREIGN KEY clauses removed (the parser has none; --keep-fk
keeps them, into cache/SET.keep-fk/ and out/SET.keep-fk.jsonl) and parsed there by QED's parser, in a JVM of its own
(driver/TimedParse times the parse, not the JVM's start); a case the parser rejects is "unsupported". Each parsed case's JSON goes to
qed-prover alone under a wall-clock limit of TIMEOUT_SECONDS (QED_SMT_TIMEOUT is the same limit in
ms), with the authors' solvers on PATH ($QED_SOLVERS: z3 4.12.2 and cvc5 1.0.8, as their Nix build has). One line per case
goes to $RUNS/SET/qed_original.jsonl:

    {"case": "all/00000.sql", "verdict": "proved", "seconds": 0.11, "parse_seconds": 0.54, "detail": "",
     "fk_dropped": false}

verdict: proved | not-proved | unsupported | timeout | error. Cases already in the output are skipped,
so a rerun resumes. Parse records are kept in cache/SET/parse.jsonl, so parsing also resumes.
"""

import json
import re
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

E = os.environ                        # set by config.sh
HERE = Path(E["WORK"]) / "qed-original"  # cache/ and out/
CASES = Path(E["CASES_ROOT"])
PROVER = Path(E["QED_PROVER"])
JAVA = E.get("QED_JAVA", "java")
JAR = Path(E["QED_PARSER_JAR"])
DRIVER = Path(E["QED_DRIVER"])
SOLVERS = E["QED_SOLVERS"].split(":")


def read_jsonl(path):
    rows = {}
    if path.exists():
        for line in path.open():
            line = line.strip()
            if line:
                try:
                    d = json.loads(line)
                except ValueError:
                    continue  # a line cut short by a kill
                rows[d.get("case")] = d
    return rows


def first_reason(err):
    """The parser's messages without the SQL it echoes: no 'In file:' path, no statement text
    (tab-indented after 'In statement:'), no CREATE text after 'Skipping problematic statement:'."""
    out = []
    in_create = False
    for l in err.splitlines():
        s = l.strip()
        if not s or l.startswith("\t") or s == "In file:":
            continue
        if s.startswith("Warning: Skipping problematic statement:"):
            in_create = True
            continue
        if in_create:
            if re.match(r"(org\.apache|java\.|com\.)", s):
                out.append("skipped a CREATE: " + s)
                in_create = False
            continue
        s = s.replace("java.lang.Exception: In statement:", "").strip()
        if s:
            out.append(s)
    return " | ".join(out)[:2000]


# QED's parser has no foreign keys (its README: "Foreign key is not yet supported"): a CREATE TABLE
# with one fails to parse and is skipped, so every query on that table fails. With drop_fk (the
# default) only those clauses are removed; dropping a constraint cannot make a proof wrong.
FK_LAST = re.compile(r',\s*FOREIGN KEY \([^)]*\) REFERENCES "[^"]*" \([^)]*\)', re.I)
FK_MID = re.compile(r'\s*FOREIGN KEY \([^)]*\) REFERENCES "[^"]*" \([^)]*\)\s*,', re.I)


def drop_fk(text):
    new = FK_MID.sub("", text)
    new = FK_LAST.sub("", new)
    return new, new != text


JVM_START = 60   # seconds a parser JVM gets on top of the parse limit, to start and to exit


def parse_one(path, limit):
    """QED's parser on one file, in a JVM that parses nothing else: TimedParse's record, or one that
    says the JVM gave none.

    A JVM per file because the parser's answer for a file depends on the files the same JVM parsed
    before it. Calcite, which the parser is built on, keeps the types it has made for as long as the
    JVM lives (RelDataTypeFactoryImpl's caches), and the parser can fail on one of them ("charset is
    null for VARCHAR"). After such a failure, files that parse alone fail too, and after other files
    one that fails alone can parse. With one JVM a job, as this ran before, the cases refused
    changed with the number of jobs."""
    p = subprocess.Popen(
        [str(JAVA), "--enable-preview", "-Xss64m", "-cp", f"{JAR}:{DRIVER}", "TimedParse", str(limit)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    try:
        out, _ = p.communicate(str(path) + "\n", timeout=limit + JVM_START)
    except subprocess.TimeoutExpired:
        p.kill()
        p.communicate()
        return {"ok": False, "seconds": None, "error": f"parser JVM gave no answer in {limit + JVM_START:g} s"}
    for line in out.splitlines():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        if isinstance(d, dict) and "ok" in d and "seconds" in d:
            return {"ok": bool(d["ok"]), "seconds": d["seconds"], "error": d.get("error", "")}
    return {"ok": False, "seconds": None, "error": "parser JVM died"}


def parse_phase(root, cases, limit, jobs, cache, keep_fk):
    """Parse every case not yet parsed; return {case: record}."""
    log = cache / "parse.jsonl"
    done = read_jsonl(log)
    todo = [c for c in cases if c not in done]
    if not todo:
        return done
    dropped = set()
    for c in todo:
        dst = cache / c
        dst.parent.mkdir(parents=True, exist_ok=True)
        text = (root / c).read_text()
        if not keep_fk:
            text, changed = drop_fk(text)
            if changed:
                dropped.add(c)
        dst.write_text(text)
    lock = threading.Lock()
    fh = log.open("a")

    def worker(case):
        d = parse_one(cache / case, limit)
        secs = None if d["seconds"] is None else round(d["seconds"], 4)
        rec = {"case": case, "ok": d["ok"], "parse_seconds": secs,
               "error": "" if d["ok"] else first_reason(d["error"]), "fk_dropped": case in dropped}
        with lock:
            done[case] = rec
            fh.write(json.dumps(rec) + "\n")
            fh.flush()

    t0 = time.time()
    with ThreadPoolExecutor(jobs) as ex:
        list(ex.map(worker, todo))
    fh.close()
    died = sum(1 for c in todo if done[c]["parse_seconds"] is None)
    print(f"parsed {len(todo)} cases in {time.time() - t0:.0f}s"
          + (f"; {died} with no answer from the JVM" if died else ""), file=sys.stderr)
    return done


def prove(case, json_path, limit):
    env = dict(os.environ)
    env["PATH"] = ":".join(SOLVERS + [env.get("PATH", "/usr/bin:/bin")])
    env["QED_SMT_TIMEOUT"] = str(int(limit * 1000))
    env["RUST_LOG"] = "error"  # the prover then prints why it could not read a JSON
    result = json_path.with_suffix(".result")
    if result.exists():
        result.unlink()
    t0 = time.time()
    p = subprocess.Popen([str(PROVER), str(json_path)], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         text=True, env=env, start_new_session=True)
    try:
        out, err = p.communicate(timeout=limit)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.communicate()
        return "timeout", time.time() - t0, f"wall-clock limit {limit:g} s"
    secs = time.time() - t0
    stats = {}
    if result.exists():
        try:
            stats = json.loads(result.read_text())
        except ValueError:
            pass
    panic = next((l.strip() for l in err.splitlines() if "panicked at" in l), None)
    if p.returncode != 0:
        return "error", secs, f"exit {p.returncode}: " + (panic or err.strip()[-500:])
    if "Equivalence is provable" in out:
        return "proved", secs, ""
    if "Equivalence is not provable" in out:
        flags = [k for k in ("smt_timed_out", "equiv_class_timed_out", "complete_fragment") if stats.get(k)]
        return "not-proved", secs, ",".join(flags)
    if stats.get("panicked"):
        # the prover caught a panic (catch_unwind) or could not read the parser's JSON
        if not panic and "Not successfully parsed" in out:
            why = out.split("Not successfully parsed.", 1)[1].strip().splitlines()
            return "error", secs, "prover could not read the JSON: " + (why[0] if why else "")
        return "error", secs, (panic or "panicked")[:2000]
    return "error", secs, (err.strip() or out.strip())[-500:]


def main():
    argv = sys.argv[1:]
    keep_fk = "--keep-fk" in argv
    argv = [a for a in argv if a != "--keep-fk"]
    sample = None
    if "--sample" in argv:  # every K-th case, into SET.sample files, for estimating a run
        i = argv.index("--sample")
        sample = int(argv[i + 1])
        del argv[i:i + 2]
    if len(argv) != 3:
        sys.exit(__doc__)
    set_name, limit, jobs = argv[0], float(argv[1]), int(argv[2])
    tag = set_name + (".keep-fk" if keep_fk else "") + (".sample" if sample else "")
    root = Path(E["CASES"]) if E.get("CASES") else CASES / set_name / "cases"   # CASES: a sample's copy
    cases = sorted(str(p.relative_to(root)) for p in root.rglob("*.sql"))
    if sample:
        cases = cases[::sample]
    cache = HERE / "cache" / tag
    cache.mkdir(parents=True, exist_ok=True)
    out_path = Path(E["RUNS"]) / set_name / ("qed_original" + tag[len(set_name):] + ".jsonl")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    have = read_jsonl(out_path)
    cases = [c for c in cases if c not in have]
    print(f"{set_name}: {len(cases)} cases to run, {len(have)} already in {out_path}", file=sys.stderr)
    t0 = time.time()
    parsed = parse_phase(root, cases, limit, jobs, cache, keep_fk)
    lock = threading.Lock()
    fh = out_path.open("a")

    def one(case):
        rec = parsed[case]
        row = {"case": case, "verdict": None, "seconds": None, "parse_seconds": rec.get("parse_seconds"),
               "detail": "", "fk_dropped": rec.get("fk_dropped", False)}
        if not rec["ok"]:
            row["verdict"] = "unsupported"
            row["detail"] = rec.get("error", "")
        else:
            v, secs, detail = prove(case, (cache / case).with_suffix(".json"), limit)
            if v == "error" and detail.startswith("prover could not read the JSON"):
                v = "unsupported"
            row.update(verdict=v, seconds=round(secs, 4), detail=detail)
        with lock:
            fh.write(json.dumps(row) + "\n")
            fh.flush()

    with ThreadPoolExecutor(jobs) as ex:
        list(ex.map(one, cases))
    fh.close()
    rows = read_jsonl(out_path)
    counts = {}
    for r in rows.values():
        counts[r["verdict"]] = counts.get(r["verdict"], 0) + 1
    print(f"{tag}: {len(rows)} cases, {dict(sorted(counts.items()))}, run took {time.time() - t0:.0f}s",
          file=sys.stderr)


if __name__ == "__main__":
    main()
