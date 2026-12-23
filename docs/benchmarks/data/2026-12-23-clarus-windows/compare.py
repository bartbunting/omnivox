"""Compare exact Clarus, Eloquence and OpenEVV voices and their Windows helpers."""

import argparse
import base64
import csv
import itertools
import json
from pathlib import Path
import sys
import time

ROOT = next(p for p in Path(__file__).resolve().parents if (p / "tools/benchmark_server.py").is_file())
sys.path.insert(0, str(ROOT / "tools"))
from benchmark_server import MARKER_PREFIX, ServerSession, decode_record, milliseconds
from stress_helper import request

ENGINES = ("eloquence", "openevv", "clarus")
VOICE = dict(eloquence="v1", openevv="v1", clarus="en-us:adult-male-1")
LINE = "The quick brown fox checks interactive speech latency."
PARAGRAPH = " ".join(["Read this message until the next navigation command interrupts the current line."] * 6)
CASES = {"key": "o", "line": LINE, "code": "if count >= 42: print(file_name)", "paragraph": PARAGRAPH}


def require(condition, evidence):
    if not condition:
        raise RuntimeError(evidence)


def ms(end, start):
    return round(milliseconds(end, start), 3)


def engine_order(index):
    return list(itertools.permutations(ENGINES))[(index - 1) % 6]


def helper_command(session, number, kind, **fields):
    return session.send_line(json.dumps(request(number, kind, **fields), separators=(",", ":")))


def receive(session, number):
    at, line = session.receive_line(time.monotonic() + session.timeout)
    reply = json.loads(line)
    require(reply["request_id"] == number and reply["type"] != "error", reply["type"])
    return at, reply


def synthesize(session, number, text, rate, engine):
    sent = helper_command(
        session, number, "synthesize", text=text, anchors=[],
        settings=dict(voice_id=VOICE[engine], rate=rate, pitch=1.0, volume=1.0),
    )
    _, started = receive(session, number)
    require(started["type"] == "synthesis_started" and started["actual_voice_id"] == VOICE[engine],
            started["type"])
    sample_rate, channels = (44100, 2) if engine == "clarus" else (11025, 1)
    require(started["format"]["sample_rate"] == sample_rate and started["format"]["channels"] == channels
            and started["format"]["sample_format"] == "pcm_s16_le",
            started["format"])
    first = None
    size = 0
    non_silent = False
    while True:
        at, frame = receive(session, number)
        if frame["type"] == "synthesis_completed":
            require(non_silent and size == 2 * channels * frame["frame_count"], size)
            return ms(first, sent), ms(at, sent), frame["frame_count"]
        if frame["type"] == "audio_chunk":
            data = base64.b64decode(frame["chunk"]["data_base64"], validate=True)
            require(data, "empty PCM chunk")
            first = first or at
            size += len(data)
            non_silent = non_silent or any(data)
        else:
            require(frame["type"] == "markers", frame["type"])


def measure_helper(args, engine, block, writer):
    command = [args.helper] if engine != "clarus" else [
        str(Path(args.helper).parent / "clarus" / "omnivox-clarus-helper.exe")]
    if engine == "openevv":
        command.extend(["--openevv", args.dll])
    session = ServerSession(command, None, 30)
    try:
        helper_command(session, 1, "hello", supported_protocol_versions=[5])
        require(receive(session, 1)[1]["selected_protocol_version"] == 5, engine)
        helper_command(session, 2, "describe")
        ready, reply = receive(session, 2)
        require(reply["descriptor"]["id"] == engine, engine)
        writer.writerow([block, 0, engine, "startup", "", ms(ready, session.started_at_ns), "", "", ""])
        number = 2
        for trial in range(args.trials + 1):
            for case, text in (("helper_line", LINE), ("helper_paragraph", PARAGRAPH)):
                number += 1
                sample = synthesize(session, number, text, args.rate, engine)
                writer.writerow([block, trial, engine, case, *sample, "", ""])
        helper_command(session, number + 1, "shutdown")
        require(receive(session, number + 1)[1]["type"] == "shutting_down", engine)
    finally:
        session.close()


