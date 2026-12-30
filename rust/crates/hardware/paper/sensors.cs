// A helper of paper: a PC with a motherboard that opens its fans, for the page and for the tests of `lhm.rs`. What it is told
// goes to a file beside it.
//   csc /out:sensors.exe sensors.cs
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Threading;

static class Paper
{
    static readonly object Gate = new object();
    static readonly string LogFile = Path.ChangeExtension(Assembly.GetExecutingAssembly().Location, ".log");
    static readonly string[] Names = { "CPU Fan", "System Fan #1", "System Fan #2", "Pump Fan #1", "System Fan #4" };
    static readonly int[] Most = { 2100, 1500, 1450, 2900, 0 };
    static readonly double[] Now = { 45, 40, 40, 100, 50 };
    static readonly int[] Told = { -1, -1, -1, -1, -1 };

    static void Say(string s) { lock (Gate) File.AppendAllText(LogFile, s + "\n"); }

    static void Main(string[] args)
    {
        int every = 1000;
        Say("start " + string.Join(" ", args));
        var over = new ManualResetEvent(false);
        var t = new Thread(() =>
        {
            string l;
            while ((l = Console.In.ReadLine()) != null)
            {
                Say(l);
                int n;
                if (int.TryParse(l, out n)) { every = n; continue; }
                string[] p = l.Split(' ');
                if (p.Length == 3 && p[0] == "fan")
                {
                    int i = int.Parse(p[1].Substring(p[1].LastIndexOf('/') + 1));
                    Told[i] = p[2] == "auto" ? -1 : int.Parse(p[2]);
                }
            }
            over.Set();
        });
        t.IsBackground = true;
        t.Start();
        string heat = Environment.GetEnvironmentVariable("DH_PAPER_HEAT") ?? "62";
        do
        {
            var c = new List<string>();
            for (int i = 0; i < Names.Length; i++)
            {
                double want = Told[i] < 0 ? (i == 3 ? 100 : 45) : Told[i];
                Now[i] += (want - Now[i]) * 0.7;
                c.Add(string.Format("{{\"id\":\"/lpc/paper/0/control/{0}\",\"hw\":\"Paper IT8613E\",\"name\":\"{1}\",\"fan\":\"Fan #{2}\",\"rpm\":{3},\"pct\":{4}}}", i, Names[i], i + 1, (int)(Most[i] * Now[i] / 100), (int)Now[i]));
            }
            Console.WriteLine("{\"type\":\"lhm\",\"pawnio\":true,\"admin\":true,\"hw\":[{\"kind\":\"Cpu\",\"name\":\"Paper CPU\",\"s\":[[\"Temperature\",\"Core (Tctl/Tdie)\"," + heat + "],[\"Power\",\"Package\",65]]},{\"kind\":\"GpuNvidia\",\"name\":\"Paper GPU\",\"s\":[[\"Temperature\",\"GPU Core\",71]]}],\"ctl\":[" + string.Join(",", c.ToArray()) + "]}");
            Console.Out.Flush();
            Say("sample");
        } while (!over.WaitOne(every));
        Say("closed");
    }
}
