#!/usr/bin/env python3
"""Regression checks for Debian release identity and publication safeguards."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import package_deb as package
from test_deb_install import check_release_identity
from verify_release import VerificationError


class ReleaseTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.environment = patch.dict(os.environ, {}, clear=True)
        self.environment.start()
        self.addCleanup(self.environment.stop)

    def test_accepts_clean_matching_tag_without_changing_git(self) -> None:
        with patch.object(package, "output", side_effect=["", "abc", "abc"]) as git:
            package.require_release_tree("1.8.0")
        self.assertEqual(git.call_args_list[1].args,
                         ("git", "rev-parse", "refs/tags/v1.8.0^{commit}"))

    def test_accepts_clean_matching_prerelease_tag(self) -> None:
        with patch.object(package, "output", side_effect=["", "abc", "abc"]) as git:
            package.require_release_tree("1.19.0-pre.1")
        self.assertEqual(git.call_args_list[1].args,
                         ("git", "rev-parse", "refs/tags/v1.19.0-pre.1^{commit}"))

    def test_rejects_tracked_and_untracked_changes_before_tag_lookup(self) -> None:
        for status in (" M Cargo.toml", "?? new-source.rs"):
            with self.subTest(status=status), patch.object(package, "output", return_value=status) as git:
                with self.assertRaisesRegex(RuntimeError, "clean source tree"):
                    package.require_release_tree("1.8.0")
                self.assertEqual(git.call_count, 1)

    def test_rejects_wrong_commit(self) -> None:
        with patch.object(package, "output", side_effect=["", "old", "new"]):
            with self.assertRaisesRegex(RuntimeError, "HEAD at v1.8.0"):
                package.require_release_tree("1.8.0")

    def test_missing_tag_is_fatal(self) -> None:
        with patch.object(package, "output", side_effect=["", subprocess.CalledProcessError(128, "git")]):
            with self.assertRaises(subprocess.CalledProcessError):
                package.require_release_tree("1.8.0")

    def test_rejects_wrong_ci_ref(self) -> None:
        for ref in ("refs/heads/main", "refs/tags/v1.7.1"):
            with self.subTest(ref=ref), patch.dict(os.environ, {"GITHUB_REF": ref}):
                with patch.object(package, "output", side_effect=["", "abc", "abc"]):
                    with self.assertRaisesRegex(RuntimeError, "CI ref"):
                        package.require_release_tree("1.8.0")

    def test_accepts_matching_ci_ref(self) -> None:
        with patch.dict(os.environ, {"GITHUB_REF": "refs/tags/v1.8.0"}):
            with patch.object(package, "output", side_effect=["", "abc", "abc"]):
                package.require_release_tree("1.8.0")

    def test_rejects_unsupported_prerelease_version(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "MAJOR"):
            package.require_release_tree("1.8.0-rc1")


class PackageIdentityTests(unittest.TestCase):
    def setUp(self) -> None:
        self.source = {"commit": "a" * 40, "source_sha256": "b" * 64}
        self.release = {
            "commit": "a" * 40, "package_version": "1.8.0-1",
            "distribution": "tagged release candidate",
            "corresponding_source": "omnivox-1.8.0-piper-source.tar.gz",
        }

    def test_release_version_uses_exact_asset_contract(self) -> None:
        self.assertEqual(package.debian_version("1.8.0", self.source, True, None), "1.8.0-1")
        with self.assertRaisesRegex(RuntimeError, "revision 1"):
            package.debian_version("1.8.0", self.source, True, "0local1")

    def test_prerelease_identity_and_debian_order(self) -> None:
        version = "1.19.0-pre.1"
        deb_version = package.debian_version(version, self.source, True, None)
        self.assertEqual(deb_version, "1.19.0~pre.1-1")
        info = {**self.release, "package_version": deb_version,
                "corresponding_source": f"omnivox-{version}-piper-source.tar.gz"}
        check_release_identity(info, version, version, "a" * 40)
        subprocess.run(["dpkg", "--compare-versions", deb_version, "lt", "1.19.0-1"], check=True)
        subprocess.run(["dpkg", "--compare-versions", deb_version, "lt", "1.19.0~pre.2-1"], check=True)

    def test_github_safe_filename_preserves_debian_package_version(self) -> None:
        version = "1.19.0-pre.2"
        deb_version = package.debian_version(version, self.source, True, None)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary) / "root"
            control = root / "DEBIAN/control"
            control.parent.mkdir(parents=True)
            control.parent.chmod(0o755)
            control.write_text(
                f"Package: omnivox\nVersion: {deb_version}\nArchitecture: amd64\n"
                "Maintainer: Omnivox test <test@example.invalid>\n"
                "Description: prerelease filename regression fixture\n"
            )
            archive = Path(temporary) / package.parse_version(version).deb_asset
            built = subprocess.run(["dpkg-deb", "--build", "--root-owner-group", str(root),
                                    str(archive)], capture_output=True, text=True)
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            actual = subprocess.check_output(
                ["dpkg-deb", "--field", str(archive), "Version"], text=True,
            ).strip()
            self.assertEqual(archive.name, "omnivox_1.19.0-pre.2-1_amd64.deb")
            self.assertEqual(actual, "1.19.0~pre.2-1")
            subprocess.run(["dpkg", "--compare-versions", actual, "lt", "1.19.0-1"], check=True)

    def test_development_version_retains_source_identity(self) -> None:
        with patch.object(package, "output", return_value="2026-09-06"):
            version = package.debian_version("1.8.0", self.source, False, None)
        self.assertEqual(version, "1.8.0+git20260906.aaaaaaa.bbbbbbbbbbbb-0local1")

    def test_revision_cannot_inject_control_fields(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "invalid Debian revision"):
            package.debian_version("1.8.0", self.source, False, "1\nDepends: evil")

    def test_downloaded_release_identity_matches_binary_and_tag(self) -> None:
        check_release_identity(self.release, "1.8.0", "1.8.0", "a" * 40)

    def test_bundled_helpers_require_the_matching_source_archive(self) -> None:
        for version in ("1.20.0-pre.1", "1.20.0"):
            source = f"omnivox-{version}-tgspeechbox-source.tar.gz"
            info = {**self.release,
                    "package_version": f"{package.parse_version(version).debian_version}-1",
                    "corresponding_source": f"omnivox-{version}-piper-source.tar.gz"}
            check_release_identity({**info, "tgspeechbox_corresponding_source": source},
                                   version, version, self.source["commit"])
            for invalid in (info, {**info, "tgspeechbox_corresponding_source":
                                   "omnivox-1.19.2-tgspeechbox-source.tar.gz"}):
                with self.subTest(version=version, info=invalid), self.assertRaisesRegex(
                        VerificationError, "bundled helper source"):
                    check_release_identity(invalid, version, version, self.source["commit"])

    def test_downloaded_release_rejects_wrong_binary(self) -> None:
        with self.assertRaisesRegex(VerificationError, "binary"):
            check_release_identity(self.release, "1.7.1", "1.8.0", "a" * 40)

    def test_downloaded_release_rejects_wrong_metadata(self) -> None:
        for field, value in (
            ("commit", "c" * 40),
            ("package_version", "1.8.0+gitabcdef0-0local1"),
            ("distribution", "local development candidate; not a published release"),
            ("corresponding_source", "omnivox-1.7.1-piper-source.tar.gz"),
        ):
            with self.subTest(field=field), self.assertRaises(VerificationError):
                check_release_identity({**self.release, field: value}, "1.8.0", "1.8.0", "a" * 40)


if __name__ == "__main__":
    unittest.main()
