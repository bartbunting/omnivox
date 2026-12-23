"""Recalculate the published two-engine medians, p95s and block counts."""

import csv
from pathlib import Path
from statistics import median
import sys

from compare import CASES, ENGINES
from benchmark_server import nearest_rank


def registration(rows):
    expected = [(pair, flag) for pair in range(21) for flag in (0, 1)]
    if sorted((int(row["pair"]), int(row["openevv"])) for row in rows) != expected:
        raise ValueError("missing or duplicate registration samples")
    print("startup metric without_ms with_ms paired_delta_ms pairs_slower")
    for metric in ("ready_ms", "inventory_ms", "eloquence_source_ms"):
        groups = [
            [float(r[metric]) for r in rows if r["openevv"] == flag and int(r["pair"])]
            for flag in ("0", "1")
        ]
        deltas = [b - a for a, b in zip(*groups)]
        print("startup", metric, *(round(median(g), 3) for g in [*groups, deltas]),
              sum(d > 0 for d in deltas))


def summarize(path):
    with path.open(encoding="utf-8", newline="") as data:
        rows = list(csv.DictReader(data))
    if rows and "pair" in rows[0]:
        registration(rows)
        return
    cases = [*CASES, "interrupt"]
    if any(row["case"] == "startup" for row in rows):
        cases.extend(["startup", "helper_line", "helper_paragraph"])
    blocks = range(1, 11)
    expected = {
        (engine, case, block, trial)
        for engine in ENGINES
        for case in cases
        for block in blocks
        for trial in (range(1) if case == "startup" else range(11))
    }
    values = {}
    for row in rows:
        engine, case = row["engine"], row["case"]
        block, trial = int(row["block"]), int(row["trial"])
        expected.remove((engine, case, block, trial))
        if case != "startup" and trial == 0:
            continue
        metrics = ["terminal_ms"]
        if case != "startup":
            metrics.insert(0, "first_ms")
        if case.startswith("helper_"):
            metrics.append("pcm_frames")
        elif case == "interrupt":
            metrics.extend(["stop_to_cancel_ms", "stop_to_next_ms"])
        for name in metrics:
            group = values.setdefault((case, name), {})
            group.setdefault((engine, block), []).append(float(row[name]))
    if expected:
        raise ValueError(f"{len(expected)} missing trials")
    print(path.name, "Eloquence / OpenEVV. Relative changes compare medians.")
    print("case metric n p50_E p50_O p95_E p95_O delta percent blocks_O_lower")
    for (case, name), samples in values.items():
        def all_blocks(engine):
            return [v for b in blocks for v in samples[engine, b]]

        first, second = map(all_blocks, ENGINES)
        count = 10 if case == "startup" else 100
        if len(first) != count or len(second) != count:
            raise ValueError(f"incomplete {case} {name}")
        a, b = median(first), median(second)
        lower = sum(median(samples["openevv", i]) < median(samples["eloquence", i])
                    for i in blocks)
        print(case, name, count, f"{a:.3f}", f"{b:.3f}",
              nearest_rank(first, .95), nearest_rank(second, .95),
              f"{b - a:+.3f}", f"{(b / a - 1) * 100:+.1f}%", lower)


if __name__ == "__main__":
    for filename in sys.argv[1:]:
        summarize(Path(filename))
