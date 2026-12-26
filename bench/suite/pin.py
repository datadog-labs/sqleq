# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The slots of a run: whole cores and a share of memory for one pair at a time.

The table of slots is ../verieql-comparison/slots.py's (whole physical cores on one NUMA node,
the first cores of each node kept for the system, the MySQL server and the driver), and the
cgroups are the ones ../verieql-comparison/run_slots.sh makes, under the same names: a run that
died is put right by either script.

    pin = "cgroup"    a cgroup a slot (cpuset.cpus, cpuset.mems, memory.max, no swap), and
                      everything else on the machine kept to the reserved cores meanwhile.
                      Needs cgroup v2 and sudo
    pin = "taskset"   the cores only
    pin = "none"      nothing: a test of the scripts, not a measurement
"""
import glob
import importlib.util
import os
import subprocess
import sys

# by its path: the two directories have files of one name, and neither is put before the other
_spec = importlib.util.spec_from_file_location(
    "december_slots", os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "verieql-comparison", "slots.py"))
machine = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(machine)

CG = "/sys/fs/cgroup/sqleq-bench"
STATE = "/tmp/sqleq-bench.confined"   # the cgroup that was confined, and its cpuset before


def table(cores, reserve, count=0):
    """(reserved cpus, [(slot, cpus, node)]) of this machine; the first `count` slots, when given."""
    reserved, slots = machine.table(machine.topology(), cores, reserve)
    if not slots:
        raise SystemExit("pin.py: no core is left for a slot")
    return reserved, slots[:count] if count else slots


def write_table(path, reserved, slots):
    with open(path, "w") as f:
        f.write("reserved\t%s\t-\n" % ",".join(map(str, reserved)))
        for name, cpus, node in slots:
            f.write("%s\t%s\t%s\n" % (name, ",".join(map(str, cpus)), node))


def read_table(path):
    reserved, slots = [], []
    for line in open(path):
        name, cpus, node = line.rstrip("\n").split("\t")
        if name == "reserved":
            reserved = machine.parse_cpus(cpus)
        else:
            slots.append((name, machine.parse_cpus(cpus), int(node)))
    return reserved, slots


def _sudo(command, check=True):
    return subprocess.run(["sudo", "sh", "-c", command], stdin=subprocess.DEVNULL, check=check).returncode == 0


def _read(path):
    try:
        with open(path) as f:
            return f.read().strip()
    except OSError:
        return ""


def cgroup_of(slot):
    return f"{CG}/{slot}"


def down():
    """The machine as it was: the confinement lifted and the slots' cgroups gone. What still
    runs in a slot is a step that was interrupted, and is stopped."""
    if not _read(STATE):
        return
    home, _, old = _read(STATE).partition("|")
    for d in glob.glob(f"{CG}/s[0-9]*"):
        if os.path.exists(f"{d}/cgroup.kill") and _read(f"{d}/cgroup.procs"):
            _sudo(f"echo 1 > {d}/cgroup.kill", check=False)
    for f in glob.glob(f"{CG}/*/cgroup.procs"):
        for pid in _read(f).split():
            _sudo(f"echo {pid} > {home}/cgroup.procs 2>/dev/null", check=False)
    old = old or _read("/sys/fs/cgroup/cpuset.cpus.effective")
    if not _sudo(f"echo {old} > {home}/cpuset.cpus", check=False):
        print(f"pin.py: could not lift the confinement of {home}", file=sys.stderr)
    for d in glob.glob(f"{CG}/s[0-9]*") + [f"{CG}/driver", CG]:
        if os.path.isdir(d):
            _sudo(f"rmdir {d} 2>/dev/null", check=False)
    os.remove(STATE)


def up(reserved, slots, memory):
    """A cgroup a slot, this process in a cgroup of its own on the reserved cores, and everything
    else that runs on the machine kept to those cores too."""
    down()   # what a run that died left behind
    home = "/sys/fs/cgroup" + _read("/proc/self/cgroup").split(":", 2)[2]
    keep = ",".join(map(str, reserved))
    _sudo(f"mkdir -p {CG} && echo '+cpuset +memory' > {CG}/cgroup.subtree_control && mkdir -p {CG}/driver && echo {keep} > {CG}/driver/cpuset.cpus")
    for name, cpus, node in slots:
        d = cgroup_of(name)
        _sudo(f"mkdir -p {d} && echo {','.join(map(str, cpus))} > {d}/cpuset.cpus && echo {node} > {d}/cpuset.mems"
              f" && echo {memory} > {d}/memory.max && echo 0 > {d}/memory.swap.max")
    _sudo(f"chown -R {os.getuid()}:{os.getgid()} {CG}")   # so that this process can move what it starts into a slot
    with open(STATE, "w") as f:
        f.write(f"{home}|{_read(home + '/cpuset.cpus') if home != '/sys/fs/cgroup' else ''}\n")
    if home != "/sys/fs/cgroup":
        _sudo(f"echo {keep} > {home}/cpuset.cpus")
    else:
        print("pin.py: this process is in the root cgroup: nothing else is confined to the reserved cores", file=sys.stderr)
    _sudo(f"echo {os.getpid()} > {CG}/driver/cgroup.procs")


def enter(how, slot, cpus):
    """What a slot's process does before it becomes the driver: go where the slot is."""
    if how == "cgroup":
        with open(f"{cgroup_of(slot)}/cgroup.procs", "w") as f:
            f.write(str(os.getpid()))
    elif how == "taskset":
        os.sched_setaffinity(0, cpus)


def clear(how, slot):
    """Stop whatever a step left running in the slot. With cgroups that is everything in the
    slot's cgroup; otherwise the caller's kill of the driver's session is all there is."""
    if how != "cgroup":
        return
    d = cgroup_of(slot)
    if _read(f"{d}/cgroup.procs"):
        try:
            with open(f"{d}/cgroup.kill", "w") as f:
                f.write("1")
        except OSError:
            pass


def counters(how, slot):
    """(out-of-memory kills, CPU microseconds) of the slot since its cgroup was made, or None each."""
    if how != "cgroup":
        return None, None
    d = cgroup_of(slot)
    field = lambda name, key: next((int(l.split()[1]) for l in _read(f"{d}/{name}").splitlines() if l.split()[:1] == [key]), None)   # noqa: E731
    return field("memory.events", "oom_kill"), field("cpu.stat", "usage_usec")


def counted_since(how, slot, before):
    """What `counters` has gone up by since it gave `before`: (out-of-memory kills, CPU microseconds), or None each."""
    return tuple(None if then is None or now is None else now - then for then, now in zip(before, counters(how, slot)))
