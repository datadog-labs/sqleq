#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Replay counterexamples on the engine that judges their suite.

    python3 -I validate.py --suite leetcode --cases cases/ witnesses.jsonl out.jsonl
    python3 -I validate.py --engine postgres --lexer mysql --cases cases/ witnesses.jsonl out.pg.jsonl

Each input line names a case file and gives the rows a tool claims tell its two queries apart:

    {"case": "175/00012.sql", "witness": ["INSERT INTO shops VALUES (1, NULL)"], "tool": "…"}

`witness` is a list of single INSERT statements in the engine's SQL; `[]` is the empty database,
and a line without the field is passed over. Each output line repeats the input's other fields and
adds the engine's answer:

    {"key": 0, "case": "175/00012.sql", "tool": "…", "outcome": "differ", "detail": "2 and 1 rows"}

`outcome` is one of lib/engines/base.py's, or `no-case` when the file is not a case. Only `differ`
says the pair is not equivalent on that engine. `out.jsonl.meta.json` records the engine, its
version and the settings it ran under.

The engine is the suite's own (suites.toml), or the one `--engine` names: replaying on a second
engine is how the pairs both agree on are found. The case's schema must be in that engine's
spelling.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from lib import casefile, cli, engines   # noqa: E402


def main():
    ap = cli.parser(__doc__)
    ap.add_argument("--field", default="witness", help="the input field that holds the rows (default: witness)")
    ap.add_argument("witnesses", help="the input, one JSON object a line")
    ap.add_argument("out", help="the output, one JSON object a line")
    args = ap.parse_args()
    engine, lexer, suite = cli.choose(args, ap)

    items = []
    with open(args.witnesses, encoding="utf-8") as f:
        for n, line in enumerate(f):
            if line.strip():
                d = json.loads(line)
                if isinstance(d.get(args.field), list) and d.get("case"):
                    items.append((n, d))

    def work(session, item):
        n, d = item
        row = {k: v for k, v in d.items() if k != args.field}
        try:
            case = casefile.read(os.path.join(args.cases, d["case"]), lexer)
        except (OSError, casefile.CaseError) as e:
            return {**row, "outcome": "no-case", "detail": str(e)}
        return {**row, **engines.judge(session, case, d[args.field])}

    cli.run(args, engine, items, work, lambda item: item[0], args.out,
            {"command": "validate", "suite": suite, "lexer": lexer, "field": args.field})


if __name__ == "__main__":
    main()
