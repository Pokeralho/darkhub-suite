// A driver of paper: the ADLX of AMD with one card in it, built over the headers of AMD so that the places of the
// functions are theirs and not ours. It exists because no PC here has a Radeon. How to build it: `build.ps1`.
#include <stdlib.h>
#include <string.h>
#include "ADLX.h"
#include "ISystem.h"
#include "IGPUTuning.h"
#include "IGPUManualGFXTuning.h"
#include "IGPUManualVRAMTuning.h"
#include "IGPUManualPowerTuning.h"
#include "IGPUManualFanTuning.h"
#define F ADLX_STD_CALL
#define OUT __declspec(dllexport)

// Three generations: an RX 7000 with absolute numbers, an RX 9000 with offsets, and an RX 500 with a list of states
enum { RX7000, RX9000, RX500 };
static const struct { const char *name, *id; int core[3], volts[3], memory[3]; } KIND[] = {
    {"AMD Radeon RX 7800 XT", "PCI\\VEN_1002&DEV_747E", {500, 3300, 2800}, {700, 1150, 1150}, {2500, 2750, 2500}},
    {"AMD Radeon RX 9070 XT", "PCI\\VEN_1002&DEV_7550", {-500, 1000, 0}, {-200, 0, 0}, {2518, 2800, 2518}},
    {"AMD Radeon RX 580 Series", "PCI\\VEN_1002&DEV_67DF"},
};
static int kind = RX7000, how = 0;
// what real drivers do: OLD knows no factory values; SLOW is still at the reset when it answers; BUSY says 13 at first; AUTO has
// the tuning of one click on; DEAF says yes and changes nothing; LOST was closed by an update; FANS gives the clocks back when the
// fans change (issue 16)
enum { OLD = 1, SLOW = 2, BUSY = 4, AUTO = 8, DEAF = 16, LOST = 32, FANS = 64 };
static int busy = 0, later = 0;
static int core = 2800, volts = 1150, memory = 2500, power = 0, zero = 1, custom = 0;
// the states of the RX 500: core and memory, in use and being written
static const int CORE[8][2] = {{300, 750}, {600, 800}, {900, 850}, {1145, 900}, {1215, 950}, {1257, 1000}, {1300, 1080}, {1366, 1150}}, MEMORY[3][2] = {{300, 750}, {1000, 800}, {2000, 950}};
static int states[4][8][2];
static int heats[5] = {25, 50, 65, 80, 95}, speeds[5] = {20, 30, 45, 60, 85};
static long alive = 0;
OUT int paper_get(int n) { int v[] = {core, volts, memory, power, zero, custom, (int)alive, speeds[0], speeds[4], heats[0], heats[4]}; return v[n]; }

typedef struct { const void* vt; int at; } Thing;
static Thing* make(const void* vt, int at) { Thing* t = malloc(sizeof *t); t->vt = vt; t->at = at; alive++; return t; }
// one reference is enough: the test counts what is left, and a second one is a second thing that points to the same numbers
static adlx_long F acquire(void* t) { (void)t; return ++alive; }
static adlx_long F release(void* t) { (void)t; return --alive; }
static ADLX_RESULT F none(void* t, const wchar_t* id, void** o) { (void)t; (void)id; *o = 0; return ADLX_UNKNOWN_INTERFACE; }
static ADLX_RESULT range(ADLX_IntRange* r, int a, int b, int s) { r->minValue = a; r->maxValue = b; r->step = s; return ADLX_OK; }
static void factory(void);
static ADLX_RESULT may(void) { if (how & AUTO) return ADLX_RESET_NEEDED; if (later) { if (!--later) factory(); return ADLX_PENDING_OPERATION; } if ((how & BUSY && busy++ % 3 < 2)) return ADLX_PENDING_OPERATION; return ADLX_OK; }
static ADLX_RESULT put(int* v, int n, int a, int b) { ADLX_RESULT r = may(); if (r) return r; if (n < a || n > b) return ADLX_INVALID_ARGS; if (how & DEAF) return ADLX_OK; *v = n; custom = 1; return ADLX_OK; }
static void factory(void) {
    static const int h[5] = {25, 50, 65, 80, 95}, s[5] = {20, 30, 45, 60, 85};
    core = KIND[kind].core[2]; volts = KIND[kind].volts[2]; memory = KIND[kind].memory[2]; power = 0; zero = 1; custom = 0;
    memcpy(heats, h, sizeof h); memcpy(speeds, s, sizeof s); memcpy(states[0], CORE, sizeof CORE); memcpy(states[2], MEMORY, sizeof MEMORY);
}
OUT void paper_be(int k, int h) { kind = k; how = h; busy = later = 0; factory(); custom = !!(h & AUTO); }
/// Changed by somebody else: another program, or DarkHub before it was closed.
OUT void paper_leave(int c, int m) { core = c; memory = m; custom = 1; }
OUT int paper_state(int list, int at, int what) { return states[list][at][what]; }

