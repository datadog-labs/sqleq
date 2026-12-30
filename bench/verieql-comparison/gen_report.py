#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Write the results page: $REPORT/index.html (tables inline) and $REPORT/cactus.json (curves).

    python3 -I gen_report.py
Reads $DATA/summary.json and $DATA/cactus.json, which compare.py writes, and report_meta.json here.
"""
import html, json, math, os

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.environ["DATA"]   # set by config.sh
S = json.load(open(f"{DATA}/summary.json"))
C = json.load(open(f"{DATA}/cactus.json"))
META = json.load(open(f"{HERE}/report_meta.json"))
# what this run was: the date, the machine, each set's size and sample (the meta's {placeholders})
import platform, time  # noqa: E402
META["date"] = os.environ.get("REPORT_DATE") or time.strftime("%Y-%m-%d")
META["machine"] = os.environ.get("MACHINE") or \
    f"{platform.system()} {platform.machine()}, {os.cpu_count()} cores, {os.environ.get('J', '16')} pairs at once"


def _size(set_):
    ss = S["sets"].get(set_)
    if not ss:
        return "not run"
    full = ss.get("pairs_in_set", ss["pairs"])
    return f"{ss['pairs']:,} pairs" if full == ss["pairs"] else f"a random sample of {ss['pairs']:,} of its {full:,} pairs"


def _sqleq_commit():
    """The sqleq checkout's commit, for the builds; SQLEQ_COMMIT names it when the run was elsewhere."""
    import subprocess
    if os.environ.get("SQLEQ_COMMIT"):
        return os.environ["SQLEQ_COMMIT"]
    r = subprocess.run(["git", "-C", os.environ.get("SQLEQ", HERE), "rev-parse", "--short", "HEAD"],
                       capture_output=True, text=True)
    return r.stdout.strip() or "(unknown)"


# the sets, in tab order: VeriEQL's, then SQLution's (make_cases_sqlution.py)
ALL_SETS = [("leetcode", "LeetCode"), ("calcite", "Calcite"), ("literature", "Literature"),
            ("spider", "Spider"), ("sparksql", "Spark SQL mutants"), ("sparksql_eq", "Spark SQL rules")]
SQLUTION_SETS = ("spider", "sparksql", "sparksql_eq")


def _and(xs):
    return xs[0] if len(xs) == 1 else ", ".join(xs[:-1]) + " and " + xs[-1]


def _sets_text():
    """The lede's list of sets with their sizes: "VeriEQL's three benchmark sets: Calcite (397 pairs), …"."""
    words = "zero one two three".split()
    name = dict(ALL_SETS, literature="literature")
    out = []
    for keys, many, one in ((("calcite", "literature", "leetcode"), "VeriEQL's {} benchmark sets: ", "VeriEQL's benchmark set "),
                            (SQLUTION_SETS, "{} of SQLution's: ", "SQLution's ")):
        present = [f"{name[k]} ({_size(k)})" for k in keys if k in S["sets"]]
        if present:
            out.append((many.format(words[len(present)]) if len(present) > 1 else one) + _and(present))
    return " and on ".join(out)


def _engines_text():
    """ "LeetCode on MySQL 8.4.13, and Calcite and literature on PostgreSQL 17.11" """
    name = dict(ALL_SETS, literature="literature")
    by = {}
    for k, _ in ALL_SETS:
        if k in S["sets"]:
            by.setdefault(S["sets"][k].get("engine_label", "PostgreSQL"), []).append(name[k])
    return _and([f"{_and(sets)} on {e}" for e, sets in by.items()]) if by else "no set"


_fill = {s: _size(s) for s, _ in ALL_SETS}
_fill["engines"] = _engines_text()
_fill.update(seed=os.environ.get("SEED", ""), t=os.environ.get("T", "10"), sqleq=_sqleq_commit(), sets=_sets_text())
# the solvers this run has, and how many of them read the pairs through sqleq's frontend: four in
# a run from when sqleq-check had the QED prover (sqleq_qed), three since
_ran = {k for ss in S["sets"].values() for k in ss["solvers"]}
N_SQLEQ = "zero one two three four".split()[sum(1 for k in ("sqleq_sqlsolver", "sqleq_qed", "sqleq_cvc5", "sqleq_cvc5_bounded") if k in _ran)]
_fill.update(sqleq_n=N_SQLEQ)
_left = S["sets"].get("spider", {}).get("left_out", {}).get("same_text")
_fill.update(spider_left_out=f"{_left['n']:,}" if _left else "none")
_sampled = any(ss.get("pairs_in_set", ss["pairs"]) != ss["pairs"] for ss in S["sets"].values())
META["lede"] = META["lede"].format(**_fill)
META["judged"] = META["judged"].format(**_fill)
META["truth"] = META["truth"].format(**_fill)
for _s in META["solvers"].values():
    _s["build"] = _s["build"].format(**_fill)
# a caveat is a string, or {"sets": [...], "text": ...}, shown when the run has one of those sets,
# or {"solvers": [...], "text": ...}, shown when it has one of those solvers
META["caveats"] = [(c if isinstance(c, str) else c["text"]).format(**_fill) for c in META["caveats"]
                   if (_sampled or "{seed}" not in str(c))
                   and (isinstance(c, str) or any(x in S["sets"] for x in c.get("sets", ())) or any(x in _ran for x in c.get("solvers", ())))]
OUT = os.environ["REPORT"]
os.makedirs(OUT, exist_ok=True)
os.makedirs(OUT, exist_ok=True)
T = S["timeout_s"]

SETS = [(k, l) for k, l in ALL_SETS if k in S["sets"]]   # the sets the summary has
ON = "VeriEQL and SQLution" if any(k in S["sets"] for k in SQLUTION_SETS) else "VeriEQL"
SOLVERS = [
    # key, label, family slot (1-based hue), dashed (the original tool)
    ("sqlsolver_original", "sqlsolver_original", 1, True),
    ("sqleq_sqlsolver", "sqleq_sqlsolver", 1, False),
    ("qed_original", "qed_original", 2, True),
    ("sqleq_qed", "sqleq_qed", 2, False),
    ("sqleq_cvc5", "sqleq_cvc5", 3, False),
    ("sqleq_cvc5_bounded", "sqleq_cvc5_bounded", 4, False),
    ("verieql", "verieql", 5, False),
    # the tools with a runner of their own (run_TOOL.sh); Polygon, by VeriEQL's authors, on VeriEQL's hue
    ("polygon", "polygon", 5, "dot"),
    ("sqlution", "sqlution", 6, False),
    ("sqlwitness", "sqlwitness", 7, False),
    ("parseval", "parseval", 8, False),
    # dotted: cvc5 without the CHECK and FOREIGN KEY constraints, when a run has it
    ("sqleq_cvc5_nocons", "sqleq_cvc5, no CHECK/FK", 3, "dot"),
    ("sqleq_cvc5_bounded_nocons", "sqleq_cvc5_bounded, no CHECK/FK", 4, "dot"),
]
SOLVERS = [x for x in SOLVERS if any(x[0] in ss["solvers"] for ss in S["sets"].values())]
WORDS = "zero one two three four five six seven eight nine ten eleven twelve".split()
N_SOLVERS = sum(1 for k, *_ in SOLVERS if not k.endswith("_nocons"))
N_WORD = WORDS[N_SOLVERS] if N_SOLVERS < len(WORDS) else str(N_SOLVERS)


