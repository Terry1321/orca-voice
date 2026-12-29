using System;
using System.Collections;
using System.Collections.Generic;

namespace OrcaVoiceV5 {
    /// <summary>What the user filled in on the speech recognition card.</summary>
    internal sealed class AsrSettings {
        public string Mode = "auto";
        public string BaseUrl = "";
        public string Model = "";
        /// <summary>Null keeps the saved key.</summary>
        public string ApiKey;
        /// <summary>`zh` or `zh_yue`.</summary>
        public string LanguageMode = "zh_yue";
        /// <summary>Keep the sound of short commands on this computer for a day.</summary>
        public bool EvalRecording;
        /// <summary>Null changes none of them.</summary>
        public VoiceSettings Voice;
    }

    /// <summary>v7.0 messages: desktop plans, the WeChat draft card and the choice of the speech recogniser.</summary>
    internal sealed partial class CoreIpcClient {
        public event Action<PlanDto> RunPlanReceived;
        public event Action<ComposeDto> ComposeReceived;

        /// <summary>False when the event is not one of these.</summary>
        private bool DispatchDesktop(string ev, Dictionary<string, object> dict) {
            if (ev == "run_plan") {
                var h = RunPlanReceived;
                if (h != null) h(ParsePlan(dict));
                return true;
            }
            if (ev == "wechat_compose") {
                var h = ComposeReceived;
                if (h != null) {
                    h(new ComposeDto {
                        Epoch = GetUlong(dict, "epoch"), Mode = GetStr(dict, "mode", ""),
                        Recipient = GetStr(dict, "recipient", ""), Text = GetStr(dict, "text", "")
                    });
                }
                return true;
            }
            return DispatchVoice(ev, dict);
        }

        internal static PlanDto ParsePlan(Dictionary<string, object> dict) {
            var plan = new PlanDto { Epoch = GetUlong(dict, "epoch"), App = GetStr(dict, "app", "") };
            foreach (var raw in Items(dict, "steps")) {
                object target;
                raw.TryGetValue("target", out target);
                plan.Steps.Add(new PlanStepDto {
                    Tool = GetStr(raw, "tool", ""), Value = GetStr(raw, "value", ""), Pane = GetStr(raw, "pane", ""),
                    Target = ParseTarget(target as Dictionary<string, object>)
                });
            }
            return plan;
        }

        private static SwitchAppDto ParseTarget(Dictionary<string, object> d) {
            return d == null ? null : new SwitchAppDto {
                TargetId = GetStr(d, "id", ""), Label = GetStr(d, "label", ""), Processes = GetStrings(d, "processes"),
                WindowClasses = GetStrings(d, "window_classes"), WindowTitles = GetStrings(d, "window_titles")
            };
        }

        private static IEnumerable<Dictionary<string, object>> Items(Dictionary<string, object> d, string key) {
            object v;
            var list = d.TryGetValue(key, out v) ? v as ArrayList : null;
            if (list == null) yield break;
            foreach (var raw in list) {
                var item = raw as Dictionary<string, object>;
                if (item != null) yield return item;
            }
        }

        private static void ParseDesktopState(Dictionary<string, object> dict, StateDto st) {
            st.WechatRecipient = GetStr(dict, "wechat_recipient", "");
            st.DictationFor = GetStr(dict, "dictation_for", "");
            st.TextBefore = GetStr(dict, "text_before", "");
            foreach (var c in Items(dict, "choices")) st.Choices.Add(GetStr(c, "title", ""));
        }

        private static void ParseAsrSettings(Dictionary<string, object> dict, SettingsSnapshotDto dto) {
            dto.AsrMode = GetStr(dict, "asr_mode", "auto");
            dto.AsrCloudBaseUrl = GetStr(dict, "asr_cloud_base_url", "");
            dto.AsrCloudModel = GetStr(dict, "asr_cloud_model", "");
            dto.HasAsrApiKey = GetBool(dict, "has_asr_api_key");
            dto.AsrLanguageMode = GetStr(dict, "asr_language_mode", "zh_yue");
            dto.EvalRecording = GetBool(dict, "eval_recording");
            dto.EvalRecordingCount = (int)GetUlong(dict, "eval_recording_count");
            dto.Voice = ParseVoiceState(dict);
        }

        private static void AddAsrSettings(Dictionary<string, object> d, AsrSettings asr) {
            d["asr_mode"] = asr.Mode;
            d["asr_cloud_base_url"] = asr.BaseUrl;
            d["asr_cloud_model"] = asr.Model;
            if (asr.ApiKey != null) d["asr_api_key"] = asr.ApiKey;
            d["asr_language_mode"] = asr.LanguageMode;
            d["eval_recording"] = asr.EvalRecording;
            AddVoiceSettings(d, asr.Voice);
        }

        /// <summary>False when the core is not connected and nothing was deleted.</summary>
        public bool SendClearEvalRecordings() { return SendRaw(new Dictionary<string, object> { { "cmd", "clear_eval_recordings" } }); }

        /// <summary>`send`, `fill`, `redo` or `continue`, with the text as it stands on the card.</summary>
        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendDraftAction(string action, string text, ulong epoch) {
            return SendRaw(new Dictionary<string, object> {
                { "cmd", "draft_action" }, { "action", action }, { "text", text ?? "" }, { "epoch", epoch }
            });
        }

        public void SendDesktopResult(ulong epoch, string action, OrcaBridgeResult r, string title, string app) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "orca_action_result" }, { "epoch", epoch }, { "action", action }, { "ok", r.Ok },
                { "status", r.Status ?? "failed" }, { "bot_name", title ?? "" }, { "detail", r.Detail ?? "" }, { "app", app ?? "" }
            });
        }
    }
}
