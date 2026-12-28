// A driver of paper: the control library of Intel with an Arc in it, built over the header of Intel so that the structures
// are theirs and not ours. It exists because no PC here has an Arc. How to build it: `build.ps1`.
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>
#include "igcl_api.h"
#define OUT __declspec(dllexport)

// An Arc B: voltage and power in percent, and a memory that is counted in Gbps. An Arc A: volts and milliwatts, and no memory
enum { ARC_B, ARC_A };
static int kind = ARC_B, how = 0, asleep = 0, jumps = 0;
// what real drivers do: BARE has no reset of everything; ASLEEP answers only at the third time; LATER changes the memory at the
// next start; STUCK refuses the fans; ZERO says 0 for a power without a limit; BACK takes back what it is given; LOST was changed
// by an update; FIRST only knows version 1.0 of the library; BLIND cannot read its memory, nor DUMB its fans
enum { BARE = 1, ASLEEP = 2, LATER = 4, STUCK = 8, ZERO = 16, BACK = 32, LOST = 64, FIRST = 128, BLIND = 256, DUMB = 512 };
static double core = 0, volts = 0, memory = 19, power = 100, pending = 19;
#define SLEEPS if (how & ASLEEP && asleep++ % 3 < 2) return CTL_RESULT_ERROR_DEVICE_UNAVAILABLE
static double normal(void) { return kind == ARC_A ? 190000 : 100; }
static int waiver = 0, mode = CTL_FAN_SPEED_MODE_DEFAULT;
static ctl_fan_speed_table_t table;
OUT void paper_fans(void) { mode = CTL_FAN_SPEED_MODE_TABLE; }
OUT double paper_get(int n) { double v[] = {core, volts, memory, power, waiver, mode, table.numPoints, table.table[4].temperature, table.table[4].speed.speed, pending, jumps}; return v[n]; }
/// The sizes that the compiler of the header gives, for the ones of `intel.rs`.
OUT uint32_t paper_size(int n) {
    uint32_t v[] = {sizeof(ctl_init_args_t), sizeof(ctl_device_adapter_properties_t), sizeof(ctl_oc_control_info_t), sizeof(ctl_oc_properties_t), sizeof(ctl_fan_speed_t), sizeof(ctl_fan_temp_speed_t), sizeof(ctl_fan_speed_table_t), sizeof(ctl_fan_properties_t), sizeof(ctl_fan_config_t),
        offsetof(ctl_device_adapter_properties_t, pci_vendor_id), offsetof(ctl_device_adapter_properties_t, name), offsetof(ctl_device_adapter_properties_t, adapter_bdf), offsetof(ctl_oc_properties_t, vramMemSpeedLimit), offsetof(ctl_fan_config_t, speedTable), offsetof(ctl_init_args_t, flags)};
    return v[n];
}
OUT void paper_how(int h) { how = h; }
OUT void paper_be(int k, int h) { kind = k; how = h; asleep = jumps = waiver = 0; core = volts = 0; memory = pending = 19; power = h & ZERO ? 0 : normal(); mode = CTL_FAN_SPEED_MODE_DEFAULT; }
#define H ((void*)0x10)
#define CHECK(p, T, v) if ((p)->Size != sizeof(T) || (p)->Version > (v)) return CTL_RESULT_ERROR_UNSUPPORTED_VERSION

