using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

namespace OrcaVoiceIconGen {
    /// <summary>
    /// Generates a minimalist multi-resolution Windows .ico (16/24/32/48/64/128/256 px)
    /// for OrcaVoice using pure System.Drawing vector primitives (zero external assets).
    /// </summary>
    internal static class Program {
        private static readonly int[] Sizes = { 16, 24, 32, 48, 64, 128, 256 };

        public static int Main(string[] args) {
            string outPath = (args != null && args.Length > 0 && !string.IsNullOrWhiteSpace(args[0]))
                ? args[0]
                : Path.Combine("build", "app-icon-xiaoka.ico");

            string dir = Path.GetDirectoryName(Path.GetFullPath(outPath));
            if (!string.IsNullOrEmpty(dir) && !Directory.Exists(dir)) {
                Directory.CreateDirectory(dir);
            }

            var pngFrames = new List<byte[]>();
            foreach (int sz in Sizes) {
                pngFrames.Add(RenderPngFrame(sz));
            }

            WriteMultiSizeIco(outPath, Sizes, pngFrames);
            Console.WriteLine("Generated icon: " + outPath + " (" + new FileInfo(outPath).Length + " bytes)");
            return 0;
        }

        private static byte[] RenderPngFrame(int size) {
            using (var bmp = new Bitmap(size, size, PixelFormat.Format32bppArgb))
            using (var g = Graphics.FromImage(bmp)) {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.Clear(Color.Transparent);

                float pad = size * 0.06f;
                float rectSize = size - pad * 2f;
                float radius = rectSize * 0.24f;

                using (var bgPath = CreateRoundedRect(pad, pad, rectSize, rectSize, radius))
                using (var bgBrush = new LinearGradientBrush(
                    new PointF(pad, pad),
                    new PointF(pad + rectSize, pad + rectSize),
                    Color.FromArgb(255, 16, 132, 255),
                    Color.FromArgb(255, 0, 88, 214))) {
                    g.FillPath(bgBrush, bgPath);

                    // Subtle top highlight sheen
                    using (var sheenPen = new Pen(Color.FromArgb(72, 255, 255, 255), Math.Max(1f, size * 0.02f))) {
                        g.DrawPath(sheenPen, bgPath);
                    }
                }

                // Minimalist 5-bar voice waveform centered inside squircle
                float[] heights = { 0.24f, 0.44f, 0.62f, 0.44f, 0.24f };
                float barW = Math.Max(1.6f, rectSize * 0.085f);
                float gap = rectSize * 0.075f;
                float totalW = heights.Length * barW + (heights.Length - 1) * gap;
                float startX = (size - totalW) * 0.5f;
                float centerY = size * 0.5f;

                using (var barBrush = new SolidBrush(Color.FromArgb(250, 255, 255, 255))) {
                    for (int i = 0; i < heights.Length; i++) {
                        float h = Math.Max(barW, rectSize * heights[i]);
                        float x = startX + i * (barW + gap);
                        float y = centerY - h * 0.5f;
                        using (var barPath = CreateRoundedRect(x, y, barW, h, barW * 0.5f)) {
                            g.FillPath(barBrush, barPath);
                        }
                    }
                }

                using (var ms = new MemoryStream()) {
                    bmp.Save(ms, ImageFormat.Png);
                    return ms.ToArray();
                }
            }
        }

        private static GraphicsPath CreateRoundedRect(float x, float y, float w, float h, float r) {
            float d = Math.Min(r * 2f, Math.Min(w, h));
            var path = new GraphicsPath();
            path.AddArc(x, y, d, d, 180, 90);
            path.AddArc(x + w - d, y, d, d, 270, 90);
            path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
            path.AddArc(x, y + h - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        private static void WriteMultiSizeIco(string outPath, int[] sizes, List<byte[]> pngFrames) {
            using (var fs = new FileStream(outPath, FileMode.Create, FileAccess.Write))
            using (var bw = new BinaryWriter(fs)) {
                // ICONDIR header
                bw.Write((ushort)0); // Reserved
                bw.Write((ushort)1); // Type = ICO
                bw.Write((ushort)sizes.Length);

                int offset = 6 + 16 * sizes.Length;
                for (int i = 0; i < sizes.Length; i++) {
                    byte dim = (sizes[i] >= 256) ? (byte)0 : (byte)sizes[i];
                    bw.Write(dim);              // Width
                    bw.Write(dim);              // Height
                    bw.Write((byte)0);          // Color count
                    bw.Write((byte)0);          // Reserved
                    bw.Write((ushort)1);        // Color planes
                    bw.Write((ushort)32);       // Bits per pixel
                    bw.Write((uint)pngFrames[i].Length);
                    bw.Write((uint)offset);
                    offset += pngFrames[i].Length;
                }

                for (int i = 0; i < pngFrames.Count; i++) {
                    bw.Write(pngFrames[i]);
                }
            }
        }
    }
}
