#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Which pairs an engine takes at all: each case's schema and both queries, on empty tables.

    python3 -I engine_accepts.py --suite leetcode --cases cases/ accepts.jsonl
    python3 -I engine_accepts.py --engine postgres --lexer mysql --cases cases/ accepts.pg.jsonl

Every `.sql` file under `--cases` is a case. Each output line:

    {"key": "175/00012.sql", "case": "175/00012.sql", "accepts": false, "schema": null,
     "queries": [null, {"code": "42803", "error": "column \\"e.name\\" must appear in the GROUP BY clause…"}]}

`schema` is the engine's error on the schema, and then no query is tried; `queries` has an error
for each query the engine rejects, and null for one it runs. A pair the reference engine rejects
cannot be refuted there, so a proof of it is one nothing can check: such pairs are counted apart.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from lib import casefile, cli   # noqa: E402


def main():
    ap = cli.parser(__doc__)
    ap.add_argument("out", help="the output, one JSON object a line")
    args = ap.parse_args()
    engine, lexer, suite = cli.choose(args, ap)

    names = []
    for root, dirs, files in os.walk(args.cases):
        dirs.sort()
        for f in sorted(files):
            if f.endswith(".sql"):
                names.append(os.path.relpath(os.path.join(root, f), args.cases))
    names.sort()

    def work(session, name):
        try:
            case = casefile.read(os.path.join(args.cases, name), lexer)
        except (OSError, casefile.CaseError) as e:
            return {"case": name, "accepts": None, "outcome": "no-case", "detail": str(e)}
        return {"case": name, **session.accepts(case)}

    cli.run(args, engine, names, work, lambda name: name, args.out,
            {"command": "engine_accepts", "suite": suite, "lexer": lexer})


if __name__ == "__main__":
    main()