// ---- the RX 500: `at` is the list times 8 and the state in it
static ADLX_RESULT F o_get(IADLXManualTuningState* t, adlx_int* v) { int a = ((Thing*)t)->at; *v = states[a / 8][a % 8][0]; return ADLX_OK; }
static ADLX_RESULT F o_set(IADLXManualTuningState* t, adlx_int v) { int a = ((Thing*)t)->at; states[a / 8][a % 8][0] = v; return ADLX_OK; }
static ADLX_RESULT F o_vget(IADLXManualTuningState* t, adlx_int* v) { int a = ((Thing*)t)->at; *v = states[a / 8][a % 8][1]; return ADLX_OK; }
static ADLX_RESULT F o_vset(IADLXManualTuningState* t, adlx_int v) { int a = ((Thing*)t)->at; states[a / 8][a % 8][1] = v; return ADLX_OK; }
static const IADLXManualTuningStateVtbl OSTATE = { (void*)acquire, (void*)release, (void*)none, o_get, o_set, o_vget, o_vset };
static adlx_uint F o_size(void* t) { return ((Thing*)t)->at < 2 ? 8 : 3; }
static adlx_uint F o_zero(void* t) { return 0; }
static ADLX_RESULT F o_at(IADLXManualTuningStateList* t, const adlx_uint i, IADLXManualTuningState** o) { if (i >= o_size(t)) return ADLX_INVALID_ARGS; *o = (void*)make(&OSTATE, ((Thing*)t)->at * 8 + i); return ADLX_OK; }
static const IADLXManualTuningStateListVtbl OLIST = { (void*)acquire, (void*)release, (void*)none, (void*)o_size, 0, (void*)o_zero, (void*)o_size, 0, 0, 0, 0, o_at, 0 };
static ADLX_RESULT o_ok(IADLXManualTuningStateList* l, adlx_int* wrong, int most) {
    int i, a = ((Thing*)l)->at; *wrong = -1;
    for (i = 0; i < (int)o_size(l); i++) if (states[a][i][0] < 300 || states[a][i][0] > most || states[a][i][1] < 750 || states[a][i][1] > 1200 || (i && (states[a][i][0] < states[a][i - 1][0] || states[a][i][1] < states[a][i - 1][1]))) { *wrong = i; break; }
    return ADLX_OK;
}
static ADLX_RESULT o_put(IADLXManualTuningStateList* l, int at) { ADLX_RESULT r = may(); if (r) return r; if (((Thing*)l)->at != at + 1) return ADLX_INVALID_ARGS; if (how & DEAF) return ADLX_OK; memcpy(states[at], states[at + 1], sizeof states[at]); custom = 1; return ADLX_OK; }
static ADLX_RESULT F og_r(IADLXManualGraphicsTuning1* t, ADLX_IntRange* f, ADLX_IntRange* v) { range(f, 300, 2000, 10); return range(v, 750, 1200, 5); }
static ADLX_RESULT F og_now(IADLXManualGraphicsTuning1* t, IADLXManualTuningStateList** o) { *o = (void*)make(&OLIST, 0); return ADLX_OK; }
static ADLX_RESULT F og_new(IADLXManualGraphicsTuning1* t, IADLXManualTuningStateList** o) { *o = (void*)make(&OLIST, 1); memset(states[1], 0, sizeof states[1]); return ADLX_OK; }
static ADLX_RESULT F og_ok(IADLXManualGraphicsTuning1* t, IADLXManualTuningStateList* l, adlx_int* w) { return o_ok(l, w, 2000); }
static ADLX_RESULT F og_set(IADLXManualGraphicsTuning1* t, IADLXManualTuningStateList* l) { return o_put(l, 0); }
static ADLX_RESULT F og_also(IADLXManualGraphicsTuning1* t, const wchar_t* id, void** o);
static const IADLXManualGraphicsTuning1Vtbl OGFX = { (void*)acquire, (void*)release, og_also, og_r, og_now, og_new, og_ok, og_set };
static ADLX_RESULT F og_also(IADLXManualGraphicsTuning1* t, const wchar_t* id, void** o) { if (wcscmp(id, L"IADLXManualGraphicsTuning1")) { *o = 0; return ADLX_UNKNOWN_INTERFACE; } *o = make(&OGFX, 0); return ADLX_OK; }
static ADLX_RESULT F om_no(IADLXManualVRAMTuning1* t, adlx_bool* b) { *b = 0; return ADLX_OK; }
static ADLX_RESULT F om_r(IADLXManualVRAMTuning1* t, ADLX_IntRange* f, ADLX_IntRange* v) { range(f, 300, 2250, 5); return range(v, 750, 1200, 5); }
static ADLX_RESULT F om_now(IADLXManualVRAMTuning1* t, IADLXManualTuningStateList** o) { *o = (void*)make(&OLIST, 2); return ADLX_OK; }
static ADLX_RESULT F om_new(IADLXManualVRAMTuning1* t, IADLXManualTuningStateList** o) { *o = (void*)make(&OLIST, 3); memset(states[3], 0, sizeof states[3]); return ADLX_OK; }
static ADLX_RESULT F om_ok(IADLXManualVRAMTuning1* t, IADLXManualTuningStateList* l, adlx_int* w) { return o_ok(l, w, 2250); }
static ADLX_RESULT F om_set(IADLXManualVRAMTuning1* t, IADLXManualTuningStateList* l) { return o_put(l, 2); }
static ADLX_RESULT F om_also(IADLXManualVRAMTuning1* t, const wchar_t* id, void** o);
static const IADLXManualVRAMTuning1Vtbl OVRAM = { (void*)acquire, (void*)release, om_also, om_no, 0, 0, 0, om_r, om_now, om_new, om_ok, om_set };
static ADLX_RESULT F om_also(IADLXManualVRAMTuning1* t, const wchar_t* id, void** o) { if (wcscmp(id, L"IADLXManualVRAMTuning1")) { *o = 0; return ADLX_UNKNOWN_INTERFACE; } *o = make(&OVRAM, 0); return ADLX_OK; }
// ---- core and voltage
static ADLX_RESULT F g_r(IADLXManualGraphicsTuning2_1* t, ADLX_IntRange* r) { return range(r, KIND[kind].core[0], KIND[kind].core[1], 5); }
static ADLX_RESULT F g_g(IADLXManualGraphicsTuning2_1* t, adlx_int* v) { *v = core; return ADLX_OK; }
static ADLX_RESULT F g_s(IADLXManualGraphicsTuning2_1* t, adlx_int v) { return put(&core, v, KIND[kind].core[0], KIND[kind].core[1]); }
static ADLX_RESULT F g_min(IADLXManualGraphicsTuning2_1* t, adlx_int* v) { *v = 500; return ADLX_OK; }
static ADLX_RESULT F g_bad(IADLXManualGraphicsTuning2_1* t, adlx_int v) { return ADLX_FAIL; }
static ADLX_RESULT F v_r(IADLXManualGraphicsTuning2_1* t, ADLX_IntRange* r) { return range(r, KIND[kind].volts[0], KIND[kind].volts[1], 5); }
static ADLX_RESULT F v_g(IADLXManualGraphicsTuning2_1* t, adlx_int* v) { *v = volts; return ADLX_OK; }
static ADLX_RESULT F v_s(IADLXManualGraphicsTuning2_1* t, adlx_int v) { return put(&volts, v, KIND[kind].volts[0], KIND[kind].volts[1]); }
static ADLX_RESULT F g_d(IADLXManualGraphicsTuning2_1* t, adlx_int* v) { *v = KIND[kind].core[2]; return ADLX_OK; }
static ADLX_RESULT F v_d(IADLXManualGraphicsTuning2_1* t, adlx_int* v) { *v = KIND[kind].volts[2]; return ADLX_OK; }
static ADLX_RESULT F g_also(IADLXManualGraphicsTuning2_1* t, const wchar_t* id, void** o);
static const IADLXManualGraphicsTuning2_1Vtbl GFX = { (void*)acquire, (void*)release, g_also, g_r, g_min, g_bad, g_r, g_g, g_s, v_r, v_g, v_s, g_min, g_d, v_d };
static ADLX_RESULT F g_also(IADLXManualGraphicsTuning2_1* t, const wchar_t* id, void** o) {
    if (wcscmp(id, L"IADLXManualGraphicsTuning2") && (how & OLD || wcscmp(id, L"IADLXManualGraphicsTuning2_1"))) { *o = 0; return ADLX_UNKNOWN_INTERFACE; }
    *o = make(&GFX, 0); return ADLX_OK;
}
// ---- memory
static ADLX_RESULT F m_no(IADLXManualVRAMTuning2_1* t, adlx_bool* b) { *b = 0; return ADLX_OK; }
static ADLX_RESULT F m_r(IADLXManualVRAMTuning2_1* t, ADLX_IntRange* r) { return range(r, KIND[kind].memory[0], KIND[kind].memory[1], 2); }
static ADLX_RESULT F m_g(IADLXManualVRAMTuning2_1* t, adlx_int* v) { *v = memory; return ADLX_OK; }
static ADLX_RESULT F m_s(IADLXManualVRAMTuning2_1* t, adlx_int v) { return put(&memory, v, KIND[kind].memory[0], KIND[kind].memory[1]); }
static ADLX_RESULT F m_d(IADLXManualVRAMTuning2_1* t, adlx_int* v) { *v = KIND[kind].memory[2]; return ADLX_OK; }
static ADLX_RESULT F m_also(IADLXManualVRAMTuning2_1* t, const wchar_t* id, void** o);
static const IADLXManualVRAMTuning2_1Vtbl VRAM = { (void*)acquire, (void*)release, m_also, m_no, 0, 0, 0, m_r, m_g, m_s, m_d };
static ADLX_RESULT F m_also(IADLXManualVRAMTuning2_1* t, const wchar_t* id, void** o) {
    if (wcscmp(id, L"IADLXManualVRAMTuning2") && (how & OLD || wcscmp(id, L"IADLXManualVRAMTuning2_1"))) { *o = 0; return ADLX_UNKNOWN_INTERFACE; }
    *o = make(&VRAM, 0); return ADLX_OK;
}
// ---- power: the driver of this one is older and does not know the factory value
static ADLX_RESULT F p_r(IADLXManualPowerTuning* t, ADLX_IntRange* r) { return range(r, -10, 15, 1); }
static ADLX_RESULT F p_g(IADLXManualPowerTuning* t, adlx_int* v) { *v = power; return ADLX_OK; }
static ADLX_RESULT F p_s(IADLXManualPowerTuning* t, adlx_int v) { return put(&power, v, -10, 15); }
static ADLX_RESULT F p_also(IADLXManualPowerTuning* t, const wchar_t* id, void** o);
static const IADLXManualPowerTuningVtbl POWER = { (void*)acquire, (void*)release, p_also, p_r, p_g, p_s };
static ADLX_RESULT F p_also(IADLXManualPowerTuning* t, const wchar_t* id, void** o) {
    if (wcscmp(id, L"IADLXManualPowerTuning")) { *o = 0; return ADLX_UNKNOWN_INTERFACE; }
    *o = make(&POWER, 0); return ADLX_OK;
}
// ---- fans: the list that is filled is not the one that is in use
static int next_heats[5], next_speeds[5];
static ADLX_RESULT F s_gs(IADLXManualFanTuningState* t, adlx_int* v) { int a = ((Thing*)t)->at; *v = a < 5 ? speeds[a] : next_speeds[a - 5]; return ADLX_OK; }
static ADLX_RESULT F s_gt(IADLXManualFanTuningState* t, adlx_int* v) { int a = ((Thing*)t)->at; *v = a < 5 ? heats[a] : next_heats[a - 5]; return ADLX_OK; }
static ADLX_RESULT F s_ss(IADLXManualFanTuningState* t, adlx_int v) { int a = ((Thing*)t)->at; if (a < 5) return ADLX_FAIL; next_speeds[a - 5] = v; return ADLX_OK; }
static ADLX_RESULT F s_st(IADLXManualFanTuningState* t, adlx_int v) { int a = ((Thing*)t)->at; if (a < 5) return ADLX_FAIL; next_heats[a - 5] = v; return ADLX_OK; }
static const IADLXManualFanTuningStateVtbl STATE = { (void*)acquire, (void*)release, (void*)none, s_gs, s_ss, s_gt, s_st };
static adlx_uint F l_five(void* t) { return 5; }
static adlx_uint F l_zero(void* t) { return 0; }
static adlx_bool F l_no(void* t) { return 0; }
static ADLX_RESULT F l_at(IADLXManualFanTuningStateList* t, const adlx_uint i, IADLXManualFanTuningState** o) { if (i > 4) return ADLX_INVALID_ARGS; *o = (void*)make(&STATE, ((Thing*)t)->at + i); return ADLX_OK; }
static const IADLXManualFanTuningStateListVtbl LIST = { (void*)acquire, (void*)release, (void*)none, (void*)l_five, (void*)l_no, (void*)l_zero, (void*)l_five, 0, 0, 0, 0, l_at, 0 };
static ADLX_RESULT F f_r(IADLXManualFanTuning* t, ADLX_IntRange* s, ADLX_IntRange* h) { range(s, 15, 100, 1); return range(h, 25, 100, 1); }
static ADLX_RESULT F f_now(IADLXManualFanTuning* t, IADLXManualFanTuningStateList** o) { *o = (void*)make(&LIST, 0); return ADLX_OK; }
static ADLX_RESULT F f_new(IADLXManualFanTuning* t, IADLXManualFanTuningStateList** o) { *o = (void*)make(&LIST, 5); return ADLX_OK; }
static ADLX_RESULT F f_ok(IADLXManualFanTuning* t, IADLXManualFanTuningStateList* l, adlx_int* wrong) {
    int i; *wrong = -1;
    for (i = 0; i < 5; i++) if (next_speeds[i] < 15 || next_speeds[i] > 100 || (i && (next_heats[i] <= next_heats[i - 1] || next_speeds[i] < next_speeds[i - 1]))) { *wrong = i; break; }
    return ADLX_OK;
}
static ADLX_RESULT F f_set(IADLXManualFanTuning* t, IADLXManualFanTuningStateList* l) { ADLX_RESULT r = may(); if (r) return r; if (((Thing*)l)->at != 5) return ADLX_INVALID_ARGS; if (how & FANS) factory(); memcpy(heats, next_heats, sizeof heats); memcpy(speeds, next_speeds, sizeof speeds); custom = 1; return ADLX_OK; }
static ADLX_RESULT F f_has(IADLXManualFanTuning* t, adlx_bool* b) { *b = 1; return ADLX_OK; }
static ADLX_RESULT F f_gz(IADLXManualFanTuning* t, adlx_bool* b) { *b = (adlx_bool)zero; return ADLX_OK; }
static ADLX_RESULT F f_sz(IADLXManualFanTuning* t, adlx_bool b) { zero = b; return ADLX_OK; }
static ADLX_RESULT F f_also(IADLXManualFanTuning* t, const wchar_t* id, void** o);
static const IADLXManualFanTuningVtbl FAN = { (void*)acquire, (void*)release, f_also, f_r, f_now, f_new, f_ok, f_set, f_has, f_gz, f_sz };
static ADLX_RESULT F f_also(IADLXManualFanTuning* t, const wchar_t* id, void** o) {
    if (wcscmp(id, L"IADLXManualFanTuning")) { *o = 0; return ADLX_UNKNOWN_INTERFACE; }
    *o = make(&FAN, 0); return ADLX_OK;
}
// ---- the cards: the graphics of the processor come first, and nothing of them can be changed
static ADLX_RESULT F c_type(IADLXGPU* t, ADLX_GPU_TYPE* k) { *k = ((Thing*)t)->at ? GPUTYPE_DISCRETE : GPUTYPE_INTEGRATED; return ADLX_OK; }
static ADLX_RESULT F c_name(IADLXGPU* t, const char** s) { *s = ((Thing*)t)->at ? KIND[kind].name : "AMD Radeon(TM) Graphics"; return ADLX_OK; }
static ADLX_RESULT F c_id(IADLXGPU* t, const char** s) { *s = ((Thing*)t)->at ? KIND[kind].id : "PCI\\VEN_1002&DEV_164E"; return ADLX_OK; }
static const IADLXGPUVtbl CARD = { (void*)acquire, (void*)release, (void*)none, 0, 0, c_type, 0, c_name, 0, c_id };
static adlx_uint F two(void* t) { return 2; }
static ADLX_RESULT F c_at(IADLXGPUList* t, const adlx_uint i, IADLXGPU** o) { if (i > 1) return ADLX_INVALID_ARGS; *o = (void*)make(&CARD, i); return ADLX_OK; }
static const IADLXGPUListVtbl CARDS = { (void*)acquire, (void*)release, (void*)none, (void*)two, (void*)l_no, (void*)l_zero, (void*)two, 0, 0, 0, 0, c_at, 0 };
// ---- the services
static ADLX_RESULT F x_factory(IADLXGPUTuningServices* t, IADLXGPU* g, adlx_bool* b) { if (later && !--later) factory(); *b = !custom; return ADLX_OK; }
static ADLX_RESULT F x_reset(IADLXGPUTuningServices* t, IADLXGPU* g) { how &= ~AUTO; if (how & SLOW) later = 5; else factory(); return ADLX_OK; }
static ADLX_RESULT F x_has(IADLXGPUTuningServices* t, IADLXGPU* g, adlx_bool* b) { *b = ((Thing*)g)->at == 1; return ADLX_OK; }
static ADLX_RESULT F x_no(IADLXGPUTuningServices* t, IADLXGPU* g, adlx_bool* b) { *b = 0; return ADLX_OK; }
#define GIVE(name, vt) static ADLX_RESULT F name(IADLXGPUTuningServices* t, IADLXGPU* g, IADLXInterface** o) { *o = (void*)make(&vt, 0); return ADLX_OK; }
static ADLX_RESULT F x_gfx(IADLXGPUTuningServices* t, IADLXGPU* g, IADLXInterface** o) { *o = kind == RX500 ? (void*)make(&OGFX, 0) : (void*)make(&GFX, 0); return ADLX_OK; }
static ADLX_RESULT F x_vram(IADLXGPUTuningServices* t, IADLXGPU* g, IADLXInterface** o) { *o = kind == RX500 ? (void*)make(&OVRAM, 0) : (void*)make(&VRAM, 0); return ADLX_OK; }
GIVE(x_fan, FAN) GIVE(x_power, POWER)
static const IADLXGPUTuningServicesVtbl SERVICES = { (void*)acquire, (void*)release, (void*)none, 0, x_factory, x_reset, x_no, x_no, x_has, x_has, x_has, x_has, 0, 0, x_gfx, x_vram, x_fan, x_power };
static ADLX_RESULT F y_cards(IADLXSystem* t, IADLXGPUList** o) { if (how & LOST) return ADLX_TERMINATED; *o = (void*)make(&CARDS, 0); return ADLX_OK; }
static ADLX_RESULT F y_tuning(IADLXSystem* t, IADLXGPUTuningServices** o) { *o = (void*)make(&SERVICES, 0); return ADLX_OK; }
static const IADLXSystemVtbl SYSTEM = { 0, y_cards, 0, 0, 0, 0, 0, 0, y_tuning };
static Thing sys = { &SYSTEM, 0 };

OUT ADLX_RESULT ADLX_CDECL_CALL ADLXQueryFullVersion(adlx_uint64* v) { *v = ADLX_MAKE_FULL_VER(1, 3, 0, 5); return ADLX_OK; }
// an older driver than the headers refuses their version
OUT ADLX_RESULT ADLX_CDECL_CALL ADLXInitialize(adlx_uint64 v, IADLXSystem** o) { if (v > ADLX_MAKE_FULL_VER(1, 3, 0, 5)) return ADLX_BAD_VER; how &= ~LOST; *o = (void*)&sys; return ADLX_OK; }
