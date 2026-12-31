#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""One pass of the tools of tools.toml over sets of the benchmark suite.

    python3 -I bench/suite/run_suite.py RUN.toml PASS [--stages items,run,merge] [--redo SET.TOOL ...]
    python3 -I bench/suite/run_suite.py --release      # the machine as it was, after a run that died

RUN.toml says everything about the run and has no defaults (README.md, The run file). PASS is
where the pass is written, and a pass that stopped goes on where it stopped:

    items   for every set and tool, the suite's exporter turns the set into the tool's input, and
            the set's pairs are dealt to the slots: PASS/items/SET/TOOL.jsonl has one item for a
            pair the tool is run on, with its slot, and TOOL.na.jsonl the pairs it is not run on
            and why. A pair is in the same slot for every tool
    run     a step is a set and a tool: every slot answers its items of the step at the same
            time (slot_worker.py), and no two steps run at once. PASS/slots/SET/TOOL/sNN/ has
            the slot's rows and log, PASS/stats.tsv a line for every slot of every step
    merge   PASS/runs/SET/TOOL.jsonl: one record (record.py) for every pair of the set the pass
            covers, in the manifest's order

A run of a selection of the suite (`selection`, in RUN.toml) covers the pairs the selection names
and no other, and every exporter is asked to hand a pair over as it is written, whatever dialect
the tool reads (the exporters' `--as-written`): a selection is made of pairs that are one text
for every engine, and every tool is then given the same text of the same pairs.

Exit status: 0; 2 for a run file or a set-up that will not do; 3 when the machine paused during
a step (its timings are spoiled: `--redo SET.TOOL`); 4 when a slot failed twice; 5 when a step
answered nothing (the tool does not start).
"""
import argparse
import fcntl
import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import time
import tomllib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import items as items_of   # noqa: E402
import pin                 # noqa: E402
import provenance          # noqa: E402
import record              # noqa: E402

CONFIG = os.path.join(os.path.dirname(HERE), "verieql-comparison")
STAGES = ("items", "run", "merge")
PINS = ("cgroup", "taskset", "none")
LOCK = "/tmp/sqleq-bench.lock"
PAUSE = 60   # seconds this process may lose between two looks before the step counts as paused

# RUN.toml: every key, and what it must be
KEYS = {
    "suite": str,      # the benchmark suite's checkout (`~` is the home directory)
    "sets": list,      # its sets to run, by name; ["*"] for every set that has case files
    "tools": list,     # the tables of tools.toml to run, in this order within a set
    "t": (int, float),       # seconds a pair
    "grace": (int, float),   # seconds past t at which a driver stops a pair that has not answered
    "seed": int,       # of the shuffle that deals a set's pairs
    "sample": (int, float),  # 0: every pair. 0 < x < 1: that share of every directory of a set. n: n pairs a set
    "selection": str,  # "": every pair of the sets. A selection of the suite (selections/NAME.jsonl): its pairs only, as written
    "slots": dict,
    "settings": dict,  # what a tool needs said (`settings` in tools.toml), and any variable of config.sh
}
SLOT_KEYS = {
    "cores": int,      # physical cores a slot
    "reserve": int,    # cores of each NUMA node kept for the system and this process
    "count": int,      # slots to use; 0 for all the machine has
    "memory": str,     # a slot's memory.max ("16G")
    "pin": str,        # cgroup | taskset | none (pin.py)
    "tmp": str,        # the directory a slot's TMPDIR is made in
}


class Bad(Exception):
    """A run that cannot start: said, and exit 2."""


def read_run(path):
    """A run file as it is, `~` in the suite's path written out."""
    try:
        with open(path, "rb") as f:
            run = tomllib.load(f)
    except OSError as e:
        raise Bad(f"{path}: {e.strerror}")
    if isinstance(run.get("suite"), str):
        run["suite"] = os.path.abspath(os.path.expanduser(run["suite"]))
    return run


def load_run(path):
    run = read_run(path)
    for where, keys, got in (("", KEYS, run), ("slots.", SLOT_KEYS, run.get("slots") or {})):
        missing = [k for k in keys if k not in got]
        unknown = [k for k in got if k not in keys]
        if missing or unknown:
            raise Bad(f"{path}: " + "; ".join(x for x in (
                missing and "no " + ", ".join(where + k for k in missing),
                unknown and "unknown: " + ", ".join(where + k for k in unknown)) if x)
                + " (a run file says everything and nothing else)")
        for k, kind in keys.items():
            if not isinstance(got[k], kind) or isinstance(got[k], bool):
                raise Bad(f"{path}: {where}{k} is {got[k]!r}")
    if run["slots"]["pin"] not in PINS:
        raise Bad(f"{path}: slots.pin is one of {', '.join(PINS)}")
    if run["t"] <= 0 or run["grace"] < 0 or run["sample"] < 0:
        raise Bad(f"{path}: t is above 0, grace and sample are not below it")
    for k, v in run["settings"].items():
        if not isinstance(v, str):
            raise Bad(f"{path}: settings.{k} is {v!r}: a setting is a string, as the environment has it")
    return run


def load_tools(path, names):
    with open(path, "rb") as f:
        tools = tomllib.load(f)
    for name in names:
        if name not in tools:
            raise Bad(f"{path} has no tool {name}; it has {', '.join(tools)}")
    return {name: tools[name] for name in names}


def sets_of(run):
    root = os.path.join(run["suite"], "sets")
    if not os.path.isdir(root):
        raise Bad(f"{run['suite']} has no sets/: is it the benchmark suite's checkout?")
    have = sorted(s for s in os.listdir(root) if os.path.isdir(os.path.join(root, s, "cases")))
    if run["sets"] == ["*"]:
        return have
    for s in run["sets"]:
        if s not in have:
            why = "its case files are not built (the suite's build.py)" if os.path.isdir(os.path.join(root, s)) else "there is no such set"
            raise Bad(f"set {s}: {why}")
    return run["sets"]


def selection_of(run):
    """{set: the paths of its pairs that the run's selection names}; None for a run of whole sets."""
    name = run["selection"]
    if not name:
        return None
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", name):
        raise Bad(f"selection {name!r}: the name of a file under the suite's selections/, without .jsonl")
    path = os.path.join(run["suite"], "selections", name + ".jsonl")
    try:
        rows = items_of.lines(path)
    except OSError:
        raise Bad(f"selection {name}: the suite has no selections/{name}.jsonl")
    chosen = {}
    try:
        for row in rows:
            chosen.setdefault(row["set"], set()).add(row["path"])
    except (KeyError, TypeError):
        raise Bad(f"{path}: a line names a pair by its `set` and its `path`")
    return chosen


def config_env(settings):
    """The environment ../verieql-comparison/config.sh makes of this one and the run's settings:
    where each tool is, and what config.local.sh says of this machine."""
    env = dict(os.environ)
    env.update(settings)
    env["BENCH"] = CONFIG
    p = subprocess.run(["sh", "-c", 'set -a; . "$BENCH/config.sh" >/dev/null; env -0'], env=env, stdin=subprocess.DEVNULL, capture_output=True)
    if p.returncode != 0:
        raise Bad(f"config.sh: {p.stderr.decode(errors='replace').strip()[-400:]}")
    got = dict(e.split("=", 1) for e in p.stdout.decode(errors="surrogateescape").split("\0") if "=" in e)
    got.update(settings)   # what the run says stands, whatever config.local.sh says
    return got


def command_of(name, tool, env, said, drivers):
    """The driver's command line, or Bad with what the tool lacks here. `said` is the run file's
    settings: what a tool wants said is said there, whatever config.sh would default it to."""
    for var in tool.get("settings", []):
        if var not in said:
            raise Bad(f"{name}: {var} is not set (settings, in the run file)")
    for var in tool.get("needs", []):
        if not env.get(var):
            raise Bad(f"{name}: {var} is not set (config.sh)")
        if env[var].startswith("/") and not os.path.exists(env[var]):
            raise Bad(f"{name}: {var} names {env[var]}, which is not there")
    python = tool["python"]
    if python.startswith("$"):
        python = env.get(python[1:], "")
    python = shutil.which(python) if python else None
    if not python:
        raise Bad(f"{name}: no interpreter {tool['python']}")
    driver = os.path.join(drivers, tool["driver"])
    if not os.path.exists(driver):
        raise Bad(f"{name}: no driver {driver}")
    return [python, "-I", driver] + ([tool["option"]] if tool.get("option") else [])


def say(pass_dir, text):
    line = f"[{time.strftime('%Y-%m-%d %H:%M:%S')}] {text}"
    print(line, flush=True)
    with open(os.path.join(pass_dir, "log"), "a") as f:
        f.write(line + "\n")


def write_lines(path, rows):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + ".part", "w", encoding="utf-8") as f:
        f.writelines(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)
    os.replace(path + ".part", path)


