// Copyright (C) 2026 Bart Bunting
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is not part of GNU Emacs, but the same permissions apply.
// See the file COPYING in this distribution.

using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;

// Only the qualified Eloquence adapter offers helper 6 native parameters.
// OpenEVV uses the common ECI controls and progressive helper 5 path.
internal sealed class OmnivoxEloquenceAdapter : OmnivoxEciAdapter, IOmnivoxParameterEngine
{
    private readonly OmnivoxEloquenceParameterService parameterService;

    internal OmnivoxEloquenceAdapter(string dllPath, bool phrasePrediction)
        : base(dllPath, phrasePrediction, false)
    {
        parameterService = new OmnivoxEloquenceParameterService(
            this, dllPath, NativeBindingsAvailable);
    }

    public Dictionary<string, object> GetParameters(IDictionary<string, object> query)
    { return parameterService.Catalogue(query); }
    public Dictionary<string, object> ExplainParameters(object source)
    { return parameterService.Explain(source); }
    public IOmnivoxParameterSynthesis PrepareParameters(IDictionary<string, object> settings, object parameters)
    { return parameterService.Prepare(settings, parameters); }
}

internal class OmnivoxEciAdapter : IOmnivoxCaptureEngine
{
    private sealed class SynthesisJob
    {
        internal string Text;
        internal string VoiceId;
        internal int Rate;
        internal int Pitch;
        internal string VoiceParameters;
        internal int Volume;
        internal OmnivoxEloquenceParameters NativeEdits;
        internal int?[] CommonParameters;
        internal Action<int[]> Applied;
        internal OmnivoxHelperAnchor[] Anchors;
        internal IOmnivoxCaptureSink Sink;
        internal Func<bool> CancellationRequested;
        internal volatile bool Cancelled;
        internal OmnivoxCaptureResult Result;
        internal Exception Error;
        internal readonly ManualResetEvent Completed =
            new ManualResetEvent(false);
    }

    private static OmnivoxHelperVoice[] Presets(bool openEvv)
    {
        return new OmnivoxHelperVoice[]
        {
            new OmnivoxHelperVoice("v1", "Adult male 1", "en-US", "male"),
            new OmnivoxHelperVoice("v2", "Adult female 1", "en-US", "female"),
            new OmnivoxHelperVoice("v3", "Child 1", "en-US", null),
            new OmnivoxHelperVoice("v4", "Adult male 2", "en-US", "male"),
            new OmnivoxHelperVoice("v5", "Adult male 3", "en-US", "male"),
            new OmnivoxHelperVoice("v6", openEvv ? "Adult female 2" : "Elderly female 2", "en-US", "female"),
            new OmnivoxHelperVoice("v7", "Elderly female 1", "en-US", "female"),
            new OmnivoxHelperVoice("v8", openEvv ? "Elderly male 1" : "Adult male 1 variant", "en-US", "male")
        };
    }

    private static readonly OmnivoxHelperCapabilities EngineCapabilities =
        new OmnivoxHelperCapabilities
        {
            Rate = true,
            AveragePitch = true,
            PitchRange = true,
            Stress = true,
            Richness = true,
            Volume = true,
            WordMarkers = true,
            SentenceMarkers = true,
            RequestedAnchors = "exact",
            TextRepertoire = "windows_1252"
        };

    private static readonly Dictionary<string, int> VoicePitchBaselines =
        new Dictionary<string, int>(StringComparer.Ordinal)
        {
            { "v1", 65 },
            { "v2", 81 },
            { "v3", 93 },
            { "v4", 56 },
            { "v5", 69 },
            { "v6", 89 },
            { "v7", 68 },
            { "v8", 61 }
        };

    private static readonly int[] PitchRange =
        { 0, 5, 15, 20, 25, 30, 47, 64, 81, 100 };
    private static readonly int[] Roughness =
        { 0, 10, 20, 30, 40, 50, 60, 70, 80, 90 };
    private static readonly int[] Breathiness =
        { 0, 4, 8, 12, 16, 20, 24, 28, 32, 36 };
    private static readonly int[] RichnessVolume =
        { 60, 78, 80, 84, 88, 92, 93, 95, 97, 100 };

