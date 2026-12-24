# Omnivox Licensing

This document maps the separately licensed parts of the Omnivox source and
binary distributions. It is a project-maintainer summary, not legal advice and
not a substitute for reading the included license texts.

## Omnivox-authored source

Except where a file or component carries another notice, Omnivox-authored
source and documentation in this repository are available under the
[MIT License](../LICENSE). The Rust workspace default is `MIT`; components
with another license declare it in their own manifest and source notices.

The MIT grant applies to the Omnivox-authored source. It does not replace or
weaken the terms of code, data, models, voices, or runtimes supplied by another
project or vendor.

## Emacspeak adapter

[`elisp/omnivox-voices.el`](../elisp/omnivox-voices.el) carries its own copyright
and GNU General Public License version 2 or later notice. That file is not
relicensed by the repository's MIT license.

## Windows Eloquence and DECtalk helpers

The C# source under [`windows-helpers`](../windows-helpers/README.md) carries
its own Bart Bunting copyright and `GPL-2.0-or-later` notice. The complete GPL
version 2 text is included as
[`windows-helpers/COPYING`](../windows-helpers/COPYING). Those files are not
relicensed by the repository's MIT license.

The helpers are separate 32-bit executables rather than code linked into the
MIT-licensed Rust server. A Windows bundle containing either helper must retain
the applicable GPL notice and license text. Emacsvox stages that text as
`WINDOWS-HELPERS-COPYING` beside its helper executables. Beginning with v1.7.1,
the generic Omnivox Windows archives do the same and include the exact helper
source and build script as `windows-helpers-source`.

## Linux Eloquence/Outloud and DECtalk helpers

The Rust adapters under [`linux-helpers`](../linux-helpers/README.md) carry
`GPL-2.0-or-later` notices and adapt native capture concepts and voice/rate
mappings from the Windows helpers. Their license text is
[`linux-helpers/COPYING`](../linux-helpers/COPYING). Each engine runs as a
separate executable and dynamically loads the user's installed runtime.
Local builds stage `OMNIVOX-HELPER-COPYING` and the helper guide beside each
executable. They do not copy native libraries, dictionaries, or voice data.
These development helpers are not added to published generic archives or
Debian packages by this change.

## eSpeak NG and release executables

