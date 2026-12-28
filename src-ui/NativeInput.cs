using System;
using System.Runtime.InteropServices;
using System.Threading;

namespace OrcaVoiceV5 {
    /// <summary>v6.3.1: checked keyboard chords for the browser and one real wheel turn; v7.0: one left click.</summary>
    internal static class NativeInput {
        [StructLayout(LayoutKind.Sequential)]
        internal struct POINT { public int X, Y; }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT {
            public ushort wVk, wScan;
            public uint dwFlags, time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct MOUSEINPUT {
            public int dx, dy;
            public uint mouseData, dwFlags, time;
            public IntPtr dwExtraInfo;
        }

        // Size 40 is the x64 size of the native INPUT union.
        [StructLayout(LayoutKind.Explicit, Size = 40)]
        private struct INPUT {
            [FieldOffset(0)] public uint type;
            [FieldOffset(8)] public KEYBDINPUT ki;
            [FieldOffset(8)] public MOUSEINPUT mi;
        }

        [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint n, INPUT[] inputs, int size);
        [DllImport("user32.dll")] private static extern uint MapVirtualKey(uint code, uint mapType);
        [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int vk);
        [DllImport("user32.dll")] private static extern bool GetCursorPos(out POINT p);
        [DllImport("user32.dll")] private static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(POINT p);
        [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);

        private const uint MoveAbsoluteVirtual = 0x0001 | 0x8000 | 0x4000;
        [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);

        internal const ushort Ctrl = 0xA2, Shift = 0xA0, Tab = 0x09, PageUp = 0x21, PageDown = 0x22;
        private const int StepMs = 25;
        private const uint KeyExtended = 0x0001, KeyUp = 0x0002, Wheel = 0x0800, GA_ROOT = 2;
        // Mouse buttons, Shift, Ctrl, Alt, Win.
        private static readonly int[] HeldInputs = { 0x01, 0x02, 0x04, 0x10, 0x11, 0x12, 0x5B, 0x5C };

        /// <summary>A held key would turn a wheel turn into a zoom and a tab switch into something else.</summary>
        internal static void WaitForFreeHands(SwitchStep step) {
            if (!step.WaitUntil(() => !Array.Exists(HeldInputs, k => (GetAsyncKeyState(k) & 0x8000) != 0), 600)) {
                throw new SwitchStopException("input_held", "请松开键盘和鼠标后重试");
            }
        }

        /// <summary>
        /// Presses the keys one after the other, 25ms apart, and releases them in reverse order.
        /// `mayPress` throws when the next key must not be pressed; keys already down are always released.
        /// </summary>
        internal static void Chord(ushort[] keys, Action mayPress) {
            Chord(keys, mayPress, SendKey);
        }

        internal static void Chord(ushort[] keys, Action mayPress, Action<ushort, bool> send) {
            int down = 0;
            try {
                foreach (ushort key in keys) {
                    mayPress();
                    down++;
                    send(key, false);
                    Thread.Sleep(StepMs);
                }
            } finally {
                while (down > 0) {
                    send(keys[--down], true);
                    Thread.Sleep(StepMs);
                }
            }
        }

        /// <summary>The keys between the letters and the number block share their scan codes with that block; only this flag tells them apart.</summary>
        internal static uint FlagsFor(ushort key, bool up) {
            return (key >= 0x21 && key <= 0x28 || key == 0x2D || key == 0x2E ? KeyExtended : 0) | (up ? KeyUp : 0);
        }

        private static void SendKey(ushort key, bool up) {
            var input = new INPUT {
                type = 1,
                ki = new KEYBDINPUT { wVk = key, wScan = (ushort)MapVirtualKey(key, 0), dwFlags = FlagsFor(key, up) }
            };
            bool sent = SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) == 1;
            if (!sent && !up) throw new SwitchStopException("input_blocked", "系统拦截了操作，已停止");
        }

        /// <summary>
        /// One left click on a point of `window`, sent in a single call right after the last checks. The
        /// pointer goes back to where it was.
        /// </summary>
        internal static void ClickAt(IntPtr window, int x, int y, SwitchStep step, Action lastCheck) {
            var p = new POINT { X = x, Y = y };
            POINT before;
            int vx = GetSystemMetrics(76), vy = GetSystemMetrics(77), vw = GetSystemMetrics(78), vh = GetSystemMetrics(79);
            bool swapped = GetSystemMetrics(23) != 0;
            int dx = (int)Math.Round((x - vx) * 65535.0 / Math.Max(1, vw - 1)), dy = (int)Math.Round((y - vy) * 65535.0 / Math.Max(1, vh - 1));
            Func<uint, INPUT> mouse = flags => new INPUT { type = 0, mi = new MOUSEINPUT { dx = dx, dy = dy, dwFlags = MoveAbsoluteVirtual | flags } };
            var inputs = new[] { mouse(0), mouse(swapped ? 0x0008u : 0x0002u), mouse(swapped ? 0x0010u : 0x0004u) };
            bool restore = GetCursorPos(out before);
            WaitForFreeHands(step);
            step.Check();
            lastCheck();
            if (GetAncestor(WindowFromPoint(p), GA_ROOT) != window) throw new SwitchStopException("covered", "那个位置被其他窗口挡住，已停止");
            if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT))) != inputs.Length) {
                throw new SwitchStopException("input_blocked", "系统拦截了操作，已停止");
            }
            if (!restore) return;
            Thread.Sleep(30);
            SetCursorPos(before.X, before.Y);
        }

        /// <summary>False when another window covers the point; nothing is sent then.</summary>
        internal static bool TurnWheelAt(IntPtr window, int x, int y, int delta, SwitchStep step) {
            var p = new POINT { X = x, Y = y };
            POINT before;
            WaitForFreeHands(step);
            step.Check();
            if (GetAncestor(WindowFromPoint(p), GA_ROOT) != window || !GetCursorPos(out before)) return false;
            try {
                if (!SetCursorPos(x, y)) return false;
                var input = new INPUT { type = 0, mi = new MOUSEINPUT { mouseData = unchecked((uint)delta), dwFlags = Wheel } };
                bool sent = SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) == 1;
                // Windows delivers the turn to whatever is below the pointer when it is processed.
                Thread.Sleep(60);
                return sent;
            } finally {
                SetCursorPos(before.X, before.Y);
            }
        }
    }
}