    private readonly object stateLock = new object();
    private readonly AutoResetEvent workReady = new AutoResetEvent(false);
    private readonly ManualResetEvent initialized =
        new ManualResetEvent(false);
    private readonly Thread owner;
    private SynthesisJob active;
    private Exception ownerError;
    private string version;
    protected bool NativeBindingsAvailable { get; private set; }
    private readonly bool openEvv;
    private bool shuttingDown;

    // ECI instances use a single-threaded-apartment contract.  OwnerLoop is
    // the only thread that constructs, calls, and disposes the native handle;
    // protocol synthesis threads submit one serialized job and wait for it.

    internal OmnivoxEciAdapter(string dllPath, bool phrasePrediction, bool openEvv)
    {
        this.openEvv = openEvv;
        Voices = Presets(openEvv);
        owner = new Thread(delegate() { OwnerLoop(dllPath, phrasePrediction); });
        owner.Name = "omnivox-" + EngineId + "-owner";
        owner.IsBackground = true;
        owner.SetApartmentState(ApartmentState.STA);
        owner.Start();
        initialized.WaitOne();
        if (ownerError != null)
        {
            workReady.Close();
            initialized.Close();
            throw new InvalidOperationException(
                DisplayName + " owner thread failed to initialize", ownerError);
        }
    }

    public string EngineId { get { return openEvv ? "openevv" : "eloquence"; } }
    public string DisplayName { get { return openEvv ? "OpenEVV" : "Eloquence"; } }
    public string Version { get { return version; } }
    public string HelperName { get { return "Omnivox " + DisplayName + " x86 helper"; } }
    public string DefaultVoiceId { get { return "v1"; } }
    public int SampleRate
    {
        get { return OmnivoxEloquenceCapture.SpeechSampleRate; }
    }
    public int Channels { get { return 1; } }
    public bool SupportsProgressiveSynthesis { get { return true; } }
    public OmnivoxHelperVoice[] Voices { get; private set; }
    public OmnivoxHelperCapabilities Capabilities
    {
        get { return EngineCapabilities; }
    }

    public OmnivoxCaptureResult Synthesize(string text, string voiceId,
        double rate, double pitch, double? pitchRange, double? stress,
        double? richness, double volume,
        OmnivoxHelperAnchor[] anchors, Func<bool> cancellationRequested,
        IOmnivoxCaptureSink sink)
    {
        return SynthesizeCore(text, voiceId, rate, pitch, pitchRange, stress,
            richness, volume, anchors, cancellationRequested, sink, null, null);
    }

    internal OmnivoxCaptureResult SynthesizeWithParameters(string text,
        string voiceId, double rate, double pitch, double? pitchRange,
        double? stress, double? richness, double volume,
        OmnivoxHelperAnchor[] anchors, Func<bool> cancellationRequested,
        IOmnivoxCaptureSink sink, IDictionary<string, int?> parameters,
        IEnumerable<string> contextDimensions, Action<int[]> applied)
    {
        OmnivoxEloquenceParameters edits = new OmnivoxEloquenceParameters(
            parameters, contextDimensions);
        return SynthesizeCore(text, voiceId, rate, pitch, pitchRange, stress,
            richness, volume, anchors, cancellationRequested, sink, edits, applied);
    }

    private OmnivoxCaptureResult SynthesizeCore(string text, string voiceId,
        double rate, double pitch, double? pitchRange, double? stress,
        double? richness, double volume, OmnivoxHelperAnchor[] anchors,
        Func<bool> cancellationRequested, IOmnivoxCaptureSink sink,
        OmnivoxEloquenceParameters edits, Action<int[]> applied)
    {
        int?[] common = MapCommonParameters(voiceId, rate, pitch,
            pitchRange, stress, richness, volume, openEvv);
        int nativeRate = common[6].Value;
        int nativePitch = common[2].Value;
        int nativeVolume = common[7].Value;
        string voiceParameters = edits == null ? MapExtendedAcss(pitchRange, stress, richness) : null;
        SynthesisJob job = new SynthesisJob();
        job.Text = text;
        job.VoiceId = voiceId;
        job.Rate = nativeRate;
        job.Pitch = nativePitch;
        job.VoiceParameters = voiceParameters;
        job.Volume = nativeVolume;
        job.NativeEdits = edits;
        job.Applied = applied;
        if (edits != null) job.CommonParameters = common;
        job.Anchors = anchors;
        job.Sink = sink;
        job.CancellationRequested = cancellationRequested;
        lock (stateLock)
        {
            if (shuttingDown || ownerError != null)
            {
                job.Completed.Close();
                throw new InvalidOperationException(
                    DisplayName + " owner thread is not available", ownerError);
            }
            if (active != null)
            {
                job.Completed.Close();
                throw new InvalidOperationException(
                    DisplayName + " owner thread is already synthesizing");
            }
            active = job;
        }
        workReady.Set();
        job.Completed.WaitOne();
        job.Completed.Close();
        if (job.Error != null)
        {
            throw job.Error;
        }
        return job.Result;
    }

