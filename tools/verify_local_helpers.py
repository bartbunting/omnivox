#!/usr/bin/env python3
"""Exercise private or bundled synths through a real, isolated server."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import audit_speech_rates as rates
from benchmark_server import (
    BENCHMARK_LOGICAL_VOICE_ID, MARKER_PREFIX, TRACKED_PREFIX, IdentitySequence, ServerSession,
    configure_exact_voice, decode_record, execute_case, require_completed, timeline_for_case,
)
from build_local_helpers import ENGINES, OUT, WINDOWS, native_path
from bundled_helpers import ENGINES as BUNDLED, verify_payload
from verify_release import clean_environment, read_wav, require

VOICES = {
    "klatter": ["en-us"],
    "glottis": ["male", "large-head", "female", "child", "giant", "tiny-head", "pulled-apart", "shaky"],
    "keynote": ["en-us"],
    "clarus": [
        f"{language}:{preset}"
        for language in ("en-us", "en-gb", "de-de", "es-es", "es-mx", "fr-fr", "fr-ca", "it-it",
                         "pl-pl", "ja-jp", "fi-fi", "pt-br", "ko-kr", "zh-cn", "zh-tw")
        for preset in ("adult-male-1", "adult-female-1", "child-1", "adult-male-2",
                       "adult-male-3", "adult-female-2", "elderly-female-1", "elderly-male-1")
    ],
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
    require(session.process.returncode == 0, f"{engine} server failed to shut down cleanly")


def verify_recovery(server: Path, work: Path, engine: str, helper: Path) -> None:
    """Restore the missing program at its captured path without a worker restart."""
    windows = server.suffix.lower() == ".exe"
    root = work / f"recover {engine}"
    root.mkdir()
    restored = root / helper.name
    (root / "config.json").write_text(json.dumps({
        "schema": 4, "engine_overrides": {engine: {"program": native_path(restored, windows)}}
    }), encoding="utf-8")
    session = ServerSession([str(server), "--audio-output", "null", "--engine", "espeak",
                             "--config-dir", native_path(root, windows)], None, 30)

    def control(identifier, operation, **fields):
        response, _ = session.request_control(dict(protocol_version=1, request_id=identifier,
                                                   type=operation, **fields))
        return response

    def entry(identifier):
        return next(e for e in control(identifier, "inventory")["engines"] if e["id"] == engine)

    try:
        capabilities, _ = session.negotiate(1)
        missing = entry(2)
        require(missing["availability"]["status"] == "unavailable" and not missing["voices"],
                f"{engine} ignored a missing explicit program")
        ids = IdentitySequence()
        execute_case(session, "word", ids, "espeak", 0)
        shutil.copy2(helper, restored)
        reply = control(3, "request_engine_recovery_probe", engine_id=engine)
        require(reply["type"] == "engine_recovery_probe_requested" and reply["engine_id"] == engine,
                f"{engine} failed to accept recovery: {reply}")
        identifier = 4
        deadline = time.monotonic() + session.timeout
        while entry(identifier)["availability"]["status"] != "available":
            require(time.monotonic() < deadline, f"{engine} failed to recover")
            identifier += 1
            time.sleep(0.05)
        voice = VOICES[engine][0]
        configure_exact_voice(session, capabilities, engine, voice, identifier + 1)
        execute_case(session, "word", ids, engine, 0, voice)
    finally:
        session.close()
    require(session.process.returncode == 0, f"{engine} recovery server failed to shut down")
    print(f"{engine} passed failure, independent eSpeak and live recovery")


def verify_clarus_routing(command: list[str]) -> None:
    """Require source starts for the entire text, including the fallback and return."""
    session = ServerSession([*command, "--engine", "espeak"], None, 30)
    voice = "en-us:adult-male-1"
    english = ("clarus", voice)
    japanese = ("clarus", "ja-jp:adult-male-1")
    try:
        session.negotiate(1)
        reply, _ = session.request_control(dict(
            protocol_version=1, request_id=2, type="register_logical_voices", registry_generation=1,
            definitions=[dict(id=name, language=None, acss={}, effects={}, preferences=[
                dict(kind="exact", engine_id="clarus", voice_id=preset)])
                for name, preset in (("reading", voice), ("japanese", japanese[1]))],
            fallback_policy=dict(preferred_engines=[], allow_same_language_on_requested_engine=False,
                                 global_default=None, fallback_engines=["espeak"]),
        ))
        require(reply["type"] == "logical_voices_registered", "Clarus registration failed")
        ids = IdentitySequence()
        intact = "start 東京です end"
        cases = [("japanese", intact, [(intact, japanese)])]
        for word, fallback in (("中文", "sit/cmn"), ("東京に行く", "jpx/ja"), ("안녕하세요", "ko")):
            other = ("espeak", f"espeak:{fallback}")
            cases.append(("reading", word, [(word, other)]))
            cases.append(("reading", f"start {word} end", [("start", english), (word, other), ("end", english)]))
        for name, text, expected in cases:
            timeline = timeline_for_case("word", *ids.next(), logical_voice_id=name)
            timeline["spans"][0]["text"] = text
            dispatch = timeline["dispatch_id"]
            session.send_timeline(timeline)
            starts = []
            deadline = time.monotonic() + session.timeout
            while True:
                _, line = session.receive_line(deadline)
                if line.startswith(TRACKED_PREFIX):
                    require(line == f"{TRACKED_PREFIX}{dispatch} completed", f"routing failed: {line}")
                    break
                if line.startswith(MARKER_PREFIX):
                    event = decode_record(line[len(MARKER_PREFIX):])
                    if event["type"] == "utterance_started":
                        require(event["dispatch_id"] == dispatch, "unexpected playback dispatch")
                        actual = event["actual_voice"]
                        engine, preset = actual["engine_id"], actual["voice_id"]
                        # eSpeak reports its voice data paths with native separators.
                        if engine == "espeak":
                            preset = preset.replace("\\", "/")
                        starts.append((event["text"].strip(), (engine, preset)))
            require(starts == expected, f"unexpected playback for {text!r}: {starts}")
    finally:
        session.close()
    require(session.process.returncode == 0, "Clarus routing server failed to shut down")
    print("Clarus mixed text, script fallback and return to the selected voice passed")


def verify_local_registration(server: Path, work: Path, engine: str) -> None:
    """A local manifest must win, with an actionable failure and no silent substitution."""
    windows = server.suffix.lower() == ".exe"
    root = work / f"upgrade {engine}"
    manifest = root / "helpers.d" / "previous copy.json"
    manifest.parent.mkdir(parents=True)
    command = [str(server), "--audio-output", "null", "--config-dir", native_path(root, windows),
               "--engine", engine, "--check"]
    for enabled in (True, False):
        manifest.write_text(json.dumps({
            "schema": 1, "engine_id": engine, "enabled": enabled,
            "program": native_path(root / "private-program", windows), "arguments": ["private-arg"],
        }), encoding="utf-8")
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
        message = result.stdout + result.stderr
        require(result.returncode != 0 and engine in message and manifest.name in message,
                f"{engine} failed to identify the local registration")
        require("no TTS engine available" not in message and "private-program" not in message
                and "private-arg" not in message, f"{engine} returned an unsafe or misleading error")
        expected = "bundled" if enabled else "disabled"
        require(expected in message, f"{engine} did not explain the registration's effect")
    manifest.rename(root / manifest.name)
    result = subprocess.run(command, capture_output=True, text=True, timeout=30)
    require(result.returncode == 0 and f"engine {engine}, voice " in result.stdout,
            f"{engine} failed to return to the bundled program")


def verify(server: Path, engines: list[str], work: Path, bundled_target: str | None = None) -> None:
    windows = server.suffix.lower() == ".exe"
    if bundled_target:
        root = work / "empty configuration"
        root.mkdir()
    else:
        target = WINDOWS if windows else subprocess.check_output(
            ["rustc", "--print", "host-tuple"], text=True).strip()
        root = OUT / target
    command = [str(server), "--audio-output", "null", "--config-dir", native_path(root, windows)]
    for engine in engines:
        if bundled_target:
            helper = verify_payload(server.parent / engine, engine, bundled_target)
            verify_recovery(server, work, engine, helper)
            if engine in ENGINES:
                verify_local_registration(server, work, engine)
        else:
            helper = root / f"omnivox-{engine}-helper{server.suffix}"
        subprocess.run([
            sys.executable, "-B", str(Path(__file__).with_name("stress_helper.py")), str(helper),
            "--engine-id", engine, "--iterations", "20", "--cancel-every", "5",
            "--health-every", "4", "--require-streaming", "--require-acss", "rate",
            "--require-acss", "average_pitch", "--require-acss", "volume",
        ], check=True, timeout=180)
        session = ServerSession(command, None, 30)
        try:
            session.negotiate(1)
            inv, _ = session.request_control(dict(protocol_version=1, request_id=2, type="inventory"))
            entry = next((e for e in inv["engines"] if e["id"] == engine), None)
            require(entry is not None and entry["availability"]["status"] == "available",
                    f"{engine} unavailable")
            require([v["id"]["voice_id"] for v in entry["voices"]] == VOICES[engine],
                    f"unexpected {engine} inventory")
            markers = entry["capabilities"]["markers"]
            expected = "exact" if engine == "clarus" else "word_boundary"
            require(markers["requested_anchors"] == expected and markers["word"] == (engine == "klatter"),
                    f"wrong {engine} marker capabilities")
        finally:
            session.close()
        if bundled_target:
            audit = rates.run_target(
                command, rates.EngineTarget(engine, VOICES[engine][0]), [0.5, 0.6], 1,
                rates.DEFAULT_TEXT, rates.count_words(rates.DEFAULT_TEXT), work, 30, None,
                windows and os.name != "nt",
            )
            # The retained Eloquence v1 corpus is common to all four engines.
            for sample, reference in zip(audit["samples"], (186.494, 235.222), strict=True):
                wpm = sample["words_per_minute"]
                require(abs(wpm / reference - 1) < 0.05, f"{engine} rate calibration drift: {wpm} WPM")
                print(f"{engine} at rate {sample['rate']} measured {wpm:.1f} WPM")
        hashes = set()
        probes = VOICES[engine][:1] if engine == "clarus" else VOICES[engine]
        for index, voice in enumerate(probes):
            # Clarus IDs contain a colon, which names a stream on Windows.
            output = work / f"{engine}-probe-{index}.wav"
            subprocess.run([
                *command, "--engine", engine, "--dump-wav", voice, native_path(output, windows),
                "The water is better today. Six fresh fish cost $12.50.",
            ], check=True, timeout=30, stdout=subprocess.DEVNULL)
            read_wav(output, canonical=True)
            hashes.add(hashlib.sha256(output.read_bytes()).digest())
            exercise(command, engine, voice)
            print(f"{engine}/{voice} passed playback, stop and replacement")
        require(len(hashes) == len(probes), f"{engine} returned identical recordings")
    if bundled_target:
        from verify_clarus import verify as verify_clarus
        verify_clarus_routing(command)
        verify_clarus(server, work, bundled_target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--engine", choices=ENGINES, action="append")
    mode.add_argument("--bundled-target", help="check all bundled directories for this target")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="omnivox local ") as directory:
        work = Path(directory)
        environment = clean_environment()
        os.environ.clear()
        os.environ.update(environment, OMNIVOX_VOICE_ROOT=native_path(work, args.server.suffix == ".exe"))
        if args.server.suffix == ".exe" and os.name != "nt":
            os.environ["WSLENV"] = os.environ.get("WSLENV", "") + ":OMNIVOX_VOICE_ROOT"
        engines = list(BUNDLED) if args.bundled_target else args.engine or list(ENGINES)
        verify(args.server.resolve(), engines, work, args.bundled_target)
