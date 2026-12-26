// Prints what SteamVR says about focus while a trial runs, one JSON line per change. Read only:
// a background application, which never starts SteamVR and never takes the scene.
using System;
using System.Diagnostics;
using System.Threading;
using Valve.VR;

public static class StandinWatch
{
    static string Name(uint pid)
    {
        if (pid == 0) return "none";
        try { return Process.GetProcessById((int)pid).ProcessName; }
        catch (ArgumentException) { return "gone"; }
    }

    public static void Run(int seconds)
    {
        var clock = Stopwatch.StartNew();
        var error = EVRInitError.None;
        while (OpenVR.Init(ref error, EVRApplicationType.VRApplication_Background, "") == null)
        {
            if (clock.Elapsed.TotalSeconds > seconds) { Console.WriteLine("{\"error\":\"" + error + "\"}"); return; }
            Thread.Sleep(500);
            error = EVRInitError.None;
        }
        string last = "";
        while (clock.Elapsed.TotalSeconds < seconds)
        {
            var quit = new VREvent_t();
            var size = (uint)System.Runtime.InteropServices.Marshal.SizeOf(typeof(VREvent_t));
            bool leaving = false;
            while (OpenVR.System.PollNextEvent(ref quit, size))
                leaving |= quit.eventType == (uint)EVREventType.VREvent_Quit;
            if (leaving) { Console.WriteLine("{\"steamvr\":\"quit\"}"); break; }
            string devices = "";
            for (uint i = 0; i < 8; i++)
                if (OpenVR.System.IsTrackedDeviceConnected(i))
                    devices += (devices == "" ? "" : ",") + "\"" + OpenVR.System.GetTrackedDeviceClass(i) + "\"";
            string now = "\"dashboard\":" + (OpenVR.Overlay.IsDashboardVisible() ? "true" : "false")
                + ",\"worn\":\"" + OpenVR.System.GetTrackedDeviceActivityLevel(0) + "\""
                + ",\"scene_state\":\"" + OpenVR.Applications.GetSceneApplicationState() + "\""
                + ",\"scene\":\"" + Name(OpenVR.Applications.GetCurrentSceneProcessId()) + "\""
                + ",\"focus\":\"" + Name(OpenVR.Compositor.GetCurrentSceneFocusProcess()) + "\""
                + ",\"devices\":[" + devices + "]";
            if (now != last)
            {
                Console.WriteLine("{\"utc\":\"" + DateTime.UtcNow.ToString("HH:mm:ss.f") + "\"," + now + "}");
                Console.Out.Flush();
                last = now;
            }
            Thread.Sleep(100);
        }
        OpenVR.Shutdown();
    }
}
