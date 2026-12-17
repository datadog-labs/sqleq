#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""provenance.py PASS: what a pass of run_slots.sh ran on and with, as JSON on stdout.

    python3 -I provenance.py ~/runs/pass1 > ~/runs/pass1/provenance.json     # after config.sh

The machine (CPU, cores, memory, kernel), the slots and their limits, the settings (T, the deal's
seed, the sets), sqleq's commit and each tool's, the versions of the JDK, Python, PostgreSQL and
MySQL, and for every step its seconds and each slot's exit code, rows, peak memory, OOM kills, CPU
time and tries (PASS/stats.tsv). No password: the MySQL server is asked for its version, its URL is not
written.
"""
import json, os, platform, re, subprocess, sys, urllib.parse


def sh(*cmd, env=None):
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=30, env=env)
        return (r.stdout or r.stderr).strip()
    except (OSError, subprocess.SubprocessError):
        return None


def first(text):
    return text.splitlines()[0] if text else None


def head(path):
    """The commit of a checkout, and whether files in it are changed (a patch setup.sh applied counts)."""
    if not path or not os.path.isdir(os.path.join(path, ".git")):
        return None
    return {"commit": sh("git", "-C", path, "rev-parse", "HEAD"),
            "changed_files": len((sh("git", "-C", path, "status", "--porcelain") or "").splitlines())}


def mysql_version(url):
    if not url:
        return None
    u = urllib.parse.urlparse(url)
    env = dict(os.environ, MYSQL_PWD=urllib.parse.unquote(u.password or ""))
    return first(sh("mysql", "-h", u.hostname or "127.0.0.1", "-P", str(u.port or 3306), "-u", u.username or "root",
                    "-N", "-e", "select version()", env=env))


def steps(pass_dir):
    """PASS/stats.tsv by set and step: the last line of each slot (a rerun writes another)."""
    cols = ["set", "step", "slot", "exit", "seconds", "rows", "pairs", "memory_peak", "oom_kills", "cpu_usec"]
    last, tries, out = {}, {}, {}
    p = f"{pass_dir}/stats.tsv"
    for l in (open(p) if os.path.exists(p) else []):
        r = dict(zip(cols, l.rstrip("\n").split("\t")))
        k = (r["set"], r["step"], r["slot"])
        last[k], tries[k] = r, tries.get(k, 0) + 1
    for (set_, step, slot), r in last.items():
        s = out.setdefault(set_, {}).setdefault(step, {"seconds": 0, "slots": {}})
        num = {k: (int(r[k]) if re.fullmatch(r"-?\d+", r[k] or "") else None) for k in cols[3:]}
        s["seconds"] = max(s["seconds"], num["seconds"] or 0)
        num["tries"] = tries[(set_, step, slot)]   # above one: the slot failed and ran the step again, alone
        s["slots"][slot] = num
    return out


def main(pass_dir):
    E = os.environ.get
    lscpu = dict(l.split(":", 1) for l in (sh("lscpu") or "").splitlines() if ":" in l)
    slots = [l.rstrip("\n").split("\t") for l in open(f"{pass_dir}/slots.tsv") if l.strip()]
    tools = {k: head(E(v)) for k, v in (("verieql", "VERIEQL_DIR"), ("sqlsolver", "SQLSOLVER_DIR"),
                                        ("sqlution", "SQLUTION_DIR"), ("sqlwitness", "SQLWITNESS_DIR"),
                                        ("parseval", "PARSEVAL_DIR"))}
    tools["qed_prover"] = head(os.path.join(E("TOOLS", ""), "qed"))
    tools["qed_parser"] = head(os.path.join(E("TOOLS", ""), "qed-parser"))
    java = os.path.join(E("JAVA_HOME"), "bin", "java") if E("JAVA_HOME") else "java"
    pg = os.path.join(E("PG_BIN"), "postgres") if E("PG_BIN") else "postgres"
    out = {
        "written": sh("date", "-u", "+%F %T"),
        "machine": {
            "host": platform.node(), "os": first(sh("sh", "-c", ". /etc/os-release && echo $PRETTY_NAME")),
            "kernel": platform.release(), "arch": platform.machine(),
            "cpu": (lscpu.get("Model name") or "").strip(), "logical_cpus": os.cpu_count(),
            "sockets": (lscpu.get("Socket(s)") or "").strip(), "cores_per_socket": (lscpu.get("Core(s) per socket") or "").strip(),
            "threads_per_core": (lscpu.get("Thread(s) per core") or "").strip(),
            "memory_kb": first(sh("awk", "/^MemTotal/ { print $2 }", "/proc/meminfo")),
        },
        "slots": {"pin": E("SLOT_PIN", "cgroup"), "cores": E("SLOT_CORES", "2"), "memory": E("SLOT_MEM", "16G"),
                  "reserved_cpus": next((s[1] for s in slots if s[0] == "reserved"), None),
                  "table": [{"slot": s[0], "cpus": s[1], "node": s[2]} for s in slots if s[0] != "reserved"]},
        "settings": {k: E(k) for k in ("T", "FUZZ_T", "CVC5_BOUND", "SETS", "SAMPLE", "SEED", "ENGINE_OVERRIDES",
                                       "SQLUTION_JVM_OPTS")},
        "slices": json.load(open(f"{pass_dir}/slices.json")) if os.path.exists(f"{pass_dir}/slices.json") else None,
        "sqleq": head(E("SQLEQ")),
        "tools": tools,
        "pins": {k: E(k) for k in ("VERIEQL_COMMIT",)},
        "versions": {"java": first(sh(java, "-version")), "python": platform.python_version(),
                     "tools_python": first(sh(E("PYTHON", "python3"), "--version")),
                     "postgres": first(sh(pg, "--version")), "mysql": mysql_version(E("SQLEQ_MYSQL_URL"))},
        "steps": steps(pass_dir),
    }
    json.dump(out, sys.stdout, indent=1)
    print()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1].rstrip("/"))
