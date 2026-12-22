#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""ParSEval's `disprove` on every pair of a set, on a private PostgreSQL 17, into $RUNS/SET/parseval.jsonl.

    $PARSEVAL_PY -I parseval_run.py SET        # J pairs at once, T s a pair; resumes
    $PARSEVAL_PY -I parseval_run.py --one CASE.sql URL   # one pair, a JSON line (internal)

Each pair runs in a fresh process, killed with its children at T + GRACE s: ParSEval 1.1.0 has no
time limit of its own. It reads the case file as it is: its CREATE TABLEs are ParSEval's schema and
its two queries go to `disprove` unchanged, all in the dialect "postgres", with the cluster as
`disprove`'s connection. ParSEval then runs both queries on the empty database, and loads each
counterexample it finds into the server, where the two queries' rows decide it. Each of its runs
there is in a schema of its own, inside a transaction that is rolled back, so a pair leaves
nothing; a killed pair's statement, if one still runs, is ended by the worker's name. A made-up
line:

    {"case": "all/00012.sql", "verdict": "NEQ", "k": null, "seconds": 1.9,
     "cex": ["INSERT INTO \"shops\" (\"id\", \"city\") VALUES (1, 'a');"], "note": ""}

ParSEval names a table of PostgreSQL's with its schema, `"public"."shops"`. The row has it without,
as every runner here writes a table: the replay loads the rows on the engine that judges the set,
which for LeetCode is MySQL, and respells the names for it (witnesses.py).

Its verdicts, here:

| ParSEval                                                                  | here                                          |
|---------------------------------------------------------------------------|-----------------------------------------------|
| NEQ                                                                       | NEQ; cex its INSERTs ([]: the empty database) |
| UNKNOWN: no counterexample found                                          | UNKNOWN, never EQ: it only refutes            |
| UNKNOWN: Postgres gives both queries the same rows on every difference it |                                               |
|   found, or a query fails on its database                                 | UNKNOWN                                       |
| UNKNOWN: "not translated", SQL it gives no meaning                        | UNSUPPORTED                                   |
| SYNTAX_ERROR: a query does not parse, is not one statement, names what    |                                               |
|   the schema lacks, or Postgres rejects it on empty tables                | UNSUPPORTED                                   |
| SchemaError, DDLError: it cannot read the schema, or Postgres rejects it  | UNSUPPORTED                                   |
| no answer in T s                                                          | TIMEOUT, as is any answer after T s           |

Two ways its NEQ can be a database on which the queries of the case file agree; the replay, which
runs the case file's text and compares bags, is what tells:

- Where both queries order their rows it compares the results as lists, and Postgres's own order
  decides: ties in the sort key can give a NEQ whose results are equal as bags. The note then says
  "the results differ only in row order".
- An ORDER BY and LIMIT that both queries end in is set aside before it compares them
  (`without_shared_ranking`). The rows it compares are then not the rows of the queries as written:
  two queries that both end in `FETCH NEXT 0 ROWS ONLY` have equal results whatever comes before.
"""
import concurrent.futures, json, os, queue, re, shutil, signal, subprocess, sys, tempfile, threading, time

GRACE = 2.0   # s past T before a pair's process is killed
COMMIT = "4565851417cad848d2b8a4bb6951a130644b3b06"   # ParSEval v1.1.0: setup.sh clones it, run_parseval.sh asks for it


def split(text, comments=True):
    """The statements of a case file, `;`-separated, outside quotes; `--` lines dropped, unless not `comments`."""
    if comments:
        text = "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("--"))
    out, cur, quote = [], [], None
    for ch in text:
        if quote:
            quote = None if ch == quote else quote   # '' and "" reopen at once
        elif ch in "'\"`":
            quote = ch
        elif ch == ";":
            out.append("".join(cur).strip()); cur = []
            continue
        cur.append(ch)
    out.append("".join(cur).strip())
    return [s for s in out if s]


def unqualified(insert):
    """An INSERT of ParSEval's with its table named without PostgreSQL's default schema; values are not read."""
    return re.sub(r'^(INSERT\s+INTO\s+)"?public"?\.', r"\1", insert, flags=re.I)


def first(s):
    s = str(s).strip()
    return s.splitlines()[0][:300] if s else ""


def one(case, url):
    """One pair: ParSEval's answer as {"verdict", "cex", "note"}."""
    sys.path.insert(0, os.path.join(os.environ["PARSEVAL_DIR"], "src"))
    from parseval import DDLError, SchemaError, disprove

    stmts = split(open(case).read())
    ddl = [s for s in stmts if re.match(r"create\s+table\b", s, re.I)]
    queries = [s for s in stmts if s not in ddl]
    if len(queries) != 2:
        return {"verdict": "ERROR", "cex": None, "note": f"{len(queries)} queries in the case file"}
    try:
        r = disprove(*queries, ";\n".join(ddl), "postgres", url)
    except (SchemaError, DDLError) as e:
        return {"verdict": "UNSUPPORTED", "cex": None, "note": f"{type(e).__name__}: {first(e)}"}
    reason = first(r.error or "")
    if r.verdict == "NEQ":
        # both queries order their rows, so it compares lists: ties in the sort key can order rows two ways
        rows = r.proof.results
        same_bag = rows is not None and sorted(map(repr, rows[0])) == sorted(map(repr, rows[1]))
        return {"verdict": "NEQ", "cex": [unqualified(i) + ";" for i in split(r.proof.inserts, comments=False)],
                "note": "the results differ only in row order" if same_bag else ""}
    if r.verdict == "SYNTAX_ERROR" or reason.startswith("not translated"):
        return {"verdict": "UNSUPPORTED", "cex": None, "note": reason}
    return {"verdict": "UNKNOWN", "cex": None, "note": reason or f"parseval said {r.verdict}"}


