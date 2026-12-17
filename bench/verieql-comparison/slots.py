#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""slots.py: the slots of a run on many cores (run_slots.sh), and each slot's slice of the pairs.

    python3 -I slots.py table [--cores-per-slot 2] [--reserve-per-node 2] > PASS/slots.tsv
    python3 -I slots.py slice PASS SEED SET...        # CASES_ROOT from config.sh; SAMPLE for LeetCode

table: a line "reserved<TAB>cpus<TAB>-", then one line per slot, "sNN<TAB>cpus<TAB>node". A slot is
whole physical cores (every hyperthread of a core is in the same slot) on one NUMA node; the first
cores of each node are kept for the system, the MySQL server and the driver.

slice: the positions of SET's pairs in manifest.jsonl, shuffled with SEED, dealt to the slots in
turn, so every slot gets a random share of every problem and the slots finish together. With SAMPLE
(LeetCode only) the first SAMPLE of the shuffle are dealt: the pairs make_sample.py draws at that
seed. Each slot gets what the runners take a subset by, all three:
  PASS/sNN/cases/SET/cases/**.sql     its case files (and cases-mysql/, where the set has them)
  PASS/sNN/runs/SET/sample.positions  the positions, for VeriEQL and Polygon
  PASS/sNN/runs/SET/sample.txt        the case paths, for SQLution and SQLWitness
and PASS/slices.json says what was dealt.
"""
import glob, json, os, random, shutil, sys


def parse_cpus(text):
    """'0-3,8' as [0, 1, 2, 3, 8]."""
    out = []
    for part in text.strip().split(","):
        if part:
            a, _, b = part.partition("-")
            out += range(int(a), int(b or a) + 1)
    return out


def topology():
    """[(cpu, core, node)] of the CPUs online: a core is (package, core id)."""
    node_of = {}
    for d in glob.glob("/sys/devices/system/node/node[0-9]*"):
        for c in parse_cpus(open(f"{d}/cpulist").read()):
            node_of[c] = int(os.path.basename(d)[4:])
    out = []
    for c in parse_cpus(open("/sys/devices/system/cpu/online").read()):
        t = f"/sys/devices/system/cpu/cpu{c}/topology"
        core = (int(open(f"{t}/physical_package_id").read()), int(open(f"{t}/core_id").read()))
        out.append((c, core, node_of.get(c, 0)))
    return out


def table(cpus, cores_per_slot, reserve_per_node):
    """(reserved cpus, [(slot, cpus, node)]) from [(cpu, core, node)]."""
    cores = {}   # (node, core) -> its cpus
    for cpu, core, node in cpus:
        cores.setdefault((node, core), []).append(cpu)
    reserved, slots = [], []
    for node in sorted({n for n, _ in cores}):
        mine = sorted((sorted(v) for (n, _), v in cores.items() if n == node), key=lambda v: v[0])
        reserved += [c for core in mine[:reserve_per_node] for c in core]
        rest = mine[reserve_per_node:]
        whole = len(rest) - len(rest) % cores_per_slot
        reserved += [c for core in rest[whole:] for c in core]   # cores that fill no slot
        for i in range(0, whole, cores_per_slot):
            slots.append((sorted(c for core in rest[i:i + cores_per_slot] for c in core), node))
    return sorted(reserved), [(f"s{i:02d}", c, n) for i, (c, n) in enumerate(slots)]


def deal(n, seed, slots, sample=None):
    """The positions 0..n-1 shuffled with seed (the first `sample` of them), dealt to `slots` slots."""
    pos = list(range(n))
    random.Random(seed).shuffle(pos)
    if sample:
        pos = pos[:sample]
    return [pos[k::slots] for k in range(slots)]


def slice_set(root, pass_dir, set_, seed, names, sample=None):
    """Write each slot's slice of one set; returns the pairs per slot."""
    cases = [json.loads(l)["case"] for l in open(f"{root}/{set_}/manifest.jsonl") if l.strip()]
    renderings = [r for r in ("cases", "cases-mysql") if os.path.isdir(f"{root}/{set_}/{r}")]
    shares = deal(len(cases), seed, len(names), sample)
    for name, share in zip(names, shares):
        if not share:
            continue
        # sqleq-check names a pair by its path below the directory all its inputs share: a LeetCode
        # slice inside one problem's directory would lose the problem from every name
        if set_ == "leetcode" and len({os.path.dirname(cases[p]) for p in share}) < 2:
            sys.exit(f"slots.py: {name}'s slice of {set_} lies in one directory; use fewer slots")
        runs = f"{pass_dir}/{name}/runs/{set_}"
        os.makedirs(runs, exist_ok=True)
        with open(f"{runs}/sample.positions", "w") as f:
            f.writelines(f"{p}\n" for p in share)
        with open(f"{runs}/sample.txt", "w") as f:
            f.writelines(cases[p] + "\n" for p in share)
        with open(f"{runs}/sample.seed", "w") as f:
            f.write(f"{seed}\n")
        for r in renderings:
            dst = f"{pass_dir}/{name}/cases/{set_}/{r}"
            shutil.rmtree(dst, ignore_errors=True)
            for p in share:
                os.makedirs(os.path.dirname(f"{dst}/{cases[p]}"), exist_ok=True)
                shutil.copyfile(f"{root}/{set_}/{r}/{cases[p]}", f"{dst}/{cases[p]}")
    return [len(s) for s in shares]


def slot_names(pass_dir):
    return [l.split("\t")[0] for l in open(f"{pass_dir}/slots.tsv") if l.strip() and not l.startswith("reserved")]


def main(argv):
    if argv[:1] == ["table"]:
        opt = dict(zip(argv[1::2], argv[2::2]))
        reserved, slots = table(topology(), int(opt.get("--cores-per-slot", 2)), int(opt.get("--reserve-per-node", 2)))
        if not slots:
            sys.exit("slots.py: no core is left for a slot")
        print("reserved", ",".join(map(str, reserved)), "-", sep="\t")
        for name, cpus, node in slots:
            print(name, ",".join(map(str, cpus)), node, sep="\t")
    elif argv[:1] == ["slice"] and len(argv) >= 4:
        pass_dir, seed, sets = argv[1], int(argv[2]), argv[3:]
        root, sample = os.environ["CASES_ROOT"], int(os.environ.get("SAMPLE") or 0)
        names = slot_names(pass_dir)
        out = {"seed": seed, "slots": len(names), "sets": {}}
        for set_ in sets:
            n = sample if set_ == "leetcode" and sample else None
            per_slot = slice_set(root, pass_dir, set_, seed, names, n)
            out["sets"][set_] = {"pairs": sum(per_slot), "sample": n, "per_slot": per_slot}
            print(f"{set_}: {sum(per_slot)} pairs over {sum(1 for c in per_slot if c)} slots, seed {seed}")
        with open(f"{pass_dir}/slices.json", "w") as f:
            json.dump(out, f, indent=1)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
