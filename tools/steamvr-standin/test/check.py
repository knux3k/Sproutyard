"""Checks what the fake vrserver and the player saw in test.sh (decision 0910)."""
import json
import sys

host = json.load(open(sys.argv[1]))
player = json.load(open(sys.argv[2]))
fails = []


def check(ok, what):
    if not ok:
        fails.append(what)


def near(a, b, tol=1e-3):
    return all(abs(x - y) <= tol for x, y in zip(a, b))


iv = host["present_interval_ms"]
check(10.6 <= iv["p50"] <= 11.6, f"display paced at 90 Hz (p50 {iv['p50']} ms)")
check(host["eye"] == [2016, 2240], "eye size")
check(host["on_desktop"] is False, "no desktop window")
hmd, left, right = host["devices"]
check([d["class"] for d in host["devices"]] == ["hmd", "controller", "controller"], "device classes")
check(hmd["props"].get("2002") == "90", "display frequency property 90")
check(hmd["props"].get("1025") == "true", "proximity sensor property")
check(right["props"].get("7000") == "knuckles", "controllers shown as Index")
check(left["props"].get("3007") == "1" and right["props"].get("3007") == "2", "hand roles")
# The player stopped about 2.5 s before the host: the devices must read as gone.
for d in host["devices"]:
    check(d["connected"] is False and d["valid"] is False, f"{d['serial']} disconnected after the player stopped")
check(hmd["inputs"].get("/proximity") == 0, "headset off once the player stopped")
check(right["inputs"].get("/input/trigger/value") == 0, "inputs released once the player stopped")
# Last poses the driver held were the script's final ones.
check(near(hmd["position"], [0, 1.7, 0]), f"head at the script's end {hmd['position']}")
check(near(right["position"], [0.4, 1.1, -0.3]), f"right hand at the script's end {right['position']}")
check(near(right["rotation"], [0, 0.7071, 0, 0.7071]), "right hand turned 90 degrees")
d = player["driver"]
check(d is not None and d["headset_added"] and d["left_added"] and d["right_added"], "player saw all three devices")
check(d is not None and d["dropped"] == 0, "no datagram dropped")
check(d is not None and d["frames_received"] >= 120, "driver received the frames")
check(player["haptics_total"] == 1 and player["haptics"][0]["hand"] == "right", "haptic pulse came back to the player")
check(player["script"]["events_used"] == 43, f"script events used {player['script']['events_used']}")

if fails:
    print("FAILED:\n  " + "\n  ".join(fails))
    sys.exit(1)
print(f"ok: 90 Hz p50 {iv['p50']} ms p99 {iv['p99']} ms, {d['frames_received']} frames, 1 haptic")
