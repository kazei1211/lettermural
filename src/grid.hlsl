Texture2D<uint2> cells : register(t0); // x = character, y = color
Texture2D<float> atlas : register(t1); // all characters side by side
Texture2D<float4> palette : register(t2); // entry 0 = background
cbuffer Size : register(b0) { uint2 cell; uint2 unused; };

float4 vs(uint id : SV_VertexID) : SV_Position {
    // One triangle that covers the whole screen.
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint2 c = cells.Load(int3(p / cell, 0));
    float ink = atlas.Load(int3(c.x * cell.x + p.x % cell.x, p.y % cell.y, 0));
    return lerp(palette.Load(int3(0, 0, 0)), palette.Load(int3(c.y, 0, 0)), ink);
}
