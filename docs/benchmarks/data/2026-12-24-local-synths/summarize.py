"""Check all rows and recompute medians, nearest-rank p95s and block medians."""

import csv
import math
from pathlib import Path
from statistics import median
import sys

ENGINES = ("keynote", "klatter", "glottis", "clarus", "eloquence")
BLOCKS = range(1, 11)
CASES = ("key", "line", "code", "paragraph", "tracked", "interrupt")


def check(valid, row):
    if not valid:
        raise ValueError(f"Invalid measurement: {row}")


def read(path, native=False):
    cases = ("native",) if native else CASES
    expected = {(engine, block, trial, case) for engine in ENGINES for block in BLOCKS
                for trial in range(13 if native else 7) for case in cases}
    with path.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    for r in rows:
        engine, case = r["engine"], r.get("case", "native")
        check(None not in r and None not in r.values(), r)
        for k, v in r.items():
            if k not in ("engine", "case") and v != "":
                r[k] = float(v)
                check(math.isfinite(r[k]), r)
        key = (engine, r["block"], r["trial"], case)
        check(key in expected, r)
        expected.remove(key)
        check(0 < r["first_ms"] <= r["terminal_ms"], r)
        if native:
            check(r["sample_rate"] == (22050 if engine in ("glottis", "klatter") else 11025), r)
            check(0 < r["chunks"] <= r["frames"] and r["frames"].is_integer(), r)
            check(min(r["launch_ms"], r["private_mib"], r["working_set_mib"]) > 0, r)
            check(r["cpu_ms"] >= 0 and (r["trial"] != 0 or r["cpu_ms"] == 0), r)
        elif case == "interrupt":
            check(r["stop_to_cancel_ms"] > 0 and r["stop_to_next_ms"] >= r["first_ms"], r)
        else:
            check(r["stop_to_cancel_ms"] == r["stop_to_next_ms"] == "", r)
    if expected:
        raise ValueError(f"{path.name} is missing {len(expected)} trials")
    return rows


def show(label, rows, metric):
    def get(row):
        return metric(row) if callable(metric) else row[metric]

    values = sorted(get(r) for r in rows)
    blocks = [median(get(r) for r in rows if r["block"] == b)
              for b in sorted({r["block"] for r in rows})]
    # Ten fresh processes alone give little information about the tail.
    p95 = f"{values[math.ceil(0.95 * len(values)) - 1]:8.3f}" if len(values) >= 20 else "       -"
    print(f"{label:23s} {len(rows):3d} {median(values):8.3f} {p95}",
          " ".join(f"{x:.2f}" for x in blocks))


def worker(path):
    rows = read(path)
    for e in ENGINES:
        print(f"\n{path.stem} {e}    n   median      p95   block medians")
        for case in CASES:
            group = [r for r in rows if r["engine"] == e and r["case"] == case and r["trial"]]
            if case == "interrupt":
                show("stop to cancellation", group, "stop_to_cancel_ms")
                show("stop to next line", group, "stop_to_next_ms")
            else:
                show(case + " onset", group, "first_ms")
                show(case + " completion", group, "terminal_ms")


def native(path):
    rows = read(path, native=True)
    for e in ENGINES:
        print(f"\n{path.stem} {e}    n   median      p95   block medians")
        fresh = [r for r in rows if r["engine"] == e and not r["trial"]]
        warm = [r for r in rows if r["engine"] == e and r["trial"]]
        last = [r for r in warm if r["trial"] == 12]
        for start in fresh:
            runs = [r for r in warm if r["block"] == start["block"]]
            check(all(r["launch_ms"] == start["launch_ms"] for r in runs), start)
            cpu = [r["cpu_ms"] for r in sorted(runs, key=lambda r: r["trial"])]
            check(cpu == sorted(cpu) and cpu[-1] > 0, start)
        show("launch to descriptor", fresh, "launch_ms")
        show("first request onset", fresh, "first_ms")
        show("launch plus onset", fresh, lambda r: r["launch_ms"] + r["first_ms"])
        show("warm first chunk", warm, "first_ms")
        show("warm completion", warm, "terminal_ms")
        show("audio seconds", warm, lambda r: r["frames"] / r["sample_rate"])
        show("times real time", warm, lambda r: 1000 * r["frames"] / r["sample_rate"] / r["terminal_ms"])
        show("chunks", warm, "chunks")
        show("CPU ms per paragraph", last, lambda r: r["cpu_ms"] / 12)
        show("private MiB", last, "private_mib")
        show("working set MiB", last, "working_set_mib")


def navigation(path):
    engines = (*ENGINES, "dectalk")
    steps = 30 if path.stem.endswith("-long") else 10
    expected = {(e, b, i) for e in engines for b in range(1, 7) for i in range(1, steps + 1)}
    with path.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    previous = {}
    for r in rows:
        check(None not in r and None not in r.values(), r)
        block, step = int(r["block"]), int(r["step"])
        key = (r["engine"], block, step)
        check(key in expected, r)
        expected.remove(key)
        r["block"] = block
        r["step"] = step
        for field in ("interval_ms", "stop_to_cancel_ms", "stop_to_next_ms"):
            if r[field] != "":
                r[field] = float(r[field])
                check(math.isfinite(r[field]) and r[field] > 0, r)
        check(r["interval_ms"] != "" and (step != steps or r["stop_to_next_ms"] != ""), r)
        check(r["previous_status"] == ("cancelled" if r["stop_to_cancel_ms"] else "completed"), r)
        if step > 1:
            prior = previous.get((r["engine"], block))
            check(prior is not None and prior["step"] == step - 1, r)
            if not prior["stop_to_next_ms"]:
                check(r["previous_status"] == "cancelled", r)
        previous[(r["engine"], block)] = r
    check(not expected, f"missing {len(expected)} navigation samples")
    intervals = [r["interval_ms"] for r in rows]
    print(f"\n{path.stem}: {len(rows)} requests, interval min/median/max "
          f"{min(intervals):.3f} / {median(intervals):.3f} / {max(intervals):.3f} ms")
    for engine in engines:
        group = [r for r in rows if r["engine"] == engine]
        cancelled = [r for r in group if r["previous_status"] == "cancelled"]
        spoken = [r for r in group if r["stop_to_next_ms"]]
        late = sum(r["stop_to_next_ms"] >= 100 for r in spoken)
        print(f"{engine}: {len(cancelled)} cancelled, {len(spoken)} starts, {late} at 100 ms or later")
        if cancelled:
            show("stop to cancellation", cancelled, "stop_to_cancel_ms")
        show("stop to next passage", spoken, "stop_to_next_ms")


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    reports = {"windows.csv": worker, "linux.csv": worker, "native.csv": native,
               "windows-nav.csv": navigation, "linux-nav.csv": navigation,
               "windows-nav-long.csv": navigation, "linux-nav-long.csv": navigation}
    for filename in (sys.argv[1:] or reports):
        reports[filename](root / filename)