def thin(ts, bins=240):
    """A cactus curve's points (t_i, i), at most one per log-time bin, the last of each; exact end."""
    if not ts:
        return []
    lo, hi = -3.0, math.log10(T) + 0.05
    out, last_bin = [], None
    for i, t in enumerate(ts, 1):
        b = int((math.log10(max(t, 1e-3)) - lo) / (hi - lo) * bins)
        if b == last_bin:
            out[-1] = [round(t, 4), i]
        else:
            out.append([round(t, 4), i])
            last_bin = b
    return out


curves = {}
for k, ts in C.items():
    set_, solver, kind = k.split("/")
    curves.setdefault(set_, {}).setdefault(kind, {})[solver] = thin([t for t in ts if t <= T])
json.dump(curves, open(f"{OUT}/cactus.json", "w"), separators=(",", ":"))


def n(x):
    return f"{x:,}"


def esc(x):
    return html.escape(str(x))


def pairs_label(ss):
    full = ss.get("pairs_in_set", ss["pairs"])
    return f'{n(ss["pairs"])} pairs' if full == ss["pairs"] else f'{n(ss["pairs"])} of {n(full)} pairs, a random sample'


# ---- tables ----
def summary_table(kind):
    rows = []
    head = "".join(f'<th scope="col" class="num">{esc(lbl)}<span class="sub">{pairs_label(S["sets"][s])}</span></th>'
                   for s, lbl in SETS)
    best = {s: max(S["sets"][s]["solvers"][k][kind] for k, *_ in SOLVERS if k in S["sets"][s]["solvers"]) for s, _ in SETS}
    for k, lbl, slot, dashed in SOLVERS:
        cells = ""
        for s, _ in SETS:
            if k not in S["sets"][s]["solvers"]:   # not run on this set
                cells += '<td class="num zero">–</td>'
                continue
            v = S["sets"][s]["solvers"][k][kind]
            cls = "num best" if v == best[s] and v > 0 else "num"
            cells += f'<td class="{cls}">{n(v)}</td>'
        rows.append(f'<tr><th scope="row">{key_swatch(slot, dashed)}{esc(lbl)}</th>{cells}</tr>')
    tot = "".join(f'<td class="num">{n(S["sets"][s][kind])}</td>' for s, _ in SETS)
    label = "Known equivalent" if kind == "unsat" else "Known different"
    rows.append(f'<tr class="total"><th scope="row">{label}</th>{tot}</tr>')
    return f'<table class="grid"><thead><tr><th scope="col">Solver</th>{head}</tr></thead><tbody>{"".join(rows)}</tbody></table>'


def key_swatch(slot, dashed):
    dash = ' stroke-dasharray="5 3"' if dashed is True else ' stroke-dasharray="1 3.5"' if dashed == "dot" else ""
    return (f'<svg class="key" width="22" height="10" aria-hidden="true"><line x1="1" y1="5" x2="21" y2="5" '
            f'stroke="var(--s{slot})" stroke-width="2.5" stroke-linecap="round"{dash}/></svg>')


COLS = [("unsat", "Proved", "a proof of a pair not known to differ"),
        ("sat", "Refuted", "a counterexample the set's engine confirms; one it cannot run, of a pair known to differ"),
        ("sat_unconfirmed", "Refuted, unconfirmed", "a counterexample that breaks a constraint or shows no difference, or of a pair not known to differ"),
        ("bounded", "No cex ≤ k", "no counterexample with at most k rows a table: no proof"),
        ("unknown", "Gave up", "no proof found, not provable, or a candidate model"),
        ("timeout", "Timeout", f"no answer within {T:g} s"),
        ("unsupported", "Unsupported", "the tool or its front end refuses the pair"),
        ("error", "Error", "a crash or an internal error"),
        ("wrong", "Wrong proofs", "a proof of a pair the set's engine shows to differ")]


# every pair, once per solver: what came of it (compare.py's OUTCOMES), in stacking order
OUTS = [("proved", "Proved", "a proof of a pair not known to differ", ""),
        ("refuted", "Refuted", "a counterexample the set's engine confirms", ""),
        ("wrong", "Wrong", "a proof of a pair known to differ, or a counterexample that breaks a constraint or shows no difference", "✕"),
        ("unconfirmed", "Unconfirmed", "an answer nothing here can check: a counterexample the engine cannot run, a proof of a pair the engine rejects, or a proof of a pair only VeriEQL refutes", "?"),
        ("unsolved", "Unsolved", "read, but no answer: a timeout, gave up, no counterexample up to k rows, or an error", ""),
        ("rejected", "Rejected", "the tool or its front end refuses the pair", "")]
MAIN = ["sqlsolver_original", "sqleq_sqlsolver", "qed_original", "sqleq_qed", "sqleq_cvc5", "sqleq_cvc5_bounded", "verieql"]


def pct(x, total):
    return f"{100 * x / total:.1f}%" if total else "–"


def status_icon(sym):
    return f'<span class="sico" aria-hidden="true">{sym}</span>' if sym else ""


def outcome_legend():
    return ('<div class="olegend">' + "".join(
        f'<span><i class="osw" style="background:var(--o-{o})"></i>{status_icon(sym)}{esc(l)}</span>'
        for o, l, _, sym in OUTS) + '</div>')


def outcome_rows(set_):
    """(label, outcomes, is_group) for the chart and the table: the solvers, then the solvers taken together."""
    ss = S["sets"][set_]
    rows = [(lbl, ss["solvers"][k]["outcomes"], False, k) for k, lbl, *_ in SOLVERS if "outcomes" in ss["solvers"].get(k, {})]
    rows += [(g["label"], g["outcomes"], True, key) for key, g in ss.get("groups", {}).items()]
    return rows


def outcome_chart(set_):
    ss = S["sets"][set_]
    N = ss["pairs"]
    out = []
    for lbl, oc, grp, k in outcome_rows(set_):
        if not grp and k not in MAIN:
            continue   # the no-CHECK/FK runs: in the table only
        solved = oc["proved"] + oc["refuted"]
        segs = "".join(f'<i class="oseg" data-o="{o}" style="flex:{oc[o]} 1 0;background:var(--o-{o})"></i>'
                       for o, *_ in OUTS if oc[o])
        aria = f"{lbl}: " + ", ".join(f"{n(oc[o])} {l.lower()} ({pct(oc[o], N)})" for o, l, *_ in OUTS)
        cls = "orow group" if grp else "orow"
        out.append(f'<div class="{cls}" tabindex="0" role="img" aria-label="{esc(aria)}" data-label="{esc(lbl)}" '
                   f'data-counts="{esc(json.dumps(oc))}"><span class="oname">{esc(lbl)}</span>'
                   f'<span class="obar">{segs}</span>'
                   f'<span class="oval"><strong>{n(solved)}</strong> solved · {pct(solved, N)}</span></div>')
    first_group = next((i for i, r in enumerate(out) if 'class="orow group"' in r), None)
    if first_group is not None:
        out.insert(first_group, '<div class="osep">Taken together: a pair counts by the best answer any of them gives</div>')
    ticks = "".join(f'<span style="left:{q}%">{q}%</span>' for q in (0, 25, 50, 75, 100))
    return (f'<div class="ochart" data-total="{N}">{"".join(out)}'
            f'<div class="orow axis" aria-hidden="true"><span class="oname"></span><span class="oticks">{ticks}</span>'
            f'<span class="oval">of {n(N)} pairs</span></div></div>')


