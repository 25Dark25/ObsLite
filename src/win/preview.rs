//! Preview pictures made small on the graphics card: only the small picture is read back.
//! Reading a whole screen back and averaging it on the CPU took most of the capture thread's time
//! (about 7 ms a picture for 1920x1080 on an Intel GPU). Also 16-bit desktop pictures made 8-bit.

use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_10_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
    D3D11_BIND_SHADER_RESOURCE, D3D11_MAPPED_SUBRESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::Interface;

/// The same area average as `crate::capture::downscale`, to the byte: each output pixel is the
/// whole-number mean of the source pixels that fall in it. One triangle covers the output.
#[cfg(test)]
const HLSL: &str = r"
Texture2D<float4> src : register(t0);
cbuffer Sizes : register(b0) { uint4 sizes; }; // source width, height; output width, height
float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}
float4 ps(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint x0 = (p.x * sizes.x + sizes.z - 1) / sizes.z;
    uint x1 = ((p.x + 1) * sizes.x + sizes.z - 1) / sizes.z;
    uint y0 = p.y * sizes.y / sizes.w;
    uint y1 = max((p.y + 1) * sizes.y / sizes.w, y0 + 1);
    uint3 sum = 0;
    for (uint y = y0; y < y1; y++)
        for (uint x = x0; x < x1; x++)
            sum += uint3(round(src.Load(int3(x, y, 0)).rgb * 255));
    return float4(float3(sum / max((x1 - x0) * (y1 - y0), 1)) / 255, 1);
}
";

/// A 16-bit floating point desktop picture (linear light, 1 = white) as the screen shows it in
/// 8 bits: brighter than white is white, and the sRGB curve. Drawn with `vs` above.
#[cfg(test)]
const CONVERT_HLSL: &str = r"
Texture2D<float4> src : register(t0);
float4 ps(float4 pos : SV_Position) : SV_Target {
    float3 c = saturate(src.Load(int3(pos.xy, 0)).rgb);
    return float4(c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1 / 2.4) - 0.055, 1);
}
";

