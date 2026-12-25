//! The canvas converted to NV12 for the encoder by two small shaders when
//! the output is the canvas's size: luma at full size, then chroma at half size, into the two
//! planes of the same texture. The video processor did it before, and still does when the picture
//! is scaled: on an Intel card it took about 50 MB (31 MB to make, 21 MB more at its first frame).
//! Where a driver has none that works, the canvas is made small first by the preview's shader.
//!
//! BT.709, limited range, worked out in whole numbers so the graphics card's result can be checked
//! to the byte. Chroma is the average of each 2x2 block. The video processor of an Intel card
//! takes only the left column of each pair: a red line one pixel wide in a right column then
//! lost all its colour and showed grey, and the left edge of a red shape was darker. Players
//! place chroma at the left column (H.264's default), half a pixel from where the average
//! belongs, which does not show.

use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_10_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_FORMAT_SUPPORT_RENDER_TARGET, D3D11_FORMAT_SUPPORT_TEXTURE2D,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RENDER_TARGET_VIEW_DESC_0,
    D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_RTV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::core::{Interface, Result};

use super::preview::Smaller;

/// What the shaders compute (see `luma` and `chroma` below for the same in Rust). Each pixel is
/// read as its 8-bit values; the coefficients are BT.709's in 16-bit fixed point, the chroma ones
/// adding up to 0 so that greys get exactly 128.
#[cfg(test)]
const HLSL: &str = r"
Texture2D<float4> canvas : register(t0);
int3 rgb(int x, int y) {
    return int3(round(canvas.Load(int3(x, y, 0)).rgb * 255));
}
float luma(float4 pos : SV_Position) : SV_Target {
    int3 c = rgb(int(pos.x), int(pos.y));
    return float(16 + ((11966 * c.r + 40254 * c.g + 4064 * c.b + 32768) >> 16)) / 255;
}
float2 chroma(float4 pos : SV_Position) : SV_Target {
    int x = int(pos.x) * 2;
    int top = int(pos.y) * 2;
    int3 s = rgb(x, top) + rgb(x + 1, top) + rgb(x, top + 1) + rgb(x + 1, top + 1);
    int cb = 128 + ((-6596 * s.r - 22188 * s.g + 28784 * s.b + 131072) >> 18);
    int cr = 128 + ((28784 * s.r - 26145 * s.g - 2639 * s.b + 131072) >> 18);
    return float2(cb, cr) / 255;
}
";