# ---- items


def deal(cases, seed, set_name, sample, slots):
    """{case: slot} for the pairs of a set the pass covers: the set shuffled once with the seed,
    the sample taken from the front, and the pairs dealt round the slots in that order."""
    order = list(cases)
    random.Random(f"{seed}/{set_name}").shuffle(order)
    if 0 < sample < 1:   # that share of every directory, and no directory without a pair
        by_dir = {}
        for case in order:
            by_dir.setdefault(os.path.dirname(case), []).append(case)
        keep = {case for members in by_dir.values() for case in members[:max(1, round(len(members) * sample))]}
        order = [case for case in order if case in keep]
    elif sample >= 1:
        order = order[:int(sample)]
    return {case: slots[i % len(slots)] for i, case in enumerate(order)}


def stage_items(run, tools, sets, slot_names, pass_dir, chosen=None):
    """`chosen` is the run's selection ({set: paths}), or None for a run of whole sets."""
    for set_name in sets:
        cases = items_of.case_files(os.path.join(run["suite"], "sets", set_name))
        if chosen is not None:
            unknown = sorted(chosen[set_name] - set(cases))
            if unknown:
                raise Bad(f"selection {run['selection']}: {set_name} has no pair {unknown[0]}: is the selection this checkout's?")
            cases = [case for case in cases if case in chosen[set_name]]
        dealt = deal(cases, run["seed"], set_name, run["sample"], slot_names)
        os.makedirs(os.path.join(pass_dir, "items", set_name), exist_ok=True)
        table = os.path.join(pass_dir, "items", set_name + ".deal.tsv")
        with open(table + ".part", "w", encoding="utf-8") as f:
            f.writelines(f"{case}\t{dealt[case]}\n" for case in cases if case in dealt)
        os.replace(table + ".part", table)
        shared = {}   # tools that are handed the same thing are handed one reading of it
        for name, tool in tools.items():
            out = os.path.join(pass_dir, "items", set_name, name)
            if os.path.exists(out + ".done"):
                continue
            key = tool.get("exporter") or json.dumps(tool["reads"], sort_keys=True)
            if key not in shared:
                export = os.path.join(pass_dir, "export", set_name, tool.get("exporter", "").removesuffix(".py"))
                shared[key] = items_of.of(run["suite"], set_name, tool, export, as_written=chosen is not None)
            applicable, not_applicable = shared[key]
            write_lines(out + ".jsonl", [{**i, "slot": dealt[i["case"]]} for i in applicable if i["case"] in dealt])
            write_lines(out + ".na.jsonl", [n for n in not_applicable if n["case"] in dealt])
            with open(out + ".done", "w") as f:
                f.write(f"{len(applicable)} {len(not_applicable)}\n")
        counts = {name: sum(1 for _ in open(os.path.join(pass_dir, "items", set_name, name + ".jsonl"), encoding="utf-8")) for name in tools}
        say(pass_dir, f"items {set_name}: {len(dealt)} of {len(cases)} pairs{' of the selection' if chosen is not None else ''}; "
            + ", ".join(f"{n} {c}" for n, c in counts.items()))