/// `HLSL` compiled (`vs` as vs_4_0, `ps` as ps_4_0) by the compiler that comes with Windows,
/// d3dcompiler_47.dll; a test checks that it still gives these bytes. Built in instead of compiled
/// when needed: loading the compiler left about 5 MB of memory behind.
pub(super) const VS: &[u8] = &[
    68, 88, 66, 67, 53, 98, 221, 212, 186, 157, 245, 96, 19, 95, 165, 87, 229, 177, 102, 204,
    1, 0, 0, 0, 100, 2, 0, 0, 5, 0, 0, 0, 52, 0, 0, 0, 128, 0, 0, 0,
    180, 0, 0, 0, 232, 0, 0, 0, 232, 1, 0, 0, 82, 68, 69, 70, 68, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 28, 0, 0, 0, 0, 4, 254, 255,
    0, 1, 0, 0, 28, 0, 0, 0, 77, 105, 99, 114, 111, 115, 111, 102, 116, 32, 40, 82,
    41, 32, 72, 76, 83, 76, 32, 83, 104, 97, 100, 101, 114, 32, 67, 111, 109, 112, 105, 108,
    101, 114, 32, 49, 48, 46, 49, 0, 73, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0,
    8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 1, 0, 0, 0,
    0, 0, 0, 0, 1, 1, 0, 0, 83, 86, 95, 86, 101, 114, 116, 101, 120, 73, 68, 0,
    79, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0, 0,
    83, 86, 95, 80, 111, 115, 105, 116, 105, 111, 110, 0, 83, 72, 68, 82, 248, 0, 0, 0,
    64, 0, 1, 0, 62, 0, 0, 0, 96, 0, 0, 4, 18, 16, 16, 0, 0, 0, 0, 0,
    6, 0, 0, 0, 103, 0, 0, 4, 242, 32, 16, 0, 0, 0, 0, 0, 1, 0, 0, 0,
    104, 0, 0, 2, 1, 0, 0, 0, 41, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0,
    10, 16, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 1, 0, 0, 0, 1, 0, 0, 7,
    18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0,
    2, 0, 0, 0, 1, 0, 0, 7, 66, 0, 16, 0, 0, 0, 0, 0, 10, 16, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 2, 0, 0, 0, 86, 0, 0, 5, 50, 0, 16, 0,
    0, 0, 0, 0, 134, 0, 16, 0, 0, 0, 0, 0, 50, 0, 0, 15, 50, 32, 16, 0,
    0, 0, 0, 0, 70, 0, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0, 0, 0, 0, 64,
    0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 0, 0, 2, 64, 0, 0, 0, 0, 128, 191,
    0, 0, 128, 63, 0, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 8, 194, 32, 16, 0,
    0, 0, 0, 0, 2, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 128, 63, 62, 0, 0, 1, 83, 84, 65, 84, 116, 0, 0, 0, 7, 0, 0, 0,
    1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0,
    2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
const PS: &[u8] = &[
    68, 88, 66, 67, 3, 221, 0, 53, 120, 243, 26, 149, 165, 210, 92, 224, 61, 66, 55, 189,
    1, 0, 0, 0, 32, 6, 0, 0, 5, 0, 0, 0, 52, 0, 0, 0, 20, 1, 0, 0,
    72, 1, 0, 0, 124, 1, 0, 0, 164, 5, 0, 0, 82, 68, 69, 70, 216, 0, 0, 0,
    1, 0, 0, 0, 104, 0, 0, 0, 2, 0, 0, 0, 28, 0, 0, 0, 0, 4, 255, 255,
    0, 1, 0, 0, 176, 0, 0, 0, 92, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0,
    4, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 1, 0, 0, 0, 13, 0, 0, 0,
    96, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 115, 114, 99, 0, 83, 105, 122, 101,
    115, 0, 171, 171, 96, 0, 0, 0, 1, 0, 0, 0, 128, 0, 0, 0, 16, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 152, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0,
    2, 0, 0, 0, 160, 0, 0, 0, 0, 0, 0, 0, 115, 105, 122, 101, 115, 0, 171, 171,
    1, 0, 19, 0, 1, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 77, 105, 99, 114,
    111, 115, 111, 102, 116, 32, 40, 82, 41, 32, 72, 76, 83, 76, 32, 83, 104, 97, 100, 101,
    114, 32, 67, 111, 109, 112, 105, 108, 101, 114, 32, 49, 48, 46, 49, 0, 73, 83, 71, 78,
    44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0,
    1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 15, 3, 0, 0, 83, 86, 95, 80,
    111, 115, 105, 116, 105, 111, 110, 0, 79, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0,
    8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0,
    0, 0, 0, 0, 15, 0, 0, 0, 83, 86, 95, 84, 97, 114, 103, 101, 116, 0, 171, 171,
    83, 72, 68, 82, 32, 4, 0, 0, 64, 0, 0, 0, 8, 1, 0, 0, 89, 0, 0, 4,
    70, 142, 32, 0, 0, 0, 0, 0, 1, 0, 0, 0, 88, 24, 0, 4, 0, 112, 16, 0,
    0, 0, 0, 0, 85, 85, 0, 0, 100, 32, 0, 4, 50, 16, 16, 0, 0, 0, 0, 0,
    1, 0, 0, 0, 101, 0, 0, 3, 242, 32, 16, 0, 0, 0, 0, 0, 104, 0, 0, 2,
    5, 0, 0, 0, 28, 0, 0, 5, 50, 0, 16, 0, 0, 0, 0, 0, 70, 16, 16, 0,
    0, 0, 0, 0, 38, 0, 0, 9, 0, 208, 0, 0, 66, 0, 16, 0, 0, 0, 0, 0,
    26, 0, 16, 0, 0, 0, 0, 0, 26, 128, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    35, 0, 0, 11, 130, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    10, 128, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 42, 128, 32, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 30, 0, 0, 10, 178, 0, 16, 0, 0, 0, 0, 0, 70, 12, 16, 0,
    0, 0, 0, 0, 2, 64, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    255, 255, 255, 255, 38, 0, 0, 9, 0, 208, 0, 0, 34, 0, 16, 0, 0, 0, 0, 0,
    26, 0, 16, 0, 0, 0, 0, 0, 26, 128, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    35, 0, 0, 11, 18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    10, 128, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 42, 128, 32, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 255, 255, 255, 255, 78, 0, 0, 9, 242, 0, 16, 0,
    0, 0, 0, 0, 0, 208, 0, 0, 70, 14, 16, 0, 0, 0, 0, 0, 230, 139, 32, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0, 1, 0, 0, 0,
    42, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 1, 0, 0, 0, 83, 0, 0, 7,
    34, 0, 16, 0, 0, 0, 0, 0, 26, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0,
    1, 0, 0, 0, 54, 0, 0, 8, 194, 0, 16, 0, 1, 0, 0, 0, 2, 64, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 8,
    114, 0, 16, 0, 2, 0, 0, 0, 2, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 5, 34, 0, 16, 0, 1, 0, 0, 0,
    42, 0, 16, 0, 0, 0, 0, 0, 48, 0, 0, 1, 80, 0, 0, 7, 130, 0, 16, 0,
    2, 0, 0, 0, 26, 0, 16, 0, 1, 0, 0, 0, 26, 0, 16, 0, 0, 0, 0, 0,
    3, 0, 4, 3, 58, 0, 16, 0, 2, 0, 0, 0, 54, 0, 0, 5, 114, 0, 16, 0,
    3, 0, 0, 0, 70, 2, 16, 0, 2, 0, 0, 0, 54, 0, 0, 5, 18, 0, 16, 0,
    1, 0, 0, 0, 58, 0, 16, 0, 0, 0, 0, 0, 48, 0, 0, 1, 80, 0, 0, 7,
    130, 0, 16, 0, 2, 0, 0, 0, 10, 0, 16, 0, 1, 0, 0, 0, 10, 0, 16, 0,
    0, 0, 0, 0, 3, 0, 4, 3, 58, 0, 16, 0, 2, 0, 0, 0, 45, 0, 0, 7,
    242, 0, 16, 0, 4, 0, 0, 0, 70, 14, 16, 0, 1, 0, 0, 0, 70, 126, 16, 0,
    0, 0, 0, 0, 56, 0, 0, 10, 114, 0, 16, 0, 4, 0, 0, 0, 70, 2, 16, 0,
    4, 0, 0, 0, 2, 64, 0, 0, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67,
    0, 0, 0, 0, 64, 0, 0, 5, 114, 0, 16, 0, 4, 0, 0, 0, 70, 2, 16, 0,
    4, 0, 0, 0, 28, 0, 0, 5, 114, 0, 16, 0, 4, 0, 0, 0, 70, 2, 16, 0,
    4, 0, 0, 0, 30, 0, 0, 7, 114, 0, 16, 0, 3, 0, 0, 0, 70, 2, 16, 0,
    3, 0, 0, 0, 70, 2, 16, 0, 4, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0,
    1, 0, 0, 0, 10, 0, 16, 0, 1, 0, 0, 0, 1, 64, 0, 0, 1, 0, 0, 0,
    22, 0, 0, 1, 54, 0, 0, 5, 114, 0, 16, 0, 2, 0, 0, 0, 70, 2, 16, 0,
    3, 0, 0, 0, 30, 0, 0, 7, 34, 0, 16, 0, 1, 0, 0, 0, 26, 0, 16, 0,
    1, 0, 0, 0, 1, 64, 0, 0, 1, 0, 0, 0, 22, 0, 0, 1, 30, 0, 0, 8,
    50, 0, 16, 0, 0, 0, 0, 0, 182, 15, 16, 128, 65, 0, 0, 0, 0, 0, 0, 0,
    70, 0, 16, 0, 0, 0, 0, 0, 38, 0, 0, 8, 0, 208, 0, 0, 18, 0, 16, 0,
    0, 0, 0, 0, 26, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    83, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    1, 64, 0, 0, 1, 0, 0, 0, 78, 0, 0, 8, 114, 0, 16, 0, 0, 0, 0, 0,
    0, 208, 0, 0, 70, 2, 16, 0, 2, 0, 0, 0, 6, 0, 16, 0, 0, 0, 0, 0,
    86, 0, 0, 5, 114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    56, 0, 0, 10, 114, 32, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    2, 64, 0, 0, 129, 128, 128, 59, 129, 128, 128, 59, 129, 128, 128, 59, 0, 0, 0, 0,
    54, 0, 0, 5, 130, 32, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 0, 0, 128, 63,
    62, 0, 0, 1, 83, 84, 65, 84, 116, 0, 0, 0, 39, 0, 0, 0, 5, 0, 0, 0,
    0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 12, 0, 0, 0, 6, 0, 0, 0,
    1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0,
];

/// What the shaders need, made once per graphics device.
pub struct Shrinker {
    device: ID3D11Device,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    /// The output picture and its CPU-readable copy, for one pair of sizes.
    sized: Option<(Sized, ID3D11Texture2D)>,
}

struct Sized {
    sizes: [u32; 4],
    constants: ID3D11Buffer,
    target: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
}

impl Shrinker {
    /// `None` where it cannot work: a device below Direct3D 10.
    pub fn new(device: &ID3D11Device) -> Option<Self> {
        if unsafe { device.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_10_0.0 {
            return None;
        }
        let (mut vs, mut ps) = (None, None);
        unsafe {
            device.CreateVertexShader(VS, None, Some(&mut vs)).ok()?;
            device.CreatePixelShader(PS, None, Some(&mut ps)).ok()?;
        }
        Some(Self { device: device.clone(), vs: vs?, ps: ps?, sized: None })
    }

    pub fn is_for(&self, device: &ID3D11Device) -> bool {
        self.device == *device
    }

    /// The picture as `width` x `height` opaque RGBA pixels. Only takes a BGRA picture the
    /// shader can read (`Err` otherwise: the CPU does it then).
    pub fn shrink(&mut self, context: &ID3D11DeviceContext, texture: &ID3D11Texture2D, desc: &D3D11_TEXTURE2D_DESC, (width, height): (u32, u32)) -> windows::core::Result<Vec<u8>> {
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(windows::core::Error::empty());
        }
        let sizes = [desc.Width, desc.Height, width, height];
        if self.sized.as_ref().is_none_or(|(s, _)| s.sizes != sizes) {
            self.sized = None;
            self.sized = Some((self.make_sized(sizes)?, self.make_staging((width, height))?));
        }
        let (s, staging) = self.sized.as_ref().expect("made above");
        let mut source = None;
        unsafe { self.device.CreateShaderResourceView(texture, None, Some(&mut source))? };
        let lock = context.cast::<ID3D11Multithread>()?;
        unsafe {
            // The encoder's threads use the same context while recording: none of its calls may
            // come between these.
            lock.Enter();
            self.draw(context, source, s);
            context.CopyResource(staging, &s.target);
            lock.Leave();
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))? };
        let (row, pitch) = (width as usize * 4, mapped.RowPitch as usize);
        let rows = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * (height as usize - 1) + row) };
        let mut rgba = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            rgba.extend_from_slice(&rows[y * pitch..y * pitch + row]);
        }
        unsafe { context.Unmap(staging, 0) };
        Ok(rgba)
    }

    /// Draws `source` small into `s`. The caller holds the context's lock.
    fn draw(&self, context: &ID3D11DeviceContext, source: Option<ID3D11ShaderResourceView>, s: &Sized) {
        let (width, height) = (s.sizes[2] as f32, s.sizes[3] as f32);
        unsafe {
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(s.constants.clone())]));
            // The target first: the picture read may still be bound as one, which would unbind it.
            context.OMSetRenderTargets(Some(&[Some(s.view.clone())]), None);
            context.PSSetShaderResources(0, Some(&[source]));
            context.RSSetState(None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: width, Height: height, MaxDepth: 1.0, ..Default::default() }]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.Draw(3, 0);
            // Let go of the picture, which the next frame is copied into.
            context.OMSetRenderTargets(None, None);
            context.PSSetShaderResources(0, Some(&[None]));
        }
    }

    fn make_sized(&self, sizes: [u32; 4]) -> windows::core::Result<Sized> {
        let d = &self.device;
        let (mut constants, mut target, mut view) = (None, None, None);
        let buffer = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
        let desc = D3D11_TEXTURE2D_DESC { BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, ..small((sizes[2], sizes[3])) };
        unsafe {
            d.CreateBuffer(&buffer, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: sizes.as_ptr().cast(), ..Default::default() }), Some(&mut constants))?;
            d.CreateTexture2D(&desc, None, Some(&mut target))?;
            let target = target.as_ref().expect("CreateTexture2D returned no texture");
            d.CreateRenderTargetView(target, None, Some(&mut view))?;
        }
        Ok(Sized { sizes, constants: made(constants)?, target: made(target)?, view: made(view)? })
    }

    /// The CPU-readable copy of an output picture.
    fn make_staging(&self, size: (u32, u32)) -> windows::core::Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..small(size) };
        let mut staging = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging))? };
        made(staging)
    }
}