def outcome_table(set_):
    ss = S["sets"][set_]
    N = ss["pairs"]
    head = ('<th scope="col" class="num">Solved</th>' + "".join(
        f'<th scope="col" class="num" title="{esc(d)}">{status_icon(sym)}{esc(l)}</th>' for o, l, d, sym in OUTS))
    body, groups = [], []
    for lbl, oc, grp, k in outcome_rows(set_):
        solved = oc["proved"] + oc["refuted"]
        cells = f'<td class="num"><strong>{n(solved)}</strong><span class="sub">{pct(solved, N)}</span></td>'
        for o, *_ in OUTS:
            x = oc[o]
            cls = "num" + (" bad" if o == "wrong" and x else "") + (" zero" if not x else "")
            sub = ""
            if o == "unconfirmed" and not grp and ss["solvers"][k].get("unchecked_proofs"):
                sub = f'<span class="sub">{n(ss["solvers"][k]["unchecked_proofs"])} proofs the engine cannot check</span>'
            cells += f'<td class="{cls}">{n(x) if x else "–"}{sub}</td>'
        if grp:
            groups.append(f'<tr><th scope="row">{esc(lbl)}</th>{cells}</tr>')
        else:
            slot, dashed = next((sl, d) for kk, _, sl, d in SOLVERS if kk == k)
            body.append(f'<tr><th scope="row">{key_swatch(slot, dashed)}{esc(lbl)}</th>{cells}</tr>')
    gb = (f'<tbody class="groups"><tr class="ghead"><th colspan="{len(OUTS) + 2}">Taken together</th></tr>{"".join(groups)}</tbody>'
          if groups else "")
    return (f'<div class="scroll"><table class="grid wide outcomes"><thead><tr><th scope="col">Solver</th>{head}</tr></thead>'
            f'<tbody>{"".join(body)}</tbody>{gb}</table></div>')


def outcome_note(ss):
    g = ss.get("groups", {}).get("all")
    if not g:
        return ""
    oc, N = g["outcomes"], ss["pairs"]
    solved = oc["proved"] + oc["refuted"]
    fz = ss["sat"] - oc["refuted"]
    return (f'<p class="note">The {N_WORD} solvers together solve <strong>{n(solved)}</strong> of the {n(N)} pairs '
            f'({pct(solved, N)}). Of the rest, {n(oc["unsolved"] + oc["wrong"] + oc["unconfirmed"])} are read by some solver '
            f'that answers nothing correct, and <strong>{n(oc["rejected"])}</strong> are rejected by every solver.'
            + (f' sqleq-fuzz, not a solver here, shows {n(fz)} more pairs to differ.' if fz > 0 else "") + '</p>')


def reject_html(ss):
    r = ss.get("sqleq_rejects")
    if not r or not r["frontend"] and not any(r["by_prover"].values()):
        return ""
    rows = "".join(f'<tr><th scope="row">{esc(k)}</th><td class="num">{n(c)}</td></tr>' for k, c in r["reasons"].items())
    prov = "".join(f'<tr><th scope="row">{esc(s)}</th><td class="num">{n(c) if c else "–"}</td></tr>'
                   for s, c in r["by_prover"].items())
    return f'''
  <h3>Why sqleq rejects pairs</h3>
  <div class="two">
    <div><h4>sqleq's frontend refuses {n(r["frontend"])} pairs, for all {N_SQLEQ} of its solvers:</h4>
      <table class="grid pairwise"><tbody>{rows}</tbody></table></div>
    <div><h4>Of the pairs it reads, each prover refuses some more:</h4>
      <table class="grid pairwise"><tbody>{prov}</tbody></table>
      <p class="note">sqleq_cvc5 and sqleq_cvc5_bounded share the encoding's refusals: a scalar subquery that may return
        more than one row, an order on values of a type it does not know, and others.</p></div>
  </div>'''


def together_table():
    head = "".join(f'<th scope="col" class="num">{esc(lbl)}<span class="sub">{pairs_label(S["sets"][s])}</span></th>'
                   for s, lbl in SETS)
    rows = []
    keys = [k for k in ("all", "sqleq", "others") if any(k in S["sets"][s].get("groups", {}) for s, _ in SETS)]
    for g in keys:
        label = next(S["sets"][s]["groups"][g]["label"] for s, _ in SETS if g in S["sets"][s].get("groups", {}))
        cells = ""
        for s, _ in SETS:
            gg = S["sets"][s].get("groups", {}).get(g)
            if gg:
                oc = gg["outcomes"]; v = oc["proved"] + oc["refuted"]
                cells += f'<td class="num">{n(v)}<span class="sub">{pct(v, S["sets"][s]["pairs"])}</span></td>'
            else:
                cells += '<td class="num zero">–</td>'
        rows.append(f'<tr><th scope="row">{esc(label)}</th>{cells}</tr>')
    rej = "".join(f'<td class="num">{n(S["sets"][s]["groups"]["all"]["outcomes"]["rejected"])}</td>'
                  if "all" in S["sets"][s].get("groups", {}) else '<td class="num zero">–</td>' for s, _ in SETS)
    rows.append(f'<tr class="total"><th scope="row">Rejected by every solver</th>{rej}</tr>')
    return f'<table class="grid"><thead><tr><th scope="col">Solved by</th>{head}</tr></thead><tbody>{"".join(rows)}</tbody></table>'


def answer_table(set_):
    ss = S["sets"][set_]
    head = "".join(f'<th scope="col" class="num" title="{esc(d)}">{esc(l)}</th>' for _, l, d in COLS)
    body = []
    for k, lbl, slot, dashed in SOLVERS:
        if k not in ss["solvers"]:   # not run on this set
            continue
        v = ss["solvers"][k]
        c = v["counts"]
        vals = {"unsat": v["unsat"], "sat": v["sat"], "sat_unconfirmed": v["sat_unconfirmed"],
                "bounded": c["bounded"], "unknown": c["unknown"], "timeout": c["timeout"],
                "unsupported": c["unsupported"] + c.get("missing", 0), "error": c["error"],
                "wrong": len(v["wrong_proofs"])}
        cells = ""
        for col, _, _ in COLS:
            x = vals[col]
            cls = "num"
            if col == "wrong" and x:
                cls += " bad"
            if x == 0:
                cls += " zero"
            extra = ""
            if col == "bounded" and x and v.get("bounded_k_median") is not None:
                extra = f'<span class="sub">median k = {v["bounded_k_median"]}</span>'
            cells += f'<td class="{cls}">{n(x) if x else "–"}{extra}</td>'
        body.append(f'<tr><th scope="row">{key_swatch(slot, dashed)}{esc(lbl)}</th>{cells}</tr>')
    return (f'<div class="scroll"><table class="grid wide"><thead><tr><th scope="col">Solver</th>{head}</tr></thead>'
            f'<tbody>{"".join(body)}</tbody></table></div>')


