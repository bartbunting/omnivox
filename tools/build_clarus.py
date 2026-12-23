#!/usr/bin/env python3
"""Build the pinned Clarus static library and stage its isolated Omnivox helper."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from prepare_piper_inputs import (
    PreparationError, download, extract_archive, require, sha256_file, tree_digest,
)

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target/clarus-inputs"
LOCK = ROOT / "omnivox-clarus-helper/source-inputs.json"
HELPER = "omnivox-clarus-helper"


def triple(target: str) -> str:
    arch, _, system = target.partition("-")
    os_name = {
        "apple-darwin": "macos", "unknown-linux-gnu": "linux",
        "pc-windows-msvc": "windows", "pc-windows-gnu": "windows",
    }.get(system)
    require(arch in ("aarch64", "x86_64") and os_name, f"unsupported Clarus target {target}")
    return f"{arch}-{os_name}"


def inputs(lock: dict, host: str, check: bool) -> tuple[Path, Path]:
    revision = lock["revision"]
    version = lock["zig"]
    machine = triple(host)
    tool = f"zig-{machine}-{version}"
    extension = ".zip" if machine.endswith("windows") else ".tar.xz"
    archives = [
        (f"clarus-{revision}", ".tar.gz", lock["sha256"],
         f"https://codeload.github.com/Mudb0y/clarus/tar.gz/{revision}"),
        (tool, extension, lock["zig_sha256"][machine],
         f"https://ziglang.org/download/{version}/{tool}{extension}"),
    ]
    for name, suffix, digest, url in archives:
        archive = CACHE / (name + suffix)
        if not archive.exists() and not check:
            print(f"Downloading {name}", file=sys.stderr)
            download(url, archive, digest)
        require(archive.is_file() and sha256_file(archive) == digest,
                f"missing or incorrect Clarus build input: {archive}")
        directory = CACHE / name
        stamp = CACHE / (name + ".sha256")
        if not directory.exists() and not check:
            with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
                tree = extract_archive(archive, Path(tmp), name, materialize_symlinks=False)
                if name == tool:
                    stamp.write_text(tree_digest(tree), encoding="ascii")
                tree.rename(directory)
        expected = stamp.read_text(encoding="ascii") if name == tool else lock["source_tree_sha256"]
        require(directory.is_dir() and tree_digest(directory) == expected,
                f"modified or missing native inputs: {directory}")
    return CACHE / f"clarus-{revision}", CACHE / tool / ("zig.exe" if os.name == "nt" else "zig")


def prepare(source: Path, zig: Path, target: str) -> Path:
    prefix = CACHE / target
    stamp = CACHE / (target + ".prepared")
    # Keep repeated builds offline and avoid regenerating all the language packs.
    # Match the recipe as well as the verified inputs and the installed files.
    key = f"{sha256_file(LOCK)} {sha256_file(Path(__file__))} {target}"
    if prefix.is_dir() and stamp.is_file():
        if stamp.read_text(encoding="ascii") == f"{key} {tree_digest(prefix)}":
            return prefix
    # Ask upstream for only the installed static archive and public header.
    # Keep the locked source pristine, including Zig's build script.
    original = (source / "build.zig").read_text(encoding="utf-8")
    hook = "b.installArtifact(static);"
    require(original.count(hook) == 1, "review the new Clarus static library build")
    build = original.replace(hook, '''b.step("omnivox", "Install the static library")
        .dependOn(&b.addInstallArtifact(static, .{}).step);''')
    if target.endswith("-windows-gnu"):
        # The MinGW 12 build faults in clarus_scratch_mark on the first
        # render with Zig's native TLS. Use the GNU runtime's per-thread
        # storage for the scratch pointer, including on synthesis threads.
        windows_flag = 'flags.append(arena, "-DWIN32_LEAN_AND_MEAN") catch @panic("OOM");'
        require(build.count(windows_flag) == 1, "review the Clarus Windows compiler flags")
        build = build.replace(windows_flag, windows_flag + '\n' +
                              'flags.append(arena, "-femulated-tls") catch @panic("OOM");')
    dest = triple(target)
    if target.endswith(("-gnu", "-msvc")):
        dest += "-" + target.rsplit("-", 1)[1]
    env = dict(os.environ, ZIG_GLOBAL_CACHE_DIR=str(CACHE / "global"),
               ZIG_LOCAL_CACHE_DIR=str(CACHE / "local"))
    print(f"Compiling Clarus for {target}", file=sys.stderr)
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        project = Path(tmp) / "project"
        shutil.copytree(source, project)
        (project / "build.zig").write_text(build, encoding="utf-8")
        subprocess.run([
            str(zig), "build", "omnivox", "-Doptimize=ReleaseSmall", f"-Dtarget={dest}",
            "-Dcpu=baseline", "--prefix", str(prefix), "-j" + str(min(os.cpu_count() or 2, 8)),
        ], cwd=project, env=env, check=True)
    shutil.copyfile(LOCK, prefix / LOCK.name)
    stamp.write_text(f"{key} {tree_digest(prefix)}", encoding="ascii")
    return prefix


def stage(executable: Path, source: Path, target: str) -> None:
    directory = executable.parent / "clarus"
    with tempfile.TemporaryDirectory(dir=directory.parent) as scratch:
        temp = Path(scratch) / "clarus"
        temp.mkdir()
        shutil.copy2(executable, temp)
        shutil.copy2(LOCK, temp)
        shutil.copy2(ROOT / "LICENSE", temp / "OMNIVOX-LICENSE")
        for name in ("LICENSE", "NOTICE"):
            shutil.copy2(source / name, temp)
        shutil.copytree(source / "notices", temp / "notices")
        provenance = {"target": target, "source": json.loads(LOCK.read_text()),
                      "executable_sha256": sha256_file(executable)}
        (temp / "SOURCE-PROVENANCE.json").write_text(
            json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
        old = Path(scratch) / "previous"
        if directory.exists():
            directory.rename(old)
        try:
            temp.rename(directory)
        except OSError:
            if old.exists():
                old.rename(directory)
            raise
    print(f"Staged {directory}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true")
    parser.add_argument("--target")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prepare", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    rust = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True)
    host = next(line.split()[1] for line in rust.splitlines() if line.startswith("host: "))
    target = args.target or os.environ.get("CARGO_BUILD_TARGET") or host
    triple(target)
    lock = json.loads(LOCK.read_text(encoding="utf-8"))
    source, zig = inputs(lock, host, args.check)
    if args.check:
        return
    prepare(source, zig, target)
    if args.prepare:
        return
    command = ["cargo", "build", "--locked", "--package", HELPER, "--message-format=json-render-diagnostics"]
    if args.release:
        command.append("--release")
    if args.target:
        command += ["--target", target]
    output = subprocess.check_output(command, cwd=ROOT, text=True, encoding="utf-8")
    executables = [Path(msg["executable"]) for msg in map(json.loads, output.splitlines())
                   if msg.get("executable") and msg["target"]["name"] == HELPER]
    require(len(executables) == 1, "expected one Clarus helper executable from Cargo")
    stage(executables[0], source, target)


if __name__ == "__main__":
    try:
        main()
    except (OSError, PreparationError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Clarus build failed: {exc}")