The main Omnivox executable statically incorporates eSpeak NG. The eSpeak NG
project declares its code under
[GPL-3.0-or-later](https://github.com/espeak-ng/espeak-ng#license-information).
The adjacent generated `espeak-ng-data` also comes from the matching eSpeak NG
dependency build.

Because eSpeak NG is statically linked, the release executable is a combined
binary whose distribution must satisfy the applicable GPL-3.0-or-later terms.
The separate Omnivox-authored source remains available under MIT; that
permissive grant does not remove the GPL obligations attached to distribution
of the combined binary.

Supported builds stage `third-party-licenses` beside the executable. Its
`THIRD-PARTY-NOTICES.md` records the locked `espeak-rs-sys` input and the
package contains the eSpeak NG GPL text plus applicable Unicode, NetBSD, and
Sonic notices. Preserve that directory when copying or redistributing a
payload.

GitHub release tags and the packaged `omnivox-Cargo.lock` identify the source
inputs used for an Omnivox release. A redistributor remains responsible for
meeting any corresponding-source and other obligations that apply to its own
method of distribution; a source link or notice directory should not be
assumed to satisfy every distribution scenario by itself.

The Debian release package identifies the matching
`omnivox-VERSION-piper-source.tar.gz` as its corresponding-source asset. That
archive includes the complete tagged Omnivox tree, every locked Cargo registry
source, and the matching eSpeak NG and Sonic sources, in addition to Piper's
inputs. The existing source verification gate remains mandatory for releases
containing the Debian package. The package preserves the component notices and
the separately licensed Emacspeak adapter source under `/usr/share`.

## Optional Piper integration

The generic binary releases do not contain the Piper helper, Piper native
libraries, or voice models. The optional developer build uses the maintained
GPL-3.0-or-later upstream. Its exact `v1.7.0` `libpiper` source and GPL text are
preserved under
[`third-party/piper1-gpl`](../third-party/piper1-gpl/UPSTREAM.md). The
Omnivox-authored Rust wrapper's MIT declaration does not relicense libpiper,
its native dependency stack, or any model. A distributed helper/native-library
combination must satisfy the applicable GPL and other component terms.

Linux x64, Windows x64, and macOS ARM64/x64 native builds verify their locked
eSpeak NG, Sonic, and ONNX Runtime inputs before building and stage their
notices and provenance in a relocatable companion directory. Their
deterministic archive candidates are verified after relocation and exercise
real synthesis with a CI-only model that is never uploaded. That exact model
revision is accepted only for CI based on its model card's public-domain
LibriVox and trained-from-scratch declarations; this is not approval to add it
to a release or recommend it to users.

The deterministic `omnivox-VERSION-piper-source.tar.gz` archive contains the
exact committed Omnivox and libpiper source, every locked Cargo dependency
source, the eSpeak NG and Sonic sources, all four ONNX Runtime binary build
inputs, and the corresponding ONNX Runtime source. Its verifier checks an
exhaustive manifest, the recorded Git tree and input locks, model exclusion,
and offline Cargo resolution. The tag workflow includes this artifact and all
four companions in its draft and verification gates. Piper companion archives
are published beginning with v1.6.4. Release code remains unsigned. See the
[Piper release requirements](engines/piper.md#release-maintenance) and
[retained qualification](benchmarks/2026-09-27-retained-piper-release-results.md).

## Optional RHVoice integration

The MIT-licensed `omnivox-rhvoice-helper` is a separate executable that loads a
user-installed RHVoice C API library at run time. Generic Omnivox payloads may
contain that helper but do not contain the RHVoice library, its language data,
or voice data.

Upstream describes the main RHVoice library as LGPL-2.1-or-later, with combined
build terms affected by optional components, and documents additional or
restrictive terms for some voices. The user's selected runtime and voice terms
continue to apply. See the [RHVoice companion guide](engines/rhvoice.md) and the licence
files supplied by RHVoice and each installed voice.

## Optional Flite integration

The generic binary releases do not contain Flite. The separate Flite companion
statically incorporates the pinned Flite v2.2 source and the `cmu_us_slt`
voice in its isolated helper executable. Flite's upstream `COPYING` grants a
BSD-like licence subject to its copyright, disclaimer, modification-marking,
author-retention, and non-endorsement conditions. Every supported companion
stages that complete text as `third-party-licenses/Flite-COPYING.txt` together
with exact source provenance and payload checksums.

The Omnivox-authored C and Rust boundary remains under MIT; it does not
relicense Flite or a user-supplied `.flitevox` file. Release companions contain
no additional voice files. Review the source and voice terms before adding or
redistributing one. See the [Flite companion guide](engines/flite.md).

## Optional RuTTS integration

The generic binary releases do not contain RuTTS. The separate RuTTS
companion statically incorporates the checksum-locked upstream v6.3.3 source,
including its built-in male and female voice data, in an isolated helper
executable. Upstream distributes RuTTS under the MIT licence; every companion
stages its complete `LICENSE` as `third-party-licenses/RuTTS-LICENSE.txt`
together with exact source provenance and payload checksums.

The Omnivox-authored C and Rust boundary remains under MIT. The companion does
not include or load the separately licensed RuLex library or its dictionary
database. A corresponding-source artifact contains the pinned upstream archive
and exact Omnivox integration used to build the helper. See the
[RuTTS companion guide](engines/rutts.md).

## Clarus integration

Omnivox 1.20 builds pin [Clarus 1.0.0](https://github.com/Mudb0y/clarus/tree/cca7e8878479d2bbd3abaaedf2e59380eaabd10c)
and link it into `omnivox-clarus-helper`. Upstream supplies an MIT licence
for the code and separate [data notices](https://github.com/Mudb0y/clarus/blob/cca7e8878479d2bbd3abaaedf2e59380eaabd10c/NOTICE).
The staged directory includes both projects' licence files, the upstream
`NOTICE` and `notices/` tree, the [input checksums](../omnivox-clarus-helper/source-inputs.json)
and the target and executable digest in `SOURCE-PROVENANCE.json`.

On 2026-12-24 the maintainer confirmed that the redistribution review
covered this pinned build, including the measured rules, voice tables and
dictionaries. Preserve all data notices. Review any new revision separately.
See [ADR 0022](adr/0022-bundled-clarus.md) for release requirements.

## English helpers

The [English helpers](engines/local-helpers.md) have separate upstream inputs
and notices. [ADR 0023](adr/0023-bundled-english-helpers.md) covers distribution.
Keep downloaded sources and generated binaries out of Git.

The matching `omnivox-VERSION-tgspeechbox-source.tar.gz` includes the
Omnivox adapters, the pinned Clarus archive, the BeSTspeech C sources
and data, and the vendored Klatter, Glottis and `libm` sources. Each
bundled executable has its own provenance record and notices.

The Keynote Gold helper builds the English 1995
[BeSTspeech C89 engine](https://github.com/joshknnd1982/bestspeech-c89/tree/6c1ab44fb85969ba4eff3f3e706ecb84c2c0c1bc).
This revision includes tables generated from the original DLL and provides
no top-level licence file. On 2026-12-24 the maintainer confirmed clearance to
redistribute this pinned implementation and the embedded dictionaries, voice
tables and rules. This clearance applies to that revision only. The Omnivox
licence covers its adapter and does not relicense the BeSTspeech material.
The original DLL is outside the package.

[Klatter](https://github.com/SaqibS/klatter/tree/7142b0b67af46c13b3b922f39f1a12362db47337)
supplies an MIT licence and a separate CMU Pronouncing Dictionary notice.
The build stages both alongside the executable as `KLATTER-LICENSE.md`
and `CMUDICT-LICENSE.txt`.

[Glottis TTS](https://github.com/rommix0/glottis-tts/tree/5ff823f8615c7968413ceb4efe1eda949fcefa62)
lists MIT or Apache 2.0. The build copies both upstream licence files
and the `libm` 0.2.16 notice alongside the Glottis executable.

## TGSpeechBox integration

Generic archives and the Debian package include TGSpeechBox by default. Its
separate helper statically incorporates the checksum-locked upstream TGSpeechBox
`v-310@25b0e1a` C++ source snapshot and the pinned eSpeak NG dependency used for
Unicode-to-IPA conversion. TGSpeechBox's upstream source is MIT-licensed, but
eSpeak NG is GPL-3.0-or-later; the combined `omnivox-tgspeechbox-helper` package
therefore declares `GPL-3.0-or-later`.

The staged payload preserves the TGSpeechBox MIT text, eSpeak GPL
text, Unicode data notice, exact source lock, Cargo lock, provenance, and
payload checksums. The Omnivox-authored narrow boundary remains MIT; that does
not relicense the combined helper. The workflow also produces standalone
companions for all six platform targets. Its deterministic
corresponding-source artifact contains the exact Omnivox tree, vendored Cargo
and eSpeak NG sources, and the locked TGSpeechBox archive. See the
[TGSpeechBox companion guide](engines/tgspeechbox.md),
[isolation policy](adr/0001-engine-isolation-and-distribution.md) and
[default distribution decision](adr/0012-tgspeechbox-default-distribution.md).

## Proprietary engines and other dependencies

Eloquence and DECtalk runtimes and their dictionary or voice data are
user-supplied and are not distributed by Omnivox. Their vendor terms continue
to apply. Public availability of a DECtalk source or binary download does not
replace its restrictive `LICENCE` or establish that a particular user is
authorized to use it. Omnivox also depends on Rust crates and platform
frameworks that retain their own licenses. This component map is not an
exhaustive replacement for their source license files or package metadata.
