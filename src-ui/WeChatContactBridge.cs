using System;
using System.Collections.Generic;

namespace OrcaVoiceV5 {
    /// <summary>What the flow may do to WeChat. Deliberately has no way to confirm or send anything.</summary>
    internal interface IWeChatSurface {
        /// <summary>Top strip: search box and chat title. `name` only limits which rows are read.</summary>
        List<ScreenLine> ReadTop(string name);
        /// <summary>Left column: chat list, or search results while searching, wherever WeChat shows them.</summary>
        List<ScreenLine> ReadLeft(ScreenLine box, string name, bool results);
        /// <summary>Separate result windows open right now; only for the log.</summary>
        int CountDropdowns(ScreenLine box);
        /// <summary>`target` must come from the latest reading.</summary>
        void Click(ScreenLine target);
        void BackupClipboard();
        void PasteName(string name);
        void RestoreClipboard();
        /// <summary>False only when a visible text cursor is provably somewhere else.</summary>
        bool CursorMayBeInSearchBox();
        void CloseSearch();
        void Pause(int ms);
    }

    /// <summary>
    /// v6.3.0: opens the chat window of one whitelisted WeChat contact or group, and nothing else.
    /// WeChat posts a message only on the confirm key or its send button. This flow uses neither: the
    /// only keys are paste and cancel, and the only clicks are the search box and a row whose text equals
    /// the whitelist name. Success is reported only after the chat title was read back. The steps run
    /// against IWeChatSurface so WeChatSelfTest can prove them; tests_v630.rs audits the sources.
    /// </summary>
    internal static class WeChatContactBridge {
        /// <summary>One second below WECHAT_CONTACT_TIMEOUT_SECS in session/switch.rs.</summary>
        internal const int HardTimeoutMs = 9000;
        /// <summary>One more reading may still be under way when the budget ends; then the clipboard and the search box.</summary>
        internal const int CleanupReserveMs = 1300;
        private const int ResultPolls = 5;
        private const int PollMs = 150;
        internal const string ResultsMoved = "results_moved";
        private const string ClearByHand = "；请清空微信搜索框";

        internal static OrcaBridgeResult OpenChat(SwitchAppDto dto, Func<bool> cancelled) {
            return AppWindowBridge.RunSerialized("wechat_contact", HardTimeoutMs, cancelled, step => {
                IntPtr main = AppWindowBridge.ActivateTarget(dto, step);
                WeChatLiveSurface.RequireWeChatProcess(main);
                OpenChatCore(new WeChatLiveSurface(main, step), dto.WechatName);
            }, CleanupReserveMs);
        }

        internal static void OpenChatCore(IWeChatSurface s, string name) {
            if (WeChatSearchLogic.Normalize(name).Length < 2) throw new SwitchStopException("failed", "未指定联系人");
            var top = s.ReadTop(name);
            var box = WeChatSearchLogic.FindSearchBox(top);
            if (box == null) {
                int popups = s.CountDropdowns(null);
                UiLogger.Warn("WeChatContact", "search_box_missing popup_found=" + (popups > 0) + " popup_count=" + popups
                    + " top_rows=" + top.Count + " target_seen=" + top.Exists(l => WeChatSearchLogic.IsName(l, name)));
                throw new SwitchStopException("search_box_missing", "未识别到微信搜索框，已取消以防误操作；框内如有文字请先清空");
            }
            if (WeChatSearchLogic.TitleMatches(top, box, name)) return;

            // The chat is often already in the list; no typing needed then.
            var row = WeChatSearchLogic.FindSessionRow(s.ReadLeft(box, name, false), box, name);
            if (row != null) {
                s.Click(row);
                if (WaitForTitle(s, box, name)) return;
            }
            SearchAndOpen(s, box, name);
        }

        private static void SearchAndOpen(IWeChatSurface s, ScreenLine box, string name) {
            s.BackupClipboard();
            bool typed = false, pasted = false;
            try {
                s.Click(box);
                s.Pause(PollMs);
                if (!s.CursorMayBeInSearchBox()) {
                    throw new SwitchStopException("search_unverified", "未能确认微信搜索框，已取消以防误操作");
                }
                s.PasteName(name);
                pasted = true;
                for (int i = 0; i < ResultPolls && !typed; i++) {
                    s.Pause(PollMs);
                    typed = WeChatSearchLogic.SearchBoxShows(s.ReadTop(name), box, name);
                }
            } catch (SwitchStopException stop) {
                if (!pasted) throw;
                throw new SwitchStopException(stop.Status, stop.Message + ClearByHand);
            } finally {
                s.RestoreClipboard();
            }
            // Without this proof no further key is pressed either: nobody knows where the text went.
            if (!typed) throw new SwitchStopException("search_unverified", "未能确认微信搜索框内容，已停止，请清空微信搜索框后重试");

            try {
                ClickResult(s, box, name);
            } catch (SwitchStopException stop) {
                // Leftover text would hide the search label and block every later request.
                if (TryCloseSearch(s)) throw;
                throw new SwitchStopException(stop.Status, stop.Message + ClearByHand);
            }
            if (!WaitForTitle(s, box, name)) {
                throw new SwitchStopException("title_unverified", "已点开搜索结果，但未能核实聊天标题，请核对");
            }
        }

        /// <summary>One more try when the list moved between reading and clicking; nothing was clicked then.</summary>
        private static void ClickResult(IWeChatSurface s, ScreenLine box, string name) {
            try {
                s.Click(WaitForResult(s, box, name));
            } catch (SwitchStopException stop) {
                if (stop.Status != ResultsMoved) throw;
                s.Click(WaitForResult(s, box, name));
            }
        }

        /// <summary>Needs the same unique row twice in a row, so a list that is still moving is never clicked.</summary>
        private static ScreenLine WaitForResult(IWeChatSurface s, ScreenLine box, string name) {
            ScreenLine last = null;
            var state = RowMatch.None;
            var lines = new List<ScreenLine>();
            for (int i = 0; i < ResultPolls; i++) {
                s.Pause(PollMs);
                ScreenLine row;
                lines = s.ReadLeft(box, name, true);
                state = WeChatSearchLogic.FindResultRow(lines, box, name, out row);
                if (state == RowMatch.Unique && WeChatSearchLogic.SamePlace(row, last)) return row;
                last = row;
            }
            if (state == RowMatch.Ambiguous) {
                throw new SwitchStopException("ambiguous", "微信里有多个「" + name + "」，请手动选择");
            }
            int popups = s.CountDropdowns(box);
            UiLogger.Warn("WeChatContact", "not_found popup_found=" + (popups > 0) + " popup_count=" + popups
                + " " + WeChatSearchLogic.Describe(lines, box, name));
            throw new SwitchStopException("not_found", "未在微信搜索结果中找到「" + name + "」");
        }

        /// <summary>Only called after the box was seen to hold the name, at most once. Refused if the user moved on.</summary>
        private static bool TryCloseSearch(IWeChatSurface s) {
            try {
                s.CloseSearch();
                return true;
            } catch (SwitchStopException) {
                return false;
            }
        }

        private static bool WaitForTitle(IWeChatSurface s, ScreenLine box, string name) {
            for (int i = 0; i < 4; i++) {
                s.Pause(PollMs);
                if (WeChatSearchLogic.TitleMatches(s.ReadTop(name), box, name)) return true;
            }
            return false;
        }
    }
}
