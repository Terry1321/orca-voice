using System;
using System.Collections.Generic;
using System.Reflection;
using System.Web.Script.Serialization;
using System.Windows.Controls;

namespace OrcaVoiceV5 {
    /// <summary>`--selftest-v710 [report]`: the settings for a noisy home and the messages behind them. No microphone, no core.</summary>
    internal static class VoiceSelfTest {
        private const BindingFlags Hidden = BindingFlags.NonPublic | BindingFlags.Instance;

        internal static int Run(string reportPath) {
            WeChatSelfTest.Case("voice: a new installation has everything off", AllOff);
            WeChatSelfTest.Case("voice: what the core says is shown and comes back unchanged", RoundTrip);
            WeChatSelfTest.Case("voice: a core before v7.1 switches nothing on", OlderCore);
            WeChatSelfTest.Case("voice: saving without the panel changes none of the settings", NothingToChange);
            WeChatSelfTest.Case("voice: testing and clearing need an enrolment, and recording can be stopped", Buttons);
            WeChatSelfTest.Case("voice: missing, damaged and failing models are named", ModelStates);
            WeChatSelfTest.Case("voice: the score and the comparison are shown without any words", Results);
            WeChatSelfTest.Case("voice: without the core every button says that nothing happened", NoCore);
            return WeChatSelfTest.Finish(reportPath);
        }

        private static void Expect(bool ok, string detail) { WeChatSelfTest.Expect(ok, detail); }

        private static T Field<T>(object of, string name) { return (T)of.GetType().GetField(name, Hidden).GetValue(of); }

        private static VoiceSettings Current(SettingsWindow w) {
            return ((AsrSettings)w.GetType().GetMethod("CurrentAsr", Hidden).Invoke(w, null)).Voice;
        }

        private static void With(Action<SettingsWindow> check) {
            var w = new SettingsWindow(null) { AllowRealClose = true };
            try { check(w); } finally { w.Close(); }
        }

        private static Dictionary<string, object> Message(string json) {
            return new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
        }

        private static void AllOff() {
            With(w => {
                var v = Current(w);
                Expect(!v.Rescue && !v.OwnerFocus && !v.Voiceprint && v.Level == "standard", "a switch is on");
            });
        }

        private static void RoundTrip() {
            foreach (string level in new[] { "loose", "standard", "strict" }) {
                string json = "{\"denoise_mode\":\"rescue\",\"owner_focus_enabled\":true,\"owner_voiceprint_enabled\":true,\"owner_voiceprint_level\":\"" + level +
                    "\",\"owner_enrolled\":true,\"denoise_state\":\"ready\",\"owner_focus_state\":\"missing\",\"speaker_state\":\"available\"}";
                With(w => {
                    w.ApplySettingsSnapshot(new SettingsSnapshotDto { Voice = CoreIpcClient.ParseVoiceState(Message(json)) });
                    var sent = new Dictionary<string, object>();
                    CoreIpcClient.AddVoiceSettings(sent, Current(w));
                    Expect((string)sent["denoise_mode"] == "rescue" && (bool)sent["owner_focus_enabled"] && (bool)sent["owner_voiceprint_enabled"], "a switch was lost");
                    Expect((string)sent["owner_voiceprint_level"] == level, "level " + sent["owner_voiceprint_level"]);
                    Expect(Field<TextBlock>(w, "_voiceModels").Text == "模型：降噪可用，只听主人未安装，声纹可用", Field<TextBlock>(w, "_voiceModels").Text);
                });
            }
        }

        private static void OlderCore() {
            With(w => {
                w.ApplySettingsSnapshot(new SettingsSnapshotDto { Voice = CoreIpcClient.ParseVoiceState(Message("{\"core_version\":\"7.0.1\"}")) });
                var v = Current(w);
                Expect(!v.Rescue && !v.OwnerFocus && !v.Voiceprint && v.Level == "standard", "switched on by silence");
            });
        }

        private static void NothingToChange() {
            var sent = new Dictionary<string, object>();
            CoreIpcClient.AddVoiceSettings(sent, null);
            Expect(sent.Count == 0, "sent " + sent.Count);
        }