def why_html(ss):
    """Why VeriEQL and sqleq_cvc5_bounded refute different pairs (compare.py's why_bounded)."""
    w = ss.get("why_bounded")
    if not w:
        return ""

    def table(counts, sub=None):
        rows = []
        for k, c in counts.items():
            rows.append(f'<tr><th scope="row">{esc(k)}</th><td class="num">{n(c)}</td></tr>')
            if sub and k == "sqleq's frontend refuses the pair":
                rows += [f'<tr class="reason"><th scope="row">… {esc(r)}</th><td class="num">{n(x)}</td></tr>' for r, x in sub.items()]
        return f'<table class="grid pairwise"><tbody>{"".join(rows) or "<tr><th>none</th><td></td></tr>"}</tbody></table>'

    cex = w["cvc5b_cex"]
    total = sum(cex.values())
    return f'''
  <h3>Why the two refute different pairs</h3>
  <p class="note">On the {n(w["both_read"])} pairs both can read (sqleq's frontend lowers them and VeriEQL supports them),
    VeriEQL refutes <strong>{n(w["both_read_verieql"])}</strong> and sqleq_cvc5_bounded <strong>{n(w["both_read_cvc5b"])}</strong>.</p>
  <div class="two">
    <div><h4>VeriEQL refutes {n(w["verieql_only"])} that sqleq_cvc5_bounded does not. There, sqleq_cvc5_bounded:</h4>{table(w["verieql_only_cvc5b"], w["refusals"])}</div>
    <div><h4>sqleq_cvc5_bounded refutes {n(w["cvc5b_only"])} that VeriEQL does not. There, VeriEQL:</h4>{table(w["cvc5b_only_verieql"])}</div>
  </div>
  <p class="note">They search different databases. At bound k, VeriEQL gives every table exactly k rows, in one
    check (rows may repeat). sqleq_cvc5_bounded's k covers every mix of 0 to k rows a table, one check each:
    (k+1)<sup>t</sup> − k<sup>t</sup> checks for t tables, 19 for three tables at k = 2. So VeriEQL reaches a larger k in
    the same time, but never tries an empty table or tables of different sizes. Of sqleq_cvc5_bounded's {n(total)}
    counterexamples, {n(cex.get("an empty table", 0))} need an empty table and {n(cex.get("tables of different sizes", 0))}
    tables of different sizes. {n(w["cvc5b_only_beyond_verieql"])} of the pairs only it refutes are ones where VeriEQL
    timed out, past such a database's size.</p>'''


def about_html(set_, ss):
    """What one of SQLution's sets is, what was left out of it, and its source's label against the answers."""
    about = META.get("sets", {}).get(set_)
    if not about and not ss.get("labels") and not ss.get("left_out"):
        return ""
    bits = [about] if about else []
    for v in ss.get("left_out", {}).values():
        bits.append(f'{n(v["n"])} more pairs of the set are left out: {esc(v["why"])}.')
    for why, c in ss.get("sqlution_excluded", {}).items():
        bits.append(f'SQLution\'s paper leaves out {n(c)} of these pairs ({esc(why.split(" (")[0])}); they are kept here.')
    out = f'<p class="note">{" ".join(bits)}</p>'
    L = ss.get("labels")
    if not L:
        return out
    word = {"NEQ": "not equivalent", "EQ": "equivalent"}
    are = lambda x: f'{n(x)} {"is" if x == 1 else "are"}'
    truth = " ".join(f'Of the {n(L["counts"][l])} pairs labelled {word.get(l, l)}, {esc(ss.get("engine_label", "the engine"))} shows {n(t["differ"])} to differ, '
                     f'{are(t["unsat"])} known equivalent and {are(t["open"])} open.' for l, t in L["truth"].items())
    label = dict((k, lbl) for k, lbl, *_ in SOLVERS)
    rows, cases = [], []
    for s, v in L["against"].items():
        rows.append(f'<tr><th scope="row">{esc(label.get(s, s))}</th>'
                    + "".join(f'<td class="num">{n(len(v[x])) if v[x] else "–"}</td>' for x in ("proved_neq", "refuted_eq")) + '</tr>')
        for x, what in (("proved_neq", "proves"), ("refuted_eq", "refutes")):
            if v[x]:
                more = f" and {len(v[x]) - 12} more" if len(v[x]) > 12 else ""
                cases.append(f'<li><strong>{esc(label.get(s, s))}</strong> {what} ({len(v[x])}): '
                             + ", ".join(f"<code>{esc(c)}</code>" for c in v[x][:12]) + f'{more}</li>')
    table = (f'<table class="grid pairwise"><thead><tr><th scope="col">Solver</th><th scope="col" class="num">Proves a pair '
             f'labelled not equivalent</th><th scope="col" class="num">Refutes, confirmed, a pair labelled equivalent</th></tr>'
             f'</thead><tbody>{"".join(rows)}</tbody></table><ul class="cases">{"".join(cases)}</ul>'
             if rows else '<p class="note">No solver answers against the label.</p>')
    return (out + f'<h3>The source\'s label</h3><p class="note">{truth} The label is the source\'s claim, not the truth '
            f'here, and decides nothing on this page.</p>{table}')


def set_panel(set_, label):
    ss = S["sets"][set_]
    bp = ss["bounded_pairwise"]
    wrong = []
    for k, lbl, *_ in SOLVERS:
        w = ss["solvers"].get(k, {}).get("wrong_proofs")
        if w:
            shown = ", ".join(f"<code>{esc(x)}</code>" for x in w[:12])
            more = f" and {len(w) - 12} more" if len(w) > 12 else ""
            wrong.append(f"<li><strong>{esc(lbl)}</strong> ({len(w)}): {shown}{more}</li>")
    eng = esc(ss.get("engine_label", "the engine"))
    wrong_html = (f'<h3>Wrong proofs</h3><p class="note">Pairs a solver proves equivalent although {eng} '
                  f'runs the two queries to different results on a database that keeps every constraint. '
                  f'Named by case file.'
                  + (f' On a sample, a wrong proof is a rare event: the counts here are a rough guide to the full set, not a scaled copy of it.' if ss.get("pairs_in_set", ss["pairs"]) != ss["pairs"] else '')
                  + f'</p><ul class="cases">{"".join(wrong)}</ul>') if wrong else \
        f'<p class="note">No solver proves a pair that {eng} shows to differ.</p>'
    unchecked = [(lbl, ss["solvers"].get(k, {}).get("unchecked_proofs", 0)) for k, lbl, *_ in SOLVERS]
    unchecked = [(l, c) for l, c in unchecked if c]
    if unchecked:
        r, nc = ss["engine_rejects"], ss.get("not_cases", 0)
        wrong_html += (f'<h3>Proofs the engine cannot check</h3><p class="note">{n(r)} pair{"s" if r != 1 else ""} '
                       f'{"have" if r != 1 else "has"} a query {eng} rejects, even on empty tables'
                       + (f', or {"are" if nc != 1 else "is"} not two single queries ({n(nc)}: a <code>;</code> inside a query, a pair of UPDATEs)' if nc else '')
                       + f'. sqleq-fuzz runs on {eng} too, so nothing here can refute these pairs: a proof of one is '
                       f'unconfirmed, and the pair is never counted as known equivalent. Such proofs: '
                       + ", ".join(f"{esc(l)} {n(c)}" for l, c in unchecked) + '.</p>')
    return f'''
<section class="set" id="set-{set_}" data-set="{set_}">
  <h2>{label} <span class="count">{pairs_label(ss)}, judged on {eng}</span></h2>
  {about_html(set_, ss)}<p class="status">Status known for {n(ss["unsat"] + ss["sat"])} pairs:
    <strong>{n(ss["unsat"])}</strong> equivalent (proved by some solver, never refuted) and
    <strong>{n(ss["sat"])}</strong> different (a counterexample that {eng} confirms).
    {f'VeriEQL alone refutes {n(ss["vonly"])} more, with counterexamples {eng} cannot confirm.' if ss["vonly"] else ""}</p>
  <h3>Every pair, by outcome</h3>
  {outcome_note(ss)}
  <figure class="obox">
    <figcaption>Each solver's answer on every pair. Hover or focus a bar for its counts.</figcaption>
    {outcome_legend()}
    {outcome_chart(set_)}
  </figure>
  {outcome_table(set_)}
  {reject_html(ss)}
  <h3>Every answer, in detail</h3>
  {answer_table(set_)}
  <div class="charts">
    <figure class="chart" data-set="{set_}" data-kind="unsat" id="cactus-{set_}-unsat">
      <figcaption><strong>Proved equivalent</strong> (unsat): pairs proved within a time</figcaption>
      <div class="plot" role="img" aria-label="Cactus plot of proofs on {label}"></div>
    </figure>
    <figure class="chart" data-set="{set_}" data-kind="sat" id="cactus-{set_}-sat">
      <figcaption><strong>Shown different</strong> (sat): confirmed counterexamples within a time</figcaption>
      <div class="plot" role="img" aria-label="Cactus plot of counterexamples on {label}"></div>
    </figure>
  </div>
  <h3>The two bounded tools</h3>
  <table class="grid pairwise"><tbody>
    <tr><th scope="row">Refuted by VeriEQL, not by sqleq_cvc5_bounded</th><td class="num">{n(bp["refuted_by_verieql_not_cvc5b"])}</td></tr>
    <tr><th scope="row">Refuted by sqleq_cvc5_bounded, not by VeriEQL</th><td class="num">{n(bp["refuted_by_cvc5b_not_verieql"])}</td></tr>
    <tr><th scope="row">No counterexample from either</th><td class="num">{n(bp["both_bounded"])}</td></tr>
    <tr><th scope="row">… of which VeriEQL checked more rows</th><td class="num">{n(bp["deeper_verieql"])}</td></tr>
    <tr><th scope="row">… of which sqleq_cvc5_bounded checked more rows</th><td class="num">{n(bp["deeper_cvc5b"])}</td></tr>
  </tbody></table>
  {why_html(ss)}
  {wrong_html}
</section>'''


