# Debian packages

## Availability

Beginning with Omnivox 1.8.0, releases include an amd64 `.deb` package and its
checksum for Ubuntu 24.04 and 26.04. Omnivox 1.7.1 and earlier have no `.deb`
asset. Remote workstation speech remains preview, including when installed
from a package.

## Release packages

Download the amd64 package and `sha256sums.txt` from the same
[Omnivox release](https://github.com/bartbunting/omnivox/releases). In the
download directory, replace `VERSION` with the version shown in the asset
name. This checks the specific package before installing it:

```sh
package=omnivox_VERSION-1_amd64.deb
grep -F "  $package" sha256sums.txt | sha256sum --check && sudo apt install "./$package"
```

Run `omnivox --version` and `omnivox --check` as your usual desktop user.
You should hear a tone and speech. To upgrade, repeat the installation with
the newer package. To uninstall, run `sudo apt remove omnivox`. Your personal
configuration stays in place. Installation leaves speech startup to the client.

The release build runs on Ubuntu 24.04. Before publication, clean 24.04 and
26.04 containers install the downloaded draft package, check its checksum,
installed files, version and source commit, and exercise synthesis, upgrades
and removal.

The release also includes `omnivox-VERSION-piper-source.tar.gz`. Despite its
historical name, this archive contains the complete tagged Omnivox source tree,
all locked Cargo dependency sources, and the matching eSpeak NG and Sonic
sources used by the core server, as well as Piper's inputs. The package's
`BUILD-INFO.json` identifies this corresponding-source archive. Its existing
source verification gate remains required before publishing the release.
The [licensing policy](../LICENSING.md) describes the component boundaries.

`make package-deb-release` (or `python3 tools/package_deb.py --release`) builds
the release candidate locally. It requires a clean source tree at the exact
`vVERSION` tag, a matching stable or numbered prerelease workspace version, and Debian revision
`1`. For example, a `-pre.6` release has `~pre.6` in the internal Debian
version so a stable release sorts after its prereleases. In CI,
`GITHUB_REF` must also name that tag. It never creates a tag or uploads anything.
Normal branch and pull-request CI builds exercise development packaging and
both Ubuntu installation checks without producing release-labelled packages.

## Development packages

Run `make package-deb` on native Ubuntu amd64 to build a development `.deb`
under `target/debian/`, together with its SHA-256 checksum. The target runs
the normal locked `make build` first and packages only the core release payload.
It requires the normal Rust/native build prerequisites, Python 3.11 or newer,
`dpkg-dev`, and `binutils`. Rust remains pinned by `rust-toolchain.toml`.

The package version includes the workspace version, Git commit, source-content
hash (including uncommitted files), and a local Debian revision. It does not
claim that development changes shipped in the published workspace version.
`BUILD-INFO.json` records source identity and the build operating system.
The checksum covers the finished `.deb`. For the same source, build environment,
and payload, packaging uses stable timestamps and root ownership.

To install a local development build, use its actual filename from
`target/debian/` in place of `PACKAGE.deb`:

```sh
sudo apt install ./target/debian/PACKAGE.deb
omnivox --version
omnivox --engine espeak --list-voices
```

The executable and its RHVoice, TGSpeechBox, Clarus, Keynote Gold, Klatter
and Glottis TTS helpers live under `/usr/lib/omnivox`, with
`/usr/bin/omnivox` as the command. Matching eSpeak data lives under
`/usr/share/omnivox`; relative links preserve the existing adjacent-data
discovery contract. Notices and build identity are under
`/usr/share/doc/omnivox`, and the optional Emacspeak adapter source is under
`/usr/share/emacs/site-lisp/omnivox` (it is not loaded automatically).

TGSpeechBox includes its helper, profiles, language packs and phonemizer data.
[Clarus](../engines/clarus.md) includes all 15 language packs. Try the
[three English engines](../engines/local-helpers.md) without extra downloads.
The package includes no RHVoice runtime or voices, Flite, RuTTS, Piper,
proprietary runtime, or downloaded voice model. Other optional engines
retain their existing separately installed companion boundaries.

Library dependencies are computed from all three executables with `dpkg-shlibdeps`.
Build on the oldest Ubuntu release you intend to support and test installation
and synthesis on every claimed release. A package built on Ubuntu 26.04 must
not be assumed compatible with 24.04. This initial target supports amd64 only;
it is not Debian archive or PPA source packaging.

For an intentional packaging revision, use
`python3 tools/package_deb.py --revision 0local2`. This reruns the build as well.

Verify a built package using Docker:

```sh
python3 tools/test_deb_install.py target/debian/PACKAGE.deb
```

The verifier checks the checksum, payload boundaries, ownership and permissions,
then installs into a disposable `ubuntu:26.04` container. It exercises voice
discovery and non-silent WAV synthesis as an unprivileged user, checks installed
file hashes, reinstalls, upgrades using a container-only packaging fixture, and
purges the package while preserving a sample user configuration file. It mounts
only the candidate and verification tools, so no development runtime data can
mask a missing package payload. It does not install anything on the host.
It enables installation of Omnivox's documentation and notices, which minimal
Ubuntu container images otherwise exclude through their dpkg configuration.
`--image ubuntu:24.04` selects an older compatibility test when appropriate.
These headless checks do not verify playback through a physical audio device.

The default `make package-deb` remains a local development build, even from a
tagged checkout. Run `make deb-package-test release-asset-test` to check the
release guards, expected identity checks, and exact publication asset set.
Release publication continues through the guarded tag workflow and its normal
release review; neither packaging target performs publication.