OUT ctl_result_t CTL_APICALL ctlInit(ctl_init_args_t* a, ctl_api_handle_t* o) { CHECK(a, ctl_init_args_t, 0); if (how & FIRST && a->AppVersion != CTL_MAKE_VERSION(1, 0)) return CTL_RESULT_ERROR_UNSUPPORTED_VERSION; if (how & FIRST) { *o = (void*)0x1; return CTL_RESULT_SUCCESS; } how &= ~LOST; if (a->AppVersion != CTL_IMPL_VERSION || a->flags != CTL_INIT_FLAG_USE_LEVEL_ZERO) return CTL_RESULT_ERROR_INVALID_ARGUMENT; *o = (void*)0x1; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlEnumerateDevices(ctl_api_handle_t a, uint32_t* n, ctl_device_adapter_handle_t* o) { if (how & LOST) return CTL_RESULT_ERROR_DEVICE_LOST; if (a != (void*)0x1) return CTL_RESULT_ERROR_INVALID_NULL_HANDLE; if (o && *n) o[0] = H; *n = 1; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlGetDeviceProperties(ctl_device_adapter_handle_t h, ctl_device_adapter_properties_t* p) {
    CHECK(p, ctl_device_adapter_properties_t, 2); if (h != H || p->device_id_size != 8) return CTL_RESULT_ERROR_INVALID_ARGUMENT;
    *(uint64_t*)p->pDeviceID = 7; p->device_type = CTL_DEVICE_TYPE_GRAPHICS; p->pci_vendor_id = 0x8086; p->pci_device_id = kind == ARC_A ? 0x56a0 : 0xe20b; p->adapter_bdf.bus = 3; strcpy(p->name, kind == ARC_A ? "Intel(R) Arc(TM) A770 Graphics" : "Intel(R) Arc(TM) B580 Graphics"); return CTL_RESULT_SUCCESS;
}
static void put(ctl_oc_control_info_t* c, ctl_units_t u, bool relative, double a, double b, double s, double d) { c->bSupported = true; c->bRelative = relative; c->units = u; c->min = a; c->max = b; c->step = s; c->Default = d; }
OUT ctl_result_t CTL_APICALL ctlOverclockGetProperties(ctl_device_adapter_handle_t h, ctl_oc_properties_t* p) {
    CHECK(p, ctl_oc_properties_t, 1); if (how & FIRST) return CTL_RESULT_ERROR_NOT_INITIALIZED; SLEEPS; p->bSupported = true;
    if (kind == ARC_A) { put(&p->gpuFrequencyOffset, CTL_UNITS_FREQUENCY_MHZ, true, 0, 700, 1, 0); put(&p->gpuVoltageOffset, CTL_UNITS_VOLTAGE_VOLTS, true, 0, 0.232, 0.001, 0); put(&p->powerLimit, CTL_UNITS_POWER_MILLIWATTS, false, 95000, 228000, 1000, 190000); return CTL_RESULT_SUCCESS; }
    put(&p->gpuFrequencyOffset, CTL_UNITS_FREQUENCY_MHZ, true, -500, 1000, 1, 0); put(&p->gpuVoltageOffset, CTL_UNITS_PERCENT, true, 0, 100, 1, 0);
    put(&p->powerLimit, CTL_UNITS_PERCENT, false, 50, 110, 1, 100); put(&p->vramMemSpeedLimit, CTL_UNITS_MEM_SPEED_GBPS, false, 19, 21, 0.1, 19); return CTL_RESULT_SUCCESS;
}
#define DIAL(get, set, v, a, b) \
    OUT ctl_result_t CTL_APICALL get(ctl_device_adapter_handle_t h, double* o) { SLEEPS; *o = v; return CTL_RESULT_SUCCESS; } \
    OUT ctl_result_t CTL_APICALL set(ctl_device_adapter_handle_t h, double n) { SLEEPS; if (!waiver) return CTL_RESULT_ERROR_CORE_OVERCLOCK_WAIVER_NOT_SET; if (n < (a) || n > (b)) return CTL_RESULT_ERROR_INVALID_ARGUMENT; if (!(how & BACK)) v = n; return CTL_RESULT_SUCCESS; }
DIAL(ctlOverclockGpuFrequencyOffsetGetV2, ctlOverclockGpuFrequencyOffsetSetV2, core, kind == ARC_A ? 0 : -500, 1000)
DIAL(ctlOverclockGpuMaxVoltageOffsetGetV2, ctlOverclockGpuMaxVoltageOffsetSetV2, volts, 0, kind == ARC_A ? 0.232 : 100)
DIAL(ctlOverclockPowerLimitGetV2, ctlOverclockPowerLimitSetV2, power, kind == ARC_A ? 95000 : 50, kind == ARC_A ? 228000 : 110)
OUT ctl_result_t CTL_APICALL ctlOverclockVramMemSpeedLimitGetV2(ctl_device_adapter_handle_t h, double* o) { SLEEPS; if (how & BLIND) return CTL_RESULT_ERROR_KMD_CALL; if (kind == ARC_A) return CTL_RESULT_ERROR_UNSUPPORTED_FEATURE; *o = memory; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlOverclockVramMemSpeedLimitSetV2(ctl_device_adapter_handle_t h, double n) {
    SLEEPS; if (kind == ARC_A) return CTL_RESULT_ERROR_UNSUPPORTED_FEATURE; if (!waiver) return CTL_RESULT_ERROR_CORE_OVERCLOCK_WAIVER_NOT_SET; if (n < 19 || n > 21) return CTL_RESULT_ERROR_CORE_OVERCLOCK_VRAM_MEMORY_SPEED_OUTSIDE_RANGE;
    pending = n; if (how & LATER) return CTL_RESULT_ERROR_FULL_REBOOT_REQUIRED; if (n - memory > 0.35) jumps++; if (!(how & BACK)) memory = n; return CTL_RESULT_SUCCESS;
}
OUT ctl_result_t CTL_APICALL ctlOverclockWaiverSet(ctl_device_adapter_handle_t h) { SLEEPS; waiver = 1; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlOverclockResetToDefault(ctl_device_adapter_handle_t h) { SLEEPS; if (how & BARE) return CTL_RESULT_ERROR_UNSUPPORTED_FEATURE; core = 0; volts = 0; power = how & ZERO ? 0 : normal(); return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlEnumFans(ctl_device_adapter_handle_t h, uint32_t* n, ctl_fan_handle_t* o) { if (o && *n) o[0] = (void*)0x20; *n = 1; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlFanGetProperties(ctl_fan_handle_t f, ctl_fan_properties_t* p) { CHECK(p, ctl_fan_properties_t, 0); p->canControl = true; p->supportedModes = 7; p->supportedUnits = 3; p->maxRPM = 3000; p->maxPoints = 10; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlFanGetConfig(ctl_fan_handle_t f, ctl_fan_config_t* c) { if (how & DUMB) return CTL_RESULT_ERROR_KMD_CALL; CHECK(c, ctl_fan_config_t, 0); c->mode = mode; c->speedTable = table; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlFanSetDefaultMode(ctl_fan_handle_t f) { if (how & STUCK) return CTL_RESULT_ERROR_INVALID_OPERATION_TYPE; mode = CTL_FAN_SPEED_MODE_DEFAULT; return CTL_RESULT_SUCCESS; }
OUT ctl_result_t CTL_APICALL ctlFanSetSpeedTableMode(ctl_fan_handle_t f, const ctl_fan_speed_table_t* t) {
    int i; CHECK(t, ctl_fan_speed_table_t, 0); if (how & STUCK) return CTL_RESULT_ERROR_INVALID_OPERATION_TYPE; if (t->numPoints < 2 || t->numPoints > 10) return CTL_RESULT_ERROR_INVALID_ARGUMENT;
    for (i = 0; i < t->numPoints; i++) { CHECK(&t->table[i], ctl_fan_temp_speed_t, 0); CHECK(&t->table[i].speed, ctl_fan_speed_t, 0); if (t->table[i].speed.units != CTL_FAN_SPEED_UNITS_PERCENT || (i && t->table[i].temperature <= t->table[i - 1].temperature)) return CTL_RESULT_ERROR_INVALID_ARGUMENT; }
    table = *t; mode = CTL_FAN_SPEED_MODE_TABLE; return CTL_RESULT_SUCCESS;
}
