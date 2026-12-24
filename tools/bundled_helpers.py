"""Pinned contents of the four self-contained speech helper directories."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
import stat

from prepare_piper_inputs import PreparationError, require, sha256_file, tree_digest

ENGLISH = ("klatter", "glottis", "keynote")
ENGINES = ("clarus", *ENGLISH)
KEYNOTE_REVISION = "6c1ab44fb85969ba4eff3f3e706ecb84c2c0c1bc"
KEYNOTE_ARCHIVE = "1c9a29fcfe7476db79f0203db80fd7e1a2e35e23bdf6428169a69fa982179af3"
KEYNOTE_TREE = "7ddc30ae806c270500428b52c51433398bdbc4d3207c0d11041a3a508a253327"
SOURCES = {
    "keynote": {
        "repository": "https://github.com/joshknnd1982/bestspeech-c89",
        "revision": KEYNOTE_REVISION, "sha256": KEYNOTE_ARCHIVE, "source_tree_sha256": KEYNOTE_TREE,
    },
    "klatter": {
        "repository": "https://github.com/SaqibS/klatter",
        "revision": "7142b0b67af46c13b3b922f39f1a12362db47337",
    },
    "glottis": {
        "repository": "https://github.com/rommix0/glottis-tts",
        "revision": "5ff823f8615c7968413ceb4efe1eda949fcefa62",
        "libm": "0.2.16",
        "libm_sha256": "b6d2cec3eae94f9f509c767b45932f1ada8350c4bdb85af2fcab4a3c14807981",
    },
}

# Independent of the archive's own claims. Also available in the minimal
# Debian verification container, where only the tools directory is mounted.
OMNIVOX_LICENSE = "d79dc1eb5603de5b6491168cf89e15e95eda9d17d4ccbae68cee36356cb1eb23"
CLARUS_NOTICES = "455ccbaed07980d727d2ca20800347bee2030685027d037d0cb332695cb81d6f"
NOTICES = {
    "clarus": {
        "source-inputs.json": "bac4a7fc27bf0c159f0177908e93067ff58064a50c7ac99b01a005e4ae411341",
        "LICENSE": "28d2706cfdecb1962dd35f3e0884bb5ad9720ab0cbb4e0434fa79392ca615ebc",
        "NOTICE": "1d2d2d5dfac6b809cb99f50a80c86c4163baf77ba6efc4e0fdea20ede9df2b3b",
    },
    "klatter": {
        "KLATTER-LICENSE.md": "c0b38ad4d5073b485eb46a2cdf8a21e340ffef5abf9276f58d434a5c06cbe7bb",
        "CMUDICT-LICENSE.txt": "bd4ce8e44170a5f9f481310ca85c51de3c4f851a65e679b40e603b143bd3542a",
    },
    "glottis": {
        "GLOTTIS-LICENSE-APACHE": "7883e958c6921c9b28730e9710bc71a68e85cfc0953dcd84c1f8216b707c752a",
        "GLOTTIS-LICENSE-MIT": "90e0454db9012f5514986361d862d582fbe293cc811d9792a4b13ec8dd11aa24",
        "LIBM-LICENSE.txt": "3823dda7cf046602f4b4e77ec8e227863dc4736037cc85bb33d9f19febe16bb7",
    },
    "keynote": {
        "KEYNOTE-NOTICE.txt": "ae086fa6277be8db60ed19b2d504de0defc17d2ab7612d9b51504a847cf98228",
    },
}


def release_target(platform: str, arch: str) -> str:
    require(arch in ("x86_64", "aarch64"), "unknown helper architecture")
    system = {"linux": "unknown-linux-gnu", "macos": "apple-darwin",
              "windows": "pc-windows-msvc"}[platform]
    return f"{arch}-{system}"


def verify_payload(directory: Path, engine: str, target: str) -> Path:
    """Check installed contents without a network, compiler or source cache."""
    windows = "-windows-" in target
    program = directory / (f"omnivox-{engine}-helper" + (".exe" if windows else ""))
    notices = {**NOTICES[engine], "OMNIVOX-LICENSE": OMNIVOX_LICENSE}
    expected = {program.name, "SOURCE-PROVENANCE.json", *notices}
    if engine == "clarus":
        expected.add("notices")
    require(directory.is_dir() and not directory.is_symlink(), f"missing {engine} directory")
    require({p.name for p in directory.iterdir()} == expected, f"unexpected {engine} contents")
    for path in directory.rglob("*"):
        require(not path.is_symlink() and (path.is_dir() or path.is_file()),
                f"invalid {engine} entry: {path.name}")
    require(program.is_file() and program.stat().st_size > 0, f"missing {engine} executable")
    require(windows or program.stat().st_mode & stat.S_IXUSR, f"{engine} is not executable")
    for name, digest in notices.items():
        # Windows source checkouts may use CRLF for tracked text.
        path = directory / name
        require(path.is_file() and path.stat().st_size < 1024 * 1024 and
                hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest,
                f"incorrect {engine}/{name}")
    if engine == "clarus":
        require(tree_digest(directory / "notices") == CLARUS_NOTICES, "incorrect Clarus data notices")
        source = json.loads((directory / "source-inputs.json").read_bytes())
    else:
        source = SOURCES[engine]
    provenance = directory / "SOURCE-PROVENANCE.json"
    require(provenance.is_file() and provenance.stat().st_size < 65536,
            f"invalid {engine} provenance file")
    try:
        actual = json.loads(provenance.read_bytes())
    except ValueError as error:
        raise PreparationError(f"invalid {engine} provenance JSON") from error
    require(actual == {"target": target, "source": source, "executable_sha256": sha256_file(program)},
            f"incorrect {engine} source, target or executable digest")
    return program
