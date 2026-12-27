using System;
using System.IO;
using System.Text;

namespace OrcaVoiceV5 {
    internal static class UiLogger {
        private static readonly object _lock = new object();
        private static string _lastPrunedDate = "";

        private static string LogDir() {
            string customHome = Environment.GetEnvironmentVariable("ORCAVOICE_HOME");
            if (!string.IsNullOrWhiteSpace(customHome)) {
                return Path.Combine(customHome.Trim(), "logs");
            }
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            return Path.Combine(local, "OrcaVoice", "logs");
        }

        private static void PruneOldLogs(string dir, string today) {
            if (_lastPrunedDate == today) return;
            _lastPrunedDate = today;
            try {
                string cutoff = DateTime.Now.AddDays(-7).ToString("yyyyMMdd");
                foreach (var file in Directory.GetFiles(dir, "ui-*.log")) {
                    string name = Path.GetFileNameWithoutExtension(file);
                    if (name.StartsWith("ui-") && name.Length == 11) {
                        string datePart = name.Substring(3);
                        if (string.CompareOrdinal(datePart, cutoff) < 0) {
                            File.Delete(file);
                        }
                    }
                }
            } catch {
                // Best-effort log rotation cleanup
            }
        }

        internal static void Info(string category, string message) {
            Write("INFO", category, message);
        }

        internal static void Warn(string category, string message) {
            Write("WARN", category, message);
        }

        internal static void Error(string category, string message, Exception ex = null) {
            string detail = ex != null ? (message + " | " + ex.GetType().Name + ": " + ex.Message) : message;
            Write("ERROR", category, detail);
        }

        private static void Write(string level, string category, string message) {
            lock (_lock) {
                try {
                    string dir = LogDir();
                    Directory.CreateDirectory(dir);
                    string today = DateTime.Now.ToString("yyyyMMdd");
                    PruneOldLogs(dir, today);
                    string path = Path.Combine(dir, "ui-" + today + ".log");
                    string line = string.Format(
                        "{0:yyyy-MM-dd HH:mm:ss.fff} [{1}] [{2}] {3}{4}",
                        DateTime.Now, level, category, message ?? "", Environment.NewLine);
                    File.AppendAllText(path, line, new UTF8Encoding(false));
                } catch {
                    // Never crash UI on disk write error
                }
            }
        }
    }
}
