/* A paper nvapi64.dll: a GTX 670 with its last driver, on bus 7. It takes the first version of the states only.
   And the curve of a GTX 1080 on bus 8, in half kHz: 80 points of the core and one of the memory. */
#include <string.h>
typedef unsigned int u;
static int core, memory, bent[80]; static u power = 100000, level, policy = 32;
#define OK 0
#define SIZE -9
static int init(void) { return OK; }
static int cards(void **l, u *n) { l[0] = &core; l[1] = bent; *n = 2; return OK; }
static int bus(void *c, u *b) { *b = c == bent ? 8 : 7; return OK; }
static void clock(u *c, u domain, int now, int min, int max) { c[0] = domain; c[1] = 1; c[2] = 1; c[3] = now; c[4] = min; c[5] = max; }
static int states(void *c, u *b) {
    if (b[0] != 0x11c94) return SIZE;
    memset(b + 1, 0, 0x1c94 - 4);
    b[2] = 2; b[3] = 2;
    b[5] = 8; b[7] = 4; b[18] = 0;
    b[119] = 0; clock(b + 121, 4, memory, -1000000, 3000000); clock(b + 132, 0, core, -135000, 549000);
    return OK;
}
static int set(void *c, const u *b) {
    if (b[0] != 0x11c94) return SIZE;
    if (b[2] != 1 || b[3] != 1 || b[5] != 0) return -5;
    if (b[7] == 4) memory = b[10]; else core = b[10];
    return OK;
}
static int info(void *c, u *b) { if (b[0] != 0x100b8) return SIZE; b[1] = 0x101; b[5] = 45000; b[8] = 100000; b[11] = 122000; return OK; }
static int get_power(void *c, u *b) { if (b[0] != 0x10048) return SIZE; b[1] = 1; b[4] = power; return OK; }
static int set_power(void *c, const u *b) { if (b[0] != 0x10048 || b[1] != 1) return SIZE; power = b[4]; return OK; }
static int coolers(void *c, u i, u *b) { if (b[0] != 0x203c8 || i) return SIZE; b[1] = 1; b[4] = 30; b[5] = 95; b[8] = level; b[10] = policy; return OK; }
static int set_coolers(void *c, u i, const u *b) { if (b[0] != 0x100a4 || i) return SIZE; level = b[1]; policy = b[2]; return OK; }
static int points(void *c, u *b) {
    int i; if (c != bent) return -3; if (b[0] != 0x1182c) return SIZE;
    b[1] = b[2] = ~0u; b[3] = 0x1ffff;
    for (i = 0; i < 81; i++) { b[17 + 6 * i] = i == 80; b[18 + 6 * i] = 1; }
    return OK;
}
static int known(const u *b) { int i; for (i = 4; i < 9; i++) if (b[i]) return 0; return b[1] == ~0u && b[2] == ~0u && b[3] == 0x1ffff; }
static int curve(void *c, u *b) {
    int i; if (c != bent) return -3; if (b[0] != 0x11c28) return SIZE; if (!known(b)) return -1;
    for (i = 0; i < 80; i++) { b[17 + 7 * i] = 0; b[18 + 7 * i] = 592000 + i * 5000 + bent[i]; b[19 + 7 * i] = 455000 + i * 10000; }
    b[17 + 7 * 80] = 1; b[18 + 7 * 80] = 2500000; b[19 + 7 * 80] = 800000;
    return OK;
}
static int get_bends(void *c, u *b) {
    int i; if (c != bent) return -3; if (b[0] != 0x12420) return SIZE; if (!known(b)) return -1;
    for (i = 0; i < 81; i++) { b[17 + 9 * i] = i == 80; b[22 + 9 * i] = i < 80 ? bent[i] : 0; }
    return OK;
}
static int set_bends(void *c, const u *b) {
    int i; if (c != bent) return -3; if (b[0] != 0x12420) return SIZE; if (!known(b) || b[17 + 9 * 80] != 1 || b[22 + 9 * 80]) return -1;
    for (i = 0; i < 80; i++) bent[i] = b[22 + 9 * i];
    return OK;
}
__declspec(dllexport) void *nvapi_QueryInterface(u id) {
    switch (id) {
        case 0x0150e828: return init;
        case 0xe5ac921f: return cards;
        case 0x1be0b8e5: return bus;
        case 0x6ff81213: return states;
        case 0x0f4dae6b: return set;
        case 0x34206d86: return info;
        case 0x70916171: return get_power;
        case 0xad95f5ed: return set_power;
        case 0xda141340: return coolers;
        case 0x891fa0ae: return set_coolers;
        case 0x507b4b59: return points;
        case 0x21537ad4: return curve;
        case 0x23f1b133: return get_bends;
        case 0x0733e009: return set_bends;
    }
    return 0;
}