# ---- run


def step_dirs(pass_dir, set_name, name):
    """{slot: (its directory, its items)} of a step, written if they are not there."""
    by_slot = {}
    for item in items_of.lines(os.path.join(pass_dir, "items", set_name, name + ".jsonl")):
        by_slot.setdefault(item.pop("slot"), []).append(item)
    out = {}
    for slot, mine in sorted(by_slot.items()):
        d = os.path.join(pass_dir, "slots", set_name, name, slot)
        if not os.path.exists(os.path.join(d, "in.jsonl")):
            write_lines(os.path.join(d, "in.jsonl"), mine)
        out[slot] = (d, len(mine))
    return out


def finished(d, n):
    try:
        with open(os.path.join(d, "done.json")) as f:
            done = json.load(f)
    except (OSError, ValueError):
        return None
    return done if done.get("items") == n and done.get("rows") == n else None


class Paused(Exception):
    pass


def try_step(run, pass_dir, set_name, name, command, env, cpus_of, attempt, live):
    """Run the step in every slot that has not finished it; the slots that failed."""
    how = run["slots"]["pin"]
    dirs = step_dirs(pass_dir, set_name, name)
    todo = {slot: d for slot, (d, n) in dirs.items() if not finished(d, n)}
    if not todo:
        return []
    t0 = time.time()
    before = {slot: pin.counters(how, slot) for slot in todo}
    for slot, d in todo.items():
        step = {"command": command, "slot": slot, "pin": how, "cpus": cpus_of[slot], "t": run["t"], "grace": run["grace"],
                "env": {"T": f"{run['t']:g}", "SUITE_GRACE": f"{run['grace']:g}", "SUITE_SET": set_name, "SUITE_TOOL": name,
                        "SUITE_SLOT": slot, "SUITE_SUITE": run["suite"], "TMPDIR": os.path.join(run["slots"]["tmp"], slot)}}
        with open(os.path.join(d, "step.json"), "w") as f:
            json.dump(step, f, indent=1)
        if os.path.exists(os.path.join(d, "done.json")):
            os.remove(os.path.join(d, "done.json"))
        live[slot] = subprocess.Popen([sys.executable, "-I", os.path.join(HERE, "slot_worker.py"), d], stdin=subprocess.DEVNULL,
                                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True, env=env)
    last = noted = time.time()
    paused = False
    while any(p.poll() is None for p in live.values()):
        time.sleep(0.5)
        now = time.time()
        paused = paused or now - last > PAUSE   # a gap in this loop's clock is a machine that was paused
        last = now
        if now - noted >= 5:
            noted = now
            with open(os.path.join(pass_dir, "heartbeat"), "w") as f:
                f.write(f"{int(now)} {set_name}.{name}\n")
            with open(os.path.join(pass_dir, "sampler.tsv"), "a") as f:
                f.write(f"{int(now)}\t{_running()}\t{_load()}\t{set_name}.{name}\n")
    failed = []
    with open(os.path.join(pass_dir, "stats.tsv"), "a") as f:
        for slot, d in todo.items():
            rc, want = live.pop(slot).returncode, dirs[slot][1]
            try:
                with open(os.path.join(d, "done.json")) as g:
                    seen = json.load(g)
            except (OSError, ValueError):
                seen = {}
            oom, cpu = pin.counted_since(how, slot, before[slot])
            f.write("\t".join(str("-" if v is None else v) for v in (
                set_name, name, slot, attempt, rc, seen.get("seconds"), seen.get("rows"), want, seen.get("starts"),
                seen.get("died"), seen.get("peak_bytes"), oom, cpu)) + "\n")
            if rc != 0 or not finished(d, want):
                failed.append(slot)
                say(pass_dir, f"{set_name} {name} {slot}: exit {rc}, {seen.get('rows', '?')} rows for {want} pairs, see {d}/log")
    if paused:
        raise Paused()
    if not failed:
        say(pass_dir, f"{set_name} {name}: {len(todo)} slots, {time.time() - t0:.0f} s")
    return failed