    internal static int?[] MapCommonParameters(string voiceId, double rate, double pitch,
        double? pitchRange, double? stress, double? richness, double volume, bool openEvv = false)
    {
        // Existing Emacsvox Eloquence operation treats 75 as its normal
        // speed. Protocol v4's 2.0 maximum maps to 240, within ECI's native
        // 0-through-250 speed range.
        int nativeRate = (int)Math.Round(20.0 + rate * 110.0,
            MidpointRounding.AwayFromZero);
        // OpenEVV 0.7's US English preset 4 has a lower pitch baseline.
        int baseline = openEvv && voiceId == "v4" ? 52 : VoicePitchBaselines[voiceId];
        int nativePitch = (int)Math.Round(baseline * pitch,
            MidpointRounding.AwayFromZero);
        nativePitch = Math.Max(0, Math.Min(100, nativePitch));
        int nativeVolume = MapVolume(volume, richness);
        return new int?[] {
            null, null, nativePitch,
            pitchRange.HasValue ? (int?)MapNormalized(pitchRange.Value, PitchRange) : null,
            stress.HasValue ? (int?)MapNormalized(stress.Value, Roughness) : null,
            richness.HasValue ? (int?)MapNormalized(richness.Value, Breathiness) : null,
            nativeRate, nativeVolume
        };
    }

    internal static string MapExtendedAcss(double? pitchRange,
        double? stress, double? richness)
    {
        string parameters = "";
        if (pitchRange.HasValue)
        {
            parameters += " `vf" + MapNormalized(pitchRange.Value, PitchRange);
        }
        if (stress.HasValue)
        {
            parameters += " `vr" + MapNormalized(stress.Value, Roughness);
        }
        if (richness.HasValue)
        {
            parameters += " `vy" + MapNormalized(richness.Value, Breathiness);
        }
        return parameters;
    }

    internal static int MapVolume(double volume, double? richness)
    {
        // The legacy richness table compensates for breathier voices with a
        // paired volume. Combine that compensation with independent volume.
        int compensation = richness.HasValue ?
            MapNormalized(richness.Value, RichnessVolume) : 100;
        double mapped = Math.Max(0.0, Math.Min(1.0, volume)) * compensation;
        return (int)Math.Round(mapped, MidpointRounding.AwayFromZero);
    }

    private static int MapNormalized(double value, int[] levels)
    {
        double position = Math.Max(0.0, Math.Min(1.0, value)) *
            (levels.Length - 1);
        int lower = (int)Math.Floor(position);
        int upper = Math.Min(lower + 1, levels.Length - 1);
        double mapped = levels[lower] +
            (levels[upper] - levels[lower]) * (position - lower);
        return (int)Math.Round(mapped, MidpointRounding.AwayFromZero);
    }

    public void Stop()
    {
        lock (stateLock)
        {
            if (active != null)
            {
                active.Cancelled = true;
            }
        }
    }

    public void Dispose()
    {
        lock (stateLock)
        {
            shuttingDown = true;
            if (active != null)
            {
                active.Cancelled = true;
            }
        }
        workReady.Set();
        bool joined = owner.Join(TimeSpan.FromSeconds(10));
        OmnivoxHelperLog.Event("native_owner_stopped",
            "engine=" + EngineId + " joined=" + (joined ? "true" : "false"));
        if (joined)
        {
            workReady.Close();
            initialized.Close();
        }
    }