/// `HLSL` compiled (`luma` and `chroma` as ps_4_0) by the compiler that comes with Windows,
/// d3dcompiler_47.dll; a test checks that it still gives these bytes. The vertex shader is the
/// preview's (one triangle over the whole target).
const LUMA: &[u8] = &[
    68, 88, 66, 67, 15, 253, 70, 16, 235, 112, 119, 145, 107, 13, 245, 154, 215, 229, 239, 43,
    1, 0, 0, 0, 100, 3, 0, 0, 5, 0, 0, 0, 52, 0, 0, 0, 168, 0, 0, 0,
    220, 0, 0, 0, 16, 1, 0, 0, 232, 2, 0, 0, 82, 68, 69, 70, 108, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 28, 0, 0, 0, 0, 4, 255, 255,
    0, 1, 0, 0, 67, 0, 0, 0, 60, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0,
    4, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 1, 0, 0, 0, 13, 0, 0, 0,
    99, 97, 110, 118, 97, 115, 0, 77, 105, 99, 114, 111, 115, 111, 102, 116, 32, 40, 82, 41,
    32, 72, 76, 83, 76, 32, 83, 104, 97, 100, 101, 114, 32, 67, 111, 109, 112, 105, 108, 101,
    114, 32, 49, 48, 46, 49, 0, 171, 73, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0,
    8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0,
    0, 0, 0, 0, 15, 3, 0, 0, 83, 86, 95, 80, 111, 115, 105, 116, 105, 111, 110, 0,
    79, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 14, 0, 0,
    83, 86, 95, 84, 97, 114, 103, 101, 116, 0, 171, 171, 83, 72, 68, 82, 208, 1, 0, 0,
    64, 0, 0, 0, 116, 0, 0, 0, 88, 24, 0, 4, 0, 112, 16, 0, 0, 0, 0, 0,
    85, 85, 0, 0, 100, 32, 0, 4, 50, 16, 16, 0, 0, 0, 0, 0, 1, 0, 0, 0,
    101, 0, 0, 3, 18, 32, 16, 0, 0, 0, 0, 0, 104, 0, 0, 2, 1, 0, 0, 0,
    27, 0, 0, 5, 50, 0, 16, 0, 0, 0, 0, 0, 70, 16, 16, 0, 0, 0, 0, 0,
    54, 0, 0, 8, 194, 0, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 45, 0, 0, 7, 242, 0, 16, 0,
    0, 0, 0, 0, 70, 14, 16, 0, 0, 0, 0, 0, 70, 126, 16, 0, 0, 0, 0, 0,
    56, 0, 0, 10, 114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    2, 64, 0, 0, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 0, 0,
    64, 0, 0, 5, 114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    27, 0, 0, 5, 114, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    38, 0, 0, 11, 0, 208, 0, 0, 50, 0, 16, 0, 0, 0, 0, 0, 70, 0, 16, 0,
    0, 0, 0, 0, 2, 64, 0, 0, 190, 46, 0, 0, 62, 157, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0, 26, 0, 16, 0,
    0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 35, 0, 0, 9, 18, 0, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 224, 15, 0, 0, 42, 0, 16, 0, 0, 0, 0, 0,
    10, 0, 16, 0, 0, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0,
    10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 0, 128, 0, 0, 42, 0, 0, 7,
    18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0,
    16, 0, 0, 0, 30, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 16, 0, 0, 0, 43, 0, 0, 5, 18, 0, 16, 0,
    0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 56, 0, 0, 7, 18, 32, 16, 0,
    0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 129, 128, 128, 59,
    62, 0, 0, 1, 83, 84, 65, 84, 116, 0, 0, 0, 15, 0, 0, 0, 1, 0, 0, 0,
    0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0,
];
const CHROMA: &[u8] = &[
    68, 88, 66, 67, 140, 186, 167, 165, 193, 124, 119, 249, 156, 54, 95, 196, 191, 106, 229, 106,
    1, 0, 0, 0, 36, 6, 0, 0, 5, 0, 0, 0, 52, 0, 0, 0, 168, 0, 0, 0,
    220, 0, 0, 0, 16, 1, 0, 0, 168, 5, 0, 0, 82, 68, 69, 70, 108, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 28, 0, 0, 0, 0, 4, 255, 255,
    0, 1, 0, 0, 67, 0, 0, 0, 60, 0, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0,
    4, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 1, 0, 0, 0, 13, 0, 0, 0,
    99, 97, 110, 118, 97, 115, 0, 77, 105, 99, 114, 111, 115, 111, 102, 116, 32, 40, 82, 41,
    32, 72, 76, 83, 76, 32, 83, 104, 97, 100, 101, 114, 32, 67, 111, 109, 112, 105, 108, 101,
    114, 32, 49, 48, 46, 49, 0, 171, 73, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0,
    8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0,
    0, 0, 0, 0, 15, 3, 0, 0, 83, 86, 95, 80, 111, 115, 105, 116, 105, 111, 110, 0,
    79, 83, 71, 78, 44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 3, 12, 0, 0,
    83, 86, 95, 84, 97, 114, 103, 101, 116, 0, 171, 171, 83, 72, 68, 82, 144, 4, 0, 0,
    64, 0, 0, 0, 36, 1, 0, 0, 88, 24, 0, 4, 0, 112, 16, 0, 0, 0, 0, 0,
    85, 85, 0, 0, 100, 32, 0, 4, 50, 16, 16, 0, 0, 0, 0, 0, 1, 0, 0, 0,
    101, 0, 0, 3, 50, 32, 16, 0, 0, 0, 0, 0, 104, 0, 0, 2, 5, 0, 0, 0,
    27, 0, 0, 5, 50, 0, 16, 0, 0, 0, 0, 0, 70, 16, 16, 0, 0, 0, 0, 0,
    41, 0, 0, 7, 50, 0, 16, 0, 0, 0, 0, 0, 70, 0, 16, 0, 0, 0, 0, 0,
    1, 64, 0, 0, 1, 0, 0, 0, 54, 0, 0, 5, 66, 0, 16, 0, 0, 0, 0, 0,
    1, 64, 0, 0, 0, 0, 0, 0, 45, 0, 0, 7, 242, 0, 16, 0, 1, 0, 0, 0,
    70, 10, 16, 0, 0, 0, 0, 0, 70, 126, 16, 0, 0, 0, 0, 0, 56, 0, 0, 10,
    242, 0, 16, 0, 1, 0, 0, 0, 70, 2, 16, 0, 1, 0, 0, 0, 2, 64, 0, 0,
    0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 64, 0, 0, 5,
    242, 0, 16, 0, 1, 0, 0, 0, 70, 14, 16, 0, 1, 0, 0, 0, 27, 0, 0, 5,
    242, 0, 16, 0, 1, 0, 0, 0, 70, 14, 16, 0, 1, 0, 0, 0, 54, 0, 0, 5,
    194, 0, 16, 0, 2, 0, 0, 0, 86, 9, 16, 0, 0, 0, 0, 0, 30, 0, 0, 10,
    50, 0, 16, 0, 2, 0, 0, 0, 70, 0, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0,
    1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 45, 0, 0, 7,
    242, 0, 16, 0, 3, 0, 0, 0, 134, 15, 16, 0, 2, 0, 0, 0, 70, 126, 16, 0,
    0, 0, 0, 0, 45, 0, 0, 7, 242, 0, 16, 0, 4, 0, 0, 0, 70, 15, 16, 0,
    2, 0, 0, 0, 70, 126, 16, 0, 0, 0, 0, 0, 54, 0, 0, 5, 130, 0, 16, 0,
    0, 0, 0, 0, 26, 0, 16, 0, 2, 0, 0, 0, 45, 0, 0, 7, 242, 0, 16, 0,
    0, 0, 0, 0, 198, 10, 16, 0, 0, 0, 0, 0, 70, 126, 16, 0, 0, 0, 0, 0,
    56, 0, 0, 10, 242, 0, 16, 0, 0, 0, 0, 0, 70, 2, 16, 0, 0, 0, 0, 0,
    2, 64, 0, 0, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67,
    64, 0, 0, 5, 242, 0, 16, 0, 0, 0, 0, 0, 70, 14, 16, 0, 0, 0, 0, 0,
    27, 0, 0, 5, 242, 0, 16, 0, 0, 0, 0, 0, 70, 14, 16, 0, 0, 0, 0, 0,
    56, 0, 0, 10, 242, 0, 16, 0, 2, 0, 0, 0, 70, 2, 16, 0, 4, 0, 0, 0,
    2, 64, 0, 0, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67,
    64, 0, 0, 5, 242, 0, 16, 0, 2, 0, 0, 0, 70, 14, 16, 0, 2, 0, 0, 0,
    27, 0, 0, 5, 242, 0, 16, 0, 2, 0, 0, 0, 70, 14, 16, 0, 2, 0, 0, 0,
    56, 0, 0, 10, 242, 0, 16, 0, 3, 0, 0, 0, 70, 2, 16, 0, 3, 0, 0, 0,
    2, 64, 0, 0, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67, 0, 0, 127, 67,
    64, 0, 0, 5, 242, 0, 16, 0, 3, 0, 0, 0, 70, 14, 16, 0, 3, 0, 0, 0,
    27, 0, 0, 5, 242, 0, 16, 0, 3, 0, 0, 0, 70, 14, 16, 0, 3, 0, 0, 0,
    30, 0, 0, 7, 242, 0, 16, 0, 1, 0, 0, 0, 70, 14, 16, 0, 1, 0, 0, 0,
    70, 14, 16, 0, 3, 0, 0, 0, 30, 0, 0, 7, 242, 0, 16, 0, 0, 0, 0, 0,
    70, 14, 16, 0, 0, 0, 0, 0, 70, 14, 16, 0, 1, 0, 0, 0, 30, 0, 0, 7,
    242, 0, 16, 0, 0, 0, 0, 0, 70, 14, 16, 0, 2, 0, 0, 0, 70, 14, 16, 0,
    0, 0, 0, 0, 38, 0, 0, 8, 0, 208, 0, 0, 18, 0, 16, 0, 1, 0, 0, 0,
    26, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 223, 153, 255, 255, 35, 0, 0, 9,
    130, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 112, 112, 0, 0, 58, 0, 16, 0,
    0, 0, 0, 0, 10, 0, 16, 0, 1, 0, 0, 0, 35, 0, 0, 9, 130, 0, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 177, 245, 255, 255, 42, 0, 16, 0, 0, 0, 0, 0,
    58, 0, 16, 0, 0, 0, 0, 0, 30, 0, 0, 7, 130, 0, 16, 0, 0, 0, 0, 0,
    58, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 0, 0, 2, 0, 42, 0, 0, 7,
    130, 0, 16, 0, 0, 0, 0, 0, 58, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0,
    18, 0, 0, 0, 30, 0, 0, 7, 130, 0, 16, 0, 0, 0, 0, 0, 58, 0, 16, 0,
    0, 0, 0, 0, 1, 64, 0, 0, 128, 0, 0, 0, 38, 0, 0, 11, 0, 208, 0, 0,
    50, 0, 16, 0, 0, 0, 0, 0, 70, 0, 16, 0, 0, 0, 0, 0, 2, 64, 0, 0,
    60, 230, 255, 255, 84, 169, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 30, 0, 0, 7,
    18, 0, 16, 0, 0, 0, 0, 0, 26, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0,
    0, 0, 0, 0, 35, 0, 0, 9, 18, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0,
    112, 112, 0, 0, 42, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    30, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0,
    1, 64, 0, 0, 0, 0, 2, 0, 42, 0, 0, 7, 18, 0, 16, 0, 0, 0, 0, 0,
    10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0, 18, 0, 0, 0, 30, 0, 0, 7,
    18, 0, 16, 0, 0, 0, 0, 0, 10, 0, 16, 0, 0, 0, 0, 0, 1, 64, 0, 0,
    128, 0, 0, 0, 43, 0, 0, 5, 50, 0, 16, 0, 1, 0, 0, 0, 198, 0, 16, 0,
    0, 0, 0, 0, 56, 0, 0, 10, 50, 32, 16, 0, 0, 0, 0, 0, 70, 0, 16, 0,
    1, 0, 0, 0, 2, 64, 0, 0, 129, 128, 128, 59, 129, 128, 128, 59, 0, 0, 0, 0,
    0, 0, 0, 0, 62, 0, 0, 1, 83, 84, 65, 84, 116, 0, 0, 0, 40, 0, 0, 0,
    5, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 9, 0, 0, 0, 17, 0, 0, 0,
    0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
    10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// Y of an 8-bit RGB pixel, as the `luma` shader.
fn luma([r, g, b]: [i32; 3]) -> u8 {
    (16 + ((11966 * r + 40254 * g + 4064 * b + 32768) >> 16)) as u8
}

/// Cb and Cr of the sum of four RGB pixels (a 2x2 block), as the `chroma` shader.
fn chroma([r, g, b]: [i32; 3]) -> [u8; 2] {
    let cb = 128 + ((-6596 * r - 22188 * g + 28784 * b + 131072) >> 18);
    let cr = 128 + ((28784 * r - 26145 * g - 2639 * b + 131072) >> 18);
    [cb as u8, cr as u8]
}

/// What the shaders make of a BGRA picture (`width` and `height` even): the luma rows, then the
/// chroma rows (Cb and Cr in turn).
fn nv12(bgra: &[u8], width: usize, height: usize) -> Vec<u8> {
    let rgb = |x: usize, y: usize| {
        let p = &bgra[(y * width + x) * 4..];
        [i32::from(p[2]), i32::from(p[1]), i32::from(p[0])]
    };
    let mut out = Vec::with_capacity(width * height * 3 / 2);
    for y in 0..height {
        out.extend((0..width).map(|x| luma(rgb(x, y))));
    }
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let block = [rgb(x, y), rgb(x + 1, y), rgb(x, y + 1), rgb(x + 1, y + 1)];
            out.extend(chroma([0, 1, 2].map(|i| block.iter().map(|p| p[i]).sum())));
        }
    }
    out
}

