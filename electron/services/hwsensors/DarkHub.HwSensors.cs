// DarkHub.HwSensors: advanced hardware sensors through LibreHardwareMonitorLib (MPL-2.0).
// Runs only when the user enables "advanced sensors". CPU core temperatures, Super I/O fans and voltages and RAM
// SPD need the PawnIO driver (installed by the user from DarkHub, signed, HVCI compatible); GPU (NVAPI/ADL) and
// disk SMART work without it.
// Output: one JSON line per sample on stdout:
//   {"type":"lhm","t":<ms>,"pawnio":<bool>,"admin":<bool>,"driver":"ok|missing|blocked|unsupported","driverError":<code>,"hw":[{"kind":"Cpu","name":"...","s":[["Temperature","Core (Tctl/Tdie)",45.25],...]}],
//    "nvml":[{"name":"...","energyMj":..,"powerMw":..,...}],"smbios":{"ramMts":..,"ramRatedMts":..,...}}
//    "nvrails":[{"name":"...","state":"ok|no_rails|unsupported|disabled","boardW":..,"rails":[{"id":"16PIN0","w":..,"v":..,"a":..},{"id":"PCIE",..}]}]
// "pawnio": the service of the driver is there (what the Electron edition reads). "driver": whether its device opens, looked
// at again every few seconds; "driverError" is the Win32 code (the exit code of the service when it has one) and is omitted
// when there is none. The library only gets the driver when it opens at start: after a change to "ok" restart the helper.
// "nvml" (NVIDIA only: direct NVML reads that LHM does not expose), "nvrails" (NVIDIA only: per-connector input power
// through NVAPI; ids PCIE, 16PIN0, 8PIN0/1, 6PIN0/1; "bad" marks a sample that failed the V x A check) and "smbios"
// (memory modules, read once) are omitted when absent; inside them a field the card/driver does not report is omitted
// too, never written as zero, and a rail the card does not sense has no entry.
// Usage: DarkHub.HwSensors.exe --probe-rails   prints the raw NVAPI power-channel table once (read-only diagnostic)
// Usage: DarkHub.HwSensors.exe --memory        prints one JSON line with what the SPD of each memory module says about its
//   chips, and ends: {"type":"spd","pawnio":<bool>,"admin":<bool>,"driver":..,"modules":[{"at":80,"kind":"DDR4","part":"...","dram":"...",
//   "id":"80CE","gb":8,"stepping":0}]}. Read-only: nothing is ever written to a module.
// Usage: DarkHub.HwSensors.exe [intervalMs [lean]]   (stdin closing ends the process; a line with a number on it is a new
//   interval). "lean" is for the native edition, which reads NVML, SMBIOS and the drives itself: no "nvml", no "smbios", a SATA
//   drive is asked once a minute, and one that sleeps is left asleep and out of "hw" until it wakes up.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using LibreHardwareMonitor.Hardware;
using Microsoft.Win32;
using RAMSPDToolkit.I2CSMBus;
using RAMSPDToolkit.SPD;
using RAMSPDToolkit.SPD.Interop.Shared;

namespace DarkHub.Native
{
    // Direct NVML reads (nvml.dll ships with the NVIDIA driver, in System32). Functions are resolved by name at run time
    // so an older driver without one of them only loses that field. Signatures: NVIDIA's nvml.h.
    internal sealed class Nvml
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr LoadLibraryExW(string path, IntPtr reserved, uint flags);
        [DllImport("kernel32.dll", CharSet = CharSet.Ansi, SetLastError = true)] private static extern IntPtr GetProcAddress(IntPtr module, string name);
        private const uint LoadLibrarySearchDllLoadDir = 0x100, LoadLibrarySearchSystem32 = 0x800;