    private void OwnerLoop(string dllPath, bool phrasePrediction)
    {
        SynthesisJob failed = null;
        try
        {
            using (OmnivoxEloquenceCapture capture =
                new OmnivoxEloquenceCapture(dllPath, phrasePrediction, openEvv))
            {
                version = capture.Version;
                NativeBindingsAvailable = !openEvv && capture.HasNativeParameterUnits;
                initialized.Set();
                while (true)
                {
                    workReady.WaitOne();
                    SynthesisJob job;
                    lock (stateLock)
                    {
                        job = active;
                        if (job == null && shuttingDown)
                        {
                            break;
                        }
                    }
                    if (job == null)
                    {
                        continue;
                    }
                    bool stop = false;
                    try
                    {
                        Func<bool> cancelled = delegate() {
                            return job.Cancelled || job.CancellationRequested();
                        };
                        if (job.NativeEdits == null)
                        {
                            job.Result = capture.Synthesize(job.Text, job.VoiceId,
                                job.Rate, job.Pitch, job.VoiceParameters,
                                job.Volume, job.Anchors, cancelled, job.Sink);
                        }
                        else
                        {
                            job.Result = capture.SynthesizeNative(job.Text,
                                job.VoiceId, job.CommonParameters, job.NativeEdits,
                                job.Anchors, cancelled, job.Sink, job.Applied);
                        }
                    }
                    catch (Exception error)
                    {
                        job.Error = error;
                    }
                    finally
                    {
                        lock (stateLock)
                        {
                            if (Object.ReferenceEquals(active, job))
                            {
                                active = null;
                            }
                            stop = shuttingDown;
                        }
                        job.Completed.Set();
                    }
                    if (stop)
                    {
                        break;
                    }
                }
            }
        }
        catch (Exception error)
        {
            lock (stateLock)
            {
                ownerError = error;
                shuttingDown = true;
                failed = active;
                active = null;
            }
            if (failed != null)
            {
                failed.Error = error;
                failed.Completed.Set();
            }
        }
        finally
        {
            initialized.Set();
        }
    }
}

internal static class OmnivoxEloquenceHelper
{
    private const string DefaultDll =
        @"C:\Program Files (x86)\Freedom Scientific\Shared\Eloquence\6.1\ECI.DLL";

    internal static int Main(string[] args)
    {
        const string predictionFlag = "--phrase-prediction";
        bool phrasePrediction = Array.IndexOf(args, predictionFlag) >= 0;
        if (Array.IndexOf(args, "--openevv") >= 0)
        {
            return OmnivoxHelperRuntime.Run("openevv", "OpenEVV",
                "Omnivox OpenEVV x86 helper", delegate()
                {
                    string[] options = Array.FindAll(args, arg => arg != predictionFlag);
                    if (options.Length != 2 || options[0] != "--openevv" ||
                        !IsAbsolutePath(options[1]))
                        throw new OmnivoxRuntimeUnavailableException(
                            "--openevv requires an absolute path to the OpenEVV x86 DLL");

                    return new OmnivoxEciAdapter(
                        Path.GetFullPath(options[1]), phrasePrediction, true);
                });
        }
        string dllPath = Array.Find(args, arg => arg != predictionFlag) ??
            Environment.GetEnvironmentVariable("OMNIVOX_ECI_DLL");
        if (String.IsNullOrEmpty(dllPath))
        {
            dllPath = Environment.GetEnvironmentVariable("EMACSVOX_ECI_DLL");
        }
        if (String.IsNullOrEmpty(dllPath))
        {
            dllPath = DefaultDll;
        }

        return OmnivoxHelperRuntime.Run("eloquence", "Eloquence",
            "Omnivox Eloquence x86 helper", delegate()
            {
                return new OmnivoxEloquenceAdapter(dllPath, phrasePrediction);
            });
    }

    private static bool IsAbsolutePath(string path)
    {
        string root = Path.GetPathRoot(path);
        return !String.IsNullOrEmpty(root) && root.Length >= 3 &&
            !root.StartsWith(@"\\?\") && !root.StartsWith(@"\\.\");
    }
}