/// The shaders, and the canvas they read, for one device.
pub struct Shaders {
    context: ID3D11DeviceContext,
    lock: ID3D11Multithread,
    vs: ID3D11VertexShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    canvas: ID3D11ShaderResourceView,
    size: (u32, u32),
    /// Draws the picture read here, for a canvas larger than `size`.
    smaller: Option<Smaller>,
}

/// The two planes of an NV12 texture, as targets to draw into.
pub struct Planes {
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
}

impl Shaders {
    /// For `canvas`, `size` (BGRA): `None` where the graphics card cannot draw into NV12, or
    /// draws it wrong (some older drivers put the chroma into the luma plane): tried once on a
    /// small picture, read back. The video processor converts then.
    pub fn new(device: &ID3D11Device, canvas: &ID3D11Texture2D, size: (u32, u32)) -> Option<Self> {
        let needed = (D3D11_FORMAT_SUPPORT_TEXTURE2D.0 | D3D11_FORMAT_SUPPORT_RENDER_TARGET.0) as u32;
        let supported = unsafe { device.CheckFormatSupport(DXGI_FORMAT_NV12) }.unwrap_or(0);
        if !size.0.is_multiple_of(2) || !size.1.is_multiple_of(2) || supported & needed != needed || !draws_right(device) {
            return None;
        }
        Self::reading(device, canvas, size).ok()
    }

