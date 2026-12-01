# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""normalize.py <raw.out> <manifest.jsonl> <out.jsonl>: one line per pair, joined to sqleq's case by position.

state:   VeriEQL's last state (NEQ, TMO, NSE, NIE, SYN, UNK, OTE, OOM).
bound:   for NEQ, the bound of the counterexample; otherwise the largest bound found EQU (0: none).
seconds: wall seconds of the whole check, process starts included (`wall` from run_verieql.py).
"""
import json, sys
raw, manifest, out = sys.argv[1:4]
M = [json.loads(l) for l in open(manifest) if l.strip()]
R = [json.loads(l) for l in open(raw) if l.strip()]
assert len(R) <= len(M), (len(R), len(M))  # fewer for a sample (VQ_POSITIONS)
with open(out, "w") as w:
    for r in R:
        m = M[r["position"]]
        assert m["index"] == r["index"], (m, r["index"])
        s = r["states"]
        lead = 0
        while lead < len(s) and s[lead] == "EQU":
            lead += 1
        state = s[-1] if s else None
        bound = len(s) if state == "NEQ" else lead
        w.write(json.dumps({"case": m["case"], "index": r["index"], "state": state, "bound": bound,
                            "seconds": r["wall"], "err": r.get("err")}) + "\n")
