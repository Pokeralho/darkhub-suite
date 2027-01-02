// Shared by every pass. Integer scene math mirrors sceneModel.js.
#pragma pack_matrix(row_major)
#define GRID 64u
#define CELL 64u
#define WIDTH 2560u
#define HEIGHT 1440u
#define TILE 16u
#define TILES_X (WIDTH / TILE)
#define ID_GROUND 0xfffffffeu
#define ID_SKY 0xffffffffu

cbuffer Frame : register(b0)
{
    float4x4 viewProj;
    float4x4 sunViewProj;
    float4 eye;
    float4 fwd;
    float4 right;
    float4 up;
    float4 sunDir; // towards the sun
    uint seed;
    uint frame;
    uint pad0;
    uint pad1;
};

uint pcg(uint x)
{
    uint state = x * 747796405u + 2891336453u;
    uint word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}
uint hash2(uint a, uint b) { return pcg(pcg(a) ^ b); }
uint tri(uint t, uint period) { uint p = t % period; return p < period / 2u ? p : period - p; }

void boxAt(uint index, out float3 bmin, out float3 bmax)
{
    uint cx = index % GRID, cz = index / GRID;
    uint h = hash2(seed, index);
    uint halfW = 12u + (h & 15u);
    uint base = 40u + ((h >> 4u) & 255u);
    uint period = 2u * (120u + ((h >> 12u) & 127u));
    uint height = base + tri(frame + ((h >> 20u) & 1023u), period);
    uint x = cx * CELL + CELL / 2u, z = cz * CELL + CELL / 2u;
    bmin = float3(x - halfW, 0, z - halfW);
    bmax = float3(x + halfW, height, z + halfW);
}

float3 pixelRay(uint2 p)
{
    const float tanHalf = 0.5;
    float sx = ((p.x + 0.5) / WIDTH * 2.0 - 1.0) * tanHalf * (float(WIDTH) / float(HEIGHT));
    float sy = (1.0 - (p.y + 0.5) / HEIGHT * 2.0) * tanHalf;
    return normalize(fwd.xyz + right.xyz * sx + up.xyz * sy);
}

// Ray against a box: entry distance and outward normal.
float hitBox(float3 o, float3 d, float3 bmin, float3 bmax, out float3 n)
{
    float3 inv = 1.0 / d;
    float3 a = (bmin - o) * inv, b = (bmax - o) * inv;
    float3 lo = min(a, b);
    float t0 = max(lo.x, max(lo.y, lo.z));
    n = t0 == lo.x ? float3(-sign(d.x), 0, 0) : t0 == lo.y ? float3(0, -sign(d.y), 0) : float3(0, 0, -sign(d.z));
    return t0;
}

// Procedural facade: windows and floors. ALU heavy on purpose, the same in both tests.
float3 material(uint id, float3 p, float3 n, out float3 emissive)
{
    emissive = 0;
    if (id == ID_GROUND)
    {
        float2 g = abs(frac(p.xz / CELL) - 0.5);
        float road = step(0.40, max(g.x, g.y));
        return lerp(float3(0.10, 0.11, 0.13), float3(0.03, 0.03, 0.035), road);
    }
    uint h = pcg(id ^ seed);
    float3 tint = 0.25 + 0.55 * float3(h & 255u, (h >> 8u) & 255u, (h >> 16u) & 255u) / 255.0;
    if (abs(n.y) > 0.5) return tint * 0.4;
    float2 uv = abs(n.x) > 0.5 ? p.zy : p.xy;
    float2 cell = floor(uv / float2(6, 9));
    float2 f = frac(uv / float2(6, 9));
    float acc = 0;
    [unroll] for (int i = 1; i <= 6; i++) acc += sin(uv.x * 0.07 * i + i) * cos(uv.y * 0.05 * i) / i;
    float win = step(0.18, f.x) * step(f.x, 0.82) * step(0.22, f.y) * step(f.y, 0.78);
    uint wh = hash2(h, uint(cell.x) * 131u + uint(cell.y));
    float lit = (wh & 7u) == 0u ? 1.0 : 0.0;
    emissive = win * lit * float3(1.6, 1.15, 0.65) * (1.0 + 0.2 * acc);
    return lerp(tint * (0.8 + 0.1 * acc), float3(0.02, 0.03, 0.05), win);
}

float3 sky(float3 d)
{
    float t = saturate(d.y * 1.5 + 0.1);
    float s = pow(saturate(dot(d, sunDir.xyz)), 256.0);
    return lerp(float3(0.75, 0.42, 0.30), float3(0.10, 0.16, 0.34), t) + s * float3(6, 4.5, 3);
}