    /// As `new`, for a `canvas` of `input` size, larger than `size`: it is made small first.
    pub fn scaled(device: &ID3D11Device, canvas: &ID3D11Texture2D, input: (u32, u32), size: (u32, u32)) -> Option<Self> {
        let smaller = Smaller::new(device, canvas, input, size).ok()?;
        let shaders = Self::new(device, smaller.picture(), size)?;
        Some(Self { smaller: Some(smaller), ..shaders })
    }

    fn reading(device: &ID3D11Device, canvas: &ID3D11Texture2D, size: (u32, u32)) -> Result<Self> {
        if unsafe { device.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_10_0.0 {
            return Err(windows::core::Error::empty());
        }
        let (mut vs, mut luma, mut chroma, mut view) = (None, None, None, None);
        unsafe {
            device.CreateVertexShader(super::preview::VS, None, Some(&mut vs))?;
            device.CreatePixelShader(LUMA, None, Some(&mut luma))?;
            device.CreatePixelShader(CHROMA, None, Some(&mut chroma))?;
            device.CreateShaderResourceView(canvas, None, Some(&mut view))?;
        }
        let context = unsafe { device.GetImmediateContext()? };
        let lock = context.cast()?;
        fn made<T>(o: Option<T>) -> Result<T> {
            o.ok_or_else(windows::core::Error::empty)
        }
        Ok(Self { context, lock, vs: made(vs)?, luma: made(luma)?, chroma: made(chroma)?, canvas: made(view)?, size, smaller: None })
    }

    /// The planes of `texture`, an NV12 texture of the canvas's size made to be drawn into.
    pub fn planes(&self, device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<Planes> {
        let view = |format: DXGI_FORMAT| -> Result<ID3D11RenderTargetView> {
            // The format picks the plane: R8 the luma, R8G8 the chroma.
            let desc = D3D11_RENDER_TARGET_VIEW_DESC {
                Format: format,
                ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } },
            };
            let mut view = None;
            unsafe { device.CreateRenderTargetView(texture, Some(&desc), Some(&mut view))? };
            view.ok_or_else(windows::core::Error::empty)
        };
        Ok(Planes { luma: view(DXGI_FORMAT_R8_UNORM)?, chroma: view(DXGI_FORMAT_R8G8_UNORM)? })
    }