def cluster():
    """A throwaway PostgreSQL 17 on a unix socket, as bench/compare's PostgreSQL engine starts one: a worker's URL of
    it, and how to stop it, to end a worker's statements and to list what ParSEval's runs left."""
    pg = os.environ["PG_BIN"]
    tmp = tempfile.mkdtemp(prefix="parseval-")
    data, sock = os.path.join(tmp, "data"), os.path.join(tmp, "s")
    os.mkdir(sock)
    subprocess.run([f"{pg}/initdb", "-D", data, "-U", "postgres", "--no-sync", "-E", "UTF8", "--locale=C"],
                   check=True, capture_output=True)
    subprocess.run([f"{pg}/pg_ctl", "-D", data, "-w", "-l", os.path.join(tmp, "log"), "-o",
                    f"-k {sock} -c listen_addresses='' -c fsync=off -c max_connections=200", "start"],
                   check=True, capture_output=True)

    def stop():
        subprocess.run([f"{pg}/pg_ctl", "-D", data, "-m", "immediate", "stop"], capture_output=True)
        shutil.rmtree(tmp, ignore_errors=True)

    def psql(sql):
        return subprocess.run([f"{pg}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-At", "-d", "postgres", "-c", sql],
                              capture_output=True, text=True).stdout.split()

    def end(tag):
        """End what a killed pair of worker `tag` still runs on the server: its transaction is rolled back with it."""
        psql(f"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = 'parseval_{tag}'")

    def left():
        """The schemas of ParSEval's runs that are still there: none, unless a run of its was committed."""
        return psql("SELECT nspname FROM pg_namespace WHERE nspname LIKE 'parseval\\_%'")

    # a worker's connections carry its name, which `end` finds them by
    return (lambda tag: f"postgresql://postgres@/postgres?host={sock}&application_name=parseval_{tag}"), stop, end, left


def run(set_):
    root, runs = os.environ["CASES_ROOT"], os.environ["RUNS"]
    T, J = float(os.environ["T"]), int(os.environ["J"])
    cases = os.environ.get("CASES") or f"{root}/{set_}/cases"
    out = f"{runs}/{set_}/parseval.jsonl"
    os.makedirs(os.path.dirname(out), exist_ok=True)
    done = set()
    if os.path.exists(out):
        for l in open(out):
            try:
                done.add(json.loads(l)["case"])
            except ValueError:
                pass   # a line cut off by an interrupted run
    todo = [c for c in (json.loads(l)["case"] for l in open(f"{root}/{set_}/manifest.jsonl"))
            if c not in done and os.path.exists(f"{cases}/{c}")]
    print(f"parseval {set_}: {len(done)} done, {len(todo)} to run, T={T:g}s, J={J}", file=sys.stderr, flush=True)
    if not todo:
        return
    url, stop, end, left = cluster()
    tags, lock = queue.Queue(), threading.Lock()
    for w in range(J):
        tags.put(f"w{w}")

    def pair(c):
        tag = tags.get()
        try:
            t0 = time.time()
            p = subprocess.Popen([sys.executable, "-I", os.path.abspath(__file__), "--one", f"{cases}/{c}", url(tag)],
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
            try:
                so, se = p.communicate(timeout=T + GRACE)
                killed = False
            except subprocess.TimeoutExpired:
                try:   # the pair's process group may be gone already (macOS then says EPERM)
                    os.killpg(p.pid, signal.SIGKILL)
                except OSError:
                    p.kill()
                so, se = p.communicate()
                killed = True
            secs = round(time.time() - t0, 3)
            if killed:
                end(tag)
                row = {"verdict": "TIMEOUT", "cex": None, "note": f"killed at {T + GRACE:g}s"}
            else:
                try:
                    row = json.loads(so.strip().splitlines()[-1])
                except (ValueError, IndexError):
                    err = se.strip().splitlines()
                    row = {"verdict": "ERROR", "cex": None, "note": first(err[-1] if err else f"exit {p.returncode}")}
                if secs > T and row["verdict"] != "TIMEOUT":
                    row = {"verdict": "TIMEOUT", "cex": None,
                           "note": f"over {T:g}s: parseval said {row['verdict']} ({row['note']})"}
            row = {"case": c, "verdict": row["verdict"], "k": None, "seconds": secs, "cex": row["cex"],
                   "note": row["note"]}
            with lock, open(out, "a") as w:
                w.write(json.dumps(row, ensure_ascii=False) + "\n")
        finally:
            tags.put(tag)

    t0 = time.time()
    try:
        with concurrent.futures.ThreadPoolExecutor(J) as ex:
            for f in [ex.submit(pair, c) for c in todo]:
                f.result()
        rest = left()
        if rest:
            print(f"parseval {set_}: {len(rest)} schemas of its runs are left on the server: {rest[:3]}", file=sys.stderr)
    finally:
        stop()
    print(f"parseval {set_}: {len(todo)} pairs in {time.time() - t0:.0f}s", file=sys.stderr, flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "--one":
        try:
            res = one(sys.argv[2], sys.argv[3])
        except Exception as e:  # a crash of the tool: its first line
            res = {"verdict": "ERROR", "cex": None, "note": f"{type(e).__name__}: {first(e)}"}
        print(json.dumps(res, ensure_ascii=False, default=str))
    else:
        run(sys.argv[1])
