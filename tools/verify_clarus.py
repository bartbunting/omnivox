#!/usr/bin/env python3
"""Check the staged Clarus payload from a relocated Omnivox installation."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile

from build_clarus import CACHE, HELPER, LOCK, sha256_file, tree_digest
from verify_release import clean_environment, read_wav, require, run


def verify(server: Path, working: Path) -> None:
    install = working / "Omnivox development"
    install.mkdir()
    binary = Path(shutil.copy2(server, install))
    shutil.copytree(server.parent / "espeak-ng-data", install / "espeak-ng-data")
    config = working / "config"
    config.mkdir()
    environment = clean_environment()
    environment.update(OMNIVOX_CONFIG_DIR=str(config), OMNIVOX_AUDIO_OUTPUT="null")

    def invoke(*args: str) -> str:
        return run([str(binary), *args], working, environment)

    # No flat Cargo executable or build-tree data is available here.
    require("engine espeak," in invoke("--engine", "espeak", "--check"),
            "eSpeak failed without Clarus")
    payload = install / "clarus"
    shutil.copytree(server.parent / "clarus", payload)
    executable = payload / (HELPER + server.suffix)
    provenance = json.loads((payload / "SOURCE-PROVENANCE.json").read_text(encoding="utf-8"))
    lock = json.loads(LOCK.read_text(encoding="utf-8"))
    require(provenance["source"] == lock and (payload / LOCK.name).read_bytes() == LOCK.read_bytes(),
            "wrong Clarus source provenance")
    require(provenance["executable_sha256"] == sha256_file(executable), "wrong helper digest")
    upstream = CACHE / f"clarus-{lock['revision']}"
    for name in ("LICENSE", "NOTICE"):
        require((payload / name).read_bytes() == (upstream / name).read_bytes(), f"wrong {name}")
    require(tree_digest(payload / "notices") == tree_digest(upstream / "notices"),
            "incomplete Clarus data notices")

    voices = invoke("--engine", "clarus", "--list-voices")
    require("Found 120 voices" in voices and "[ja-jp:adult-female-1]" in voices,
            "incomplete Clarus inventory")
    voice = "en-us:adult-male-1"
    check = invoke("--engine", "clarus", "--voice", voice, "--check")
    require(f"engine clarus, voice {voice}" in check, "wrong synthesiser or voice")
    outputs = []
    for clarity in (0, 1, 2):
        if clarity:
            (config / "config.json").write_text(json.dumps({
                "schema": 4,
                "engine_overrides": {"clarus": {"arguments": ["--clarity", str(clarity)]}},
            }), encoding="utf-8")
        output = working / f"clarity-{clarity}.wav"
        invoke("--engine", "clarus", "--dump-wav", voice, str(output),
               "The water is better today. Tell him to put it away.")
        read_wav(output, canonical=True)
        outputs.append(output.read_bytes())
    require(len(set(outputs)) == 3, "clarity settings did not produce distinct speech")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    with tempfile.TemporaryDirectory(prefix="omnivox clarus ") as directory:
        verify(parser.parse_args().server.resolve(), Path(directory))
    print("Clarus relocation, notices, voices, clarity and independent eSpeak checks passed.")