fn made<T>(o: Option<T>) -> windows::core::Result<T> {
    o.ok_or_else(windows::core::Error::empty)
}

/// An output picture, not yet bound to anything.
fn small((width, height): (u32, u32)) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        ..Default::default()
    }
}

/// The recording's canvas made small on the graphics card and left there, for a recording at a
/// lower resolution where the driver's video processor does not work.
pub struct Smaller {
    shrinker: Shrinker,
    source: ID3D11ShaderResourceView,
    sized: Sized,
}

impl Smaller {
    /// Of `canvas`, `input`-sized, to `output`, which is no larger.
    pub fn new(device: &ID3D11Device, canvas: &ID3D11Texture2D, input: (u32, u32), output: (u32, u32)) -> windows::core::Result<Self> {
        let shrinker = made(Shrinker::new(device))?;
        let sized = shrinker.make_sized([input.0, input.1, output.0, output.1])?;
        let mut source = None;
        unsafe { device.CreateShaderResourceView(canvas, None, Some(&mut source))? };
        Ok(Self { shrinker, source: made(source)?, sized })
    }

    /// The small picture, as `draw` left it.
    pub fn picture(&self) -> &ID3D11Texture2D {
        &self.sized.target
    }

    /// Draws the canvas as it is now. The caller holds the context's lock.
    pub fn draw(&self, context: &ID3D11DeviceContext) {
        self.shrinker.draw(context, Some(self.source.clone()), &self.sized);
    }
}

