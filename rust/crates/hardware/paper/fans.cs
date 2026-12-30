// The rules of the helper of the sensors for the fans, on headers of paper: nothing here reaches a chip.
//   csc /r:<hwsensors>\LibreHardwareMonitorLib.dll /out:<hwsensors copy>\fans.exe fans.cs   (beside DarkHub.HwSensors.exe)
using System;
using System.Collections.Generic;
using System.Reflection;
using System.Runtime.Remoting.Messaging;
using System.Runtime.Remoting.Proxies;
using System.Threading;
using LibreHardwareMonitor.Hardware;

class Fake : RealProxy
{
    readonly Func<string, object[], object> f;
    public Fake(Type t, Func<string, object[], object> f) : base(t) { this.f = f; }
    public override IMessage Invoke(IMessage m)
    {
        var c = (IMethodCallMessage)m;
        try { return new ReturnMessage(f(c.MethodName, c.InArgs), null, 0, c.LogicalCallContext, c); }
        catch (Exception e) { return new ReturnMessage(e, c); }
    }
}
static class Test
{
    static readonly BindingFlags All = BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public;
    static Type T;
    static DateTime Now() { return (DateTime)T.GetProperty("Now", All).GetValue(null, null); }
    static object Get(string n) { return T.GetField(n, All).GetValue(null); }
    static void Call(string n, params object[] a) { T.GetMethod(n, All).Invoke(null, a); }
    static readonly List<string> Log = new List<string>();
    static ISensor Header(string id)
    {
        var control = (IControl)new Fake(typeof(IControl), (m, a) =>
        {
            if (m == "get_MinSoftwareValue") return 0f;
            if (m == "get_MaxSoftwareValue") return 100f;
            Log.Add(id + " " + (m == "SetDefault" ? "bios" : a[0].ToString()));
            return null;
        }).GetTransparentProxy();
        return (ISensor)new Fake(typeof(ISensor), (m, a) =>
        {
            if (m == "get_Control") return control;
            if (m == "get_Identifier") return typeof(Identifier).GetConstructor(new[] { typeof(string[]) }).Invoke(new object[] { id.Trim('/').Split('/') });
            throw new NotSupportedException(m);
        }).GetTransparentProxy();
    }
    static void Is(string what, string want)
    {
        string got = string.Join(", ", Log.ToArray());
        Log.Clear();
        Console.WriteLine((got == want ? "ok   " : "BAD  ") + what + (got == want ? "" : ": " + got + " and not " + want));
        if (got != want) Environment.ExitCode = 1;
    }
    static void Main()
    {
        foreach (Type t in Assembly.LoadFrom("DarkHub.HwSensors.exe").GetTypes()) if (t.GetMethod("Obey", All) != null) T = t;
        var l = new List<ISensor> { Header("/lpc/a"), Header("/lpc/b") };
        T.GetField("headers", All).SetValue(null, l);
        var orders = (Dictionary<string, string>)Get("orders");
        var held = (Dictionary<string, DateTime>)Get("held");
        var lost = (HashSet<string>)Get("lost");
        Call("Obey", l); Is("nobody asks, nobody touches", "");
        orders["/lpc/a"] = "40"; orders["/lpc/b"] = "250"; orders["/lpc/gone"] = "10";
        Call("Obey", l); Is("a speed, never over the most", "/lpc/a 40, /lpc/b 100");
        orders["/lpc/a"] = "auto";
        Call("Obey", l); Is("back to the BIOS", "/lpc/a bios");
        held["/lpc/b"] = Now().AddSeconds(-13);
        Call("Obey", l); Is("DarkHub went silent", "/lpc/b bios");
        held["/lpc/b"] = Now().AddHours(-3); orders["/lpc/b"] = "50";
        Call("Obey", l); Is("the PC slept: from the BIOS on, again", "/lpc/b bios, /lpc/b 50");
        Call("Most"); Is("the loop stopped: what is ours goes to its most", "/lpc/b 100");

        // another monitor holds the bus
        orders["/lpc/a"] = "70";
        var free = new ManualResetEvent(false); var has = new ManualResetEvent(false);
        var t2 = new Thread(() => { var m = new Mutex(false, @"Global\Access_ISABUS.HTP.Method"); m.WaitOne(); has.Set(); free.WaitOne(); m.ReleaseMutex(); });
        t2.Start(); has.WaitOne();
        Call("Obey", l); Is("the bus is taken", "");
        free.Set(); t2.Join();
        Call("Obey", l); Is("and the order was not lost", "/lpc/a 70");

        lost.Add("/lpc/a"); orders["/lpc/a"] = "auto";
        Call("Obey", l); Is("a default that is not one", "/lpc/a 100");
        orders["/lpc/a"] = "45"; Call("Obey", l); Log.Clear();
        Call("ReturnAll"); Is("the end", "/lpc/a 100, /lpc/b bios");
        if (held.Count != 0) { Console.WriteLine("BAD  still held"); Environment.ExitCode = 1; }
        Environment.Exit(Environment.ExitCode);
    }
}
