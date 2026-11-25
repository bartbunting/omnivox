#!/usr/bin/env python3
"""Check staged repository files for private workstation and credential data."""
# Copyright (C) 2026 Emacsvox contributors
# SPDX-License-Identifier: GPL-2.0-or-later

import base64
import bz2
import gzip
import hashlib
import io
import lzma
import os
import re
import subprocess
import sys
import tarfile
import zipfile
import zlib


HOME = re.compile(
    rb"(?<![\w./\\-])(?:file://)?(?:/home/|/Users/|/mnt/[a-z]/Users/|[a-z]:[\\/]+Users[\\/]+)"
    rb"([a-z0-9_][\w.-]*)", re.I)
WSL_HOME = re.compile(rb"\\{2,}wsl(?:\.localhost|\$)\\+[^\\/\s]+\\+home\\+([\w.-]+)", re.I)
PORTABLE_USERS = {b"example", b"user", b"username", b"name"}
RULES = {
    "signed token": re.compile(rb"\beyJ[\w-]+\.eyJ[\w-]+\.[\w-]{12,}"),
    "listener token": re.compile(rb"[?&](?:amp;)?(?:partnertok|tdtok|sabc|access_token)=[\w%+/-]+", re.I),
    "Windows account identifier": re.compile(rb"\bS-1-5-21-(?!0-0-0-)\d+-\d+-\d+\b", re.I),
    "private key": re.compile(rb"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----"),
    "private VPN hostname": re.compile(rb"[\w-]\.ts\.net\b", re.I),
}

# These source tests exercise literal home directories. Each exception applies
# to a single test file and a synthetic account there.
FIXTURE_ACCOUNTS = {
    "omnivox-tts/src/engine_configuration/tests.rs": {b"u"},
    "tools/test_deb_install.py": {b"omnivox-test"},
    "tools/test_redact_diagnostics.py": {b"alice"},
    "tools/test_wsl_audio.py": {b"voices"},
}

# Synthetic silence, input chirps and verified onset-probe outputs. Match the
# bytes so a recording copied over a fixture must be reviewed again.
PUBLIC_SIGNAL_HASHES = {
    "43861ec49ffccdb53654a51cf6e919976f00b0182329aa492feb7b4521510178",  # chirp-22050-1.buffered.wav
    "b9ddc9f9e29d24dae990e299b64b1d35bb4cc7bced9bff0235cdbdcba018cf82",  # chirp-22050-1.progressive.wav
    "84b240e3f1ec8afbe489522c49bfa9ae0860ea7adf896badd50baa96e8f41535",  # zero.wav
    "ca4b9fe9030102d7f9c0c06ca3033446ca7bc856d30c991a37bef172205daf1c",  # chirp-16000-1.pcm
    "f0e2e52e1642d1c1ab9206411e8a1400d2077023fea52b2ad8cd0ec6722b4c43",  # chirp-22050-1-lead.pcm
    "69fd8628d1812e255e3b03b5f2f7f723a842eaf994d2772cd0c70b7f6d825560",  # chirp-22050-1.pcm
    "4d6134e41f80ee7a5f21ac07ea724b1eadd1ebf4fe1330c13e97e89f1b80db15",  # chirp-44100-1.pcm
    "72f597c7dd18b1f98a0c9b03fb72bc2e308645f1d19a29b5c6054f628c8f163b",  # chirp-44100-2.pcm
    "47830bbd369eb9a16b7d328761c3cf66c1e592ed1db2da750fd6925d48356403",  # chirp-48000-1.pcm
}

# One budget per tracked archive, including nested uncompressed tar streams.
EXPANDED_LIMIT = 320 * 1024 * 1024
MEMBER_LIMIT = 5000
DEPTH_LIMIT = 4
COMPRESSIONS = (
    (b"\x1f\x8b", (b".gz", b".tgz"), gzip.open),
    (b"BZh", (b".bz2", b".tbz2"), bz2.open),
    (b"\xfd7zXZ\x00", (b".xz", b".txz"), lzma.open),
)


