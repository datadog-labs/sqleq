#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Every solver on every set with results: one answer per pair and solver, the truth, tables, cactus data.

    python3 -I compare.py [TIMEOUT_S] > summary.txt      # writes ../data/summary.json and ../data/cactus.json

The sets are those of ALL_SETS that $RUNS has a directory for and $CASES_ROOT a manifest of, whatever
the run's $SETS: SQLution's sets, run into a WORK that holds VeriEQL's, join them on the page.

Answers (each tool's own words mapped onto these):
  proved      the tool claims the two queries are equivalent (unsat)
  refuted     the tool claims they differ, with a counterexample (sat)
  bounded     no counterexample with at most k rows a table (VeriEQL, cvc5-bounded): no proof
  unknown     the tool gave up without a claim (no proof found, not provable, a candidate model)
  timeout     no answer within the budget; a claim that took longer than the budget counts here
  unsupported the tool, or its front end, refuses the pair
  error       a crash or an internal error

Truth, as the engine that judges the set sees it (suite_engine.py: MySQL 8.4 for LeetCode,
PostgreSQL 17 for the others; bench/compare replays every counterexample there):
  differ      a sqleq-fuzz counterexample, or a counterexample of any solver that, replayed under
              the pair's schema (CHECKs, keys and FKs included), gives two results the engine finds
              to be different bags
  vonly       VeriEQL answered NEQ but its counterexample confirms nothing on the engine (a query
              the engine rejects, two results it cannot compare, rows it cannot load, a result
              that changes with the order the rows are stored in): different per VeriEQL alone
  rejects     a pair with a query the engine rejects even on empty tables, or whose file is not
              two single queries: nothing can refute it there, so a proof of it is unconfirmed
  A proof of a `differ` pair is wrong. A pair counts as unsat when some tool proves it and it is
  none of `differ`, `vonly` and `rejects`.

Labels: SQLution's sets carry their source's claim, EQ or NEQ (manifest.jsonl). It is checked against
the answers apart, as `labels`, and never enters the truth.
"""
import csv, json, os, sys
from collections import Counter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import suite_engine   # noqa: E402

T = float(sys.argv[1]) if len(sys.argv) > 1 else 10.0
RUNS = os.environ["RUNS"]            # set by config.sh
DATA = os.environ["DATA"]
CASES_ROOT = os.environ["CASES_ROOT"]
ALL_SETS = ["literature", "calcite", "leetcode", "spider", "sparksql", "sparksql_eq"]   # VeriEQL's, SQLution's
SETS = [s for s in ALL_SETS if os.path.isdir(f"{RUNS}/{s}") and os.path.exists(f"{CASES_ROOT}/{s}/manifest.jsonl")]
# tools with a runner of their own (run_TOOL.sh), each writing $RUNS/SET/TOOL.jsonl in one format:
# {"case", "verdict": EQ|NEQ|BOUNDED|UNKNOWN|TIMEOUT|UNSUPPORTED|ERROR, "k", "seconds", "cex", "note"}
TOOLS = ["polygon", "sqlution", "sqlwitness", "parseval"]
# sqleq_qed, the QED prover on sqleq's frontend, is a solver no run has any more (sqleq-check has
# no QED prover): it stays in these lists for the runs that have its rows, and counts in no other
SOLVERS = ["sqlsolver_original", "sqleq_sqlsolver", "qed_original", "sqleq_qed",
           "sqleq_cvc5", "sqleq_cvc5_bounded", "verieql"] + TOOLS + [
           "sqleq_cvc5_nocons", "sqleq_cvc5_bounded_nocons"]   # the last two: a cvc5 run without CHECK/FK, if there is one
# the replay of each solver's own counterexamples
OWN_REPLAY = {"verieql": "verieql", "sqleq_cvc5": "cvc5", "sqleq_cvc5_bounded": "cvc5-bounded",
              "sqleq_cvc5_nocons": "cvc5-nocons", "sqleq_cvc5_bounded_nocons": "cvc5-bounded-nocons",
              **{t: t for t in TOOLS}}
CLASSES = ["proved", "refuted", "bounded", "unknown", "timeout", "unsupported", "error", "missing"]
# every pair, once per solver, by what came of it: a correct proof, a confirmed counterexample, a wrong
# answer, an answer nothing can check, no answer (timeout, gave up, no cex <= k, error), or refused
OUTCOMES = ["proved", "refuted", "wrong", "unconfirmed", "unsolved", "rejected"]
# solvers taken together: a pair counts by the best outcome any of them reaches (OUTCOMES order)
# (a label counts the members a run has: "All eleven solvers", "The other seven tools")
GROUPS = [("all", "All {n} solvers", ["sqlsolver_original", "sqleq_sqlsolver", "qed_original", "sqleq_qed",
                                       "sqleq_cvc5", "sqleq_cvc5_bounded", "verieql"] + TOOLS),
          ("sqleq", "sqleq's {n} solvers", ["sqleq_sqlsolver", "sqleq_qed", "sqleq_cvc5", "sqleq_cvc5_bounded"]),
          ("others", "The other {n} tools", ["sqlsolver_original", "qed_original", "verieql"] + TOOLS)]
WORDS = "zero one two three four five six seven eight nine ten eleven twelve".split()
TOOL_ANSWER = {"EQ": "proved", "NEQ": "refuted", "BOUNDED": "bounded", "UNKNOWN": "unknown", "TIMEOUT": "timeout",
               "UNSUPPORTED": "unsupported", "ERROR": "error"}


# bench/compare's outcomes of a replay (lib/engines/base.py), in the words the tables below use
REPLAY = {"differ": "differ", "equal": "equal", "differ-in-order": "order-only",
          "breaks-constraint": "breaks-schema", "query-fails": "query-fails", "incomparable": "incomparable",
          "nondeterministic": "nondeterministic", "not-loadable": "not-replayable", "schema-fails": "not-replayable",
          "no-case": "not-replayable", "harness-error": "not-replayable",
          # the words of replay files written before bench/compare replayed them
          "breaks-schema": "breaks-schema", "not-replayable": "not-replayable"}
# a replay that confirms nothing either way
UNCHECKED = {"query-fails", "incomparable", "not-replayable", "nondeterministic"}


def jl(p):
    return [json.loads(l) for l in open(p) if l.strip()] if os.path.exists(p) else []


def engine(set_):
    """(name, label) of the engine that judges the set: the label has the version it ran at, if it ran."""
    name = suite_engine.engine_of(set_)
    meta = f"{RUNS}/{set_}/engine-accepts.jsonl.meta.json"
    version = json.load(open(meta)).get("version") if os.path.exists(meta) else None
    return name, suite_engine.NAMES[name] + (f" {version}" if version else "")


def key(set_, name):
    name = name if name.endswith(".sql") else name + ".sql"
    return name if set_ == "leetcode" or name.startswith("all/") else "all/" + os.path.basename(name)


def sqleq_rows(set_, axis):
    return {key(set_, r["name"]): r for r in jl(f"{RUNS}/{set_}/{axis}.jsonl")}


def lowered(r):
    return bool(r.get("lowered"))


def rows_alone(word, r):
    """The answer of a proof whose word ends in `-unordered`, or None for any other word: sqleq
    proved the same rows and does not show their order the same. The engines compare two results
    in order only where both queries end in an `ORDER BY` (../compare/lib/engines/base.py), so the
    reason `one-side` (one query ends in one, the other in none) is a proof of all they compare,
    and any other reason is not."""
    if not isinstance(word, str) or not word.endswith("-unordered"):
        return None
    order = r.get("order")
    return "proved" if isinstance(order, dict) and order.get("reason") == "one-side" else "unknown"


def keyed(r):
    """Whether the row's plan carries the values the two queries sort by as columns (sqleq-check's
    finding `keys`): a proof of it is of the two lists, and a model of it may differ in a sort key
    alone, which is no difference in what the two queries return."""
    order = r.get("order")
    return isinstance(order, dict) and order.get("finding") == "keys"


def ans_sqleq_solver(r):
    if not lowered(r):
        return "unsupported", None
    b = r.get("s_bucket")
    a = rows_alone(b, r) or {"proved": "proved", "proved-literal": "proved", "no-proof": "unknown", "timeout": "timeout",
                             "unsupported": "unsupported"}.get(b, "error")
    return a, (r.get("lower_wall") or 0) + (r.get("s_ms") or 0) / 1000


def ans_qed(r):
    """A row of sqleq_qed, in a run from when sqleq-check had the QED prover."""
    if not lowered(r):
        return "unsupported", None
    s = r.get("status")
    a = rows_alone(s, r) or {"provable": "proved", "unprovable": "unknown", "timeout": "timeout",
                             "refused": "unsupported"}.get(s, "error")
    return a, (r.get("lower_wall") or 0) + (r.get("prove_wall") or 0)


def ans_cvc5(r):
    if not lowered(r):
        return "unsupported", None
    b, note = r.get("c_bucket"), r.get("c_note") or ""
    if rows_alone(b, r):
        a = rows_alone(b, r)
    elif b in ("proved", "proved-literal"):
        a = "proved"
    elif b == "model":
        a = "unknown" if keyed(r) else "refuted"
    elif b == "timeout" or note.startswith("TIMEOUT"):
        a = "timeout"
    elif b in ("no-proof", "unknown"):
        a = "unknown"
    elif b == "unsupported":
        a = "unsupported"
    else:
        a = "error"
    return a, (r.get("lower_wall") or 0) + float(r.get("c_ms") or 0) / 1000


def bounded_k(r):
    raw = r.get("b_raw")
    return raw.get("bound") if isinstance(raw, dict) else None


def ans_bounded(r):
    if not lowered(r):
        return "unsupported", None
    b = r.get("b_bucket")
    k = bounded_k(r)
    if b == "model":
        a = "unknown" if keyed(r) else "refuted"
    elif rows_alone(b, r):
        a = rows_alone(b, r)
    elif b == "proved-literal":
        a = "proved"
    elif b == "no-model":
        a = "bounded"
    elif b in ("timeout", "unknown"):
        a = "bounded" if (k or 0) >= 1 else ("timeout" if b == "timeout" else "unknown")
    elif b == "unsupported":
        a = "unsupported"
    else:
        a = "error"
    return a, (r.get("lower_wall") or 0) + float(r.get("b_ms") or 0) / 1000


def load(set_):
    """{solver: {case: (answer, seconds, extra)}}"""
    A = {}
    for solver, axis, f in [("sqleq_sqlsolver", "sqleq-solver", ans_sqleq_solver), ("sqleq_qed", "qed", ans_qed),
                            ("sqleq_cvc5", "cvc5", ans_cvc5), ("sqleq_cvc5_bounded", "cvc5-bounded", ans_bounded),
                            ("sqleq_cvc5_nocons", "cvc5-nocons", ans_cvc5),
                            ("sqleq_cvc5_bounded_nocons", "cvc5-bounded-nocons", ans_bounded)]:
        rows = sqleq_rows(set_, axis)
        if rows:
            A[solver] = {n: f(r) + ((bounded_k(r) if axis.startswith("cvc5-bounded") else None),) for n, r in rows.items()}
    p = f"{RUNS}/{set_}/sqlsolver_original.csv"
    if os.path.exists(p):
        m = {"proved": "proved", "proved-literal": "proved", "no-proof": "unknown", "unknown": "unknown",
             "timeout": "timeout", "unsupported": "unsupported"}
        A["sqlsolver_original"] = {key(set_, r["name"]): (m.get(r["bucket"], "error"),
                                                          int(r["ms"]) / 1000 if r.get("ms") else None, None)
                                   for r in csv.DictReader(open(p))}
    m = {"proved": "proved", "not-proved": "unknown", "unsupported": "unsupported", "timeout": "timeout"}
    A["qed_original"] = {r["case"]: (m.get(r["verdict"], "error"),
                                     (r.get("seconds") or 0) + (r.get("parse_seconds") or 0), None)
                         for r in jl(f"{RUNS}/{set_}/qed_original.jsonl")}
    V = {}
    for r in jl(f"{RUNS}/{set_}/verieql.jsonl"):
        s, k = r["state"], r.get("bound") or 0
        if s == "NEQ":
            a = "refuted"
        elif s == "TMO":
            a = "bounded" if k >= 1 else "timeout"
        elif s in ("NSE", "NIE", "SYN"):
            a = "unsupported"
        else:
            a = "error"
        V[r["case"]] = (a, r.get("seconds"), k)
    A["verieql"] = V
    for t in TOOLS:
        rows = jl(f"{RUNS}/{set_}/{t}.jsonl")
        if rows:
            A[t] = {}
            for r in rows:
                a, k = TOOL_ANSWER.get(r.get("verdict"), "error"), r.get("k")
                if a == "timeout" and (k or 0) >= 1:   # out of time after ruling out every database up to k rows
                    a = "bounded"
                A[t][key(set_, r["case"])] = (a, r.get("seconds"), k)
    # a claim past the budget is a timeout
    for s in A:
        for n, (a, t, k) in list(A[s].items()):
            if a in ("proved", "refuted") and t is not None and t > T:
                A[s][n] = ("timeout", t, k)
    return A


def truth(set_, names):
    fz = f"{RUNS}/{set_}/fuzz.jsonl"   # sqleq-fuzz (run_sqleq.sh SET fuzz)
    fuzz = {key(set_, r["name"]) for r in jl(fz) if r.get("f_verdict") == "counterexample"}
    rep = {}
    for f in ("verieql", "verieql-600", "cvc5", "cvc5-bounded", "cvc5-nocons", "cvc5-bounded-nocons", *TOOLS):
        rep[f] = {r["case"]: REPLAY.get(r["outcome"], "not-replayable") for r in jl(f"{RUNS}/{set_}/replay-{f}.jsonl")}
    differ = fuzz | {n for f in rep.values() for n, o in f.items() if o == "differ"}
    vneq = set(rep["verieql"]) | set(rep["verieql-600"])
    vonly = {n for n in vneq - differ
             if {rep["verieql"].get(n), rep["verieql-600"].get(n)} - {None} <= UNCHECKED}
    differ &= set(names)
    return differ, vonly & set(names), fuzz, rep


def refusal(r):
    """Why sqleq's frontend refused a pair, as a kind (the message, without the pair's names)."""
    m = str(r.get("message") or r.get("note") or r.get("refuse_kind") or "")
    if "GROUP BY position" in m:
        return "GROUP BY a column position (GROUP BY 1)"
    if "of type numeric read by" in m:
        return "numeric division or AVG, whose rounding is not known to agree"
    if "JOIN ... USING" in m:
        return "an outer JOIN … USING with unqualified columns"
    return "other constructs"


def reject_reason(r):
    """Why sqleq's frontend refused a pair, in a few kinds."""
    m = str(r.get("message") or "")
    for test, kind in [
            # sqleq's MySQL mode names what it does not read
            (lambda: m.startswith("unsupported: the function") and "the MySQL dialect reads" in m,
             "a function its MySQL mode does not read (ROUND, ABS, …)"),
            (lambda: "the column type" in m and "the MySQL dialect reads" in m, "a column type its MySQL mode does not read (TIME, …)"),
            (lambda: "a quotient of" in m, "a MySQL quotient that is read before it is shown"),
            (lambda: "a row of several values" in m, "a row of several values"),
            (lambda: "reserved word of MySQL" in m, "a reserved word of MySQL used as a name"),
            (lambda: "a join that is not" in m, "a NATURAL join or JOIN … USING it cannot merge"),
            (lambda: "GROUP BY position" in m, "GROUP BY a column position (GROUP BY 1)"),
            (lambda: "not functionally dependent on GROUP BY" in m, "a column outside GROUP BY that GROUP BY does not determine (MySQL allows it)"),
            (lambda: "PARSE ERROR" in m or r.get("refuse_kind") == "parse", "SQL its parser does not read"),
            (lambda: "of type numeric read by" in m, "numeric division, AVG or another numeric function, whose rounding is not known to agree"),
            (lambda: "window function" in m, "a window function (OVER)"),
            (lambda: "a type the frontend does not know" in m or "sort Opaque" in m, "a value of a type it does not know"),
            (lambda: "scalar subquery that may return more than one row" in m, "a scalar subquery that may return more than one row"),
            (lambda: "unresolved column" in m or "unknown table" in m, "a table or column it cannot find (often a MySQL string in double quotes)"),
            (lambda: r.get("refuse_kind") == "schema", "a schema it cannot read"),
            (lambda: "JOIN ... USING" in m or "Natural" in m, "a NATURAL join or JOIN … USING it cannot merge"),
    ]:
        if test():
            return kind
    return "other constructs"


