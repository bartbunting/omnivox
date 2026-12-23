# Omnivox Windows capture helpers

This component provides the 32-bit Eloquence and DECtalk capture executables used
by Omnivox on Windows. The helpers load native speech runtimes out of process,
capture mono PCM and markers, and speak the versioned
[engine helper protocol](../docs/protocols/helper.md) over standard
input and output. Under protocol v5 they progressively canonicalize and emit
callback PCM; versions 1 through 4 retain whole-result delivery. They do not
play audio themselves.

The two executables deliberately remain separate from the 64-bit Rust server.
Eloquence's ECI runtime is 32-bit, and the DECtalk callback ABI passes pointer
state through a 32-bit integer. Process isolation also lets Omnivox terminate
and replace a wedged native engine without losing the main speech server.
The [OpenEVV add-on](#openevv) uses another instance of the Eloquence
executable with its own runtime, engine ID and voice inventory.

## Build

From WSL with Windows PowerShell and .NET Framework available:

```sh
make windows-helpers
```

The outputs are `windows-helpers/bin/OmnivoxEloquenceHelper32.exe` and
`windows-helpers/bin/OmnivoxDectalkHelper32.exe`. The default build uses the
Windows .NET Framework C# compiler. Emacsvox's reproducible Windows bundle
passes a checksum-pinned Roslyn compiler and .NET 4.0 reference assemblies
through `OMNIVOX_CSC` and `OMNIVOX_REFERENCE_DIR`; it does not maintain a
second copy of the helper source.

The executables use the Windows GUI subsystem to avoid console-host creation;
they create no application window and keep the same redirected stdin/stdout
protocol. This permits guard-owned startup with child creation restricted.
Guarded engine qualification is recorded separately in the
[Windows multi-engine report](../docs/benchmarks/2026-11-10-windows-multi-engine.md).

Run the source-contract checks without Windows or either proprietary runtime:

```sh
make windows-helpers-test
```

On Windows or WSL, build the helpers and verify that each one negotiates the
protocol and reports a deliberately absent runtime without exiting early:

```sh
make windows-helpers-startup-test
```

Exercise cancellation ordering against the real protocol loop with a controlled
fake engine, without proprietary DLLs or audio playback:

```sh
make windows-helpers-cancellation-test
```

On Windows directly, run `tools/test_windows_helper_cancellation.ps1` in Windows
PowerShell. The runner compiles a temporary x86 test executable and removes it
on completion. Its event barriers cover acknowledgement before native stop,
blocked output, terminal retirement, callback suppression, native failures,
shutdown and subsequent speech under protocols 1–5. Native-runtime stress tests
remain necessary to check the adapters themselves. The same suite also exercises
wire validation and recovery across versions 1–5: duplicate/escaped keys,
unknown native fields, invalid JSON syntax, and valid follow-up speech. No native
speech call may run for rejected input.

The internal Eloquence native-parameter path has a separate installed-runtime
probe, [`tools/check_eloquence_execution.ps1`](../tools/check_eloquence_execution.ps1).
Run it in x86 Windows PowerShell with `-Sta`, `-Helper` naming the built Eloquence
helper and `-RuntimeDll` naming the installed ECI DLL. `-PlanningOnly` checks
composition fixtures and invalid edits without loading a speech DLL. The
[execution report](../docs/benchmarks/2026-09-18-eloquence-native-execution.md)
distinguishes this internal path from the still-pending helper 6 interface.

DECtalk's internal execution path has a corresponding
[`tools/check_dectalk_execution.ps1`](../tools/check_dectalk_execution.ps1) probe
with the same arguments and a six-minute outer timeout for its full matrix.
The [DECtalk execution report](../docs/benchmarks/2026-09-18-dectalk-native-execution.md)
covers all 28 controls, command readback, and native reset/restoration overlap.
The probe also checks that first and repeated speech deliver audio before
cleanup reset, that a setup failure permits recovery after cleanup, that failed
reset/restoration prevents reuse, and that Stop waits for cleanup without
resetting the prepared instance again.
The batching checks cover per-preset cold and warm preparation, actual readback
before leading anchors and PCM, native-command cache invalidation, silent text,
and recovery from readback, receipt-delivery and concurrent Stop failures.
The [batching report](../docs/benchmarks/2026-09-20-dectalk-batched-parameters.md)
records the qualified cache boundary and matched startup measurements.

The DECtalk helper requests 1 ms Windows timer resolution while a synthesis
owns the native engine, through reset and parameter restoration. This reduces
oversleep in the runtime's completion polling without removing synchronization.
Every successful request is released on scope exit, including cancellation and
failure; idle helpers retain no timer request. Unsupported resolution requests
leave ordinary synthesis working. Windows controls the actual scheduling, and
finer resolution can increase power use while active. The execution audit also
checks balanced timer ownership and the unsupported-request path.

## Runtime requirements and installation

Beginning with v1.7.1, generic Omnivox Windows release archives contain these
helper executables, their GPL notice, and exact corresponding source. They do
not contain either native runtime. For an older release or a source build,
build the helpers as above, then place `OmnivoxEloquenceHelper32.exe` and/or
`OmnivoxDectalkHelper32.exe` beside the Windows `omnivox.exe`. An explicit
helper path in the corresponding
[environment variable](../docs/guides/configuration.md#optional-windows-helpers) may be
used instead.

The helpers target .NET Framework 4 and must run as 32-bit x86 processes. A
64-bit or ARM64 native speech DLL is not interchangeable with its IA32 build.

### Eloquence

Eloquence requires a complete, legitimately installed, licensed 32-bit ECI
6.1 runtime. Omnivox does not supply or copy it. The default location is:

```text
C:\Program Files (x86)\Freedom Scientific\Shared\Eloquence\6.1\ECI.DLL
```

Leave `ECI.DLL` with the installation's `ECI.INI`, dictionary, and `.SYN`
voice data. Copying a DLL without its matching installed data is not a
supported installation. If a licensed installation uses another location,
set `OMNIVOX_ECI_DLL` to the absolute Windows path of its 32-bit `ECI.DLL`.

### OpenEVV

You can try OpenEVV alongside Eloquence. Each runs in its own process and
has its own voice list. Enabling OpenEVV leaves your speech preference and
Eloquence installation unchanged.

Use the development Windows server and its matching
`OmnivoxEloquenceHelper32.exe` from this tree. Supply the OpenEVV 0.7
Windows **x86** runtime separately. Check the
[OpenEVV notice](https://github.com/Mudb0y/openevv/blob/v0.7/NOTICE) first.
The MIT licence excludes essential IBM and ETI data. Omnivox does not
download or distribute the runtime. Keep its files separate from Eloquence.
Leave `OMNIVOX_ECI_DLL` pointing to the original engine if you use it.

In Emacsvox under WSL, open OpenEVV's engine details. Expand **Startup
settings**, choose **Edit file settings** and select the DLL as seen by Emacs.
For example, select `/mnt/c/Speech/OpenEVV/eci-x86/eci.dll`. Save the
setting in Customize. **Check configured engine** tests discovery without
interrupting either speech stream.

For a shell test from the Emacsvox checkout in WSL, give the launcher
the absolute **Windows** path. A nonempty environment setting takes
precedence over the file selected in Emacs. Use the path to your own DLL.

```sh
export OMNIVOX_OPENEVV_DLL='C:\Speech\OpenEVV\eci-x86\eci.dll'
servers/omnivox --engine openevv --audio-output null --check
servers/omnivox --engine eloquence --audio-output null --check
```

Look for the requested engine and voice `v1` in the synthesis result.
These checks are silent. If OpenEVV is unavailable, check the helper build,
DLL path, product version and architecture. A missing or rejected DLL
cannot fall through to the installed Eloquence runtime.

In Emacsvox, restart speech with `M-x tts-restart` to load the DLL.
For ordinary reading, use `C-e d e` to prefer OpenEVV for this session.
Choose Eloquence with the same command to switch back. Explicit palette
choices still take priority.

To compare the same sentence, open the browser with `C-e H v b`, select
Eloquence and press `v`. On Adult male 1 press `B`, choose **Search all
engines**, then select OpenEVV's Adult male 1. See the
[Emacsvox voice manual](https://github.com/bartbunting/emacsvox/blob/master/docs/manual/chapters/aural-presentation.org)
for changing the sample and restoring preferences.

To disable OpenEVV, clear its file setting, environment variable and any
[manual launch arguments](../docs/reference/engine-configuration.md#openevv-on-windows)
in use. Restart speech.

If you used the earlier add-on, keep its `helpers.d\openevv.json` with the
older server. The development server reserves `openevv` and reports a
conflict if it finds that file. It ignores the file's program and arguments.
Use separate [configuration directories](../docs/reference/engine-configuration.md#configuration-root-and-activation)
when testing both servers. Both use the same engine and voice IDs.

Use ordinary Windows workers. The experimental Windows startup guard
does not support OpenEVV. The adapter exposes eight US
English presets, progressive audio, word and sentence markers, exact requested
anchors and common voice controls through helper protocol 5. Its rate mapping
is provisional. Eloquence 6.1's native parameter profile remains exclusive
to the qualified runtime.

See the [Windows timing comparison](../docs/benchmarks/2026-12-23-openevv-windows.md)
for speech speed, response after Stop and memory use on one installation.

If you hear a click, type lowercase `o` and then capital `O` with Adult
male 1. The [sample comparison](../docs/benchmarks/2026-12-23-openevv-peaks.md)
shows a peak wrapping around in the original OpenEVV 0.7 DLL. A locally
corrected DLL passed the same check. Both report version `0.7.0.0`.
Changing the Omnivox playback volume cannot repair a sample that has
already wrapped inside the engine.

### DECtalk

DECtalk requires a matched IA32 `DECtalk.dll` and `dtalk_us.dic` from the same
build. Install both files in this per-user Windows directory:

```text
%LOCALAPPDATA%\Omnivox\runtimes\dectalk\x86\
    DECtalk.dll
    dtalk_us.dic
```

This location is independent of the Omnivox release directory, so the runtime
remains available across upgrades and works with Emacsvox or other clients.
Open the directory through Windows Explorer's address bar; create it if needed.
The `x86` runtime is required even when Omnivox itself is x64 or ARM64.

An explicit DLL argument, `OMNIVOX_DECTALK_DLL`, or the legacy
`EMACSVOX_DECTALK_DLL` takes precedence, in that order. Without an override,
the helper checks beside itself, then in its sibling `runtime` directory,
then in the standard directory above. Existing portable installations keep
their priority. A selected DLL that fails validation is reported as unavailable
without trying a different runtime. To use another installation, set
`OMNIVOX_DECTALK_DLL` to the absolute Windows path of its `DECtalk.dll`. The
Visual Studio 2022 build also requires the x86 Microsoft Visual C++ runtime
that supplies `VCRUNTIME140.dll`.

The durable reproducible default is upstream's
[`2023-10-30` release](https://github.com/dectalk/dectalk/releases/tag/2023-10-30).
Download `vs2022.zip`, whose SHA-256 is:

```text
4a778056c109b37f95ade4b3d3e308b9396b22a4b0629f9756ec0e5051b9636d
```

Extract only `IA32/DECtalk.dll` and `IA32/dtalk_us.dic` for the helper. The
repository's
[`LICENCE`](https://github.com/dectalk/dectalk/blob/2023-10-30/LICENCE) is
restrictive; public download availability does not replace the user's
responsibility to read those terms and ensure that their use is authorized.

#### Newer tested upstream build

For advanced testing, the Visual Studio 2022 job for upstream commit
[`69ebb459137a7a8d92ed41da8362233eaa173efc`](https://github.com/dectalk/dectalk/commit/69ebb459137a7a8d92ed41da8362233eaa173efc)
succeeded and produced an exact
[`vs2022` Actions artifact](https://github.com/dectalk/dectalk/actions/runs/29847218896)
(artifact ID `8501855998`). That artifact was still available when Omnivox
1.5.1 was prepared, but GitHub requires a signed-in account to download
Actions artifacts, and they expire. It is therefore not the reproducible
default. Its GitHub-reported archive digest is:

```text
sha256:793f4cf6751b5fb61b8e7fb01909e44c1911f06a81fc7b6078d0f5379f87903b
```

Use its `IA32` directory. The files exercised by Omnivox had these hashes:

```text
af25879d858846aaaa80b8f9626b1cbf4e57a1ab0467e8e2d82990558033c852  DECtalk.dll
72271446c6d656842b389ff67f2bfafd6e0d4732f8a3a37442133dfb206206e7  dtalk_us.dic
```

The current commit retains the `2023-10-30` export table, public API header,
callback signature, and memory-buffer structures used by the helper. Its IA32
artifact passed 100 persistent syntheses, word/sentence/phoneme/native-index
marker validation, cancellation, health pings, and clean shutdown. This result
does not guarantee compatibility with an arbitrary later commit; repeat the
same validation for each newer build.

To build that commit instead, install Visual Studio 2022 with the **Desktop
development with C++** workload, then run the maintained scripts from a Visual
Studio Developer Command Prompt:

```bat
git clone https://github.com/dectalk/dectalk.git
cd dectalk
git checkout 69ebb459137a7a8d92ed41da8362233eaa173efc
devops\vs2022\dt_buildall.bat
devops\vs2022\dt_copyfiles.bat
```

Use `dist\IA32\DECtalk.dll` and `dist\IA32\dtalk_us.dic`; do not use the
`AMD64` outputs with `OmnivoxDectalkHelper32.exe`.

### Emacsvox under WSL

Emacsvox's reproducible default downloads and verifies the durable DECtalk
release before staging the complete content-addressed Windows runtime:

```sh
cd /path/to/emacsvox
make -C servers/windows-dectalk runtime
make windows-omnivox
```

A newer source or Actions build is a local-development input until Emacsvox's
release lock names a durable asset. For local testing, place its matched IA32
DLL and dictionary under `servers/windows-dectalk/runtime/`, then use
`make windows-omnivox-dev` so provenance records a development build. Do not
overwrite a selected content-addressed runtime in place.

## Verification

The stress procedure in
[tools/README.md](../tools/README.md#windows-helper-session-stress) exercises a
built helper against a real runtime. For a source-built DECtalk checkout, run:

```sh
python3 tools/stress_helper.py \
  windows-helpers/bin/OmnivoxDectalkHelper32.exe \
  --engine-id dectalk --iterations 100 --cancel-probe \
  --helper-arg "$(wslpath -w /path/to/dectalk/dist/IA32/DECtalk.dll)"
```

After staging, start a fresh Omnivox process and verify that `dectalk` or
`eloquence` and its voices appear in live inventory. A process already running
during staging continues to use its previous content-addressed runtime.

For protocol-v5 verification, pass `--require-streaming` to
`tools/stress_helper.py`. Eloquence should emit its native word/sentence/index
markers ahead of the associated PCM. DECtalk intentionally retains one
512-sample native block because its runtime can report an index a few samples
after the callback containing that frame. The holdback is bounded and is
flushed at synthesis completion. The stress tool also requests an anchor:
Eloquence resolves it exactly, while DECtalk aliases it to an existing native
word index and reports `word_boundary` without adding another DECtalk index
command to the spoken text.

Explicit native DLL arguments and environment variables must contain absolute
paths. Otherwise Eloquence uses the Freedom Scientific 6.1
installation path; DECtalk checks beside the helper, the sibling `runtime`
directory, and `%LOCALAPPDATA%\Omnivox\runtimes\dectalk\x86`. Before any
engine call, a helper validates that its DLL is
an x86 PE image with every required export, then uses restricted Windows loading
that resolves native dependencies only beside the selected DLL or from
System32. Missing, malformed, wrong-architecture, or incomplete runtimes are
reported as `not_available` through the helper protocol.

## Source and licensing

`common/OmnivoxHelperHost.cs` implements the bounded versions 1 through 6 protocol
loop; engines opt into 6 through `common/OmnivoxHelperParameters.cs`. Eloquence
and DECtalk implement that interface; missing-runtime hosts retain 1–5. Each
engine implements its native parameter metadata, mapping, capture and readback.
The Rust parent continues to request version 5 until its integration is complete.

For silent direct helper-6 acceptance against a locally installed qualified ECI
runtime, run `python3 tools/test_helper6_eloquence.py
windows-helpers/bin/OmnivoxEloquenceHelper32.exe --output /tmp/eloquence-helper6.json`
from the repository root. It captures PCM without playing it or installing DLLs.
For DECtalk, use `tools/test_helper6_dectalk.py` with its helper executable and
`--dll` pointing to the user-installed DLL beside its matching dictionary.
The shared host's deterministic fake-engine suite remains
`make windows-helpers-cancellation-test`.

These helper sources retain their original copyright and
`GPL-2.0-or-later` notices; [COPYING](COPYING) contains the applicable GPL
version 2 text. The repository's default MIT license does not relicense them.
