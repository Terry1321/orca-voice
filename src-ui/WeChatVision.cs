using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Windows.Foundation;
using Windows.Globalization;
using Windows.Graphics.Imaging;
using Windows.Media.Ocr;
using Windows.Storage.Streams;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.3.0: reads the text of one window with the OCR engine built into Windows. Everything stays in
    /// memory on this computer: no image and no recognised text is written to disk or to the log.
    /// The engine drops isolated two-character names from a large picture, so ReadRows cuts out every
    /// text row, evens out its contrast, repeats it three times on a sheet and reads that sheet. A
    /// reading counts only when at least two of the three copies agree.
    /// </summary>
    internal static class WeChatVision {
        [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);

        private const uint PW_RENDERFULLCONTENT = 2;
        private const int OcrTimeoutMs = 1500;
        private const double Upscale = 2.0;
        private const int Copies = 3;
        private const int MaxRows = 40;
        private const int EdgeContrast = 16;
        private const int SheetPaper = 237;
        [ThreadStatic] private static OcrEngine _engine;

        internal static Bitmap Capture(IntPtr hwnd, int width, int height) {
            // No alpha: a floating window would otherwise come out partly transparent.
            var bmp = new Bitmap(width, height, PixelFormat.Format32bppRgb);
            bool ok;
            using (var g = Graphics.FromImage(bmp)) {
                IntPtr hdc = g.GetHdc();
                try {
                    ok = PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT);
                } finally {
                    g.ReleaseHdc(hdc);
                }
            }
            if (ok) return bmp;
            bmp.Dispose();
            throw new SwitchStopException("capture_failed", "无法读取微信窗口画面，已停止");
        }

        /// <summary>
        /// Plain OCR of `region` (fractions of the image) at double size. `stretch` maps grey 140..235 to
        /// full contrast, which recovers the pale search placeholder.
        /// </summary>
        internal static List<ScreenLine> Read(Bitmap image, RectangleF region, bool stretch) {
            var src = ToPixels(image, region);
            double scale = Math.Min(Upscale, OcrEngine.MaxImageDimension / (double)Math.Max(src.Width, src.Height));
            using (var crop = new Bitmap((int)(src.Width * scale), (int)(src.Height * scale), PixelFormat.Format32bppArgb)) {
                using (var g = Graphics.FromImage(crop))
                using (var attributes = new ImageAttributes()) {
                    g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                    if (stretch) attributes.SetColorMatrix(ContrastMatrix(140, 235, 0, 255, 1));
                    g.DrawImage(image, new Rectangle(0, 0, crop.Width, crop.Height),
                        src.X, src.Y, src.Width, src.Height, GraphicsUnit.Pixel, attributes);
                }
                return Recognize(crop).Select(l => new ScreenLine {
                    Text = l.Text,
                    X = (src.X + l.X / scale) / image.Width,
                    Y = (src.Y + l.Y / scale) / image.Height,
                    W = l.W / scale / image.Width,
                    H = l.H / scale / image.Height
                }).ToList();
            }
        }

        /// <summary>
        /// OCR of everything darker than light grey or clearly green, as black ink on white at double size.
        /// Measured: the pale green label of the idle send button is lost in every other reading.
        /// </summary>
        internal static List<ScreenLine> ReadInk(Bitmap image, RectangleF region) {
            var src = ToPixels(image, region);
            int stride;
            byte[] p = Pixels(image, src, out stride);
            for (int i = 0; i < p.Length; i += 4) {
                bool ink = (p[i] * 29 + p[i + 1] * 150 + p[i + 2] * 77) >> 8 < 218 || p[i + 1] > p[i + 2] + 15;
                p[i] = p[i + 1] = p[i + 2] = (byte)(ink ? 0 : 255);
                p[i + 3] = 255;
            }
            using (var sheet = new Bitmap(src.Width, src.Height, PixelFormat.Format32bppArgb)) {
                var data = sheet.LockBits(new Rectangle(0, 0, src.Width, src.Height), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
                try {
                    for (int y = 0; y < src.Height; y++) Marshal.Copy(p, y * stride, data.Scan0 + y * data.Stride, stride);
                } finally {
                    sheet.UnlockBits(data);
                }
                return Read(sheet, new RectangleF(0, 0, 1, 1), false).Select(l => new ScreenLine {
                    Text = l.Text,
                    X = (src.X + l.X * src.Width) / image.Width,
                    Y = (src.Y + l.Y * src.Height) / image.Height,
                    W = l.W * src.Width / image.Width,
                    H = l.H * src.Height / image.Height
                }).ToList();
            }
        }

        /// <summary>Columns where both areas (same left and right) show a colour step in nearly every row.</summary>
        internal static List<int> VerticalEdges(Bitmap image, Rectangle upper, Rectangle lower) {
            const int Reach = 4, Step = 3;
            var found = new List<int>();
            var all = Rectangle.Union(upper, lower);
            all.Intersect(new Rectangle(0, 0, image.Width, image.Height));
            if (all.Width <= Reach || upper.Height <= 0 || lower.Height <= 0) return found;
            int stride;
            byte[] p = Pixels(image, all, out stride);
            Func<int, Rectangle, bool> edge = (x, area) => {
                int rows = 0, steps = 0;
                for (int y = Math.Max(area.Top, all.Top) - all.Top; y < Math.Min(area.Bottom, all.Bottom) - all.Top; y += 3) {
                    int a = y * stride + x * 4, b = a + Reach * 4;
                    rows++;
                    if (Math.Abs(p[a] - p[b]) >= Step || Math.Abs(p[a + 1] - p[b + 1]) >= Step || Math.Abs(p[a + 2] - p[b + 2]) >= Step) steps++;
                }
                return rows > 0 && steps >= rows * 0.9;
            };
            for (int x = 0; x + Reach < all.Width; x++) {
                if (edge(x, lower) && edge(x, upper)) found.Add(all.X + x + Reach);
            }
            return found;
        }

        /// <summary>
        /// The natural colours and the stretched ones. Each reads text the other one misses: the plain
        /// picture keeps section headers, the stretched one the pale search placeholder.
        /// </summary>
        internal static List<ScreenLine> ReadBoth(Bitmap image, RectangleF region) {
            return WeChatSearchLogic.Merge(Read(image, region, false), Read(image, region, true));
        }

        /// <summary>
        /// Row by row reading. `wanted` drops rows by position and size before the slow part. Rows without
        /// an agreed reading get up to three more attempts; so do all rows while nothing satisfies `found`.
        /// </summary>
        internal static List<ScreenLine> ReadRows(Bitmap image, RectangleF region, double dpiScale,
            Func<ScreenLine, bool> wanted, Func<ScreenLine, bool> found) {
            var rows = FindRows(image, ToPixels(image, region), dpiScale).Select(r => new RowImage {
                Pixels = r.Box, Dark = r.Dark, Light = r.Light, Inverted = r.Inverted,
                Line = new ScreenLine {
                    X = r.Box.X / (double)image.Width, Y = r.Box.Y / (double)image.Height,
                    W = r.Box.Width / (double)image.Width, H = r.Box.Height / (double)image.Height
                }
            }).Where(r => wanted(r.Line)).Take(MaxRows).ToList();
            ReadSheet(image, rows, 32, false);
            ReadSheet(image, rows.Any(r => found(r.Line)) ? rows.Where(IsUnread).ToList() : rows, 44, true);
            ReadSheet(image, rows.Where(IsUnread).ToList(), 60, false);
            ReadSheet(image, rows.Where(IsUnread).ToList(), 24, true);
            return rows.Select(r => r.Line).Where(l => l.Texts.Count > 0).ToList();
        }

        private static bool IsUnread(RowImage row) { return row.Line.Texts.Count == 0; }

        private sealed class RowImage {
            internal Rectangle Pixels;
            internal int Dark = 255, Light;
            internal bool Inverted;
            internal ScreenLine Line;
        }

        /// <summary>`bold` draws every copy twice with a small offset, which keeps thin strokes alive.</summary>
        private static void ReadSheet(Bitmap image, List<RowImage> rows, int glyph, bool bold) {
            if (rows.Count == 0) return;
            int rowHeight = glyph * 3 / 2 + 24;
            const int margin = 40;
            var sizes = rows.Select(r => {
                double scale = glyph / (double)Math.Max(1, r.Pixels.Height);
                return new { Pad = Math.Max(2, r.Pixels.Height / 5), Scale = scale };
            }).ToList();
            int width = rows.Select((r, i) => margin * 2 + (int)((r.Pixels.Width + 3 * sizes[i].Pad) * sizes[i].Scale) * Copies).Max();
            width = Math.Min(width, (int)OcrEngine.MaxImageDimension);
            using (var sheet = new Bitmap(width, rows.Count * rowHeight + margin, PixelFormat.Format32bppArgb)) {
                using (var g = Graphics.FromImage(sheet)) {
                    g.Clear(Color.FromArgb(SheetPaper, SheetPaper, SheetPaper));
                    g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    for (int i = 0; i < rows.Count; i++) {
                        var r = rows[i];
                        var src = r.Pixels;
                        src.Inflate(sizes[i].Pad, Math.Min(2, sizes[i].Pad));
                        src.Intersect(new Rectangle(0, 0, image.Width, image.Height));
                        int w = (int)(src.Width * sizes[i].Scale), h = (int)(src.Height * sizes[i].Scale);
                        for (int pass = 0; pass < (bold ? 2 : 1); pass++) {
                            using (var attributes = new ImageAttributes()) {
                                attributes.SetColorMatrix(r.Inverted
                                    ? ContrastMatrix(r.Light, r.Dark, 0, SheetPaper, pass == 0 ? 1 : 0.5f)
                                    : ContrastMatrix(r.Dark, r.Light, 0, SheetPaper, pass == 0 ? 1 : 0.5f));
                                attributes.SetWrapMode(WrapMode.TileFlipXY);
                                for (int c = 0; c < Copies; c++) {
                                    g.DrawImage(image, new Rectangle(margin + c * (w + sizes[i].Pad), margin / 2 + i * rowHeight + 8 + pass * 2, w, h),
                                        src.X, src.Y, src.Width, src.Height, GraphicsUnit.Pixel, attributes);
                                }
                            }
                        }
                    }
                }
                var found = Recognize(sheet).OrderBy(l => l.X).ToList();
                for (int i = 0; i < rows.Count; i++) {
                    string all = string.Concat(found.Where(l => (int)((l.CenterY - margin / 2) / rowHeight) == i).Select(l => l.Text));
                    string agreed = WeChatSearchLogic.AgreedCopy(all, Copies);
                    if (agreed.Length > 0) rows[i].Line.Text = agreed;
                }
            }
        }

        private static Rectangle ToPixels(Bitmap image, RectangleF region) {
            var r = new Rectangle((int)(region.X * image.Width), (int)(region.Y * image.Height),
                Math.Max(1, (int)(region.Width * image.Width)), Math.Max(1, (int)(region.Height * image.Height)));
            r.Intersect(new Rectangle(0, 0, image.Width, image.Height));
            return r;
        }

        /// <summary>Grey value `from` becomes `lo` and `to` becomes `hi`; from may be larger than to.</summary>
        private static ColorMatrix ContrastMatrix(int from, int to, int lo, int hi, float alpha) {
            float k = (hi - lo) / (float)(to == from ? 1 : to - from);
            float b = (lo - from * k) / 255f;
            float r = 0.299f * k, g = 0.587f * k, u = 0.114f * k;
            return new ColorMatrix(new[] {
                new[] { r, r, r, 0, 0 },
                new[] { g, g, g, 0, 0 },
                new[] { u, u, u, 0, 0 },
                new[] { 0f, 0, 0, alpha, 0 },
                new[] { b, b, b, 0, 1 }
            });
        }

        private struct FoundRow {
            internal Rectangle Box;
            internal int Dark, Light;
            internal bool Inverted;
        }

        /// <summary>
        /// Text rows are groups of strong edges with small horizontal gaps. Pictures are too tall, rules and
        /// highlight borders too flat, so both drop out.
        /// </summary>
        private static List<FoundRow> FindRows(Bitmap image, Rectangle area, double dpiScale) {
            int w = area.Width, h = area.Height;
            byte[] grey = Grey(image, area);
            var label = new int[w * h];
            var parent = new List<int> { 0 };
            int maxGap = (int)Math.Round(6 * dpiScale);
            for (int y = 0; y < h - 1; y++) {
                int lastEdge = -1;
                for (int x = 0; x < w - 1; x++) {
                    int p = y * w + x;
                    if (Math.Abs(grey[p] - grey[p + 1]) < EdgeContrast && Math.Abs(grey[p] - grey[p + w]) < EdgeContrast) continue;
                    int start = lastEdge >= 0 && x - lastEdge <= maxGap ? lastEdge + 1 : x;
                    int id = start != x || lastEdge == x - 1 ? label[y * w + lastEdge] : 0;
                    for (int q = start; q <= x; q++) {
                        int above = y > 0 ? label[(y - 1) * w + q] : 0;
                        if (above != 0) id = id == 0 ? Root(parent, above) : Join(parent, id, above);
                    }
                    if (id == 0) {
                        id = parent.Count;
                        parent.Add(id);
                    }
                    for (int q = start; q <= x; q++) label[y * w + q] = id;
                    lastEdge = x;
                }
            }
            var boxes = new Dictionary<int, int[]>();
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    if (label[y * w + x] == 0) continue;
                    int id = Root(parent, label[y * w + x]);
                    int[] b;
                    if (!boxes.TryGetValue(id, out b)) boxes[id] = b = new[] { x, y, x, y };
                    b[0] = Math.Min(b[0], x);
                    b[1] = Math.Min(b[1], y);
                    b[2] = Math.Max(b[2], x);
                    b[3] = Math.Max(b[3], y);
                }
            }
            return boxes.Values
                .Where(b => b[3] - b[1] >= 6 * dpiScale && b[3] - b[1] <= 22 * dpiScale && b[2] - b[0] >= 10 * dpiScale)
                .OrderBy(b => b[1]).Select(b => Measure(grey, w, area, b)).ToList();
        }

        private static FoundRow Measure(byte[] grey, int w, Rectangle area, int[] b) {
            var histogram = new int[256];
            for (int y = b[1]; y <= b[3]; y++) {
                for (int x = b[0]; x <= b[2]; x++) histogram[grey[y * w + x]]++;
            }
            int dark = Array.FindIndex(histogram, n => n > 0), light = Array.FindLastIndex(histogram, n => n > 0);
            int paper = Array.IndexOf(histogram, histogram.Max());
            return new FoundRow {
                Box = new Rectangle(area.X + b[0], area.Y + b[1], b[2] - b[0] + 1, b[3] - b[1] + 1),
                Dark = paper - dark >= light - paper ? dark : paper,
                Light = paper - dark >= light - paper ? paper : light,
                Inverted = paper - dark < light - paper
            };
        }

        private static int Root(List<int> parent, int id) {
            while (parent[id] != id) id = parent[id] = parent[parent[id]];
            return id;
        }

        private static int Join(List<int> parent, int a, int b) {
            a = Root(parent, a);
            b = Root(parent, b);
            parent[Math.Max(a, b)] = Math.Min(a, b);
            return Math.Min(a, b);
        }

        private static byte[] Grey(Bitmap image, Rectangle area) {
            int stride;
            byte[] raw = Pixels(image, area, out stride);
            var grey = new byte[area.Width * area.Height];
            for (int y = 0; y < area.Height; y++) {
                for (int x = 0; x < area.Width; x++) {
                    int p = y * stride + x * 4;
                    grey[y * area.Width + x] = (byte)((raw[p] * 29 + raw[p + 1] * 150 + raw[p + 2] * 77) >> 8);
                }
            }
            return grey;
        }

        internal static byte[] Pixels(Bitmap bmp, Rectangle area, out int stride) {
            var data = bmp.LockBits(area, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            try {
                stride = area.Width * 4;
                var pixels = new byte[stride * area.Height];
                for (int y = 0; y < area.Height; y++) Marshal.Copy(data.Scan0 + y * data.Stride, pixels, y * stride, stride);
                return pixels;
            } finally {
                bmp.UnlockBits(data);
            }
        }

        private static List<ScreenLine> Recognize(Bitmap bmp) {
            int stride;
            byte[] pixels = Pixels(bmp, new Rectangle(0, 0, bmp.Width, bmp.Height), out stride);
            using (var writer = new DataWriter()) {
                writer.WriteBytes(pixels);
                using (var soft = SoftwareBitmap.CreateCopyFromBuffer(writer.DetachBuffer(), BitmapPixelFormat.Bgra8,
                    bmp.Width, bmp.Height, BitmapAlphaMode.Ignore)) {
                    var op = Engine().RecognizeAsync(soft);
                    var clock = System.Diagnostics.Stopwatch.StartNew();
                    while (op.Status == AsyncStatus.Started) {
                        if (clock.ElapsedMilliseconds > OcrTimeoutMs) {
                            op.Cancel();
                            throw new SwitchStopException("ocr_timeout", "识别微信窗口超时，已停止");
                        }
                        Thread.Sleep(1);
                    }
                    if (op.Status != AsyncStatus.Completed) throw new SwitchStopException("ocr_failed", "识别微信窗口失败，已停止");
                    var result = op.GetResults();
                    var lines = result.Lines.Where(l => l.Words.Count > 0).Select(ToLine).ToList();
                    if (result.TextAngle.HasValue) {
                        foreach (var line in lines) TurnBack(line, result.TextAngle.Value, bmp.Width / 2.0, bmp.Height / 2.0);
                    }
                    return lines;
                }
            }
        }

        /// <summary>
        /// OCR may take a picture for slightly rotated and then reports places in the straightened one. On a
        /// wide window half a degree moved the send button by 26 pixels, so the places are rotated back.
        /// </summary>
        internal static void TurnBack(ScreenLine line, double degrees, double centerX, double centerY) {
            double a = degrees * Math.PI / 180, x = line.CenterX - centerX, y = line.CenterY - centerY;
            line.X = centerX + x * Math.Cos(a) - y * Math.Sin(a) - line.W / 2;
            line.Y = centerY + x * Math.Sin(a) + y * Math.Cos(a) - line.H / 2;
        }

        private static ScreenLine ToLine(OcrLine line) {
            double left = double.MaxValue, top = double.MaxValue, right = 0, bottom = 0;
            var text = new StringBuilder();
            foreach (var word in line.Words) {
                var r = word.BoundingRect;
                left = Math.Min(left, r.X);
                top = Math.Min(top, r.Y);
                right = Math.Max(right, r.X + r.Width);
                bottom = Math.Max(bottom, r.Y + r.Height);
                text.Append(word.Text);
            }
            return new ScreenLine { Text = text.ToString(), X = left, Y = top, W = right - left, H = bottom - top };
        }

        private static OcrEngine Engine() {
            if (_engine == null) {
                var chinese = new Language("zh-Hans-CN");
                if (OcrEngine.IsLanguageSupported(chinese)) _engine = OcrEngine.TryCreateFromLanguage(chinese);
            }
            if (_engine == null) {
                throw new SwitchStopException("ocr_missing", "系统缺少中文文字识别组件，请在 Windows 语言设置中安装");
            }
            return _engine;
        }
    }
}
