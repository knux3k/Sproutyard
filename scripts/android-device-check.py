#!/usr/bin/env python3
"""Device check of an Android package on a connected device or emulator (decision 0592).

Usage: android-device-check.py <package folder> <desktop run json> <ticks>

Installs the package's APK with adb (an app bundle through bundletool, named by
SPROUTYARD_BUNDLETOOL, as Google Play would send it: decision 0991), asks the app for a device check (`files/check.json`, read
by engine_cli::phone) and starts it. Once its window run has started (`files/check-phase.json`)
it sends the app to the home screen and back once, then waits for `files/check-result.json`.
Then checks that the headless hash on the device equals the desktop's (`sproutyard --json run
<entry> --headless --ticks <ticks> --seed 0`), that the windowed run played every tick, and that
it was suspended and went on at least once. Then starts the app once more, which a process left
over from the closed game would break (decision 0992). Prints the result and, on failure, the device log.
"""

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def adb(*args, input=None, check=True):
    return subprocess.run(["adb", *args], input=input, capture_output=True, check=check, timeout=300)


def install(app, app_id):
    """Installs an APK, or the APKs that bundletool makes from a bundle for this device."""
    # An app signed with another key (the last package's) would block the install.
    adb("uninstall", app_id, check=False)
    if app.suffix == ".apk":
        adb("install", "-r", str(app))
        return
    tool = ["java", "-jar", os.environ["SPROUTYARD_BUNDLETOOL"]]
    with tempfile.TemporaryDirectory() as tmp:
        apks, key = str(Path(tmp) / "app.apks"), str(Path(tmp) / "test.keystore")
        # Google Play signs the APKs it sends out. Here a throwaway key does: without one,
        # bundletool leaves them unsigned and the device refuses them.
        subprocess.run(["keytool", "-genkeypair", "-keystore", key, "-storepass", "android", "-keypass", "android", "-alias", "test", "-keyalg", "RSA", "-dname", "CN=Test"], check=True, timeout=60)
        sign = [f"--ks={key}", "--ks-pass=pass:android", "--ks-key-alias=test"]
        subprocess.run([*tool, "build-apks", f"--bundle={app}", f"--output={apks}", "--connected-device", *sign], check=True, timeout=600)
        subprocess.run([*tool, "install-apks", f"--apks={apks}"], check=True, timeout=600)


def settle():
    """Waits out the work a boot or an install still causes. Started into it, the game was among
    the apps Android killed for memory: an Android 16 emulator a minute after boot, at a load of
    34."""
    adb("shell", "am", "wait-for-broadcast-idle", check=False)
    # The emulator has 2 cores. A slow runner may never get this quiet, so the wait ends anyway
    # and the check says for itself what it saw.
    deadline = time.monotonic() + 5 * 60
    while True:
        load = adb("shell", "cat", "/proc/loadavg", check=False).stdout.decode().split()
        if (load and float(load[0]) < 4) or time.monotonic() > deadline:
            break
        time.sleep(5)
    print("settled: load average", " ".join(load[:3]))


def ask_check(app_id, ticks):
    """Leaves a request for a device check in the app's folder and clears the last one's files."""
    request = json.dumps({"ticks": ticks}).encode()
    adb("shell", f"run-as {app_id} sh -c 'mkdir -p files && rm -f files/check-result.json files/check-phase.json files/error.txt && cat > files/check.json'", input=request)


def starts_again(app_id, activity):
    """True when the closed game starts and plays once more, from a new process and then again
    as soon as its activity is gone."""
    # The first restart waits for the old process to end, so it does not depend on timing.
    old = pid_of(app_id)
    waiting = time.monotonic()
    while old and pid_of(app_id) == old and time.monotonic() - waiting < 60:
        time.sleep(0.2)
    if old and pid_of(app_id) == old:
        print("the closed game's process did not end")
        return False
    destroyed = destroys()
    if not plays_once(app_id, activity, "second start"):
        return False
    # The second is a player reopening at once, while the closed game's process may still live
    # (decision 1001). How close it comes depends on the device, so the log says which it was.
    waiting = time.monotonic()
    while destroys() == destroyed and time.monotonic() - waiting < 60:
        time.sleep(0.05)
    old = pid_of(app_id)
    print("quick reopen: the closed game's process was", "still alive" if old else "already gone")
    return plays_once(app_id, activity, "quick reopen")


