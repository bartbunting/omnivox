#!/usr/bin/env python3
"""Build the English helpers for a relocatable bundle or a private configuration."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

from bundled_helpers import (
    ENGLISH as ENGINES, KEYNOTE_ARCHIVE, KEYNOTE_REVISION, KEYNOTE_TREE, SOURCES, verify_payload,
)
from prepare_piper_inputs import (
    PreparationError, download, extract_archive, require, sha256_file, tree_digest,
)

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "local-helpers"
OUT = ROOT / "target/local-helpers"
WINDOWS = "x86_64-pc-windows-gnu"


def prepare_keynote(cache: Path) -> Path:
    """The source distribution supplies only the verified src/ tree, without DLLs."""
    name = f"bestspeech-c89-{KEYNOTE_REVISION}"
    archive = cache / f"{name}.tar.gz"
    source = cache / name
    if not source.exists() and not archive.exists():
        url = f"https://codeload.github.com/joshknnd1982/bestspeech-c89/tar.gz/{KEYNOTE_REVISION}"
        download(url, archive, KEYNOTE_ARCHIVE)
    if archive.exists():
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


def copy_notices(work: Path, engine: str, sources: dict[str, Path]) -> None:
    if engine == "klatter":
        source = sources["klatter"]
        shutil.copyfile(source / "LICENSE.md", work / "KLATTER-LICENSE.md")
        shutil.copyfile(source / "data/cmudict/LICENSE.txt", work / "CMUDICT-LICENSE.txt")
    elif engine == "glottis":
        for name in ("LICENSE-APACHE", "LICENSE-MIT"):
            shutil.copyfile(sources["glottis"] / name, work / f"GLOTTIS-{name}")
        shutil.copyfile(sources["libm"] / "LICENSE.txt", work / "LIBM-LICENSE.txt")
    elif engine == "keynote":
        shutil.copyfile(PROJECT / "KEYNOTE-NOTICE.txt", work / "KEYNOTE-NOTICE.txt")


def stage_bundle(engine: str, executable: Path, sources: dict[str, Path], target: str) -> None:
    directory = executable.parent / engine
    with tempfile.TemporaryDirectory(dir=directory.parent) as temporary:
        work = Path(temporary) / engine
        work.mkdir()
        shutil.copy2(executable, work)
        copy_notices(work, engine, sources)
        shutil.copyfile(ROOT / "LICENSE", work / "OMNIVOX-LICENSE")
        provenance = {"source": SOURCES[engine], "target": target,
                      "executable_sha256": sha256_file(executable)}
        (work / "SOURCE-PROVENANCE.json").write_text(
            json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
        verify_payload(work, engine, target)
        previous = Path(temporary) / "previous"
        if directory.exists():
            directory.rename(previous)
        try:
            work.rename(directory)
        except OSError:
            if previous.exists():
                previous.rename(directory)
            raise
    print(f"Staged {directory}")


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
        copy_notices(work, engine, sources)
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
    parser.add_argument("--bundle", action="store_true", help="stage beside the main server")
    parser.add_argument("--debug", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--windows", action="store_true", help="build Windows x64 from WSL")
    mode.add_argument("--target")
    parser.add_argument("--check", action="store_true", help="run native tests and Clippy")
    args = parser.parse_args()
    engines = list(dict.fromkeys(args.engines))
    host = subprocess.check_output(["rustc", "--print", "host-tuple"], cwd=ROOT, text=True).strip()
    target = WINDOWS if args.windows else args.target or os.environ.get("CARGO_BUILD_TARGET") or host
    windows = "-windows-" in target
    if args.check and target != host:
        parser.error("tests must run on the native host")
    if windows and not args.bundle and os.name != "nt":
        require(shutil.which("wslpath"), "Windows registration needs wslpath in WSL")
    if "keynote" in engines:
        os.environ["OMNIVOX_KEYNOTE_SOURCE"] = str(prepare_keynote(OUT / "inputs"))
    manifest = ["--manifest-path", PROJECT / "Cargo.toml"]
    locked = [*manifest, "--locked", "--features", ",".join(engines)]
    build = list(locked)
    if not args.debug:
        build.append("--release")
    if args.bundle:
        root_metadata = subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"], cwd=ROOT)
        build.extend(["--target-dir", json.loads(root_metadata)["target_directory"]])
    else:
        build.extend(["--target-dir", OUT / "build"])
    if args.target or target != host:
        build.extend(["--target", target])
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--filter-platform", target, *locked], cwd=ROOT)
    packages = {p["name"]: p for p in json.loads(metadata)["packages"]}
    sources = {name: Path(p["manifest_path"]).parent for name, p in packages.items()}
    for engine in set(engines) & {"klatter", "glottis"}:
        revision = SOURCES[engine]["revision"]
        expected = f"git+{SOURCES[engine]['repository']}?rev={revision}#{revision}"
        require(packages[engine]["source"] == expected, f"unexpected {engine} revision")
    if "glottis" in engines:
        lock = tomllib.loads((PROJECT / "Cargo.lock").read_text(encoding="utf-8"))
        libm = SOURCES["glottis"]
        require(packages["libm"]["version"] == libm["libm"] and any(
            p["name"] == "libm" and p.get("checksum") == libm["libm_sha256"]
            for p in lock["package"]), "unexpected libm input")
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
        if args.bundle:
            stage_bundle(engine, programs[name], sources, target)
        else:
            stage(OUT / target, engine, programs[name], sources, windows)


if __name__ == "__main__":
    try:
        main()
    except (OSError, PreparationError, subprocess.CalledProcessError) as error:
        sys.exit(f"English helper build failed: {error}")
