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
        // Weixin 4.2 may show web results above the section that holds the contact, so no header ends the
        // list: each one only decides whether the rows below it count.
        private static readonly string[] DisallowedPrefixes = { "聊天记录", "搜一搜", "搜索网络结果", "网络查找", "包含" };
        private static readonly string[] DisallowedHeaders = {
            "公众号", "服务号", "小程序", "视频号", "朋友圈", "收藏", "企业微信联系人", "游戏", "表情", "更多"
        };
        // The magnifier in front of the box text is read as one of these. Symbols such as ○ are already
        // dropped by Normalize.
        private const string MagnifierReadings = "0oq";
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

        /// <summary>Readings of the search box: as they are, and without one leading magnifier character.</summary>
        private static IEnumerable<string> BoxTexts(ScreenLine line) {
            foreach (string t in line.Texts.Select(Normalize)) {
                yield return t;
                if (t.Length >= 2 && MagnifierReadings.IndexOf(t[0]) >= 0) yield return t.Substring(1);
            }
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

        /// <summary>The empty search box shows exactly 「搜索」 (after its magnifier) at the top left. Anything else is not a search box.</summary>
        internal static ScreenLine FindSearchBox(IEnumerable<ScreenLine> lines) {
            var hits = lines.Where(l => InSearchZone(l) && BoxTexts(l).Contains(SearchLabel)).ToList();
            // The same label may be read twice with different magnifier characters, once slightly displaced.
            // The first reading comes from the exact row picture. Two separate labels are still refused.
            return hits.Count > 0 && hits.All(h => Near(hits[0], h, 1.5)) ? hits[0] : null;
        }

        /// <summary>Overlapping horizontally and at most `reach` text heights apart.</summary>
        private static bool Near(ScreenLine a, ScreenLine b, double reach) {
            return Math.Abs(a.CenterY - b.CenterY) < Math.Max(a.H, b.H) * reach
                && Math.Min(a.Right, b.Right) - Math.Max(a.X, b.X) > 0.5 * Math.Min(a.W, b.W);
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
                return BoxTexts(l).Any(t => t == key
                    || t.Length >= 6 && (key.StartsWith(t, StringComparison.Ordinal) || key.EndsWith(t, StringComparison.Ordinal)));
            });
        }

        internal static bool IsHeaderText(string text) {
            string t = HeaderText(text);
            return AllowedHeaders.Contains(t) || DisallowedHeaders.Contains(t) || DisallowedPrefixes.Any(h => t.StartsWith(h, StringComparison.Ordinal));
        }

        /// <summary>The fixed header a line shows, or null for any other text.</summary>
        internal static string HeaderOf(ScreenLine l, ScreenLine box, out bool allowed) {
            var texts = l.Texts.Select(HeaderText).ToList();
            allowed = false;
            string found = DisallowedPrefixes.FirstOrDefault(h => texts.Any(t => t.StartsWith(h, StringComparison.Ordinal)))
                ?? DisallowedHeaders.FirstOrDefault(h => texts.Contains(h));
            if (found != null) return found;
            // Real headers start left of the box text. Web suggestions and contact names start right of it,
            // so a suggestion that reads 「联系人」 opens no section.
            if (l.X > box.X + box.W / 4) return null;
            found = AllowedHeaders.FirstOrDefault(h => texts.Contains(h));
            allowed = found != null;
            // A header that was only half read must close the section above it, never leave it open.
            return found ?? DisallowedPrefixes.Concat(DisallowedHeaders).FirstOrDefault(h => texts.Any(t => t.Distinct().Count(c => h.IndexOf(c) >= 0) >= 2));
        }

        /// <summary>
        /// Only rows below an allowed section header count, up to the next header of another kind. Two rows
        /// with the same name are never guessed between.
        /// </summary>
        internal static RowMatch FindResultRow(IEnumerable<ScreenLine> lines, ScreenLine box, string name, out ScreenLine row) {
            string key = Normalize(name);
            row = null;
            string section = null;
            int hits = 0;
            foreach (var l in ResultLines(lines, box)) {
                bool allowed;
                string header = HeaderOf(l, box, out allowed);
                if (header != null) {
                    section = allowed ? header : null;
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

        private static IEnumerable<ScreenLine> ResultLines(IEnumerable<ScreenLine> lines, ScreenLine box) {
            return lines.Where(l => InLeftColumn(l, box) && l.Y >= box.Bottom).OrderBy(l => l.CenterY);
        }

        /// <summary>
        /// For the log: which fixed headers were read and below which of them the wanted name appeared.
        /// Never contains the name or any other text from the window.
        /// </summary>
        internal static string Describe(IEnumerable<ScreenLine> lines, ScreenLine box, string name) {
            string key = Normalize(name), section = "none";
            var headers = new List<string>();
            var seen = new List<string>();
            int rows = 0;
            foreach (var l in ResultLines(lines, box)) {
                rows++;
                bool allowed;
                string header = HeaderOf(l, box, out allowed);
                if (header != null) {
                    section = header + (allowed ? "+" : "-");
                    headers.Add(section);
                } else if (SameNameOrGroup(l, key)) {
                    seen.Add(section);
                }
            }
            return "rows=" + rows + " headers=[" + string.Join(",", headers) + "] target_seen=" + (seen.Count > 0)
                + " target_under=[" + string.Join(",", seen) + "]";
        }

        /// <summary>
        /// The header of the chat pane equals the name (a group may add its member count). It sits on the
        /// line of the search box (measured: 0.14 text heights apart or less). A share of the window height
        /// would reach into the messages of a tall window, where a speaker may have the same name. Above the
        /// header is only the window frame, so a reading that was placed too high may still count.
        /// </summary>
        internal static bool TitleMatches(IEnumerable<ScreenLine> lines, ScreenLine box, string name) {
            string key = Normalize(name);
            double left = box.X + 3 * box.W, lowest = box.CenterY + box.H, highest = box.CenterY - 2 * box.H;
            return lines.Any(l => l.X >= left && l.X <= 0.9 && l.CenterY >= highest && l.CenterY <= lowest && SameNameOrGroup(l, key));
        }

        /// <summary>
        /// Adds the readings of `extra` to the lines they overlap; new places become new lines. OCR may place
        /// a short text up to a line too low or too high, so equal text that close is the same line; real rows are
        /// about three text heights apart.
        /// </summary>
        internal static List<ScreenLine> Merge(List<ScreenLine> lines, IEnumerable<ScreenLine> extra) {
            foreach (var e in extra) {
                var same = lines.FirstOrDefault(l => Near(l, e, 0.6)) ?? lines.FirstOrDefault(l => Near(l, e, 1.5) && e.Texts.Any(t => IsName(l, t)));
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
