#!/usr/bin/env python3
"""Compare native Keynote samples with the pinned upstream C example."""
from __future__ import annotations

import argparse
import base64
import hashlib
from pathlib import Path
import subprocess
import tempfile
import wave

from audit_speech_rates import DEFAULT_TEXT
from stress_helper import HelperSession, PROTOCOL_VERSION, request
from verify_release import require

CASES = (
    "Hello world.", "A", "Next line.", "Please read the next sentence.",
    "Six fresh fish.", "Are you there?", "Dr. Smith paid $12.50 today.",
    "The time is 3:15 PM.", "Call 555 1234.", "File one, line two.",
    "The quick brown fox jumps over the lazy dog.", DEFAULT_TEXT,
)


def native(session: HelperSession, number: int, text: str, rate: float) -> bytes:
    settings = dict(voice_id="en-us", rate=rate, pitch=1.0, volume=1.0)
    session.send(request(number, "synthesize", text=text, settings=settings, anchors=[]))
    start = session.receive(number)
    require(start["type"] == "synthesis_started" and start["actual_voice_id"] == "en-us",
            "Keynote synthesis did not start")
    fmt = start["format"]
    require(fmt["sample_rate"] == 11025 and fmt["channels"] == 1, "wrong Keynote sample clock")
    audio = bytearray()
    while True:
        response = session.receive(number)
        if response["type"] == "synthesis_completed":
            require(audio and len(audio) == response["frame_count"] * 2, "wrong frame count")
            return bytes(audio)
        require(response["type"] == "audio_chunk", f"unexpected message {response['type']}")
        audio.extend(base64.b64decode(response["chunk"]["data_base64"], validate=True))


def reference(program: Path, output: Path, text: str) -> bytes:
    subprocess.run([program, output, text], check=True, stdout=subprocess.DEVNULL, timeout=15)
    with wave.open(str(output), "rb") as wav:
        require((wav.getnchannels(), wav.getframerate(), wav.getsampwidth()) == (1, 11025, 2),
                "wrong source format")
        return wav.readframes(wav.getnframes())


def verify(helper: Path, say2wav: Path, openbst: Path | None, output: Path) -> None:
    session = HelperSession([helper])
    try:
        session.send(request(1, "hello", supported_protocol_versions=[PROTOCOL_VERSION]))
        require(session.receive(1)["selected_protocol_version"] == PROTOCOL_VERSION,
                "helper protocol negotiation failed")
        session.send(request(2, "describe"))
        require(session.receive(2)["descriptor"]["id"] == "keynote", "wrong helper")
        number = 2
        for case, text in enumerate(CASES, start=1):
            for rate, prefix in ((0.25, ""), (0.5, "~r-50]")):
                number += 1
                expected = reference(say2wav, output, prefix + text)
                actual = native(session, number, text, rate)
                require(actual == expected, f"native audio differs for case {case} at rate {rate}")
                if openbst and not prefix:
                    # This second implementation is a comparison, never the reference.
                    other = subprocess.check_output(
                        [openbst, "--build", "1995", "--raw", text], timeout=15)
                    print(case, len(expected) // 2, len(other) // 2, expected == other,
                          hashlib.sha256(expected).hexdigest(), hashlib.sha256(other).hexdigest())
    finally:
        session.stop()
    print(f"All {len(CASES)} Keynote passages matched BeSTspeech C89 at both rates.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    parser.add_argument("say2wav", type=Path, help="native BeSTspeech C89 example executable")
    parser.add_argument("--openbst", type=Path, help="optional native OpenBST bstspeak executable")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="keynote-") as directory:
        verify(args.helper.resolve(), args.say2wav.resolve(), args.openbst, Path(directory) / "test.wav")
