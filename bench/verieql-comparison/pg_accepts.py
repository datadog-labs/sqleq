# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""pg_accepts.py SET ROWS.jsonl OUT.jsonl: every case sqleq's frontend lowered (per ROWS, a run_sqleq.sh
output), run on PostgreSQL 17 with empty tables: its DDL and both queries, in one rolled-back transaction.
Writes the cases Postgres rejects. No replay and no sqleq-fuzz run can refute those, so compare.py counts
their proofs as unchecked.

  python3 -I pg_accepts.py leetcode runs/leetcode/cvc5.jsonl runs/leetcode/pg-rejects.jsonl
"""
import json, os, subprocess, sys, tempfile, shutil, atexit
from concurrent.futures import ThreadPoolExecutor

SET, ROWS, OUT = sys.argv[1:4]
PG = os.environ["PG_BIN"]   # set by config.sh
CASES = os.environ.get("CASES") or f"{os.environ['CASES_ROOT']}/{SET}/cases"
tmp = tempfile.mkdtemp(prefix="pga", dir="/tmp")  # a short socket path
data, sock = os.path.join(tmp, "d"), os.path.join(tmp, "s")
os.mkdir(sock)
subprocess.run([f"{PG}/initdb", "-D", data, "-U", "postgres", "--no-sync", "-E", "UTF8", "--locale=C"],
               check=True, capture_output=True)
subprocess.run([f"{PG}/pg_ctl", "-D", data, "-w", "-l", os.path.join(tmp, "log"), "-o",
                f"-k {sock} -c listen_addresses='' -c fsync=off -c max_connections=40", "start"],
               check=True, capture_output=True)
atexit.register(lambda: (subprocess.run([f"{PG}/pg_ctl", "-D", data, "-m", "immediate", "stop"],
                                        capture_output=True), shutil.rmtree(tmp, ignore_errors=True)))

names = []
for l in open(ROWS):
    r = json.loads(l)
    if r.get("lowered"):
        names.append(r["name"])


def run(n):
    path = os.path.join(CASES, n) if SET == "leetcode" else os.path.join(CASES, "all", os.path.basename(n))
    sql = open(path).read()
    p = subprocess.run([f"{PG}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-At", "-v", "ON_ERROR_STOP=1",
                        "-d", "postgres"], input="BEGIN;\n" + sql + "\nROLLBACK;\n", text=True,
                       capture_output=True, timeout=60)
    err = p.stderr.strip().splitlines()
    return n, p.returncode, (err[0] if err else "")


with ThreadPoolExecutor(12) as ex, open(OUT, "w") as out:
    bad = 0
    for n, rc, e in ex.map(run, names):
        if rc != 0:
            bad += 1
            out.write(json.dumps({"case": n, "error": e}) + "\n")
print(f"{SET}: {len(names)} lowered, {bad} rejected by Postgres")
