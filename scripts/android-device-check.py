#!/usr/bin/env python3
"""Device check of an Android package on a connected device or emulator (decision 0592).

Usage: android-device-check.py <package folder> <desktop run json> <ticks>

Installs the package's APK with adb, asks the app for a device check (`files/check.json`, read
by engine_cli::phone) and starts it. Once its window run has started (`files/check-phase.json`)
it sends the app to the home screen and back once, then waits for `files/check-result.json`.
Then checks that the headless hash on the device equals the desktop's (`sproutyard --json run
<entry> --headless --ticks <ticks> --seed 0`), that the windowed run played every tick, and that
it was suspended and went on at least once. Prints the result and, on failure, the device log.
"""

import json
import subprocess
import sys
import time
from pathlib import Path


def adb(*args, input=None, check=True):
    return subprocess.run(["adb", *args], input=input, capture_output=True, check=check, timeout=300)


def app_file(app_id, name):
    """The text of a file in the app's own folder, or None."""
    r = adb("shell", f"run-as {app_id} cat files/{name}", check=False)
    return r.stdout.decode() if r.returncode == 0 and r.stdout.strip() else None


def crashed(app_id):
    """True once the app's process died with an uncaught error (Android's crash log)."""
    log = adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace")
    return app_id in log


def main():
    package, desktop, ticks = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    manifest = json.loads((package / "game.package.json").read_text())
    app_id = manifest["android_id"]
    want_hash = json.loads(desktop.read_text())["state_hash"]
    adb("install", "-r", str(package / manifest["binary"]))
    request = json.dumps({"ticks": ticks}).encode()
    adb("shell", f"run-as {app_id} sh -c 'mkdir -p files && rm -f files/check-result.json files/check-phase.json files/error.txt && cat > files/check.json'", input=request)
    activity = f"{app_id}/android.app.NativeActivity"
    adb("logcat", "-b", "crash", "-c", check=False)
    adb("shell", "am", "start", "-W", "-n", activity)
    # Wait for the window phase, let the window draw for a while (a software GPU starts slowly),
    # then send the app to the home screen and back once: the game must drop its window and
    # go on with a new one. Then wait for the result.
    deadline = time.monotonic() + 25 * 60
    result = None
    sent_home = False
    window_since = None
    while time.monotonic() < deadline:
        time.sleep(5)
        result = app_file(app_id, "check-result.json")
        if result or app_file(app_id, "error.txt") or crashed(app_id):
            break
        phase = app_file(app_id, "check-phase.json") or ""
        if window_since is None and '"window"' in phase:
            window_since = time.monotonic()
            print("window phase started")
        if not sent_home and window_since is not None and time.monotonic() - window_since > 30:
            adb("shell", "input", "keyevent", "KEYCODE_HOME")
            time.sleep(5)
            adb("shell", "am", "start", "-n", activity)
            sent_home = True
            print("sent home and back")
    if not result:
        print("no check result; sent home and back:", sent_home)
        print("error.txt:", app_file(app_id, "error.txt"))
        print(adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace"))
        print(adb("logcat", "-d", "-t", "300", check=False).stdout.decode(errors="replace"))
        sys.exit(1)
    r = json.loads(result)
    print(json.dumps(r, indent=2))
    windowed = r.get("windowed") or {}
    frames = windowed.get("frames") or {}
    problems = []
    if not r.get("ok"):
        problems.append("the check did not finish both runs")
    if r.get("headless_hash") != want_hash:
        problems.append(f"device hash {r.get('headless_hash')} differs from the desktop's {want_hash}")
    if windowed.get("ticks") != ticks:
        problems.append(f"the windowed run played {windowed.get('ticks')} of {ticks} ticks")
    if (frames.get("suspends") or 0) < 1:
        problems.append("the windowed run was never suspended and resumed")
    if problems:
        print("\n".join(problems))
        print(adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace"))
        print(adb("logcat", "-d", "-t", "400", check=False).stdout.decode(errors="replace"))
        sys.exit(1)
    print(f"device check passed: hash {want_hash}, {ticks} ticks in the window, {frames.get('suspends')} suspends")


if __name__ == "__main__":
    main()