        private static void Buttons() {
            With(w => {
                Func<string, Button> b = name => Field<Button>(w, name);
                Expect(!b("_ownerTestBtn").IsEnabled && !b("_ownerClearBtn").IsEnabled && b("_ownerEnrollBtn").IsEnabled, "before enrolling");
                w.ApplyOwnerVoiceStatus(CoreIpcClient.ParseOwnerStatus(Message("{\"active\":true,\"step\":2,\"total\":5,\"hint\":\"请自然地说：「确认发送」\",\"ok\":true,\"enrolled\":false}")));
                Expect((string)b("_ownerEnrollBtn").Content == "停止" && Field<TextBlock>(w, "_ownerStatus").Text == "（2/5）请自然地说：「确认发送」", Field<TextBlock>(w, "_ownerStatus").Text);
                w.ApplyOwnerVoiceStatus(new OwnerVoiceStatusDto { Active = false, Ok = true, Enrolled = true, Hint = "已录好主人声音", Quality = 0.71 });
                Expect(b("_ownerTestBtn").IsEnabled && b("_ownerClearBtn").IsEnabled && (string)b("_ownerEnrollBtn").Content == "重录主人声音", "after enrolling");
                Expect(Field<TextBlock>(w, "_ownerStatus").Text.EndsWith("0.71", StringComparison.Ordinal), "the quality");
                w.ApplyOwnerVoiceStatus(new OwnerVoiceStatusDto { Ok = true, Hint = "已删除主人声音" });
                Expect(!b("_ownerTestBtn").IsEnabled && !b("_ownerClearBtn").IsEnabled, "after clearing");
            });
        }

        private static void ModelStates() {
            Expect(SettingsWindow.StateText("missing") == "未安装" && SettingsWindow.StateText("invalid") == "文件不完整", "missing or damaged");
            Expect(SettingsWindow.StateText("failed") == "加载失败" && SettingsWindow.StateText("loading") == "正在加载", "failed or loading");
            Expect(SettingsWindow.StateText("") == "未知", "an older core");
        }

        private static void Results() {
            With(w => {
                w.ApplyOwnerVoiceTest(CoreIpcClient.ParseOwnerTest(Message("{\"ok\":true,\"score\":0.46,\"passed\":true}")));
                Expect(Field<TextBlock>(w, "_ownerStatus").Text == "相似度 0.46，当前档位会放行", Field<TextBlock>(w, "_ownerStatus").Text);
                w.ApplyOwnerVoiceTest(new OwnerVoiceTestDto { Message = "声纹模型不可用，无法打分" });
                Expect(Field<TextBlock>(w, "_ownerStatus").Text == "声纹模型不可用，无法打分", "no score");
                var ab = CoreIpcClient.ParseVoiceAb(Message("{\"active\":false,\"done\":9,\"total\":9,\"rows\":[{\"name\":\"原声\",\"understood\":7,\"total\":9,\"ms\":90},{\"name\":\"只听主人\",\"understood\":0,\"total\":0,\"ms\":0}],\"error\":\"\"}"));
                string text = SettingsWindow.VoiceAbText(ab);
                Expect(text == "听懂的比例：原声 7/9，只听主人 不可用", text);
            });
        }

        private static void NoCore() {
            var names = new HashSet<string>();
            foreach (VoiceCommand cmd in Enum.GetValues(typeof(VoiceCommand))) names.Add(CoreIpcClient.NameOf(cmd));
            Expect(names.Count == 6, "two buttons ask for the same");
            With(w => {
                var send = w.GetType().GetMethod("SendVoice", Hidden);
                foreach (var cmd in new[] { VoiceCommand.StartEnroll, VoiceCommand.Clear, VoiceCommand.Compare }) {
                    var status = Field<TextBlock>(w, "_ownerStatus");
                    status.Text = "";
                    send.Invoke(w, new object[] { cmd, status });
                    Expect(status.Text.Contains("没有执行"), cmd + ": " + status.Text);
                }
            });
        }
    }
}