    /// Draws the canvas into `planes`.
    pub fn convert(&self, planes: &Planes) {
        let (c, (width, height)) = (&self.context, self.size);
        let viewport = |w: u32, h: u32| [D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }];
        unsafe {
            // Capture, the preview and the encoder use the same context: none of their calls may
            // come between these, which all set what they draw with.
            self.lock.Enter();
            if let Some(smaller) = &self.smaller {
                smaller.draw(c);
            }
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.RSSetState(None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            // The target first: the canvas may still be bound as one, which would unbind it as
            // the picture read.
            c.OMSetRenderTargets(Some(&[Some(planes.luma.clone())]), None);
            c.PSSetShaderResources(0, Some(&[Some(self.canvas.clone())]));
            c.RSSetViewports(Some(&viewport(width, height)));
            c.PSSetShader(&self.luma, None);
            c.Draw(3, 0);
            c.OMSetRenderTargets(Some(&[Some(planes.chroma.clone())]), None);
            c.RSSetViewports(Some(&viewport(width / 2, height / 2)));
            c.PSSetShader(&self.chroma, None);
            c.Draw(3, 0);
            // Let go of the canvas, which the next frame is drawn into.
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None]));
            self.lock.Leave();
        }
    }
}

/// A 16x16 picture of many colours (and alphas, which are left out), for the check.
fn pattern() -> Vec<u8> {
    (0..16u32 * 16)
        .flat_map(|i| {
            let (x, y) = (i % 16, i / 16);
            [(x * 17) as u8, (y * 17) as u8, ((x * 7 + y * 13) * 11 % 256) as u8, [0, 128, 255][(i % 3) as usize]]
        })
        .collect()
}

