#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Run SQLWitness (An and Rigger, SIGMOD 2027) on one set's case files, on a private PostgreSQL 17.

    $TOOLS/sqlwitness-venv/bin/python -I sqlwitness_run.py SET OUT.jsonl   # T s a pair, J at once
    $TOOLS/sqlwitness-venv/bin/python -I sqlwitness_run.py --pair CASE.sql # one pair: what a worker runs

SQLWitness only refutes: it searches for a database on which the two queries differ, and runs them on
the DBMS to check. Here the DBMS is one throwaway PostgreSQL cluster on a unix socket in a temp dir,
one database per worker. Each pair is `sqlwitness.counterexample(..., dialect="postgresql")` with its
defaults (sequential search, Boolean coverage, Laplace stop at risk 0.05, NULLs, both default values
and query literals kept), random and hash seeds 0 (a pair searches the same way each run), and a
budget of what is left of T when the search starts. A pair still running at T + 2 s is killed.
With $RUNS/SET/sample.txt, only those pairs run, in its order. Rows already in OUT are skipped.

The case file's CREATE TABLEs become SQLWitness's schema and constraints. For a made-up table:

    create table "sales" ("id" INTEGER NOT NULL, "shopid" INTEGER NOT NULL, "n" INTEGER NOT NULL,
      PRIMARY KEY ("id"), FOREIGN KEY ("shopid") REFERENCES "shops" ("id"), CHECK ("n" > 0));
    -> {"TableName": "sales", "PKeys": [{"Name": "id", "Type": "integer"}],
        "FKeys": [{"FName": "shopid", "PName": "id", "PTable": <index of shops>}],
        "Others": [{"Name": "shopid", ...}, {"Name": "n", "Type": "integer"}]}
       + [{"not_null": "sales.id"}, {"not_null": "sales.shopid"}, {"not_null": "sales.n"}, {"gt": ["sales.n", 0]}]

UNIQUE (a, b) is {"distinct": [...]}; CHECK a op b|literal, IN and BETWEEN are gt/gte/lt/lte/neq/equal,
enum and domain; any other CHECK is dropped and named in `note`. SQLWitness makes its own tables from
this (INTEGER as BIGINT, NUMERIC as FLOAT, VARCHAR as VARCHAR(256)) with a table's key columns first:
they are put back in the case file's order, so `SELECT *` sees the same columns. The queries are the
case file's, unchanged.

Verdicts:
  NEQ          a database on which the results differ: as bags, or as lists under an outer ORDER BY
               (`note` says when only the order differs); `cex` is its rows
  UNKNOWN      no counterexample when the search stopped (Laplace stop, or the budget used up): no proof
  UNSUPPORTED  PostgreSQL fails a query on every database tried (SQLWitness reads a failed query as
               an empty result, so this would be a counterexample)
  ERROR        a query fails only on some databases, or a crash
  TIMEOUT      killed at T + 2 s
"""
import atexit, contextlib, datetime, decimal, json, math, os, queue, random, re, shutil, signal, \
    subprocess, sys, tempfile, threading, time

GRACE = 2.0   # seconds past T before a pair is killed
TYPES = {"INT": "integer", "DECIMAL": "numeric", "VARCHAR": "varchar", "DATE": "date", "TIME": "time",
         "BOOLEAN": "boolean"}


def statements(text):
    """The case file's statements, split at semicolons outside quotes; comment lines dropped."""
    body = "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("--"))
    out, cur, q = [], "", None
    for ch in body:
        if q:
            q = None if ch == q else q
        elif ch in "'\"`":
            q = ch
        elif ch == ";":
            out.append(cur.strip())
            cur = ""
            continue
        cur += ch
    return [s for s in out + [cur.strip()] if s]


def check(table, e, exp):
    """A CHECK as SQLWitness's constraint, or None."""
    def col(c):
        return isinstance(c, exp.Column) and f"{table}.{c.name.lower()}"

    def lit(v):
        if isinstance(v, exp.Neg):
            return -lit(v.this)
        if isinstance(v, exp.Literal):
            return v.this if v.is_string else (float(v.this) if re.search(r"[.eE]", v.this) else int(v.this))
        if isinstance(v, exp.Cast) and v.to.this.name == "DATE" and isinstance(v.this, exp.Literal):
            return datetime.date.fromisoformat(v.this.this)
        raise ValueError(v.sql())

    ops = {exp.GT: "gt", exp.GTE: "gte", exp.LT: "lt", exp.LTE: "lte", exp.NEQ: "neq", exp.EQ: "equal"}
    try:
        if type(e) in ops and col(e.this):
            return {ops[type(e)]: [col(e.this), col(e.expression) or lit(e.expression)]}
        if isinstance(e, exp.In) and col(e.this):
            return {"enum": [col(e.this), [lit(v) for v in e.expressions]]}
        if isinstance(e, exp.Between) and col(e.this):
            return {"domain": [col(e.this), lit(e.args["low"]), lit(e.args["high"])]}
    except ValueError:
        pass
    return None


