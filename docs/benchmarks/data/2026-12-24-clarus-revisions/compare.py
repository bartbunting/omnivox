"""Compare two Clarus builds with the same helper protocol and synthetic text.
Run from the Omnivox root with python3 compare.py BASELINE CANDIDATE > trials.tsv.
Input to first PCM and completion are helper IPC times on the host, in milliseconds.
"""

import argparse
import base64
import csv
import hashlib
import json
import sys
import time
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools"))
from benchmark_server import ServerSession
from stress_helper import SUPPORTED_PROTOCOL_VERSIONS, request

CASES = [
    ("first_line", "en-us", "The quick brown fox checks interactive speech latency."),
    ("key", "en-us", "o"),
    ("line", "en-us", "The quick brown fox checks interactive speech latency."),
    (
        "paragraph",
        "en-us",
        "Read this message until the next navigation command interrupts the current line. " * 6,
    ),
    ("switch_ja", "ja-jp", "今日は良い天気です。ここは東京です。"),
    ("switch_zh", "zh-cn", "今天天气很好。我们一起去公园。"),
    ("switch_en", "en-us", "The quick brown fox checks interactive speech latency."),
]


def measure(path, label, iteration, rate, out):
    session = ServerSession([path], None, 10)

    def send(n, kind, **fields):
        return session.send_line(json.dumps(request(n, kind, **fields), separators=(",", ":")))

    def receive(n):
        timing, raw = session.receive_line(time.monotonic() + session.timeout)
        result = json.loads(raw)
        assert result["request_id"] == n and result["type"] != "error", result["type"]
        return timing, result

    try:
        send(1, "hello", supported_protocol_versions=list(SUPPORTED_PROTOCOL_VERSIONS))
        hello = receive(1)[1]
        assert hello["selected_protocol_version"] == 5
        send(2, "describe")
        ready, desc = receive(2)
        assert desc["descriptor"]["id"] == "clarus" and len(desc["descriptor"]["voices"]) == 120
        for number, (kind, locale, text) in enumerate(CASES, 3):
            voice = locale + ":adult-male-1"
            sent = send(
                number,
                "synthesize",
                text=text,
                anchors=[],
                settings={"voice_id": voice, "rate": rate, "pitch": 1.0, "volume": 1.0},
            )
            _, started = receive(number)
            assert started["type"] == "synthesis_started" and started["actual_voice_id"] == voice
            assert started["format"]["sample_rate"] == 11025 and started["format"]["channels"] == 1
            first = None
            data = bytearray()
            while True:
                at, reply = receive(number)
                if reply["type"] == "audio_chunk":
                    pcm = base64.b64decode(reply["chunk"]["data_base64"], validate=True)
                    assert pcm
                    first = first or at
                    data.extend(pcm)
                elif reply["type"] == "synthesis_completed":
                    assert first and len(data) == 2 * reply["frame_count"] and any(data)
                    out.writerow(
                        [
                            iteration,
                            label,
                            rate,
                            kind,
                            round((ready - session.started_at_ns) / 1e6, 4),
                            round((first - sent) / 1e6, 4),
                            round((at - sent) / 1e6, 4),
                            round((first - session.started_at_ns) / 1e6, 4)
                            if kind == "first_line"
                            else "",
                            reply["frame_count"],
                            hashlib.sha256(data).hexdigest(),
                        ]
                    )
                    break
                else:
                    assert reply["type"] == "markers", reply["type"]
        send(11, "shutdown")
        done = receive(11)[1]
        assert done["type"] == "shutting_down"
        status = session.process.wait(timeout=6)
        assert status == 0
    finally:
        session.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pinned")
    parser.add_argument("candidate")
    options = parser.parse_args()
    if not __debug__:
        parser.error("Run without -O so the protocol checks are active")
    writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    writer.writerow(
        [
            "pair",
            "build",
            "rate",
            "case",
            "ready_ms",
            "first_ms",
            "total_ms",
            "launch_first_ms",
            "frames",
            "pcm_sha256",
        ]
    )
    programs = (("current", options.pinned), ("candidate", options.candidate))
    # Pair zero warms the file cache. Keep all trials for auditing.
    for pair in range(31):
        for rate in [0.5, 1.0] if (pair // 2) % 2 else [1.0, 0.5]:
            for label, path in programs if pair % 2 else programs[::-1]:
                measure(path, label, pair, rate, writer)