def why_bounded(set_, names, A, differ, rep):
    """Why VeriEQL and sqleq_cvc5_bounded refute different pairs: what the other answered, and what
    sqleq_cvc5_bounded's counterexamples need that VeriEQL never builds."""
    vb, cb = A.get("verieql", {}), A.get("sqleq_cvc5_bounded", {})
    rows = sqleq_rows(set_, "cvc5-bounded")
    if not vb or not cb:
        return None
    ok = lambda s, n: n in differ and rep.get(OWN_REPLAY[s], {}).get(n) not in ("breaks-schema", "equal")
    v_good = {n for n in names if vb.get(n, ("",))[0] == "refuted" and ok("verieql", n)}
    c_good = {n for n in names if cb.get(n, ("",))[0] == "refuted" and ok("sqleq_cvc5_bounded", n)}
    vstate = {r["case"]: r["state"] for r in jl(f"{RUNS}/{set_}/verieql.jsonl")} if os.path.exists(f"{RUNS}/{set_}/verieql.jsonl") else {}
    if not vstate:  # the live run keeps VeriEQL's rows elsewhere
        vstate = {n: ("TMO" if a in ("bounded", "timeout") else "unsupported" if a == "unsupported" else "NEQ" if a == "refuted" else a)
                  for n, (a, _, _) in vb.items()}

    def c_answer(n):
        r = rows.get(n, {})
        if not r.get("lowered"):
            return "sqleq's frontend refuses the pair"
        b, note = r.get("b_bucket"), r.get("b_note") or ""
        if b == "unknown" and note.startswith("candidate model"):
            return "a candidate model, under uninterpreted functions"
        if b == "unknown" and "differ in sort" in note:
            return "the two queries' columns differ in type"
        if b in ("timeout", "no-model", "unknown"):
            return "no counterexample up to the size it reached"
        if b == "model":
            return "a counterexample that does not hold"
        return {"unsupported": "cvc5's encoding does not support it", "error": "error"}.get(b, b or "missing")

    vrep = {r["case"]: r for r in jl(f"{RUNS}/{set_}/replay-verieql.jsonl")}

    def v_answer(n):
        st = vstate.get(n)
        d = vrep.get(n) or {}
        if st == "NEQ" and d.get("outcome") in ("breaks-schema", "not-loadable") and "of type time" in d.get("detail", ""):
            return "a counterexample whose TIME values are integers, which the engine cannot read"
        return {"NIE": "VeriEQL does not support the pair", "NSE": "VeriEQL does not support the pair",
                "SYN": "VeriEQL does not support the pair", "unsupported": "VeriEQL does not support the pair",
                "TMO": "no counterexample up to the size it reached", "NEQ": "a counterexample that does not hold"}.get(st, st or "missing")

    def shape(n):
        t = ((rows[n].get("b_raw") or {}).get("model") or {}).get("tables") or []
        sizes = [sum(int(m) for _, m in x["rows"]) for x in t]
        return "an empty table" if 0 in sizes else "tables of different sizes" if len(set(sizes)) > 1 else "every table the same size"

    both_read = [n for n in names if rows.get(n, {}).get("lowered") and vstate.get(n) not in ("NIE", "NSE", "SYN", "unsupported", None)]
    only_v, only_c = v_good - c_good, c_good - v_good   # counted in sorted order below: ties keep one order
    return {
        "both_read": len(both_read), "both_read_verieql": len(v_good & set(both_read)), "both_read_cvc5b": len(c_good & set(both_read)),
        "verieql_only": len(only_v), "verieql_only_cvc5b": dict(Counter(c_answer(n) for n in sorted(only_v)).most_common()),
        "refusals": dict(Counter(refusal(rows.get(n, {})) for n in sorted(only_v) if not rows.get(n, {}).get("lowered")).most_common()),
        "cvc5b_only": len(only_c), "cvc5b_only_verieql": dict(Counter(v_answer(n) for n in sorted(only_c)).most_common()),
        "cvc5b_cex": dict(Counter(shape(n) for n in sorted(c_good)).most_common()),
        "cvc5b_only_beyond_verieql": sum(1 for n in only_c if vstate.get(n) == "TMO" and shape(n) != "every table the same size"),
    }


