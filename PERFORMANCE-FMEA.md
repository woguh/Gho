# Gho performance and preview FMEA

Scores estimate severity (S), occurrence (O), and difficulty of detection (D) on a 1–10 scale. RPN is S × O × D. Safety of user files takes precedence over numerical rank. Residual scores describe risk after the listed controls, rather than measured failure rates.

| Failure mode and effect | Cause | Initial S/O/D (RPN) | Implementation control and check | Residual S/O/D (RPN) |
| --- | --- | --- | --- | --- |
| Copy replaces an existing destination or produces incomplete output | Parallel workers encounter conflicts, errors, or cancellation | 10/4/7 (280) | Fast path preflights eligible local copies, uses Windows fallback for conflicts and unsupported cases, tracks completed copies for undo, and removes partial files. Fixtures check file bytes, timestamps, streams, conflicts, and cancellation. | 10/2/3 (60) |
| Index retains deleted entries or becomes stale after a restart | Folder-removal journal events arrive asynchronously or the service reconnects | 7/5/6 (210) | Drop deleted descendants, reclaim overlay storage, resume from the existing journal position, and fall back to a rescan when that position can no longer be read. Run index and search service regressions. | 7/2/3 (42) |
| Idle RAM grows or transient workers multiply | Every tab eagerly starts a search worker or retained cache entries never expire | 5/6/5 (150) | Search starts on demand. Use bounded Quick Look PDF, menu icon, and waveform storage with count or byte limits. The standby shell helper trims its working set. | 5/2/4 (40) |
| Preview GPU resources accumulate or get freed while still drawing | Images remain in the renderer atlas, or release occurs during paint | 7/5/6 (210) | Defer GPU disposal past the drawing pass and share the PDF cache across tabs. Run the atlas eviction and PDF budget regressions. | 7/2/3 (42) |
| Right-click menu blocks, runs the wrong action, or loses a command | Slow third-party extension, stale cached row, or a hung helper | 8/6/5 (240) | Use early prefetch with a lifetime tied to the press, validate pins against item kinds and current command data, keep extension work in the helper, and keep a spare worker. Test helper failure and submenu loading paths. | 8/2/4 (64) |
| Folder totals are wrong or disk work piles up | Index scope is incomplete, an unsupported volume or MFT request fails, or scans compete | 7/5/6 (210) | Check index coverage and filesystem eligibility, retain a cancellable conventional walk, and use one file-table pass on eligible HDDs. Test fallback, cancellation, timing adaptation, and matching totals. | 7/2/3 (42) |
| Settings search hides a control or scrolls to the wrong row | Separate search catalog drifts from the actual Settings page, or a target is outside the viewport | 5/6/5 (150) | Collect real row labels and descriptions, find the same control by its layout anchor, keep result scrolling separate, and cover advanced targets with a UI test. | 5/2/4 (40) |
| Unsupported audio or unavailable output leaves Quick Look stuck | Decoder rejects a stream, or the Windows output device cannot open | 5/5/4 (100) | Open decoders and audio devices outside the UI thread, report a local error, and drop the stream when the preview closes. Validate with supported samples and unavailable-device handling. | 5/2/3 (30) |
| Two previews play at once, or audio keeps playing after Escape | Window switches, rapid reselection, queued seek work, or asynchronous startup | 8/4/6 (192) | Cancel the old session, serialize access to the playback device, check cancellation before starting, coalesce outstanding seeks and volume changes, and stop the sink on exit. | 8/2/4 (64) |
| Waveform decoding consumes excessive memory or mismatches playback | Long file, malformed samples, or a different rate and channel count | 6/5/6 (180) | Decode sequentially off the UI thread, store a fixed number of peak buckets, reject non-finite samples, retain total duration, and cancel stale work. Test bounded long-input decoding and both ends of the waveform. | 6/2/4 (48) |
| Existing settings or Windows configuration regress | New serialized fields or native shell APIs differ with application or OS versions | 8/4/5 (160) | Give new fields safe defaults, migrate old pin-owner entries, preserve Gho's updater and build workflow, and keep unsupported shell operations on the existing fallback path. | 8/2/4 (64) |

Residual limits include codec-dependent seeking, third-party shell extensions with their own failure modes, and MFT access depending on the installed index service. Borrowed changes retain Gho's and Arke's existing licensing and notices. Menu icon and waveform caches are memory-only.
## Validation evidence

- The local SSD benchmark copied 10,000 small files in 1.33 seconds through Gho and 19.30 seconds through Windows IFileOperation on the same machine. This measures that workload only.
- Core and index service suites passed 415 and 31 tests respectively. The targeted settings, audio, preview, copy, menu, and folder-size tests passed. Windows playback was tested with a silent WAV covering playback, seek, pause, resume, and shutdown.
- The earlier full application comparison reproduced 70 failures on the checkpoint. Two additional failures involved a Settings search jump and the pinned-menu regression setup. The corrected settings and menu cases passed in the focused rerun. The full suite still has pre-existing failures.
- The preview tests cover rendered-image disposal and the PDF cache budget. Whole-process CPU, RAM, and GPU memory deltas were not benchmarked. Live behavior can vary with installed shell extensions, audio drivers, codecs, and whether the journal service is installed.

## Native Liquid Glass FMEA