def text_findings(path, data):
    """Yield line numbers and rule names. Never return the matched data."""
    allowed = PORTABLE_USERS | FIXTURE_ACCOUNTS.get(path, set())
    for number, line in enumerate(data.split(b"\n"), 1):
        if any(match[1].lower() not in allowed for pattern in (HOME, WSL_HOME)
               for match in pattern.finditer(line)):
            yield number, "personal home directory"
        for label, pattern in RULES.items():
            if pattern.search(line):
                yield number, label


# Apply capture rules to evidence, where these are recorded values rather
# than protocol declarations or examples in the implementation.
SPEECH = re.compile(
    rb'(?i)(?:\b(?:synthesis_text|speech_text|request_text)\s*=|'
    rb'"(?:text|ssml|speech_text|synthesis_text|transcript)"\s*:\s*"'
    rb'(?!\[redacted\]")[^"]|^\s*(?:q|l|say)\s+\{[^}])')
ENCODED_JSON = re.compile(rb"(?<![A-Za-z0-9+/])(?:eyJ|ewog|W3si)[A-Za-z0-9+/=]{14,}")


def capture_findings(data, depth=0):
    if SPEECH.search(data):
        yield "recorded speech content"
    for match in ENCODED_JSON.finditer(data):
        try:
            payload = base64.b64decode(match[0], validate=True)
        except ValueError:
            continue
        if not payload.lstrip().startswith((b"{", b"[")):
            continue
        if depth == DEPTH_LIMIT:
            yield "encoded capture exceeds privacy scan limits"
        else:
            for _, label in text_findings("", payload):
                yield label
            yield from capture_findings(payload, depth + 1)


def gzip_metadata(data):
    """Read optional names and comments that disappear during decompression."""
    if len(data) < 10:
        raise ValueError("short gzip header")
    flags = data[3]
    pos = 10
    if flags & 4:
        if len(data) < pos + 2:
            raise ValueError("short gzip extra length")
        size = int.from_bytes(data[pos:pos + 2], "little")
        pos += 2
        yield data[pos:pos + size]
        pos += size
    for mask in (8, 16):
        if flags & mask:
            end = data.index(0, pos)
            yield data[pos:end]
            pos = end + 1


