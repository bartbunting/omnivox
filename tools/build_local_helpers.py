#!/usr/bin/env python3
"""Build opt-in speech helpers for a private, separate configuration root."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from prepare_piper_inputs import (
    PreparationError, download, extract_archive, require, sha256_file, tree_digest,
)

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "local-helpers"
OUT = ROOT / "target/local-helpers"
WINDOWS = "x86_64-pc-windows-gnu"
ENGINES = ("klatter", "glottis", "keynote")
KEYNOTE_REVISION = "6c1ab44fb85969ba4eff3f3e706ecb84c2c0c1bc"
KEYNOTE_ARCHIVE = "1c9a29fcfe7476db79f0203db80fd7e1a2e35e23bdf6428169a69fa982179af3"
KEYNOTE_TREE = "7ddc30ae806c270500428b52c51433398bdbc4d3207c0d11041a3a508a253327"


def prepare_keynote(cache: Path) -> Path:
    """Keep the original speech tables in a verified, local build directory."""
    name = f"bestspeech-c89-{KEYNOTE_REVISION}"
    archive = cache / f"{name}.tar.gz"
    source = cache / name
    if not archive.exists():
        url = f"https://codeload.github.com/joshknnd1982/bestspeech-c89/tar.gz/{KEYNOTE_REVISION}"
        download(url, archive, KEYNOTE_ARCHIVE)
    require(sha256_file(archive) == KEYNOTE_ARCHIVE, "BeSTspeech archive checksum mismatch")
    if not source.exists():
        with tempfile.TemporaryDirectory(dir=cache) as directory:
            tree = extract_archive(archive, Path(directory), name, materialize_symlinks=False)
            require(tree_digest(tree / "src") == KEYNOTE_TREE, "BeSTspeech source checksum mismatch")
            (tree / "src").rename(source)
    require(tree_digest(source) == KEYNOTE_TREE, "cached BeSTspeech source checksum mismatch")
    return source


def native_path(path: Path, windows: bool) -> str:
    if windows and os.name != "nt":
        return subprocess.check_output(["wslpath", "-w", path], text=True).strip()
    return str(path)


def stage(directory: Path, engine: str, executable: Path, sources: dict[str, Path],
          windows: bool) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    program = directory / executable.name
    registration = {"schema": 1, "engine_id": engine, "program": native_path(program, windows)}
    manifests = directory / "helpers.d"
    manifests.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=directory) as temporary:
        work = Path(temporary)
        shutil.copy2(executable, work / program.name)
        if engine == "klatter":
            source = sources["klatter"]
            shutil.copyfile(source / "LICENSE.md", work / "KLATTER-LICENSE.md")
            shutil.copyfile(source / "data/cmudict/LICENSE.txt", work / "CMUDICT-LICENSE.txt")
        elif engine == "glottis":
            for name in ("LICENSE-APACHE", "LICENSE-MIT"):
                shutil.copyfile(sources["glottis"] / name, work / f"GLOTTIS-{name}")
            shutil.copyfile(sources["libm"] / "LICENSE.txt", work / "LIBM-LICENSE.txt")
        elif engine == "keynote":
            (work / "KEYNOTE-LOCAL-ONLY.txt").write_text(
                f"BeSTspeech C89 {KEYNOTE_REVISION}\n"
                "For local evaluation only. Redistribution of the original speech tables "
                "has not been cleared. Keep this executable out of release archives.\n",
                encoding="utf-8",
            )
        manifest = work / f"{engine}.json"
        manifest.write_text(json.dumps(registration, indent=2) + "\n", encoding="utf-8")
        # Publish a registration only after its executable and notices exist.
        for item in work.iterdir():
            if item != manifest:
                item.replace(directory / item.name)
        manifest.replace(manifests / manifest.name)
    print(f"Staged {engine} in {directory}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engines", nargs="+", choices=ENGINES)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--windows", action="store_true", help="build Windows x64 from WSL")
    mode.add_argument("--check", action="store_true", help="run native tests and Clippy")
    args = parser.parse_args()
    engines = list(dict.fromkeys(args.engines))
    host = subprocess.check_output(["rustc", "--print", "host-tuple"], cwd=ROOT, text=True).strip()
    target = WINDOWS if args.windows else host
    windows = "-windows-" in target
    if args.windows and os.name != "nt":
        require(shutil.which("wslpath"), "Windows registration needs wslpath in WSL")
    if "keynote" in engines:
        os.environ["OMNIVOX_KEYNOTE_SOURCE"] = str(prepare_keynote(OUT / "inputs"))
    manifest = ["--manifest-path", PROJECT / "Cargo.toml"]
    locked = [*manifest, "--locked", "--features", ",".join(engines)]
    build = [*locked, "--release", "--target-dir", OUT / "build"]
    if target != host:
        build.extend(["--target", target])
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--filter-platform", target, *locked], cwd=ROOT)
    sources = {p["name"]: Path(p["manifest_path"]).parent for p in json.loads(metadata)["packages"]}
    if args.check:
        subprocess.run(["cargo", "fmt", *manifest, "--", "--check"], cwd=ROOT, check=True)
        subprocess.run(["cargo", "test", *build], cwd=ROOT, check=True)
        subprocess.run(["cargo", "clippy", *build, "--all-targets", "--", "-D", "warnings"],
                       cwd=ROOT, check=True)
    result = subprocess.check_output(
        ["cargo", "build", *build, "--message-format=json-render-diagnostics"], cwd=ROOT)
    programs = {m["target"]["name"]: Path(m["executable"])
                for m in map(json.loads, result.splitlines()) if m.get("executable")}
    for engine in engines:
        name = f"omnivox-{engine}-helper"
        require(name in programs, f"Cargo did not build {name}")
        stage(OUT / target, engine, programs[name], sources, windows)


if __name__ == "__main__":
    try:
        main()
    except (OSError, PreparationError, subprocess.CalledProcessError) as error:
        sys.exit(f"Local helper build failed: {error}")