/// Whether the shaders draw `pattern` into NV12 on this card as `nv12` does.
fn draws_right(device: &ID3D11Device) -> bool {
    let check = || -> Result<bool> {
        let bgra = pattern();
        let picture = texture(device, (16, 16), DXGI_FORMAT_B8G8R8A8_UNORM, Some(&bgra))?;
        let shaders = Shaders::reading(device, &picture, (16, 16))?;
        let target = texture(device, (16, 16), DXGI_FORMAT_NV12, None)?;
        shaders.convert(&shaders.planes(device, &target)?);
        Ok(read(device, &target, (16, 16))? == nv12(&bgra, 16, 16))
    };
    check().unwrap_or(false)
}

/// A `size` texture: a picture to read (BGRA, with its pixels), or NV12 to draw into.
pub(super) fn texture(device: &ID3D11Device, (width, height): (u32, u32), format: DXGI_FORMAT, pixels: Option<&[u8]>) -> Result<ID3D11Texture2D> {
    let bind = if pixels.is_some() { D3D11_BIND_SHADER_RESOURCE } else { windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = pixels.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 });
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, data.as_ref().map(|d| d as *const _), Some(&mut texture))? };
    texture.ok_or_else(windows::core::Error::empty)
}

/// The bytes of an NV12 texture, as `nv12` lays them out.
pub(super) fn read(device: &ID3D11Device, texture: &ID3D11Texture2D, (width, height): (u32, u32)) -> Result<Vec<u8>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging))? };
    let staging = staging.ok_or_else(windows::core::Error::empty)?;
    let context = unsafe { device.GetImmediateContext()? };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.CopyResource(&staging, texture);
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
    }
    let (width, height, pitch) = (width as usize, height as usize, mapped.RowPitch as usize);
    // The chroma rows follow the luma rows, at the same pitch.
    let rows = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * (height * 3 / 2 - 1) + width) };
    let out = (0..height * 3 / 2).flat_map(|y| &rows[y * pitch..y * pitch + width]).copied().collect();
    unsafe { context.Unmap(&staging, 0) };
    Ok(out)
}