def schema_of(ddl):
    """SQLWitness's schema and constraints for the CREATE TABLEs; each table's column order; what is dropped."""
    from sqlglot import exp, parse_one
    trees = [parse_one(s, read="postgres") for s in ddl]
    index = {t.this.this.name.lower(): i for i, t in enumerate(trees)}
    schema, cons, order, dropped = [], [], {}, []
    for tree in trees:
        name = tree.this.this.name.lower()
        types, pk, fks = {}, [], []
        for x in tree.this.expressions:
            if isinstance(x, exp.ColumnDef):
                c = x.name.lower()
                types[c] = TYPES.get(x.kind.this.name, x.kind.this.name.lower())
                if any(isinstance(k.kind, exp.NotNullColumnConstraint) for k in x.constraints):
                    cons.append({"not_null": f"{name}.{c}"})
            elif isinstance(x, exp.PrimaryKey):
                pk = [i.name.lower() for i in x.expressions]
            elif isinstance(x, exp.UniqueColumnConstraint):
                cons.append({"distinct": [f"{name}.{i.name.lower()}" for i in x.this.expressions]})
            elif isinstance(x, exp.ForeignKey):
                ref = x.args["reference"].this
                fks += [{"FName": c.name.lower(), "PName": p.name.lower(), "PTable": index[ref.this.name.lower()]}
                        for c, p in zip(x.expressions, ref.expressions)]
            elif isinstance(x, exp.CheckColumnConstraint) and check(name, x.this, exp):
                cons.append(check(name, x.this, exp))
            else:
                dropped.append(x.sql(dialect="postgres"))
        order[name] = list(types)
        schema.append({"TableName": name, "PKeys": [{"Name": c, "Type": types[c]} for c in pk], "FKeys": fks,
                       "Others": [{"Name": c, "Type": t} for c, t in types.items() if c not in pk]})
    return schema, cons, order, dropped


def keep_column_order(order):
    """SQLWitness's runner adds a table's key columns, then its references, then the rest: put them back."""
    from sqlalchemy import Column
    import sqlwitness.online.runner as runner
    table = runner.Table

    def ordered(name, metadata, *items, **kw):
        cols = [i for i in items if isinstance(i, Column)]
        rank = {c: n for n, c in enumerate(order.get(name, []))}
        cols.sort(key=lambda c: rank.get(c.name, len(rank)))
        return table(name, metadata, *cols, *(i for i in items if not isinstance(i, Column)), **kw)
    runner.Table = ordered


class Log:
    """SQLWitness's prints, reduced to what the verdict needs (a stream for redirect_stdout)."""

    def __init__(self):
        self.buf, self.iters, self.fails, self.err = "", 0, [0, 0], [None, None]
        self.pending, self.setup = [], None   # this iteration's failed queries' errors, query 1's first
        self.stop, self.cex_err, self.refused, self.refused_now = "", False, 0, False

    def write(self, s):
        self.buf += s
        *lines, self.buf = self.buf.split("\n")
        for l in lines:
            self.line(l)
        return len(s)

    def flush(self):
        pass

    def line(self, l):
        if "Data Generation" in l:
            self.iters, self.refused_now, self.pending = self.iters + 1, False, []
        elif l.startswith("✗ Query failed:"):
            self.pending.append(l.split(" Error: ", 1)[-1])
        elif "query failed, treating as empty result" in l:
            i = 0 if "Groundtruth" in l else 1
            self.fails[i] += 1
            self.err[i] = self.err[i] or (self.pending[0 if i == 0 else -1] if self.pending else "?")
        elif "Counterexample involves query errors" in l:
            self.cex_err = True
        elif l.startswith("✗ Failed to create tables"):
            self.setup = l
        elif l.startswith(("✗ Failed to refresh data", "✗ Failed to insert data")):
            self.refused, self.refused_now = self.refused + 1, True
        elif "Statistical termination" in l or "Termination - no coverage" in l:
            self.stop = "Laplace stop"
        elif "Hard stop" in l:
            self.stop = "hard stop (no coverage query)"
        elif "Main timeout reached" in l or "Iteration timed out" in l:
            self.stop = "budget used up"


def sql_value(v):
    if v is None:
        return "NULL"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, decimal.Decimal)):
        return str(v)
    if isinstance(v, float):
        return repr(v) if math.isfinite(v) else f"'{v}'::float8"
    if isinstance(v, datetime.datetime):
        return f"'{v.isoformat(' ')}'"
    if isinstance(v, (datetime.date, datetime.time)):
        return f"'{v.isoformat()}'"
    return "'" + str(v).replace("'", "''") + "'"


