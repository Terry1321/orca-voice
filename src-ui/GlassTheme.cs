using System;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shell;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    internal static class GlassTheme {
        internal static readonly FontFamily UiFont = new FontFamily("PingFang SC, Segoe UI Variable Text, Microsoft YaHei UI");

        internal static readonly SolidColorBrush BgBubble = Freeze(Color.FromArgb(0xD4, 0xFA, 0xFB, 0xFE));
        internal static readonly SolidColorBrush BgCard = Freeze(Color.FromArgb(0xE6, 0xFF, 0xFF, 0xFF));
        internal static readonly SolidColorBrush BgRowHover = Freeze(Color.FromArgb(0xE6, 0xEC, 0xF4, 0xFF));
        internal static readonly SolidColorBrush BgBadgeBlue = Freeze(Color.FromArgb(0x1E, 0x00, 0x71, 0xE3));
        internal static readonly SolidColorBrush BgWarn = Freeze(Color.FromArgb(0xEC, 0xFF, 0xF5, 0xE8));
        internal static readonly SolidColorBrush BgRed = Freeze(Color.FromArgb(0x1E, 0xD7, 0x26, 0x38));

        internal static readonly SolidColorBrush BorderHairline = Freeze(Color.FromArgb(0x1E, 0x00, 0x00, 0x00));
        internal static readonly SolidColorBrush BorderButton = Freeze(Color.FromArgb(0x26, 0x00, 0x00, 0x00));
        internal static readonly SolidColorBrush BorderWarn = Freeze(Color.FromArgb(0x70, 0xC6, 0x62, 0x00));
        internal static readonly SolidColorBrush BorderRed = Freeze(Color.FromArgb(0x66, 0xD7, 0x26, 0x38));

        internal static readonly SolidColorBrush TextPrimary = Freeze(Color.FromRgb(0x1B, 0x1C, 0x20));
        internal static readonly SolidColorBrush TextSecondary = Freeze(Color.FromRgb(0x52, 0x56, 0x62));
        internal static readonly SolidColorBrush TextTertiary = Freeze(Color.FromRgb(0x82, 0x86, 0x92));
        internal static readonly SolidColorBrush TextWhite = Freeze(Colors.White);

        internal static readonly SolidColorBrush Blue = Freeze(Color.FromRgb(0x00, 0x71, 0xE3));
        internal static readonly SolidColorBrush BlueHover = Freeze(Color.FromRgb(0x00, 0x79, 0xF0));
        internal static readonly SolidColorBrush BluePressed = Freeze(Color.FromRgb(0x00, 0x63, 0xC8));
        internal static readonly SolidColorBrush SecondaryHover = Freeze(Color.FromArgb(0xDC, 0xEE, 0xF0, 0xF7));
        internal static readonly SolidColorBrush SecondaryPressed = Freeze(Color.FromArgb(0xEC, 0xE0, 0xE4, 0xEF));

        internal static readonly SolidColorBrush AccentAmber = Freeze(Color.FromRgb(0xB8, 0x53, 0x00));
        internal static readonly SolidColorBrush AccentAmberHover = Freeze(Color.FromRgb(0xCA, 0x5C, 0x00));
        internal static readonly SolidColorBrush AccentAmberPressed = Freeze(Color.FromRgb(0x9E, 0x46, 0x00));
        internal static readonly SolidColorBrush AccentGreen = Freeze(Color.FromRgb(0x1A, 0x7A, 0x39));
        internal static readonly SolidColorBrush AccentRed = Freeze(Color.FromRgb(0xC6, 0x28, 0x28));

        internal static readonly LinearGradientBrush WaveGradient = FreezeGradient(
            Color.FromRgb(0x00, 0x71, 0xE3),
            Color.FromRgb(0x36, 0xA2, 0xFF),
            Color.FromRgb(0x5E, 0x5C, 0xE6),
            true);

        [StructLayout(LayoutKind.Sequential)]
        private struct MARGINS { public int Left, Right, Top, Bottom; }

        [StructLayout(LayoutKind.Sequential)]
        private struct ACCENT_POLICY {
            public int AccentState;
            public int AccentFlags;
            public uint GradientColor;
            public int AnimationId;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct WINDOWCOMPOSITIONATTRIBDATA {
            public int Attribute;
            public IntPtr Data;
            public int SizeOfData;
        }

        internal const int GWL_STYLE = -16;
        internal const int GWL_EXSTYLE = -20;
        internal const int WS_SYSMENU = 0x00080000;
        internal const int WS_EX_TOOLWINDOW = 0x00000080;
        internal const int WS_EX_TOPMOST = 0x00000008;
        internal const int WS_EX_NOACTIVATE = 0x08000000;

        [DllImport("user32.dll")]
        internal static extern bool SetProcessDpiAwarenessContext(IntPtr value);

        [DllImport("user32.dll")]
        internal static extern int GetWindowLong(IntPtr hWnd, int nIndex);

        [DllImport("user32.dll")]
        internal static extern int SetWindowLong(IntPtr hWnd, int nIndex, int dwNewLong);

        [DllImport("user32.dll")]
        internal static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hWnd, int attr, ref int value, int size);

        [DllImport("dwmapi.dll")]
        private static extern int DwmExtendFrameIntoClientArea(IntPtr hWnd, ref MARGINS pMarInset);

        [DllImport("user32.dll")]
        private static extern int SetWindowCompositionAttribute(IntPtr hWnd, ref WINDOWCOMPOSITIONATTRIBDATA data);

        internal static void EnablePerMonitorV2Dpi() {
            try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch (Exception ex) { UiLogger.Warn("DPI", ex.Message); }
        }

        private static SolidColorBrush Freeze(Color c) {
            var b = new SolidColorBrush(c);
            b.Freeze();
            return b;
        }

        private static LinearGradientBrush FreezeGradient(Color c1, Color c2, Color c3, bool vertical) {
            var g = new LinearGradientBrush {
                StartPoint = new Point(0, 0),
                EndPoint = vertical ? new Point(0, 1) : new Point(1, 0)
            };
            g.GradientStops.Add(new GradientStop(c1, 0.0));
            g.GradientStops.Add(new GradientStop(c2, 0.55));
            g.GradientStops.Add(new GradientStop(c3, 1.0));
            g.Freeze();
            return g;
        }

        internal static void ConfigureGlassWindow(Window window) {
            window.WindowStyle = WindowStyle.SingleBorderWindow;
            window.ResizeMode = ResizeMode.NoResize;
            window.ShowActivated = false;
            window.ShowInTaskbar = false;
            window.Topmost = true;
            window.Background = Brushes.Transparent;
            window.FontFamily = UiFont;
            window.Foreground = TextPrimary;
            window.UseLayoutRounding = true;
            window.SnapsToDevicePixels = true;
            TextOptions.SetTextFormattingMode(window, TextFormattingMode.Ideal);
            TextOptions.SetTextRenderingMode(window, TextRenderingMode.ClearType);

            var noFocusBtn = new Style(typeof(Button));
            noFocusBtn.Setters.Add(new Setter(FrameworkElement.FocusVisualStyleProperty, null));
            window.Resources[typeof(Button)] = noFocusBtn;

            var noFocusTb = new Style(typeof(TextBox));
            noFocusTb.Setters.Add(new Setter(FrameworkElement.FocusVisualStyleProperty, null));
            window.Resources[typeof(TextBox)] = noFocusTb;

            var chrome = new WindowChrome {
                CaptionHeight = 0,
                CornerRadius = new CornerRadius(0),
                GlassFrameThickness = new Thickness(-1),
                ResizeBorderThickness = new Thickness(0),
                UseAeroCaptionButtons = false
            };
            WindowChrome.SetWindowChrome(window, chrome);
        }

        internal static void SetNoActivateStyle(IntPtr hwnd, bool noActivate) {
            if (hwnd == IntPtr.Zero) return;
            try {
                int ex = GetWindowLong(hwnd, GWL_EXSTYLE);
                int newEx = noActivate ? (ex | WS_EX_NOACTIVATE) : (ex & ~WS_EX_NOACTIVATE);
                if (newEx != ex) {
                    SetWindowLong(hwnd, GWL_EXSTYLE, newEx);
                }
                SetWindowPos(hwnd, IntPtr.Zero, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020);
            } catch (Exception ex) {
                UiLogger.Warn("GlassTheme", "SetNoActivateStyle error: " + ex.Message);
            }
        }

        internal static bool IsNoActivateStyleSet(IntPtr hwnd) {
            if (hwnd == IntPtr.Zero) return false;
            try {
                int ex = GetWindowLong(hwnd, GWL_EXSTYLE);
                return (ex & WS_EX_NOACTIVATE) != 0;
            } catch {
                return false;
            }
        }

        /// <summary>
        /// Multi-monitor work area in WPF DIPs for the screen hosting `refHwnd` (P1 multi-monitor fix).
        /// </summary>
        internal static Rect GetMonitorWorkAreaDip(Window window, IntPtr refHwnd) {
            try {
                IntPtr target = refHwnd != IntPtr.Zero ? refHwnd : new WindowInteropHelper(window).Handle;
                Forms.Screen screen = (target != IntPtr.Zero)
                    ? Forms.Screen.FromHandle(target)
                    : Forms.Screen.PrimaryScreen;
                var waPx = screen.WorkingArea;
                double scaleX = 1.0, scaleY = 1.0;
                var src = PresentationSource.FromVisual(window);
                if (src != null && src.CompositionTarget != null) {
                    scaleX = src.CompositionTarget.TransformToDevice.M11;
                    scaleY = src.CompositionTarget.TransformToDevice.M22;
                }
                if (scaleX <= 0.1) scaleX = 1.0;
                if (scaleY <= 0.1) scaleY = 1.0;
                return new Rect(waPx.Left / scaleX, waPx.Top / scaleY, waPx.Width / scaleX, waPx.Height / scaleY);
            } catch {
                return SystemParameters.WorkArea;
            }
        }

        /// <summary>
        /// Applies Win11 Acrylic + rounded corners.
        /// Set `isOverlayToolWindow = false` for SettingsWindow so it is NEVER forced into
        /// WS_EX_TOOLWINDOW | WS_EX_TOPMOST (fixes P2 SettingsWindow style pollution).
        /// </summary>
        internal static void ApplyFrostedGlass(IntPtr hwnd, bool isOverlayToolWindow = true) {
            if (hwnd == IntPtr.Zero) return;
            try {
                int style = GetWindowLong(hwnd, GWL_STYLE);
                int cleaned = style & ~WS_SYSMENU;
                if (cleaned != style) SetWindowLong(hwnd, GWL_STYLE, cleaned);

                if (isOverlayToolWindow) {
                    int ex = GetWindowLong(hwnd, GWL_EXSTYLE);
                    int newEx = (ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
                    if (newEx != ex) SetWindowLong(hwnd, GWL_EXSTYLE, newEx);

                    SetWindowPos(hwnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010 | 0x0020);
                } else {
                    int ex = GetWindowLong(hwnd, GWL_EXSTYLE);
                    int cleanedEx = ex & ~WS_EX_TOOLWINDOW;
                    if (cleanedEx != ex) SetWindowLong(hwnd, GWL_EXSTYLE, cleanedEx);
                    SetWindowPos(hwnd, IntPtr.Zero, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020);
                }

                int darkMode = 0;
                DwmSetWindowAttribute(hwnd, 20, ref darkMode, sizeof(int));

                int cornerPref = 2; // DWMWCP_ROUND
                DwmSetWindowAttribute(hwnd, 33, ref cornerPref, sizeof(int));

                var margins = new MARGINS { Left = -1, Right = -1, Top = -1, Bottom = -1 };
                DwmExtendFrameIntoClientArea(hwnd, ref margins);

                int backdrop = 3; // DWMSBT_TRANSIENTWINDOW (Win11 Acrylic)
                int hr = DwmSetWindowAttribute(hwnd, 38, ref backdrop, sizeof(int));
                if (hr == 0) return;

                var accent = new ACCENT_POLICY {
                    AccentState = 4,
                    AccentFlags = 2,
                    GradientColor = 0xCCFAFBFEu,
                    AnimationId = 0
                };
                int size = Marshal.SizeOf(typeof(ACCENT_POLICY));
                IntPtr ptr = Marshal.AllocHGlobal(size);
                try {
                    Marshal.StructureToPtr(accent, ptr, false);
                    var data = new WINDOWCOMPOSITIONATTRIBDATA { Attribute = 19, Data = ptr, SizeOfData = size };
                    SetWindowCompositionAttribute(hwnd, ref data);
                } finally {
                    Marshal.FreeHGlobal(ptr);
                }
            } catch (Exception ex) {
                UiLogger.Warn("GlassTheme", "ApplyFrostedGlass error: " + ex.Message);
            }
        }

        internal static Button CreatePrimaryPill(string text, double height = 28, double fontSize = 12.5, double minWidth = 54) {
            return CreatePill(text, Blue, BlueHover, BluePressed, TextWhite, null, height, fontSize, minWidth, FontWeights.Medium);
        }

        internal static Button CreateAmberPill(string text, double height = 28, double fontSize = 12.5, double minWidth = 76) {
            return CreatePill(text, AccentAmber, AccentAmberHover, AccentAmberPressed, TextWhite, null, height, fontSize, minWidth, FontWeights.Medium);
        }

        internal static Button CreateSecondaryPill(string text, double height = 28, double fontSize = 12.5, double minWidth = 50) {
            return CreatePill(text, BgCard, SecondaryHover, SecondaryPressed, TextSecondary, BorderButton, height, fontSize, minWidth, FontWeights.Normal);
        }

        private static Button CreatePill(
            string text, Brush normalBg, Brush hoverBg, Brush pressedBg,
            Brush fg, Brush borderBrush,
            double height, double fontSize, double minWidth, FontWeight weight) {
            var btn = new Button {
                Content = text,
                Height = height,
                MinWidth = minWidth,
                Padding = new Thickness(11, 0, 11, 0),
                FontFamily = UiFont,
                FontSize = fontSize,
                FontWeight = weight,
                Foreground = fg,
                Background = normalBg,
                BorderBrush = borderBrush ?? Brushes.Transparent,
                BorderThickness = borderBrush != null ? new Thickness(1) : new Thickness(0),
                Cursor = System.Windows.Input.Cursors.Hand,
                Focusable = false,
                FocusVisualStyle = null
            };

            var template = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "bd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(height / 2.0));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderBrushProperty, new System.Windows.Data.Binding("BorderBrush") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderThicknessProperty, new System.Windows.Data.Binding("BorderThickness") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });

            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            template.VisualTree = bd;

            var tHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            tHover.Setters.Add(new Setter(Border.BackgroundProperty, hoverBg, "bd"));
            template.Triggers.Add(tHover);

            var tPress = new Trigger { Property = System.Windows.Controls.Primitives.ButtonBase.IsPressedProperty, Value = true };
            tPress.Setters.Add(new Setter(Border.BackgroundProperty, pressedBg, "bd"));
            template.Triggers.Add(tPress);

            btn.Template = template;
            return btn;
        }
    }
}
