# Release and Deployment Guide

## Published artifacts

Choose the generic archive for your operating system and processor. On
Ubuntu 24.04 or 26.04 amd64, you can install the Debian package instead.
The release includes a checksum manifest for both kinds of download.
[Archive installation](#installing-an-archive) ·
[Debian package installation and corresponding source](../docs/guides/debian-packages.md#release-packages)

| Platform | Target | Archive |
|---|---|---|
| Linux x64 | `x86_64-unknown-linux-gnu` | `omnivox-VERSION-linux-x64.tar.gz` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `omnivox-VERSION-macos-arm64.tar.gz` |
| macOS Intel | `x86_64-apple-darwin` | `omnivox-VERSION-macos-x64.tar.gz` |
| Windows x64 | `x86_64-pc-windows-msvc` | `omnivox-VERSION-windows-x64.zip` |
| Windows ARM64 | `aarch64-pc-windows-msvc` | `omnivox-VERSION-windows-arm64.zip` |

Each archive contains the main binary, portable RHVoice helper, TGSpeechBox,
Clarus, Keynote Gold, Klatter, Glottis TTS,
`omnivox-voices.el`, the matching generated `espeak-ng-data`, `LICENSE`,
`LICENSING.md`, and `third-party-licenses`. It does not contain the RHVoice
runtime or voice data. Beginning with v1.7.1, both Windows archives additionally
contain the 32-bit Eloquence and DECtalk bridge helpers, their GPL notice, and
exact corresponding source, but no proprietary runtime or data. A successful
current tag workflow also publishes these
optional Piper assets:

| Platform | Companion archive |
|---|---|
| Linux x64 | `omnivox-VERSION-piper-linux-x64.tar.gz` |
| macOS Apple Silicon | `omnivox-VERSION-piper-macos-arm64.tar.gz` |
| macOS Intel | `omnivox-VERSION-piper-macos-x64.tar.gz` |
| Windows x64 | `omnivox-VERSION-piper-windows-x64.zip` |
| All four | `omnivox-VERSION-piper-source.tar.gz` |

The same workflow publishes these SLT-only Flite companions:

| Platform | Companion archive |
|---|---|
| Linux x64 | `omnivox-VERSION-flite-linux-x64.tar.gz` |
| Linux ARM64 | `omnivox-VERSION-flite-linux-arm64.tar.gz` |
| macOS Apple Silicon | `omnivox-VERSION-flite-macos-arm64.tar.gz` |
| macOS Intel | `omnivox-VERSION-flite-macos-x64.tar.gz` |
| Windows x64 | `omnivox-VERSION-flite-windows-x64.zip` |
| Windows ARM64 | `omnivox-VERSION-flite-windows-arm64.zip` |
| All six | `omnivox-VERSION-flite-source.tar.gz` |

It also publishes these self-contained RuTTS companions with built-in male and
female Russian voices:

| Platform | Companion archive |
|---|---|
| Linux x64 | `omnivox-VERSION-rutts-linux-x64.tar.gz` |
| Linux ARM64 | `omnivox-VERSION-rutts-linux-arm64.tar.gz` |
| macOS Apple Silicon | `omnivox-VERSION-rutts-macos-arm64.tar.gz` |
| macOS Intel | `omnivox-VERSION-rutts-macos-x64.tar.gz` |
| Windows x64 | `omnivox-VERSION-rutts-windows-x64.zip` |
| Windows ARM64 | `omnivox-VERSION-rutts-windows-arm64.zip` |
| All six | `omnivox-VERSION-rutts-source.tar.gz` |

TGSpeechBox is bundled in every generic archive and Debian package. Matching
standalone companions remain available:

| Platform | Companion archive |
|---|---|
| Linux x64 / ARM64 | `omnivox-VERSION-tgspeechbox-linux-ARCH.tar.gz` |
| macOS x64 / ARM64 | `omnivox-VERSION-tgspeechbox-macos-ARCH.tar.gz` |
| Windows x64 / ARM64 | `omnivox-VERSION-tgspeechbox-windows-ARCH.zip` |
| Source and build inputs | `omnivox-VERSION-tgspeechbox-source.tar.gz` |

Releases also publish one `sha256sums.txt` covering every generic, companion,
and source archive. The workflow does **not** publish Linux ARM64 or Windows
ARM64 Piper companions, voice models, RuLex, proprietary runtimes, or
proprietary dictionaries and voices.

Published release `v1.4.1` predates the root `LICENSE` and `LICENSING.md`
archive entries. The verifier accepts that one historical layout; all later
archives must contain both files.

The Linux x64 archive is built and tested on Ubuntu 24.04 and requires
compatible glibc, libstdc++, libgcc, and ALSA runtime libraries. Compatibility
with older distributions is not claimed. Linux ARM64 may build from source, but
the project does not currently claim CI or runtime support for that target.

## Workflow triggers

- A push or pull request to `main` runs formatting, builds, and tests.
- A tag matching `v*` runs the same gates, uploads a draft GitHub release,
  verifies the downloaded archives on their native runners, and publishes only
  after every required job succeeds.
- A manual dispatch against `main` runs the ordinary CI gates; a dispatch
  against a `v*` tag runs the complete release path.
- A manual dispatch against `main` with `draft_version` set resumes verification
  of an existing draft and publishes it only after all native verifiers pass.
- An ordinary push to `main` does not create a timestamped release.

The release version and archive prefix come from the tag name with its leading
`v` removed for filenames. For example, tag `v1.5.0` produces archives prefixed
`omnivox-1.5.0-`.

## Release completion checklist

A stable release is complete only after its Homebrew formula is also updated.
After the publication job succeeds:

- [ ] Confirm the GitHub release is public and all native release gates passed.
- [ ] Follow [Updating the tap after a release](#updating-the-tap-after-a-release)
  for the exact published version, verifying both Mac archives before opening
  the formula pull request.
- [ ] Wait for successful Apple Silicon and Intel Homebrew checks on the final
  pull-request commit, then merge the formula update.
- [ ] Fetch the tap's merged `main` in a clean checkout and run
  `python3 tools/update_formula.py VERSION --check` with that same version.
  This verifies the published formula and both downloads without editing files.
- [ ] Record the tap pull request, merged commit, and native check links in the
  release verification report. Include the Homebrew result in the release handoff.

If the tap update is blocked, report the GitHub release as published and the
Homebrew update as pending. Do not report the whole release as complete. The
publication job writes this outstanding step to its Actions summary; it does
not update another repository automatically. Audible Emacs use and a real
upgrade from the previous upstream version remain separate acceptance checks.

## Prereleases

[ADR 0021](../docs/adr/0021-prerelease-distribution.md) defines the opt-in testing
channel. Use `vMAJOR.MINOR.PATCH-pre.N`, for example `v1.19.0-pre.2`, with the
same version in Cargo and the changelog. The full asset set, source verification
and native gates still apply. GitHub drafts and published releases are marked
prerelease and excluded from Latest; resuming a draft preserves that identity.
Tags and published assets must not be replaced: corrections use the next number.
Debian translates `-pre.N` to `~pre.N` in the package's internal Version field so
the stable release sorts later. Filenames retain SemVer because GitHub normalizes
`~` during upload; for example, `omnivox_1.19.0-pre.2-1_amd64.deb` contains Debian
version `1.19.0~pre.2-1`. Binary and source-archive versions also remain SemVer.

After GitHub publication, use the separate Homebrew updater path:

```sh
python3 tools/update_formula.py 1.19.0-pre.2 --prerelease
python3 -m unittest discover -s tests -v
```

Review `Formula/omnivox-pre.rb`, wait for both native Mac checks on the final
pull-request commit, merge, and verify merged `main` with the exact version:

```sh
python3 tools/update_formula.py 1.19.0-pre.2 --prerelease --check
```

Record the release, tap commit, pull request and check links in the release
report. A pending tap update means Homebrew publication is still incomplete.
The stable formula remains on its published stable release. Once the prerelease
formula is published, testers explicitly install and select it:

```sh
brew tap bartbunting/omnivox
brew update
brew install bartbunting/omnivox/omnivox-pre
export OMNIVOX_PROGRAM="$(brew --prefix omnivox-pre)/bin/omnivox"
"$OMNIVOX_PROGRAM" --version
```

The formula is keg-only; do not force-link it over stable `omnivox`. Use the
explicit path in the testing Emacs session and restart that session after an
upgrade. `brew uninstall omnivox-pre` removes the candidate independently.
The [Mac device test guide](../docs/guides/macos-audio-devices.md) identifies the
paired client and physical listening checks; successful release CI does not
replace those checks.

## What CI validates

Windows ARM64 jobs explicitly use the `windows-11-vs2026-arm` runner image
for the main server, tests, Flite/RuTTS companions, and release verification.
Compiled caches are separated by runner image for those builds.

- Formatting on an Ubuntu runner.
- Release builds for Linux x64 and both listed macOS and Windows architectures.
- Tests and Clippy on Linux x64, macOS ARM64, macOS x64, Windows x64, and
  Windows ARM64.
- Presence of the project licensing files and packaged eSpeak data and notices
  on every artifact, plus packaged eSpeak voice discovery on every native build
  target.
- Buildable GPL source, IA32 PE architecture, protocol negotiation, clean
  missing-runtime diagnostics, responsiveness, and shutdown for the packaged
  Windows Eloquence and DECtalk bridge helpers on x64 and ARM64 runners.
- Native AVSpeechSynthesizer WAV synthesis during both macOS build jobs.
- External-helper registration, exact selection, shared settings and worker
  retirement through real processes on Linux x64 and both macOS architectures.
- Rejection of invalid numeric settings, oversized silences and invalid audio
  resources using each native server build; Unix also checks named pipes, and
  Linux checks a constrained-memory silence request.
- Tag-to-binary version agreement, release checksums, safe extraction, root
  payload layout, executable modes and architectures, and adjacent eSpeak data
  discovery from a relocated directory without path overrides.
- Exact release asset membership before draft upload, after draft creation,
  and immediately before publication: 31 documented archives, one amd64 `.deb`, plus one
  exhaustive checksum manifest, with stale cached versions rejected.
- Non-empty canonical WAV synthesis through eSpeak on Linux x64; through eSpeak
  and WinRT on Windows x64 and ARM64; and through eSpeak and
  AVSpeechSynthesizer on macOS ARM64 and x64.
- Native Flite companion builds, archives, relocation, repeated SLT synthesis,
  ACSS reporting, cancellation, and shutdown on Linux x64/ARM64, macOS
  Intel/Apple Silicon, and Windows x64/ARM64, plus the exact deterministic
  source artifact and offline source preparation.
- Native RuTTS companion builds, archives, relocation, repeated male/female
  synthesis, ACSS reporting, cancellation, and shutdown on Linux x64/ARM64,
  macOS Intel/Apple Silicon, and Windows x64/ARM64, plus the exact deterministic
  source artifact, RuLex-exclusion check, and offline source preparation.
- Native Piper companion staging, linkage, relocation, persistent synthesis,
  cancellation, exact missing/corrupt-model failure, independent eSpeak
  fallback usability, and exact draft-asset Piper synthesis on Linux x64,
  Windows x64, and macOS ARM64/x64.
- The exact deterministic Piper source/build-input artifact, including its Git
  tree, exhaustive manifest, locked native inputs, CI-model exclusion, and
  offline Cargo graph.
- Native six-target TGSpeechBox staging, inventory regeneration, voice controls,
  relocation, repeated synthesis, streaming, cancellation, and ACSS checks,
  plus exact routing and WAV synthesis through the matching generic archive.
- Relocated Clarus, Keynote Gold, Klatter and Glottis TTS in each generic
  archive and the Debian installation. Check provenance, inventory, native
  speech, rate, timing marks, interruption, replacement, recovery and eSpeak.
- The deterministic `omnivox-VERSION-tgspeechbox-source.tar.gz` artifact
  covers all five bundled engines. Verify the exact Omnivox tree, locked
  native inputs, vendored dependencies, exhaustive manifest, offline input
  preparation and both offline Cargo graphs.
- Locked dependency resolution with Rust 1.97.1, matching
  `rust-toolchain.toml`.

The publishing workflow does not exercise real Eloquence or DECtalk runtimes,
physical audible onset or audio-device playback, or Emacsvox's content-addressed
Windows staging contract. The separate manual Piper workflow remains available
for non-publishing engineering validation. Any failed generic, Flite, RuTTS,
Piper, TGSpeechBox, source, or draft-asset verification gate leaves the GitHub
release unpublished.

## macOS with Homebrew

For macOS on Apple Silicon or Intel, install [Homebrew](https://brew.sh) and
follow its shell setup instructions. Then install Omnivox:

```sh
brew install bartbunting/omnivox/omnivox
omnivox_program="$(brew --prefix omnivox)/bin/omnivox"
"$omnivox_program" --version
"$omnivox_program" --check
"$omnivox_program" --list-voices
```

Confirm that the check produces both a tone and spoken confirmation. The
[official tap](https://github.com/bartbunting/homebrew-omnivox) selects the
architecture-specific published archive and verifies its checksum. It keeps the
executable, matching eSpeak NG data, adapter, RHVoice bridge, and licence notices
together. Apple system speech and eSpeak need no optional companions or Rust
toolchain. This formula does not install Emacs, Emacsvox, or Emacspeak.

Use the stable path printed by `echo "$omnivox_program"` when configuring your
speech client. It follows Homebrew's current-version link through upgrades;
do not use a versioned `Cellar/omnivox/...` path. Emacs launched from Finder may
not inherit the shell's Homebrew PATH. If you previously installed Omnivox by
hand, check `command -v omnivox` and the client's configured executable to make
sure you select the Homebrew installation.

Emacsvox uses its bundled adapter and launcher. Follow its
[speech-server installation instructions](https://github.com/bartbunting/emacsvox/blob/master/docs/manual/chapters/speech-backends.org)
to record the stable path and run the isolated launch checks. Do not load the
upstream Emacspeak adapter into Emacsvox. For upstream Emacspeak, obtain the
adapter directory with `echo "$(brew --prefix omnivox)/libexec"` and use it as
the adapter's `load-path` in the [Emacspeak setup](../README.md#standalone-emacspeak-integration).
Also make the Homebrew executable available to that Emacs session.

Piper, Flite, RuTTS, and voice models remain separate downloads. The included
RHVoice bridge still needs a compatible user-installed runtime and voice data;
its presence does not establish macOS runtime support. Keep optional companions,
voices, and configuration outside Homebrew's Cellar, which may be cleaned during
upgrades. Use the explicit paths documented in the [engine guides](../docs/README.md).
Match companions to the core release and architecture.

To upgrade the Homebrew installation:

```sh
brew update
brew upgrade omnivox
```

After an upgrade, restart your speech server and repeat `--version` and `--check`
using the stable executable path. Existing speech processes keep the old
executable until restarted. Emacsvox users should restart their Emacsvox session
so both speech lanes use the new version.

To remove the Homebrew installation:

```sh
brew uninstall omnivox
```

Removing Omnivox leaves the client's saved executable selection in place;
select another server before using it again.

Homebrew installs the existing release binaries; it does not add Apple Developer
ID signing or notarization. The unsigned-binary guidance below still applies.
Native tap CI verifies installation, audit, eSpeak and Apple WAV synthesis,
reinstallation, a packaging-revision upgrade, and removal on both architectures.
Audible Emacs integration and upgrades between different upstream versions remain
separate acceptance checks.

### Updating the tap after a release

Once the stable Omnivox release has passed its gates and is publicly available,
update a checkout of `bartbunting/homebrew-omnivox`:

```sh
python3 tools/update_formula.py VERSION
git diff -- Formula/omnivox.rb
```

Run this from the tap repository, replacing `VERSION` with the published version.
The command requires Python 3.9 or newer and an authenticated GitHub CLI. It
verifies both Mac archives against the published checksum manifest before
updating their URLs and hashes, and rejects drafts, prereleases, downgrades,
and replacement archives under an unchanged version. Review and commit the
change, open a pull request, and merge after both native Mac checks pass.
Users then receive the new formula through `brew update`.

This is a required step in the [release completion checklist](#release-completion-checklist).
Publishing an Omnivox release
does not automatically update the tap; the updater does not tag or publish a
release. The [tap maintenance guide](https://github.com/bartbunting/homebrew-omnivox#maintaining-a-release)
contains the complete procedure.

## Installing an archive

Use an empty directory for the archive and checksum file. The archive extracts
its files directly into the current directory on Linux and macOS.

Download one archive and `sha256sums.txt` from the same GitHub release. Verify
the archive before extracting it. Replace `VERSION` in these examples with the
release version.

On Linux:

```sh
archive=omnivox-VERSION-linux-x64.tar.gz
grep -F "  $archive" sha256sums.txt | sha256sum --check && tar -xzf "$archive"
```

On macOS, select the archive matching Apple Silicon or Intel:

```sh
archive=omnivox-VERSION-macos-arm64.tar.gz # or ...-macos-x64.tar.gz
grep -F "  $archive" sha256sums.txt | shasum -a 256 --check && tar -xzf "$archive"
```

On Windows PowerShell, select the archive matching x64 or ARM64:

```powershell
$archive = "omnivox-VERSION-windows-x64.zip" # or ...-windows-arm64.zip
$checksumLine = (Select-String -Path sha256sums.txt -SimpleMatch "  $archive").Line
if (-not $checksumLine) { throw "$archive is absent from sha256sums.txt" }
$expected = ($checksumLine -split '\s+')[0]
$actual = (Get-FileHash $archive -Algorithm SHA256).Hash
if ($actual -ne $expected) { throw "SHA-256 mismatch for $archive" }
Expand-Archive -LiteralPath $archive -DestinationPath omnivox-release
Set-Location omnivox-release
```

An empty checksum lookup is an error: confirm that the archive and checksum
file came from the same release. After extraction, run `./omnivox --version`
and `./omnivox --check` on Linux or macOS. In PowerShell, use
`.\omnivox.exe --version` and `.\omnivox.exe --check`. With device output,
listen for a tone and speech. Keep the binary, data, helpers and matching
Emacspeak adapter from the same release when moving the installation. Keep
`LICENSE`, `LICENSING.md` and the third-party notices with redistributed copies.

On Linux or macOS, you can keep using the extracted directory. To install
elsewhere, give this version its own directory so its data and notices stay
together. Replace `VERSION` with the release version. Linux also requires
compatible system C++, GCC, glibc and ALSA runtime libraries.

```sh
binary_directory="$HOME/.local/opt/omnivox-VERSION"
adapter_directory="$HOME/.emacs.d/lisp/omnivox"
mkdir -p "$binary_directory" "$adapter_directory"
install -m 755 omnivox "$binary_directory/omnivox"
install -m 644 omnivox-voices.el "$adapter_directory/omnivox-voices.el"
cp -R espeak-ng-data third-party-licenses rhvoice tgspeechbox clarus keynote klatter glottis "$binary_directory/"
install -m 644 LICENSE LICENSING.md "$binary_directory/"
export PATH="$binary_directory:$PATH"
```

Set your Emacs launcher to the installed executable's absolute path if it uses
a different `PATH` from this shell. On Windows, you can point it at the
extracted `omnivox.exe` or copy the payload to another directory first. Release
archives use WinRT as the native Windows engine; the adjacent packaged data
makes eSpeak available as a fallback without a separate installation:

```powershell
$destination = "$env:LOCALAPPDATA\Omnivox\VERSION"
New-Item -ItemType Directory -Force $destination | Out-Null
Copy-Item -Force omnivox.exe, omnivox-voices.el, LICENSE, LICENSING.md $destination
Copy-Item -Force OmnivoxEloquenceHelper32.exe, OmnivoxDectalkHelper32.exe, WINDOWS-HELPERS-COPYING $destination
Copy-Item -Recurse -Force espeak-ng-data, third-party-licenses, rhvoice, tgspeechbox, clarus, keynote, klatter, glottis, windows-helpers-source $destination
```

For a release that lists Piper, verify and extract the matching companion into
the generic executable's directory; its one top-level `piper/` directory keeps
the runtime isolated. Supply a separately reviewed voice model and follow the
[Piper companion guide](../docs/engines/piper.md). Other optional helper engines still
require adjacent executables and user-supplied runtimes. For Flite, extract the
matching companion's `flite/` directory beside the generic executable; its
built-in SLT voice requires no additional runtime. See the
[Flite companion guide](../docs/engines/flite.md). For RuTTS, extract the matching
companion's `rutts/` directory beside the generic executable; its built-in
male and female voices require no additional runtime. See the
[RuTTS companion guide](../docs/engines/rutts.md).

Keep `clarus/`, `keynote/`, `klatter/` and `glottis/` beside Omnivox.
They include the embedded voices and notices. See the
[Clarus guide](../docs/engines/clarus.md) and the
[English voice guide](../docs/engines/local-helpers.md). Keep the bundled
`tgspeechbox/` directory beside the generic executable. Its
packs and eSpeak NG phonemizer data are included. Its rate is calibrated against
Eloquence and it exposes exact requested anchors, but not general word or
sentence markers. See the
[TGSpeechBox companion guide](../docs/engines/tgspeechbox.md). The generic `rhvoice/`
helper still requires a separately installed compatible runtime and voice; see the
[RHVoice guide](../docs/engines/rhvoice.md). The
[Windows helper guide](../windows-helpers/README.md#runtime-requirements-and-installation)
documents the complete Eloquence and DECtalk requirements, the durable DECtalk
binary, and the separately labelled newer-build path.

Release binaries are not code-signed or notarized. macOS Gatekeeper or Windows
SmartScreen may therefore warn or refuse the first launch. Verify the SHA-256
checksum first, do not disable platform protections globally, and use only an
OS-provided per-file exception that you understand. Build from reviewed source
when local policy requires signed software.

The repository adapter is for upstream Emacspeak. Follow [README.md](../README.md)
and [configuration.md](../docs/guides/configuration.md) rather than mixing those `dtk-*` names with
Emacsvox's bundled adapter.

## Emacsvox Windows deployment

Emacsvox does not consume this generic CI archive for its reproducible WSL to
Windows integration. The sibling Emacsvox repository provides a pinned Windows-GNU
build, 32-bit helper builds, runtime inputs, provenance, content-addressed
staging, and Windows-local runtime copy:

```sh
cd /path/to/emacsvox
make windows-omnivox       # clean reproducible release input
make windows-omnivox-dev   # active local changes with tracked-diff hashes
```

See `servers/omnivox-release/README.org` in that repository. Do not manually
copy over a running content-addressed runtime or weaken its clean-worktree
guard.

## Local release checks

Use the pinned toolchain and locked commands:

```sh
make fmt-check
cargo test --locked --workspace
make lint
make build
```

Platform-specific claims still require the relevant host and runtime. A
cross-compile alone does not verify audio-device behavior, native voice
inventory, cancellation, or audible latency.

For a local archive check, run `tools/verify_release.py` with the archive,
`sha256sums.txt`, version, platform, architecture, and applicable engine list.
The tool intentionally extracts into a path containing spaces and runs the
binary from another working directory without Omnivox or eSpeak path overrides.

## Physical release checks

Hosted runners prove synthesis into PCM, but not delivery through a real audio
device. The automated tag workflow does not wait for an audible sign-off.
Before pushing a final tag, use the supported build process to create and test a
commit-equivalent candidate payload on at least one physical Linux x64 and
Windows x64 system. Keep a short record of the commit, OS version, selected
voices, and audio device. This pre-tag check does not test the byte-identical
release archives: those archives exist only after the tag workflow packages
them and are then checked automatically, without listening, on native hosted
runners.

On Linux or macOS, point the audible feature test at the candidate binary:

```sh
OMNIVOX_BIN=/path/to/extracted/omnivox ./test-all-features.sh
```

On Windows, set the same variable for the PowerShell smoke tests:

```powershell
$env:OMNIVOX_BIN = "C:\path\to\extracted\omnivox.exe"
.\test-speech.ps1
.\test-tones.ps1
.\test-audio-icons.ps1
.\test-tones-with-speech.ps1
```

Listen for native and eSpeak speech, tones, icons, left/right/both routing,
queue order, and prompt stop behavior. Also run `omnivox --check` and start the
matching Emacspeak or Emacsvox adapter from the same commit. These checks
remain advisory rather than a publication gate because process success and
generated PCM do not prove audible onset, channel placement, device selection,
or cancellation at the speaker.

## Current release gaps

- Code signing/notarization is not part of the workflow; see the installation
  warning above.
- Linux ARM64 artifacts and broad Linux distribution compatibility tests are
  absent for the generic server. Linux ARM64 Flite and RuTTS have native
  companion jobs.
- Piper, Flite and RuTTS companions and optional voice models remain separate
  from generic release archives. TGSpeechBox, Clarus, Keynote Gold, Klatter
  and Glottis TTS are bundled.
- Performance/onset and real proprietary-engine smoke tests are not CI gates.
- Physical audible checks use commit-equivalent pre-tag builds; the workflow
  has no human approval gate for the exact tagged archives.
- Release artifact retention follows GitHub's configured/default policies; do
  not rely on a hard-coded retention duration in project documentation.