#[cfg(test)]
/// A picture of every kind of colour, alpha included (which is left out).
pub(super) fn noise((width, height): (u32, u32)) -> Vec<u8> {
    let mut state = 0x2545_F491u32;
    (0..width * height * 4)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::Graphics::Direct3D::{D3D_SHADER_MACRO, ID3DBlob};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{HRESULT, Interface, PCSTR, s, w};

    type D3DCompile = unsafe extern "system" fn(*const c_void, usize, PCSTR, *const D3D_SHADER_MACRO, *mut c_void, PCSTR, PCSTR, u32, u32, *mut *mut c_void, *mut *mut c_void) -> HRESULT;

    unsafe fn compile(library: HMODULE) -> Option<(Vec<u8>, Vec<u8>)> {
        let function = unsafe { GetProcAddress(library, s!("D3DCompile"))? };
        let d3d_compile: D3DCompile = unsafe { std::mem::transmute(function) };
        let one = |entry: PCSTR| -> Option<Vec<u8>> {
            let (mut code, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
            unsafe {
                let r = d3d_compile(HLSL.as_ptr().cast(), HLSL.len(), PCSTR::null(), std::ptr::null(), std::ptr::null_mut(), entry, s!("ps_4_0"), 0, 0, &mut code, &mut errors);
                if !errors.is_null() {
                    let e = ID3DBlob::from_raw(errors);
                    eprintln!("{}", String::from_utf8_lossy(std::slice::from_raw_parts(e.GetBufferPointer() as *const u8, e.GetBufferSize())));
                }
                r.ok().ok()?;
                let blob = ID3DBlob::from_raw(code);
                Some(std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()).to_vec())
            }
        };
        Some((one(s!("luma"))?, one(s!("chroma"))?))
    }

    #[test]
    fn the_built_in_shaders_are_the_source_compiled() {
        let library = unsafe { LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).unwrap() };
        let compiled = unsafe { compile(library) };
        let _ = unsafe { FreeLibrary(library) };
        let (luma, chroma) = compiled.expect("the shaders compile");
        assert!(luma == LUMA && chroma == CHROMA, "LUMA and CHROMA must be HLSL compiled again");
    }

    #[test]
    fn colours_go_to_the_ends_of_the_limited_range() {
        let pixel = |r: u8, g: u8, b: u8| nv12(&[b, g, r, 255].repeat(4), 2, 2);
        // Y four times, then Cb and Cr.
        assert_eq!(pixel(0, 0, 0)[3..], [16, 128, 128]);
        assert_eq!(pixel(255, 255, 255)[3..], [235, 128, 128]);
        assert_eq!(pixel(128, 128, 128)[4..], [128, 128], "a grey has colour");
        assert_eq!(pixel(0, 0, 255)[4], 240, "blue");
        assert_eq!(pixel(255, 255, 0)[4], 16, "yellow");
        assert_eq!(pixel(255, 0, 0)[5], 240, "red");
        assert_eq!(pixel(0, 255, 255)[5], 16, "cyan");
    }

    #[test]
    fn chroma_is_the_average_of_each_block() {
        // One red pixel in a row of 6, on two rows: chroma column c is the 2x2 block of pixels
        // 2c and 2c + 1, so red shows at a quarter in column 1 from pixel 2 and from pixel 3.
        let cr = |column: usize| {
            let mut bgra = vec![0; 6 * 2 * 4];
            bgra[column * 4..][..4].copy_from_slice(&[0, 0, 255, 255]);
            nv12(&bgra, 6, 2)[12..].chunks(2).map(|c| c[1]).collect::<Vec<u8>>()
        };
        assert_eq!(cr(2), [128, chroma([255, 0, 0])[1], 128]);
        assert_eq!(chroma([255, 0, 0])[1], 128 + (240 - 128) / 4, "a quarter of red's 240");
        assert_eq!(cr(3), cr(2), "the right column counts as much as the left");
    }

    /// The software device, and the graphics card where there is one (not on CI).
    fn devices() -> Vec<ID3D11Device> {
        use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
        use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice};
        [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE]
            .into_iter()
            .filter_map(|kind| {
                let mut device = None;
                unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None).ok()? };
                device
            })
            .collect()
    }

    #[test]
    fn the_graphics_card_converts_exactly_as_the_cpu() {
        let size = (64, 36);
        let bgra = noise(size);
        for device in devices() {
            let picture = texture(&device, size, DXGI_FORMAT_B8G8R8A8_UNORM, Some(&bgra)).unwrap();
            let shaders = Shaders::new(&device, &picture, size).expect("no shaders on this device");
            let target = texture(&device, size, DXGI_FORMAT_NV12, None).unwrap();
            shaders.convert(&shaders.planes(&device, &target).unwrap());
            let out = read(&device, &target, size).unwrap();
            assert!(out == nv12(&bgra, 64, 36), "the shaders and the CPU differ");
            assert!(Shaders::new(&device, &picture, (63, 36)).is_none(), "NV12 needs even sizes");
        }
    }

    #[test]
    fn a_larger_canvas_is_made_small_and_converted_exactly_as_the_cpu() {
        for (input, size) in [((64, 36), (32, 18)), ((101, 57), (64, 36))] {
            let bgra = noise(input);
            let (w, h) = (input.0 as usize, input.1 as usize);
            let mut small = crate::capture::downscale(&bgra, (w, h), w * 4, (size.0 as usize, size.1 as usize));
            // It gives RGBA.
            small.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            for device in devices() {
                let picture = texture(&device, input, DXGI_FORMAT_B8G8R8A8_UNORM, Some(&bgra)).unwrap();
                let shaders = Shaders::scaled(&device, &picture, input, size).expect("no shaders on this device");
                let target = texture(&device, size, DXGI_FORMAT_NV12, None).unwrap();
                shaders.convert(&shaders.planes(&device, &target).unwrap());
                assert!(read(&device, &target, size).unwrap() == nv12(&small, size.0 as usize, size.1 as usize), "{input:?} to {size:?}");
            }
        }
    }
}
