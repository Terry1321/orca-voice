using System;
using System.Collections.Specialized;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.3.0: opens the chat window of one whitelisted WeChat contact or group, and nothing else.
    /// It never sends a message: the only text it handles is the whitelist name, the confirm key is
    /// pressed once at a single call site, and only while the focus is provably in the search box.
    /// Without that proof a paste plus confirm would post the name into whatever chat is open, so
    /// every uncertain case stops instead. tests_v630.rs audits this file.
    /// </summary>
    internal static class WeChatContactBridge {
        private const int SearchSettleMs = 400;

        [StructLayout(LayoutKind.Sequential)]
        private struct POINT { public int X, Y; }

        [StructLayout(LayoutKind.Sequential)]
        private struct GUITHREADINFO {
            public int cbSize;
            public int flags;
            public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
            public AppWindowBridge.RECT rcCaret;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT {
            public ushort wVk, wScan;
            public uint dwFlags, time;
            public IntPtr dwExtraInfo;
        }

        // Size 40 is the x64 size of the native INPUT union.
        [StructLayout(LayoutKind.Explicit, Size = 40)]
        private struct INPUT {
            [FieldOffset(0)] public uint type;
            [FieldOffset(8)] public KEYBDINPUT ki;
        }

        [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint n, INPUT[] inputs, int size);
        [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int vk);
        [DllImport("user32.dll")] private static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out AppWindowBridge.RECT r);
        [DllImport("user32.dll")] private static extern bool ClientToScreen(IntPtr hWnd, ref POINT p);
        [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern uint GetClipboardSequenceNumber();

        private const uint INPUT_KEYBOARD = 1;
        private const uint KEYEVENTF_KEYUP = 0x0002;
        private const ushort VK_LCONTROL = 0xA2, SCAN_LCONTROL = 0x1D;
        private const ushort VK_F = 0x46, SCAN_F = 0x21;
        private const ushort VK_V = 0x56, SCAN_V = 0x2F;
        private const ushort VK_RETURN = 0x0D, SCAN_ENTER = 0x1C;
        private static readonly int[] Modifiers = { 0x10, 0x11, 0x12, 0x5B, 0x5C };

        internal static OrcaBridgeResult OpenChat(SwitchAppDto dto, Func<bool> cancelled) {
            return AppWindowBridge.RunSerialized("wechat_contact", cancelled, step => OpenChatCore(dto, step));
        }

        private static void OpenChatCore(SwitchAppDto dto, SwitchStep step) {
            string name = dto.WechatName;
            if (string.IsNullOrWhiteSpace(name)) throw new SwitchStopException("failed", "未指定联系人");
            IntPtr main = AppWindowBridge.ActivateTarget(dto, step);
            var saved = ClipboardBackup.Capture();
            try {
                PressCtrl(step, VK_F, SCAN_F, main);
                RequireSearchBoxFocus(step, main);
                saved.PutTemporaryText(name);
                PressCtrl(step, VK_V, SCAN_V, main);
                Thread.Sleep(SearchSettleMs);
                RequireSearchBoxFocus(step, main);
                RequireSearchTextIfReadable(main, name);
                PressEnterOnce(step, main);
            } finally {
                saved.Restore();
            }
        }

        private static void PressCtrl(SwitchStep step, ushort vk, ushort scan, IntPtr main) {
            PressChecked(step, main, new[] {
                Key(VK_LCONTROL, SCAN_LCONTROL, false),
                Key(vk, scan, false),
                Key(vk, scan, true),
                Key(VK_LCONTROL, SCAN_LCONTROL, true)
            });
        }

        private static void PressEnterOnce(SwitchStep step, IntPtr main) {
            PressChecked(step, main, new[] { Key(VK_RETURN, SCAN_ENTER, false), Key(VK_RETURN, SCAN_ENTER, true) });
        }

        private static INPUT Key(ushort vk, ushort scan, bool up) {
            return new INPUT {
                type = INPUT_KEYBOARD,
                ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = up ? KEYEVENTF_KEYUP : 0 }
            };
        }

        private static void PressChecked(SwitchStep step, IntPtr main, INPUT[] keys) {
            if (!step.WaitUntil(() => !Array.Exists(Modifiers, m => (GetAsyncKeyState(m) & 0x8000) != 0), 600)) {
                throw new SwitchStopException("modifier_held", "请松开 Ctrl/Alt/Shift 后重试");
            }
            step.Check();
            if (!AppWindowBridge.IsInFront(main)) {
                throw new SwitchStopException("focus_lost", "微信窗口失去焦点，已停止");
            }
            if (SendInput((uint)keys.Length, keys, Marshal.SizeOf(typeof(INPUT))) != keys.Length) {
                throw new SwitchStopException("input_blocked", "系统拦截了按键，已停止");
            }
        }

        private static void RequireSearchBoxFocus(SwitchStep step, IntPtr main) {
            if (!step.WaitUntil(() => AppWindowBridge.IsInFront(main) && IsSearchBoxFocused(main), 700)) {
                throw new SwitchStopException("search_unverified", "未能确认微信搜索框，为防误发已停止");
            }
        }

        /// <summary>The search box sits at the top left; the message box is always at the bottom right.</summary>
        private static bool IsInSearchZone(IntPtr main, double x, double y) {
            AppWindowBridge.RECT w;
            if (!GetWindowRect(main, out w)) return false;
            double scale = Math.Max(96u, GetDpiForWindow(main)) / 96.0;
            double maxY = Math.Min((w.Bottom - w.Top) * 0.2, 140 * scale);
            return x >= w.Left && x <= w.Left + (w.Right - w.Left) * 0.5 && y >= w.Top && y <= w.Top + maxY;
        }

        private static bool IsSearchBoxFocused(IntPtr main) {
            uint pid;
            uint thread = GetWindowThreadProcessId(main, out pid);
            var gui = new GUITHREADINFO { cbSize = Marshal.SizeOf(typeof(GUITHREADINFO)) };
            if (GetGUIThreadInfo(thread, ref gui) && gui.hwndCaret != IntPtr.Zero && gui.rcCaret.Bottom > gui.rcCaret.Top) {
                var p = new POINT { X = gui.rcCaret.Left, Y = (gui.rcCaret.Top + gui.rcCaret.Bottom) / 2 };
                // A real caret is decisive either way.
                if (ClientToScreen(gui.hwndCaret, ref p)) return IsInSearchZone(main, p.X, p.Y);
            }
            return FocusedSearchEdit(main, pid) != null;
        }

        private static AutomationElement FocusedSearchEdit(IntPtr main, uint pid) {
            try {
                var el = AutomationElement.FocusedElement;
                if (el == null || el.Current.ProcessId != (int)pid || el.Current.ControlType != ControlType.Edit) return null;
                var r = el.Current.BoundingRectangle;
                if (r.IsEmpty || r.Width <= 0 || r.Height <= 0) return null;
                return IsInSearchZone(main, r.X + r.Width / 2, r.Y + r.Height / 2) ? el : null;
            } catch (ElementNotAvailableException) {
                return null;
            } catch (COMException) {
                return null;
            }
        }

        /// <summary>Catches a failed paste or leftover search text whenever the box exposes its value.</summary>
        private static void RequireSearchTextIfReadable(IntPtr main, string name) {
            uint pid;
            GetWindowThreadProcessId(main, out pid);
            var el = FocusedSearchEdit(main, pid);
            object pattern;
            if (el == null || !el.TryGetCurrentPattern(ValuePattern.Pattern, out pattern)) return;
            string text = ((ValuePattern)pattern).Current.Value ?? "";
            if (text.Trim() != name.Trim()) {
                throw new SwitchStopException("search_text_mismatch", "微信搜索框内容不符，已停止");
            }
        }

        /// <summary>Keeps the user's clipboard: text, rich text, HTML, files and images.</summary>
        private sealed class ClipboardBackup {
            private const string DropEffect = "Preferred DropEffect";
            private Forms.DataObject _saved;
            private bool _touched;
            private bool _placed;
            private string _temporary;
            private uint _sequence;

            internal static ClipboardBackup Capture() {
                var backup = new ClipboardBackup();
                try {
                    var src = Forms.Clipboard.GetDataObject();
                    string[] formats = src == null ? new string[0] : src.GetFormats(false);
                    if (formats.Length == 0) return backup;
                    var copy = new Forms.DataObject();
                    bool any = false;
                    foreach (string f in new[] { Forms.DataFormats.UnicodeText, Forms.DataFormats.Rtf, Forms.DataFormats.Html }) {
                        string s = src.GetDataPresent(f, true) ? src.GetData(f, true) as string : null;
                        if (s == null) continue;
                        copy.SetData(f, s);
                        any = true;
                    }
                    var files = src.GetDataPresent(Forms.DataFormats.FileDrop) ? src.GetData(Forms.DataFormats.FileDrop) as string[] : null;
                    if (files != null && files.Length > 0) {
                        var list = new StringCollection();
                        list.AddRange(files);
                        copy.SetFileDropList(list);
                        // Keeps "cut" from turning into "copy".
                        var effect = src.GetData(DropEffect) as MemoryStream;
                        if (effect != null) copy.SetData(DropEffect, new MemoryStream(effect.ToArray()));
                        any = true;
                    }
                    if (src.GetDataPresent(Forms.DataFormats.Bitmap, true)) {
                        var image = src.GetData(Forms.DataFormats.Bitmap, true) as Image;
                        if (image != null) {
                            copy.SetImage(new Bitmap(image));
                            any = true;
                        }
                    }
                    if (any) {
                        backup._saved = copy;
                        return backup;
                    }
                } catch (ExternalException) {
                }
                throw new SwitchStopException("clipboard_busy", "当前剪贴板内容无法备份，已停止以免丢失");
            }

            internal void PutTemporaryText(string text) {
                var data = new Forms.DataObject();
                data.SetData(Forms.DataFormats.UnicodeText, text);
                data.SetData("ExcludeClipboardContentFromMonitorProcessing", new MemoryStream(new byte[4]));
                data.SetData("CanIncludeInClipboardHistory", new MemoryStream(new byte[4]));
                _temporary = text;
                _touched = true;
                Forms.Clipboard.SetDataObject(data, true, 5, 40);
                _sequence = GetClipboardSequenceNumber();
                _placed = true;
            }

            /// <summary>Skipped only when the user copied something new in the meantime.</summary>
            internal void Restore() {
                if (!_touched) return;
                try {
                    if (_placed && GetClipboardSequenceNumber() != _sequence && Forms.Clipboard.GetText() != _temporary) return;
                    if (_saved == null) Forms.Clipboard.Clear();
                    else Forms.Clipboard.SetDataObject(_saved, true, 10, 50);
                } catch (ExternalException ex) {
                    UiLogger.Error("WeChatContact", "clipboard restore failed", ex);
                    throw new SwitchStopException("clipboard_restore_failed", "原剪贴板内容恢复失败，请重新复制");
                }
            }
        }
    }
}
