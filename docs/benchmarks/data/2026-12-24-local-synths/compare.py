"""Time the same synthetic prompts and Stop on a running Omnivox worker."""

import argparse
import csv
from pathlib import Path
import sys
import time

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools"))
from benchmark_server import MARKER_PREFIX, ServerSession, decode_record, dense_actions, milliseconds

VOICES = {"keynote": "en-us", "klatter": "en-us", "glottis": "male",
          "clarus": "en-us:adult-male-1", "eloquence": "v1"}
PARAGRAPH = " ".join(["Read this message until the next navigation command interrupts the current line."] * 6)
CASES = {"key": "o", "line": "The quick brown fox checks interactive speech latency.",
         "code": "if count >= 42: print(file_name)", "paragraph": PARAGRAPH,
         "tracked": PARAGRAPH, "interrupt": "Next line"}


def require(ok, evidence):
    if not ok:
        raise RuntimeError(evidence)


def elapsed(end, start):
    require(end is not None and end >= start, "Missing or out-of-order response")
    return f"{milliseconds(end, start):.3f}"


def order(engines, index):
    # Alternate low and high offsets. Across rotations and reversals every
    # engine appears equally often in each position and after each other one.
    n = len(engines)
    offsets = [0] + [(i + 1) // 2 if i % 2 else -(i // 2) for i in range(1, n)]
    result = [engines[(index + offset) % n] for offset in offsets]
    return result if (index // n) % 2 == 0 else result[::-1]


def configure(peer, voices):
    peer.negotiate(1)
    info, _ = peer.request_control(dict(protocol_version=1, request_id=2, type="inventory"))
    engines = {e["id"]: e for e in info["engines"]}
    for engine, voice in voices.items():
        entry = engines[engine]
        require(entry["availability"]["status"] == "available", engine)
        require(voice in [v["id"] for v in entry["voices"]], engine)
    registered, _ = peer.request_control(dict(
        protocol_version=1, request_id=3, type="register_logical_voices", registry_generation=1,
        definitions=[dict(id=e, language=None, preferences=[dict(kind="exact", **v)],
                          acss={}, effects={}) for e, v in voices.items()],
        fallback_policy=dict(preferred_engines=[], allow_same_language_on_requested_engine=False,
                             global_default=None, fallback_engines=[])))
    require(registered["type"] == "logical_voices_registered", registered["type"])
    bindings = registered["registration"]["bindings"]
    require(len(bindings) == len(voices) and all(b["status"] == "resolved" for b in bindings),
            "Unresolved voice")


def send(peer, engine, number, text, tracked=False):
    return peer.send_timeline(dict(
        protocol_version=3, dispatch_id=number, generation=number, delivery_policy="ordered",
        spans=[dict(id=1, text=text, logical_voice_id=engine)],
        actions=dense_actions(text) if tracked else []))


def trial_row(peer, voice, number, case):
    engine = voice["engine_id"]
    ids = {number}
    cancel = replacement = ""
    if case == "interrupt":
        send(peer, engine, number - 1, PARAGRAPH)
        _, line = peer.receive_line(time.monotonic() + peer.timeout)
        require(line.startswith(MARKER_PREFIX), "Expected the paragraph start")
        start = decode_record(line[len(MARKER_PREFIX):])
        require(start["type"] == "utterance_started" and start["dispatch_id"] == number - 1
                and start["actual_voice"] == voice, engine)
        ids.add(number - 1)
        stop = peer.send_line("s")
    sent = send(peer, engine, number, CASES[case], case == "tracked")
    results = peer.wait_for_dispatches(ids)
    if case == "interrupt":
        previous = results[number - 1]
        require(previous["status"] == "cancelled", previous)
        cancel = elapsed(previous["terminal_at_ns"], stop)
        replacement = elapsed(results[number]["source_at_ns"], stop)
    current = results[number]
    require(current["status"] == "completed" and current["actual_voice"] == voice, current)
    return (elapsed(current["source_at_ns"], sent), elapsed(current["terminal_at_ns"], sent),
            cancel, replacement)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher", help="WSL launcher for Windows or path to the Linux binary")
    parser.add_argument("--pilot", action="store_true", help="one warm-up and one measured run only")
    args = parser.parse_args()
    voices = {e: dict(engine_id=e, voice_id=v) for e, v in VOICES.items()}
    blocks, trials = (1, 1) if args.pilot else (10, 6)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["block", "trial", "engine", "case", "first_ms", "terminal_ms",
                     "stop_to_cancel_ms", "stop_to_next_ms"])
    peer = ServerSession([args.launcher, "--audio-output", "null", "--rate", "0.66"], None, 45)
    try:
        configure(peer, voices)
        number = 0
        for block in range(1, blocks + 1):
            for trial in range(trials + 1):
                for position, case in enumerate(CASES):
                    for engine in order(list(voices), block - 1 + trial + position):
                        number += 2
                        result = trial_row(peer, voices[engine], number, case)
                        writer.writerow([block, trial, engine, case, *result])
            sys.stdout.flush()
            print(f"Checked block {block}/{blocks}", file=sys.stderr, flush=True)
    finally:
        peer.close()


if __name__ == "__main__":
    main()
