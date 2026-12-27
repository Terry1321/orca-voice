using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.0 Zero-dependency native WPF Markdown renderer (P1 full-spec):
    /// - Headings #{1,6}, GFM tables, fenced code blocks, blockquotes, horizontal rules
    /// - Task lists (- [x] / - [ ]), bullet & ordered lists
    /// - Recursive inline scanner handling nested bold + italic + code (**`*.log` *斜体***),
    ///   strikethrough (~~del~~), images (![alt](url)), clickable Hyperlink with balanced-parens URLs,
    ///   and wrappable long inline code spans (>28 chars never overflow 740px cards).
    /// - ZERO raw Markdown syntax tokens leaked!
    /// </summary>
    internal static class MarkdownRenderer {
        private static readonly Regex RxHeading = new Regex(@"^(#{1,6})\s+(.+)$", RegexOptions.Compiled);
        private static readonly Regex RxTask = new Regex(@"^(\s*)[-\*•]\s+\[([ xX])\]\s+(.+)$", RegexOptions.Compiled);
        private static readonly Regex RxBullet = new Regex(@"^(\s*)[-\*•]\s+(.+)$", RegexOptions.Compiled);
        private static readonly Regex RxOrdered = new Regex(@"^(\s*)(\d+)[\.\)）、]\s+(.+)$", RegexOptions.Compiled);
        private static readonly Regex RxRule = new Regex(@"^\s*(-{3,}|\*{3,}|_{3,})\s*$", RegexOptions.Compiled);
        private static readonly Regex RxQuote = new Regex(@"^\s*>\s?(.*)$", RegexOptions.Compiled);
        private static readonly Regex RxTableSep = new Regex(@"^\s*\|?(\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$", RegexOptions.Compiled);

        private static readonly SolidColorBrush CodeBg = Freeze(Color.FromArgb(0x16, 0x1D, 0x1D, 0x1F));
        private static readonly SolidColorBrush CodeBorder = Freeze(Color.FromArgb(0x20, 0x00, 0x00, 0x00));
        private static readonly SolidColorBrush TableHeaderBg = Freeze(Color.FromArgb(0x14, 0x00, 0x71, 0xE3));
        private static readonly SolidColorBrush TableAltBg = Freeze(Color.FromArgb(0x0A, 0x00, 0x00, 0x00));
        private static readonly FontFamily MonoFont = new FontFamily("Cascadia Mono, Consolas, Courier New");

        private static SolidColorBrush Freeze(Color c) {
            var b = new SolidColorBrush(c);
            b.Freeze();
            return b;
        }

        internal static void RenderInto(StackPanel container, string markdown) {
            container.Children.Clear();
            string src = (markdown ?? "").Replace("\r\n", "\n").Replace("\r", "\n").Trim();
            if (string.IsNullOrEmpty(src)) {
                container.Children.Add(new TextBlock {
                    Text = "（无补充说明）",
                    FontSize = 13,
                    Foreground = GlassTheme.TextTertiary
                });
                return;
            }

            string[] lines = src.Split('\n');
            bool inCodeBlock = false;
            var codeLines = new List<string>();
            bool firstBlock = true;

            for (int i = 0; i < lines.Length; i++) {
                string raw = lines[i];
                string trimmed = raw.Trim();

                if (trimmed.StartsWith("```")) {
                    if (inCodeBlock) {
                        AddCodeBlock(container, string.Join("\n", codeLines.ToArray()), !firstBlock);
                        codeLines.Clear();
                        inCodeBlock = false;
                        firstBlock = false;
                    } else {
                        inCodeBlock = true;
                        codeLines.Clear();
                    }
                    continue;
                }
                if (inCodeBlock) {
                    codeLines.Add(raw);
                    continue;
                }

                if (string.IsNullOrEmpty(trimmed)) {
                    continue;
                }

                // GFM Table detection: header line with '|' followed by separator line `|---|---|`
                if (trimmed.IndexOf('|') >= 0 && i + 1 < lines.Length && RxTableSep.IsMatch(lines[i + 1].Trim())) {
                    var headers = SplitTableRow(trimmed);
                    var rows = new List<List<string>>();
                    int j = i + 2;
                    while (j < lines.Length) {
                        string rTrim = lines[j].Trim();
                        if (string.IsNullOrEmpty(rTrim) || rTrim.IndexOf('|') < 0) break;
                        rows.Add(SplitTableRow(rTrim));
                        j++;
                    }
                    AddTable(container, headers, rows, !firstBlock);
                    i = j - 1;
                    firstBlock = false;
                    continue;
                }

                if (RxRule.IsMatch(trimmed)) {
                    container.Children.Add(new Border {
                        Height = 1,
                        Background = GlassTheme.BorderHairline,
                        Margin = new Thickness(0, firstBlock ? 2 : 9, 0, 9)
                    });
                    firstBlock = false;
                    continue;
                }

                var hm = RxHeading.Match(trimmed);
                if (hm.Success) {
                    int level = hm.Groups[1].Value.Length;
                    string hText = hm.Groups[2].Value.Trim();
                    double fSize = level == 1 ? 15.5 : (level == 2 ? 14.5 : (level == 3 ? 13.8 : 13.2));
                    var tb = new TextBlock {
                        FontFamily = GlassTheme.UiFont,
                        FontSize = fSize,
                        FontWeight = FontWeights.SemiBold,
                        Foreground = GlassTheme.TextPrimary,
                        TextWrapping = TextWrapping.Wrap,
                        Margin = new Thickness(0, firstBlock ? 0 : 10, 0, 4)
                    };
                    AppendInlineRuns(tb.Inlines, hText, fSize, true, false, false);
                    container.Children.Add(tb);
                    firstBlock = false;
                    continue;
                }

                var qm = RxQuote.Match(trimmed);
                if (qm.Success) {
                    var qBorder = new Border {
                        BorderBrush = GlassTheme.Blue,
                        BorderThickness = new Thickness(2.5, 0, 0, 0),
                        Background = new SolidColorBrush(Color.FromArgb(0x0C, 0x00, 0x71, 0xE3)),
                        Padding = new Thickness(9, 4, 8, 4),
                        CornerRadius = new CornerRadius(0, 6, 6, 0),
                        Margin = new Thickness(0, firstBlock ? 0 : 5, 0, 3)
                    };
                    var qTb = new TextBlock {
                        FontFamily = GlassTheme.UiFont,
                        FontSize = 13,
                        Foreground = GlassTheme.TextSecondary,
                        TextWrapping = TextWrapping.Wrap,
                        LineHeight = 20
                    };
                    AppendInlineRuns(qTb.Inlines, qm.Groups[1].Value.Trim(), 13, false, false, false);
                    qBorder.Child = qTb;
                    container.Children.Add(qBorder);
                    firstBlock = false;
                    continue;
                }

                var tm = RxTask.Match(raw);
                if (tm.Success) {
                    int indent = Math.Min(2, tm.Groups[1].Value.Length / 2);
                    bool done = !string.Equals(tm.Groups[2].Value, " ", StringComparison.Ordinal);
                    AddListItem(container, done ? "✓" : "○", tm.Groups[3].Value.Trim(), indent, !firstBlock, done);
                    firstBlock = false;
                    continue;
                }

                var bm = RxBullet.Match(raw);
                if (bm.Success) {
                    int indent = Math.Min(2, bm.Groups[1].Value.Length / 2);
                    AddListItem(container, "•", bm.Groups[2].Value.Trim(), indent, !firstBlock, false);
                    firstBlock = false;
                    continue;
                }

                var om = RxOrdered.Match(raw);
                if (om.Success) {
                    int indent = Math.Min(2, om.Groups[1].Value.Length / 2);
                    AddListItem(container, om.Groups[2].Value + ".", om.Groups[3].Value.Trim(), indent, !firstBlock, false);
                    firstBlock = false;
                    continue;
                }

                var pTb = new TextBlock {
                    FontFamily = GlassTheme.UiFont,
                    FontSize = 13.2,
                    Foreground = GlassTheme.TextSecondary,
                    TextWrapping = TextWrapping.Wrap,
                    LineHeight = 21,
                    Margin = new Thickness(0, firstBlock ? 0 : 5, 0, 2)
                };
                AppendInlineRuns(pTb.Inlines, trimmed, 13.2, false, false, false);
                container.Children.Add(pTb);
                firstBlock = false;
            }

            if (inCodeBlock && codeLines.Count > 0) {
                AddCodeBlock(container, string.Join("\n", codeLines.ToArray()), !firstBlock);
            }
        }

        private static List<string> SplitTableRow(string line) {
            string s = line.Trim();
            if (s.StartsWith("|")) s = s.Substring(1);
            if (s.EndsWith("|")) s = s.Substring(0, s.Length - 1);
            string[] parts = s.Split('|');
            var res = new List<string>(parts.Length);
            for (int i = 0; i < parts.Length; i++) {
                res.Add(parts[i].Trim());
            }
            return res;
        }

        private static void AddTable(StackPanel container, List<string> headers, List<List<string>> rows, bool topGap) {
            int colCount = headers.Count;
            for (int r = 0; r < rows.Count; r++) {
                if (rows[r].Count > colCount) colCount = rows[r].Count;
            }
            if (colCount <= 0) return;

            var outer = new Border {
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(7),
                Margin = new Thickness(0, topGap ? 7 : 0, 0, 5),
                SnapsToDevicePixels = true
            };
            var grid = new Grid();
            for (int c = 0; c < colCount; c++) {
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            }
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            for (int r = 0; r < rows.Count; r++) {
                grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            }

            // Header cells
            for (int c = 0; c < colCount; c++) {
                string txt = c < headers.Count ? headers[c] : "";
                var cell = new Border {
                    Background = TableHeaderBg,
                    BorderBrush = GlassTheme.BorderHairline,
                    BorderThickness = new Thickness(c == 0 ? 0 : 1, 0, 0, 1),
                    Padding = new Thickness(8, 5, 8, 5)
                };
                var tb = new TextBlock {
                    FontFamily = GlassTheme.UiFont,
                    FontSize = 12.2,
                    FontWeight = FontWeights.SemiBold,
                    Foreground = GlassTheme.TextPrimary,
                    TextWrapping = TextWrapping.Wrap
                };
                AppendInlineRuns(tb.Inlines, txt, 12.2, true, false, false);
                cell.Child = tb;
                Grid.SetRow(cell, 0);
                Grid.SetColumn(cell, c);
                grid.Children.Add(cell);
            }

            // Data rows
            for (int r = 0; r < rows.Count; r++) {
                var rowData = rows[r];
                for (int c = 0; c < colCount; c++) {
                    string txt = c < rowData.Count ? rowData[c] : "";
                    var cell = new Border {
                        Background = (r % 2 == 1) ? TableAltBg : Brushes.Transparent,
                        BorderBrush = GlassTheme.BorderHairline,
                        BorderThickness = new Thickness(c == 0 ? 0 : 1, 0, 0, r == rows.Count - 1 ? 0 : 1),
                        Padding = new Thickness(8, 5, 8, 5)
                    };
                    var tb = new TextBlock {
                        FontFamily = GlassTheme.UiFont,
                        FontSize = 12.2,
                        Foreground = GlassTheme.TextSecondary,
                        TextWrapping = TextWrapping.Wrap
                    };
                    AppendInlineRuns(tb.Inlines, txt, 12.2, false, false, false);
                    cell.Child = tb;
                    Grid.SetRow(cell, r + 1);
                    Grid.SetColumn(cell, c);
                    grid.Children.Add(cell);
                }
            }

            outer.Child = grid;
            container.Children.Add(outer);
        }

        private static void AddListItem(StackPanel container, string marker, string body, int indent, bool topGap, bool checkedGreen) {
            var row = new Grid {
                Margin = new Thickness(indent * 14, topGap ? 4 : 0, 0, 2)
            };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(marker.Length > 2 ? 24 : 18) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var mk = new TextBlock {
                Text = marker,
                FontFamily = GlassTheme.UiFont,
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                Foreground = checkedGreen ? GlassTheme.AccentGreen : GlassTheme.Blue,
                VerticalAlignment = VerticalAlignment.Top,
                Margin = new Thickness(0, 1, 0, 0)
            };
            Grid.SetColumn(mk, 0);
            row.Children.Add(mk);

            var tb = new TextBlock {
                FontFamily = GlassTheme.UiFont,
                FontSize = 13.2,
                Foreground = GlassTheme.TextSecondary,
                TextWrapping = TextWrapping.Wrap,
                LineHeight = 20.5
            };
            AppendInlineRuns(tb.Inlines, body, 13.2, false, false, false);
            Grid.SetColumn(tb, 1);
            row.Children.Add(tb);

            container.Children.Add(row);
        }

        private static void AddCodeBlock(StackPanel container, string code, bool topGap) {
            var bd = new Border {
                Background = CodeBg,
                BorderBrush = CodeBorder,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(7),
                Padding = new Thickness(10, 7, 10, 7),
                Margin = new Thickness(0, topGap ? 6 : 0, 0, 4)
            };
            bd.Child = new TextBlock {
                Text = code,
                FontFamily = MonoFont,
                FontSize = 12,
                Foreground = GlassTheme.TextPrimary,
                TextWrapping = TextWrapping.Wrap
            };
            container.Children.Add(bd);
        }

        private static Run MakeStyledRun(string text, bool bold, bool italic, bool strike) {
            var run = new Run(text);
            if (bold) {
                run.FontWeight = FontWeights.SemiBold;
                run.Foreground = GlassTheme.TextPrimary;
            }
            if (italic) {
                run.FontStyle = FontStyles.Italic;
            }
            if (strike) {
                run.TextDecorations = TextDecorations.Strikethrough;
            }
            return run;
        }

        /// <summary>
        /// Recursive stateful inline scanner: cleanly handles nested bold+code+italic (`**`*.log` *斜体***`),
        /// balanced-parens URLs (`[doc](https://a.b/x_(y))`), strikethrough (`~~x~~`), and images (`![alt](url)`).
        /// </summary>
        private static void AppendInlineRuns(InlineCollection inlines, string text, double baseFontSize, bool bold, bool italic, bool strike) {
            if (string.IsNullOrEmpty(text)) return;
            var plain = new StringBuilder();
            int i = 0;
            int n = text.Length;

            while (i < n) {
                // 1) Inline code `...`
                if (text[i] == '`') {
                    int end = text.IndexOf('`', i + 1);
                    if (end > i + 1) {
                        FlushPlain(inlines, plain, bold, italic, strike);
                        string inner = text.Substring(i + 1, end - i - 1);
                        if (inner.Length > 28) {
                            // Long inline code wraps cleanly as a monospace Run instead of overflowing InlineUIContainer!
                            var run = new Run(" " + inner + " ") {
                                FontFamily = MonoFont,
                                FontSize = Math.Max(11.5, baseFontSize - 1.0),
                                Background = CodeBg,
                                Foreground = GlassTheme.TextPrimary,
                                FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal
                            };
                            inlines.Add(run);
                        } else {
                            var pill = new Border {
                                Background = CodeBg,
                                BorderBrush = CodeBorder,
                                BorderThickness = new Thickness(0.8),
                                CornerRadius = new CornerRadius(4),
                                Padding = new Thickness(4.5, 0.5, 4.5, 1),
                                Margin = new Thickness(1, 0, 1, -2),
                                Child = new TextBlock {
                                    Text = inner,
                                    FontFamily = MonoFont,
                                    FontSize = Math.Max(11.5, baseFontSize - 1.0),
                                    FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal,
                                    Foreground = GlassTheme.TextPrimary
                                }
                            };
                            inlines.Add(new InlineUIContainer(pill) { BaselineAlignment = BaselineAlignment.Center });
                        }
                        i = end + 1;
                        continue;
                    }
                }

                // 2) Bold **...** (scans past code spans & nested *italic* to find true closing **)
                if (i + 1 < n && text[i] == '*' && text[i + 1] == '*') {
                    int end = FindClosingDoubleMarker(text, i + 2, '*');
                    if (end > i + 2) {
                        FlushPlain(inlines, plain, bold, italic, strike);
                        string inner = text.Substring(i + 2, end - (i + 2));
                        AppendInlineRuns(inlines, inner, baseFontSize, true, italic, strike);
                        i = end + 2;
                        continue;
                    }
                }

                // 3) Strikethrough ~~...~~
                if (i + 1 < n && text[i] == '~' && text[i + 1] == '~') {
                    int end = FindClosingDoubleMarker(text, i + 2, '~');
                    if (end > i + 2) {
                        FlushPlain(inlines, plain, bold, italic, strike);
                        string inner = text.Substring(i + 2, end - (i + 2));
                        AppendInlineRuns(inlines, inner, baseFontSize, bold, italic, true);
                        i = end + 2;
                        continue;
                    }
                }

                // 4) Image ![alt](url) or Link [label](url) with balanced parentheses support
                if ((text[i] == '!' && i + 1 < n && text[i + 1] == '[') || text[i] == '[') {
                    bool isImg = (text[i] == '!');
                    int bracketStart = isImg ? i + 1 : i;
                    int labelEnd;
                    string url;
                    int nextPos;
                    if (TryParseLink(text, bracketStart, out labelEnd, out url, out nextPos)) {
                        FlushPlain(inlines, plain, bold, italic, strike);
                        string label = text.Substring(bracketStart + 1, labelEnd - bracketStart - 1);
                        if (isImg) {
                            string alt = string.IsNullOrWhiteSpace(label) ? "图片" : label.Trim();
                            inlines.Add(MakeStyledRun("[图片: " + alt + "]", bold, false, strike));
                        } else {
                            AddHyperlink(inlines, label, url, bold, italic, strike);
                        }
                        i = nextPos;
                        continue;
                    }
                }

                // 5) Italic *...* (single asterisk, not followed by whitespace or '*')
                if (text[i] == '*' && i + 1 < n && text[i + 1] != '*' && !char.IsWhiteSpace(text[i + 1])) {
                    int end = FindClosingSingleStar(text, i + 1);
                    if (end > i + 1) {
                        FlushPlain(inlines, plain, bold, italic, strike);
                        string inner = text.Substring(i + 1, end - (i + 1));
                        AppendInlineRuns(inlines, inner, baseFontSize, bold, true, strike);
                        i = end + 1;
                        continue;
                    }
                }

                plain.Append(text[i]);
                i++;
            }
            FlushPlain(inlines, plain, bold, italic, strike);
        }

        private static void FlushPlain(InlineCollection inlines, StringBuilder sb, bool bold, bool italic, bool strike) {
            if (sb.Length == 0) return;
            inlines.Add(MakeStyledRun(sb.ToString(), bold, italic, strike));
            sb.Length = 0;
        }

        private static int FindClosingDoubleMarker(string text, int start, char ch) {
            int i = start;
            int n = text.Length;
            while (i + 1 < n) {
                if (text[i] == '`') {
                    int ce = text.IndexOf('`', i + 1);
                    if (ce > i) { i = ce + 1; continue; }
                }
                if (text[i] == ch && text[i + 1] == ch) {
                    // Handle *** at end of `**`*.log` *斜体***` where 1st '*' closes italic and last '**' closes bold!
                    if (i + 2 < n && text[i + 2] == ch) {
                        return i + 1;
                    }
                    return i;
                }
                i++;
            }
            return -1;
        }

        private static int FindClosingSingleStar(string text, int start) {
            int i = start;
            int n = text.Length;
            while (i < n) {
                if (text[i] == '`') {
                    int ce = text.IndexOf('`', i + 1);
                    if (ce > i) { i = ce + 1; continue; }
                }
                if (text[i] == '*' && !char.IsWhiteSpace(text[i - 1])) {
                    return i;
                }
                i++;
            }
            return -1;
        }

        private static bool TryParseLink(string text, int bracketStart, out int labelEnd, out string url, out int nextPos) {
            labelEnd = -1;
            url = "";
            nextPos = -1;
            int n = text.Length;
            int closeBr = text.IndexOf(']', bracketStart + 1);
            if (closeBr < 0 || closeBr + 1 >= n || text[closeBr + 1] != '(') return false;
            int p = closeBr + 2;
            int depth = 1;
            while (p < n && depth > 0) {
                if (text[p] == '(') depth++;
                else if (text[p] == ')') depth--;
                if (depth > 0) p++;
            }
            if (depth != 0) return false;
            labelEnd = closeBr;
            url = text.Substring(closeBr + 2, p - (closeBr + 2)).Trim();
            nextPos = p + 1;
            return true;
        }

        private static void AddHyperlink(InlineCollection inlines, string label, string url, bool bold, bool italic, bool strike) {
            bool safeHttp = url.StartsWith("https://", StringComparison.OrdinalIgnoreCase)
                            || url.StartsWith("http://", StringComparison.OrdinalIgnoreCase);
            if (!safeHttp) {
                var r = MakeStyledRun(label, bold, italic, strike);
                r.Foreground = GlassTheme.Blue;
                inlines.Add(r);
                return;
            }
            var link = new Hyperlink(MakeStyledRun(label, bold, italic, strike)) {
                Foreground = GlassTheme.Blue,
                TextDecorations = null
            };
            string capturedUrl = url;
            link.Click += (s, e) => {
                try {
                    Process.Start(new ProcessStartInfo(capturedUrl) { UseShellExecute = true });
                } catch (Exception ex) {
                    UiLogger.Warn("Markdown", "Failed to open link: " + ex.Message);
                }
            };
            inlines.Add(link);
        }

        internal static string ExtractRenderedPlainText(StackPanel panel) {
            var sb = new StringBuilder();
            CollectText(panel, sb);
            return sb.ToString();
        }

        private static void CollectText(DependencyObject node, StringBuilder sb) {
            if (node == null) return;
            var tb = node as TextBlock;
            if (tb != null) {
                if (tb.Inlines.Count > 0) {
                    CollectInlines(tb.Inlines, sb);
                    sb.AppendLine();
                } else if (!string.IsNullOrEmpty(tb.Text)) {
                    sb.AppendLine(tb.Text);
                }
                return;
            }
            var bd = node as Border;
            if (bd != null && bd.Child != null) {
                CollectText(bd.Child, sb);
                return;
            }
            var pnl = node as Panel;
            if (pnl != null) {
                foreach (UIElement ch in pnl.Children) CollectText(ch, sb);
            }
        }

        private static void CollectInlines(InlineCollection inlines, StringBuilder sb) {
            foreach (var inl in inlines) {
                var r = inl as Run;
                if (r != null) { sb.Append(r.Text); continue; }
                var sp = inl as Span;
                if (sp != null) { CollectInlines(sp.Inlines, sb); continue; }
                var uic = inl as InlineUIContainer;
                if (uic != null && uic.Child != null) { CollectText(uic.Child, sb); }
            }
        }
    }
}