| Failure mode | Initial S/O/D (RPN) | Control | Residual S/O/D (RPN) |
| --- | --- | --- | --- |
| Extra GPU work slows scrolling | 7/6/5 (210) | No glass primitives on rows or thumbnails. Copy only the clipped lens plus its sampling margin. The shader skips negligible blur kernels and copies only the sampled region. | 7/3/4 (84) |
| Scratch or pipeline resources accumulate | 7/5/6 (210) | One scratch texture per renderer, bounded at 2048 × 384 BGRA pixels (3 MiB). Allocation is lazy. Disable or close releases it, and device recovery recreates it with the renderer. | 7/2/3 (42) |
| Blur samples outside the valid or current frame | 6/5/5 (150) | Flush preceding quads in paint order, unbind the texture before copying, clip to the viewport and content mask, and explicitly clamp sampling to the copied region. | 6/2/4 (48) |
| Shader, device, or resource creation fails | 8/4/5 (160) | Use the existing Direct3D render queue and shader model. A failed optional shader or texture allocation falls back to the same quad’s themed fill. | 8/2/4 (64) |
| Settings page closes or a switch is orphaned | 8/4/3 (96) | Glass is always enabled on Windows and stale preference values are ignored. | 8/1/2 (16) |
| Animation continues at idle or interferes with input | 6/5/5 (150) | Springs stop at a finite endpoint. GPUI retains its native hit targets and accessibility semantics, and the Windows animation preference applies. | 6/2/3 (36) |
| Menus lose contrast or cannot sample their owner | 6/5/4 (120) | Menus are separate Windows surfaces. Clip the OS compositor’s backdrop blur to the rounded card behind a high-opacity theme tint. The in-window shader neither captures the desktop nor reads pixels back to the CPU. | 6/2/4 (48) |
| High DPI or a narrow window pushes a lens offscreen | 6/5/5 (150) | GPUI supplies device-pixel bounds. Oversized regions fall back to a themed quad, and the compositor clamps the sample kernel at clipped window edges. Exercise Windows builds at different window sizes; mixed-DPI devices remain a separate coverage case. | 6/3/4 (72) |

The reference’s full-screen page Sweep was reviewed as a separate effect. The Gho controls use local lens motion and do not schedule a page-wide wave or apply blur over a scrolling file list.

### Windows benchmark

An RTX 5080 on Direct3D 11.1 ran the existing startup and scroll benchmarks against a synthetic directory with 12,000 text files. Each scroll run produced 300 frame samples. Startup and memory numbers are single-run measurements with possible host load, so small differences are within run-to-run variation. The original executable was the pre-Liquid Glass Gho test build.

| Measurement | Original | Updated, Glass off | Updated, Glass on |
| --- | ---: | ---: | ---: |
| Startup first frame | 212.4 ms | 217.7 ms | 213.6 ms |
| Startup first full listing | 228.4 ms | 239.5 ms | 235.2 ms |
| Scroll frame time, p50 / p95 | 3.53 / 4.32 ms | 3.53 / 4.15 ms | 3.54 / 4.28 ms |
| Scroll frames over 33 ms | 0 | 0 | 0 |
| Scroll process CPU time observed by sampler | 344 ms | 281 ms | 266 ms |
| Scroll peak sampled RAM (working set) | 99.5 MiB | 97.2 MiB | 99.5 MiB |
| Idle CPU time over roughly 3 seconds | 31.25 ms | 15.63 ms | 15.63 ms |
| Idle RAM (working set / private) | 97.6 / 126.1 MiB | 98.6 / 127.6 MiB | 98.9 / 129.8 MiB |
| Idle GPU utilization / dedicated VRAM | 0.00% / 83.76 MiB | 0.00% / 83.76 MiB | 0.00% / 83.89 MiB |

The sampled CPU times are lower bounds and include initialization. These benchmarks predate the 1.2.0 always-on behavior. The live Windows smoke test covered the Appearance switch, the scale dropdown, light and dark themes, a window resize, and 110% and 150% Gho interface scale. That is separate from testing on multiple monitors with different Windows display DPIs.

The 48,000-file scroll run kept the application active long enough to collect GPU process counters. The GPU value is a sample at approximately one second into the run and sums the process GPU engines. It does not measure GPU frame duration.

| Longer scroll workload | Original | Updated, Glass off | Updated, Glass on |
| --- | ---: | ---: | ---: |
| Scroll frame time, p95 (1,200 frames each) | 4.07 ms | 3.99 ms | 4.00 ms |
| Frames over 33 ms | 0 | 0 | 0 |
| Scroll process CPU time observed by sampler | 5,125 ms | 5,062 ms | 5,234 ms |
| Peak sampled RAM (working set) | 116.2 MiB | 117.5 MiB | 117.9 MiB |
| Active GPU utilization / dedicated VRAM | 4.04% / 83.76 MiB | 4.07% / 83.76 MiB | 4.45% / 83.89 MiB |

### Automated comparison

The unchanged application source passed 841 tests. The implementation added a spring test and passed 842. Both runs reported the same 63 application failures and 30 ignored tests. The Appearance test exercised enabling and disabling Glass. In the workspace run all 415 core tests and all 31 index-service tests passed. One remote-credential test failed in the unchanged remote crate.
