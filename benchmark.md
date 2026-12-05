# Benchmark

This branch (PR) against upstream `main` (86f702c), both release builds, run back to back on the same machine.

## Machine

| | |
|---|---|
| CPU | AMD Ryzen 7 7800X3D, 8 cores / 16 threads |
| GPU | NVIDIA GeForce RTX 4080 SUPER, driver 32.0.16.2147 (the Ryzen iGPU is also present, unused) |
| RAM | 32 GB DDR5-6000 |
| OS | Windows 11 Pro, build 26300 |
| Captured screen | 1920×1080 at 60 Hz, primary |

## Method

`scripts/bench.ps1` starts the exe and measures only that process:

- **CPU, % of one core**: the process's CPU time over the measured span. 100 % = one thread fully busy.
- **CPU, % of all threads**: the same divided by the 16 logical processors. This is what Task Manager shows.
- **Per thread**: CPU time of each thread between the start and the end of the span, grouped by thread name. Threads without a name are labelled by the module they started in (`nvwgf2umx.dll` = NVIDIA D3D11 driver). Windows counts thread time in 15.6 ms ticks, so a single value is ±0.1.
- **RAM**: private bytes, averaged over the span. **VRAM**: dedicated GPU memory of the process.
- **GPU**: per engine type, the busiest engine of that type, averaged over the span (as Task Manager does).
- 8 s of start-up are skipped. Each line is the mean of 2 or 3 runs, alternating builds.
- `-Motion` puts a 300×300 square that changes colour at 60 Hz on the primary screen. A still screen sends Desktop Duplication no new frames, so preview cost depends on what moves.

```
powershell -ExecutionPolicy Bypass -File scripts/bench.ps1 -Exe target/release/obs-lite.exe -Seconds 25 -Motion
powershell -ExecutionPolicy Bypass -File scripts/bench.ps1 -Exe target/release/obs-lite.exe -Arguments "--selftest 30 out.mp4 preview" -Seconds 26 -Motion
powershell -ExecutionPolicy Bypass -File scripts/bench.ps1 -Exe x -Hardware
```

The UI runs keep the app's saved settings: the preview runs at 5 fps on `main` and 30 fps on the PR. The recording runs use `--selftest` (no window; its preview is 5 fps on both builds).

## Results

| Scenario | Build | CPU, % of one core | CPU, % of all 16 threads | Private RAM MB | VRAM MB | GPU 3D % | GPU encode % |
|---|---|---|---|---|---|---|---|
| UI idle, preview on, still screen | main | 2.97 | 0.186 | 154 | 60 | 0.82 | 0.00 |
|  | **PR** | 0.58 | 0.036 | 160 | 89 | 0.16 | 0.00 |
| UI idle, preview on, screen moving | main | 3.42 | 0.214 | 151 | 59 | 1.09 | 0.00 |
|  | **PR** | 1.25 | 0.078 | 162 | 89 | 1.03 | 0.00 |
| Recording 1080p60 (no UI) | main | 5.17 | 0.323 | 171 | 96 | 1.52 | 10.10 |
|  | **PR** | 5.33 | 0.334 | 177 | 102 | 1.68 | 11.70 |
| Recording 1080p60 + preview (no UI) | main | 8.11 | 0.506 | 183 | 96 | 2.21 | 10.26 |
|  | **PR** | 4.96 | 0.309 | 193 | 113 | 1.90 | 12.05 |

Every run (% of one core):

| Scenario | main → PR, every pass (% of one core) |
|---|---|
| UI idle, preview on, still screen | 2.88 / 3.07 → 0.72 / 0.45 |
| UI idle, preview on, screen moving | 3.61 / 3.53 / 3.13 → 0.27 / 1.89 / 1.59 |
| Recording 1080p60 (no UI) | 4.44 / 5.89 → 6.06 / 4.61 |
| Recording 1080p60 + preview (no UI) | 7.59 / 8.62 → 5.13 / 4.78 |