        // Never a bare LoadLibrary("nvml.dll"): this runs elevated, so the application directory / CWD / PATH must not
        // be able to supply it. System32 first (current drivers), then the legacy NVSMI folder by full path.
        private static IntPtr LoadNvml()
        {
            IntPtr lib = IntPtr.Zero;
            try { lib = LoadLibraryExW("nvml.dll", IntPtr.Zero, LoadLibrarySearchSystem32); } catch { }
            if (lib != IntPtr.Zero) return lib;
            try
            {
                string pf = Environment.GetEnvironmentVariable("ProgramW6432");
                if (string.IsNullOrEmpty(pf)) pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
                string path = Path.Combine(pf, @"NVIDIA Corporation\NVSMI\nvml.dll");
                if (File.Exists(path)) lib = LoadLibraryExW(path, IntPtr.Zero, LoadLibrarySearchDllLoadDir | LoadLibrarySearchSystem32);
            }
            catch { }
            return lib;
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FInit();
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FCount(out uint n);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FHandle(uint index, out IntPtr dev);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FName(IntPtr dev, StringBuilder name, uint len);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FU32(IntPtr dev, out uint v);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FU64(IntPtr dev, out ulong v);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FUtil(IntPtr dev, out uint util, out uint periodUs);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FProcs(IntPtr dev, ref uint count, [Out] ProcInfo[] infos);

        [StructLayout(LayoutKind.Sequential)]
        private struct ProcInfo { public uint Pid; public ulong UsedGpuMemory; public uint GpuInstanceId; public uint ComputeInstanceId; }

        private const int Success = 0;
        private const int InsufficientSize = 7;
        private const ulong NotAvailable = ulong.MaxValue; // NVML_VALUE_NOT_AVAILABLE in an unsigned 64-bit field

        private sealed class Device
        {
            public IntPtr Handle; public string Name;
            public FU64 Energy, Throttle; public FU32 Power, PowerLimit, EnforcedLimit, PcieGen, PcieWidth, PcieMaxGen, PcieMaxWidth;
            public FUtil Encoder, Decoder; public FProcs Compute, Graphics;
        }

        private readonly List<Device> _devices = new List<Device>();
        public bool Ok { get { return _devices.Count > 0; } }

        private static T Fn<T>(IntPtr lib, params string[] names) where T : class
        {
            foreach (string n in names)
            {
                IntPtr p = GetProcAddress(lib, n);
                if (p != IntPtr.Zero) return Marshal.GetDelegateForFunctionPointer(p, typeof(T)) as T;
            }
            return null;
        }

        public Nvml()
        {
            try
            {
                IntPtr lib = LoadNvml();
                if (lib == IntPtr.Zero) return;
                var init = Fn<FInit>(lib, "nvmlInit_v2", "nvmlInit");
                var count = Fn<FCount>(lib, "nvmlDeviceGetCount_v2", "nvmlDeviceGetCount");
                var handle = Fn<FHandle>(lib, "nvmlDeviceGetHandleByIndex_v2", "nvmlDeviceGetHandleByIndex");
                var name = Fn<FName>(lib, "nvmlDeviceGetName");
                if (init == null || count == null || handle == null || init() != Success) return;
                uint n;
                if (count(out n) != Success) return;
                for (uint i = 0; i < n; i++)
                {
                    IntPtr h;
                    if (handle(i, out h) != Success) continue;
                    var d = new Device { Handle = h };
                    var sb = new StringBuilder(96);
                    if (name != null && name(h, sb, 96) == Success) d.Name = sb.ToString();
                    d.Energy = Fn<FU64>(lib, "nvmlDeviceGetTotalEnergyConsumption");
                    d.Power = Fn<FU32>(lib, "nvmlDeviceGetPowerUsage");
                    d.PowerLimit = Fn<FU32>(lib, "nvmlDeviceGetPowerManagementLimit");
                    d.EnforcedLimit = Fn<FU32>(lib, "nvmlDeviceGetEnforcedPowerLimit");
                    d.PcieGen = Fn<FU32>(lib, "nvmlDeviceGetCurrPcieLinkGeneration");
                    d.PcieWidth = Fn<FU32>(lib, "nvmlDeviceGetCurrPcieLinkWidth");
                    d.PcieMaxGen = Fn<FU32>(lib, "nvmlDeviceGetMaxPcieLinkGeneration");
                    d.PcieMaxWidth = Fn<FU32>(lib, "nvmlDeviceGetMaxPcieLinkWidth");
                    d.Encoder = Fn<FUtil>(lib, "nvmlDeviceGetEncoderUtilization");
                    d.Decoder = Fn<FUtil>(lib, "nvmlDeviceGetDecoderUtilization");
                    // the *EventReasons name is the current one; an older driver exports the Throttle name
                    d.Throttle = Fn<FU64>(lib, "nvmlDeviceGetCurrentClocksEventReasons", "nvmlDeviceGetCurrentClocksThrottleReasons");
                    d.Compute = Fn<FProcs>(lib, "nvmlDeviceGetComputeRunningProcesses_v3");
                    d.Graphics = Fn<FProcs>(lib, "nvmlDeviceGetGraphicsRunningProcesses_v3");
                    _devices.Add(d);
                }
            }
            catch { _devices.Clear(); }
        }

        private static void Num(StringBuilder sb, ref bool first, string key, double v)
        {
            if (!first) sb.Append(',');
            first = false;
            sb.Append('"').Append(key).Append("\":").Append(v.ToString("0.###", CultureInfo.InvariantCulture));
        }

        private static void U32(StringBuilder sb, ref bool first, string key, FU32 f, IntPtr h)
        {
            uint v;
            if (f != null && f(h, out v) == Success) Num(sb, ref first, key, v);
        }

        // Sum of the memory NVML attributes to processes. False when the driver does not report it (on WDDM it often does not).
        private static bool ProcMem(FProcs f, IntPtr h, out ulong bytes, out uint procs)
        {
            bytes = 0; procs = 0;
            if (f == null) return false;
            uint count = 0;
            int r = f(h, ref count, null);
            if (r == Success && count == 0) return true;
            if (r != InsufficientSize && r != Success) return false;
            var infos = new ProcInfo[Math.Max(count + 8, 16)];
            count = (uint)infos.Length;
            if (f(h, ref count, infos) != Success) return false;
            procs = count;
            bool any = false;
            for (int i = 0; i < count; i++)
                if (infos[i].UsedGpuMemory != NotAvailable) { bytes += infos[i].UsedGpuMemory; any = true; }
            return any;
        }

        public void Dump(StringBuilder sb)
        {
            sb.Append('[');
            for (int i = 0; i < _devices.Count; i++)
            {
                Device d = _devices[i];
                if (i > 0) sb.Append(',');
                sb.Append('{');
                bool first = true;
                if (d.Name != null) { sb.Append("\"name\":"); HwSensors.Esc(sb, d.Name); first = false; }
                try
                {
                    ulong e; uint a, b;
                    if (d.Energy != null && d.Energy(d.Handle, out e) == Success) Num(sb, ref first, "energyMj", e);
                    U32(sb, ref first, "powerMw", d.Power, d.Handle);
                    U32(sb, ref first, "powerLimitMw", d.PowerLimit, d.Handle);
                    U32(sb, ref first, "enforcedLimitMw", d.EnforcedLimit, d.Handle);
                    U32(sb, ref first, "pcieGen", d.PcieGen, d.Handle);
                    U32(sb, ref first, "pcieWidth", d.PcieWidth, d.Handle);
                    U32(sb, ref first, "pcieMaxGen", d.PcieMaxGen, d.Handle);
                    U32(sb, ref first, "pcieMaxWidth", d.PcieMaxWidth, d.Handle);
                    if (d.Encoder != null && d.Encoder(d.Handle, out a, out b) == Success) Num(sb, ref first, "encoderPct", a);
                    if (d.Decoder != null && d.Decoder(d.Handle, out a, out b) == Success) Num(sb, ref first, "decoderPct", a);
                    if (d.Throttle != null && d.Throttle(d.Handle, out e) == Success) Num(sb, ref first, "throttle", e);
                    ulong bytes; uint procs;
                    if (ProcMem(d.Compute, d.Handle, out bytes, out procs)) { Num(sb, ref first, "computeMemMb", bytes / 1048576.0); Num(sb, ref first, "computeProcs", procs); }
                    if (ProcMem(d.Graphics, d.Handle, out bytes, out procs)) { Num(sb, ref first, "graphicsMemMb", bytes / 1048576.0); Num(sb, ref first, "graphicsProcs", procs); }
                }
                catch { }
                sb.Append('}');
            }
            sb.Append(']');
        }
    }