def inspect_blob(path, data, *, symlink=False):
    """Inspect text and common archives in memory, without following member links."""
    remaining = EXPANDED_LIMIT
    members = 0

    def read_member(stream, size=None):
        nonlocal remaining
        if size is not None and size > remaining:
            raise ValueError("expansion limit")
        content = stream.read(remaining + 1 if size is None else size)
        remaining -= len(content)
        if remaining < 0 or (size is not None and len(content) != size):
            raise ValueError("invalid expanded size")
        return content

    def scan(content, name, location, depth):
        nonlocal members
        if depth > DEPTH_LIMIT:
            raise ValueError("nesting limit")
        if depth:
            for _, label in text_findings("", name):
                yield location, label
        lower_name = name.lower()
        evidence = path.startswith("docs/benchmarks/data/")
        if evidence and lower_name.endswith(
            (b".wav", b".pcm", b".f32", b".ogg", b".mp3", b".exe", b".dll", b".so", b".elc")
        ):
            if hashlib.sha256(content).hexdigest() not in PUBLIC_SIGNAL_HASHES:
                yield location, "unreviewed audio or compiled capture"
        for magic, suffixes, opener in COMPRESSIONS:
            if content.startswith(magic) or lower_name.endswith(suffixes):
                inner_name = lower_name.rpartition(b".")[0]
                if lower_name.endswith((b".tgz", b".tbz2", b".txz")):
                    inner_name += b".tar"
                if content.startswith(b"\x1f\x8b"):
                    for field in gzip_metadata(content):
                        for _, label in text_findings("", field):
                            yield location, label
                with opener(io.BytesIO(content), "rb") as stream:
                    yield from scan(read_member(stream), inner_name, location, depth + 1)
                return
        if content.startswith((b"PK\x03\x04", b"PK\x05\x06")) or lower_name.endswith(b".zip"):
            with zipfile.ZipFile(io.BytesIO(content)) as archive:
                for _, label in text_findings("", archive.comment):
                    yield location, label
                for member in archive.infolist():
                    members += 1
                    if members > MEMBER_LIMIT:
                        raise ValueError("member limit")
                    for _, label in text_findings("", member.comment):
                        yield f"{location} member {members}", label
                    with archive.open(member) as stream:
                        yield from scan(read_member(stream, member.file_size),
                                        os.fsencode(member.filename),
                                        f"{location} member {members}", depth + 1)
        elif content[257:262] == b"ustar" or name.lower().endswith(b".tar"):
            with tarfile.open(fileobj=io.BytesIO(content), mode="r:") as archive:
                for member in archive:
                    members += 1
                    if members > MEMBER_LIMIT:
                        raise ValueError("member limit")
                    item = f"{location} member {members}"
                    member_name = os.fsencode(member.name)
                    if evidence and any(owner not in ("", "root", "example") for owner in
                                        (member.uname, member.gname)):
                        yield item, "archive account name"
                    for value in member.pax_headers.values():
                        for _, label in text_findings("", os.fsencode(value)):
                            yield item, label
                    if member.isfile():
                        with archive.extractfile(member) as stream:
                            yield from scan(read_member(stream, member.size), member_name,
                                            item, depth + 1)
                    else:
                        for _, label in text_findings("", member_name + b"\n" + os.fsencode(member.linkname)):
                            yield item, label
        else:
            if content.startswith((b"\xff\xfe", b"\xfe\xff")):
                content = content.decode("utf-16").encode()
            elif b"\0" in content[:8192]:
                return
            if evidence and lower_name.endswith(
                (b".log", b".stderr", b".stdout", b".json", b".jsonl", b".eld")
            ):
                for number, line in enumerate(content.splitlines(), 1):
                    for label in capture_findings(line):
                        yield f"{location}:{number}", label
            for number, label in text_findings("" if depth else path, content):
                yield f"{location}:{number}", label

    if symlink:
        for number, label in text_findings(path, data):
            yield f":{number}", label
        return
    try:
        yield from scan(data, os.fsencode(path), "", 0)
    except (ValueError, EOFError, OSError, RuntimeError, tarfile.TarError,
            zipfile.BadZipFile, lzma.LZMAError, zlib.error):
        yield "", "archive unreadable or exceeds privacy scan limits"


def main():
    root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"]).rstrip(b"\n")
    entries = subprocess.check_output(["git", "ls-files", "--stage", "-z"], cwd=root)
    checked = findings = 0
    with subprocess.Popen(["git", "cat-file", "--batch"], cwd=root, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as objects:
        try:
            for entry in entries.split(b"\0"):
                if not entry:
                    continue
                metadata, raw_path = entry.split(b"\t", 1)
                mode, oid, stage = metadata.split()
                if stage != b"0":
                    print("Resolve the conflicted Git index before running the privacy check.")
                    return 1
                if mode == b"160000":  # The submodule's files belong to its own repository.
                    continue
                path = os.fsdecode(raw_path)
                name_findings = list(text_findings("", raw_path))
                display = "[redacted filename]" if name_findings else ascii(path)
                objects.stdin.write(oid + b"\n")
                objects.stdin.flush()
                actual, kind, size = objects.stdout.readline().split()
                if actual != oid or kind != b"blob":
                    raise ValueError("unexpected Git object")
                data = objects.stdout.read(int(size))
                if len(data) != int(size) or objects.stdout.read(1) != b"\n":
                    raise ValueError("incomplete Git object")
                for _, label in name_findings:
                    print(f"{display}: {label}")
                    findings += 1
                for location, label in inspect_blob(path, data, symlink=mode == b"120000"):
                    print(f"{display}{location}: {label}")
                    findings += 1
                checked += 1
        finally:
            objects.stdin.close()
    if objects.returncode:
        return 1
    print(f"Privacy check: {checked} staged files, {findings} findings.")
    return int(bool(findings))


if __name__ == "__main__":
    sys.exit(main())