def destroys():
    """How many times Android has destroyed the app's activity (its `onDestroy` has returned)."""
    log = adb("logcat", "-d", "-b", "events", check=False).stdout.decode(errors="replace")
    return sum("wm_on_destroy_called" in l and "NativeActivity" in l for l in log.splitlines())


def plays_once(app_id, activity, what):
    """Starts the game with a short check; True when it writes a good result."""
    ask_check(app_id, 30)
    adb("shell", "am", "start", "-n", activity)
    deadline = time.monotonic() + 5 * 60
    while time.monotonic() < deadline:
        time.sleep(1)
        result = app_file(app_id, "check-result.json")
        if result:
            return json.loads(result).get("ok") is True
        error = app_file(app_id, "error.txt")
        if error or crashed(app_id):
            print(f"{what}:", error)
            return False
    print(f"{what}: no result")
    return False


def app_file(app_id, name):
    """The text of a file in the app's own folder, or None."""
    r = adb("shell", f"run-as {app_id} cat files/{name}", check=False)
    return r.stdout.decode() if r.returncode == 0 and r.stdout.strip() else None


def crashed(app_id):
    """True once the app's process died with an uncaught error (Android's crash log)."""
    log = adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace")
    return app_id in log


def pid_of(app_id):
    """The app's process id, or "" without one (a process Android killed leaves no crash log)."""
    r = adb("shell", "pidof", app_id, check=False)
    # adb's own error: without it a lost device reads like an app that ended.
    if r.stderr.strip():
        print("pidof:", r.stderr.decode(errors="replace").strip())
    return r.stdout.decode().strip() if r.returncode == 0 else ""


def device_state():
    """Whether the device still answers, and since when it runs: a restart ends every app."""
    out = []
    for args in (["get-state"], ["shell", "uptime"], ["shell", "getprop", "sys.boot.reason"], ["shell", "head", "-3", "/proc/meminfo"]):
        r = adb(*args, check=False)
        out.append(f"{' '.join(args)}: {(r.stdout + r.stderr).decode(errors='replace').strip()}")
    return "\n".join(out)


def stops():
    """How many times Android has stopped the app's activity (its `onStop` has returned)."""
    log = adb("logcat", "-d", "-b", "events", check=False).stdout.decode(errors="replace")
    return sum("wm_on_stop_called" in l and "NativeActivity" in l for l in log.splitlines())


def app_log(app_id, log):
    """From `log` (the file `adb logcat` writes to on this side, so that it outlives a device
    that stops answering), the device log lines about the app and the system's events about its process: why it
    started, was suspended, was killed or stopped answering. The last 300 lines of the whole log
    are mostly the emulator's own noise (a hang found in CI showed nothing of the app)."""
    text = log.read_text(errors="replace").splitlines()
    own = [l for l in text if app_id in l or "sproutyard" in l.lower() or "NativeActivity" in l]
    rest = [l for l in text if " am_" in l or "ANR" in l or "lowmemorykiller" in l]
    # The app's own lines apart: the system's events pushed them out of one shared tail.
    return "\n".join(["-- the app", *own[-200:], "-- system events", *rest[-100:], "-- the log's end", *text[-80:]])


def stacks(app_id):
    """What every thread of a hung app is doing. The emulator's image allows `adb root`."""
    pid = adb("shell", "pidof", app_id, check=False).stdout.decode().split()
    if not pid:
        return "no process"
    adb("root", check=False)
    adb("wait-for-device", check=False)
    r = adb("shell", "debuggerd", "-b", pid[0], check=False)
    return (r.stdout + r.stderr).decode(errors="replace")[:60_000]