solver_rows = "".join(
    f'<tr><th scope="row">{key_swatch(slot, dashed)}{esc(lbl)}</th><td>{META["solvers"][k]["what"]}</td>'
    f'<td>{META["solvers"][k]["build"]}</td></tr>' for k, lbl, slot, dashed in SOLVERS)
caveats = "".join(f"<li>{c}</li>" for c in META["caveats"])
series = [{"key": k, "label": l, "slot": s, "dashed": d} for k, l, s, d in SOLVERS]
tabs = "".join(f'<button type="button" role="tab" id="tab-{s}" aria-controls="set-{s}" data-set="{s}">{l}</button>'
               for s, l in SETS)

page = f'''<meta charset="utf-8">
<title>{N_WORD.capitalize()} Solvers on {ON}</title>
<meta name="claude:viewport-fit-sides" content="cover">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=IBM+Plex+Sans:wght@400;500;600&family=IBM+Plex+Mono:wght@400;500&family=Space+Grotesk:wght@500;600&display=swap">
<style>
/* Layout: one reading column; a set switcher above the per-set tables and the two cactus plots. */
:root {{
  --bg: #fcfcfb; --fg: #0b0b0b; --fg2: #52514e; --muted: #77766f; --rule: #e4e3de; --tint: #f3f2ee;
  --bad: #d03b3b; --accent: #2a78d6;
  --s1: #2a78d6; --s2: #eb6834; --s3: #1baf7a; --s4: #eda100; --s5: #e87ba4; --s6: #008a17; --s7: #6a4ce2; --s8: #ec4647;
  --o-proved: #1b64be; --o-refuted: #84b9f3; --o-wrong: #dc3c3d; --o-unconfirmed: #fbb315; --o-unsolved: #9e9d96; --o-rejected: #dcdbd5;
  --sans: "IBM Plex Sans", system-ui, sans-serif; --mono: "IBM Plex Mono", ui-monospace, monospace;
  --display: "Space Grotesk", "IBM Plex Sans", system-ui, sans-serif;
}}
@media (prefers-color-scheme: dark) {{ :root:not([data-theme="light"]) {{
  --bg: #1a1a19; --fg: #f0efec; --fg2: #c3c2b7; --muted: #9a998f; --rule: #34342f; --tint: #232321;
  --bad: #e66767; --accent: #3987e5;
  --s1: #3987e5; --s2: #d95926; --s3: #199e70; --s4: #c98500; --s5: #d55181; --s6: #0aac23; --s7: #9887ef; --s8: #eb6263; color-scheme: dark;
  --o-proved: #84b9f3; --o-refuted: #2370cd; --o-unsolved: #75746d; --o-rejected: #3b3b37; }} }}
:root[data-theme="dark"] {{
  --bg: #1a1a19; --fg: #f0efec; --fg2: #c3c2b7; --muted: #9a998f; --rule: #34342f; --tint: #232321;
  --bad: #e66767; --accent: #3987e5;
  --s1: #3987e5; --s2: #d95926; --s3: #199e70; --s4: #c98500; --s5: #d55181; --s6: #0aac23; --s7: #9887ef; --s8: #eb6263; color-scheme: dark;
  --o-proved: #84b9f3; --o-refuted: #2370cd; --o-unsolved: #75746d; --o-rejected: #3b3b37; }}
body {{ background: var(--bg); color: var(--fg); font: 15px/1.55 var(--sans); }}
.wrap {{ max-width: 1040px; margin: 0 auto; padding-block: 32px 64px;
  padding-left: max(16px, env(safe-area-inset-left, 0px)); padding-right: max(16px, env(safe-area-inset-right, 0px));
  display: grid; gap: 28px; }}
h1, h2, h3 {{ font-family: var(--display); text-wrap: balance; margin: 0; letter-spacing: -0.01em; }}
h1 {{ font-size: 2rem; font-weight: 600; }}
h2 {{ font-size: 1.35rem; font-weight: 600; display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; }}
h3 {{ font-size: 1rem; font-weight: 600; margin-top: 8px; }}
p {{ margin: 0; max-width: 68ch; }}
.lede {{ color: var(--fg2); font-size: 1.05rem; }}
.count {{ font: 500 0.85rem var(--mono); color: var(--muted); }}
.eyebrow {{ font: 500 0.72rem var(--mono); text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }}
section {{ display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; min-width: 0; }}
.wrap {{ grid-template-columns: minmax(0, 1fr); }}
table.grid.pairwise tbody th {{ white-space: normal; }}
table.grid.pairwise tr.reason th {{ padding-left: 24px; color: var(--fg2); font-weight: 400; }}
h4 {{ margin: 0; font: 500 0.88rem var(--sans); color: var(--fg2); }}
.two {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 20px; }}
.two > div {{ min-width: 0; display: grid; gap: 8px; align-content: start; }}
.scroll {{ overflow-x: auto; min-width: 0; }}
table.grid {{ border-collapse: collapse; width: 100%; font-variant-numeric: tabular-nums; }}
table.grid th, table.grid td {{ padding: 6px 10px; border-bottom: 1px solid var(--rule); text-align: left; vertical-align: top; }}
table.grid thead th {{ font: 500 0.75rem var(--sans); color: var(--fg2); border-bottom: 1.5px solid var(--fg2); vertical-align: bottom; }}
table.grid tbody th {{ font: 500 0.82rem var(--mono); white-space: nowrap; }}
table.wide {{ min-width: 860px; }}
td.num, th.num {{ text-align: right; }}
td.num {{ font-family: var(--mono); font-size: 0.86rem; }}
td.zero {{ color: var(--muted); }}
td.best {{ font-weight: 600; }}
td.bad {{ color: var(--bad); font-weight: 600; }}
tr.total th, tr.total td {{ color: var(--fg2); border-bottom: none; font-weight: 400; }}
.sub {{ display: block; font: 400 0.72rem var(--sans); color: var(--muted); }}
.key {{ vertical-align: middle; margin-right: 8px; }}
[hidden] {{ display: none !important; }}
/* the outcome chart: one 100% bar per solver; name | bar | solved, and under 640px the bar drops under the name */
.obox {{ gap: 10px; }}
.olegend {{ display: flex; flex-wrap: wrap; gap: 6px 16px; font-size: 0.8rem; color: var(--fg2); }}
.olegend span {{ display: inline-flex; align-items: center; gap: 6px; }}
.osw {{ width: 12px; height: 12px; border-radius: 3px; display: inline-block; }}
.sico {{ display: inline-grid; place-items: center; width: 14px; height: 14px; border-radius: 50%; border: 1px solid var(--fg2);
  font: 600 9px/1 var(--sans); color: var(--fg); margin-right: 3px; vertical-align: -2px; }}
.ochart {{ position: relative; display: grid; gap: 2px; }}
.orow {{ display: grid; grid-template-columns: 230px minmax(0, 1fr) 150px; align-items: center; gap: 12px; padding: 5px 0;
  border-radius: 4px; outline: none; }}
.orow:focus-visible {{ box-shadow: 0 0 0 2px var(--accent); }}
.orow:hover .oname, .orow:focus-visible .oname {{ color: var(--fg); }}
.oname {{ font: 500 0.82rem var(--mono); color: var(--fg2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
.orow.group .oname {{ font-family: var(--sans); font-weight: 600; color: var(--fg); }}
.obar {{ display: flex; gap: 2px; height: 16px; }}
.oseg {{ display: block; min-width: 0; }}
.oseg:last-child {{ border-radius: 0 4px 4px 0; }}
.oval {{ font: 0.8rem var(--mono); color: var(--fg2); font-variant-numeric: tabular-nums; white-space: nowrap; }}
.oval strong {{ color: var(--fg); font-weight: 600; }}
.osep {{ margin-top: 10px; padding-top: 10px; border-top: 1px solid var(--rule); font-size: 0.8rem; color: var(--muted); }}
.orow.axis {{ padding-top: 2px; }}
.oticks {{ position: relative; height: 16px; border-top: 1px solid var(--rule); }}
.oticks span {{ position: absolute; top: 2px; transform: translateX(-50%); font: 11px var(--mono); color: var(--muted); }}
.oticks span:first-child {{ transform: none; }} .oticks span:last-child {{ transform: translateX(-100%); }}
table.outcomes tbody.groups th {{ font-family: var(--sans); }}
table.outcomes tr.ghead th {{ font: 500 0.75rem var(--sans); color: var(--muted); padding-top: 14px; border-bottom: 1.5px solid var(--fg2); }}
@media (max-width: 640px) {{
  .orow {{ grid-template-columns: minmax(0, 1fr) auto; row-gap: 4px; }}
  .orow .obar, .orow .oticks {{ grid-column: 1 / -1; grid-row: 2; }}
  .orow.axis .oname {{ display: none; }}
  .orow.axis .oval {{ grid-row: 3; }}
}}
.tabs {{ display: flex; gap: 4px; flex-wrap: wrap; padding: 4px; background: var(--tint); border-radius: 8px; width: fit-content; }}
.tabs button {{ font: 500 0.9rem var(--sans); color: var(--fg2); background: transparent; border: 0; padding: 6px 14px; border-radius: 6px; cursor: pointer; }}
.tabs button[aria-selected="true"] {{ background: var(--bg); color: var(--fg); box-shadow: 0 0 0 1px var(--rule); }}
.tabs button:focus-visible {{ outline: 2px solid var(--accent); outline-offset: 1px; }}
.status, .note {{ color: var(--fg2); font-size: 0.92rem; }}
.charts {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 20px; }}
figure {{ margin: 0; min-width: 0; display: grid; gap: 6px; }}
figcaption {{ font-size: 0.88rem; color: var(--fg2); }}
.plot {{ position: relative; width: 100%; }}
.plot svg {{ display: block; width: 100%; height: auto; overflow: visible; }}
.plot text {{ font: 11px var(--mono); fill: var(--fg2); }}
.plot .lbl {{ fill: var(--fg); font-size: 11px; }}
.plot .axis line, .plot .gridline {{ stroke: var(--rule); stroke-width: 1; }}
.plot .budget {{ stroke: var(--muted); stroke-width: 1; }}
.plot .cross {{ stroke: var(--fg2); stroke-width: 1; }}
.tip {{ position: absolute; pointer-events: none; background: var(--bg); color: var(--fg); border: 1px solid var(--rule);
  border-radius: 6px; padding: 6px 8px; font: 12px var(--mono); box-shadow: 0 2px 8px rgb(0 0 0 / 0.12); white-space: nowrap; z-index: 2; }}
.tip .row {{ display: flex; gap: 8px; align-items: center; justify-content: space-between; }}
.tip .row span:last-child {{ font-variant-numeric: tabular-nums; }}
.empty {{ color: var(--muted); font-size: 0.88rem; padding: 24px 0; }}
ul.cases {{ margin: 0; padding-left: 18px; display: grid; gap: 4px; font-size: 0.88rem; }}
code {{ font: 0.82rem var(--mono); }}
.legend {{ display: flex; flex-wrap: wrap; gap: 6px 16px; font: 0.8rem var(--mono); color: var(--fg2); }}
.legend span {{ display: inline-flex; align-items: center; }}
ul.plain {{ margin: 0; padding-left: 18px; display: grid; gap: 6px; max-width: 74ch; color: var(--fg2); font-size: 0.92rem; }}
dl.truth {{ margin: 0; display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; font-size: 0.92rem; max-width: 80ch; }}
dl.truth dt {{ font-weight: 600; }} dl.truth dd {{ margin: 0; color: var(--fg2); }}
@media (max-width: 520px) {{ h1 {{ font-size: 1.6rem; }} dl.truth {{ grid-template-columns: 1fr; }} dl.truth dd {{ margin-bottom: 6px; }} }}
</style>
<div class="wrap">
<header style="display:grid;gap:10px">
  <div class="eyebrow">{esc(META["date"])} · {T:g} s a pair · {esc(META["machine"])}</div>
  <h1>{N_WORD.capitalize()} Solvers on {ON}</h1>
  <p class="lede">{META["lede"]}</p>
  <p class="note">{META["judged"]}</p>
</header>

<section aria-labelledby="h-solved">
  <h2 id="h-solved">Solved, every set</h2>
  <p class="note">Only correct answers count. A proof counts if no counterexample is known; a refutation counts if the engine that judges the set confirms that the two queries differ. Bold is the most in a column.</p>
  <div class="two">
    <div><h3>Proved equivalent (unsat)</h3><div class="scroll">{summary_table("unsat")}</div></div>
    <div><h3>Shown different (sat)</h3><div class="scroll">{summary_table("sat")}</div></div>
  </div>
  <h3>Solved, taken together</h3>
  <p class="note">A pair is solved if some solver in the group proves it or refutes it correctly. The rest are unsolved
    or rejected; each set's tab below splits them by solver.</p>
  <div class="scroll">{together_table()}</div>
</section>

<section aria-labelledby="h-sets">
  <h2 id="h-sets">Every answer, by set</h2>
  <div class="tabs" role="tablist" aria-label="Benchmark set">{tabs}</div>
  <div class="legend" aria-hidden="true">{"".join(f"<span>{key_swatch(s, d)}{esc(l)}</span>" for k, l, s, d in SOLVERS)}</div>
  {"".join(set_panel(s, l) for s, l in SETS)}
</section>

<section aria-labelledby="h-truth">
  <h2 id="h-truth">How an answer is judged</h2>
  <dl class="truth">{META["truth"]}</dl>
</section>

<section aria-labelledby="h-solvers">
  <h2 id="h-solvers">The solvers</h2>
  <div class="scroll"><table class="grid"><thead><tr><th scope="col">Name</th><th scope="col">What it is</th><th scope="col">Build</th></tr></thead><tbody>{solver_rows}</tbody></table></div>
</section>

<section aria-labelledby="h-caveats">
  <h2 id="h-caveats">Caveats</h2>
  <ul class="plain">{caveats}</ul>
</section>
</div>

<script type="application/json" id="series">{json.dumps(series)}</script>
<script type="application/json" id="curves">{json.dumps(curves, separators=(",", ":"))}</script>
<script>
(function () {{
  const SERIES = JSON.parse(document.getElementById("series").textContent);
  const BUDGET = {T:g};
  const tabs = [...document.querySelectorAll(".tabs button")];
  const panels = [...document.querySelectorAll("section.set")];
  let current = null;
  function show(set) {{
    current = set;
    tabs.forEach(b => b.setAttribute("aria-selected", String(b.dataset.set === set)));
    panels.forEach(p => {{ p.hidden = p.dataset.set !== set; }});
    try {{ localStorage.setItem("solver-set", set); history.replaceState(null, "", "#" + set); }} catch (e) {{}}
    draw();
  }}
  tabs.forEach(b => b.addEventListener("click", () => show(b.dataset.set)));
  let curves = null;
  const NS = "http://www.w3.org/2000/svg";
  function el(tag, attrs, parent) {{
    const e = document.createElementNS(NS, tag);
    for (const k in attrs) e.setAttribute(k, attrs[k]);
    if (parent) parent.appendChild(e);
    return e;
  }}
  function countAt(pts, t) {{ // points are (t_i, i), sorted: the count solved within t
    let lo = 0, hi = pts.length - 1, ans = 0;
    while (lo <= hi) {{ const m = (lo + hi) >> 1; if (pts[m][0] <= t) {{ ans = pts[m][1]; lo = m + 1; }} else hi = m - 1; }}
    return ans;
  }}
  function niceMax(v) {{
    if (v <= 5) return 5;
    const p = Math.pow(10, Math.floor(Math.log10(v))); const f = v / p;
    return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 2.5 ? 2.5 : f <= 5 ? 5 : 10) * p;
  }}
  function fmtN(v) {{ return v >= 10000 ? (v / 1000).toFixed(v % 1000 ? 1 : 0) + "K" : v.toLocaleString("en-US"); }}
  function plot(fig) {{
    const box = fig.querySelector(".plot");
    box.innerHTML = "";
    const data = (curves[fig.dataset.set] || {{}})[fig.dataset.kind] || {{}};
    const ser = SERIES.filter(s => (data[s.key] || []).length);
    if (!ser.length) {{ box.innerHTML = '<p class="empty">No solver gave a correct answer of this kind.</p>'; return; }}
    const W = Math.max(300, box.clientWidth), H = Math.round(Math.min(340, Math.max(240, W * 0.62)));
    const labW = 150, m = {{ l: 46, r: labW, t: 12, b: 34 }};
    const iw = W - m.l - m.r, ih = H - m.t - m.b;
    let tmin = Infinity;
    ser.forEach(s => {{ const p = data[s.key]; if (p.length) tmin = Math.min(tmin, p[0][0]); }});
    const lo = Math.floor(Math.log10(Math.max(1e-3, Math.min(tmin, 0.1)))), hi = Math.log10(BUDGET) + 0.05;
    const ymax = niceMax(Math.max(...ser.map(s => data[s.key][data[s.key].length - 1][1])));
    const x = t => m.l + (Math.log10(Math.max(t, Math.pow(10, lo))) - lo) / (hi - lo) * iw;
    const y = v => m.t + ih - v / ymax * ih;
    const svg = el("svg", {{ viewBox: `0 0 ${{W}} ${{H}}`, width: W, height: H }}, box);
    // grid and ticks
    const yt = 5; for (let i = 0; i <= yt; i++) {{
      const v = ymax * i / yt, yy = y(v);
      el("line", {{ class: "gridline", x1: m.l, x2: m.l + iw, y1: yy, y2: yy }}, svg);
      el("text", {{ x: m.l - 6, y: yy + 4, "text-anchor": "end" }}, svg).textContent = fmtN(Math.round(v));
    }}
    for (let e = lo; e <= Math.floor(hi); e++) {{
      const t = Math.pow(10, e), xx = x(t);
      el("line", {{ class: "gridline", x1: xx, x2: xx, y1: m.t, y2: m.t + ih }}, svg);
      el("text", {{ x: xx, y: m.t + ih + 16, "text-anchor": "middle" }}, svg).textContent = t >= 1 ? t + " s" : t + "";
    }}
    el("text", {{ x: m.l + iw / 2, y: H - 2, "text-anchor": "middle" }}, svg).textContent = "time to answer (log scale)";
    const by = el("text", {{ x: 12, y: m.t + ih / 2, "text-anchor": "middle", transform: `rotate(-90 12 ${{m.t + ih / 2}})` }}, svg);
    by.textContent = "pairs solved";
    // the time budget: a vertical line
    const bx = x(BUDGET);
    el("line", {{ class: "budget", x1: bx, x2: bx, y1: m.t, y2: m.t + ih, "stroke-dasharray": "2 3" }}, svg);
    // curves
    const ends = [];
    ser.forEach(s => {{
      const p = data[s.key];
      let d = `M${{x(p[0][0]).toFixed(1)}},${{y(0).toFixed(1)}}`;
      let prevY = y(0);
      p.forEach(([t, i]) => {{ const xx = x(t).toFixed(1); d += `L${{xx}},${{prevY.toFixed(1)}}L${{xx}},${{y(i).toFixed(1)}}`; prevY = y(i); }});
      const last = p[p.length - 1];
      el("path", {{ d, fill: "none", stroke: `var(--s${{s.slot}})`, "stroke-width": 2, "stroke-linejoin": "round",
        "stroke-linecap": "round", "stroke-dasharray": s.dashed === true ? "6 4" : s.dashed === "dot" ? "1 3.5" : "none" }}, svg);
      el("circle", {{ cx: x(last[0]), cy: y(last[1]), r: 4, fill: `var(--s${{s.slot}})`, stroke: "var(--bg)", "stroke-width": 2 }}, svg);
      ends.push({{ s, x: x(last[0]), y: y(last[1]), n: last[1] }});
    }});
    // end labels in a column right of the plot, joined to each curve's end by a leader
    ends.sort((a, b) => a.y - b.y);
    const gap = 14; const ys = ends.map(e => e.y);
    for (let i = 1; i < ys.length; i++) ys[i] = Math.max(ys[i], ys[i - 1] + gap);
    const over = ys[ys.length - 1] - (m.t + ih); if (over > 0) for (let i = 0; i < ys.length; i++) ys[i] -= over;
    for (let i = ys.length - 2; i >= 0; i--) ys[i] = Math.min(ys[i], ys[i + 1] - gap);
    const lx = m.l + iw + 14;
    ends.forEach((e, i) => {{
      el("path", {{ d: `M${{e.x + 5}},${{e.y}}L${{lx - 4}},${{ys[i]}}`, fill: "none", stroke: `var(--s${{e.s.slot}})`, "stroke-width": 1, opacity: 0.7 }}, svg);
      const t = el("text", {{ class: "lbl", x: lx, y: ys[i] + 4 }}, svg);
      t.textContent = `${{fmtN(e.n)}} ${{e.s.label}}`;
    }});
    // hover: a crosshair at a time and each solver's count within it
    const cross = el("line", {{ class: "cross", y1: m.t, y2: m.t + ih, visibility: "hidden" }}, svg);
    const hit = el("rect", {{ x: m.l, y: m.t, width: iw, height: ih, fill: "transparent" }}, svg);
    const tip = document.createElement("div"); tip.className = "tip"; tip.hidden = true; box.appendChild(tip);
    function move(ev) {{
      const r = svg.getBoundingClientRect(); const px = (ev.clientX - r.left) * W / r.width;
      if (px < m.l || px > m.l + iw) {{ leave(); return; }}
      const t = Math.pow(10, lo + (px - m.l) / iw * (hi - lo));
      cross.setAttribute("x1", px); cross.setAttribute("x2", px); cross.setAttribute("visibility", "visible");
      const rows = ser.map(s => [s, countAt(data[s.key], t)]).sort((a, b) => b[1] - a[1]);
      tip.replaceChildren();
      const h = document.createElement("div"); h.textContent = `within ${{t < 1 ? t.toFixed(t < 0.1 ? 3 : 2) : t.toFixed(1)}} s`;
      h.style.color = "var(--fg2)"; tip.appendChild(h);
      rows.forEach(([s, c]) => {{
        const row = document.createElement("div"); row.className = "row";
        const a = document.createElement("span"); a.innerHTML = `<svg width="14" height="8" aria-hidden="true"><line x1="1" y1="4" x2="13" y2="4" stroke="var(--s${{s.slot}})" stroke-width="2.5" ${{s.dashed === true ? 'stroke-dasharray="4 2"' : s.dashed === "dot" ? 'stroke-dasharray="1 2.5"' : ""}}/></svg> `;
        a.appendChild(document.createTextNode(s.label));
        const b = document.createElement("span"); b.textContent = c.toLocaleString("en-US");
        row.append(a, b); tip.appendChild(row);
      }});
      tip.hidden = false;
      const bw = box.clientWidth, tw = tip.offsetWidth, left = (px * r.width / W);
      tip.style.left = Math.max(0, Math.min(bw - tw, left + (left > bw / 2 ? -tw - 12 : 12))) + "px";
      tip.style.top = "8px";
    }}
    function leave() {{ cross.setAttribute("visibility", "hidden"); tip.hidden = true; }}
    hit.addEventListener("pointermove", move); hit.addEventListener("pointerleave", leave);
    hit.addEventListener("pointerdown", move);
  }}
  function draw() {{
    if (!curves) return;
    document.querySelectorAll(`section.set[data-set="${{current}}"] figure.chart`).forEach(plot);
  }}
  // the outcome bars: hover or focus a row for its counts
  const ONAMES = {json.dumps({o: l for o, l, _, _ in OUTS})}, OICON = {json.dumps({o: sym for o, _, _, sym in OUTS})};
  document.querySelectorAll(".ochart").forEach(chart => {{
    const total = +chart.dataset.total;
    const tip = document.createElement("div"); tip.className = "tip"; tip.hidden = true; chart.appendChild(tip);
    function showTip(row, hot, ev) {{
      const c = JSON.parse(row.dataset.counts);
      tip.replaceChildren();
      const h = document.createElement("div"); h.textContent = row.dataset.label; h.style.fontWeight = "600"; tip.appendChild(h);
      Object.keys(ONAMES).forEach(o => {{
        const r = document.createElement("div"); r.className = "row";
        if (o === hot) r.style.fontWeight = "600";
        const a = document.createElement("span");
        a.innerHTML = `<i class="osw" style="background:var(--o-${{o}});width:9px;height:9px"></i> ` + (OICON[o] ? `<span class="sico">${{OICON[o]}}</span>` : "");
        a.appendChild(document.createTextNode(ONAMES[o]));
        const b = document.createElement("span");
        b.textContent = `${{c[o].toLocaleString("en-US")}}  ${{(100 * c[o] / total).toFixed(1)}}%`;
        r.append(a, b); tip.appendChild(r);
      }});
      tip.hidden = false;
      const cr = chart.getBoundingClientRect(), rr = row.getBoundingClientRect();
      const x = ev && ev.clientX ? ev.clientX - cr.left : rr.left - cr.left + rr.width / 2;
      const tw = tip.offsetWidth;
      tip.style.left = Math.max(0, Math.min(cr.width - tw, x + (x > cr.width / 2 ? -tw - 12 : 12))) + "px";
      tip.style.top = (rr.bottom - cr.top + 4) + "px";
    }}
    chart.querySelectorAll(".orow:not(.axis)").forEach(row => {{
      row.addEventListener("pointermove", ev => showTip(row, ev.target.dataset && ev.target.dataset.o, ev));
      row.addEventListener("pointerleave", () => {{ tip.hidden = true; }});
      row.addEventListener("focus", () => showTip(row, null, null));
      row.addEventListener("blur", () => {{ tip.hidden = true; }});
    }});
  }});
  let saved = null; try {{ saved = localStorage.getItem("solver-set"); }} catch (e) {{}}
  const SETS = tabs.map(b => b.dataset.set), hash = location.hash.slice(1);  // #calcite opens that set
  show(SETS.includes(hash) ? hash : SETS.includes(saved) ? saved : SETS[0]);
  curves = JSON.parse(document.getElementById("curves").textContent);  // inline: the page opens from disk too
  draw();
  let rt = null; window.addEventListener("resize", () => {{ clearTimeout(rt); rt = setTimeout(draw, 120); }});
}})();
</script>
'''
open(f"{OUT}/index.html", "w").write(page)
print(f"wrote {OUT}/index.html ({len(page) // 1024} KB) and cactus.json ({os.path.getsize(f'{OUT}/cactus.json') // 1024} KB)")
