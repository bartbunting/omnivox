"""Compare original and peak-limited OpenEVV DLLs through one Windows helper."""

import argparse
from array import array
from base64 import b64decode
from contextlib import contextmanager
import csv
from itertools import chain, pairwise, product
from pathlib import Path
import string
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools"))
from stress_helper import HelperSession, request


@contextmanager
def helper(program, dll):
    session = HelperSession([program, "--openevv", dll])
    try:
        session.send(request(1, "hello", supported_protocol_versions=[5]))
        if session.receive(1)["selected_protocol_version"] != 5:
            raise RuntimeError("Expected helper protocol 5")
        session.send(request(2, "describe"))
        engine = session.receive(2)["descriptor"]
        if engine["id"] != "openevv" or len(engine["voices"]) != 8:
            raise RuntimeError("Expected eight OpenEVV voices")
        yield session
        session.send(request(10_000, "shutdown"))
        if session.receive(10_000)["type"] != "shutting_down":
            raise RuntimeError("Shutdown failed")
    finally:
        session.stop()


def render(session, number, voice, text, rate, pitch):
    settings = dict(voice_id=voice, rate=rate, pitch=pitch, volume=1.0)
    session.send(request(number, "synthesize", text=text, anchors=[], settings=settings))
    start = session.receive(number)
    fmt = start["format"]
    if (start["type"], start["actual_voice_id"], fmt["sample_rate"],
            fmt["channels"], fmt["sample_format"]) != (
            "synthesis_started", voice, 11025, 1, "pcm_s16_le"):
        raise RuntimeError(f"Unexpected voice or audio format for request {number}")
    pcm = array("h")
    chunks, markers = [], []
    while True:
        frame = session.receive(number)
        if frame["type"] == "audio_chunk":
            pcm.frombytes(b64decode(frame["chunk"]["data_base64"], validate=True))
            chunks.append(len(pcm))
        elif frame["type"] == "markers":
            markers.extend(frame["markers"])
        elif frame["type"] == "synthesis_completed":
            if len(pcm) != frame["frame_count"] or not any(pcm):
                raise RuntimeError(f"Invalid audio for request {number}")
            if sys.byteorder != "little":
                pcm.byteswap()
            return pcm, chunks, markers
        else:
            raise RuntimeError(f"Unexpected response for request {number}")


def steps(samples):
    jumps = [abs(b - a) for a, b in pairwise(samples)]
    return max(jumps), sum(delta > 40000 for delta in jumps)


def run(original, fixed, output):
    writer = csv.writer(output, lineterminator="\n")
    writer.writerow("voice,text,rate,pitch,frames,chunks,markers,negative,positive,"
                    "max_before,max_after,jumps_before,jumps_after".split(","))
    # Start with the reported pair before running the same ordered sweep on both DLLs.
    pair = [("v1", "o", 0.66, pitch) for pitch in (1.0, 1.5)]
    phrases = ["test", "Open the next file.", "One two three four five six seven eight nine ten."]
    sweep = product([f"v{i}" for i in range(1, 9)], [*string.ascii_lowercase, *phrases],
                    (0.66, 0.5, 1.0), (1.0, 1.5))
    for number, case in enumerate(chain(pair, sweep), 3):
        a, chunks, markers = render(original, number, *case)
        b, other_chunks, other_markers = render(fixed, number, *case)
        if chunks != other_chunks or markers != other_markers:
            raise RuntimeError(f"Timing or marker change in {case}")
        changed = [(i, x, y) for i, (x, y) in enumerate(zip(a, b, strict=True)) if x != y]
        negative = sum(x > 0 and y == -32768 for _, x, y in changed)
        positive = sum(x < 0 and y == 32767 for _, x, y in changed)
        if len(changed) != negative + positive:
            raise RuntimeError(f"Unexpected sample change in {case}")
        if number == 3 and changed != [(15, 32294, -32768)]:
            raise RuntimeError(f"Expected the isolated lowercase o peak, got {changed[:3]}")
        if number == 4 and changed:
            raise RuntimeError("Raised-pitch control changed")
        old_max, old_count = steps(a)
        new_max, new_count = steps(b)
        writer.writerow([*case, len(a), len(chunks), len(markers), negative, positive,
                         old_max, new_max, old_count, new_count])
        if new_count:
            raise RuntimeError(f"Large jump remains in {case}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", help="path to OmnivoxEloquenceHelper32.exe")
    parser.add_argument("original", help="absolute Windows path to OpenEVV 0.7 eci.dll")
    parser.add_argument("fixed", help="absolute Windows path to the locally fixed eci.dll")
    options = parser.parse_args()
    with helper(options.helper, options.original) as a, helper(options.helper, options.fixed) as b:
        run(a, b, sys.stdout)