def ident(n):
    return '"' + n.replace('"', '""') + '"'


def inserts(data, order):
    """SQLWitness's database ({table: [columns, row, ...]}) as one INSERT a row, tables in DDL order."""
    out = []
    for t in order:
        cols, *rows = data.get(t) or [[]]
        out += [f"INSERT INTO {ident(t)} ({', '.join(map(ident, cols))}) VALUES ({', '.join(map(sql_value, r))});"
                for r in rows]
    return out


def one(path):
    """One pair: SQLWitness's answer as a JSON line on stdout (seconds are the parent's)."""
    deadline = float(os.environ["SW_DEADLINE"])
    stmts = statements(open(path).read())
    ddl = [s for s in stmts if re.match(r"(?i)create\s+table\b", s)]
    if len(stmts) != len(ddl) + 2:
        return {"verdict": "UNSUPPORTED", "note": f"{len(stmts) - len(ddl)} statements after the tables, not 2"}
    q1, q2 = stmts[-2:]
    schema, cons, order, dropped = schema_of(ddl)
    note = [f"dropped {d}" for d in dropped]
    import sqlwitness
    keep_column_order(order)
    # under an outer ORDER BY SQLWitness compares the results as lists: note when only the order differs
    order_only, ordered_eq = [], sqlwitness._results_equal_ordered_normalized

    def watched(r1, r2, *a, **kw):
        eq = ordered_eq(r1, r2, *a, **kw)
        order_only.append(not eq and sqlwitness._results_equal_normalized(r1, r2))
        return eq
    sqlwitness._results_equal_ordered_normalized = watched
    log = Log()
    random.seed(0)
    with contextlib.redirect_stdout(log):
        refuted, data, _, _ = sqlwitness.counterexample(
            schema, cons, q1, q2, timeout=max(deadline - time.time(), 0.01), dialect="postgresql")
    log.write("\n")
    it = f"{log.iters} iterations"
    failed = [i for i in (0, 1) if log.fails[i]]
    always = [i for i in failed if log.fails[i] == log.iters]
    why = "; ".join(f"query {i + 1} fails on PostgreSQL in {log.fails[i]} of {it}: {log.err[i]}" for i in failed)
    if log.setup:
        return {"verdict": "ERROR", "note": "; ".join([log.setup] + note)}
    if refuted and log.cex_err:
        # a failed query counts as an empty result in SQLWitness: no counterexample of ours
        return {"verdict": "UNSUPPORTED" if always else "ERROR", "note": "; ".join([why] + note)}
    if refuted and log.refused_now:
        return {"verdict": "ERROR", "note": "; ".join(["PostgreSQL refused the counterexample's rows"] + note)}
    if refuted:
        if order_only and order_only[-1]:
            note.insert(0, "the results differ only in row order (an outer ORDER BY: compared as lists)")
        return {"verdict": "NEQ", "cex": inserts(data, order), "note": "; ".join([f"found in {it}"] + note)}
    if always:
        return {"verdict": "UNSUPPORTED", "note": "; ".join([why] + note)}
    if log.iters == 0 and q1.strip() == q2.strip():
        return {"verdict": "UNKNOWN", "note": "; ".join(["the same query twice: no search"] + note)}
    head = f"no counterexample in {it}: {log.stop or 'search ended'}"
    if log.refused:
        head += f"; PostgreSQL refused the rows of {log.refused} of {it}"
    return {"verdict": "UNKNOWN", "note": "; ".join([head] + ([why] if why else []) + note)}


# ---- the set: a cluster, J workers, one child process a pair ----

STOP = threading.Event()
LIVE = set()   # pids of running pairs


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, capture_output=True, text=True, **kw)


def start_pg(n, t):
    pg = os.environ["PG_BIN"]
    tmp = tempfile.mkdtemp(prefix="sqlwitness-")
    data, sock = os.path.join(tmp, "data"), os.path.join(tmp, "s")
    os.mkdir(sock)
    run([f"{pg}/initdb", "-D", data, "-U", "postgres", "--no-sync", "-E", "UTF8", "--locale=C"])
    # a killed pair's backend notices within 1 s; no statement outlives a pair
    opts = (f"-k {sock} -c listen_addresses='' -c fsync=off -c max_connections={20 + 8 * n} "
            f"-c client_connection_check_interval=1000 -c statement_timeout={int((t + GRACE + 10) * 1000)}")
    run([f"{pg}/pg_ctl", "-D", data, "-w", "-l", os.path.join(tmp, "log"), "-o", opts, "start"])

    def stop():
        for pid in list(LIVE):
            with contextlib.suppress(OSError):
                os.killpg(pid, signal.SIGKILL)
        subprocess.run([f"{pg}/pg_ctl", "-D", data, "-m", "immediate", "stop"], capture_output=True)
        shutil.rmtree(tmp, ignore_errors=True)
    atexit.register(stop)
    for i in range(n):
        psql(sock, f"CREATE DATABASE w{i}")
    return sock


