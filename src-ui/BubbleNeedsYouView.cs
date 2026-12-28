using System;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.0 Modular Needs-You view partial for BubbleWindow (P1/P0-5):
    /// - Deduplicates renders by (Environment, Number, EventId) so background `BotsRefreshed`
    ///   NEVER rebuilds Markdown DOM or resets `_nyScrollViewer` scroll position (0px drift!).
    /// - Displays offline `FailedHosts` banner cleanly when remote hosts timed out.
    /// - Displays ALL `decisions[0..N]` (multi-decision cards + `多选` badge when `multi==true`).
    /// </summary>
    internal sealed partial class BubbleWindow {
        private string _lastRenderedNyKey = "";

        private void BuildNeedsYouPanels() {
            // === 6. NEEDS-YOU APPROVAL QUEUE PANEL ===
            _needsYouPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            var nyHeader = new Grid { Margin = new Thickness(0, 0, 0, 8) };
            nyHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            nyHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            nyHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var nyBotLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            _nyBotBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(9, 3, 9, 3),
                VerticalAlignment = VerticalAlignment.Center
            };
            _nyBotNameBlock = new TextBlock {
                Text = "主助理",
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _nyBotBadge.Child = _nyBotNameBlock;
            nyBotLeft.Children.Add(_nyBotBadge);

            _nyHostBlock = new TextBlock {
                Text = "本机",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(7, 0, 0, 0)
            };
            nyBotLeft.Children.Add(_nyHostBlock);
            Grid.SetColumn(nyBotLeft, 0);
            nyHeader.Children.Add(nyBotLeft);

            _nyProgressBlock = new TextBlock {
                Text = "1 / 1",
                FontSize = 11.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextSecondary,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Center
            };
            Grid.SetColumn(_nyProgressBlock, 1);
            nyHeader.Children.Add(_nyProgressBlock);

            var nyNavRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            _nyPrevBtn = GlassTheme.CreateSecondaryPill("上一个", 25, 11.5, 52);
            _nyPrevBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("needs_you_prev"); };
            _nyNextBtn = GlassTheme.CreateSecondaryPill("下一个", 25, 11.5, 52);
            _nyNextBtn.Margin = new Thickness(5, 0, 0, 0);
            _nyNextBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("needs_you_next"); };
            var nyCloseBtn = GlassTheme.CreateSecondaryPill("关闭", 25, 11.5, 44);
            nyCloseBtn.Margin = new Thickness(5, 0, 0, 0);
            nyCloseBtn.Click += (s, e) => OnCloseClicked("btn_close_needs_you");
            nyNavRow.Children.Add(_nyPrevBtn);
            nyNavRow.Children.Add(_nyNextBtn);
            nyNavRow.Children.Add(nyCloseBtn);
            Grid.SetColumn(nyNavRow, 2);
            nyHeader.Children.Add(nyNavRow);
            _needsYouPanel.Children.Add(nyHeader);

            // Offline remote hosts warning banner (P0-4)
            _nyOfflineBanner = new Border {
                Background = GlassTheme.BgWarn,
                BorderBrush = GlassTheme.BorderWarn,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 5, 10, 5),
                Margin = new Thickness(0, 0, 0, 8),
                Visibility = Visibility.Collapsed
            };
            _nyOfflineText = new TextBlock {
                Text = "",
                FontSize = 11.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.AccentAmber,
                TextWrapping = TextWrapping.Wrap
            };
            _nyOfflineBanner.Child = _nyOfflineText;
            _needsYouPanel.Children.Add(_nyOfflineBanner);

            _nyTitleBlock = new TextBlock {
                Text = "",
                FontSize = 16,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(1, 0, 1, 9)
            };
            _needsYouPanel.Children.Add(_nyTitleBlock);

            var nyContextBorder = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(16, 13, 16, 13),
                Margin = new Thickness(0, 0, 0, 10)
            };
            _nyScrollViewer = new ScrollViewer {
                MaxHeight = Math.Max(260, SystemParameters.WorkArea.Height * 0.44),
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled
            };
            var nyCtxStack = new StackPanel { Orientation = Orientation.Vertical };
            _nyMarkdownStack = new StackPanel { Orientation = Orientation.Vertical };
            nyCtxStack.Children.Add(_nyMarkdownStack);

            // Multi-decision container (renders primary + secondary decisions[1..N] with multi badge!)
            _nyDecisionsStack = new StackPanel { Orientation = Orientation.Vertical, Margin = new Thickness(0, 10, 0, 0) };
            nyCtxStack.Children.Add(_nyDecisionsStack);

            _nyScrollViewer.Content = nyCtxStack;
            nyContextBorder.Child = _nyScrollViewer;
            _needsYouPanel.Children.Add(nyContextBorder);

            _nyOptionsStack = new StackPanel { Orientation = Orientation.Vertical };
            _needsYouPanel.Children.Add(_nyOptionsStack);

            // Inline custom dictation box when user chooses "0 其他"
            _nyCustomDictationCard = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.Blue,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(10, 7, 10, 7),
                Margin = new Thickness(0, 8, 0, 0),
                Visibility = Visibility.Collapsed
            };
            var nyCustGrid = new Grid();
            nyCustGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            nyCustGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var nyCustHost = new Grid();
            _nyCustomPlaceholder = new TextBlock {
                Text = "正在聆听你的自定义回复...",
                FontSize = 13,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                IsHitTestVisible = false
            };
            _nyCustomTextBox = new TextBox {
                FontFamily = GlassTheme.UiFont,
                FontSize = 13,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                TextWrapping = TextWrapping.Wrap,
                MaxHeight = 72,
                VerticalContentAlignment = VerticalAlignment.Center,
                FocusVisualStyle = null
            };
            _nyCustomTextBox.TextChanged += OnDictationTextChanged;
            _nyCustomTextBox.PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape) {
                    e.Handled = true;
                    OnCloseClicked("esc_in_ny_custom");
                } else if (e.Key == Key.Enter && (Keyboard.Modifiers & ModifierKeys.Shift) == 0) {
                    e.Handled = true;
                    TriggerManualFinishListening();
                }
            };
            nyCustHost.Children.Add(_nyCustomPlaceholder);
            nyCustHost.Children.Add(_nyCustomTextBox);
            Grid.SetColumn(nyCustHost, 0);
            nyCustGrid.Children.Add(nyCustHost);

            var nyCustDone = GlassTheme.CreatePrimaryPill("完成", 26, 12, 48);
            nyCustDone.Margin = new Thickness(8, 0, 0, 0);
            nyCustDone.Click += (s, e) => TriggerManualFinishListening();
            Grid.SetColumn(nyCustDone, 1);
            nyCustGrid.Children.Add(nyCustDone);
            _nyCustomDictationCard.Child = nyCustGrid;
            _nyCustomBeforeBox = BuildTextBefore(out _nyCustomBefore);
            _needsYouPanel.Children.Add(_nyCustomBeforeBox);
            _needsYouPanel.Children.Add(_nyCustomDictationCard);

            _nyCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("可说「上 / 下 / 到底部 / 上一个 / 下一个 / 第一个~第六个 / 其他 / 关闭」");
            _needsYouPanel.Children.Add(_nyCaptionBar.Root);
            _contentStack.Children.Add(_needsYouPanel);

            // === 7. NEEDS-YOU CONFIRM REPLY PANEL ===
            _nyConfirmPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            var nycHead = new Grid { Margin = new Thickness(0, 0, 0, 7) };
            nycHead.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            nycHead.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            _nyConfBotBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(9, 3, 9, 3),
                VerticalAlignment = VerticalAlignment.Center
            };
            _nyConfBotName = new TextBlock {
                Text = "主助理",
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _nyConfBotBadge.Child = _nyConfBotName;
            Grid.SetColumn(_nyConfBotBadge, 0);
            nycHead.Children.Add(_nyConfBotBadge);

            _nyConfMeta = new TextBlock {
                Text = "",
                FontSize = 11.5,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Right,
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(8, 0, 0, 0)
            };
            Grid.SetColumn(_nyConfMeta, 1);
            nycHead.Children.Add(_nyConfMeta);
            _nyConfirmPanel.Children.Add(nycHead);

            _nyConfWarnBanner = new Border {
                Background = GlassTheme.BgWarn,
                BorderBrush = GlassTheme.BorderWarn,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 6, 10, 6),
                Margin = new Thickness(0, 0, 0, 7),
                Visibility = Visibility.Collapsed
            };
            _nyConfWarnText = new TextBlock {
                Text = "生产环境 · 请说「确认发送」或点击确认回复",
                FontSize = 12,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.AccentAmber,
                TextWrapping = TextWrapping.Wrap
            };
            _nyConfWarnBanner.Child = _nyConfWarnText;
            _nyConfirmPanel.Children.Add(_nyConfWarnBanner);

            _nyConfPrompt = new TextBlock {
                Text = "",
                FontSize = 12.5,
                Foreground = GlassTheme.TextSecondary,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(1, 0, 1, 6)
            };
            _nyConfirmPanel.Children.Add(_nyConfPrompt);

            var nycEditBorder = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(10, 8, 10, 8),
                Margin = new Thickness(0, 0, 0, 9)
            };
            _nyConfEditBox = new TextBox {
                FontFamily = GlassTheme.UiFont,
                FontSize = 13.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                MinHeight = 36,
                MaxHeight = 104,
                TextWrapping = TextWrapping.Wrap,
                AcceptsReturn = true,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                FocusVisualStyle = null
            };
            _nyConfEditBox.PreviewMouseLeftButtonDown += (s, e) => {
                SetNoActivateMode(false);
                _focusWasActivated = true;
                Activate();
            };
            _nyConfEditBox.TextChanged += (s, e) => ScheduleDraftSync();
            _nyConfEditBox.PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape) {
                    e.Handled = true;
                    OnCloseClicked("esc_in_ny_confirm");
                } else if (e.Key == Key.Enter && (Keyboard.Modifiers & ModifierKeys.Shift) == 0) {
                    e.Handled = true;
                    TriggerConfirmNeedsYouReply();
                }
            };
            nycEditBorder.Child = _nyConfEditBox;
            _nyConfirmPanel.Children.Add(nycEditBorder);

            var nycBtnRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            _nyConfSendBtn = GlassTheme.CreatePrimaryPill("确认发送", 28, 12.5, 72);
            _nyConfSendBtn.Click += (s, e) => TriggerConfirmNeedsYouReply();
            _nyConfSendAmberBtn = GlassTheme.CreateAmberPill("确认发送", 28, 12.5, 76);
            _nyConfSendAmberBtn.Visibility = Visibility.Collapsed;
            _nyConfSendAmberBtn.Click += (s, e) => TriggerConfirmNeedsYouReply();

            var nycMoreBtn = GlassTheme.CreateSecondaryPill("继续说", 28, 12.5, 60);
            nycMoreBtn.Margin = new Thickness(6, 0, 0, 0);
            nycMoreBtn.Click += (s, e) => ContinueDraft(_nyConfEditBox, _nyConfCaptionBar);

            var nycBackBtn = GlassTheme.CreateSecondaryPill("重选", 28, 12.5, 52);
            nycBackBtn.Margin = new Thickness(6, 0, 0, 0);
            nycBackBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("needs_you_back_to_options"); };

            var nycCloseBtn = GlassTheme.CreateSecondaryPill("关闭", 28, 12.5, 50);
            nycCloseBtn.Margin = new Thickness(6, 0, 0, 0);
            nycCloseBtn.Click += (s, e) => OnCloseClicked("btn_close_ny_confirm");

            nycBtnRow.Children.Add(_nyConfSendBtn);
            nycBtnRow.Children.Add(_nyConfSendAmberBtn);
            nycBtnRow.Children.Add(nycMoreBtn);
            nycBtnRow.Children.Add(nycBackBtn);
            nycBtnRow.Children.Add(nycCloseBtn);
            _nyConfirmPanel.Children.Add(nycBtnRow);

            _nyConfCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("请说「确认发送 / 继续说 / 重选 / 关闭」或点击");
            _nyConfirmPanel.Children.Add(_nyConfCaptionBar.Root);
            _contentStack.Children.Add(_nyConfirmPanel);
        }

        internal double NeedsYouScrollOffset {
            get { return _nyScrollViewer != null ? _nyScrollViewer.VerticalOffset : 0.0; }
        }

        internal void SetNeedsYouScrollOffset(double offset) {
            if (_nyScrollViewer != null) {
                _nyScrollViewer.ScrollToVerticalOffset(offset);
            }
        }

        internal string ExtractNeedsYouRenderedText() {
            return _nyMarkdownStack != null ? MarkdownRenderer.ExtractRenderedPlainText(_nyMarkdownStack) : "";
        }

        internal int RenderedDecisionCardCount {
            get { return _nyDecisionsStack != null ? _nyDecisionsStack.Children.Count : 0; }
        }

        private void RenderNeedsYouCard(StateDto st, bool showCustomInput) {
            var items = st.NeedsYouItems ?? new List<NeedsYouItemDto>();
            if (items.Count == 0) return;
            int idx = Math.Max(0, Math.Min(st.NeedsYouIndex, items.Count - 1));
            var item = items[idx];

            // Offline hosts banner
            if (st.FailedHosts != null && st.FailedHosts.Count > 0) {
                _nyOfflineBanner.Visibility = Visibility.Visible;
                _nyOfflineText.Text = string.Join("、", st.FailedHosts.ToArray()) + " 离线或超时，以下仅显示在线主机待办";
            } else {
                _nyOfflineBanner.Visibility = Visibility.Collapsed;
            }

            _nyBotNameBlock.Text = item.BotName;
            _nyBotBadge.Background = item.HighRisk ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
            _nyBotNameBlock.Foreground = item.HighRisk ? GlassTheme.AccentAmber : GlassTheme.Blue;
            _nyHostBlock.Text = item.HostLabel + (item.HighRisk ? " · 生产环境" : "");
            _nyHostBlock.Foreground = item.HighRisk ? GlassTheme.AccentAmber : GlassTheme.TextTertiary;
            _nyProgressBlock.Text = string.Format("{0} / {1}", idx + 1, items.Count);
            _nyPrevBtn.IsEnabled = items.Count > 1;
            _nyNextBtn.IsEnabled = items.Count > 1;
            _nyCustomDictationCard.Visibility = showCustomInput ? Visibility.Visible : Visibility.Collapsed;

            BubbleUiHelpers.SetCaptionBarDefault(_nyCaptionBar, string.IsNullOrWhiteSpace(st.StatusHint)
                ? "可说「第一个~第六个 / 其他 / 上一个 / 下一个 / 往下翻 / 关闭」"
                : st.StatusHint);

            // Deduplication key (env, number, event_id): prevents BotsRefreshed from resetting scroll bar!
            string cardKey = string.Format("{0}#{1}@{2}|{3}", item.Environment ?? "", item.Number, item.EventId ?? "", item.Title ?? "");
            if (cardKey == _lastRenderedNyKey && _nyMarkdownStack.Children.Count > 0) {
                return;
            }
            _lastRenderedNyKey = cardKey;

            _nyTitleBlock.Text = item.Title;
            MarkdownRenderer.RenderInto(_nyMarkdownStack, item.Context);

            // Render ALL decisions[0..N] cleanly inside the scrollable prompt area
            _nyDecisionsStack.Children.Clear();
            var decisions = (item.Decisions != null && item.Decisions.Count > 0)
                ? item.Decisions
                : new List<NeedsYouDecisionDto> {
                    new NeedsYouDecisionDto { Question = item.Prompt, Multi = item.Multi, Options = item.Options }
                };
            for (int d = 0; d < decisions.Count; d++) {
                var dec = decisions[d];
                var promptCard = new Border {
                    Background = new SolidColorBrush(Color.FromArgb(0x14, 0x00, 0x71, 0xE3)),
                    BorderBrush = GlassTheme.Blue,
                    BorderThickness = new Thickness(3, 0, 0, 0),
                    CornerRadius = new CornerRadius(0, 8, 8, 0),
                    Padding = new Thickness(11, 8, 11, 8),
                    Margin = new Thickness(0, d == 0 ? 0 : 8, 0, 0)
                };
                var dStack = new StackPanel { Orientation = Orientation.Vertical };
                var qHead = new StackPanel { Orientation = Orientation.Horizontal };
                string prefix = decisions.Count > 1 ? string.Format("问题 {0}：", d + 1) : "";
                qHead.Children.Add(new TextBlock {
                    Text = prefix + (dec.Question ?? ""),
                    FontSize = 13.8,
                    FontWeight = FontWeights.SemiBold,
                    Foreground = GlassTheme.TextPrimary,
                    TextWrapping = TextWrapping.Wrap,
                    LineHeight = 20
                });
                if (dec.Multi) {
                    var multiBadge = new Border {
                        Background = GlassTheme.BgBadgeBlue,
                        CornerRadius = new CornerRadius(7),
                        Padding = new Thickness(6, 1, 6, 1),
                        Margin = new Thickness(7, 1, 0, 0),
                        VerticalAlignment = VerticalAlignment.Center
                    };
                    multiBadge.Child = new TextBlock {
                        Text = "多选",
                        FontSize = 10.5,
                        FontWeight = FontWeights.SemiBold,
                        Foreground = GlassTheme.Blue
                    };
                    qHead.Children.Add(multiBadge);
                }
                dStack.Children.Add(qHead);

                // For secondary decisions (d >= 1), list their options cleanly right beneath their question
                if (d >= 1 && dec.Options != null && dec.Options.Count > 0) {
                    for (int oi = 0; oi < dec.Options.Count; oi++) {
                        var opt = dec.Options[oi];
                        dStack.Children.Add(new TextBlock {
                            Text = string.Format("  {0}. {1}{2}",
                                opt.Index,
                                opt.Label,
                                string.IsNullOrWhiteSpace(opt.Detail) ? "" : (" — " + opt.Detail)),
                            FontSize = 12.2,
                            Foreground = GlassTheme.TextSecondary,
                            TextWrapping = TextWrapping.Wrap,
                            Margin = new Thickness(0, 3, 0, 0)
                        });
                    }
                }
                promptCard.Child = dStack;
                _nyDecisionsStack.Children.Add(promptCard);
            }

            _nyScrollViewer.ScrollToHome();

            _nyOptionsStack.Children.Clear();
            _nyOptionButtons.Clear();
            if (item.Options != null) {
                foreach (var opt in item.Options) {
                    var ob = BuildNeedsYouOptionRow(opt.Index, opt.Label, opt.Detail, opt.Recommended);
                    _nyOptionButtons[opt.Index] = ob;
                    _nyOptionsStack.Children.Add(ob);
                }
            }
            var customOptBtn = BuildNeedsYouOptionRow(0, "其他（自己说 / 手动输入）", "用语音录自定义回复或直接打字", false);
            _nyOptionButtons[0] = customOptBtn;
            _nyOptionsStack.Children.Add(customOptBtn);
        }

        private Button BuildNeedsYouOptionRow(int index, string label, string detail, bool recommended) {
            var btn = new Button {
                Margin = new Thickness(0, 2.5, 0, 2.5),
                Padding = new Thickness(10, 7, 10, 7),
                Background = recommended ? new SolidColorBrush(Color.FromArgb(0x16, 0x00, 0x71, 0xE3)) : GlassTheme.BgCard,
                BorderBrush = recommended ? new SolidColorBrush(Color.FromArgb(0x55, 0x00, 0x71, 0xE3)) : GlassTheme.BorderHairline,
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

            var num = new TextBlock {
                Text = index.ToString(),
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue,
                VerticalAlignment = VerticalAlignment.Top,
                Margin = new Thickness(0, 1, 0, 0)
            };
            Grid.SetColumn(num, 0);
            rowGrid.Children.Add(num);

            var txtStack = new StackPanel { Orientation = Orientation.Vertical };
            txtStack.Children.Add(new TextBlock {
                Text = label,
                FontSize = 13,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                TextWrapping = TextWrapping.Wrap
            });
            if (!string.IsNullOrWhiteSpace(detail)) {
                txtStack.Children.Add(new TextBlock {
                    Text = detail,
                    FontSize = 11.5,
                    Foreground = GlassTheme.TextTertiary,
                    TextWrapping = TextWrapping.Wrap,
                    Margin = new Thickness(0, 2, 0, 0)
                });
            }
            Grid.SetColumn(txtStack, 1);
            rowGrid.Children.Add(txtStack);

            if (recommended) {
                var recBadge = new Border {
                    Background = GlassTheme.BgBadgeBlue,
                    CornerRadius = new CornerRadius(8),
                    Padding = new Thickness(7, 2, 7, 2),
                    VerticalAlignment = VerticalAlignment.Top,
                    Margin = new Thickness(6, 0, 0, 0)
                };
                recBadge.Child = new TextBlock {
                    Text = "推荐",
                    FontSize = 10.5,
                    FontWeight = FontWeights.SemiBold,
                    Foreground = GlassTheme.Blue
                };
                Grid.SetColumn(recBadge, 2);
                rowGrid.Children.Add(recBadge);
            }

            btn.Content = rowGrid;

            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "nybd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(8));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderBrushProperty, new System.Windows.Data.Binding("BorderBrush") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.BorderThicknessProperty, new System.Windows.Data.Binding("BorderThickness") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            bd.SetBinding(Border.PaddingProperty, new System.Windows.Data.Binding("Padding") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            bd.AppendChild(cp);
            tpl.VisualTree = bd;

            var tHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            tHover.Setters.Add(new Setter(Border.BackgroundProperty, GlassTheme.BgRowHover, "nybd"));
            tpl.Triggers.Add(tHover);
            btn.Template = tpl;

            int cap = index;
            btn.Click += (s, e) => {
                UiLogger.Info("UI", "NeedsYou option clicked index=" + cap);
                if (_ipc != null) _ipc.SendSelectNeedsYouOption(cap);
            };
            return btn;
        }

        private void RenderNeedsYouConfirmCard(StateDto st) {
            var items = st.NeedsYouItems ?? new List<NeedsYouItemDto>();
            if (items.Count == 0) return;
            int idx = Math.Max(0, Math.Min(st.NeedsYouIndex, items.Count - 1));
            var item = items[idx];

            _nyConfSendBtn.IsEnabled = true;
            _nyConfSendAmberBtn.IsEnabled = true;
            _nyConfBotName.Text = item.BotName;
            _nyConfBotBadge.Background = item.HighRisk ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
            _nyConfBotName.Foreground = item.HighRisk ? GlassTheme.AccentAmber : GlassTheme.Blue;
            _nyConfMeta.Text = item.HostLabel + " · " + item.Title;
            _nyConfPrompt.Text = "批复问题：" + item.Prompt;

            if (item.HighRisk) {
                _nyConfWarnBanner.Visibility = Visibility.Visible;
                _nyConfWarnText.Text = string.IsNullOrWhiteSpace(st.StatusHint)
                    ? "生产环境 · 请说「确认发送」或点击确认回复"
                    : st.StatusHint;
                _nyConfSendBtn.Visibility = Visibility.Collapsed;
                _nyConfSendAmberBtn.Visibility = Visibility.Visible;
            } else {
                _nyConfWarnBanner.Visibility = Visibility.Collapsed;
                _nyConfSendBtn.Visibility = Visibility.Visible;
                _nyConfSendAmberBtn.Visibility = Visibility.Collapsed;
            }

            string replyText = st.NeedsYouReplyText ?? "";
            if (_nyConfEditBox.Text != replyText && !_nyConfEditBox.IsKeyboardFocused) {
                _suppressDraftSync = true;
                _nyConfEditBox.Text = replyText;
                _suppressDraftSync = false;
            }
            BubbleUiHelpers.SetCaptionBarDefault(_nyConfCaptionBar, !string.IsNullOrWhiteSpace(st.StatusHint)
                ? st.StatusHint
                : (item.HighRisk
                    ? "生产环境 · 请说「确认发送 / 继续说 / 重选 / 关闭」或点击"
                    : "请说「确认发送 / 继续说 / 重选 / 关闭」或点击"));
        }
    }
}
