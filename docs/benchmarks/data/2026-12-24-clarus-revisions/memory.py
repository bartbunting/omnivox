"""Compare PSS of two live Linux Clarus helpers after matching utterances.
Run in the Omnivox root with arguments PINNED_HELPER and NEW_HELPER.
Snapshots record memory after synthesis. Peaks during synthesis are excluded.
"""

import argparse
import base64
import csv
import hashlib
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools"))
import stress_helper as protocol
from compare import CASES


def call(session, seq, kind, **kw):
    session.send(protocol.request(seq, kind, **kw))
    return session.receive(seq)


def snapshot(session):
    stats = Path(f"/proc/{session.process.pid}/smaps_rollup").read_text()
    memory = {
        raw.split(":")[0]: int(raw.split()[1]) for raw in stats.splitlines()[1:] if ":" in raw
    }
    return (
        memory["Pss"],
        memory["Private_Clean"] + memory["Private_Dirty"],
        memory["Rss"],
        memory["Swap"],
    )


def sample(session, seq, locale, text):
    voice = locale + ":adult-male-1"
    result = call(
        session,
        seq,
        "synthesize",
        text=text,
        anchors=[],
        settings={"voice_id": voice, "rate": 0.5, "pitch": 1.0, "volume": 1.0},
    )
    assert result["type"] == "synthesis_started" and result["actual_voice_id"] == voice
    data = bytearray()
    while True:
        msg = session.receive(seq)
        if msg["type"] == "audio_chunk":
            data.extend(base64.b64decode(msg["chunk"]["data_base64"], validate=True))
        elif msg["type"] == "synthesis_completed":
            assert len(data) == msg["frame_count"] * 2 and any(data)
            return hashlib.sha256(data).hexdigest()
        else:
            assert msg["type"] == "markers", msg["type"]


def measure(pair, label, command, writer):
    sessions = []
    try:
        for _ in range(2):
            s = protocol.HelperSession([command])
            sessions.append(s)
            hello = call(s, 1, "hello", supported_protocol_versions=[5])
            assert hello["selected_protocol_version"] == 5
            descriptor = call(s, 2, "describe")["descriptor"]
            assert len(descriptor["voices"]) == 120
        steps = [
            ("ready", None, ""),
            *[c for c in CASES if c[0] == "first_line" or c[0].startswith("switch_")],
        ]
        for seq, (_, locale, text) in enumerate(steps, 2):
            digest = "-"
            if locale:
                results = [sample(s, seq, locale, text) for s in sessions]
                assert len(set(results)) == 1
                digest = results[0]
            mem = [snapshot(s) for s in sessions]
            totals = [sum(col) for col in zip(*mem)]
            assert totals[3] == 0
            writer.writerow([pair, label, seq, locale or "ready", *totals, digest])
    finally:
        for s in sessions:
            s.stop()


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
            "step",
            "state",
            "combined_PSS_KiB",
            "private_KiB",
            "sum_RSS_KiB",
            "swap_KiB",
            "pcm_sha256",
        ]
    )
    builds = [("current", options.pinned), ("candidate", options.candidate)]
    for pair in range(1, 7):
        for label, command in builds if pair % 2 else builds[::-1]:
            measure(pair, label, command, writer)
