using System;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace OrcaVoiceV5 {
    /// <summary>
    /// One line of text on the WeChat window; all numbers are fractions of the window size. OCR may offer
    /// more than one reading of the same line, and setting Text adds one.
    /// </summary>
    internal sealed class ScreenLine {
        internal readonly List<string> Texts = new List<string>();
        internal string Text {
            get { return Texts.Count > 0 ? Texts[0] : ""; }
            set { if (!Texts.Contains(value)) Texts.Add(value); }
        }
        internal double X, Y, W, H;
        internal double CenterX { get { return X + W / 2; } }
        internal double CenterY { get { return Y + H / 2; } }
        internal double Right { get { return X + W; } }
        internal double Bottom { get { return Y + H; } }
    }

    internal enum RowMatch { None, Unique, Ambiguous }

    /// <summary>
    /// v6.3.0 pure decisions for WeChatContactBridge: what counts as the search box, a result row and a
    /// matching chat title. No Win32 here, so WeChatSelfTest can cover every branch.
    /// Horizontal limits are derived from the search label, because the left column keeps its pixel
    /// width while the window is resized.
    /// </summary>
    internal static class WeChatSearchLogic {
        private const string SearchLabel = "搜索";
        private static readonly string[] AllowedHeaders = { "联系人", "群聊", "最常使用", "功能" };
        private static readonly string[] EndHeaders = { "聊天记录", "搜一搜", "搜索网络结果", "包含" };
        private static readonly string[] OtherHeaders = { "公众号", "服务号", "小程序", "朋友圈", "收藏", "企业微信联系人", "游戏", "表情" };
        // OCR sometimes loses one bracket of the count, or reads "(1" as "0".
        private static readonly Regex MemberCount = new Regex(@"(?:[（(]\d{1,4}[)）]?|\d{1,4}[)）])$");

        /// <summary>NFKC, lower case, letters and digits only: OCR spaces, brackets and emoji never matter.</summary>
        internal static string Normalize(string s) {
            var sb = new StringBuilder();
            foreach (char c in (s ?? "").Normalize(NormalizationForm.FormKC)) {
                if (char.IsLetterOrDigit(c)) sb.Append(char.ToLowerInvariant(c));
            }
            return sb.ToString();
        }

        // OCR may join a section header with the "show all" link on its right.
        private static string HeaderText(string text) {
            string t = Normalize(text);
            int more = t.IndexOf("查看全部", StringComparison.Ordinal);
            return more > 0 ? t.Substring(0, more) : t;
        }

        private static bool SameName(ScreenLine line, string key) {
            return line.Texts.Any(t => Normalize(t) == key);
        }

        /// <summary>
        /// The text that at least two of `copies` equal repetitions share, or "" when they do not line up.
        /// </summary>
        internal static string AgreedCopy(string repeated, int copies) {
            string all = Compact(repeated);
            if (all.Length == 0 || all.Length % copies != 0) return "";
            int n = all.Length / copies;
            var best = Enumerable.Range(0, copies).Select(i => all.Substring(i * n, n)).GroupBy(t => t).OrderByDescending(g => g.Count()).First();
            return best.Count() >= 2 ? best.Key : "";
        }

        /// <summary>Rough width in logical pixels at the usual 14px font.</summary>
        internal static double TextWidth(string s) {
            return (s ?? "").Sum(c => c >= 0x2E80 ? 14.0 : 8.0);
        }

        internal static bool IsName(ScreenLine line, string name) {
            return SameName(line, Normalize(name));
        }

        /// <summary>Exact name, or the name followed by a group member count such as (12).</summary>
        private static bool SameNameOrGroup(ScreenLine line, string key) {
            return SameName(line, key) || line.Texts.Any(t => Normalize(MemberCount.Replace(Compact(t), "")) == key);
        }

        private static string Compact(string s) {
            return new string((s ?? "").Where(c => !char.IsWhiteSpace(c)).ToArray());
        }

        /// <summary>The empty search box shows exactly 「搜索」 at the top left. Anything else is not a search box.</summary>
        internal static ScreenLine FindSearchBox(IEnumerable<ScreenLine> lines) {
            var hits = lines.Where(l => InSearchZone(l) && SameName(l, SearchLabel)).ToList();
            return hits.Count == 1 ? hits[0] : null;
        }

        private static bool InSearchZone(ScreenLine l) {
            return l.CenterX >= 0.04 && l.CenterX <= 0.42 && l.CenterY >= 0 && l.CenterY <= 0.15;
        }

        internal static bool InLeftColumn(ScreenLine l, ScreenLine box) {
            return l.X >= box.X - 2 * box.W && l.X <= box.X + 2.5 * box.W;
        }

        /// <summary>A row of the ordinary chat list, only when exactly one line equals the name.</summary>
        internal static ScreenLine FindSessionRow(IEnumerable<ScreenLine> lines, ScreenLine box, string name) {
            string key = Normalize(name);
            var hits = lines.Where(l => InLeftColumn(l, box) && l.Y > box.Bottom + box.H && l.CenterY <= 0.95
                && SameName(l, key)).ToList();
            return hits.Count == 1 ? hits[0] : null;
        }

        /// <summary>
        /// The box holds the name. A long name may be clipped by the box, so its visible part must then be
        /// the beginning or the end of the name.
        /// </summary>
        internal static bool SearchBoxShows(IEnumerable<ScreenLine> lines, ScreenLine box, string name) {
            string key = Normalize(name);
            return lines.Any(l => {
                if (!InSearchZone(l) || Math.Abs(l.CenterY - box.CenterY) > box.H) return false;
                if (SameName(l, key)) return true;
                string t = Normalize(l.Text);
                return t.Length >= 6 && (key.StartsWith(t, StringComparison.Ordinal) || key.EndsWith(t, StringComparison.Ordinal));
            });
        }

        /// <summary>
        /// Only rows below an allowed section header and above chat records or web search count. Two rows
        /// with the same name are never guessed between.
        /// </summary>
        internal static RowMatch FindResultRow(IEnumerable<ScreenLine> lines, ScreenLine box, string name, out ScreenLine row) {
            string key = Normalize(name);
            row = null;
            string section = null;
            int hits = 0;
            foreach (var l in lines.Where(l => InLeftColumn(l, box) && l.Y >= box.Bottom && l.CenterY <= 0.75).OrderBy(l => l.CenterY)) {
                var texts = l.Texts.Select(HeaderText).ToList();
                if (texts.Any(t => EndHeaders.Any(h => t.StartsWith(h, StringComparison.Ordinal)))) break;
                string allowed = texts.FirstOrDefault(t => AllowedHeaders.Contains(t));
                if (allowed != null) {
                    section = allowed;
                    continue;
                }
                if (texts.Any(t => OtherHeaders.Contains(t))) {
                    section = null;
                    continue;
                }
                if (section == null) continue;
                bool match = section == "联系人" ? SameName(l, key) : SameNameOrGroup(l, key);
                if (!match) continue;
                hits++;
                row = l;
            }
            if (hits == 1) return RowMatch.Unique;
            row = null;
            return hits == 0 ? RowMatch.None : RowMatch.Ambiguous;
        }

        /// <summary>The header of the chat pane equals the name (a group may add its member count).</summary>
        internal static bool TitleMatches(IEnumerable<ScreenLine> lines, ScreenLine box, string name) {
            string key = Normalize(name);
            double left = box.X + 3.5 * box.W;
            return lines.Any(l => l.X >= left && l.X <= 0.88 && l.CenterY <= 0.12 && SameNameOrGroup(l, key));
        }

        /// <summary>Adds the readings of `extra` to the lines they overlap; new places become new lines.</summary>
        internal static List<ScreenLine> Merge(List<ScreenLine> lines, IEnumerable<ScreenLine> extra) {
            foreach (var e in extra) {
                var same = lines.FirstOrDefault(l => Math.Abs(l.CenterY - e.CenterY) < Math.Max(l.H, e.H) * 0.6
                    && Math.Min(l.Right, e.Right) - Math.Max(l.X, e.X) > 0.5 * Math.Min(l.W, e.W));
                if (same == null) lines.Add(e);
                else foreach (string t in e.Texts) same.Text = t;
            }
            return lines;
        }

        internal static bool SamePlace(ScreenLine a, ScreenLine b) {
            return a != null && b != null && Math.Abs(a.CenterX - b.CenterX) < 0.01 && Math.Abs(a.CenterY - b.CenterY) < 0.01;
        }
    }
}
