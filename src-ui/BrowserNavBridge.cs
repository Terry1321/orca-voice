using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>What a navigation may do to the browser; the self-test runs the same steps against a fake.</summary>
    internal interface IBrowserFrame {
        /// <summary>Throws unless the window in front is this browser.</summary>
        void RequireFront();
        void NewTab();
        void GoToAddressBar();
        /// <summary>Text of the address bar when the cursor is in it, otherwise null.</summary>
        string AddressText();
        void BackupClipboard();
        void Paste(string text);
        void RestoreClipboard();
        /// <summary>Only while the address bar has the cursor and shows `typed`.</summary>
        void Confirm(string typed);
        void Pause(int ms);
    }

    /// <summary>
    /// v7.0: opens an address or a search in a new tab. The only file of this program that may press the
    /// confirm key, and only when chrome.exe or msedge.exe is in front, the cursor is in the address bar of a
    /// tab that was just opened, and the bar shows exactly the text that was put there.
    /// </summary>
    internal static class BrowserNavBridge {
        internal static readonly string[] Browsers = { "chrome", "msedge" };
        private const ushort Enter = 0x0D;
        private const int MaxLength = 2000, Polls = 10, PollMs = 80, ReadLimitMs = 600;

        internal static SwitchAppDto Target() {
            return new SwitchAppDto { TargetId = "browser", Label = "浏览器", Processes = Browsers };
        }

        internal static void NewTab(SwitchStep step) {
            IntPtr main = AppWindowBridge.ActivateTarget(Target(), step);
            var frame = new LiveFrame(main, step);
            OpenEmptyTab(frame);
            step.Finish("ok", "已打开新标签页");
        }

        internal static void OpenUrl(string address, SwitchStep step) {
            if (!IsWebAddress(address)) throw new SwitchStopException("bad_address", "这个网址不能打开");
            Go(address, address, "已打开网页", step);
        }

        internal static void Search(string query, SwitchStep step) {
            string words = OneLine(query);
            if (words.Length == 0) throw new SwitchStopException("failed", "没有要搜索的内容");
            // A leading question mark makes both browsers search, even for text that looks like an address.
            Go("? " + words, "https://www.bing.com/search?q=" + Uri.EscapeDataString(words), "已搜索", step);
        }

        private static void Go(string typed, string address, string receipt, SwitchStep step) {
            IntPtr main;
            try {
                main = AppWindowBridge.ActivateTarget(Target(), step);
            } catch (SwitchStopException stop) {
                if (stop.Status != "not_running") throw;
                // No browser is open: Windows starts the usual one. `address` was checked to be http or https.
                step.Check();
                using (Process.Start(new ProcessStartInfo(address) { UseShellExecute = true })) { }
                step.Finish("ok", receipt + "（已启动浏览器）");
                return;
            }
            NavigateCore(new LiveFrame(main, step), typed);
            step.Finish("ok", receipt);
        }

        internal static bool IsWebAddress(string address) {
            Uri uri;
            return address != null && address.Length <= MaxLength && address == OneLine(address) && Uri.TryCreate(address, UriKind.Absolute, out uri)
                && (uri.Scheme == Uri.UriSchemeHttp || uri.Scheme == Uri.UriSchemeHttps) && uri.Host.Length > 0;
        }

        internal static string OneLine(string text) {
            string line = new string((text ?? "").Select(c => char.IsControl(c) ? ' ' : c).ToArray()).Trim();
            return line.Length > MaxLength ? line.Substring(0, MaxLength) : line;
        }

        /// <summary>An address bar that still shows the old page means that no tab was opened; typing there would replace it.</summary>
        private static void OpenEmptyTab(IBrowserFrame f) {
            f.RequireFront();
            f.NewTab();
            if (WaitForBar(f, t => t.Length == 0)) return;
            f.RequireFront();
            f.GoToAddressBar();
            if (!WaitForBar(f, t => t.Length == 0)) throw new SwitchStopException("address_bar", "没有确认新标签页的地址栏，已停止");
        }

        internal static void NavigateCore(IBrowserFrame f, string typed) {
            OpenEmptyTab(f);
            f.BackupClipboard();
            try {
                f.RequireFront();
                f.Paste(typed);
                if (!WaitForBar(f, t => SameAddress(t, typed))) throw new SwitchStopException("address_bar", "地址栏内容没有核对上，已停止");
                f.RequireFront();
                f.Confirm(typed);
                f.Pause(PollMs);
            } finally {
                f.RestoreClipboard();
            }
        }

        /// <summary>
        /// The last check before a key goes down, after any wait for free hands: the cursor is still in the
        /// address bar, the bar shows what it should, and then the window in front is still this browser.
        /// </summary>
        internal static void RequireBar(IBrowserFrame f, Func<string, bool> good) {
            string text = f.AddressText();
            if (text == null || !good(text)) throw new SwitchStopException("address_bar", "光标离开了地址栏，已停止");
            f.RequireFront();
        }

        private static bool WaitForBar(IBrowserFrame f, Func<string, bool> good) {
            for (int i = 0; i < Polls; i++) {
                f.Pause(PollMs);
                string text = f.AddressText();
                if (text != null && good(text)) return true;
            }
            return false;
        }

        /// <summary>The bar may hide the scheme or a closing slash.</summary>
        internal static bool SameAddress(string shown, string typed) {
            Func<string, string> bare = s => {
                string t = s.Trim();
                foreach (string scheme in new[] { "https://", "http://" }) {
                    if (t.StartsWith(scheme, StringComparison.OrdinalIgnoreCase)) t = t.Substring(scheme.Length);
                }
                return t.TrimEnd('/');
            };
            return shown.Length > 0 && string.Equals(bare(shown), bare(typed), StringComparison.Ordinal);
        }

        private sealed class LiveFrame : IBrowserFrame {
            private readonly IntPtr _main;
            private readonly SwitchStep _step;
            private ClipboardBackup _clipboard;

            internal LiveFrame(IntPtr main, SwitchStep step) {
                _main = main;
                _step = step;
            }

            public void RequireFront() {
                _step.Check();
                if (!AppWindowBridge.IsInFront(_main) || Array.IndexOf(Browsers, AppWindowBridge.ProcessOf(AppWindowBridge.Foreground())) < 0) {
                    throw new SwitchStopException("focus_lost", "浏览器不在最前，已停止");
                }
            }

            public void NewTab() { Press(RequireFront, NativeInput.Ctrl, 'T'); }

            public void GoToAddressBar() { Press(RequireFront, NativeInput.Ctrl, 'L'); }

            public void Confirm(string typed) { Press(() => RequireBar(this, t => SameAddress(t, typed)), Enter); }

            private void Press(Action mayPress, params ushort[] keys) {
                NativeInput.WaitForFreeHands(_step);
                NativeInput.Chord(keys, mayPress);
            }

            public string AddressText() {
                return WeChatLiveSurface.RunLimited(() => {
                    var e = AutomationElement.FocusedElement;
                    if (e == null || e.Current.ControlType != ControlType.Edit) return null;
                    uint owner = AppWindowBridge.ProcessIdOf(_main);
                    if ((uint)e.Current.ProcessId != owner) return null;
                    // A text field of the page itself lies inside the document.
                    for (var up = TreeWalker.ControlViewWalker.GetParent(e); up != null; up = TreeWalker.ControlViewWalker.GetParent(up)) {
                        if (up.Current.ControlType == ControlType.Document) return null;
                    }
                    object pattern;
                    return e.TryGetCurrentPattern(ValuePattern.Pattern, out pattern) ? ((ValuePattern)pattern).Current.Value ?? "" : null;
                }, ReadLimitMs);
            }

            public void BackupClipboard() { _clipboard = ClipboardBackup.Capture(); }

            public void Paste(string text) {
                _clipboard.PutTemporaryText(text);
                Press(() => RequireBar(this, t => t.Length == 0), NativeInput.Ctrl, 'V');
            }

            public void RestoreClipboard() { if (_clipboard != null) _clipboard.Restore(); }

            public void Pause(int ms) { _step.WaitUntil(() => false, ms); }
        }
    }
}
