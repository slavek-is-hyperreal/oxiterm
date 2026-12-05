#!/usr/bin/env python3
"""Machine report tables from collected OxiPerf results (one machine, one run directory).

    python3 -I bench/oxiperf/remote/machine_report.py RUN_DIR > tables.md

RUN_DIR holds the `opt<N>-<set>/raw.jsonl` directories collected by scripts/oxiperf-remote.sh. Per workload and engine the
value is the median over invocations of each invocation's median steady iteration. Ratios are between engines of THIS
machine only (never compare absolute times across machines).
"""
import glob, json, math, os, statistics, sys
from collections import defaultdict

ENGINES = ["oxiscript-wasmi", "oxiscript-wasmi-nofuel", "oxiscript-w2c2", "oxiscript-w2c2-unchecked", "rust-native", "c-gcc"]
SHORT = {e: e.replace("oxiscript-", "") for e in ENGINES}


def load(run):
    med = defaultdict(lambda: defaultdict(list))
    fuel, invalid, n_inv = {}, set(), defaultdict(int)
    for f in sorted(glob.glob(os.path.join(run, "opt*-*", "raw.jsonl"))):
        for line in open(f):
            r = json.loads(line)
            if "error" in r or r.get("valid") is False:
                invalid.add((r.get("benchmark"), r.get("engine")))
            if r.get("kind") == "steady" and r.get("iter_ns") and r.get("valid", True):
                med[r["benchmark"]][r["engine"]].append(statistics.median(r["iter_ns"]) / 1e6)
                n_inv[(r["benchmark"], r["engine"])] += 1
                if r["engine"] == "oxiscript-wasmi" and "fuel" in r:
                    fuel[r["benchmark"]] = r["fuel"]
    bad = {b for b, _ in invalid}
    for b in bad:  # a workload with any failed cell or checksum disagreement is not reported at all
        med.pop(b, None)
    return med, fuel, invalid, n_inv


def gmean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else float("nan")


def main():
    med, fuel, invalid, n_inv = load(sys.argv[1])
    ms = {b: {e: statistics.median(v) for e, v in d.items()} for b, d in med.items()}
    print("### Median iteration time (ms), this machine\n")
    print("| workload | invocations | " + " | ".join(SHORT[e] for e in ENGINES) + " |\n|---|---:|" + "---:|" * len(ENGINES))
    for b in sorted(ms):
        inv = n_inv.get((b, "oxiscript-w2c2"), 0)
        print(f"| {b} | {inv} | " + " | ".join(f"{ms[b][e]:.1f}" if e in ms[b] else "-" for e in ENGINES) + " |")
    print("\n### Ratios between engines (time of the column engine / time of `w2c2`; below 1 = faster than checked w2c2)\n")
    cols = [e for e in ENGINES if e != "oxiscript-w2c2"]
    print("| workload | " + " | ".join(SHORT[e] for e in cols) + " | wasmi fuel (instructions) | fuel per ms |\n|---|" + "---:|" * (len(cols) + 2))
    acc = defaultdict(list)
    for b in sorted(ms):
        base = ms[b].get("oxiscript-w2c2")
        if not base:
            continue
        cells = []
        for e in cols:
            if e in ms[b]:
                x = ms[b][e] / base
                acc[e].append(x)
                cells.append(f"{x:.2f}")
            else:
                cells.append("-")
        fu = fuel.get(b)
        fpm = fu / ms[b]["oxiscript-wasmi"] if fu and "oxiscript-wasmi" in ms[b] else None
        print(f"| {b} | " + " | ".join(cells) + f" | {fu:,} | {fpm:,.0f} |" if fu and fpm else f"| {b} | " + " | ".join(cells) + " | - | - |")
    print("| **geometric mean** | " + " | ".join(f"{gmean(acc[e]):.2f}" if acc[e] else "-" for e in cols) + " | | |")
    pairs = [ms[b]["oxiscript-wasmi"] / ms[b]["oxiscript-wasmi-nofuel"] for b in ms if "oxiscript-wasmi" in ms[b] and "oxiscript-wasmi-nofuel" in ms[b]]
    if pairs:
        print(f"\nFuel metering cost on this machine: wasmi with fuel / wasmi without fuel = {gmean(pairs):.3f} (geometric mean over {len(pairs)} workloads).")
    if invalid:
        print("\nInvalid or failed cells: " + ", ".join(sorted(f"{b}/{e}" for b, e in invalid)))


main()