Dropped frames, 15 s self-test with motion: `main` 2 of 892 (Media Foundation NVENC MFT), PR 0 of 898 (NVENC SDK).

## Summary

- UI idle: **−80 % CPU** with a still screen (2.97 → 0.58 % of one core) and **−63 %** with a moving screen (3.42 → 1.25 %), while the preview runs 6× more often (5 → 30 fps).
- Recording with preview: **−39 % CPU** (8.11 → 4.96 %).
- Recording alone: unchanged (5.17 → 5.33 %, within run-to-run spread). NVENC through its SDK costs the same CPU as the Media Foundation MFT; it loads the GPU encoder a bit more (P4 preset) and dropped no frames.
- Cost: +6 to +10 MB RAM and +6 to +30 MB VRAM (preview textures shared on the GPU, swap chain).

## Per thread (% of one core)

**UI idle, preview on, still screen**

| Thread | main | PR |
|---|---|---|
| NVIDIA D3D11 driver threads | 1.27 | 0.04 |
| display-capture | 0.95 | 0.14 |
| main (UI) | 0.41 | 0.09 |
| NVIDIA OpenGL driver threads | 0.23 | 0.14 |
| audio-System | 0.14 | 0.18 |

**UI idle, preview on, screen moving**

| Thread | main | PR |
|---|---|---|
| NVIDIA D3D11 driver threads | 1.61 | 0.40 |
| display-capture | 0.99 | 0.54 |
| main (UI) | 0.29 | 0.06 |
| audio-System | 0.25 | 0.23 |
| NVIDIA OpenGL driver threads | 0.21 | 0.02 |

**Recording 1080p60 (no UI)**

| Thread | main | PR |
|---|---|---|
| NVIDIA D3D11 driver threads | 0.86 | 1.58 |
| display-capture | 0.00 | 1.02 |
| video-encoder | 0.90 | 0.55 |
| audio-encoder | 0.81 | 0.77 |
| Windows thread pool | 0.64 | 0.22 |
| video-frames | 0.59 | 0.64 |
| unnamed obs-lite threads | 0.51 | 0.00 |
| audio-System | 0.30 | 0.26 |
| audio-mixer | 0.26 | 0.13 |
| Windows Graphics Capture | 0.09 | 0.00 |

**Recording 1080p60 + preview (no UI)**

| Thread | main | PR |
|---|---|---|
| NVIDIA D3D11 driver threads | 2.56 | 0.43 |
| unnamed obs-lite threads | 2.17 | 0.00 |
| display-capture | 0.00 | 1.58 |
| video-encoder | 0.64 | 1.16 |
| audio-encoder | 0.90 | 0.94 |
| video-frames | 0.85 | 0.34 |
| Windows thread pool | 0.52 | 0.17 |
| audio-System | 0.22 | 0.22 |
| audio-mixer | 0.21 | 0.09 |
| main (UI) | 0.00 | 0.04 |

## Where the gains come from

| Change | Effect |
|---|---|
| Preview scaled down on the GPU (mipmaps) before readback | capture frame 73 ms → 2.4 ms in the profiler |
| Preview kept on the GPU: D3D11 textures shared with OpenGL (`WGL_NV_DX_interop2`) | no CPU copy, no texture upload |
| Preview presented by a child window with its own DXGI swap chain, as OBS does | egui no longer repaints for each preview frame: `main (UI)` thread ~0.1 % |
| Desktop Duplication polls once per frame interval while the screen is still, not every 4 ms | `display-capture` 0.9–1.0 → 0.1–0.3 % on a still screen |
| System audio polled every 20 ms during silence instead of 5 ms | `audio-System` thread lower in silence |
| NVENC SDK instead of the Media Foundation MFT, MFT kept as fallback | same CPU, 0 dropped frames |

## Not done

- Direct3D 12: no gain for this pipeline (capture, NV12 conversion and NVENC already stay on the GPU).
- Linux: not measured.
