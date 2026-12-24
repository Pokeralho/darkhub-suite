// Test entry for DarkHub.FrameLimiter.cs InjectViaX86Helper (tests/nativeHelpers.test.ts), compiled with
// csc /main:FrameLimiterHarness DarkHub.FrameLimiter.cs FrameLimiterHarness.cs. The method is private, so it is
// called through reflection: the engine source stays untouched. args: <helperExe> <dll>; prints one JSON line.
using System;
using System.Diagnostics;
using System.Reflection;

public static class FrameLimiterHarness
{
    public static int Main(string[] args)
    {
        if (args[0] == "--rules") return Rules();
        var flags = BindingFlags.NonPublic | BindingFlags.Static;
        MethodInfo m = typeof(DarkHubFrameLimiter).GetMethod("InjectViaX86Helper", flags);
        if (m == null) { Console.WriteLine("{\"error\":\"InjectViaX86Helper not found\"}"); return 1; }
        var t = new GameTarget { Pid = 4242, CreationTime = 133000000000000000L, Path = @"C:\Games\x.exe", Name = "x.exe" };
        var sw = Stopwatch.StartNew();
        var r = (InjectResult)m.Invoke(null, new object[] { args[0], t, args[1] });
        sw.Stop();
        Console.WriteLine("{\"ok\":" + (r.Ok ? "true" : "false") + ",\"permanent\":" + (r.Permanent ? "true" : "false") +
            ",\"code\":\"" + Esc(r.Code) + "\",\"message\":\"" + Esc(r.Message) + "\",\"arch\":\"" + Esc(r.Arch) + "\",\"ms\":" + sw.ElapsedMilliseconds + "}");
        return 0;
    }

    /// Which programs the limiter may enter. Prints what came out wrong.
    static int Rules()
    {
        int bad = 0;
        foreach (string n in new[] { "javaw", "SystemShock", "CodeVein-Win64-Shipping", "SteamWorldDig", "Digital", "auralux" })
            if (DarkHubFrameLimiter.IsBlacklisted(n)) { bad++; Console.WriteLine("refused: " + n); }
        foreach (string n in new[] { "explorer", "Steam", "steamwebhelper", "DarkHub.HwSensors", "UnityCrashHandler64", "wallpaper64", "EasyAntiCheat_EOS", "EpicGamesLauncher" })
            if (!DarkHubFrameLimiter.IsBlacklisted(n)) { bad++; Console.WriteLine("accepted: " + n); }
        string[] known = { @"D:\Meus\Ação\jogo.exe" };
        if (!DarkHubFrameLimiter.IsGame(@"D:\meus\ação\JOGO.exe", known) || !DarkHubFrameLimiter.IsGame(@"E:\SteamLibrary\steamapps\common\X\x.exe", known)
            || DarkHubFrameLimiter.IsGame(@"C:\Program Files\Editor\editor.exe", known) || DarkHubFrameLimiter.IsGame("", known)) { bad++; Console.WriteLine("IsGame"); }
        if (!DarkHubFrameLimiter.IsVac(@"C:\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe") || DarkHubFrameLimiter.IsVac(@"C:\Games\Portal 2\portal2.exe")) { bad++; Console.WriteLine("IsVac"); }
        Console.WriteLine("bad: " + bad);
        return bad;
    }

    static string Esc(string s) { return (s ?? "").Replace("\\", "\\\\").Replace("\"", "\\\""); }
}
