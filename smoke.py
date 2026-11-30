#!/usr/bin/env python3
"""One start of the CADCraft desktop app for the fallback-renderer smoke of storytold/cadcraft#3685.

Usage: smoke.py <exe> <name> <out dir> [--env KEY=VALUE ...] [--expect window|exit]
                [--min-attempts N] [--screen "<command writing a PNG of the screen to {path}>"]

Starts the app ONCE with --control, in its own settings folder and runtime folder, then:
- window: waits for the control channel, records the processes named like the app, asks
  ui.inspect, takes the app's own screenshot and a screenshot of the whole screen, runs
  `LINE` + `ZOOM E` through cmdline.script, takes both screenshots again, compares them,
  then quits with app.quit and waits for the process to end by itself.
- exit: waits for the process to end by itself (every attempt failed).
Then reads the app's log and checks the start: the attempts made, exactly one "draws the
window" line after the last attempt, and one control server, so the app was built once.
Writes <out>/result.json and exits 1 when an expectation fails.
"""
import argparse
import json
import os
import pathlib
import shlex
import socket
import subprocess
import sys
import tempfile
import time
import zlib

from PIL import Image, ImageChops

ap = argparse.ArgumentParser()
ap.add_argument("exe")
ap.add_argument("name")
ap.add_argument("out")
ap.add_argument("--env", action="append", default=[])
ap.add_argument("--expect", choices=["window", "exit"], default="window")
ap.add_argument("--min-attempts", type=int, default=1)
ap.add_argument("--screen", default="")
a = ap.parse_args()

out = pathlib.Path(a.out).resolve()
out.mkdir(parents=True, exist_ok=True)
config = out / "config"
config.mkdir(exist_ok=True)
runtime = pathlib.Path(tempfile.mkdtemp(prefix="cadcraft-rt-"))
os.chmod(runtime, 0o700)
port = 47100 + zlib.crc32(a.name.encode()) % 800
env = {k: v for k, v in os.environ.items() if not k.startswith(("WGPU_", "CADCRAFT_"))}
env.update(CADCRAFT_CONFIG_DIR=str(config), XDG_RUNTIME_DIR=str(runtime), RUST_LOG="info")
for kv in a.env:
    k, v = kv.split("=", 1)
    env[k] = v
token_file = runtime / f"cadcraft-control-{port}.token"
if os.name == "nt":  # a local dry run on Windows: the token goes to LOCALAPPDATA there
    token_file = pathlib.Path(os.environ["LOCALAPPDATA"]) / f"cadcraft-control-{port}.token"
result = {"scenario": a.name, "env": a.env, "expect": a.expect, "port": port, "checks": {}}
failures = []


def check(name, ok, detail=None):
    result["checks"][name] = {"ok": bool(ok), "detail": detail}
    if not ok:
        failures.append(name)


def ask(method, params=None, timeout=60):
    token = token_file.read_text().strip()
    with socket.create_connection(("127.0.0.1", port), timeout=timeout) as s:
        s.sendall((json.dumps({"id": 1, "method": method, "params": params or {}, "token": token}) + "\n").encode())
        data = b""
        while not data.endswith(b"\n"):
            chunk = s.recv(1 << 20)
            if not chunk:
                break
            data += chunk
    return json.loads(data)


def app_pids():
    """Processes whose executable is the app (pgrep on the exact name)."""
    try:
        r = subprocess.run(["pgrep", "-x", pathlib.Path(a.exe).name], capture_output=True, text=True)
    except FileNotFoundError:
        return None
    return sorted(int(p) for p in r.stdout.split())


def screen(path):
    if not a.screen:
        return None
    cmd = a.screen.replace("{path}", shlex.quote(str(path)))
    r = subprocess.run(cmd, shell=True, capture_output=True, text=True)
    return {"rc": r.returncode, "stderr": r.stderr[-300:]} if r.returncode or not path.exists() else {"rc": 0}


def changed_pixels(before, after, box=None):
    x, y = Image.open(before).convert("RGB"), Image.open(after).convert("RGB")
    if x.size != y.size:
        return None
    if box:
        x, y = x.crop(box), y.crop(box)
    bbox = ImageChops.difference(x, y).getbbox()
    diff = ImageChops.difference(x, y).convert("L").point(lambda v: 255 if v > 8 else 0)
    return {"changed": sum(1 for v in diff.getdata() if v), "bbox": bbox, "colours_after": len(y.getcolors(1 << 22) or [])}


t0 = time.time()
proc = subprocess.Popen([a.exe, "--control", str(port), "--new-window"], env=env,
                        stdout=open(out / "stdout.txt", "wb"), stderr=open(out / "stderr.txt", "wb"))
