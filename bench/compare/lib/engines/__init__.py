# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The engines an answer can be judged on: `postgres` (17), `mysql` (8.4) and `sqlite`.

    engine = engines.start("sqlite")
    session = engine.session()                       # one per thread
    base.judge(session, case, ["INSERT INTO t VALUES (1)"])   # {"outcome": ..., "detail": ...}
    engine.stop()

Each engine module has an `Engine` (`start`, `stop`, `session`, `describe`) whose sessions answer
`evaluate(case, inserts)` and `accepts(case)`; `base.py` says what the answers mean.
"""
from . import base
from .base import EngineError, judge   # noqa: F401

NAMES = ("postgres", "mysql", "sqlite")


def start(name, **options):
    """The named engine, started. `EngineError` if it cannot be: no binary, no server, wrong version."""
    if name == "postgres":
        from . import postgres as module
    elif name == "mysql":
        from . import mysql as module
    elif name == "sqlite":
        from . import sqlite as module
    else:
        raise base.EngineError(f"unknown engine {name!r}: one of {', '.join(NAMES)}")
    return module.Engine(**options).start()