    // Per-connector input power on NVIDIA (PCIe slot 12 V, 12VHPWR/12V-2x6, 8-pin, 6-pin), read-only, through the
    // undocumented NVAPI power-monitor pair (GetInfo: channel table; GetStatus: per-channel samples). Interface facts
    // (query IDs, struct versions, offsets, rail codes, units) are corroborated by open-source NVAPI wrappers and were
    // verified against a shipping tool. Defensive by design: nvapi64.dll from System32 only, explicit size+version in
    // every struct, guard bytes after each buffer (an overrun disables the feature for good), 3 consecutive failures
    // disable it for the session, and every value is range- and consistency-checked. A rail the card does not sense
    // is simply absent: never a zero.
    internal sealed class NvRails
    {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr LoadLibraryExW(string path, IntPtr reserved, uint flags);
        [DllImport("kernel32.dll", CharSet = CharSet.Ansi, SetLastError = true)] private static extern IntPtr GetProcAddress(IntPtr module, string name);
        private const uint LoadLibrarySearchSystem32 = 0x800;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate IntPtr FQuery(uint id);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FInit();
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FEnum([Out] IntPtr[] handles, out int count);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl, CharSet = CharSet.Ansi)] private delegate int FName(IntPtr gpu, StringBuilder name);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FBuf(IntPtr gpu, IntPtr buffer);

        // NVAPI query-interface IDs (public ones from NVIDIA's nvapi_interface.h; the power-monitor pair is undocumented)
        private const uint IdInitialize = 0x0150E828, IdEnumPhysical = 0xE5AC921F, IdFullName = 0xCEEE8E9F;
        private const uint IdMonitorInfo = 0xC12EB19E, IdMonitorStatus = 0xF40238EF;

        // Channel table: two known versions share the same header and channel layout (v3 adds larger relation entries)
        private static readonly uint[] InfoVersions = { (3u << 16) | 0xCA8, (1u << 16) | 0xAA8 };
        private const uint StatusVersion = (1u << 16) | 0x59C;
        private const int InfoMask = 16, InfoChannels = 40, InfoStride = 60, InfoType = 12, InfoRail = 16;
        private const int StatusMask = 4, StatusBoard = 8, StatusChannels = 28, StatusStride = 44;
        private const int MaxChannels = 32, GuardLen = 64;
        private const byte GuardByte = 0x5C;

        // input rail codes → connector ids; anything else (outputs, internal, totals) is never shown as a connector
        private static string RailId(uint rail)
        {
            switch (rail)
            {
                case 255: return "PCIE";   // PCIe slot 12 V
                case 218: return "16PIN0"; // 12VHPWR / 12V-2x6
                case 250: return "8PIN0";
                case 251: return "8PIN1";
                case 252: return "6PIN0";
                case 253: return "6PIN1";
                default: return null;
            }
        }
        // channel kinds that carry a sensed value (summation of sensed inputs, sensor, client-aligned sensor). Estimated
        // and lookup-table channels are model outputs, not measurements.
        private static int TypeRank(uint type) { return type == 8 ? 3 : type == 6 ? 2 : type == 1 ? 1 : 0; }

        private sealed class Gpu
        {
            public IntPtr Handle; public string Name; public uint InfoVersion;
            public uint Mask; public readonly Dictionary<string, int> Channels = new Dictionary<string, int>(); public string State = "pending";
        }

        private readonly List<Gpu> _gpus = new List<Gpu>();
        private FBuf _info, _status;
        private int _failures;
        private bool _disabled;
        private string _why;
        public bool Present { get { return _gpus.Count > 0; } }

        public NvRails()
        {
            try
            {
                string path = Path.Combine(Environment.SystemDirectory, "nvapi64.dll");
                if (!File.Exists(path)) return;
                IntPtr lib = LoadLibraryExW(path, IntPtr.Zero, LoadLibrarySearchSystem32);
                if (lib == IntPtr.Zero) return;
                IntPtr qi = GetProcAddress(lib, "nvapi_QueryInterface");
                if (qi == IntPtr.Zero) return;
                var query = (FQuery)Marshal.GetDelegateForFunctionPointer(qi, typeof(FQuery));
                var init = Fn<FInit>(query, IdInitialize);
                var enumerate = Fn<FEnum>(query, IdEnumPhysical);
                var name = Fn<FName>(query, IdFullName);
                _info = Fn<FBuf>(query, IdMonitorInfo);
                _status = Fn<FBuf>(query, IdMonitorStatus);
                if (init == null || enumerate == null || init() != 0) return;
                var handles = new IntPtr[64];
                int count;
                if (enumerate(handles, out count) != 0) return;
                for (int i = 0; i < Math.Min(count, 64); i++)
                {
                    var g = new Gpu { Handle = handles[i] };
                    var sb = new StringBuilder(64);
                    if (name != null && name(handles[i], sb) == 0) g.Name = sb.ToString();
                    _gpus.Add(g);
                }
                if (_info == null || _status == null) { _disabled = true; _why = "not_exposed"; }
            }
            catch { _gpus.Clear(); }
        }

        private static T Fn<T>(FQuery query, uint id) where T : class
        {
            IntPtr p = query(id);
            return p == IntPtr.Zero ? null : Marshal.GetDelegateForFunctionPointer(p, typeof(T)) as T;
        }

        // One call into the driver with a version-stamped buffer and guard bytes after it. Returns the payload or null.
        private byte[] Call(FBuf fn, IntPtr gpu, uint version, uint mask, out int status)
        {
            int size = (int)(version & 0xFFFF);
            IntPtr mem = Marshal.AllocHGlobal(size + GuardLen);
            try
            {
                var init = new byte[size + GuardLen];
                for (int i = size; i < init.Length; i++) init[i] = GuardByte;
                BitConverter.GetBytes(version).CopyTo(init, 0);
                if (mask != 0) BitConverter.GetBytes(mask).CopyTo(init, StatusMask);
                Marshal.Copy(init, 0, mem, init.Length);
                status = fn(gpu, mem);
                var back = new byte[size + GuardLen];
                Marshal.Copy(mem, back, 0, back.Length);
                for (int i = size; i < back.Length; i++)
                    if (back[i] != GuardByte) { _disabled = true; _why = "overrun"; status = -1; return null; }
                if (status != 0) return null;
                var payload = new byte[size];
                Array.Copy(back, payload, size);
                return payload;
            }
            finally { Marshal.FreeHGlobal(mem); }
        }

        private static uint U32(byte[] b, int off) { return BitConverter.ToUInt32(b, off); }

        private void Fail(string why)
        {
            _why = why;
            if (++_failures >= 3) _disabled = true;
        }

        // Reads the channel table once per GPU: which channels are inputs we can name, and which version the driver takes.
        private bool Describe(Gpu g)
        {
            foreach (uint v in InfoVersions)
            {
                int st;
                byte[] info = Call(_info, g.Handle, v, 0, out st);
                if (_disabled) return false;
                if (info == null) continue;
                if (U32(info, 0) != v) continue;
                g.InfoVersion = v;
                g.Mask = U32(info, InfoMask);
                var best = new Dictionary<string, int>();
                var rank = new Dictionary<string, int>();
                var ambiguous = new HashSet<string>();
                for (int c = 0; c < MaxChannels; c++)
                {
                    if ((g.Mask & (1u << c)) == 0) continue;
                    int o = InfoChannels + c * InfoStride;
                    uint type = U32(info, o + InfoType), rail = U32(info, o + InfoRail);
                    string id = RailId(rail);
                    int r = TypeRank(type);
                    if (id == null || r == 0) continue;
                    int prev;
                    if (!rank.TryGetValue(id, out prev) || r > prev) { rank[id] = r; best[id] = c; ambiguous.Remove(id); }
                    else if (r == prev) ambiguous.Add(id); // two channels of the same kind claim one connector: unreadable
                }
                foreach (var kv in best) if (!ambiguous.Contains(kv.Key)) g.Channels[kv.Key] = kv.Value;
                g.State = g.Channels.Count > 0 ? "ok" : "no_rails";
                return true;
            }
            g.State = "unsupported";
            return false;
        }

        private static string F(double v) { return v.ToString("0.###", CultureInfo.InvariantCulture); }

        // {"name":..,"state":"ok|no_rails|unsupported|disabled","boardW":..,"rails":[{"id","w","v","a"}]}
        public void Dump(StringBuilder sb)
        {
            sb.Append('[');
            for (int i = 0; i < _gpus.Count; i++)
            {
                Gpu g = _gpus[i];
                if (i > 0) sb.Append(',');
                sb.Append("{\"name\":"); HwSensors.Esc(sb, g.Name ?? "");
                var rails = new StringBuilder();
                double? board = null;
                try
                {
                    if (!_disabled && g.State == "pending" && !Describe(g) && !_disabled) Fail("info");
                    if (!_disabled && g.State == "ok")
                    {
                        int st;
                        byte[] s = Call(_status, g.Handle, StatusVersion, g.Mask, out st);
                        if (s == null || U32(s, 0) != StatusVersion) { if (!_disabled) Fail("status " + st); }
                        else
                        {
                            _failures = 0;
                            uint returned = U32(s, StatusMask);
                            uint boardMw = U32(s, StatusBoard);
                            if (boardMw > 0 && boardMw <= 3000000) board = boardMw / 1000.0;
                            bool firstRail = true;
                            foreach (var kv in g.Channels)
                            {
                                if ((returned & (1u << kv.Value)) == 0) continue;
                                int o = StatusChannels + kv.Value * StatusStride;
                                uint mw = U32(s, o), ma = U32(s, o + 12), uv = U32(s, o + 16);
                                double? w = mw != uint.MaxValue && mw <= 900000 ? mw / 1000.0 : (double?)null;
                                double? a = ma != uint.MaxValue && ma <= 80000 ? ma / 1000.0 : (double?)null;
                                double? v = uv != uint.MaxValue && uv > 0 && uv <= 30000000 ? uv / 1e6 : (double?)null;
                                string flag = null;
                                // a sensed 12 V input reads well above 0 V; W must agree with V x A (shunt + ADC rounding)
                                if (v.HasValue && v.Value < 1.0) { v = null; flag = "v_range"; }
                                if (w.HasValue && v.HasValue && a.HasValue)
                                {
                                    double va = v.Value * a.Value;
                                    if (Math.Abs(w.Value - va) > Math.Max(3.0, 0.15 * Math.Max(w.Value, va))) { w = null; a = null; flag = "w_va"; }
                                }
                                if (!w.HasValue && !v.HasValue && !a.HasValue && flag == null) continue;
                                rails.Append(firstRail ? "" : ",").Append("{\"id\":\"").Append(kv.Key).Append('"');
                                firstRail = false;
                                if (w.HasValue) rails.Append(",\"w\":").Append(F(w.Value));
                                if (v.HasValue) rails.Append(",\"v\":").Append(F(v.Value));
                                if (a.HasValue) rails.Append(",\"a\":").Append(F(a.Value));
                                if (flag != null) rails.Append(",\"bad\":\"").Append(flag).Append('"');
                                rails.Append('}');
                            }
                        }
                    }
                }
                catch (Exception ex) { Fail(ex.GetType().Name); }
                sb.Append(",\"state\":\"").Append(_disabled ? "disabled" : g.State).Append('"');
                if (_disabled && _why != null) { sb.Append(",\"why\":"); HwSensors.Esc(sb, _why); }
                if (board.HasValue) sb.Append(",\"boardW\":").Append(F(board.Value));
                sb.Append(",\"rails\":[").Append(rails).Append("]}");
            }
            sb.Append(']');
        }

        // Diagnostic: the raw channel table and one status sample, for verifying a new card. Read-only.
        public void Probe(TextWriter o)
        {
            if (_info == null || _status == null) { o.WriteLine("power-monitor query not exposed by this driver"); return; }
            foreach (Gpu g in _gpus)
            {
                o.WriteLine("gpu: " + g.Name + "  disabled=" + _disabled + " why=" + _why);
                foreach (uint v in InfoVersions)
                {
                    int st;
                    byte[] info = Call(_info, g.Handle, v, 0, out st);
                    o.WriteLine(string.Format("  info v=0x{0:X} status={1} {2}", v, st, info == null ? "(none)" : ""));
                    if (info == null) continue;
                    uint mask = U32(info, InfoMask);
                    o.WriteLine(string.Format("  supported={0} mask=0x{1:X8}", info[4], mask));
                    for (int c = 0; c < MaxChannels; c++)
                        if ((mask & (1u << c)) != 0)
                        {
                            int off = InfoChannels + c * InfoStride;
                            o.WriteLine(string.Format("    ch{0,2} type={1} rail={2} -> {3}", c, U32(info, off + InfoType), U32(info, off + InfoRail), RailId(U32(info, off + InfoRail)) ?? "-"));
                        }
                    byte[] s = Call(_status, g.Handle, StatusVersion, mask, out st);
                    o.WriteLine(string.Format("  status call={0} {1}", st, s == null ? "(none)" : ""));
                    if (s != null)
                    {
                        uint rm = U32(s, StatusMask);
                        o.WriteLine(string.Format("  returned=0x{0:X8} board_mW={1}", rm, U32(s, StatusBoard)));
                        for (int c = 0; c < MaxChannels; c++)
                            if ((rm & (1u << c)) != 0)
                            {
                                int off = StatusChannels + c * StatusStride;
                                o.WriteLine(string.Format("    ch{0,2} mW={1} min={2} max={3} mA={4} uV={5}", c, U32(s, off), U32(s, off + 4), U32(s, off + 8), U32(s, off + 12), U32(s, off + 16)));
                            }
                    }
                    break;
                }
            }
        }
    }

    public static class HwSensors
    {
        internal static void Esc(StringBuilder sb, string s)
        {
            sb.Append('"');
            foreach (char c in s ?? "")
            {
                if (c == '"' || c == '\\') sb.Append('\\').Append(c);
                else if (c < 0x20) sb.Append(' ');
                else sb.Append(c);
            }
            sb.Append('"');
        }

        private static bool PawnIoInstalled()
        {
            using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PawnIO"))
                return k != null;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr CreateFileW(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
        [DllImport("kernel32.dll")] private static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32.dll")] private static extern bool GetDevicePowerState(IntPtr handle, out bool on);

        [DllImport("kernel32.dll")] private static extern IntPtr GetCurrentProcess();
        [DllImport("kernel32.dll")] private static extern bool IsWow64Process2(IntPtr process, out ushort processMachine, out ushort nativeMachine);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr OpenSCManagerW(string machine, string database, uint access);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr OpenServiceW(IntPtr manager, string name, uint access);
        [DllImport("advapi32.dll")] private static extern bool QueryServiceStatus(IntPtr service, out ServiceStatus status);
        [DllImport("advapi32.dll")] private static extern bool CloseServiceHandle(IntPtr handle);
        [StructLayout(LayoutKind.Sequential)] private struct ServiceStatus { public uint Type, State, Accepted, ExitCode, SpecificExitCode, CheckPoint, WaitHint; }

        // LHM's modules read x86 registers and chips: on an ARM processor the driver has nothing to offer them, although it exists for ARM64
        private static bool Arm()
        {
            try
            {
                ushort process, machine;
                return IsWow64Process2(GetCurrentProcess(), out process, out machine) && machine == 0xAA64;
            }
            catch (EntryPointNotFoundException) { return false; } // older than Windows 10 1511: no ARM64 either
        }

        // The INF of PawnIO asks for build 17763 (Windows 10 1809). Environment.OSVersion lies to a program without a manifest.
        private static bool OldWindows()
        {
            try
            {
                using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion"))
                {
                    int build;
                    return k != null && int.TryParse(k.GetValue("CurrentBuildNumber") as string, out build) && build < 17763;
                }
            }
            catch { return false; }
        }

        // Why the service manager says the driver is not running: its exit code, 1058 when somebody disabled it, 0 for nothing to say
        private static int ServiceError()
        {
            try
            {
                IntPtr manager = OpenSCManagerW(null, null, 1);
                if (manager == IntPtr.Zero) return 0;
                try
                {
                    IntPtr service = OpenServiceW(manager, "PawnIO", 4);
                    if (service == IntPtr.Zero) return 0;
                    try
                    {
                        ServiceStatus s;
                        if (!QueryServiceStatus(service, out s) || s.State == 4) return 0; // 4: running
                        using (RegistryKey k = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PawnIO"))
                            if (k != null && Convert.ToInt32(k.GetValue("Start", 3)) == 4) return 1058;
                        return s.ExitCode == 1077 ? 0 : (int)s.ExitCode; // 1077: nobody tried to start it
                    }
                    finally { CloseServiceHandle(service); }
                }
                finally { CloseServiceHandle(manager); }
            }
            catch { return 0; }
        }

        // Opens the device the way LibreHardwareMonitor 0.9.6 does (PawnIo.cs: this path, access 3, share 3) and closes it at once.
        // Only SYSTEM and administrators may open it (INF of PawnIO), so a refusal to anybody else says nothing against it.
        private static string ProbeDriver(bool admin, out int error)
        {
            error = 0;
            if (Arm()) return "unsupported";
            IntPtr h = CreateFileW(@"\\?\GLOBALROOT\Device\PawnIO", 3, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
            if (h != new IntPtr(-1)) { CloseHandle(h); return "ok"; }
            error = Marshal.GetLastWin32Error();
            if (error == 5 && !admin) { error = 0; return "ok"; }
            if (OldWindows()) return "unsupported";
            if (!PawnIoInstalled()) return "missing";
            int why = ServiceError();
            if (why != 0) error = why;
            return "blocked";
        }

        private static void DriverFields(StringBuilder sb, string driver, int error)
        {
            sb.Append(",\"driver\":\"").Append(driver).Append('"');
            if (error != 0) sb.Append(",\"driverError\":").Append((uint)error);
        }

        private static bool lean;
        // the clock of Windows may be set back in the middle: this one only goes on, also while the PC sleeps
        private static readonly System.Diagnostics.Stopwatch running = System.Diagnostics.Stopwatch.StartNew();
        private static DateTime Now { get { return new DateTime(2000, 1, 1) + running.Elapsed; } }
        private static readonly Dictionary<string, DateTime> asked = new Dictionary<string, DateTime>();

        private static bool Asleep(string drive)
        {
            IntPtr h = CreateFileW(@"\\.\PhysicalDrive" + drive, 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
            if (h == new IntPtr(-1)) return false;
            bool on;
            bool said = GetDevicePowerState(h, out on);
            CloseHandle(h);
            return said && !on;
        }

        private static void Dump(StringBuilder sb, IHardware hw, ref bool first, bool slowTick)
        {
            if (lean && hw.HardwareType == HardwareType.Storage)
            {
                string id = hw.Identifier.ToString(); // "/nvme/0", "/ssd/1", "/hdd/2": the number is the one of Windows
                if (Asleep(id.Substring(id.LastIndexOf('/') + 1))) return;
                DateTime at;
                if (!slowTick || (!id.StartsWith("/nvme") && asked.TryGetValue(id, out at) && Now - at < TimeSpan.FromMinutes(1))) slowTick = false;
                else asked[id] = Now;
            }
            // Disks (SMART) and memory modules change slowly: refreshed every 5th sample, last values reused between.
            bool slow = hw.HardwareType == HardwareType.Storage || hw.HardwareType == HardwareType.Memory;
            if (!slow || slowTick) hw.Update();
            if (!first) sb.Append(',');
            first = false;
            sb.Append("{\"kind\":");
            Esc(sb, hw.HardwareType.ToString());
            sb.Append(",\"name\":");
            Esc(sb, hw.Name);
            sb.Append(",\"s\":[");
            bool fs = true;
            foreach (ISensor s in hw.Sensors)
            {
                if (!s.Value.HasValue || float.IsNaN(s.Value.Value) || float.IsInfinity(s.Value.Value)) continue;
                if (!fs) sb.Append(',');
                fs = false;
                sb.Append('[');
                Esc(sb, s.SensorType.ToString());
                sb.Append(',');
                Esc(sb, s.Name);
                sb.Append(',').Append(s.Value.Value.ToString("0.###", CultureInfo.InvariantCulture)).Append(']');
            }
            sb.Append("]}");
            foreach (IHardware sub in hw.SubHardware) Dump(sb, sub, ref first, slowTick);
        }

        // The fan headers of the motherboard and of fan controllers. "fan <id> <percent>" and "fan <id> auto" come through stdin;
        // the app says them again with every sample, and a header nobody speaks for goes back to the firmware, as all of them
        // do when the loop ends.
        private static readonly Dictionary<string, string> orders = new Dictionary<string, string>();
        private static readonly Dictionary<string, DateTime> held = new Dictionary<string, DateTime>();
        // Held by a helper that was ended by force since Windows started: what the library takes for the "default" of these is the
        // speed we had written, so they never go back to it. Nobody looking: the most.
        private static readonly HashSet<string> lost = new HashSet<string>();
        private static readonly TimeSpan Silence = TimeSpan.FromSeconds(12);
        private static readonly object chip = new object();
        private static volatile List<ISensor> headers = new List<ISensor>();
        private static int quiet;
        private static Mutex isa;
        // It goes away when Windows restarts, which is when the firmware sets the chip up again.
        private const string Marks = @"SOFTWARE\DarkHubFans";

        private static void Mark(string id, bool on)
        {
            try
            {
                using (var k = Microsoft.Win32.Registry.LocalMachine.CreateSubKey(Marks, Microsoft.Win32.RegistryKeyPermissionCheck.ReadWriteSubTree, Microsoft.Win32.RegistryOptions.Volatile))
                {
                    if (on) k.SetValue(id, 1); else k.DeleteValue(id, false);
                }
            }
            catch { }
        }

        private static void ReadMarks()
        {
            try { using (var k = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(Marks)) if (k != null) foreach (string n in k.GetValueNames()) lost.Add(n); }
            catch { }
        }

        // The library gives a write up without a word when another monitor has the bus for more than 10 ms, and it never repeats an
        // equal value. With the bus already ours (the lock counts by thread) its own wait never fails.
        private static bool TakeBus()
        {
            const string name = @"Global\Access_ISABUS.HTP.Method";
            try
            {
                if (isa == null)
                {
                    try { isa = new Mutex(false, name); }
                    catch (UnauthorizedAccessException) { isa = Mutex.OpenExisting(name, System.Security.AccessControl.MutexRights.Synchronize | System.Security.AccessControl.MutexRights.Modify); }
                }
                return isa.WaitOne(2000);
            }
            catch (AbandonedMutexException) { return true; }
            catch (Exception ex) { Console.Error.WriteLine("bus: " + ex.GetType().Name); return false; }
        }

        private static void Write(ISensor s, float v)
        {
            s.Control.SetSoftware(Math.Max(s.Control.MinSoftwareValue, Math.Min(s.Control.MaxSoftwareValue, Math.Max(0, Math.Min(100, v)))));
        }

        // Only with the bus.
        private static void GiveBack(ISensor s, string id)
        {
            if (lost.Contains(id)) { Write(s, 100); held.Remove(id); return; }
            s.Control.SetDefault();
            held.Remove(id);
            Mark(id, false);
        }

        // Nobody reads the temperatures any more: every fan that is ours goes to its most.
        private static void Most()
        {
            if (!Monitor.TryEnter(chip, 2000)) return;
            try
            {
                if (held.Count == 0 || !TakeBus()) return;
                try { foreach (ISensor s in headers) if (held.ContainsKey(s.Identifier.ToString())) try { Write(s, 100); } catch { } }
                finally { isa.ReleaseMutex(); }
            }
            finally { Monitor.Exit(chip); }
        }

        private static void ReturnAll()
        {
            lock (chip)
            {
                if (held.Count == 0) return;
                bool bus = false;
                for (int i = 0; i < 4 && !bus; i++) bus = TakeBus();
                if (!bus) return; // the mark stays: the next one knows
                try { foreach (ISensor s in headers) { string id = s.Identifier.ToString(); if (held.ContainsKey(id)) try { GiveBack(s, id); } catch { } } }
                finally { isa.ReleaseMutex(); }
            }
        }

        private static void Controls(IHardware hw, List<ISensor> into)
        {
            if (hw.HardwareType != HardwareType.GpuNvidia && hw.HardwareType != HardwareType.GpuAmd && hw.HardwareType != HardwareType.GpuIntel)
                foreach (ISensor s in hw.Sensors) if (s.SensorType == SensorType.Control && s.Control != null) into.Add(s);
            foreach (IHardware sub in hw.SubHardware) Controls(sub, into);
        }

        private static List<ISensor> Controls(Computer computer)
        {
            var l = new List<ISensor>();
            foreach (IHardware hw in computer.Hardware) Controls(hw, l);
            return l;
        }

        private static void Obey(List<ISensor> controls)
        {
            lock (chip)
            {
                var now = Now;
                var todo = new Dictionary<string, string>();
                // also after the PC slept: the chip may have forgotten what it was told
                foreach (var h in held) if (now - h.Value >= Silence) todo[h.Key] = "auto";
                bool any = todo.Count > 0;
                lock (orders) any |= orders.Count > 0;
                if (!any || !TakeBus()) return; // the orders wait for the next time
                try
                {
                    foreach (ISensor s in controls)
                    {
                        string id = s.Identifier.ToString();
                        string was, order;
                        bool old = todo.TryGetValue(id, out was);
                        lock (orders) { if (orders.TryGetValue(id, out order)) orders.Remove(id); }
                        try
                        {
                            int v;
                            if (old) GiveBack(s, id);
                            if (order == "auto") GiveBack(s, id);
                            else if (order != null && int.TryParse(order, out v))
                            {
                                if (!held.ContainsKey(id)) Mark(id, true);
                                held[id] = now;
                                Write(s, v);
                            }
                        }
                        catch (Exception ex) { Console.Error.WriteLine("fan: " + ex.GetType().Name); }
                    }
                }
                finally { isa.ReleaseMutex(); }
                lock (orders) orders.Clear(); // of headers that are not there
            }
        }

        private static void DumpControls(StringBuilder sb, List<ISensor> controls)
        {
            bool first = true;
            foreach (ISensor s in controls)
            {
                sb.Append(first ? "{\"id\":" : ",{\"id\":");
                first = false;
                Esc(sb, s.Identifier.ToString());
                sb.Append(",\"hw\":");
                Esc(sb, s.Hardware.Name);
                sb.Append(",\"name\":");
                Esc(sb, s.Name);
                if (s.Value.HasValue && !float.IsNaN(s.Value.Value)) sb.Append(",\"pct\":").Append(s.Value.Value.ToString("0.#", CultureInfo.InvariantCulture));
                // the tachometer of a header has the same number as its control
                foreach (ISensor f in s.Hardware.Sensors)
                    if (f.SensorType == SensorType.Fan && f.Index == s.Index)
                    {
                        sb.Append(",\"fan\":");
                        Esc(sb, f.Name);
                        if (f.Value.HasValue && !float.IsNaN(f.Value.Value)) sb.Append(",\"rpm\":").Append(f.Value.Value.ToString("0", CultureInfo.InvariantCulture));
                        break;
                    }
                sb.Append(",\"held\":").Append(held.ContainsKey(s.Identifier.ToString()) ? "true" : "false").Append(lost.Contains(s.Identifier.ToString()) ? ",\"lost\":true}" : "}");
            }
        }

        // PawnIO only answers elevated callers: without admin LHM returns placeholders for CPU and Super I/O.
        private static bool IsAdmin()
        {
            try { return new System.Security.Principal.WindowsPrincipal(System.Security.Principal.WindowsIdentity.GetCurrent()).IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator); }
            catch { return false; }
        }

        // SMBIOS memory modules (Win32_PhysicalMemory), read once: they do not change while the PC runs. ConfiguredClockSpeed
        // is the speed the modules run at (MT/s on DDR, despite the name) and Speed the rated one. Both come from firmware
        // tables, not from a live counter, so the app marks them as derived.
        private static string ReadSmbios()
        {
            try
            {
                double cfg = 0, rated = 0; int modules = 0; string type = null;
                using (var q = new System.Management.ManagementObjectSearcher("SELECT ConfiguredClockSpeed, Speed, SMBIOSMemoryType FROM Win32_PhysicalMemory"))
                    foreach (System.Management.ManagementBaseObject m in q.Get())
                    {
                        modules++;
                        object c = m["ConfiguredClockSpeed"], s = m["Speed"], t = m["SMBIOSMemoryType"];
                        if (c != null && Convert.ToDouble(c) > cfg) cfg = Convert.ToDouble(c);
                        if (s != null && Convert.ToDouble(s) > rated) rated = Convert.ToDouble(s);
                        if (t != null)
                        {
                            int code = Convert.ToInt32(t);
                            type = code == 34 ? "DDR5" : code == 26 ? "DDR4" : code == 24 ? "DDR3" : code == 35 ? "LPDDR5" : code == 30 ? "LPDDR4" : code == 29 ? "LPDDR3" : type;
                        }
                    }
                if (modules == 0) return null;
                var sb = new StringBuilder("{\"modules\":" + modules);
                if (cfg > 0) sb.Append(",\"ramMts\":").Append(cfg.ToString("0", CultureInfo.InvariantCulture));
                if (rated > 0) sb.Append(",\"ramRatedMts\":").Append(rated.ToString("0", CultureInfo.InvariantCulture));
                if (type != null) sb.Append(",\"ramType\":\"").Append(type).Append('"');
                return sb.Append('}').ToString();
            }
            catch { return null; }
        }

        // Gigabits of one die, by the low bits of byte 4 of the SPD (JEDEC 21-C annex L for DDR4, JESD400-5 for DDR5).
        private static readonly double[] Ddr4Gb = { 0.25, 0.5, 1, 2, 4, 8, 16, 32, 12, 24 };
        private static readonly double[] Ddr5Gb = { 0, 4, 8, 12, 16, 24, 32, 48, 64 };

        // LHM opens PawnIO and the SMBus (the same way it reads the temperature of the modules); this only asks for more bytes.
        private static int Memory()
        {
            Console.OutputEncoding = new UTF8Encoding(false);
            var sb = new StringBuilder("{\"type\":\"spd\"");
            bool admin = IsAdmin();
            int error;
            string driver = ProbeDriver(admin, out error);
            sb.Append(",\"pawnio\":").Append(PawnIoInstalled() ? "true" : "false").Append(",\"admin\":").Append(admin ? "true" : "false");
            DriverFields(sb, driver, error);
            sb.Append(",\"modules\":[");
            // the firmware says which kind it is: a module is never asked in the way of the other kind
            string kind = ReadSmbios() ?? "";
            bool five = kind.Contains("\"DDR5\"");
            if (!five && !kind.Contains("\"DDR4\"")) { Console.WriteLine(sb.Append("]}").ToString()); return 0; }
            var computer = new Computer { IsMemoryEnabled = true };
            try
            {
                computer.Open();
                if (SMBusManager.RegisteredSMBuses.Count == 0) SMBusManager.DetectSMBuses();
                bool first = true;
                foreach (SMBusInterface bus in SMBusManager.RegisteredSMBuses)
                    for (byte at = 0x50; at <= 0x57; at++)
                    {
                        try
                        {
                            var d = new SPDDetector(bus, at, five ? SPDMemoryType.SPD_DDR5_SDRAM : SPDMemoryType.SPD_DDR4_SDRAM);
                            if (!d.IsValid || d.Accessor == null) continue;
                            SPDAccessor a = d.Accessor;
                            string part = (a.ModulePartNumber() ?? "").Trim('\0', ' ');
                            double[] table = five ? Ddr5Gb : Ddr4Gb;
                            int density = a.At(4) & (five ? 0x1F : 0x0F);
                            // both from the block of the maker: DDR4 bytes 350 to 352, DDR5 bytes 552 to 554
                            byte bank = a.DRAMManufacturerContinuationCode(), id = a.DRAMManufacturerIDCode();
                            byte stepping = a.At((ushort)(five ? 554 : 352));
                            sb.Append(first ? "" : ",").Append("{\"at\":").Append(at).Append(",\"kind\":\"").Append(five ? "DDR5" : "DDR4").Append("\",\"part\":");
                            first = false;
                            Esc(sb, part);
                            sb.Append(",\"dram\":");
                            Esc(sb, a.GetDRAMManufacturerString());
                            sb.Append(",\"id\":\"").Append(bank.ToString("X2")).Append(id.ToString("X2")).Append('"');
                            if (density < table.Length && table[density] > 0) sb.Append(",\"gb\":").Append(table[density].ToString(CultureInfo.InvariantCulture));
                            sb.Append(",\"stepping\":").Append(stepping).Append('}');
                        }
                        catch (Exception ex) { Console.Error.WriteLine("0x" + at.ToString("X2") + ": " + ex.GetType().Name); }
                    }
            }
            catch (Exception ex) { Console.Error.WriteLine("memory: " + ex.GetType().Name + " " + ex.Message); }
            finally { try { computer.Close(); } catch { } }
            Console.WriteLine(sb.Append("]}").ToString());
            return 0;
        }

        public static int Main(string[] args)
        {
            if (args.Length > 0 && args[0] == "--memory") return Memory();
            if (args.Length > 0 && args[0] == "--probe-rails")
            {
                // read-only diagnostic of the NVIDIA per-connector power query; no LHM, no loop
                var probe = new NvRails();
                if (!probe.Present) Console.WriteLine("no NVIDIA GPU through NVAPI");
                else probe.Probe(Console.Out);
                return 0;
            }
            int interval = 1000;
            if (args.Length > 0) int.TryParse(args[0], out interval);
            interval = Math.Max(250, Math.Min(10000, interval));
            lean = args.Length > 1 && args[1] == "lean";
            Console.OutputEncoding = new UTF8Encoding(false);

            // The parent closing our stdin (or dying) ends the loop: no orphaned sensor process.
            // EOF only signals the main loop, which then calls computer.Close() (releases the global SMBus/ISA/PCI
            // mutexes and the driver). The hard exit is a last resort if Close() hangs.
            var stdinClosed = new ManualResetEvent(false);
            var paced = new AutoResetEvent(false);
            var told = new AutoResetEvent(false);
            var stdinWatcher = new Thread(() =>
            {
                try
                {
                    string line;
                    while ((line = Console.In.ReadLine()) != null)
                    {
                        int ms;
                        string[] p = line.Split(' ');
                        if (p.Length == 3 && p[0] == "fan") { lock (orders) { if (orders.Count < 256) orders[p[1]] = p[2]; } told.Set(); continue; }
                        if (!int.TryParse(line, out ms)) continue;
                        interval = Math.Max(250, Math.Min(10000, ms));
                        paced.Set();
                    }
                }
                catch { }
                stdinClosed.Set();
                Thread.Sleep(15000);
                Most();
                Environment.Exit(0);
            }) { IsBackground = true };
            stdinWatcher.Start();
            var done = new ManualResetEvent(false);
            if (lean)
            {
                // signing out ends the programs without closing their input
                try { Microsoft.Win32.SystemEvents.SessionEnding += (o, e) => { stdinClosed.Set(); done.WaitOne(4000); }; } catch { }
                // a disk or a driver that does not answer holds the loop. It counts its own turns: a PC that slept is not a loop that stopped
                new Thread(() => { while (true) { Thread.Sleep(1000); if (Interlocked.Increment(ref quiet) > 15) { Most(); quiet = 0; } } }) { IsBackground = true }.Start();
                ReadMarks();
            }

            var computer = new Computer
            {
                IsCpuEnabled = true,
                IsGpuEnabled = true,
                IsMotherboardEnabled = true,
                IsMemoryEnabled = true,
                IsStorageEnabled = true,
                IsControllerEnabled = true
            };
            bool admin = IsAdmin();
            // looked at before Open: what opens only after it must count as a change, because the library did not get it
            int driverError;
            string driver = ProbeDriver(admin, out driverError);
            var looked = Now;
            try { computer.Open(); }
            catch (Exception ex) { Console.Error.WriteLine("open failed: " + ex.Message); return 1; }

            bool pawnio = PawnIoInstalled();
            var nvml = lean ? null : new Nvml();
            // the NVAPI rail query only ever runs when LHM found an NVIDIA GPU
            bool hasNvidia = false;
            foreach (IHardware h in computer.Hardware) if (h.HardwareType == HardwareType.GpuNvidia) hasNvidia = true;
            NvRails rails = null;
            if (hasNvidia) { try { rails = new NvRails(); } catch { rails = null; } }
            string smbios = lean ? null : ReadSmbios();
            var sb = new StringBuilder(32 * 1024);
            var stdout = Console.Out;
            long tick = 0;
            try
            {
            while (!stdinClosed.WaitOne(0))
            {
                bool slowTick = tick++ % 5 == 0;
                sb.Clear();
                sb.Append("{\"type\":\"lhm\",\"t\":").Append((long)(DateTime.UtcNow - new DateTime(1970, 1, 1)).TotalMilliseconds);
                sb.Append(",\"pawnio\":").Append(pawnio ? "true" : "false").Append(",\"admin\":").Append(admin ? "true" : "false");
                if (Now - looked >= TimeSpan.FromSeconds(5)) { driver = ProbeDriver(admin, out driverError); looked = Now; }
                DriverFields(sb, driver, driverError);
                sb.Append(",\"hw\":[");
                bool first = true;
                foreach (IHardware hw in computer.Hardware)
                {
                    try { Dump(sb, hw, ref first, slowTick); } catch { }
                }
                sb.Append(']');
                if (lean)
                {
                    var controls = Controls(computer);
                    headers = controls;
                    quiet = 0;
                    // before anybody asks
                    if (tick == 1) foreach (string id in lost) lock (orders) if (!orders.ContainsKey(id)) orders[id] = "auto";
                    try { Obey(controls); sb.Append(",\"ctl\":["); DumpControls(sb, controls); sb.Append(']'); } catch (Exception ex) { Console.Error.WriteLine("fans: " + ex.GetType().Name); break; }
                }
                if (nvml != null && nvml.Ok) { sb.Append(",\"nvml\":"); try { nvml.Dump(sb); } catch { sb.Append("[]"); } }
                if (rails != null && rails.Present)
                {
                    var rb = new StringBuilder();
                    try { rails.Dump(rb); sb.Append(",\"nvrails\":").Append(rb); } catch { }
                }
                if (smbios != null) sb.Append(",\"smbios\":").Append(smbios);
                sb.Append('}');
                try { stdout.WriteLine(sb.ToString()); stdout.Flush(); }
                catch (IOException) { break; }
                bool over = false;
                var until = Now.AddMilliseconds(interval);
                while (true)
                {
                    int left = (int)Math.Max(0, Math.Min(interval, (until - Now).TotalMilliseconds));
                    int woke = WaitHandle.WaitAny(new WaitHandle[] { stdinClosed, paced, told }, left);
                    if (woke == 2) { try { Obey(headers); } catch { } continue; }
                    over = woke == 0;
                    break;
                }
                if (over) break;
            }
            }
            finally
            {
                try { ReturnAll(); } catch { }
                // closing would put the wrong "default" on the lost ones
                if (lost.Count == 0) try { computer.Close(); } catch { }
                done.Set();
            }
            return 0;
        }
    }
}