def configure(session):
    session.negotiate(1)
    inventory, _ = session.request_control(dict(protocol_version=1, request_id=2, type="inventory"))
    for engine in ENGINES:
        entry = next(e for e in inventory["engines"] if e["id"] == engine)
        require(entry["availability"]["status"] == "available", engine)
        if engine == "clarus":
            require(len(entry["voices"]) == 120 and any(
                v["id"] == dict(engine_id=engine, voice_id=VOICE[engine]) for v in entry["voices"]), engine)
            continue
        require([v["id"] for v in entry["voices"]] == [
            dict(engine_id=engine, voice_id=f"v{i}") for i in range(1, 9)
        ], engine)
    result, _ = session.request_control(dict(
        protocol_version=1, request_id=3, type="register_logical_voices", registry_generation=1,
        definitions=[dict(id=e, language=None, preferences=[
            dict(kind="exact", engine_id=e, voice_id=VOICE[e])], acss={}, effects={}) for e in ENGINES],
        fallback_policy=dict(preferred_engines=[], allow_same_language_on_requested_engine=False,
                             global_default=None, fallback_engines=[]),
    ))
    require(result["type"] == "logical_voices_registered", result["type"])


def send(session, engine, number, text):
    return session.send_timeline(dict(
        protocol_version=3, dispatch_id=number, generation=number, delivery_policy="ordered",
        spans=[dict(id=1, text=text, logical_voice_id=engine)], actions=[],
    ))


def measure_worker(args, writer):
    session = ServerSession([args.launcher, "--audio-output", "null", "--rate", str(args.rate)], None, 30)
    try:
        configure(session)
        number = 0
        for block in range(1, args.blocks + 1):
            for trial in range(args.trials + 1):
                for case, text in {**CASES, "interrupt": "Next line"}.items():
                    for engine in engine_order(trial + block):
                        expected = dict(engine_id=engine, voice_id=VOICE[engine])
                        number += 1
                        ids = {number}
                        cancelled = replacement = ""
                        if case == "interrupt":
                            send(session, engine, number, PARAGRAPH)
                            _, line = session.receive_line(time.monotonic() + session.timeout)
                            require(line.startswith(MARKER_PREFIX), line[:60])
                            start = decode_record(line[len(MARKER_PREFIX):])
                            require(start["type"] == "utterance_started"
                                    and start["dispatch_id"] == number
                                    and start["actual_voice"] == expected, engine)
                            stop = session.send_line("s")
                            number += 1
                            ids.add(number)
                        sent = send(session, engine, number, text)
                        results = session.wait_for_dispatches(ids)
                        if case == "interrupt":
                            previous = results[number - 1]
                            require(previous["status"] == "cancelled", previous)
                            cancelled = ms(previous["terminal_at_ns"], stop)
                        current = results[number]
                        require(current["status"] == "completed" and current["actual_voice"] == expected,
                                current)
                        if case == "interrupt":
                            replacement = ms(current["source_at_ns"], stop)
                        writer.writerow([block, trial, engine, case, ms(current["source_at_ns"], sent),
                                         ms(current["terminal_at_ns"], sent), "", cancelled, replacement])
    finally:
        session.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher")
    parser.add_argument("helper", nargs="?", help="also measure this Windows helper directly")
    parser.add_argument("dll", nargs="?", help="absolute Windows path to the x86 OpenEVV DLL")
    parser.add_argument("--blocks", type=int, default=6)
    parser.add_argument("--trials", type=int, default=10)
    parser.add_argument("--rate", type=float, default=0.66)
    parser.add_argument("--helper-only", action="store_true")
    args = parser.parse_args()
    if bool(args.helper) != bool(args.dll):
        parser.error("supply both helper and DLL or omit both to measure only the worker")
    if not (0 <= args.rate <= 2 and args.blocks > 0 and args.trials > 0):
        parser.error("expected a rate between 0 and 2 and positive block and trial counts")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["block", "trial", "engine", "case", "first_ms", "terminal_ms",
                     "pcm_frames", "stop_to_cancel_ms", "stop_to_next_ms"])
    if not args.helper_only:
        measure_worker(args, writer)
    if args.helper:
        for block in range(1, args.blocks + 1):
            for engine in engine_order(block):
                measure_helper(args, engine, block, writer)


if __name__ == "__main__":
    main()
