#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""QED: its own parser, then its own prover, on the file the suite's exporter wrote for the pair.

    python3 -I drivers/qed.py IN.jsonl OUT.jsonl

An item's `text` is the pair's file of export/to_qed.py, `CREATE TABLE`s and the two queries. It
is written as it is into a directory of the pair's own, and then, as
../../verieql-comparison/qed_original.py does it:

1. **the parser** (`qed-solver/parser`, `$QED_PARSER_JAR`) turns the file into the JSON the
   prover reads, in a JVM that parses nothing else (the parser's answer for a file depends on
   the files the same JVM parsed before it). `TimedParse` (`$QED_DRIVER`) times the parse
   without the JVM's start and stops it at T.
2. **the prover** (`$QED_PROVER`) gets that JSON, with the authors' solvers first on PATH
   (`$QED_SOLVERS`) and `QED_SMT_TIMEOUT` at T, and is stopped at T, or at what is left before
   the pair's kill at T + GRACE if that is less.

| what happened | verdict | `raw` |
|---|---|---|
| the prover says the equivalence is provable | EQ | proved |
| it says it is not provable | UNKNOWN | not-proved |
| the parser writes no JSON, or the prover cannot read the JSON | UNSUPPORTED | unsupported |
| the parse or the prover is stopped at its limit, or the pair is killed | TIMEOUT | timeout |
| the parser's JVM ends without an answer, the prover fails or panics | ERROR | error |

`seconds` is the parse (`parse_seconds`) plus the prover's run (`prove_seconds`), as
qed_original.py counts it: the parser JVM's start is in neither, and is in the row's
`wall_seconds`. Nothing of the file is changed here: the exporter has left out what the parser
has no reading of, and says so for each pair.
"""
import json
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rows   # noqa: E402

BENCH = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "verieql-comparison")
VERDICT = {"proved": "EQ", "not-proved": "UNKNOWN", "unsupported": "UNSUPPORTED", "timeout": "TIMEOUT", "error": "ERROR"}


def stop(proc):
    """End a pair's process and all it started: its process group, and whatever else is in its
    session (a tool may give what it starts a group of its own)."""
    if proc.poll() is None:   # its number is its own until it has been waited for
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            pass
    for name in os.listdir("/proc"):
        if name.isdigit():
            try:
                with open(f"/proc/{name}/stat") as f:
                    fields = f.read().rpartition(")")[2].split()
                if int(fields[3]) == proc.pid:   # its session
                    os.kill(int(name), signal.SIGKILL)
            except (OSError, ValueError, IndexError):
                pass
    proc.wait()


def parsed(out):
    """TimedParse's record among what the JVM printed, or None."""
    for line in out.splitlines():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        if isinstance(d, dict) and "ok" in d and "seconds" in d:
            return d
    return None


def after_parse(record, killed, code, reason=lambda text: text):
    """(QED's word, the note) when the parse did not give the prover a JSON, or None when it did."""
    if killed:
        return "timeout", f"the parser's JVM was killed at {rows.T + rows.GRACE:g} s"
    if record is None:
        return "error", f"the parser's JVM ended without an answer (exit {code})"
    if record["ok"]:
        return None
    why = reason(record.get("error") or "")
    if why.startswith("parse timed out"):
        return "timeout", why
    return "unsupported", why or "the parser wrote no JSON"


def after_prove(word, detail):
    """QED's word for the prover's run: a JSON the prover cannot read is a pair it does not take."""
    if word == "error" and detail.startswith("prover could not read the JSON"):
        return "unsupported"
    return word


def main():
    for name in ("QED_PROVER", "QED_PARSER_JAR", "QED_DRIVER", "QED_SOLVERS"):
        if not os.environ.get(name):
            sys.exit(f"qed.py: {name} is not set")
    sys.path.insert(0, BENCH)
    import qed_original as Q   # first_reason and prove: one reading of the parser's and the prover's words

    java = os.environ.get("QED_JAVA") or "java"
    parser = [java, "--enable-preview", "-Xss64m", "-cp", f"{os.environ['QED_PARSER_JAR']}:{os.environ['QED_DRIVER']}",
              "TimedParse", str(rows.T)]

    def answer(item):
        work = tempfile.mkdtemp(prefix="qed-")
        try:
            pair = os.path.join(work, "pair.sql")
            with open(pair, "w", encoding="utf-8") as f:
                f.write(item["text"])
            deadline = time.time() + rows.T + rows.GRACE
            p = subprocess.Popen(parser, cwd=work, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                 text=True, start_new_session=True)
            try:
                out, _ = p.communicate(pair + "\n", timeout=rows.T + rows.GRACE)
                killed = False
            except subprocess.TimeoutExpired:
                out, killed = "", True
            stop(p)
            record = parsed(out)
            parse_seconds = None if record is None or record.get("seconds") is None else round(record["seconds"], 4)
            early = after_parse(record, killed, p.returncode, Q.first_reason)
            if early:
                word, note = early
                seconds = parse_seconds if parse_seconds is not None else rows.T + rows.GRACE if killed else None
                return VERDICT[word], seconds, {"raw": word, "note": note, "parse_seconds": parse_seconds, "prove_seconds": None}
            left = deadline - time.time()
            word, prove_seconds, detail = Q.prove(item["case"], pathlib.Path(work, "pair.json"), max(min(rows.T, left), 0.01))
            word = after_prove(word, detail)
            if word == "timeout" and left < rows.T:
                detail = f"stopped at the pair's {rows.T + rows.GRACE:g} s, {left:.1f} s after the parse"
            return VERDICT[word], parse_seconds + prove_seconds, {"raw": word, "note": detail, "parse_seconds": parse_seconds,
                                                                  "prove_seconds": round(prove_seconds, 4)}
        finally:
            shutil.rmtree(work, ignore_errors=True)

    rows.main(answer)


if __name__ == "__main__":
    main()
