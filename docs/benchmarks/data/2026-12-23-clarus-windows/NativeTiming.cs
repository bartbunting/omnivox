using System;
using System.Diagnostics;
using System.IO;
using System.Text.RegularExpressions;
using System.Globalization;

// Native Windows helper timings. Read and discard the audio stream in Windows.
// The separate Python benchmark validates the PCM payload and exact frame counts.
public static class NativeTiming {
    static string Next(Process child, int id) {
        string line = child.StandardOutput.ReadLine();
        if (line == null || !line.Contains("\"request_id\":" + id + ",") || line.Contains("\"type\":\"error\""))
            throw new InvalidDataException("Unexpected helper reply " + id);
        return line;
    }
    static string Ask(Process child, int id, string command, string expect) {
        child.StandardInput.WriteLine("{\"protocol_version\":5,\"request_id\":" + id + "," + command + "}");
        string response = Next(child,id);
        if (!response.Contains(expect)) throw new InvalidDataException("Missing " + expect);
        return response;
    }
    static void RunEngine(string dir, string dll, string engine, int block, int count) {
        bool clarus = engine == "clarus";
        var exe = Path.Combine(dir, clarus ? @"clarus\omnivox-clarus-helper.exe" : "OmnivoxEloquenceHelper32.exe");
        var start = new ProcessStartInfo(exe,engine == "openevv" ? "--openevv \"" + dll + "\"" : "");
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        start.RedirectStandardOutput = true;
        start.RedirectStandardInput = true;
        start.RedirectStandardError = true;
        string voice = clarus ? "en-us:adult-male-1" : "v1";
        string text = "";
        for (int k=0;k<6;k++) text += (k==0?"":" ") + "Read this message until the next navigation command interrupts the current line.";
        string body = "\"type\":\"synthesize\",\"text\":\"" + text + "\",\"anchors\":[],\"settings\":{\"voice_id\":\"" + voice + "\",\"rate\":0.66,\"pitch\":1.0,\"volume\":1.0}";
        var watch = Stopwatch.StartNew();
        using (var p = Process.Start(start)) {
            p.BeginErrorReadLine();
            p.StandardInput.AutoFlush = true;
            try {
                Ask(p,1,"\"type\":\"hello\",\"supported_protocol_versions\":[5]","\"selected_protocol_version\":5");
                Ask(p,2,"\"type\":\"describe\"","\"id\":\"" + engine + "\"");
                double launch = watch.Elapsed.TotalMilliseconds;
                double cpu = 0;
                for (int t=0;t<=count;t++) {
                    int id = t+3;
                    watch.Restart();
                    string info = Ask(p,id,body,"\"actual_voice_id\":\"" + voice + "\"");
                    if (!info.Contains("\"sample_rate\":" + (clarus?44100:11025))) throw new InvalidDataException("Format");
                    double first = 0;
                    long frames;
                    while(true) {
                        string msg = Next(p,id);
                        if (msg.Contains("\"type\":\"audio_chunk\"")) {
                            if (first==0) first = watch.Elapsed.TotalMilliseconds;
                        } else if (msg.Contains("\"type\":\"synthesis_completed\"")) {
                            watch.Stop();
                            frames = long.Parse(Regex.Match(msg,"\"frame_count\":([0-9]+)").Groups[1].Value);
                            break;
                        } else if (!msg.Contains("\"type\":\"markers\"")) throw new InvalidDataException("Unexpected record");
                    }
                    if (frames<=0 || first<=0) throw new InvalidDataException("No PCM");
                    if (t==0) cpu = p.TotalProcessorTime.TotalMilliseconds;
                    p.Refresh();
                    Console.WriteLine(String.Format(CultureInfo.InvariantCulture,
                        "{0},{1},{2},{3:F3},{4:F3},{5:F3},{6},{7:F3},{8:F3},{9:F3}",
                        block,engine,t,launch,first,watch.Elapsed.TotalMilliseconds,frames,
                        p.TotalProcessorTime.TotalMilliseconds-cpu,p.PrivateMemorySize64/1048576.0,p.WorkingSet64/1048576.0));
                }
                Ask(p,count+4,"\"type\":\"shutdown\"","\"type\":\"shutting_down\"");
            } finally {
                p.StandardInput.Close();
                if (!p.WaitForExit(5000)) throw new TimeoutException("Helper exit");
            }
        }
    }
    public static void Run(string dir,string dll,int blocks,int count) {
        Console.WriteLine("block,engine,trial,launch_ms,first_ms,terminal_ms,pcm_frames,cpu_since_warmup_ms,private_mib,working_set_mib");
        string[] orders = {"012","021","102","120","201","210"};
        string[] names = {"eloquence","openevv","clarus"};
        for (int i=0;i<blocks;i++)
            foreach (char digit in orders[i%6]) RunEngine(dir,dll,names[digit-'0'],i+1,count);
    }
}
