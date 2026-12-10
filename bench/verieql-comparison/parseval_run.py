#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""ParSEval's `disprove` on every pair of a set, on a private PostgreSQL 17, into $RUNS/SET/parseval.jsonl.

    $PARSEVAL_PY -I parseval_run.py SET        # J pairs at once, T s a pair; resumes
    $PARSEVAL_PY -I parseval_run.py --one CASE.sql DEADLINE URL TAG   # one pair, a JSON line (internal)

Each pair runs in a fresh process, killed with its children at T + GRACE s. It reads the case file as
it is: its CREATE TABLEs are ParSEval's schema (dialect "postgres"), its two queries go to `disprove`
unchanged. `disprove` runs both queries on the empty database, then generates a database for each
query (q1 gets half the time left, q2 the rest; T in all) and runs both queries on every version
of it, each in a scratch database of the cluster. A made-up line:

    {"case": "all/00012.sql", "verdict": "NEQ", "k": null, "seconds": 1.9,
     "cex": ["INSERT INTO \\"shops\\" (\\"id\\", \\"city\\") VALUES (1, 'a');"],
     "note": "q1's database tells them apart"}

Its verdicts, here:

| ParSEval                                                 | here                                      |
|----------------------------------------------------------|-------------------------------------------|
| NEQ                                                      | NEQ; cex the database ([]: the empty one) |
| EQ: no generated database tells them apart               | UNKNOWN, never EQ: it only refutes        |
| TIMEOUT                                                  | TIMEOUT, as is any answer after T s       |
| SYNTAX_ERROR: Postgres rejects a query on empty tables   | UNSUPPORTED                               |
| UNKNOWN: sqlglot cannot parse a query, or both refused   | UNSUPPORTED                               |
| UNKNOWN, any other (no rows, no database generated, ...) | UNKNOWN                                   |

When both queries ORDER BY, it compares results as lists: ties in the sort key can give a NEQ
whose results are equal as bags. The note then ends "the results differ only in row order".
"""
import concurrent.futures, json, os, queue, re, shutil, signal, subprocess, sys, tempfile, threading, time

GRACE = 2.0   # s past T before a pair's process is killed


def split(text):
    """The statements of a case file, `;`-separated, outside quotes; `--` lines dropped."""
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


def literal(v):
    """A PostgreSQL literal for a value of a ParSEval database."""
    import datetime, decimal
    if v is None:
        return "NULL"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, decimal.Decimal)):
        return str(v)
    if isinstance(v, float):
        return repr(v)
    if isinstance(v, datetime.datetime):
        return f"'{v.isoformat(sep=' ')}'"
    if isinstance(v, (datetime.date, datetime.time)):
        return f"'{v.isoformat()}'"
    if type(v).__name__ == "IntervalValue":
        return f"'{v.months} mons {v.days} days {v.microseconds} microseconds'"
    return "'" + str(v).replace("'", "''") + "'"


def inserts(instance):
    q = lambda name: '"' + name.replace('"', '""') + '"'
    out = []
    for table in instance.catalog.tables():
        name = ".".join(q(p.text) for p in table.name.parts)
        cols = ", ".join(q(b.name.text) for b in table.columns)
        out += [f"INSERT INTO {name} ({cols}) VALUES ({', '.join(map(literal, row))});"
                for row in instance.rows(table.relation)]
    return out


def first(s):
    s = str(s).strip()
    return s.splitlines()[0][:300] if s else ""


def one(case, deadline, url, tag):
    """One pair: ParSEval's answer as {"verdict", "cex", "note"}."""
    sys.path.insert(0, os.path.join(os.environ["PARSEVAL_DIR"], "src"))
    from dataclasses import replace
    import parseval.db_manager as dbm
    import parseval.main as pm
    from parseval import GenerationConfig, Verdict, disprove
    from parseval.errors import SubEqError

    # scratch databases are named after the worker, so the runner can drop what a killed pair left
    uuid4 = dbm.uuid4
    dbm.uuid4 = lambda: type("U", (), {"hex": f"{tag}_{uuid4().hex}"})()
    refused = []   # queries the generator refuses
    generations = [2]
    generate = pm.generate

    def budgeted(sql, catalog, *, config=None, on_instance=None):
        """ParSEval's `generate` with its time limit: half the pair's time left for q1, the rest for q2."""
        n, generations[0] = generations[0], generations[0] - 1
        config = replace(config, time_limit_s=max(0.0, deadline - time.time()) / max(n, 1))
        try:
            result = generate(sql, catalog, config=config, on_instance=on_instance)
        except SubEqError:
            refused.append(sql)
            raise
        if result.unsupported:
            refused.append(sql)
        return result

    pm.generate = budgeted
    stmts = split(open(case).read())
    ddl = [s for s in stmts if re.match(r"create\s+table\b", s, re.I)]
    queries = [s for s in stmts if s not in ddl]
    if len(queries) != 2:
        return {"verdict": "ERROR", "cex": None, "note": f"{len(queries)} queries in the case file"}
    T = float(os.environ["T"])
    try:
        r = disprove(*queries, ";\n".join(ddl), url, "postgres", config=GenerationConfig(), timeout_s=T)
    except SubEqError as e:
        return {"verdict": "UNSUPPORTED", "cex": None, "note": first(e)}
    reason = first(r.reason or "")
    if r.verdict is Verdict.NEQ:
        note = reason
        for i, res in enumerate(r.results or (), 1):
            if isinstance(res, str):
                note += f"; q{i} fails on it: {first(res)}"
        # both queries ORDER BY, so it compares lists: ties in the sort key can order rows two ways
        if r.results and not pm.differ(*r.results, ordered=False):
            note += "; the results differ only in row order"
        return {"verdict": "NEQ", "cex": inserts(r.counterexample), "note": note}
    if r.verdict is Verdict.EQ:
        return {"verdict": "UNKNOWN", "cex": None, "note": "parseval EQ: no generated database tells them apart"}
    if r.verdict is Verdict.TIMEOUT:
        return {"verdict": "TIMEOUT", "cex": None, "note": reason}
    if r.verdict is Verdict.SYNTAX_ERROR or reason.startswith("the queries do not parse") or len(refused) == 2:
        return {"verdict": "UNSUPPORTED", "cex": None, "note": reason}
    return {"verdict": "UNKNOWN", "cex": None, "note": reason}


