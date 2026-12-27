using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    internal sealed class VoiceCaptionBar {
        public Border Root;
        public Border[] Bars = new Border[7];
        public TextBlock CaptionText;
        public Border ReceiptBadge;
        public TextBlock ReceiptText;
        public string DefaultHint;
        public bool HasLiveContent;
    }

    internal static class BubbleUiHelpers {
        internal static VoiceCaptionBar BuildVoiceCaptionBar(string defaultHint) {
            var bar = new VoiceCaptionBar { DefaultHint = defaultHint, HasLiveContent = false };
            var root = new Border {
                Background = new SolidColorBrush(Color.FromArgb(0xB8, 0xF4, 0xF7, 0xFC)),
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(9, 5, 9, 5),
                Margin = new Thickness(0, 8, 0, 0)
            };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var waveHost = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Height = 16,
                Margin = new Thickness(0, 0, 8, 0)
            };
            for (int i = 0; i < 7; i++) {
                var b = new Border {
                    Width = 2.5,
                    Height = 4,
                    CornerRadius = new CornerRadius(1.25),
                    Background = GlassTheme.WaveGradient,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(i == 0 ? 0 : 2.0, 0, 0, 0)
                };
                bar.Bars[i] = b;
                waveHost.Children.Add(b);
            }
            Grid.SetColumn(waveHost, 0);
            g.Children.Add(waveHost);

            bar.CaptionText = new TextBlock {
                Text = defaultHint,
                FontSize = 11.5,
                FontWeight = FontWeights.Normal,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            Grid.SetColumn(bar.CaptionText, 1);
            g.Children.Add(bar.CaptionText);

            bar.ReceiptBadge = new Border {
                Background = new SolidColorBrush(Color.FromArgb(0x22, 0x1A, 0x7A, 0x39)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x50, 0x1A, 0x7A, 0x39)),
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(7, 1.5, 7, 1.5),
                Margin = new Thickness(8, 0, 0, 0),
                VerticalAlignment = VerticalAlignment.Center,
                Visibility = Visibility.Collapsed
            };
            bar.ReceiptText = new TextBlock {
                Text = "",
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.AccentGreen
            };
            bar.ReceiptBadge.Child = bar.ReceiptText;
            Grid.SetColumn(bar.ReceiptBadge, 2);
            g.Children.Add(bar.ReceiptBadge);

            root.Child = g;
            bar.Root = root;
            return bar;
        }

        internal static void SetCaptionBarDefault(VoiceCaptionBar bar, string hint) {
            if (bar == null) return;
            bar.DefaultHint = hint;
            if (!bar.HasLiveContent) {
                bar.CaptionText.Text = hint;
                bar.CaptionText.Foreground = GlassTheme.TextTertiary;
                bar.CaptionText.FontWeight = FontWeights.Normal;
                bar.ReceiptBadge.Visibility = Visibility.Collapsed;
            }
        }

        internal static Button BuildPaletteZeroRow(Action onClick) {
            var btn = new Button {
                Height = 40,
                Margin = new Thickness(0, 0, 0, 2),
                Padding = new Thickness(12, 0, 12, 0),
                Background = new SolidColorBrush(Color.FromArgb(0x18, 0x00, 0x71, 0xE3)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x66, 0x00, 0x71, 0xE3)),
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand,
                Focusable = false,
                FocusVisualStyle = null,
                HorizontalContentAlignment = HorizontalAlignment.Stretch
            };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var n = new TextBlock {
                Text = "0",
                FontSize = 13,
                FontWeight = FontWeights.Bold,
                Foreground = GlassTheme.Blue,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(n, 0);
            g.Children.Add(n);

            var t = new TextBlock {
                Text = "有没有什么需要我的",
                FontSize = 13.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(t, 1);
            g.Children.Add(t);

            var sub = new TextBlock {
                Text = "查看全端待处理任务",
                FontSize = 11.5,
                Foreground = GlassTheme.Blue,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(sub, 2);
            g.Children.Add(sub);

            btn.Content = g;
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "p0bd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(9));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderBrushProperty, new System.Windows.Data.Binding("BorderBrush") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderThicknessProperty, new System.Windows.Data.Binding("BorderThickness") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;
            var tHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            tHover.Setters.Add(new Setter(Border.BackgroundProperty, new SolidColorBrush(Color.FromArgb(0x28, 0x00, 0x71, 0xE3)), "p0bd"));
            tpl.Triggers.Add(tHover);
            btn.Template = tpl;
            btn.Click += (s, e) => { if (onClick != null) onClick(); };
            return btn;
        }

        internal static Button BuildChoiceRow(int index, string name, string sub, bool highRisk, Action<int> onSelect) {
            var btn = new Button {
                Height = 34,
                Margin = new Thickness(0, 2, 0, 2),
                Padding = new Thickness(10, 0, 10, 0),
                Background = highRisk ? GlassTheme.BgWarn : GlassTheme.BgCard,
                BorderBrush = highRisk ? GlassTheme.BorderWarn : GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand,
                Focusable = false,
                FocusVisualStyle = null,
                HorizontalContentAlignment = HorizontalAlignment.Stretch
            };

            var rowGrid = new Grid();
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var numText = new TextBlock {
                Text = index.ToString(),
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = highRisk ? GlassTheme.AccentAmber : GlassTheme.Blue,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(numText, 0);
            rowGrid.Children.Add(numText);

            var nameText = new TextBlock {
                Text = name,
                FontSize = 13,
                FontWeight = FontWeights.Medium,
                Foreground = highRisk ? GlassTheme.AccentAmber : GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(nameText, 1);
            rowGrid.Children.Add(nameText);

            var subText = new TextBlock {
                Text = highRisk ? (sub + " · 生产环境") : sub,
                FontSize = 11,
                Foreground = highRisk ? GlassTheme.AccentAmber : GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(subText, 2);
            rowGrid.Children.Add(subText);

            btn.Content = rowGrid;

            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "rowbd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(8));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderBrushProperty, new System.Windows.Data.Binding("BorderBrush") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderThicknessProperty, new System.Windows.Data.Binding("BorderThickness") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;

            var tHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            tHover.Setters.Add(new Setter(Border.BackgroundProperty, GlassTheme.BgRowHover, "rowbd"));
            tpl.Triggers.Add(tHover);
            btn.Template = tpl;

            int capturedIdx = index;
            btn.Click += (s, e) => { if (onSelect != null) onSelect(capturedIdx); };
            return btn;
        }

        /// <summary>
        /// v6.1 Stage-1 CommandPalette bot row:
        /// - Left primary button selects bot for dictation (zero nested buttons).
        /// - Right minimal icon-free text capsule "打开" opens that bot's Home Chat window directly.
        /// </summary>
        internal static Grid BuildPaletteBotRow(
            int index,
            string name,
            string sub,
            bool highRisk,
            Action<int> onSelect,
            Action<int> onOpen,
            out Button primaryBtn,
            out Button openBtn) {
            var container = new Grid();
            container.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            container.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            primaryBtn = BuildChoiceRow(index, name, sub, highRisk, onSelect);
            Grid.SetColumn(primaryBtn, 0);
            container.Children.Add(primaryBtn);

            openBtn = new Button {
                Content = "打开",
                Height = 34,
                MinWidth = 46,
                Margin = new Thickness(5, 2, 0, 2),
                Padding = new Thickness(10, 0, 10, 0),
                FontFamily = GlassTheme.UiFont,
                FontSize = 11.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.Blue,
                Background = new SolidColorBrush(Color.FromArgb(0x16, 0x00, 0x71, 0xE3)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x40, 0x00, 0x71, 0xE3)),
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand,
                Focusable = false,
                FocusVisualStyle = null,
                VerticalContentAlignment = VerticalAlignment.Center,
                HorizontalContentAlignment = HorizontalAlignment.Center
            };
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "openbd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(8));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderBrushProperty, new System.Windows.Data.Binding("BorderBrush") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderThicknessProperty, new System.Windows.Data.Binding("BorderThickness") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;
            var tHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            tHover.Setters.Add(new Setter(Border.BackgroundProperty, new SolidColorBrush(Color.FromArgb(0x2C, 0x00, 0x71, 0xE3)), "openbd"));
            tpl.Triggers.Add(tHover);
            openBtn.Template = tpl;

            int capturedIdx = index;
            openBtn.Click += (s, e) => { if (onOpen != null) onOpen(capturedIdx); };
            Grid.SetColumn(openBtn, 1);
            container.Children.Add(openBtn);
            return container;
        }
    }
}
