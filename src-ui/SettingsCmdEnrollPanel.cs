using System;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.2.0 Modular 11-Navigation-Command Personal DTW Calibration & Continuous Conversation section.
    /// Strictly isolated from wake-word enrollment; zero icons, zero emoji, zero dotted focus rings.
    /// </summary>
    internal sealed partial class SettingsWindow {
        private bool _cmdEnrollActive = false;
        private string _cmdEnrollActiveSlug = "";
        private List<CmdEnrollItemDto> _lastCmdEnrollItems = new List<CmdEnrollItemDto>();
        private Border _cmdEnrollCountBadge;
        private TextBlock _cmdEnrollCountText;
        private TextBlock _cmdEnrollStatusText;
        private Button _btnCmdEnrollAll;
        private Button _btnCmdEnrollClear;
        private readonly Dictionary<string, Border> _cmdEnrollPills = new Dictionary<string, Border>();
        private readonly Dictionary<string, TextBlock> _cmdEnrollStateLabels = new Dictionary<string, TextBlock>();

        private ComboBox _continuousCombo;
        private TextBlock _continuousStatusBlock;

        private static readonly string[,] DefaultCmdItems = new string[,] {
            { "ord1", "第一个" }, { "ord2", "第二个" }, { "ord3", "第三个" },
            { "ord4", "第四个" }, { "ord5", "第五个" }, { "ord6", "第六个" },
            { "scroll_up", "上" }, { "scroll_down", "下" }, { "scroll_bottom", "到底部" },
            { "switch_bot", "切换机器人" }, { "close", "关闭" }
        };

        private void BuildCmdEnrollSection(StackPanel parent) {
            var card = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(14, 12, 14, 12),
                Margin = new Thickness(0, 14, 0, 0)
            };
            var stack = new StackPanel { Orientation = Orientation.Vertical };

            // Header: title + enrolled count badge
            var head = new Grid { Margin = new Thickness(0, 0, 0, 4) };
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            head.Children.Add(new TextBlock {
                Text = "常用口令个人语音校准",
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            });

            _cmdEnrollCountBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(9, 2.5, 9, 2.5),
                VerticalAlignment = VerticalAlignment.Center
            };
            _cmdEnrollCountText = new TextBlock {
                Text = "已校准 0 / 11",
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _cmdEnrollCountBadge.Child = _cmdEnrollCountText;
            Grid.SetColumn(_cmdEnrollCountBadge, 1);
            head.Children.Add(_cmdEnrollCountBadge);
            stack.Children.Add(head);

            stack.Children.Add(new TextBlock {
                Text = "录一遍自己的真声，显著提升第一个/第二个与上/下识别率（左键单条录制/重录 · 右键清除）",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 0, 0, 9)
            });

            // Action row + status banner
            var actGrid = new Grid { Margin = new Thickness(0, 0, 0, 8) };
            actGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            actGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _cmdEnrollStatusText = new TextBlock {
                Text = "仅保存在本机 enrollment/commands，不影响唤醒词校准",
                FontSize = 11.5,
                Foreground = GlassTheme.TextSecondary,
                TextWrapping = TextWrapping.Wrap,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 8, 0)
            };
            Grid.SetColumn(_cmdEnrollStatusText, 0);
            actGrid.Children.Add(_cmdEnrollStatusText);

            var actBtns = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center
            };
            _btnCmdEnrollAll = GlassTheme.CreatePrimaryPill("一键连续录入", 27, 11.5, 88);
            _btnCmdEnrollAll.Click += (s, e) => {
                if (_ipc == null) return;
                if (_cmdEnrollActive) {
                    _ipc.SendCancelCmdEnroll();
                } else {
                    _ipc.SendStartCmdEnrollAll();
                }
            };
            _btnCmdEnrollClear = GlassTheme.CreateSecondaryPill("清空口令", 27, 11.5, 66);
            _btnCmdEnrollClear.Margin = new Thickness(6, 0, 0, 0);
            _btnCmdEnrollClear.Click += (s, e) => {
                if (_ipc != null) _ipc.SendClearAllCmdEnroll();
            };
            actBtns.Children.Add(_btnCmdEnrollAll);
            actBtns.Children.Add(_btnCmdEnrollClear);
            Grid.SetColumn(actBtns, 1);
            actGrid.Children.Add(actBtns);
            stack.Children.Add(actGrid);

            // 3-column x 4-row minimalist capsule grid
            var grid = new Grid();
            for (int c = 0; c < 3; c++) {
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            }
            for (int r = 0; r < 4; r++) {
                grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            }

            int total = DefaultCmdItems.GetLength(0);
            for (int i = 0; i < total; i++) {
                string slug = DefaultCmdItems[i, 0];
                string label = DefaultCmdItems[i, 1];
                int r = i / 3;
                int c = i % 3;

                var pill = new Border {
                    Background = GlassTheme.BgCard,
                    BorderBrush = GlassTheme.BorderHairline,
                    BorderThickness = new Thickness(1),
                    CornerRadius = new CornerRadius(9),
                    Padding = new Thickness(10, 6, 10, 6),
                    Margin = new Thickness(c == 0 ? 0 : 6, r == 0 ? 0 : 6, 0, 0),
                    Cursor = Cursors.Hand
                };
                var row = new Grid();
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

                var lbl = new TextBlock {
                    Text = label,
                    FontSize = 12,
                    FontWeight = FontWeights.Medium,
                    Foreground = GlassTheme.TextPrimary,
                    VerticalAlignment = VerticalAlignment.Center
                };
                var stLbl = new TextBlock {
                    Text = "未录",
                    FontSize = 10.5,
                    Foreground = GlassTheme.TextTertiary,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(4, 0, 0, 0)
                };
                Grid.SetColumn(lbl, 0);
                Grid.SetColumn(stLbl, 1);
                row.Children.Add(lbl);
                row.Children.Add(stLbl);
                pill.Child = row;

                string capturedSlug = slug;
                pill.MouseLeftButtonUp += (s, e) => {
                    if (_ipc != null) _ipc.SendStartCmdEnroll(capturedSlug);
                };
                pill.MouseRightButtonUp += (s, e) => {
                    if (_ipc != null) _ipc.SendClearCmdEnroll(capturedSlug);
                };

                _cmdEnrollPills[slug] = pill;
                _cmdEnrollStateLabels[slug] = stLbl;
                Grid.SetRow(pill, r);
                Grid.SetColumn(pill, c);
                grid.Children.Add(pill);
            }

            stack.Children.Add(grid);
            card.Child = stack;
            parent.Children.Add(card);
        }

        internal void ApplyCmdEnrollStatus(CmdEnrollStatusDto dto) {
            if (dto == null) return;
            _cmdEnrollActive = dto.Active;
            _cmdEnrollActiveSlug = dto.CurrentSlug ?? "";
            _cmdEnrollCountText.Text = string.Format("已校准 {0} / 11", dto.EnrolledCount);
            if (dto.EnrolledCount > 0) {
                _cmdEnrollCountBadge.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x1E, 0x1A, 0x7A, 0x39));
                _cmdEnrollCountText.Foreground = GlassTheme.AccentGreen;
            } else {
                _cmdEnrollCountBadge.Background = GlassTheme.BgBadgeBlue;
                _cmdEnrollCountText.Foreground = GlassTheme.Blue;
            }

            _btnCmdEnrollAll.Content = _cmdEnrollActive ? "停止录入" : "一键连续录入";
            _btnCmdEnrollClear.IsEnabled = !_cmdEnrollActive;

            if (!string.IsNullOrWhiteSpace(dto.Hint)) {
                _cmdEnrollStatusText.Text = dto.Hint;
                _cmdEnrollStatusText.Foreground = _cmdEnrollActive
                    ? GlassTheme.Blue
                    : (dto.Ok ? GlassTheme.AccentGreen : GlassTheme.AccentAmber);
                _cmdEnrollStatusText.FontWeight = _cmdEnrollActive ? FontWeights.SemiBold : FontWeights.Normal;
            }

            if (dto.Items != null) {
                _lastCmdEnrollItems = dto.Items;
                RenderCmdEnrollItemPills(dto.Items);
            }
        }

        private void RenderCmdEnrollItemPills(List<CmdEnrollItemDto> items) {
            if (items == null) return;
            foreach (var it in items) {
                if (!_cmdEnrollPills.ContainsKey(it.Slug)) continue;
                var pill = _cmdEnrollPills[it.Slug];
                var stLbl = _cmdEnrollStateLabels[it.Slug];
                bool isRecording = _cmdEnrollActive && string.Equals(_cmdEnrollActiveSlug, it.Slug, StringComparison.Ordinal);

                if (isRecording) {
                    pill.Background = GlassTheme.BgBadgeBlue;
                    pill.BorderBrush = GlassTheme.Blue;
                    stLbl.Text = "录音中";
                    stLbl.Foreground = GlassTheme.Blue;
                    stLbl.FontWeight = FontWeights.SemiBold;
                } else if (it.Enrolled) {
                    pill.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x14, 0x1A, 0x7A, 0x39));
                    pill.BorderBrush = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x55, 0x1A, 0x7A, 0x39));
                    stLbl.Text = it.Takes > 1 ? ("已录×" + it.Takes) : "已录 ✓";
                    stLbl.Foreground = GlassTheme.AccentGreen;
                    stLbl.FontWeight = FontWeights.SemiBold;
                } else {
                    pill.Background = GlassTheme.BgCard;
                    pill.BorderBrush = GlassTheme.BorderHairline;
                    stLbl.Text = "未录";
                    stLbl.Foreground = GlassTheme.TextTertiary;
                    stLbl.FontWeight = FontWeights.Normal;
                }
            }
        }

        /// <summary>
        /// P1-1: Completely reset button labels & clear ALL active blue-border "录音中" capsules
        /// whenever Core transitions out of Enrolling (watchdog / hotkey / manual close).
        /// </summary>
        internal void ResetCmdEnrollVisualState() {
            _cmdEnrollActive = false;
            _cmdEnrollActiveSlug = "";
            if (_btnCmdEnrollAll != null) _btnCmdEnrollAll.Content = "一键连续录入";
            if (_btnCmdEnrollClear != null) _btnCmdEnrollClear.IsEnabled = true;
            if (_lastCmdEnrollItems != null && _lastCmdEnrollItems.Count > 0) {
                RenderCmdEnrollItemPills(_lastCmdEnrollItems);
            } else {
                foreach (var kv in _cmdEnrollPills) {
                    kv.Value.Background = GlassTheme.BgCard;
                    kv.Value.BorderBrush = GlassTheme.BorderHairline;
                }
                foreach (var kv in _cmdEnrollStateLabels) {
                    if (kv.Value.Text == "录音中") {
                        kv.Value.Text = "未录";
                        kv.Value.Foreground = GlassTheme.TextTertiary;
                        kv.Value.FontWeight = FontWeights.Normal;
                    }
                }
            }
            if (_ipc != null && IsVisible) {
                _ipc.SendGetCmdEnrollStatus();
            }
        }

        private void BuildContinuousListenSection(StackPanel parent) {
            var card = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(14, 11, 14, 11),
                Margin = new Thickness(0, 14, 0, 0)
            };
            var stack = new StackPanel { Orientation = Orientation.Vertical };
            var head = new Grid { Margin = new Thickness(0, 0, 0, 6) };
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            head.Children.Add(new TextBlock {
                Text = "连续对话（免重复唤醒）",
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            });
            var hint = new TextBlock {
                Text = "发完消息自动保持待命（不抢焦点、不拉语音）",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(hint, 1);
            head.Children.Add(hint);
            stack.Children.Add(head);

            var row = new Grid();
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _continuousCombo = new ComboBox {
                Height = 29,
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center
            };
            _continuousCombo.Items.Add(new ComboItem("关闭（发完立即休眠）", "0"));
            _continuousCombo.Items.Add(new ComboItem("10 秒", "10"));
            _continuousCombo.Items.Add(new ComboItem("15 秒", "15"));
            _continuousCombo.Items.Add(new ComboItem("30 秒（默认）", "30"));
            _continuousCombo.SelectedIndex = 3;
            Grid.SetColumn(_continuousCombo, 0);
            row.Children.Add(_continuousCombo);

            var btnApply = GlassTheme.CreatePrimaryPill("应用", 29, 12, 60);
            btnApply.Margin = new Thickness(8, 0, 0, 0);
            btnApply.Click += (s, e) => SaveContinuousListenSetting();
            Grid.SetColumn(btnApply, 1);
            row.Children.Add(btnApply);
            stack.Children.Add(row);

            _continuousStatusBlock = new TextBlock {
                Text = "当前设置：30 秒（默认） · 说「关闭」可随时秒退",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                Margin = new Thickness(0, 6, 0, 0)
            };
            stack.Children.Add(_continuousStatusBlock);
            card.Child = stack;
            parent.Children.Add(card);
        }

        private void ApplyContinuousListenSetting(int sec) {
            int norm = (sec == 0 || sec == 10 || sec == 15 || sec == 30) ? sec : 30;
            _currentContinuousListenSec = norm;
            if (_continuousCombo != null) {
                SelectComboByVal(_continuousCombo, norm.ToString());
            }
            if (_continuousStatusBlock != null) {
                _continuousStatusBlock.Foreground = GlassTheme.TextTertiary;
                _continuousStatusBlock.Text = norm == 0
                    ? "当前设置：已关闭 · 发完消息将立即休眠"
                    : string.Format("当前设置：{0} 秒 · 无操作自动休眠，说「关闭」秒退", norm);
            }
        }

        private void SaveContinuousListenSetting() {
            string val = SelectedComboVal(_continuousCombo, "30");
            int sec = 30;
            int.TryParse(val, out sec);
            _currentContinuousListenSec = (sec == 0 || sec == 10 || sec == 15 || sec == 30) ? sec : 30;
            if (_ipc != null) {
                string backend = _isCloudMode ? "cloud_api" : "local_qwen3_0.6b";
                string wire = SelectedComboVal(_wireCombo, "responses");
                string url = (_urlBox.Text ?? "").Trim();
                string model = (_modelCombo.Text ?? "").Trim();
                string effort = SelectedComboVal(_effortCombo, "none");
                _ipc.SendUpdateSettings(backend, wire, url, model, effort, null, _currentWakeHotkey, _currentContinuousListenSec);
            }
            if (_continuousStatusBlock != null) {
                _continuousStatusBlock.Foreground = GlassTheme.AccentGreen;
                _continuousStatusBlock.Text = _currentContinuousListenSec == 0
                    ? "已关闭连续对话 · 已保存配置"
                    : string.Format("已设为 {0} 秒连续对话 · 已保存配置", _currentContinuousListenSec);
            }
            UiLogger.Info("Settings", "Applied continuous_listen_sec=" + _currentContinuousListenSec);
        }
    }
}
