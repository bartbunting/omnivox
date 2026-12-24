#!/usr/bin/env python3
"""Check the staged Clarus payload from a relocated Omnivox installation."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile

from build_local_helpers import WINDOWS, native_path
from bundled_helpers import verify_payload
from verify_release import clean_environment, read_wav, require, run


def verify(server: Path, working: Path, target: str | None = None) -> None:
    install = working / "Omnivox installation"
    install.mkdir()
    binary = Path(shutil.copy2(server, install))
    shutil.copytree(server.parent / "espeak-ng-data", install / "espeak-ng-data")
    config = working / "config"
    config.mkdir()
    environment = clean_environment()
    windows = server.suffix.lower() == ".exe"
    if target is None:
        from build_tgspeechbox import host_target
        target = WINDOWS if windows and (server.parent / "libstdc++-6.dll").is_file() else host_target()
    environment.update(OMNIVOX_VOICE_ROOT=native_path(working, windows))
    if windows:
        environment["WSLENV"] = environment.get("WSLENV", "") + ":OMNIVOX_VOICE_ROOT"
    if target == WINDOWS:
        # The WSL MinGW build needs the server's two runtime DLLs on relocation.
        for name in ("libstdc++-6.dll", "libgcc_s_seh-1.dll"):
            shutil.copy2(server.parent / name, install)

    def invoke(*args: str) -> str:
        return run([str(binary), "--audio-output", "null", "--config-dir",
                    native_path(config, windows), *args], working, environment)

    # No flat Cargo executable or build-tree data is available here.
    require("engine espeak," in invoke("--engine", "espeak", "--check"),
            "eSpeak failed without Clarus")
    payload = install / "clarus"
    shutil.copytree(server.parent / "clarus", payload)
    verify_payload(payload, "clarus", target)

    voices = invoke("--engine", "clarus", "--list-voices")
    require("Found 120 voices" in voices and "[ja-jp:adult-female-1]" in voices,
            "incomplete Clarus inventory")
    voice = "en-us:adult-male-1"
    check = invoke("--engine", "clarus", "--voice", voice, "--check")
    require(f"engine clarus, voice {voice}" in check, "wrong synthesiser or voice")
    def render(name, arguments, rate="0.5"):
        (config / "config.json").write_text(json.dumps({
            "schema": 4,
            "engine_overrides": {"clarus": {"arguments": arguments}},
        }), encoding="utf-8")
        output = working / f"{name}.wav"
        invoke("--engine", "clarus", "--rate", rate, "--dump-wav", voice, native_path(output, windows),
               "The water is better today. Tell him to put it away. Six fresh fish.")
        read_wav(output, canonical=True)
        return output.read_bytes()

    natural = render("natural", [])
    crisp = render("crisp", ["--clarity", "1"])
    full = render("full", ["--clarity", "2"])
    wide = render("wide", ["--wideband", "--preload", "en-US"])
    require(len({natural, crisp, full, wide}) == 4, "voice settings did not change speech")
    require(render("preload", ["--preload", "en-US"]) == natural,
            "preloading changed the default speech")
    for rate, level in [("0.5", "0"), ("0.8", "1"), ("1.0", "2")]:
        require(render(f"auto-{rate}", ["--clarity", "auto"], rate) ==
                render(f"manual-{rate}", ["--clarity", level], rate),
                f"wrong automatic clarity at {rate}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    with tempfile.TemporaryDirectory(prefix="omnivox clarus ") as directory:
        verify(parser.parse_args().server.resolve(), Path(directory))
    print("Clarus relocation, notices, voices, wideband, preload, clarity and independent eSpeak checks passed.")
