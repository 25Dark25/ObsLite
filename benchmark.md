# Benchmark

Obs Lite 0.9.5 against this branch, release builds, Windows 11, NVIDIA GPU, 1920×1080 screen at 60 Hz.

## Method

- `scripts/bench.ps1` starts the exe, skips 3 s, then samples every second: process CPU (% of one core), private RAM, dedicated VRAM, GPU engines (PDH), and the `--selftest` line (frames encoded / dropped).
- Per-thread CPU: time of each thread of the running app over 20 s.
- A still screen gives Desktop Duplication no new frames, so preview and capture numbers depend on what moves. Comparisons marked "motion" ran with a 300×300 square changing colour at 60 Hz on the captured screen.

```
powershell -ExecutionPolicy Bypass -File scripts/bench.ps1 -Exe target/release/obs-lite.exe -Arguments "--selftest 20 out.mp4" -Seconds 40
```

## Results

| Scenario | 0.9.5 | This branch |
|---|---|---|
| UI idle, preview on, CPU (still screen) | 2.9 % (preview at 5 fps) | **0.31 %** (preview at 30 fps) |
| UI idle, preview on, CPU (motion) | — | **0.86 %** (30 fps) |
| Recording 1080p60, CPU | 4.3 % | 3.1–5.0 % (within noise) |
| Recording 1080p60 + preview, CPU | 8.2 % | **3.7 %** |
| Recording 720p, CPU | 5.3 % | 2.7 % |
| Dropped frames | 0 | 0 |
| UI idle, private RAM | 150 MB | 160 MB |
| UI idle, dedicated VRAM | 58 MB | 92 MB |

The preview is 6× smoother (5 → 30 fps) and costs about 10× less CPU. RAM and VRAM go up a little: the shared preview textures and the swap chain stay on the GPU.

## Where the gains come from

| Change | Effect (measured) |
|---|---|
| Preview scaled down on the GPU (mipmaps) before any readback | capture frame 73 ms → 2.4 ms |
| Preview without CPU copy: D3D11 textures shared with OpenGL (`WGL_NV_DX_interop2`) | idle CPU 1.6 → 0.7 % at 5 fps |
| Preview presented by its own child window and DXGI swap chain, as OBS does: egui no longer redraws for each preview frame | 2.5 → 1.45 % at 30 fps (motion) |
| Desktop Duplication polls once per frame interval while the screen is still, instead of every 4 ms | capture thread 0.55 → 0.08 % (still) |
| System audio polled every 20 ms during silence instead of 5 ms | audio thread 0.47 → 0 % (silence) |
| NVENC through its SDK (12.0) instead of the Media Foundation MFT, Media Foundation kept as fallback | no measurable CPU or RAM change at 1080p60 |
| Repaint only when needed (meters moving, recording timer) | 4 repaints/s instead of 15 while recording silently |

## Per thread, app open, preview at 30 fps

| Thread | Before, still | After, still | Before, motion | After, motion |
|---|---|---|---|---|
| display-capture | 0.55 | 0.08 | 0.55 | 0.39 |
| audio-System | 0.47 | 0 | — | 0.08 |
| NVIDIA driver (D3D11) | 0.16 | 0 | 0.78 | 0.31 |
| UI (main) | — | 0.16 | ~0 | ~0 |
| **Total** | **1.17** | **0.31** | **1.33** | **0.86** |

## Not done

- Direct3D 12: no gain for this pipeline (capture, NV12 conversion and NVENC already stay on the GPU).
- Linux: the profiler counters (DRM fdinfo, thread times) were written but not compiled or measured on Linux here; CI is the first check.
