#!/usr/bin/env python3
"""Exercise staged local synths through a real Linux or Windows server."""
from __future__ import annotations

import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from benchmark_server import (
    BENCHMARK_LOGICAL_VOICE_ID, MARKER_PREFIX, IdentitySequence, ServerSession,
    configure_exact_voice, decode_record, execute_case, require_completed, timeline_for_case,
)
from build_local_helpers import ENGINES, OUT, WINDOWS, native_path
from verify_release import clean_environment, read_wav, require

VOICES = {
    "klatter": ["en-us"],
    "glottis": ["male", "large-head", "female", "child", "giant", "tiny-head", "pulled-apart", "shaky"],
    "keynote": ["en-us"],
}


def exercise(command: list[str], engine: str, voice: str) -> None:
    session = ServerSession([*command, "--rate", "0.8"], None, 30)
    try:
        capabilities, _ = session.negotiate(1)
        configure_exact_voice(session, capabilities, engine, voice, 2)
        ids = IdentitySequence()
        for case in ("character", "dense", "multipart"):
            execute_case(session, case, ids, engine, 0, voice)

        def timeline(case):
            return timeline_for_case(case, *ids.next(), logical_voice_id=BENCHMARK_LOGICAL_VOICE_ID)

        long = timeline("line")
        long["spans"][0]["text"] = (long["spans"][0]["text"] + " ") * 40
        session.send_timeline(long)
        _, line = session.receive_line(time.monotonic() + session.timeout)
        require(line.startswith(MARKER_PREFIX), "missing playback start")
        start = decode_record(line[len(MARKER_PREFIX):])
        expected = {"engine_id": engine, "voice_id": voice}
        previous = long["dispatch_id"]
        require(start["type"] == "utterance_started" and start["dispatch_id"] == previous
                and start["actual_voice"] == expected, f"unexpected start {start}")
        session.send_line("s")
        short = timeline("word")
        session.send_timeline(short)
        next_id = short["dispatch_id"]
        results = session.wait_for_dispatches({previous, next_id})
        require(results[previous]["status"] == "cancelled", f"stop failed for {expected}")
        require_completed(results[next_id], next_id)
        require(results[next_id]["actual_voice"] == expected, f"replacement lost {expected}")
    finally:
        session.close()


def verify(server: Path, engines: list[str], work: Path) -> None:
    windows = server.suffix.lower() == ".exe"
    target = WINDOWS if windows else subprocess.check_output(
        ["rustc", "--print", "host-tuple"], text=True).strip()
    root = OUT / target
    command = [str(server), "--audio-output", "null", "--config-dir", native_path(root, windows)]
    for engine in engines:
        helper = root / f"omnivox-{engine}-helper{server.suffix}"
        subprocess.run([
            sys.executable, "-B", str(Path(__file__).with_name("stress_helper.py")), str(helper),
            "--engine-id", engine, "--iterations", "20", "--cancel-every", "5",
            "--health-every", "4", "--require-streaming", "--require-acss", "rate",
            "--require-acss", "average_pitch", "--require-acss", "volume",
        ], check=True)
        session = ServerSession(command, None, 30)
        try:
            session.negotiate(1)
            inv, _ = session.request_control(dict(protocol_version=1, request_id=2, type="inventory"))
            entry = next((e for e in inv["engines"] if e["id"] == engine), None)
            require(entry is not None and entry["availability"]["status"] == "available",
                    f"{engine} unavailable")
            require([v["id"]["voice_id"] for v in entry["voices"]] == VOICES[engine],
                    f"unexpected {engine} inventory")
        finally:
            session.close()
        hashes = set()
        for voice in VOICES[engine]:
            output = work / f"{engine}-{voice}.wav"
            subprocess.run([
                *command, "--engine", engine, "--dump-wav", voice, native_path(output, windows),
                "The water is better today. Six fresh fish cost $12.50.",
            ], check=True, timeout=30, stdout=subprocess.DEVNULL)
            read_wav(output, canonical=True)
            hashes.add(hashlib.sha256(output.read_bytes()).digest())
            exercise(command, engine, voice)
            print(f"{engine}/{voice} passed playback, stop and replacement")
        require(len(hashes) == len(VOICES[engine]), f"{engine} returned identical recordings")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--engine", choices=ENGINES, action="append")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="omnivox local ") as directory:
        work = Path(directory)
        environment = clean_environment()
        os.environ.clear()
        os.environ.update(environment, OMNIVOX_VOICE_ROOT=native_path(work, args.server.suffix == ".exe"))
        if args.server.suffix == ".exe" and os.name != "nt":
            os.environ["WSLENV"] = os.environ.get("WSLENV", "") + ":OMNIVOX_VOICE_ROOT"
        verify(args.server.resolve(), args.engine or list(ENGINES), work)
