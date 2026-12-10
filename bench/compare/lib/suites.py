# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The table of suites (`suites.toml`): which engine judges each, and how its case files are cut.

    suites.get("leetcode")   # {"engine": "mysql", "lexer": "mysql", "also": ["postgres"], ...}
"""
import os
import sys

from . import sqltext

PATH = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "suites.toml")
ENGINES = ("postgres", "mysql", "sqlite")


def load(path=PATH):
    if sys.version_info < (3, 11):
        raise SystemExit("bench/compare needs Python 3.11 or later (tomllib)")
    import tomllib
    with open(path, "rb") as f:
        table = tomllib.load(f)
    for name, s in table.items():
        for key in ("source", "written_for", "lexer", "engine", "also"):
            if key not in s:
                raise ValueError(f"{path}: [{name}] has no {key}")
        if s["lexer"] not in sqltext.DIALECTS:
            raise ValueError(f"{path}: [{name}] lexer {s['lexer']!r}")
        for e in [s["engine"], *s["also"]]:
            if e not in ENGINES:
                raise ValueError(f"{path}: [{name}] engine {e!r}")
    return table


def get(name, path=PATH):
    table = load(path)
    if name not in table:
        raise SystemExit(f"no suite {name!r} in {path}: one of {', '.join(sorted(table))}")
    return table[name]
