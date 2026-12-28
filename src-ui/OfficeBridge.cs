using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0.1: the document tabs of WPS, the sheets of a table, and the size of the window in front. Never
    /// answers a question WPS asks, such as the one about unsaved changes.
    /// </summary>
    internal static class OfficeBridge {
        [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
        [DllImport("user32.dll")] private static extern bool IsZoomed(IntPtr hWnd);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern IntPtr GetWindowLongPtr(IntPtr hWnd, int index);

        private const int SW_MAXIMIZE = 3, SW_RESTORE = 9, GWL_STYLE = -16;
        private const long WS_MAXIMIZEBOX = 0x10000;
        private const int LimitMs = 700, Polls = 6, PollMs = 90;
        private static readonly string[] Wps = { "wps", "et", "wpp" };
        /// <summary>Tables also exist in Excel, which has the same shortcut.</summary>
        private static readonly string[] Tables = { "wps", "et", "excel" };

        internal static bool IsWps(string process) { return Array.IndexOf(Wps, process) >= 0; }

        /// <summary>Null for anything else.</summary>
        internal static ushort[] KeysFor(string tool, string to) {
            bool next = to == "next";
            if (!next && to != "prev") return null;
            if (tool == "switch_sheet") return new[] { NativeInput.Ctrl, next ? NativeInput.PageDown : NativeInput.PageUp };
            if (tool != "switch_document") return null;
            return next ? new[] { NativeInput.Ctrl, NativeInput.Tab } : new[] { NativeInput.Ctrl, NativeInput.Shift, NativeInput.Tab };
        }

        /// <summary>Null when WPS shows no document tabs or does not answer in time.</summary>
        internal static NumberLayer Numbers(IntPtr window) {
            var tabs = WeChatLiveSurface.RunLimited(() => TabFinder.DocumentTabs(UiNode.Of(window)), LimitMs);
            var layer = tabs == null || tabs.Count == 0 ? null : TabFinder.Number(window, tabs);
            if (layer != null) layer.IsDocuments = true;
            return layer;
        }

        internal static NumberLayer Switch(string tool, string to, SwitchStep step) {
            var keys = KeysFor(tool, to);
            if (keys == null) throw new SwitchStopException("failed", "不支持的文档操作");
            bool sheet = tool == "switch_sheet";
            IntPtr main = Require(sheet ? Tables : Wps);
            Press(main, keys, step);
            // Neither the sheets nor the selected document can be read back.
            step.Finish("ok", "已按" + (to == "next" ? "下一个" : "上一个") + (sheet ? "工作表" : "文档"));
            return sheet || !IsWps(AppWindowBridge.ProcessOf(main)) ? null : Later(main, step);
        }

        internal static NumberLayer CloseDocument(SwitchStep step) {
            IntPtr main = Require(Wps);
            var before = Numbers(main);
            if (before == null) throw new SwitchStopException("no_document", "没有看到打开的文档，没有关闭");
            Press(main, new[] { NativeInput.Ctrl, (ushort)'W' }, step);
            NumberLayer after = null;
            for (int i = 0; i < Polls; i++) {
                step.WaitUntil(() => false, PollMs);
                if (AppWindowBridge.Foreground() != main) break;
                after = Numbers(main);
                if (after == null || after.Marks.Count < before.Marks.Count) {
                    step.Finish("ok", "已关闭当前文档");
                    return after;
                }
            }
            step.Finish("unverified", "WPS 可能在询问是否保存，请自己选择");
            return null;
        }

        private static NumberLayer Later(IntPtr main, SwitchStep step) {
            step.WaitUntil(() => false, PollMs);
            return AppWindowBridge.Foreground() == main ? Numbers(main) : null;
        }

        private static IntPtr Require(string[] processes) {
            IntPtr front = AppWindowBridge.Foreground();
            if (front == IntPtr.Zero || Array.IndexOf(processes, AppWindowBridge.ProcessOf(front)) < 0) throw new SwitchStopException("not_front", "WPS 不在最前，请先说「打开文档」");
            if (AppWindowBridge.HasOwner(front)) throw new SwitchStopException("dialog", "WPS 正开着对话框，请先处理");
            return front;
        }

        private static void Press(IntPtr main, ushort[] keys, SwitchStep step) {
            NativeInput.WaitForFreeHands(step);
            NativeInput.Chord(keys, () => {
                step.Check();
                if (AppWindowBridge.Foreground() != main) throw new SwitchStopException("focus_lost", "WPS 窗口失去焦点，已停止");
            });
        }

        /// <summary>`max` or `restore` for the window the user is looking at.</summary>
        internal static void Resize(string to, string app, SwitchStep step) {
            IntPtr front = AppWindowBridge.Foreground();
            if (front == IntPtr.Zero || AppWindowBridge.IsOwn(front) || AppWindowBridge.IsShell(front)) throw new SwitchStopException("no_window", "请先切到要操作的软件");
            string there = DesktopPlanRunner.AppOf(AppWindowBridge.ProcessOf(front));
            if (app != "screen" && app.Length > 0 && there != app) throw new SwitchStopException("not_front", "要操作的软件不在最前，已停止");
            bool larger = to == "max";
            if (!larger && to != "restore") throw new SwitchStopException("failed", "不支持的窗口操作");
            if (IsZoomed(front) == larger) {
                step.Finish("ok", larger ? "窗口已经是最大" : "窗口没有最大化");
                return;
            }
            if (larger && (GetWindowLongPtr(front, GWL_STYLE).ToInt64() & WS_MAXIMIZEBOX) == 0) throw new SwitchStopException("fixed_size", "这个窗口不能最大化");
            step.Check();
            ShowWindowAsync(front, larger ? SW_MAXIMIZE : SW_RESTORE);
            if (!step.WaitUntil(() => IsZoomed(front) == larger, 800)) throw new SwitchStopException("unverified", "窗口没有变化，请重试");
            step.Finish("ok", larger ? "窗口已最大化" : "窗口已还原");
        }
    }
}
