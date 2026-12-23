"""Compare fresh WSL launches with the OpenEVV manifest absent and present."""

import argparse
import csv
import os
import sys

from compare import LINE, ms, require, send
from benchmark_server import BENCHMARK_LOGICAL_VOICE_ID, ServerSession, configure_exact_voice


def launch(launcher, config, registered):
    os.environ["OMNIVOX_CONFIG_DIR"] = config
    session = ServerSession([launcher, "--audio-output", "null", "--rate", "0.5"], None, 30)
    try:
        capabilities, ready = session.negotiate(1)
        inventory, observed = session.request_control(
            dict(protocol_version=1, request_id=2, type="inventory")
        )
        engines = {e["id"]: e["availability"]["status"] for e in inventory["engines"]}
        require(engines.get("eloquence") == "available", engines)
        if registered:
            require(engines.get("openevv") == "available", engines)
        else:
            require("openevv" not in engines, engines)
        configure_exact_voice(session, capabilities, "eloquence", "v1", 3)
        send(session, BENCHMARK_LOGICAL_VOICE_ID, 1, LINE)
        result = session.wait_for_dispatches({1})[1]
        require(result["status"] == "completed"
                and result["actual_voice"] == dict(engine_id="eloquence", voice_id="v1"), result)
        return [ms(t, session.started_at_ns) for t in (ready, observed, result["source_at_ns"])]
    finally:
        session.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("launcher")
    parser.add_argument("empty", help="empty Windows configuration directory")
    parser.add_argument("registered", help="Windows directory with only the OpenEVV registration")
    args = parser.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["pair", "openevv", "ready_ms", "inventory_ms", "eloquence_source_ms"])
    for pair in range(21):
        for registered in ((False, True) if pair % 2 else (True, False)):
            config = args.registered if registered else args.empty
            writer.writerow([pair, int(registered), *launch(args.launcher, config, registered)])


if __name__ == "__main__":
    main()