def main():
    # Each line at once: the times in CI's log then say when it happened.
    sys.stdout.reconfigure(line_buffering=True)
    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "device.log"
        with log.open("wb") as out:
            reader = subprocess.Popen(["adb", "logcat", "-b", "main,system,events,crash", "-v", "threadtime"], stdout=out, stderr=subprocess.STDOUT)
            try:
                check_device(log)
            finally:
                reader.kill()
                reader.wait()


def check_device(log):
    package, desktop, ticks = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    manifest = json.loads((package / "game.package.json").read_text())
    app_id = manifest["android_id"]
    want_hash = json.loads(desktop.read_text())["state_hash"]
    install(package / manifest["binary"], app_id)
    settle()
    page = adb("shell", "getconf", "PAGE_SIZE", check=False).stdout.decode().strip()
    sdk = adb("shell", "getprop", "ro.build.version.sdk", check=False).stdout.decode().strip()
    print(f"device: Android API {sdk}, memory pages of {page} bytes")
    ask_check(app_id, ticks)
    activity = f"{app_id}/android.app.NativeActivity"
    adb("logcat", "-b", "crash", "-c", check=False)
    print(adb("shell", "am", "start", "-W", "-n", activity).stdout.decode(errors="replace"))
    # Wait for the window phase, let the window draw for a while (a software GPU starts slowly),
    # then send the app to the home screen and back once: the game must drop its window and
    # go on with a new one. Then wait for the result.
    deadline = time.monotonic() + 25 * 60
    result = None
    sent_home = False
    window_since = None
    gone = 0
    first_pid = ""
    while time.monotonic() < deadline:
        time.sleep(5)
        result = app_file(app_id, "check-result.json")
        if result or app_file(app_id, "error.txt") or crashed(app_id):
            break
        # Two looks in a row without the process: it was killed (not a slow run), so stop
        # waiting out the 25 minutes and print its log.
        pid = pid_of(app_id)
        first_pid = first_pid or pid
        if pid and pid != first_pid:
            # A new process has no check to run: it plays the game and never writes a result.
            print(f"the app's process {first_pid} ended and {pid} took its place")
            break
        gone = 0 if pid else gone + 1
        if gone >= 2:
            print("the app's process is gone without a result or a crash log")
            break
        phase = app_file(app_id, "check-phase.json") or ""
        if window_since is None and '"window"' in phase:
            window_since = time.monotonic()
            print("window phase started")
        if not sent_home and window_since is not None and time.monotonic() - window_since > 30:
            before = stops()
            adb("shell", "input", "keyevent", "KEYCODE_HOME")
            # A slow emulator pauses the app at once and stops it seconds later. Brought back
            # before that, the app never loses its window, and nothing was tested.
            asked = time.monotonic()
            while stops() == before and time.monotonic() - asked < 60:
                time.sleep(1)
            print(f"stopped {time.monotonic() - asked:.0f} s after home" if stops() > before else "not stopped 60 s after home")
            time.sleep(2)
            adb("shell", "am", "start", "-n", activity)
            sent_home = True
            print("sent home and back")
    if not result:
        print("no check result; sent home and back:", sent_home)
        print("error.txt:", app_file(app_id, "error.txt"))
        print(device_state())
        print(adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace"))
        print(app_log(app_id, log))
        print("-- threads", stacks(app_id), sep="\n")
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
    if not problems and not starts_again(app_id, activity):
        problems.append("the game did not start again after it closed")
    if problems:
        print("\n".join(problems))
        print(adb("logcat", "-d", "-b", "crash", check=False).stdout.decode(errors="replace"))
        print(app_log(app_id, log))
        sys.exit(1)
    print(f"device check passed: hash {want_hash}, {ticks} ticks in the window, {frames.get('suspends')} suspends")


if __name__ == "__main__":
    main()
