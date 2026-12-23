"""Send Stop and a new long passage every 100 ms without waiting for replies."""

import argparse
import csv
import sys
import time

from compare import CASES, PARAGRAPH, VOICES, ServerSession, configure, elapsed, order, require, send

LONG = " ".join([PARAGRAPH] * 4)
INTERVAL = 100_000_000


def burst(session, voice, first, writer, block, steps):
    engine = voice["engine_id"]
    warm = first - 1
    send(session, engine, warm, CASES["line"])
    ready = session.wait_for_dispatches({warm})[warm]
    require(ready["status"] == "completed" and ready["actual_voice"] == voice, engine)
    starts = [send(session, engine, first, LONG)]
    for step in range(1, steps + 1):
        remaining = starts[-1] + INTERVAL - time.perf_counter_ns()
        if remaining > 0:
            time.sleep(remaining / 1e9)
        starts.append(session.send_line("s"))
        send(session, engine, first + step, LONG)

    # ServerSession timestamps responses on a separate reader thread.
    group = session.wait_for_dispatches(set(range(first, first + steps + 1)))
    for r in group.values():
        require(r["status"] in ("cancelled", "completed"), r)
        if r["source_at_ns"] is not None:
            require(r["actual_voice"] == voice, r)
        else:
            require(r["status"] == "cancelled", r)
    require(group[first + steps]["status"] == "completed", "Final request did not finish")
    for step in range(1, steps + 1):
        previous, current = group[first + step - 1], group[first + step]
        stop = starts[step]
        cancelled = previous["status"] == "cancelled"
        onset = current["source_at_ns"]
        writer.writerow([block, engine, step, elapsed(stop, starts[step - 1]), previous["status"],
                         elapsed(previous["terminal_at_ns"], stop) if cancelled else "",
                         elapsed(onset, stop) if onset is not None else ""])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher")
    parser.add_argument("--steps", type=int, choices=(10, 30), default=10)
    parser.add_argument("--pilot", action="store_true", help="one block only")
    args = parser.parse_args()
    voices = {e: dict(engine_id=e, voice_id=v) for e, v in {**VOICES, "dectalk": "paul"}.items()}
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["block", "engine", "step", "interval_ms", "previous_status",
                     "stop_to_cancel_ms", "stop_to_next_ms"])
    session = ServerSession([args.launcher, "--audio-output", "null", "--rate", "0.66"], None, 45)
    try:
        configure(session, voices)
        first = 2
        for index in range(1 if args.pilot else len(voices)):
            for engine in order(list(voices), index):
                burst(session, voices[engine], first, writer, index + 1, args.steps)
                first += args.steps + 2
                sys.stdout.flush()
            print(f"Checked navigation block {index + 1}", file=sys.stderr, flush=True)
    finally:
        session.close()


if __name__ == "__main__":
    main()
