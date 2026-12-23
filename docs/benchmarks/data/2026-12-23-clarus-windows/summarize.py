"""Check each trial and print the median, nearest-rank p95 and block medians."""

import csv
import math
from pathlib import Path
from statistics import median

ENGINES = ("clarus", "eloquence", "openevv")
BLOCKS = range(1, 7)
CASES = ("key", "line", "code", "paragraph", "interrupt", "helper_line", "helper_paragraph")
HZ = dict(clarus=44100, eloquence=11025, openevv=11025)


def read_trials(filename, cases, count):
    with Path(__file__).with_name(filename).open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    expected = {(engine, block, case, trial)
                for engine in ENGINES for block in BLOCKS for case in cases
                for trial in range(1 if case == "startup" else count + 1)}
    for row in rows:
        case = row.get("case", "native")
        expected.remove((row["engine"], int(row["block"]), case, int(row["trial"])))
        if case != "startup" and not (0 < float(row["first_ms"]) <= float(row["terminal_ms"])):
            raise ValueError(row)
        if case == "interrupt" and not (float(row["stop_to_cancel_ms"]) > 0 and
                                        float(row["stop_to_next_ms"]) > 0):
            raise ValueError(row)
    if expected:
        raise ValueError(f"missing {len(expected)} trials")
    return rows


def show(label, rows, metric):
    def get(r):
        return metric(r) if callable(metric) else float(r[metric])
    samples = sorted(map(get, rows))
    blocks = [median(get(r) for r in rows if int(r["block"]) == b) for b in BLOCKS]
    print(f"{label:24s} {median(samples):8.3f} {samples[math.ceil(len(samples)*0.95)-1]:8.3f}",
          " ".join(f"{x:.2f}" for x in blocks))


def main():
    wsl = read_trials("windows.csv", (*CASES, "startup"), 10)
    native = read_trials("native.csv", ("native",), 20)
    for engine in ENGINES:
        print(f"\n{engine:24s}   median      p95   block medians")
        for case in (*CASES, "startup"):
            group = [r for r in wsl if r["engine"] == engine and r["case"] == case
                     and (case == "startup" or int(r["trial"]) > 0)]
            if case == "interrupt":
                show("stop to cancel", group, "stop_to_cancel_ms")
                show("stop to replacement", group, "stop_to_next_ms")
            elif case != "startup":
                show(case + " first", group, "first_ms")
            if case.startswith("helper_") or case in ("startup", "paragraph"):
                show(case + " total", group, "terminal_ms")
        cold = [r for r in native if r["engine"] == engine and int(r["trial"]) == 0]
        show("native launch", cold, "launch_ms")
        show("first paragraph onset", cold, "first_ms")
        show("launch plus onset", cold, lambda r: float(r["launch_ms"]) + float(r["first_ms"]))
        measured = [r for r in native if r["engine"] == engine and int(r["trial"]) > 0]
        last = [r for r in measured if int(r["trial"]) == 20]
        show("native first", measured, "first_ms")
        show("native total", measured, "terminal_ms")
        show("audio seconds", measured, lambda r: int(r["pcm_frames"]) / HZ[engine])
        show("times real time", measured, lambda r: int(r["pcm_frames"]) * 1000 /
             (HZ[engine] * float(r["terminal_ms"])))
        show("CPU ms per paragraph", last, lambda r: float(r["cpu_since_warmup_ms"]) / 20)
        show("working set MiB", last, "working_set_mib")
        show("private MiB", last, "private_mib")


if __name__ == "__main__":
    main()