def labels(set_, names, A, OUT, differ, unsat):
    """The source's labels against the truth and the answers, or None for an unlabelled set.
    truth: per label, how many pairs the truth shows to differ, shows equivalent, or leaves open.
    against: per solver, its proofs of NEQ-labelled pairs and its confirmed refutations of EQ-labelled ones."""
    lab = {m["case"]: m["label"] for m in jl(f"{CASES_ROOT}/{set_}/manifest.jsonl") if m.get("label")}
    lab = {n: lab[n] for n in names if n in lab}
    if not lab:
        return None
    truth = {l: {"differ": sum(1 for n, x in lab.items() if x == l and n in differ),
                 "unsat": sum(1 for n, x in lab.items() if x == l and n in unsat),
                 "open": sum(1 for n, x in lab.items() if x == l and n not in differ and n not in unsat)}
             for l in sorted(set(lab.values()))}
    against = {}
    for s in OUT:
        proved_neq = sorted(n for n, l in lab.items() if l == "NEQ" and A[s].get(n, ("",))[0] == "proved")
        refuted_eq = sorted(n for n, l in lab.items() if l == "EQ" and OUT[s][n] == "refuted")
        if proved_neq or refuted_eq:
            against[s] = {"proved_neq": proved_neq, "refuted_eq": refuted_eq}
    return {"counts": dict(Counter(lab.values())), "truth": truth, "against": against}


