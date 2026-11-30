# fallback-renderer smoke

Native start-up smoke for storytold/cadcraft#3685, run on this fork's Actions only. The workflow builds the PR's exact head (dev profile, so the debug-only `CADCRAFT_GRAPHICS_FAULT` switch is read) on `ubuntu-24.04` (Xvfb, Mesa) and `macos-15` (arm64, Metal), and runs `smoke.py` once per scenario. This branch is not part of the PR.
