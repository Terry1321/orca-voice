using System;
using System.Collections.Generic;

namespace OrcaVoiceV5 {
    /// <summary>The switches for a noisy home, as saved or as the user has just set them.</summary>
    internal sealed class VoiceSettings {
        public bool Rescue;
        public bool OwnerFocus;
        public bool Voiceprint;
        /// <summary>`loose`, `standard` or `strict`.</summary>
        public string Level = "standard";
    }

    /// <summary>What the core says about them. A core before v7.1 says nothing: everything is off.</summary>
    internal sealed class VoiceStateDto {
        public VoiceSettings Settings = new VoiceSettings();
        public bool Enrolled;
        /// <summary>`available`, `loading`, `ready`, `missing`, `invalid`, `failed`, or empty from an older core.</summary>
        public string DenoiseState = "", OwnerFocusState = "", SpeakerState = "";
    }

    internal sealed class OwnerVoiceStatusDto {
        public bool Active, Ok, Enrolled;
        public int Step, Total;
        public string Hint = "";
        public double Quality;
    }

    internal sealed class OwnerVoiceTestDto {
        public bool Ok, Passed;
        public double Score;
        public string Message = "";
    }

    internal sealed class VoiceAbDto {
        public bool Active;
        public int Done, Total;
        public string Error = "";
        public List<VoiceAbRowDto> Rows = new List<VoiceAbRowDto>();
    }

    internal sealed class VoiceAbRowDto {
        public string Name = "";
        public int Understood, Total;
        public ulong Ms;
    }

    internal enum VoiceCommand { CancelEnroll, StartEnroll, Clear, Test, Compare, StopComparing }

    /// <summary>v7.1 messages: noise, "only the owner" and the owner's voice print.</summary>
    internal sealed partial class CoreIpcClient {
        public event Action<OwnerVoiceStatusDto> OwnerVoiceStatusReceived;
        public event Action<OwnerVoiceTestDto> OwnerVoiceTestReceived;
        public event Action<VoiceAbDto> VoiceAbReceived;

        /// <summary>False when the event is not one of these.</summary>
        private bool DispatchVoice(string ev, Dictionary<string, object> dict) {
            if (ev == "owner_voice_status") {
                var h = OwnerVoiceStatusReceived;
                if (h != null) h(ParseOwnerStatus(dict));
                return true;
            }
            if (ev == "owner_voice_test") {
                var h = OwnerVoiceTestReceived;
                if (h != null) h(ParseOwnerTest(dict));
                return true;
            }
            if (ev == "voice_ab_status") {
                var h = VoiceAbReceived;
                if (h != null) h(ParseVoiceAb(dict));
                return true;
            }
            return false;
        }

        internal static OwnerVoiceStatusDto ParseOwnerStatus(Dictionary<string, object> dict) {
            return new OwnerVoiceStatusDto {
                Active = GetBool(dict, "active"), Ok = GetBool(dict, "ok"), Enrolled = GetBool(dict, "enrolled"),
                Step = (int)GetUlong(dict, "step"), Total = (int)GetUlong(dict, "total"),
                Hint = GetStr(dict, "hint", ""), Quality = GetDouble(dict, "quality")
            };
        }

        internal static OwnerVoiceTestDto ParseOwnerTest(Dictionary<string, object> dict) {
            return new OwnerVoiceTestDto {
                Ok = GetBool(dict, "ok"), Passed = GetBool(dict, "passed"), Score = GetDouble(dict, "score"),
                Message = GetStr(dict, "message", "")
            };
        }

        internal static VoiceAbDto ParseVoiceAb(Dictionary<string, object> dict) {
            var dto = new VoiceAbDto {
                Active = GetBool(dict, "active"), Done = (int)GetUlong(dict, "done"), Total = (int)GetUlong(dict, "total"),
                Error = GetStr(dict, "error", "")
            };
            foreach (var row in Items(dict, "rows")) {
                dto.Rows.Add(new VoiceAbRowDto {
                    Name = GetStr(row, "name", ""), Understood = (int)GetUlong(row, "understood"),
                    Total = (int)GetUlong(row, "total"), Ms = GetUlong(row, "ms")
                });
            }
            return dto;
        }

        internal static VoiceStateDto ParseVoiceState(Dictionary<string, object> dict) {
            return new VoiceStateDto {
                Settings = new VoiceSettings {
                    Rescue = GetStr(dict, "denoise_mode", "off") == "rescue", OwnerFocus = GetBool(dict, "owner_focus_enabled"),
                    Voiceprint = GetBool(dict, "owner_voiceprint_enabled"), Level = GetStr(dict, "owner_voiceprint_level", "standard")
                },
                Enrolled = GetBool(dict, "owner_enrolled"), DenoiseState = GetStr(dict, "denoise_state", ""),
                OwnerFocusState = GetStr(dict, "owner_focus_state", ""), SpeakerState = GetStr(dict, "speaker_state", "")
            };
        }

        internal static void AddVoiceSettings(Dictionary<string, object> d, VoiceSettings v) {
            if (v == null) return;
            d["denoise_mode"] = v.Rescue ? "rescue" : "off";
            d["owner_focus_enabled"] = v.OwnerFocus;
            d["owner_voiceprint_enabled"] = v.Voiceprint;
            d["owner_voiceprint_level"] = v.Level;
        }

        /// <summary>False when the core is not connected.</summary>
        public bool SendVoiceCommand(VoiceCommand cmd) { return SendRaw(new Dictionary<string, object> { { "cmd", NameOf(cmd) } }); }

        internal static string NameOf(VoiceCommand cmd) {
            switch (cmd) {
                case VoiceCommand.StartEnroll: return "start_owner_enroll";
                case VoiceCommand.Clear: return "clear_owner_voice";
                case VoiceCommand.Test: return "test_owner_voice";
                case VoiceCommand.Compare: return "run_voice_ab";
                case VoiceCommand.StopComparing: return "cancel_voice_ab";
                default: return "cancel_owner_enroll";
            }
        }
    }
}