def _running():
    try:
        with open("/proc/stat") as f:
            return next((line.split()[1] for line in f if line.startswith("procs_running")), "-")
    except OSError:
        return "-"


def _load():
    try:
        with open("/proc/loadavg") as f:
            return f.read().split()[0]
    except OSError:
        return "-"


def stage_run(run, tools, sets, env, drivers, reserved, slots, pass_dir, redo):
    steps_dir = os.path.join(pass_dir, "steps")
    os.makedirs(steps_dir, exist_ok=True)
    for r in redo:
        set_name, _, name = r.partition(".")
        if set_name not in sets or name not in tools:
            raise Bad(f"--redo {r}: not a SET.TOOL of this run")
        shutil.rmtree(os.path.join(pass_dir, "slots", set_name, name), ignore_errors=True)
        for mark in (".done", ".SPOILED"):
            if os.path.exists(os.path.join(steps_dir, r + mark)):
                os.remove(os.path.join(steps_dir, r + mark))
        say(pass_dir, f"redo: {set_name} {name}")
    spoiled = sorted(m[:-len(".SPOILED")] for m in os.listdir(steps_dir) if m.endswith(".SPOILED"))
    if spoiled:
        raise Bad(f"spoiled steps in {steps_dir}: name each with --redo: {' '.join(spoiled)}")
    commands = {name: command_of(name, tool, env, run["settings"], drivers) for name, tool in tools.items()}
    # a slot's driver has config.sh's environment, handed down from here: nothing of it is written down
    how, cpus_of, live = run["slots"]["pin"], {name: cpus for name, cpus, _ in slots}, {}

    def stop(signum, _frame):
        raise KeyboardInterrupt(f"signal {signum}")
    before = {s: signal.signal(s, stop) for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    try:
        if how == "cgroup":
            pin.up(reserved, slots, run["slots"]["memory"])
        provenance.write(pass_dir, run, tools, env)
        say(pass_dir, f"run: {len(slots)} slots of {run['slots']['cores']} cores and {run['slots']['memory']} (pin: {how}), "
                      f"reserved CPUs {','.join(map(str, reserved))}, t={run['t']:g}")
        for set_name in sets:
            for name in tools:
                mark = os.path.join(steps_dir, f"{set_name}.{name}")
                if os.path.exists(mark + ".done"):
                    continue
                try:
                    failed = try_step(run, pass_dir, set_name, name, commands[name], env, cpus_of, 1, live)
                    if failed:   # once more, alone: their neighbours are idle then, and stats.tsv has both tries
                        say(pass_dir, f"{set_name} {name}: the failed slots once more")
                        if try_step(run, pass_dir, set_name, name, commands[name], env, cpus_of, 2, live):
                            say(pass_dir, f"{set_name} {name}: a slot failed twice; run again to try again")
                            return 4
                except Paused:
                    open(mark + ".SPOILED", "w").close()
                    say(pass_dir, f"{set_name} {name}: the machine paused during it; its timings are spoiled. Run again with --redo {set_name}.{name}")
                    return 3
                rows = [r for d, _ in step_dirs(pass_dir, set_name, name).values() for r in items_of.lines(os.path.join(d, "out.jsonl"))]
                if rows and all(r.get("died") for r in rows):
                    say(pass_dir, f"{set_name} {name}: the driver answered no pair; see the logs under {os.path.join(pass_dir, 'slots', set_name, name)}")
                    return 5
                with open(mark + ".done", "w") as f:
                    f.write(f"{len(rows)}\n")
        return 0
    finally:
        for p in live.values():
            if p.poll() is None:
                p.terminate()
        for p in live.values():
            try:
                p.wait(timeout=30)
            except subprocess.TimeoutExpired:
                p.kill()
        if how == "cgroup":
            pin.down()
        for s, handler in before.items():
            signal.signal(s, handler)


# ---- merge


def stage_merge(run, tools, sets, pass_dir):
    bad = 0
    for set_name in sets:
        order = [line.split("\t")[0] for line in open(os.path.join(pass_dir, "items", set_name + ".deal.tsv"), encoding="utf-8")]
        for name in tools:
            base = os.path.join(pass_dir, "items", set_name, name)
            by_case = {n["case"]: record.not_applicable(set_name, name, n["case"], n["reason"]) for n in items_of.lines(base + ".na.jsonl")}
            todo = items_of.lines(base + ".jsonl")
            got = {}
            for slot in sorted({i["slot"] for i in todo}):
                out = os.path.join(pass_dir, "slots", set_name, name, slot, "out.jsonl")
                if os.path.exists(out):
                    got.update({r["case"]: r for r in items_of.lines(out)})
            missing = [i["case"] for i in todo if i["case"] not in got]
            if missing:
                say(pass_dir, f"merge {set_name} {name}: {len(missing)} of {len(todo)} pairs have no row (the first: {missing[0]}): not merged")
                bad += 1
                continue
            for i in todo:
                by_case[i["case"]] = record.of(set_name, name, i, got[i["case"]], i["slot"], run["t"])
            if sorted(by_case) != sorted(order):
                say(pass_dir, f"merge {set_name} {name}: {len(by_case)} records for {len(order)} pairs: not merged")
                bad += 1
                continue
            wrong = [(c, w) for c in order for w in record.problems(by_case[c])]
            if wrong:
                say(pass_dir, f"merge {set_name} {name}: {len(wrong)} records are no records (the first: {wrong[0][0]}: {wrong[0][1]}): not merged")
                bad += 1
                continue
            write_lines(os.path.join(pass_dir, "runs", set_name, name + ".jsonl"), [by_case[c] for c in order])
    say(pass_dir, f"merge: {len(sets) * len(tools) - bad} of {len(sets) * len(tools)} files under {os.path.join(pass_dir, 'runs')}")
    return 1 if bad else 0


def main(argv):
    if argv == ["--release"]:
        pin.down()
        return 0
    ap = argparse.ArgumentParser(usage="run_suite.py RUN.toml PASS [--stages items,run,merge] [--redo SET.TOOL ...]")
    ap.add_argument("run")
    ap.add_argument("pass_dir")
    ap.add_argument("--stages", default=",".join(STAGES))
    ap.add_argument("--redo", nargs="*", default=[])
    ap.add_argument("--tools", default=os.path.join(HERE, "tools.toml"), help=argparse.SUPPRESS)   # another registry, its drivers beside it: the tests'
    args = ap.parse_args(argv)
    stages = args.stages.split(",")
    try:
        if any(s not in STAGES for s in stages):
            raise Bad(f"--stages: of {', '.join(STAGES)}")
        run = load_run(args.run)
        tools = load_tools(args.tools, run["tools"])
        sets = sets_of(run)
        chosen = selection_of(run)
        if chosen is not None:   # a set none of whose pairs the selection names is no part of the pass
            sets = [s for s in sets if chosen.get(s)]
            if not sets:
                raise Bad(f"selection {run['selection']}: it names no pair of the run's sets")
        pass_dir = os.path.abspath(args.pass_dir)
        os.makedirs(pass_dir, exist_ok=True)
        kept = os.path.join(pass_dir, "run.toml")
        if os.path.exists(kept) and open(kept, "rb").read() != open(args.run, "rb").read():
            raise Bad(f"{pass_dir} is the pass of another run file ({kept}): a pass has one")
        shutil.copyfile(args.run, kept)
        shutil.copyfile(args.tools, os.path.join(pass_dir, "tools.toml"))
        table = os.path.join(pass_dir, "slots.tsv")
        if not os.path.exists(table):
            if run["slots"]["pin"] == "none":   # no core is anybody's: as many slots as the run file says
                reserved, slots = [], [(f"s{i:02d}", [], 0) for i in range(run["slots"]["count"] or 1)]
            else:
                reserved, slots = pin.table(run["slots"]["cores"], run["slots"]["reserve"], run["slots"]["count"])
            pin.write_table(table, reserved, slots)
        reserved, slots = pin.read_table(table)
        with open(LOCK, "w") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                raise Bad("another run holds the machine's slots (" + LOCK + ")")
            if "items" in stages:
                stage_items(run, tools, sets, [name for name, _, _ in slots], pass_dir, chosen)
            if "run" in stages:
                drivers = os.path.join(os.path.dirname(os.path.abspath(args.tools)), "drivers")
                rc = stage_run(run, tools, sets, config_env(run["settings"]), drivers, reserved, slots, pass_dir, args.redo)
                if rc:
                    return rc
            if "merge" in stages:
                return stage_merge(run, tools, sets, pass_dir)
        return 0
    except (Bad, items_of.Failed, tomllib.TOMLDecodeError) as e:
        print(f"run_suite.py: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