def cluster():
    """A throwaway PostgreSQL 17 on a unix socket, as bench/compare's PostgreSQL engine starts one; its SQLAlchemy URL."""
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

    def drop(tag):
        """Drop the scratch databases a killed pair of worker `tag` left."""
        psql = [f"{pg}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-At", "-d", "postgres"]
        sql = f"SELECT datname FROM pg_database WHERE datname LIKE 'parseval_{tag}_%'"
        names = subprocess.run(psql + ["-c", sql], capture_output=True, text=True).stdout.split()
        for n in names:
            subprocess.run(psql + ["-c", f'DROP DATABASE IF EXISTS "{n}" WITH (FORCE)'], capture_output=True)

    return f"postgresql://postgres@/postgres?host={sock}", stop, drop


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
    url, stop, drop = cluster()
    tags, lock = queue.Queue(), threading.Lock()
    for w in range(J):
        tags.put(f"w{w}")

    def pair(c):
        tag = tags.get()
        try:
            t0 = time.time()
            p = subprocess.Popen([sys.executable, "-I", os.path.abspath(__file__), "--one", f"{cases}/{c}",
                                  str(t0 + T), url, tag], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 text=True, start_new_session=True)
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
                drop(tag)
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
    finally:
        stop()
    print(f"parseval {set_}: {len(todo)} pairs in {time.time() - t0:.0f}s", file=sys.stderr, flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "--one":
        case, deadline, url, tag = sys.argv[2], float(sys.argv[3]), sys.argv[4], sys.argv[5]
        try:
            res = one(case, deadline, url, tag)
        except Exception as e:  # a crash of the tool: its first line
            res = {"verdict": "ERROR", "cex": None, "note": f"{type(e).__name__}: {first(e)}"}
        print(json.dumps(res, ensure_ascii=False, default=str))
    else:
        run(sys.argv[1])
