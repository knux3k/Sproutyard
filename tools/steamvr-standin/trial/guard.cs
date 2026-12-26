// Says whether a person touched the mouse or keyboard while a trial runs. Windows gives raw
// input from a physical device with that device's handle, and input made by a program without
// one. Only the time and "device" or "program" are written: never keys, buttons or positions.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;

public sealed class StandinGuard : NativeWindow
{
    const int WM_INPUT = 0x00FF;
    const uint RIDEV_INPUTSINK = 0x100, RIDEV_REMOVE = 0x1, RID_HEADER = 0x10000005;
    static readonly IntPtr MessageOnly = new IntPtr(-3);

    [StructLayout(LayoutKind.Sequential)]
    struct Device { public ushort Page, Usage; public uint Flags; public IntPtr Target; }

    [StructLayout(LayoutKind.Sequential)]
    struct Header { public uint Type, Size; public IntPtr Device, WParam; }

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool RegisterRawInputDevices(Device[] devices, uint count, uint size);

    [DllImport("user32.dll", SetLastError = true)]
    static extern uint GetRawInputData(IntPtr input, uint command, out Header data, ref uint size, uint header);

    readonly string stopFile;
    int fromPrograms;

    StandinGuard(string stopFile) { this.stopFile = stopFile; }

    static void Register(uint flags, IntPtr target)
    {
        // Generic desktop page: 2 is the mouse, 6 the keyboard.
        var devices = new[] {
            new Device { Page = 1, Usage = 2, Flags = flags, Target = target },
            new Device { Page = 1, Usage = 6, Flags = flags, Target = target },
        };
        if (!RegisterRawInputDevices(devices, 2, (uint)Marshal.SizeOf(typeof(Device))))
            throw new InvalidOperationException("raw input was refused: " + Marshal.GetLastWin32Error());
    }

    static void Say(string what)
    {
        Console.WriteLine("{\"utc\":\"" + DateTime.UtcNow.ToString("HH:mm:ss.fff") + "\"," + what + "}");
        Console.Out.Flush();
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == WM_INPUT)
        {
            Header h;
            var size = (uint)Marshal.SizeOf(typeof(Header));
            var got = GetRawInputData(m.LParam, RID_HEADER, out h, ref size, size);
            // What cannot be read counts as a person, so a fault stops the trial.
            if (got == uint.MaxValue || h.Device != IntPtr.Zero)
            {
                if (!File.Exists(stopFile))
                {
                    File.WriteAllText(stopFile, DateTime.UtcNow.ToString("o"));
                    Say("\"input\":\"device\",\"stop\":true");
                }
            }
            else if (++fromPrograms <= 100) Say("\"input\":\"program\"");
        }
        base.WndProc(ref m);
    }

    /// Watches for `seconds`; the first input from a physical device writes `stopFile`.
    public static void Run(int seconds, string stopFile)
    {
        var guard = new StandinGuard(stopFile);
        guard.CreateHandle(new CreateParams { Parent = MessageOnly });
        Register(RIDEV_INPUTSINK, guard.Handle);
        Say("\"guard\":\"on\"");
        var clock = Stopwatch.StartNew();
        while (clock.Elapsed.TotalSeconds < seconds)
        {
            Application.DoEvents();
            System.Threading.Thread.Sleep(10);
        }
        Register(RIDEV_REMOVE, IntPtr.Zero);
        guard.DestroyHandle();
        Say("\"guard\":\"off\",\"from_programs\":" + guard.fromPrograms);
    }
}