result["pid"] = proc.pid
try:
    while time.time() - t0 < 300:
        if proc.poll() is not None:
            break
        if token_file.exists():
            try:
                if ask("ping", timeout=10).get("ok"):
                    result["seconds_to_control"] = round(time.time() - t0, 2)
                    break
            except (OSError, ValueError):
                pass
        time.sleep(0.25)
    if a.expect == "window":
        check("control channel answers", "seconds_to_control" in result, f"exit code {proc.poll()}" if proc.poll() is not None else None)
        if "seconds_to_control" in result:
            time.sleep(2.0)
            pids = app_pids()
            result["app_processes"] = pids
            check("one process, the one started", pids == [proc.pid], pids)
            inspect = ask("ui.inspect")["result"]
            result["renderer"] = inspect["perf"]["renderer"]
            result["window"] = inspect.get("window")
            result["canvasRect"] = inspect.get("canvasRect")
            result["session_before"] = inspect.get("session")
            shots = {}
            for stage in ("before",):
                shots[stage] = out / f"{a.name}-app-{stage}.png"
                result[f"app_screenshot_{stage}"] = ask("ui.screenshot", {"path": str(shots[stage])}).get("ok")
                result[f"screen_{stage}"] = screen(out / f"{a.name}-screen-{stage}.png")
            t = time.time()
            # A space ends an input and an empty one is Enter: the space after the second point ends LINE.
            reply = ask("cmdline.script", {"text": "LINE 0,0 200,100 \nZOOM E\n"})
            result["command_seconds"] = round(time.time() - t, 3)
            result["command_reply"] = {"ok": reply.get("ok"), "output": (reply.get("result") or {}).get("output"), "error": reply.get("error")}
            check("a command sent to the window returns", reply.get("ok") is True, result["command_reply"])
            time.sleep(1.5)
            inspect = ask("ui.inspect")["result"]
            result["session_after"] = inspect.get("session")
            ents = [((result.get(k) or {}).get("documents") or [{}])[0].get("entities") for k in ("session_before", "session_after")]
            prompt = (result["session_after"] or {}).get("prompt")
            result["entities"] = ents
            check("the line was added and the command line is back at Command:", ents[0] is not None and ents[1] == ents[0] + 1 and prompt == "Command:", {"entities": ents, "prompt": prompt})
            shots["after"] = out / f"{a.name}-app-after.png"
            result["app_screenshot_after"] = ask("ui.screenshot", {"path": str(shots["after"])}).get("ok")
            result["screen_after"] = screen(out / f"{a.name}-screen-after.png")
            if all(p.exists() for p in shots.values()):
                img = Image.open(shots["after"])
                scale = img.size[0] / inspect["window"][0]
                x, y, w, h = (v * scale for v in inspect["canvasRect"])
                box = (int(x) + 4, int(y) + 4, int(x + w) - 4, int(y + h) - 4)
                result["app_canvas_change"] = changed_pixels(shots["before"], shots["after"], box)
                check("the drawing area changed after the command", (result["app_canvas_change"] or {}).get("changed", 0) > 0, result["app_canvas_change"])
            else:
                check("the app's screenshots were written", False, [str(p) for p in shots.values() if not p.exists()])
            sb, sa = out / f"{a.name}-screen-before.png", out / f"{a.name}-screen-after.png"
            if sb.exists() and sa.exists():
                result["screen_change"] = changed_pixels(sb, sa)
            t = time.time()
            try:
                ask("app.quit", timeout=10)
            except (OSError, ValueError) as e:
                result["quit_error"] = str(e)
            try:
                result["exit_code"] = proc.wait(timeout=60)
                result["seconds_to_exit"] = round(time.time() - t, 2)
            except subprocess.TimeoutExpired:
                result["exit_code"] = None
            check("quits by itself with code 0", result["exit_code"] == 0, result["exit_code"])
    else:
        try:
            result["exit_code"] = proc.wait(timeout=max(1, 300 - (time.time() - t0)))
        except subprocess.TimeoutExpired:
            result["exit_code"] = None
        check("ends by itself with an error", result["exit_code"] not in (None, 0), result["exit_code"])
finally:
    if proc.poll() is None:
        proc.kill()
        proc.wait()

log = config / "logs" / "cadcraft.log"
text = log.read_text("utf-8", "replace") if log.exists() else (out / "stderr.txt").read_text("utf-8", "replace")
lines = text.splitlines()
keep = [l for l in lines if "graphics" in l.lower() or "control server listening" in l or "Exiting because of error" in l]
(out / "graphics-lines.txt").write_text("\n".join(keep) + "\n")
result["log_lines"] = [l.split("] ", 1)[-1][:400] for l in keep]
starts = [i for i, l in enumerate(lines) if "graphics: starting with" in l]
draws = [i for i, l in enumerate(lines) if "draws the window on" in l]
servers = [i for i, l in enumerate(lines) if "control server listening" in l]
result["attempts"] = len(starts)
check(f"at least {a.min_attempts} attempt(s)", len(starts) >= a.min_attempts, len(starts))
if a.expect == "window":
    check("one 'draws the window' line, after the last attempt", len(draws) == 1 and starts and max(starts) < draws[0], {"starts": starts, "draws": draws})
    check("the app was built once (one control server)", len(servers) == 1, servers)
else:
    check("no window drew and no app was built", not draws and not servers, {"draws": draws, "servers": servers})
result["failures"] = failures
(out / "result.json").write_text(json.dumps(result, indent=1))
print(json.dumps(result, indent=1))
sys.exit(1 if failures else 0)
