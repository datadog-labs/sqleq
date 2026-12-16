#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_slots.sh PASS: the comparison on a machine with many cores, into the directory PASS.
#
#   SETS="literature calcite spider sparksql sparksql_eq leetcode" sh run_slots.sh ~/runs/pass1
#   sh run_slots.sh --release      # after a crash: give the machine its cores back
#
# run.sh's limits are wall clock, and it runs J pairs at once on whatever cores are free: on many
# cores the pairs cost each other answers, and a JVM sizes its thread pools for the whole machine.
# Here each pair runs alone on cores of its own:
#   - the machine is cut into slots (slots.py table): SLOT_CORES physical cores each, with their
#     hyperthreads, on one NUMA node, and SLOT_MEM of memory with no swap. SLOT_RESERVE cores of each
#     node are kept for the system, the MySQL server and this script;
#   - each set's pairs are dealt to the slots at random (slots.py slice, SLOT_SEED);
#   - step by step (sqleq-fuzz, then each solver), every slot runs the step on its slice, one pair
#     at a time (slot_step.sh, the runners run.sh uses), and the next step starts when all are done:
#     a solver's neighbours are the same solver;
#   - the slots' results are merged (merge_slots.py), and run.sh replays the counterexamples and
#     writes the tables once, over the merged results (PASS/merged), on the whole machine.
#
# SLOT_PIN=cgroup (the default) needs cgroup v2 and sudo: a cgroup per slot (cpuset, memory.max), and
# everything else on the machine confined to the reserved cores while the slots run. SLOT_PIN=taskset
# pins the cores only; SLOT_PIN=none pins nothing (a test of the scripts, not a measurement).
#
# It resumes: a step that every slot finished is not run again. A machine that was paused during a
# step spoils the step's timings: the script stops, and REDO="SET.STEP ..." runs such steps afresh.
# STAGES names the stages to run, all four by default: slice run merge tables.
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd)
STATE=/tmp/sqleq-bench.confined        # the cgroup that was confined, and its cpuset before
CG=/sys/fs/cgroup/sqleq-bench
TAB=$(printf '\t')

