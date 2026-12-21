# ghost-patcher

```
*******************************************************************************
!!!   **DO NOT RUN THIS UNLESS YOU WORK FOR FENRIS - IT BREAKS THE EULA!!!**  !!!
*******************************************************************************
```

**!!! DO NOT RUN THIS ON LIVE SERVERS UNLESS YOU WORK FOR FENRIS - IT BREAKS THE EULA AND CAN GET YOUR ACCOUNT PERMANENTLY BANNED !!!**

`ghost-patcher` is a small, transparent, memory-only CPython 3.12 runtime patch loader built strictly for Fenris engineers and QA to A/B test client-side performance and bug fixes from https://github.com/wakamex/ghost-bug on a running client process without rebuilding `code.ccp` or modifying any file on disk.

## Why this exists and what it refuses to do

- Memory-only: modifies zero game files, bytecode archives, or assets on disk. Every applied fix is stored with an exact `undo()` closure in `sys._ghost_patcher` so `ghost-patcher revert` restores the original Python methods live in memory.
- Patch-only distribution: this repository ships zero game code, zero game assets, and zero game-specific patches. It loads an immutable, SHA-256-verified release manifest and standalone Python overlay directly from a tagged GitHub Release of https://github.com/wakamex/ghost-bug (or a local `--manifest` file for offline QA).
- Build-gated: checks both `start.ini` (`build = ...`) and the SHA-256 hash of `code.ccp` before attaching, and refuses to run if the client build does not match the manifest exactly.
- Kill-switch capable: respects both manifest-level `kill_switch` and per-fix `disabled` flags so any fix can be turned off immediately.
- Zero anti-cheat evasion: uses standard, un-obfuscated Windows APIs (`OpenProcess`, `LoadLibraryW`, `CreateRemoteThread`, `FreeLibrary`) and refuses to attach if any known anti-cheat module or binary is present.
- Performance and bug fixes only: zero automation, zero gameplay advantage, zero hidden information, zero license or access bypasses.
- Explicit sign-off: prints the EULA warning on every run, requires typing the confirmation phrase, and asks for per-fix `[y/N]` opt-in before touching memory.

See `LEGAL.md` for legal risk notes, relevant US/EU/Canadian case-law research (not legal advice), and our cease-and-desist compliance commitment.

## How it works

1. `ghost-patcher.exe` verifies the manifest schema, kill-switch state, overlay SHA-256, local build (`start.ini` + `code.ccp` SHA-256), and absence of anti-cheat modules.
2. It loads `ghost_patcher_hook.dll` (~130 lines of Rust) into the target process via `LoadLibraryW` (`DllMain` is a 1-line no-op with zero loader-lock work).
3. It calls the exported `GhostPatcherRun` entry point, which resolves `Py_IsInitialized`, `Py_AddPendingCall`, and `PyRun_SimpleString` from the already-loaded `python312.dll`.
4. Instead of calling Python from a foreign OS thread, `GhostPatcherRun` schedules a single callback onto CPython's main thread via `Py_AddPendingCall`, waits for completion (up to 15 s), writes a structured JSON status report, and then `ghost-patcher.exe` unloads `ghost_patcher_hook.dll` via `FreeLibrary`.

## Commands (Windows)

Verify a release manifest and local build without attaching to any process:

```powershell
.\ghost-patcher.exe verify-manifest --game-dir "D:\path\to\client"
```

Dry-run all safety gates (manifest, SHA-256, build gate, anti-cheat check) without touching process memory:

```powershell
.\ghost-patcher.exe apply --dry-run --all
```

Interactively select and apply fixes in memory (requires typing the EULA confirmation phrase and confirming each fix `[y/N]`):

```powershell
.\ghost-patcher.exe apply
```

Inspect active in-memory fixes:

```powershell
.\ghost-patcher.exe status
```

Revert all active in-memory fixes cleanly back to shipped methods:

```powershell
.\ghost-patcher.exe revert
```

## Dogfood verification (offline engine harness)

Tested end-to-end on Windows against the game's own offline `python312.dll` + real `_InvContBase` CarbonUI container (50 neoType stacks, details view) + real `SpringDampedValue` poisoned with `NaN` + `blue.os.Pump()` loop (no live server connection), gating on the real Stillness build `3869583` `start.ini` and `code.ccp` SHA-256:

| Phase (same running process) | Tick mean ms | Tick p50 ms | Tick max ms | Poisoned NaN spring | Active fixes |
|---|---|---|---|---|---|
| 1. Before `ghost-patcher apply` (15 ticks) | 90.20 | 87.39 | 104.37 | stuck at `NaN` | none |
| 2. After `ghost-patcher apply` (15 ticks) | 2.15 (42.0x) | 1.51 | 17.52 | healed to `0.25` | fix1, fix7, fix9 |
| 3. After `ghost-patcher revert` (10 ticks) | 78.90 | 78.59 | 93.04 | n/a | none |

All four CLI steps (`apply`, `status`, `revert`, post-revert `status`) exited 0, all 50 shown rows matched before and after, `ghost_patcher_hook.dll` unloaded cleanly via `FreeLibrary`, and the process exited cleanly with zero crashes.

## Live client A/B dogfood (Stillness build 3869583, 37+ h session)

Measured as one consecutive A/B pair with `ghost-patcher.exe` applying the hardened `v0.1.1` overlay (Fixes 1, 4, 6, 8a, and 9) in memory on a 37+ hour Stillness session with windows closed (one 60 s non-blocking `py-spy` at 100 Hz + one 30 s DXGI Present before vs after, then reverted live; Fix 9's `SpringDampedState` guard alone healed the live `NaN` spring because `signals.Signal` captures widget handlers at connect time):
- `apply` elapsed: 215 ms total (39 ms on main thread); `revert` elapsed: 38.8 ms (`remaining: []`, `status: active: []`, zero crashes).
- Live FPS (30 s DXGI Present): 17.0 FPS -> 24.8 FPS (+45.9%).
- Frame time mean / p50 / p95 / p99 / max: 58.97 / 48.85 / 100.21 / 161.00 / 298.10 ms -> 40.30 / 35.58 / 64.81 / 81.33 / 156.24 ms (-31.7% mean, -49.5% p99).
- Stalls > 100 ms in 30 s: 27 / 520 frames (5.2%) -> 1 / 760 frames (0.13%, -97.5% rate).
- `SpringDamped` CPU (`py-spy`): 19.13% (559/2,922) -> 1.05% (25/2,376); `AttitudeAxis` NaN / Sentry spam: 14.44% -> 0.25%.

## Build from source

Requires Rust with the `x86_64-pc-windows-gnu` (or `x86_64-pc-windows-msvc`) target:

```bash
cargo test --release
cargo build --release --target x86_64-pc-windows-gnu
```

Artifacts: `target/x86_64-pc-windows-gnu/release/ghost-patcher.exe` and `target/x86_64-pc-windows-gnu/release/ghost_patcher_hook.dll` (keep both files in the same directory).
