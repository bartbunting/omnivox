"""Compare the Linux Kitten helper before and after each interruption."""

import argparse
import contextlib
import csv
import io
import os
from pathlib import Path
import sys

from probe import ServerSession, configure_exact_voice, interrupt


def helper_identity(server_pid):
    process = Path("/proc") / str(server_pid)
    children = set()
    for entry in (process / "task").glob("*/children"):
        children.update(entry.read_text().split())
    helpers = []
    for pid in children:
        child = Path("/proc") / pid
        args = (child / "cmdline").read_bytes().split(b"\0")
        if any(Path(os.fsdecode(arg)).name == "helper.py" for arg in args):
            # The fields after the parenthesized process name start at field 3.
            fields = (child / "stat").read_text().rsplit(")", 1)[1].split()
            helpers.append((pid, fields[19]))  # Field 22 is the process start time.
    if len(helpers) != 1:
        raise RuntimeError(f"Expected one Kitten child, found {len(helpers)}")
    return helpers[0]


class ProcessCheck(ServerSession):
    def wait_for_dispatches(self, identifiers):
        results = super().wait_for_dispatches(identifiers)
        current = helper_identity(self.process.pid)
        if identifiers == {1}:  # The probe's warm-up.
            self.same_process = []
        else:
            self.same_process.append(current == self.previous)
        self.previous = current
        return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server")
    args = parser.parse_args()
    voice = {"engine_id": "kitten", "voice_id": "expr-voice-2-m"}
    session = ProcessCheck([args.server, "--engine", "kitten", "--audio-output", "null"], "kitten", 60)
    try:
        capabilities, _ = session.negotiate(1)
        configure_exact_voice(session, capabilities, "kitten", voice["voice_id"], 2)
        timing = io.StringIO()
        with contextlib.redirect_stdout(timing):
            interrupt(session, voice, 2)
        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(["trial", "same_process", "logged_restart"])
        for row, same in zip(csv.DictReader(io.StringIO(timing.getvalue())), session.same_process, strict=True):
            restart = row["helper_restarted"] == "True"
            if same == restart:
                raise RuntimeError("Process identity and server restart log disagree")
            writer.writerow([row["trial"], same, restart])
    finally:
        session.close()


if __name__ == "__main__":
    main()