pin_down() {   # the machine as it was: this script back in its cgroup, the confinement lifted, the slots' cgroups gone
  [ -s "$STATE" ] || return 0
  IFS='|' read -r home old < "$STATE"
  # what still runs in a slot is a step that was interrupted: its timings are lost, so it is stopped
  for d in "$CG"/s[0-9]*; do
    if [ -e "$d/cgroup.kill" ] && [ -s "$d/cgroup.procs" ]; then sudo sh -c "echo 1 > $d/cgroup.kill" || true; fi
  done
  for f in "$CG"/*/cgroup.procs; do
    [ -e "$f" ] || continue
    for p in $(cat "$f" 2>/dev/null); do sudo sh -c "echo $p > $home/cgroup.procs" 2>/dev/null || true; done
  done
  [ -n "$old" ] || old=$(cat /sys/fs/cgroup/cpuset.cpus.effective)
  sudo sh -c "echo $old > $home/cpuset.cpus" || echo "run_slots.sh: could not lift the confinement of $home" >&2
  for d in "$CG"/s[0-9]* "$CG/driver" "$CG"; do [ -d "$d" ] && sudo rmdir "$d" 2>/dev/null || true; done
  rm -f "$STATE"
}
finish() { [ -z "${sampler:-}" ] || kill "$sampler" 2>/dev/null || true; pin_down; }
if [ "${1:-}" = --release ]; then pin_down; exit 0; fi

PASS=${1:?usage: sh run_slots.sh PASS_DIR | --release}
. "$BENCH/config.sh"                   # TOOLS and CASES_ROOT: shared by the slots, never written by them
SLOT_CORES=${SLOT_CORES:-2}            # physical cores a slot
SLOT_RESERVE=${SLOT_RESERVE:-2}        # cores of each NUMA node kept out of the slots
SLOT_MEM=${SLOT_MEM:-16G}              # memory a slot, swap off
SLOT_PIN=${SLOT_PIN:-cgroup}           # cgroup | taskset | none
SLOT_SEED=${SLOT_SEED:-$SEED}          # the deal of the pairs to the slots
SLOT_TMPROOT=${SLOT_TMPROOT:-/tmp/b}   # a short path: unix sockets live under it
SLOT_STEPS=${SLOT_STEPS:-fuzz sqleq-solver qed cvc5 cvc5-bounded sqlsolver_original qed_original verieql polygon sqlution sqlwitness parseval}
STAGES=${STAGES:-slice run merge tables}
export SLOT_CORES SLOT_MEM SLOT_PIN   # provenance.py writes them down
stage() { case " $STAGES " in *" $1 "*) return 0 ;; esac; return 1; }
if [ -n "$SAMPLE" ] && [ "$SLOT_SEED" != "$SEED" ]; then
  echo "run_slots.sh: a LeetCode sample is drawn with SEED: leave SLOT_SEED unset with SAMPLE" >&2; exit 2
fi
mkdir -p "$PASS/steps" "$PASS/logs"
PASS=$(cd "$PASS" && pwd)
log() { echo "$(date -u '+%F %T') $*" | tee -a "$PASS/driver.log"; }
status() { echo "$(date -u '+%F %T') $*" > "$PASS/status.txt"; }
out_of() { case $1 in sqlsolver_original) echo sqlsolver_original.csv ;; *) echo "$1.jsonl" ;; esac; }   # a step's results

# the slots of this machine, once for the pass
if [ ! -s "$PASS/slots.tsv" ]; then
  python3 -I "$BENCH/slots.py" table --cores-per-slot "$SLOT_CORES" --reserve-per-node "$SLOT_RESERVE" > "$PASS/slots.tsv.part"
  mv "$PASS/slots.tsv.part" "$PASS/slots.tsv"
fi
RESERVED=$(awk -F'\t' '$1 == "reserved" { print $2 }' "$PASS/slots.tsv")
NSLOTS=$(grep -vc '^reserved' "$PASS/slots.tsv")

# ---- slice: the case files, once and shared; then each slot's slice
if stage slice; then
  status "slice"
  SAMPLE='' STEPS=cases sh "$BENCH/run.sh"
  if [ ! -s "$PASS/slices.json" ]; then
    # shellcheck disable=SC2086
    python3 -I "$BENCH/slots.py" slice "$PASS" "$SLOT_SEED" $SETS > "$PASS/slice.log" 2>&1 \
      || { cat "$PASS/slice.log" >&2; exit 2; }
    cat "$PASS/slice.log" | tee -a "$PASS/driver.log"
  fi
fi

# ---- run: every step, in every slot
pin_up() {
  [ "$SLOT_PIN" = cgroup ] || return 0
  pin_down                               # what a run that died left behind
  home=/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)
  sudo mkdir -p "$CG"
  sudo sh -c "echo '+cpuset +memory' > $CG/cgroup.subtree_control"
  sudo mkdir -p "$CG/driver"
  sudo sh -c "echo $RESERVED > $CG/driver/cpuset.cpus"
  while IFS="$TAB" read -r s cpus node; do
    [ "$s" = reserved ] && continue
    sudo mkdir -p "$CG/$s" < /dev/null
    sudo sh -c "echo $cpus > $CG/$s/cpuset.cpus && echo $node > $CG/$s/cpuset.mems && echo $SLOT_MEM > $CG/$s/memory.max && echo 0 > $CG/$s/memory.swap.max" < /dev/null
  done < "$PASS/slots.tsv"
  sudo chown -R "$(id -u):$(id -g)" "$CG"   # so that this script can move what it starts into a slot
  # everything else keeps to the reserved cores while the slots are measured; pin_down lifts it
  if [ "$home" != /sys/fs/cgroup ]; then
    echo "$home|$(cat "$home/cpuset.cpus")" > "$STATE"
    sudo sh -c "echo $RESERVED > $home/cpuset.cpus"
  else
    echo "$home|" > "$STATE"
    log "this shell is in the root cgroup: nothing else is confined to the reserved cores"
  fi
  sudo sh -c "echo $$ > $CG/driver/cgroup.procs"
}

launch() {   # launch SLOT CPUS SET STEP: one slot's share of a step, on the slot's cores; its exit code and seconds into a marker
  l_s=$1 l_cpus=$2 l_set=$3 l_step=$4
  (
    t0=$(date +%s); rc=0
    case $SLOT_PIN in
      cgroup) sh -c 'echo $$ > "$0/cgroup.procs" && exec "$@"' "$CG/$l_s" \
                env SLOT_TMP="$SLOT_TMPROOT/$l_s" sh "$BENCH/slot_step.sh" "$PASS/$l_s" "$l_set" "$l_step" ;;
      taskset) env SLOT_TMP="$SLOT_TMPROOT/$l_s" taskset -c "$l_cpus" sh "$BENCH/slot_step.sh" "$PASS/$l_s" "$l_set" "$l_step" ;;
      *) env SLOT_TMP="$SLOT_TMPROOT/$l_s" sh "$BENCH/slot_step.sh" "$PASS/$l_s" "$l_set" "$l_step" ;;
    esac < /dev/null > "$PASS/logs/$l_set.$l_step.$l_s.log" 2>&1 || rc=$?
    echo "$rc $(( $(date +%s) - t0 ))" > "$PASS/steps/$l_set.$l_step.$l_s.part"
    mv "$PASS/steps/$l_set.$l_step.$l_s.part" "$PASS/steps/$l_set.$l_step.$l_s"
  ) &
  PIDS="$PIDS $!"
}

try_step() {   # try_step SET STEP: in every slot that has pairs of SET and has not finished the step; 1 if a slot failed
  set=$1 step=$2 PIDS='' launched='' n=0
  while IFS="$TAB" read -r s cpus node; do
    [ "$s" = reserved ] && continue
    [ -s "$PASS/$s/runs/$set/sample.positions" ] || continue
    m=$PASS/steps/$set.$step.$s
    if [ -s "$m" ] && [ "$(cut -d' ' -f1 "$m")" = 0 ]; then continue; fi
    rm -f "$m"
    launch "$s" "$cpus" "$set" "$step"
    launched="$launched $s"
    n=$((n + 1))
  done < "$PASS/slots.tsv"
  [ "$n" -gt 0 ] || return 0
  [ "$n" = "$NSLOTS" ] || log "$set $step: only $n of $NSLOTS slots run it (the others have no pair, or finished it before)"
  status "run $set $step"
  # wait for them; a gap in this loop's clock is a machine that was paused, and the step's timings with it
  last=$(date +%s) spoiled=''
  while :; do
    left=0
    for s in $launched; do [ -e "$PASS/steps/$set.$step.$s" ] || left=$((left + 1)); done
    [ "$left" -gt 0 ] || break
    # a slot with no marker whose shell is gone was killed: it is not waited for. (A child that
    # has ended can still answer a signal until this shell collects it, so ps is asked its state.)
    alive=0
    for p in $PIDS; do
      case $(ps -o stat= -p "$p" 2>/dev/null || true) in ''|Z*) ;; *) alive=1; break ;; esac
    done
    [ "$alive" = 1 ] || break
    sleep 5
    now=$(date +%s)
    [ $((now - last)) -le 60 ] || spoiled=1
    last=$now
    echo "$now $set.$step" > "$PASS/heartbeat"
  done
  # shellcheck disable=SC2086
  wait $PIDS || true                    # these alone: the sampler below runs on
  bad=0 longest=0
  for s in $launched; do
    m=$PASS/steps/$set.$step.$s
    if [ ! -s "$m" ]; then log "$set $step $s: no marker (killed?)"; bad=1; continue; fi
    read -r rc secs < "$m"
    [ "$secs" -le "$longest" ] || longest=$secs
    f=$PASS/$s/runs/$set/$(out_of "$step")
    rows=0; [ -e "$f" ] && rows=$(wc -l < "$f" | tr -d ' ')
    [ "$step" != sqlsolver_original ] || [ "$rows" = 0 ] || rows=$((rows - 1))   # its CSV has a header
    want=$(wc -l < "$PASS/$s/runs/$set/sample.positions" | tr -d ' ')
    # a runner can end well and leave pairs without a row (a worker of its own that died)
    if [ "$rc" = 0 ] && [ "$rows" -lt "$want" ]; then rc=9; echo "9 $secs" > "$m"; fi
    peak=- oom=- cpu=-
    if [ "$SLOT_PIN" = cgroup ]; then
      peak=$(cat "$CG/$s/memory.peak" 2>/dev/null || echo -)
      oom=$(awk '$1 == "oom_kill" { print $2 }' "$CG/$s/memory.events" 2>/dev/null || echo -)
      cpu=$(awk '$1 == "usage_usec" { print $2 }' "$CG/$s/cpu.stat" 2>/dev/null || echo -)
    fi
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$set" "$step" "$s" "$rc" "$secs" "$rows" "$want" "$peak" "$oom" "$cpu" >> "$PASS/stats.tsv"
    [ "$rc" = 0 ] || { log "$set $step $s: exit $rc, $rows rows for $want pairs, see logs/$set.$step.$s.log"; bad=1; }
    rm -rf "${SLOT_TMPROOT:?}/$s"       # tmpfs counts as the slot's memory: nothing is left for the next step
  done
  if [ -n "$spoiled" ]; then
    touch "$PASS/steps/$set.$step.SPOILED"
    log "$set $step: the machine paused during it; its timings are spoiled. Rerun with REDO=\"$set.$step\""
    exit 3
  fi
  [ "$bad" = 0 ] || return 1
  log "$set $step: $n slots, ${longest}s"
}

run_step() {   # a slot that failed is tried once more, alone: its neighbours are idle then, and stats.tsv has both tries
  try_step "$1" "$2" && return 0
  log "$1 $2: the failed slots once more"
  try_step "$1" "$2" && return 0
  log "$1 $2: a slot failed twice; rerun to try again"
  exit 4
}

if stage run; then
  [ -s "$PASS/slices.json" ] || { echo "run_slots.sh: no slices in $PASS: run the slice stage first" >&2; exit 2; }
  for r in ${REDO:-}; do   # REDO="calcite.cvc5": that step again, in every slot
    set=${r%%.*} step=${r#*.}
    for d in "$PASS"/s[0-9]*; do
      rm -f "$d/runs/$set/$(out_of "$step")" "$d/runs/$set/$step.log"
      if [ "$step" = verieql ]; then rm -f "$d/runs/$set"/verieql.out*; fi
      if [ "$step" = qed_original ]; then rm -rf "$d/qed-original/cache/$set"; fi
    done
    rm -f "$PASS/steps/$set.$step".*
    log "redo: $set $step"
  done
  if ls "$PASS/steps" | grep -q 'SPOILED$'; then
    echo "run_slots.sh: spoiled steps in $PASS/steps: name each in REDO" >&2; exit 3
  fi
  trap finish EXIT
  trap 'exit 130' INT TERM HUP
  pin_up
  log "run: $NSLOTS slots of $SLOT_CORES cores and $SLOT_MEM (pin: $SLOT_PIN), reserved CPUs $RESERVED, T=$T, sqleq $(git -C "$SQLEQ" rev-parse --short HEAD 2>/dev/null || echo ?)"
  ( while :; do
      printf '%s\t%s\t%s\t%s\n' "$(date +%s)" "$(awk '/^procs_running/ { print $2 }' /proc/stat)" \
        "$(cut -d' ' -f1 /proc/loadavg)" "$(cut -d' ' -f3- "$PASS/status.txt" 2>/dev/null)" >> "$PASS/sampler.tsv"
      sleep 5
    done ) &
  sampler=$!
  for set in $SETS; do
    for step in $SLOT_STEPS; do run_step "$set" "$step"; done
  done
  finish
  trap - EXIT
  log "run: every step done"
fi

# ---- merge: one RUNS for the tables, with a row for every pair and solver
if stage merge; then
  status "merge"
  python3 -I "$BENCH/merge_slots.py" "$PASS" > "$PASS/merge.log" 2>&1 \
    || { cat "$PASS/merge.log" | tee -a "$PASS/driver.log"; log "merge: failed, see merge.log"; exit 5; }
  cat "$PASS/merge.log" | tee -a "$PASS/driver.log"
fi

# ---- tables: replays on each set's engine, the tables and the page, over the merged results
if stage tables; then
  status "tables"
  M=$PASS/merged
  ( WORK=$M RUNS=$M/runs DATA=$M/data REPORT=$M/report J=$NSLOTS STEPS="replay tables" sh "$BENCH/run.sh" ) > "$PASS/tables.log" 2>&1 \
    || { log "tables: run.sh failed, see tables.log"; exit 5; }
  python3 -I "$BENCH/provenance.py" "$PASS" > "$PASS/provenance.json"
  log "tables: $M/data/summary.txt, $M/report/index.html, provenance.json"
fi
status "done"
