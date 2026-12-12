"""Check word positions or measure fresh speech after an interrupted engine call."""

import argparse
import csv
from pathlib import Path
import re
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools"))
from benchmark_server import (
    BENCHMARK_LOGICAL_VOICE_ID, MARKER_PREFIX, TRACKED_PREFIX, ServerSession,
    configure_exact_voice, decode_record, milliseconds,
)

WORDS = "café 42 files then read the next line and check 42 more"
OLD = "Read the full navigation message while the next keyboard command is waiting for a fresh response from the same voice"
FRESH = "Next line"


def send(session, identifier, text, actions=()):
    return session.send_timeline(dict(
        protocol_version=3, dispatch_id=identifier, generation=identifier,
        delivery_policy="ordered", actions=actions,
        spans=[dict(id=1, text=text, logical_voice_id=BENCHMARK_LOGICAL_VOICE_ID)],
    ))


def word_positions(session, voice):
    source = WORDS.encode()
    targets = [(m.start(), len(m.group())) for m in re.finditer(rb"\S+", source)]
    actions = [dict(id=str(offset), type="semantic_event", lifecycle_anchor="run",
                    position=dict(position="text_offset", span_id=1, utf8_offset=offset,
                                  affinity="before")) for offset, _ in targets]
    send(session, 1, WORDS, actions)
    cursor = 0
    start = 0
    utterance = None
    word = None
    reached = []
    resolutions = {}
    deadline = time.monotonic() + session.timeout
    while True:
        _, line = session.receive_line(deadline)
        if line.startswith(TRACKED_PREFIX):
            if line.split()[1:] != ["1", "completed"]:
                raise RuntimeError(line)
            break
        if not line.startswith(MARKER_PREFIX):
            continue
        event = decode_record(line[len(MARKER_PREFIX):])
        kind = event["type"]
        if kind == "utterance_started":
            chunk = event["text"].encode()
            start = source.index(chunk, cursor)
            if source[cursor:start].strip() or event["actual_voice"] != voice:
                raise RuntimeError(f"Unexpected source at byte {cursor}")
            cursor = start + len(chunk)
            utterance = event["utterance_id"]
            word = None
        elif kind == "marker_reached" and event["marker"]["kind"] == "word":
            if event["utterance_id"] != utterance:
                raise RuntimeError("Word marker outside the current utterance")
            marker = event["marker"]
            word = (start + marker["text_start"], marker["text_length"])
        elif kind == "timeline_action_resolved":
            resolutions[event["action_id"]] = event["resolution"]
        elif kind == "semantic_event_reached":
            if event["utterance_id"] != utterance or word is None or str(word[0]) != event["action_id"]:
                raise RuntimeError(f"Action {event['action_id']} reached at {word}")
            reached.append(word)
    if reached != targets or cursor != len(source) or resolutions != {
        str(offset): "word_boundary" for offset, _ in targets
    }:
        raise RuntimeError(f"Unexpected positions {reached} or resolutions {resolutions}")
    print(f"Verified {len(targets)} original UTF-8 word spans at offsets {[i for i, _ in reached]}")


def interrupt(session, voice, trials):
    send(session, 1, FRESH)
    warm = session.wait_for_dispatches({1})[1]
    if warm["status"] != "completed" or warm["actual_voice"] != voice:
        raise RuntimeError(f"Warm-up failed: {warm}")

    writer = csv.writer(sys.stdout)
    writer.writerow(["trial", "old_submit_to_stop_ms", "stop_to_cancel_ms",
                     "fresh_submit_to_source_ms", "fresh_submit_to_terminal_ms",
                     "cancellation_timed_out", "helper_restarted"])
    for trial in range(1, trials + 1):
        old, fresh = 2 * trial, 2 * trial + 1
        session.stderr_lines.clear()
        sent = send(session, old, OLD)
        request = f"request_identifier=Some({old})"
        stage = 'lifecycle_stage="synthesis_started"'
        deadline = time.monotonic() + session.timeout
        while not any(request in line and stage in line for line in session.stderr_lines):
            if time.monotonic() >= deadline:
                raise RuntimeError(f"No engine start for request {old}")
            time.sleep(0.001)
        time.sleep(0.100)
        if any(request in line and 'lifecycle_stage="synthesis_completed"' in line
               for line in session.stderr_lines):
            raise RuntimeError("Old synthesis completed before Stop")
        stopped = session.send_line("s")
        submitted = send(session, fresh, FRESH)
        results = session.wait_for_dispatches({old, fresh})
        previous, replacement = results[old], results[fresh]
        if (previous["status"] != "cancelled" or previous["source_at_ns"] is not None
                or replacement["status"] != "completed" or replacement["actual_voice"] != voice):
            raise RuntimeError(f"Unexpected interruption results {results}")
        engine = voice["engine_id"]
        engine_log = [line for line in session.stderr_lines if f'engine_id="{engine}"' in line]
        writer.writerow([trial, milliseconds(stopped, sent),
                         milliseconds(previous["terminal_at_ns"], stopped),
                         milliseconds(replacement["source_at_ns"], submitted),
                         milliseconds(replacement["terminal_at_ns"], submitted),
                         any("TTS helper did not finish cancellation" in line for line in engine_log),
                         any("Restarting invalidated TTS helper" in line for line in engine_log)])
        sys.stdout.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server")
    parser.add_argument("engine")
    parser.add_argument("voice")
    parser.add_argument("--markers", action="store_true")
    parser.add_argument("--trials", type=int, default=2)
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("use at least one trial")
    session = ServerSession([args.server, "--engine", args.engine, "--audio-output", "null"],
                            args.engine, 60)
    try:
        capabilities, _ = session.negotiate(1)
        configure_exact_voice(session, capabilities, args.engine, args.voice, 2)
        voice = {"engine_id": args.engine, "voice_id": args.voice}
        if args.markers:
            word_positions(session, voice)
        else:
            interrupt(session, voice, args.trials)
    finally:
        session.close()


if __name__ == "__main__":
    main()