def psql(sock, sql):
    run([f"{os.environ['PG_BIN']}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-v", "ON_ERROR_STOP=1",
         "-d", "postgres", "-c", sql])


def pair(path, slot, sock, t):
    # -I but for a fixed hash seed (-E would drop it): with random.seed(0), a pair's search is the same each run
    env = {k: v for k, v in os.environ.items() if not k.startswith("PYTHON")}
    env.update(PYTHONHASHSEED="0", SQLWITNESS_POSTGRES_URL=f"postgresql+psycopg2://postgres@/w{slot}?host={sock}",
               SW_DEADLINE=repr(time.time() + t))
    t0 = time.time()
    p = subprocess.Popen([sys.executable, "-s", "-P", os.path.abspath(__file__), "--pair", path], env=env, text=True,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    LIVE.add(p.pid)
    try:
        so, se = p.communicate(timeout=t + GRACE)
    except subprocess.TimeoutExpired:
        with contextlib.suppress(OSError):
            os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        r = {"verdict": "TIMEOUT", "seconds": time.time() - t0, "note": f"killed at {t + GRACE:g} s"}
        with contextlib.suppress(subprocess.CalledProcessError):   # a fresh database: no killed search's tables
            psql(sock, f"DROP DATABASE w{slot} WITH (FORCE)")
            psql(sock, f"CREATE DATABASE w{slot}")
    else:
        lines = [l for l in so.splitlines() if l.startswith("{")]
        errs = [l for l in se.splitlines() if l.strip()]
        r = json.loads(lines[-1]) if lines else {
            "verdict": "ERROR", "note": f"exit {p.returncode}: {errs[-1] if errs else 'no output'}"}
    finally:
        LIVE.discard(p.pid)
    secs = round(r.get("seconds", time.time() - t0), 3)
    return {"verdict": r["verdict"], "k": None, "seconds": secs, "cex": r.get("cex"), "note": r.get("note", "")}


def main():
    if sys.argv[1] == "--pair":
        try:
            r = one(sys.argv[2])
        except Exception as e:  # the tool, or the schema, crashed
            r = {"verdict": "ERROR", "note": (f"{type(e).__name__}: {e}".splitlines() or ["?"])[0]}
        sys.__stdout__.write(json.dumps(r) + "\n")
        sys.__stdout__.flush()
        os._exit(0)   # SQLWitness's engines and pools need no orderly exit
    set_, out = sys.argv[1:3]
    t, j = float(os.environ["T"]), int(os.environ["J"])
    root, sample = f"{os.environ['CASES_ROOT']}/{set_}", f"{os.environ['RUNS']}/{set_}/sample.txt"
    src = sample if os.path.exists(sample) else f"{root}/manifest.jsonl"
    cases = [l.strip() if src == sample else json.loads(l)["case"] for l in open(src) if l.strip()]
    good = []
    if os.path.exists(out):
        for l in open(out):
            with contextlib.suppress(ValueError, KeyError):
                good.append((json.loads(l)["case"], l if l.endswith("\n") else l + "\n"))
        with open(out, "w") as w:   # without a line an interrupted run cut short
            w.writelines(l for _, l in good)
    done = {c for c, _ in good}
    todo = queue.Queue()
    for c in cases:
        if c not in done:
            todo.put(c)
    print(f"sqlwitness {set_}: {len(cases)} pairs, {len(done)} done, {todo.qsize()} to run, T={t:g} s, J={j}",
          file=sys.stderr, flush=True)
    if todo.empty():
        return
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    sock = start_pg(j, t)
    lock, w, t0 = threading.Lock(), open(out, "a"), time.time()

    def worker(slot):
        while not STOP.is_set():
            try:
                case = todo.get_nowait()
            except queue.Empty:
                return
            r = pair(f"{root}/cases/{case}", slot, sock, t)
            if STOP.is_set():
                return   # killed by the stop, not by the limit
            with lock:
                w.write(json.dumps({"case": case, **r}) + "\n")
                w.flush()
                print(f"{case} {r['verdict']} {r['seconds']}s {r['note'][:200]}", file=sys.stderr, flush=True)

    threads = [threading.Thread(target=worker, args=(i,), daemon=True) for i in range(j)]
    try:
        for th in threads:
            th.start()
        for th in threads:
            while th.is_alive():
                th.join(0.5)
    finally:
        STOP.set()
    print(f"sqlwitness {set_}: this run {time.time() - t0:.0f} s", file=sys.stderr, flush=True)


if __name__ == "__main__":
    main()
