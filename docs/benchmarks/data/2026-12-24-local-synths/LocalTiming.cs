// One local Windows pipe pair per helper. Count decoded frames without playback.
using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text.RegularExpressions;

public static class LocalTiming {
    static void Check(bool ok, string reason) {
        if (!ok) throw new InvalidDataException(reason);
    }

    static string Next(Process p, int id) {
        string line = p.StandardOutput.ReadLine();
        Check(line != null && line.Contains("\"request_id\":" + id + ",")
              && !line.Contains("\"type\":\"error\""), "Unexpected reply to " + id);
        return line;
    }

    static string Ask(Process p, int id, string fields, string expected) {
        p.StandardInput.WriteLine("{\"protocol_version\":5,\"request_id\":" + id + "," + fields + "}");
        string line = Next(p, id);
        Check(line.Contains(expected), "Missing " + expected);
        return line;
    }

    static int Number(string line, string field) {
        var m = Regex.Match(line, "\"" + field + "\":([0-9]+)");
        return int.Parse(m.Groups[1].Value, CultureInfo.InvariantCulture);
    }

    static void RunEngine(string exe, string engine, string voice, int block, int count) {
        var start = new ProcessStartInfo(exe) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
            RedirectStandardInput = true, RedirectStandardError = true
        };
        string text = "";
        for (int i = 0; i < 6; i++)
            text += (i == 0 ? "" : " ") + "Read this message until the next navigation command interrupts the current line.";
        string request = "\"type\":\"synthesize\",\"text\":\"" + text + "\",\"anchors\":[],"
            + "\"settings\":{\"voice_id\":\"" + voice + "\",\"rate\":0.66,\"pitch\":1.0,\"volume\":1.0}";
        var watch = Stopwatch.StartNew();
        using (var p = Process.Start(start)) {
            p.BeginErrorReadLine();
            p.StandardInput.AutoFlush = true;
            try {
                Ask(p, 1, "\"type\":\"hello\",\"supported_protocol_versions\":[5]", "\"selected_protocol_version\":5");
                Ask(p, 2, "\"type\":\"describe\"", "\"id\":\"" + engine + "\"");
                double launch = watch.Elapsed.TotalMilliseconds;
                double cpu = 0;
                for (int t = 0; t <= count; t++) {
                    int id = t + 3;
                    watch.Restart();
                    string info = Ask(p, id, request, "\"actual_voice_id\":\"" + voice + "\"");
                    Check(info.Contains("\"type\":\"synthesis_started\"") &&
                          info.Contains("\"sample_format\":\"pcm_s16_le\""), "Unexpected encoding");
                    int rate = Number(info, "sample_rate");
                    int channels = Number(info, "channels");
                    Check(channels == 1 && rate == ((engine == "klatter" || engine == "glottis") ? 22050 : 11025),
                          "Check sample rate and channels for " + engine);
                    double first = 0;
                    int bytes = 0, frames, chunks = 0;
                    bool signal = false;
                    while (true) {
                        string msg = Next(p, id);
                        if (msg.Contains("\"type\":\"audio_chunk\"")) {
                            if (chunks++ == 0) first = watch.Elapsed.TotalMilliseconds;
                            const string key = "\"data_base64\":\"";
                            int at = msg.IndexOf(key, StringComparison.Ordinal);
                            Check(at >= 0, "Missing audio");
                            at += key.Length;
                            byte[] data = Convert.FromBase64String(msg.Substring(at, msg.IndexOf('"', at) - at));
                            Check(data.Length > 0 && data.Length % 2 == 0, "Invalid PCM");
                            bytes = checked(bytes + data.Length);
                            if (!signal) {
                                foreach (byte value in data) {
                                    if (value != 0) { signal = true; break; }
                                }
                            }
                        } else if (msg.Contains("\"type\":\"synthesis_completed\"")) {
                            watch.Stop();
                            frames = Number(msg, "frame_count");
                            break;
                        } else {
                            Check(msg.Contains("\"type\":\"markers\""), "Unexpected record");
                        }
                    }
                    Check(signal && frames * 2 == bytes && first > 0, "Invalid audio or frame count");
                    p.Refresh();
                    double total = p.TotalProcessorTime.TotalMilliseconds;
                    if (t == 0) cpu = total;
                    Console.WriteLine(String.Format(CultureInfo.InvariantCulture,
                        "{0},{1},{2},{3:F3},{4:F3},{5:F3},{6},{7},{8},{9:F3},{10:F3},{11:F3}",
                        block, engine, t, launch, first, watch.Elapsed.TotalMilliseconds,
                        rate, frames, chunks, total - cpu, p.PrivateMemorySize64 / 1048576.0,
                        p.WorkingSet64 / 1048576.0));
                }
                Ask(p, count + 4, "\"type\":\"shutdown\"", "\"type\":\"shutting_down\"");
            } finally {
                p.StandardInput.Close();
                if (!p.WaitForExit(5000)) {
                    p.Kill();
                    throw new TimeoutException("Helper exit");
                }
                Check(p.ExitCode == 0, "Helper exit status");
            }
        }
    }

    public static void Run(string runtime, string keynote, string klatter, string glottis, bool pilot) {
        string[] paths = {keynote, klatter, glottis, Path.Combine(runtime, @"clarus\omnivox-clarus-helper.exe"),
                          Path.Combine(runtime, "OmnivoxEloquenceHelper32.exe")};
        string[] names = {"keynote", "klatter", "glottis", "clarus", "eloquence"};
        string[] voices = {"en-us", "en-us", "male", "en-us:adult-male-1", "v1"};
        Console.WriteLine("block,engine,trial,launch_ms,first_ms,terminal_ms,sample_rate,frames,chunks,cpu_ms,private_mib,working_set_mib");
        int[] offsets = {0, 1, 4, 2, 3};
        for (int i = 0; i < (pilot ? 1 : 10); i++) {
            for (int j = 0; j < 5; j++) {
                int e = (i + offsets[i < 5 ? j : 4 - j]) % 5;
                RunEngine(paths[e], names[e], voices[e], i + 1, pilot ? 1 : 12);
            }
        }
    }
}
