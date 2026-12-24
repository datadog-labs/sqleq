#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What a pass ran on and with: PASS/provenance.json, one entry for every start of its run stage.

    python3 -I bench/suite/provenance.py PASS      # what run_suite.py writes when the run stage starts

An entry has the machine (CPU, cores, memory, kernel), the slots, the run file, this checkout's
commit and the benchmark suite's, and for every tool of the run its table of tools.toml, the
commit of each checkout its `needs` name, and the values of its `needs` and `settings`; then the
versions of the engines and interpreters. A pass that was stopped and started again has two
entries, and they should agree. What each step took is PASS/stats.tsv.

No password is written: a variable whose name says URL, PASSWORD, TOKEN, SECRET or KEY is left
out, and the MySQL server is asked for its version, not named.
"""
import importlib.util
import json
import os
import platform
import re
import sqlite3
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pin   # noqa: E402

_spec = importlib.util.spec_from_file_location("december", os.path.join(os.path.dirname(HERE), "verieql-comparison", "provenance.py"))
december = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(december)   # sh, first, head, mysql_version: as the passes of December were described

SECRET = re.compile(r"URL|PASS|PW|TOKEN|SECRET|KEY", re.I)


def entry(pass_dir, run, tools, env):
    sh, first, head = december.sh, december.first, december.head
    E = env.get
    lscpu = dict(line.split(":", 1) for line in (sh("lscpu") or "").splitlines() if ":" in line)
    reserved, slots = pin.read_table(os.path.join(pass_dir, "slots.tsv"))
    said = {}
    for name, tool in tools.items():
        names = [v for v in list(tool.get("needs", [])) + list(tool.get("settings", [])) if not SECRET.search(v)]
        python = tool["python"]
        python = E(python[1:], "") if python.startswith("$") else python
        said[name] = {"entry": tool, "values": {v: E(v) for v in names},
                      "checkouts": {v: head(E(v)) for v in names if E(v) and os.path.isdir(os.path.join(E(v), ".git"))},
                      "python": first(sh(python, "--version")) if python else None}
    java = {v: first(sh(os.path.join(E(v), "bin", "java"), "-version")) for v in sorted(env) if v.endswith("JAVA_HOME") and E(v)}
    pg = os.path.join(E("PG_BIN"), "postgres") if E("PG_BIN") else "postgres"
    return {
        "written": sh("date", "-u", "+%F %T"),
        "machine": {
            "host": platform.node(), "os": first(sh("sh", "-c", ". /etc/os-release && echo $PRETTY_NAME")),
            "kernel": platform.release(), "arch": platform.machine(),
            "cpu": (lscpu.get("Model name") or "").strip(), "logical_cpus": os.cpu_count(),
            "sockets": (lscpu.get("Socket(s)") or "").strip(), "cores_per_socket": (lscpu.get("Core(s) per socket") or "").strip(),
            "threads_per_core": (lscpu.get("Thread(s) per core") or "").strip(),
            "memory_kb": first(sh("awk", "/^MemTotal/ { print $2 }", "/proc/meminfo")),
        },
        "slots": {"reserved_cpus": reserved, "table": [{"slot": s, "cpus": cpus, "node": node} for s, cpus, node in slots]},
        "run": {**run, "settings": {k: ("not written" if SECRET.search(k) else v) for k, v in run["settings"].items()}},
        "sqleq": head(os.path.dirname(os.path.dirname(HERE))),
        "suite": head(run["suite"]),
        "tools": said,
        "checkouts": {d: head(os.path.join(E("TOOLS", ""), d)) for d in ("qed", "qed-parser")},   # QED's are named by files in them
        "versions": {"java": java, "python": platform.python_version(), "postgres": first(sh(pg, "--version")),
                     "mysql": december.mysql_version(E("SQLEQ_MYSQL_URL")), "sqlite_of_python": sqlite3.sqlite_version,
                     "sqlite": first(sh("sqlite3", "--version"))},
    }


def write(pass_dir, run, tools, env):
    path = os.path.join(pass_dir, "provenance.json")
    starts = []
    if os.path.exists(path):
        with open(path) as f:
            starts = json.load(f)["starts"]
    starts.append(entry(pass_dir, run, tools, env))
    with open(path + ".part", "w") as f:
        json.dump({"starts": starts}, f, indent=1)
        f.write("\n")
    os.replace(path + ".part", path)


def main(pass_dir):
    import run_suite
    run = run_suite.read_run(os.path.join(pass_dir, "run.toml"))
    tools = run_suite.load_tools(os.path.join(pass_dir, "tools.toml"), run["tools"])
    write(pass_dir, run, tools, run_suite.config_env(run["settings"]))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1].rstrip("/"))
