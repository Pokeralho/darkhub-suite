/* A paper atiadlxx.dll: an R5 220 (Overdrive 5, two outputs) and an R7 260X (Overdrive 6). Nothing here touches a card. */
#include <string.h>
#define X __declspec(dllexport) int
typedef struct { int size, index; char udid[256]; int bus, device, function, vendor; char name[256], display[256]; int present, exist; char path[256], path_ext[256], pnp[256]; int os; } Info;
static int five[3][3], first5[3][3] = {{15700, 20000, 900}, {40000, 53300, 1000}, {62500, 53300, 1100}};
static int six[2][2], first6[2][2] = {{30000, 15000}, {110000, 150000}}, custom, power, fan[2];
X ADL_Main_Control_Create(void *(__stdcall *f)(int), int on) { memcpy(five, first5, sizeof five); return f && on ? 0 : -1; }
X ADL_Adapter_NumberOfAdapters_Get(int *n) { *n = 4; return 0; }
X ADL_Adapter_AdapterInfo_Get(Info *l, int bytes) {
    if (bytes != 4 * sizeof(Info)) return -4;
    for (int i = 0; i < 4; i++) {
        l[i].index = i; l[i].bus = i < 2 ? 1 : i == 2 ? 3 : 0; l[i].vendor = i == 3 ? 8086 : 1002; l[i].present = i != 0;
        strcpy(l[i].name, i < 2 ? "AMD Radeon R5 220 " : i == 2 ? "AMD Radeon R7 260X" : "Intel");
    }
    return 0;
}
X ADL_Overdrive_Caps(int i, int *yes, int *on, int *v) { *yes = 1; *on = 0; *v = i < 2 ? 5 : 6; return 0; }
X ADL_Overdrive5_ODParameters_Get(int i, int *p) {
    static const int v[] = {3, 1, 1, 0, 10000, 80000, 500, 15000, 80000, 500, 0, 0, 0};
    if (i != 1 || p[0] != 56) return -4;
    memcpy(p + 1, v, sizeof v); return 0;
}
X ADL_Overdrive5_ODPerformanceLevels_Get(int i, int first, int *p) { if (i != 1 || p[0] != 44) return -4; memcpy(p + 2, first ? first5 : five, 36); return 0; }
X ADL_Overdrive5_ODPerformanceLevels_Set(int i, int *p) { if (i != 1 || p[0] != 44) return -4; if (p[9] != 60000) memcpy(five, p + 2, 36); return 0; }
X ADL_Overdrive5_PowerControl_Caps(int i, int *yes) { *yes = 0; return 0; }
X ADL_Overdrive5_FanSpeedInfo_Get(int i, int t, int *p) { if (p[0] != 24 || t) return -4; p[1] = 3; p[2] = 20; p[3] = 100; return 0; }
X ADL_Overdrive5_FanSpeed_Set(int i, int t, int *p) { if (p[0] != 16 || p[1] != 1 || p[3] != 1) return -4; fan[0] = p[2]; return 0; }
X ADL_Overdrive5_FanSpeedToDefault_Set(int i, int t) { fan[0] = 0; return t ? -3 : 0; }
X ADL_Overdrive5_Temperature_Get(int i, int t, int *p) { if (p[0] != 8) return -4; p[1] = 51000; return 0; }
X ADL_Overdrive6_Capabilities_Get(int i, int *p) {
    static const int v[] = {0xF, 1, 2, 30000, 130000, 500, 15000, 180000, 500, 0, 0};
    if (i != 2) return -3;
    memcpy(p, v, sizeof v); return 0;
}
X ADL_Overdrive6_StateInfo_Get(int i, int kind, int *p) {
    if (kind == 4 && !custom) return -1;
    memcpy(p + 3, kind == 4 ? six : first6, 16); return 0;
}
X ADL_Overdrive6_State_Set(int i, int kind, int *p) { if (kind != 1 || p[0] != 2) return -3; if (p[6] != 156500 && p[6] != 156600) { memcpy(six, p + 3, 16); custom = 1; } return 0; }
X ADL_Overdrive6_PowerControl_Caps(int i, int *yes) { *yes = 1; return 0; }
X ADL_Overdrive6_PowerControlInfo_Get(int i, int *p) { p[0] = -20; p[1] = 20; p[2] = 1; return 0; }
X ADL_Overdrive6_PowerControl_Get(int i, int *now, int *first) { *now = power; *first = 0; return 0; }
X ADL_Overdrive6_PowerControl_Set(int i, int v) { if (power == 13) return -1; power = v; return 0; }
X ADL_Overdrive6_ThermalController_Caps(int i, int *p) { p[0] = 0xF03; p[1] = 20; p[2] = 100; p[3] = 1000; p[4] = 4000; return 0; }
X ADL_Overdrive6_FanSpeed_Set(int i, int *p) { if (p[0] != 1) return -3; fan[1] = p[1]; return 0; }
X ADL_Overdrive6_FanSpeed_Reset(int i) { fan[1] = 0; return 0; }
X ADL_Overdrive6_Temperature_Get(int i, int *t) { *t = 51000; return 0; }
