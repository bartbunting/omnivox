"""Validate paired trials and summarize timings and Linux memory in the supplied TSVs."""

import argparse
import csv
from collections import defaultdict
from math import ceil, isfinite
from pathlib import Path
from statistics import median

from compare import CASES

BUILDS = ("current", "candidate")


def summarize(path):
    with path.open(encoding="utf-8", newline="") as source:
        reader = csv.DictReader(source, delimiter="\t")
        memory = "combined_PSS_KiB" in (reader.fieldnames or [])
        rows = list(reader)
    output = defaultdict(dict)
    audio = defaultdict(set)
    pairs = range(1, 7) if memory else range(31)
    combinations = (
        [
            (str(n), state)
            for n, state in enumerate(("ready", "en-us", "ja-jp", "zh-cn", "en-us"), 2)
        ]
        if memory
        else [(rate, case) for rate in ("0.5", "1.0") for case, _, _ in CASES]
    )
    expected = {(pair, build, key) for key in combinations for pair in pairs for build in BUILDS}
    for row in rows:
        pair, build = int(row["pair"]), row["build"]
        if memory:
            key = row["step"], row["state"]
            metrics = ["combined_PSS_KiB"]
            if int(row["swap_KiB"]):
                raise ValueError("Swapped helper memory cannot be compared with resident memory")
        else:
            key = row["rate"], row["case"]
            metrics = ["first_ms", "total_ms"]
            if key[1] == "first_line":
                metrics += ["ready_ms", "launch_first_ms"]
        entry = (pair, build, key)
        if entry not in expected:
            raise ValueError(f"Duplicate or unexpected trial {entry}")
        expected.remove(entry)
        if key[1] != "ready":
            digest = row["pcm_sha256"]
            if len(digest) != 64 or len(bytes.fromhex(digest)) != 32:
                raise ValueError(f"Invalid PCM hash in {entry}")
            audio[key].add((digest, row.get("frames")))
        for metric in metrics:
            value = float(row[metric])
            if not isfinite(value) or value <= 0:
                raise ValueError(f"Invalid {metric} in {entry}")
            if pair != 0:
                output[(*key, metric)][pair, build] = value
    if expected:
        raise ValueError(f"Missing trial count for {path} is {len(expected)}")
    differences = [key for key, variants in audio.items() if len(variants) > 1]
    print(f"{path.name} — {len(rows)} observations, varying PCM or frame counts {differences}")
    print("case metric | pinned / candidate median | change | p95 | lower candidate pairs")
    for key, records in sorted(output.items()):
        a, b = ([records[i, name] for i in pairs if i] for name in BUILDS)
        before, after = median(a), median(b)
        change = (after / before - 1) * 100
        index = ceil(0.95 * len(a)) - 1
        p95 = "-" if memory else f"{sorted(a)[index]:.3f} / {sorted(b)[index]:.3f}"
        wins = sum(right < left for left, right in zip(a, b))
        print(*key, f"| {before:.3f} / {after:.3f} | {change:+.1f}% | {p95} | {wins}/{len(a)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paths", type=Path, nargs="+")
    for path in parser.parse_args().paths:
        summarize(path)
