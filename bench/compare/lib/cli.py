# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What the two commands share: naming the engine, a session per thread, lines that resume."""
import argparse
import collections
import json
import os
import sys
import threading
from concurrent.futures import ThreadPoolExecutor

from . import engines, suites


def parser(description):
    ap = argparse.ArgumentParser(description=description, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--suite", help="a suite of suites.toml: its engine and its lexer")
    ap.add_argument("--engine", choices=engines.NAMES, help="the engine, instead of the suite's own")
    ap.add_argument("--lexer", choices=engines.NAMES, help="how the case files are cut (default: the suite's, "
                    "else each file's own dialect)")
    ap.add_argument("--cases", required=True, help="the directory the case paths are relative to")
    ap.add_argument("-j", "--jobs", type=int, default=4, help="evaluations at once (default 4)")
    ap.add_argument("--timeout", type=float, default=60.0, help="seconds a statement may take (default 60)")
    ap.add_argument("--any-version", action="store_true", help="take a server of another version than the "
                    "comparison is about")
    ap.add_argument("--resume", action="store_true", help="keep the lines the output already has")
    return ap


def choose(args, ap):
    """(engine name, lexer or None, suite name or None) from the arguments."""
    suite = suites.get(args.suite) if args.suite else None
    engine = args.engine or (suite and suite["engine"])
    if not engine:
        ap.error("name a --suite or an --engine")
    return engine, args.lexer or (suite and suite["lexer"]), args.suite


def run(args, engine_name, items, work, key, out_path, meta):
    """`work(session, item)` for each item, `args.jobs` at once, one JSON line each into `out_path`
    in the order of `items`. With --resume, an item whose `key(item)` the output has is kept."""
    done = set()
    if args.resume and os.path.exists(out_path):
        whole = []
        with open(out_path, encoding="utf-8") as f:
            for line in f:
                try:
                    done.add(json.loads(line)["key"])
                    whole.append(line.rstrip("\n") + "\n")
                except (ValueError, KeyError, TypeError):
                    pass   # a line cut off by an interrupted run: dropped, and its item is done again
        with open(out_path + ".part", "w", encoding="utf-8") as f:
            f.writelines(whole)
        os.replace(out_path + ".part", out_path)
    todo = [it for it in items if key(it) not in done]
    try:
        engine = engines.start(engine_name, timeout=args.timeout, any_version=args.any_version)
    except engines.EngineError as e:
        sys.exit(f"{engine_name}: {e}")
    local = threading.local()

    def one(item):
        if not hasattr(local, "session"):
            local.session = engine.session()
        try:
            row = work(local.session, item)
        except Exception as e:   # one item never ends the run: it is recorded, and looked at
            row = {"outcome": "harness-error", "detail": f"{type(e).__name__}: {e}"}
        return {"key": key(item), **row}

    counts = collections.Counter()
    try:
        with ThreadPoolExecutor(max(1, args.jobs)) as ex, \
                open(out_path, "a" if args.resume else "w", encoding="utf-8") as out:
            for row in ex.map(one, todo):
                out.write(json.dumps(row, ensure_ascii=False) + "\n")
                out.flush()
                counts[str(row.get("outcome", row.get("accepts")))] += 1
        info = engine.describe()
    finally:
        engine.stop()
    with open(out_path + ".meta.json", "w", encoding="utf-8") as f:
        json.dump({**meta, **info, "items": len(items), "kept": len(items) - len(todo), "this_run": dict(counts)},
                  f, indent=1)
        f.write("\n")
    print(f"{engine_name} {info['version']}: {len(todo)} done" + (f", {len(items) - len(todo)} kept" if done else "")
          + "; " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items(), key=lambda kv: -kv[1])), file=sys.stderr)