/// `CONVERT_HLSL` compiled (`ps` as ps_4_0), as `PS` is.
const CONVERT_PS: &[u8] = &[
    68, 88, 66, 67, 3, 22, 137, 83, 174, 174, 155, 231, 47, 46, 166, 202, 254, 72, 234, 51,
    1, 0, 0, 0, 72, 3, 0, 0, 5, 0, 0, 0, 52, 0, 0, 0, 164, 0, 0, 0,
    216, 0, 0, 0, 12, 1, 0, 0, 204, 2, 0, 0, 82, 68, 69, 70, 104, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 28, 0, 0, 0, 0, 4, 255, 255,
    0, 1, 0, 0, 64, 0, 0, 0, 60, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0,
    4, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 1, 0, 0, 0, 13, 0, 0, 0,
    115, 114, 99, 0, 77, 105, 99, 114, 111, 115, 111, 102, 116, 32, 40, 82, 41, 32, 72, 76,
    83, 76, 32, 83, 104, 97, 100, 101, 114, 32, 67, 111, 109, 112, 105, 108, 101, 114, 32, 49,
    48, 46, 49, 0, 73, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0,
    32, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
    15, 3, 0, 0, 83, 86, 95, 80, 111, 115, 105, 116, 105, 111, 110, 0, 79, 83, 71, 78,
    44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0, 0, 83, 86, 95, 84,
    97, 114, 103, 101, 116, 0, 171, 171, 83, 72, 68, 82, 184, 1, 0, 0, 64, 0, 0, 0,
    110, 0, 0, 0, 88, 24, 0, 4, 0, 112, 16, 0, 0, 0, 0, 0, 85, 85, 0, 0,
    100, 32, 0, 4, 50, 16, 16, 0, 0, 0, 0, 0, 1, 0, 0, 0, 101, 0, 0, 3,
    242, 32, 16, 0, 0, 0, 0, 0, 104, 0, 0, 2, 3, 0, 0, 0, 27, 0, 0, 5,
    50, 0, 16, 0, 0, 0, 0, 0, 70, 16, 16, 0, 0, 0, 0, 0, 54, 0, 0, 8,
    194, 0, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 45, 0, 0, 7, 242, 0, 16, 0, 0, 0, 0, 0,
    70, 14, 16, 0, 0, 0, 0, 0, 70, 126, 16, 0, 0, 0, 0, 0, 54, 32, 0, 5,
    114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0, 47, 0, 0, 5,
    114, 0, 16, 0, 1, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0, 56, 0, 0, 10,
    114, 0, 16, 0, 1, 0, 0, 0, 70, 2, 16, 0, 1, 0, 0, 0, 2, 64, 0, 0,
    85, 85, 213, 62, 85, 85, 213, 62, 85, 85, 213, 62, 0, 0, 0, 0, 25, 0, 0, 5,
    114, 0, 16, 0, 1, 0, 0, 0, 70, 2, 16, 0, 1, 0, 0, 0, 50, 0, 0, 15,
    114, 0, 16, 0, 1, 0, 0, 0, 70, 2, 16, 0, 1, 0, 0, 0, 2, 64, 0, 0,
    61, 10, 135, 63, 61, 10, 135, 63, 61, 10, 135, 63, 0, 0, 0, 0, 2, 64, 0, 0,
    174, 71, 97, 189, 174, 71, 97, 189, 174, 71, 97, 189, 0, 0, 0, 0, 29, 0, 0, 10,
    114, 0, 16, 0, 2, 0, 0, 0, 2, 64, 0, 0, 28, 46, 77, 59, 28, 46, 77, 59,
    28, 46, 77, 59, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0, 56, 0, 0, 10,
    114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0,
    82, 184, 78, 65, 82, 184, 78, 65, 82, 184, 78, 65, 0, 0, 0, 0, 55, 0, 0, 9,
    114, 32, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 2, 0, 0, 0, 70, 2, 16, 0,
    0, 0, 0, 0, 70, 2, 16, 0, 1, 0, 0, 0, 54, 0, 0, 5, 130, 32, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 0, 0, 128, 63, 62, 0, 0, 1, 83, 84, 65, 84,
    116, 0, 0, 0, 13, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0,
    6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    3, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// Makes 16-bit floating point desktop pictures 8-bit BGRA. Some drivers hand those on now and
/// then even when asked for 8 bits (see `duplication::duplicate`); converted, they are not lost.
pub struct Converter {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    /// A copy of the 16-bit picture the shader can read, for one made without that.
    readable: Option<ID3D11Texture2D>,
}

impl Converter {
    /// `None` where it cannot work: a device below Direct3D 10.
    pub fn new(device: &ID3D11Device) -> Option<Self> {
        if unsafe { device.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_10_0.0 {
            return None;
        }
        let (mut vs, mut ps) = (None, None);
        unsafe {
            device.CreateVertexShader(VS, None, Some(&mut vs)).ok()?;
            device.CreatePixelShader(CONVERT_PS, None, Some(&mut ps)).ok()?;
        }
        Some(Self { vs: vs?, ps: ps?, readable: None })
    }

    /// Draws the 16-bit `from` into `to`, an 8-bit picture of the same size made to be drawn
    /// into. The caller holds the context's lock.
    pub fn convert(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, from: &ID3D11Texture2D, to: &ID3D11Texture2D) -> windows::core::Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { from.GetDesc(&mut desc) };
        let mut readable = from.clone();
        if desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0 {
            let same = self.readable.as_ref().is_some_and(|r| {
                let mut have = D3D11_TEXTURE2D_DESC::default();
                unsafe { r.GetDesc(&mut have) };
                (have.Width, have.Height, have.Format) == (desc.Width, desc.Height, desc.Format)
            });
            if !same {
                self.readable = None;
                let copy = D3D11_TEXTURE2D_DESC { MipLevels: 1, ArraySize: 1, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0, ..desc };
                let mut texture = None;
                unsafe { device.CreateTexture2D(&copy, None, Some(&mut texture))? };
                self.readable = texture;
            }
            readable = self.readable.clone().ok_or_else(windows::core::Error::empty)?;
            unsafe { context.CopyResource(&readable, from) };
        }
        // Views made each time, as the shrinker's: none keeps an old picture after a size change.
        let (mut source, mut view) = (None, None);
        unsafe {
            device.CreateShaderResourceView(&readable, None, Some(&mut source))?;
            device.CreateRenderTargetView(to, None, Some(&mut view))?;
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetShaderResources(0, Some(&[source]));
            context.RSSetState(None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: desc.Width as f32, Height: desc.Height as f32, MaxDepth: 1.0, ..Default::default() }]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.OMSetRenderTargets(Some(&[view]), None);
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None);
            context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_SHADER_MACRO, ID3DBlob};
    use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{HRESULT, PCSTR, s, w};

    #[test]
    fn the_built_in_shaders_are_the_source_compiled() {
        let library = unsafe { LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).unwrap() };
        let compiled = unsafe { compile(library) };
        let _ = unsafe { FreeLibrary(library) };
        let (vs, ps, convert) = compiled.expect("the shaders compile");
        assert!(vs == VS && ps == PS, "VS and PS must be HLSL compiled again");
        assert!(convert == CONVERT_PS, "CONVERT_PS must be CONVERT_HLSL compiled again: {convert:?}");
    }


    type D3DCompile = unsafe extern "system" fn(
        *const c_void,
        usize,
        PCSTR,
        *const D3D_SHADER_MACRO,
        *mut c_void,
        PCSTR,
        PCSTR,
        u32,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;

    unsafe fn compile(library: HMODULE) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let function = unsafe { GetProcAddress(library, s!("D3DCompile"))? };
        let d3d_compile: D3DCompile = unsafe { std::mem::transmute(function) };
        let one = |source: &str, entry: PCSTR, target: PCSTR| -> Option<Vec<u8>> {
            let mut code = std::ptr::null_mut();
            unsafe {
                d3d_compile(source.as_ptr().cast(), source.len(), PCSTR::null(), std::ptr::null(), std::ptr::null_mut(), entry, target, 0, 0, &mut code, std::ptr::null_mut()).ok().ok()?;
                // Copied out and freed while the compiler, which made it, is still loaded.
                let blob = ID3DBlob::from_raw(code);
                Some(std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()).to_vec())
            }
        };
        Some((one(HLSL, s!("vs"), s!("vs_4_0"))?, one(HLSL, s!("ps"), s!("ps_4_0"))?, one(CONVERT_HLSL, s!("ps"), s!("ps_4_0"))?))
    }

    /// The software device, and the graphics card where there is one (not on CI).
    fn devices() -> Vec<(ID3D11Device, ID3D11DeviceContext)> {
        [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE]
            .into_iter()
            .filter_map(|kind| {
                let (mut device, mut context) = (None, None);
                unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).ok()? };
                Some((device?, context?))
            })
            .collect()
    }

    fn picture(device: &ID3D11Device, (w, h): (u32, u32), bgra: &[u8]) -> (ID3D11Texture2D, D3D11_TEXTURE2D_DESC) {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: bgra.as_ptr().cast(), SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)).unwrap() };
        (texture.unwrap(), desc)
    }

    #[test]
    fn the_graphics_card_averages_exactly_as_the_cpu() {
        let devices = devices();
        assert!(!devices.is_empty(), "WARP is always there");
        for (device, context) in devices {
            let mut shrinker = Shrinker::new(&device).expect("runs Direct3D 10 shaders");
            assert!(shrinker.is_for(&device));
            // Sizes that do not divide evenly, a same-size copy, and a reuse after another size.
            for (source, output) in [((37, 23), (16, 9)), ((1920, 1080), (871, 489)), ((64, 64), (64, 64)), ((3837, 2161), (637, 358)), ((37, 23), (16, 9))] {
                let n = (source.0 * source.1 * 4) as usize;
                let bgra: Vec<u8> = (0..n).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
                let (texture, desc) = picture(&device, source, &bgra);
                let gpu = shrinker.shrink(&context, &texture, &desc, output).unwrap();
                let cpu = crate::capture::downscale(&bgra, (source.0 as usize, source.1 as usize), source.0 as usize * 4, (output.0 as usize, output.1 as usize));
                assert_eq!(gpu, cpu, "{source:?} to {output:?}");
            }
        }
    }

    #[test]
    fn a_16_bit_picture_is_made_8_bit_as_the_screen_shows_it() {
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
        // Half floats: 0, 2^-10 (on the straight part of the sRGB curve), 0.125, 0.25, 1 and 2
        // (brighter than white), with red, green and blue apart to check their order.
        let (zero, tiny, eighth, quarter, one, two) = (0x0000u16, 0x1400, 0x3000, 0x3400, 0x3C00, 0x4000);
        let rgba = [[one, quarter, zero, one], [tiny, eighth, two, one], [eighth, eighth, eighth, one]];
        let bgra: [[u8; 4]; 3] = [[0, 137, 255, 255], [255, 99, 3, 255], [99, 99, 99, 255]];
        for (device, context) in devices() {
            let mut converter = Converter::new(&device).expect("runs Direct3D 10 shaders");
            // A picture the shader can read, and one it cannot (copied first), each twice.
            for bind in [D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0] {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: 3,
                    Height: 1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: bind,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let data = D3D11_SUBRESOURCE_DATA { pSysMem: rgba.as_ptr().cast(), SysMemPitch: 3 * 8, SysMemSlicePitch: 0 };
                let (mut from, mut to, mut staging) = (None, None, None);
                let out = D3D11_TEXTURE2D_DESC { Format: DXGI_FORMAT_B8G8R8A8_UNORM, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..desc };
                let read = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..out };
                unsafe {
                    device.CreateTexture2D(&desc, Some(&data), Some(&mut from)).unwrap();
                    device.CreateTexture2D(&out, None, Some(&mut to)).unwrap();
                    device.CreateTexture2D(&read, None, Some(&mut staging)).unwrap();
                }
                let (from, to, staging) = (from.unwrap(), to.unwrap(), staging.unwrap());
                converter.convert(&device, &context, &from, &to).unwrap();
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                unsafe {
                    context.CopyResource(&staging, &to);
                    context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
                }
                let got = unsafe { std::slice::from_raw_parts(mapped.pData as *const [u8; 4], 3) }.to_vec();
                unsafe { context.Unmap(&staging, 0) };
                assert_eq!(got, bgra, "bind flags {bind}");
            }
        }
    }
}
