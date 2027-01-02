// Tile hashes (the commitment), then glow and tone map.
#include "common.hlsli"
Texture2D<uint> ids : register(t0);
Texture2D<float4> hdr : register(t1);
RWStructuredBuffer<uint> tileHashes : register(u0);
RWTexture2D<float4> ldr : register(u1);

// One thread per tile. The fold is row by row, as tileHash() in sceneModel.js.
[numthreads(64, 1, 1)]
void csTiles(uint3 t : SV_DispatchThreadID)
{
    uint tiles = TILES_X * (HEIGHT / TILE);
    if (t.x >= tiles) return;
    uint2 base = uint2(t.x % TILES_X, t.x / TILES_X) * TILE;
    uint h = 2166136261u;
    for (uint y = 0; y < TILE; y++)
        for (uint x = 0; x < TILE; x++)
            h = pcg(h ^ ids[base + uint2(x, y)]);
    tileHashes[t.x] = h;
}

[numthreads(8, 8, 1)]
void csTone(uint3 t : SV_DispatchThreadID)
{
    float3 c = hdr[t.xy].rgb, glow = 0;
    [unroll] for (int y = -3; y <= 3; y++)
        [unroll] for (int x = -3; x <= 3; x++)
        {
            float3 s = hdr[clamp(int2(t.xy) + int2(x, y) * 3, int2(0, 0), int2(WIDTH - 1, HEIGHT - 1))].rgb;
            glow += max(s - 1.0, 0);
        }
    c += glow / 49.0;
    c = c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14); // filmic curve
    ldr[t.xy] = float4(pow(saturate(c), 1.0 / 2.2), 1);
}