def main():
    os.makedirs(DATA, exist_ok=True)
    summary, cactus = {"timeout_s": T, "sets": {}}, {}
    for set_ in SETS:
        names = [json.loads(l)["case"] for l in open(f"{CASES_ROOT}/{set_}/manifest.jsonl")]
        full = len(names)
        sp = f"{RUNS}/{set_}/sample.txt"
        if os.path.exists(sp):  # every solver on the same random sample of the set
            keep = {l.strip() for l in open(sp) if l.strip()}
            names = [n for n in names if n in keep]
        A = load(set_)
        differ, vonly, fuzz, rep = truth(set_, names)
        proved_any = {n for s in A for n, (a, _, _) in A[s].items() if a == "proved"} & set(names)
        # pairs with a query the engine rejects even on empty tables, or that are not two single
        # queries (bench/compare/engine_accepts.py): no replay and no sqleq-fuzz run can refute
        # them there, so a proof of one is unconfirmed, and the pair is never known equivalent
        acc = jl(f"{RUNS}/{set_}/engine-accepts.jsonl")
        rejects = {key(set_, r["case"]) for r in acc if r.get("accepts") is not True} & set(names)
        not_cases = {key(set_, r["case"]) for r in acc if r.get("outcome") == "no-case"} & set(names)
        unsat = proved_any - differ - vonly - rejects
        eng, eng_label = engine(set_)
        S = {"pairs": len(names), "pairs_in_set": full, "sat": len(differ), "unsat": len(unsat), "vonly": len(vonly),
             "sat_by_fuzz": len(fuzz & set(names)), "engine": eng, "engine_label": eng_label,
             "engine_rejects": len(rejects), "not_cases": len(not_cases), "solvers": {}}
        OUT = {}   # solver -> {case: outcome}
        for s in [s for s in SOLVERS if s in A]:   # the solvers this run has
            ans = A[s]
            c = Counter(ans.get(n, ("missing", None, None))[0] for n in names)
            pr = {n for n in names if ans.get(n, ("",))[0] == "proved"}
            rf = {n for n in names if ans.get(n, ("",))[0] == "refuted"}
            # a counterexample the engine rejects (it breaks a constraint) or on which the two queries
            # agree is a wrong answer, even for a pair that differs; one the engine cannot run counts
            # when another source shows the pair differs
            own = rep.get(OWN_REPLAY.get(s), {})
            bad = {n for n in rf if own.get(n) in ("breaks-schema", "equal")}
            good = (rf & differ) - bad
            # a counterexample that breaks a constraint or shows no difference is wrong; one whose TIME
            # values the engine cannot read (VeriEQL writes them as integers) is unconfirmed instead
            det = {r["case"]: r.get("detail", "") for r in jl(f"{RUNS}/{set_}/replay-{OWN_REPLAY[s]}.jsonl")} if s in OWN_REPLAY else {}
            wrong_cex = {n for n in bad if "of type time" not in det.get(n, "")}
            out = {}
            for n in names:
                a = ans.get(n, ("missing",))[0]
                if a == "proved":
                    out[n] = "proved" if n in unsat else "wrong" if n in differ else "unconfirmed"
                elif a == "refuted":
                    out[n] = "refuted" if n in good else "wrong" if n in wrong_cex else "unconfirmed"
                else:
                    out[n] = "rejected" if a in ("unsupported", "missing") else "unsolved"
            OUT[s] = out
            oc = Counter(out.values())
            ks = sorted(ans[n][2] for n in names if ans.get(n, ("",))[0] == "bounded" and ans[n][2] is not None)
            v = {"counts": {k: c.get(k, 0) for k in CLASSES},
                 "unsat": len(pr & unsat), "sat": len(good), "sat_unconfirmed": len(rf - good),
                 "wrong_proofs": sorted(pr & differ), "vs_verieql_only": sorted(pr & vonly),
                 "unchecked_proofs": len((pr & rejects) - differ),
                 "outcomes": {o: oc.get(o, 0) for o in OUTCOMES},
                 "bounded_k_median": ks[len(ks) // 2] if ks else None,
                 "bounded_k_hist": dict(sorted(Counter(min(k, 10) for k in ks).items()))}
            S["solvers"][s] = v
            cactus[f"{set_}/{s}/unsat"] = sorted(round(ans[n][1], 4) for n in pr & unsat if ans[n][1] is not None)
            cactus[f"{set_}/{s}/sat"] = sorted(round(ans[n][1], 4) for n in good if ans[n][1] is not None)
        # the two bounded tools, pair by pair
        vb, cb = A.get("verieql", {}), A.get("sqleq_cvc5_bounded", {})
        ok = lambda s, n: n in differ and rep.get(OWN_REPLAY[s], {}).get(n) not in ("breaks-schema", "equal")
        both = [n for n in names if vb.get(n, ("",))[0] in ("bounded", "refuted") and cb.get(n, ("",))[0] in ("bounded", "refuted")]
        S["bounded_pairwise"] = {
            "refuted_by_verieql_not_cvc5b": len({n for n in names if vb.get(n, ("",))[0] == "refuted" and ok("verieql", n)}
                                                - {n for n in names if cb.get(n, ("",))[0] == "refuted"}),
            "refuted_by_cvc5b_not_verieql": len({n for n in names if cb.get(n, ("",))[0] == "refuted" and ok("sqleq_cvc5_bounded", n)}
                                                - {n for n in names if vb.get(n, ("",))[0] == "refuted"}),
            "both_bounded": sum(1 for n in both if vb[n][0] == cb[n][0] == "bounded"),
            "deeper_verieql": sum(1 for n in both if vb[n][0] == cb[n][0] == "bounded" and (vb[n][2] or 0) > (cb[n][2] or 0)),
            "deeper_cvc5b": sum(1 for n in both if vb[n][0] == cb[n][0] == "bounded" and (cb[n][2] or 0) > (vb[n][2] or 0)),
        }
        S["why_bounded"] = why_bounded(set_, names, A, differ, rep)
        rank = {o: i for i, o in enumerate(OUTCOMES)}
        S["groups"] = {}
        for g, label, members in GROUPS:
            ms = [m for m in members if m in OUT]
            if len(ms) > 1:
                best = Counter(min((OUT[m][n] for m in ms), key=rank.get) for n in names)
                S["groups"][g] = {"label": label.format(n=WORDS[len(ms)] if len(ms) < len(WORDS) else len(ms)), "members": ms, "outcomes": {o: best.get(o, 0) for o in OUTCOMES}}
        # why sqleq rejects pairs: its frontend's reasons, then each prover's own refusals of lowered pairs
        rows = sqleq_rows(set_, "cvc5") or sqleq_rows(set_, "sqleq-solver")
        if rows:
            nameset = set(names)
            fr = Counter(reject_reason(r) for n, r in rows.items() if n in nameset and not lowered(r))
            S["sqleq_rejects"] = {
                "frontend": sum(fr.values()), "reasons": dict(fr.most_common()),
                "by_prover": {s: sum(1 for n in names if A[s].get(n, ("",))[0] == "unsupported" and lowered(rows.get(n, {})))
                              for s in ("sqleq_sqlsolver", "sqleq_qed", "sqleq_cvc5", "sqleq_cvc5_bounded") if s in A}}
        S["replay"] = {f: dict(Counter(o.values())) for f, o in rep.items()}
        lab = labels(set_, names, A, OUT, differ, unsat)
        if lab:
            S["labels"] = lab
        nameset = set(names)
        ex = Counter(m["sqlution_excluded"] for m in jl(f"{CASES_ROOT}/{set_}/manifest.jsonl")
                     if m.get("sqlution_excluded") and m["case"] in nameset)
        if ex:   # pairs SQLution's paper leaves out, kept here: why, and how many
            S["sqlution_excluded"] = dict(ex)
        lo = f"{CASES_ROOT}/{set_}/left_out.json"
        left = {k: {"why": v["why"], "n": len(v["ids"])} for k, v in (json.load(open(lo)) if os.path.exists(lo) else {}).items()
                if v["ids"]}
        if left:   # pairs make_cases_sqlution.py left out: how many, and why
            S["left_out"] = left
        summary["sets"][set_] = S
        print(f"== {set_}: {len(names)} of {full} pairs, judged on {eng_label}; sat {len(differ)}, unsat {len(unsat)}, "
              f"VeriEQL-only NEQ {len(vonly)}, the engine rejects {len(rejects)} ({len(not_cases)} not two queries)")
        for s in S["solvers"]:
            v = S["solvers"][s]
            c = v["counts"]
            print(f"  {s:20} unsat {v['unsat']:5}  sat {v['sat']:5} (+{v['sat_unconfirmed']} unconfirmed)  "
                  f"bounded {c['bounded']:5} (k~{v['bounded_k_median']})  unknown {c['unknown']:5}  timeout {c['timeout']:5}  "
                  f"unsup {c['unsupported']:5}  err {c['error']:4}  missing {c['missing']:5}  "
                  f"wrong {len(v['wrong_proofs'])}  unchecked {v['unchecked_proofs']}  vsVeriEQL {len(v['vs_verieql_only'])}")
        for s in S["solvers"]:
            print(f"  {s:20} outcomes {S['solvers'][s]['outcomes']}")
        for g, v in S["groups"].items():
            print(f"  {v['label']:20} outcomes {v['outcomes']}")
        if S.get("sqleq_rejects"):
            print("  sqleq rejects:", S["sqleq_rejects"])
        print("  bounded pairwise:", S["bounded_pairwise"])
        print("  replays:", S["replay"])
        if S.get("labels"):
            L = S["labels"]
            print(f"  labels {L['counts']}; truth on them {L['truth']}; against them "
                  + (", ".join(f"{s} {len(v['proved_neq'])} proved NEQ, {len(v['refuted_eq'])} refuted EQ"
                               for s, v in L["against"].items()) or "nothing"))
        for k, v in S.get("left_out", {}).items():
            print(f"  left out {v['n']} pairs: {v['why']}")
    json.dump(summary, open(f"{DATA}/summary.json", "w"), indent=1)
    json.dump(cactus, open(f"{DATA}/cactus.json", "w"))


if __name__ == "__main__":   # stability.py imports the loaders
    main()
