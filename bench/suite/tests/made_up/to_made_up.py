#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""An exporter of the made-up suite of the tests, in the shape of the benchmark suite's:

    to_made_up.py CASES --out DIR [--as-written]

writes DIR/pairs.jsonlines, a line a pair it exports, and DIR/export.jsonl, a line a pair:
`case`, `exported`, `position` (its line in pairs.jsonlines), `changed`, `refused`. It refuses
a pair written for SQLite, and says of a pair written for MySQL what it changed. With
`--as-written` it hands a pair written for SQLite over as it is, and says so.
"""
import json
import os
import re
import sys


def main(cases, out, as_written=False):
    os.makedirs(out, exist_ok=True)
    files = sorted(os.path.relpath(os.path.join(d, f), cases) for d, _, fs in os.walk(cases) for f in fs if f.endswith(".sql"))
    with open(os.path.join(out, "pairs.jsonlines"), "w") as pairs, open(os.path.join(out, "export.jsonl"), "w") as log:
        position = 0
        for case in files:
            text = open(os.path.join(cases, case)).read()
            dialect = (re.search(r"(?m)^-- dialect:\s*(\w+)", text) or [None, "postgres"])[1]
            if dialect == "sqlite" and not as_written:
                log.write(json.dumps({"case": case, "exported": False, "refused": "the made-up tool reads no SQLite"}) + "\n")
                continue
            queries = [line for line in text.splitlines() if line.strip() and not line.startswith("--")]
            changed = ["a backtick written as a double quote"] if dialect == "mysql" else []
            if dialect == "sqlite":
                changed.append("written in sqlite, which the made-up tool does not read: handed over as written")
            pairs.write(json.dumps({"q1": queries[-2].replace("`", '"'), "q2": queries[-1].replace("`", '"')}) + "\n")
            log.write(json.dumps({"case": case, "exported": True, "position": position, "changed": changed}) + "\n")
            position += 1


if __name__ == "__main__":
    if len(sys.argv) not in (4, 5) or sys.argv[2] != "--out" or sys.argv[4:] not in ([], ["--as-written"]):
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[3], len(sys.argv) == 5)
