#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Which engine judges a set, and which rendering of its case files that engine reads.

    python3 -I suite_engine.py leetcode            # mysql
    python3 -I suite_engine.py leetcode cases      # cases-mysql

The engine is the one `bench/compare/suites.toml` names, unless `$ENGINE_OVERRIDES` (config.sh)
names another for the set, as `spider=postgres`: Spider is written for SQLite, and its case files
are still written for PostgreSQL only.

A set's pairs are written once in PostgreSQL's spelling, `cases/`, which every runner reads. A set
that MySQL judges is written a second time in MySQL's, `cases-mysql/`, which sqleq and the replay
read: the same pairs under the same paths, with `-- dialect: mysql` on top.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
COMPARE = os.environ.get("COMPARE") or os.path.join(os.path.dirname(HERE), "compare")
NAMES = {"postgres": "PostgreSQL", "mysql": "MySQL", "sqlite": "SQLite"}


def engine_of(set_):
    for item in os.environ.get("ENGINE_OVERRIDES", "spider=postgres").split():
        name, _, engine = item.partition("=")
        if name == set_ and engine:
            return engine
    if COMPARE not in sys.path:
        sys.path.insert(0, COMPARE)
    from lib import suites
    return suites.get(set_)["engine"]


def rendering(engine):
    """The directory of case files an engine reads: `cases` in PostgreSQL's spelling (which SQLite
    reads too), `cases-mysql` in MySQL's."""
    return "cases-mysql" if engine == "mysql" else "cases"


if __name__ == "__main__":
    e = engine_of(sys.argv[1])
    print(rendering(e) if sys.argv[2:] == ["cases"] else e)
