using System;
using System.Collections.Specialized;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    /// <summary>
    /// Keeps the user's clipboard (text, rich text, HTML, files, images and the "keep out of history"
    /// markers password managers set) while one temporary text is on it. STA threads only.
    /// </summary>
    internal sealed class ClipboardBackup {
        private const string DropEffect = "Preferred DropEffect";
        private static readonly string[] PrivacyMarkers = {
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
            "Clipboard Viewer Ignore"
        };

        [DllImport("user32.dll")] private static extern uint GetClipboardSequenceNumber();

        private Forms.DataObject _saved;
        private bool _touched;
        private bool _placed;
        private string _temporary;
        private uint _sequence;

        /// <summary>Throws when something is on the clipboard that could not be put back.</summary>
        internal static ClipboardBackup Capture() {
            var backup = new ClipboardBackup();
            try {
                var src = Forms.Clipboard.GetDataObject();
                string[] formats = src == null ? new string[0] : src.GetFormats(false);
                if (formats.Length == 0) return backup;
                backup._saved = Copy(src);
                if (backup._saved != null) return backup;
            } catch (ExternalException) {
            }
            throw new SwitchStopException("clipboard_busy", "当前剪贴板内容无法备份，已停止以免丢失");
        }

        /// <summary>Null when none of the supported formats is present.</summary>
        internal static Forms.DataObject Copy(Forms.IDataObject src) {
            var copy = new Forms.DataObject();
            bool any = false;
            foreach (string f in new[] { Forms.DataFormats.UnicodeText, Forms.DataFormats.Rtf, Forms.DataFormats.Html }) {
                string s = src.GetDataPresent(f, true) ? src.GetData(f, true) as string : null;
                if (s == null) continue;
                copy.SetData(f, s);
                any = true;
            }
            var files = src.GetDataPresent(Forms.DataFormats.FileDrop) ? src.GetData(Forms.DataFormats.FileDrop) as string[] : null;
            if (files != null && files.Length > 0) {
                var list = new StringCollection();
                list.AddRange(files);
                copy.SetFileDropList(list);
                // Keeps "cut" from turning into "copy".
                CopyStream(src, copy, DropEffect);
                any = true;
            }
            if (src.GetDataPresent(Forms.DataFormats.Bitmap, true)) {
                var image = src.GetData(Forms.DataFormats.Bitmap, true) as Image;
                if (image != null) {
                    copy.SetImage(new Bitmap(image));
                    any = true;
                }
            }
            if (!any) return null;
            foreach (string marker in PrivacyMarkers) CopyStream(src, copy, marker);
            return copy;
        }

        private static void CopyStream(Forms.IDataObject src, Forms.DataObject dst, string format) {
            if (!src.GetDataPresent(format)) return;
            var stream = src.GetData(format) as MemoryStream;
            // A marker counts by being present; keep it even if its bytes are unreadable.
            dst.SetData(format, new MemoryStream(stream != null ? stream.ToArray() : new byte[4]));
        }

        internal void PutTemporaryText(string text) {
            var data = new Forms.DataObject();
            data.SetData(Forms.DataFormats.UnicodeText, text);
            foreach (string marker in PrivacyMarkers) data.SetData(marker, new MemoryStream(new byte[4]));
            _temporary = text;
            _touched = true;
            Forms.Clipboard.SetDataObject(data, true, 5, 40);
            _sequence = GetClipboardSequenceNumber();
            _placed = true;
        }

        /// <summary>Skipped only when the user copied something new in the meantime.</summary>
        internal void Restore() {
            if (!_touched) return;
            _touched = false;
            try {
                if (_placed && GetClipboardSequenceNumber() != _sequence && Forms.Clipboard.GetText() != _temporary) return;
                if (_saved == null) Forms.Clipboard.Clear();
                else Forms.Clipboard.SetDataObject(_saved, true, 10, 50);
            } catch (ExternalException ex) {
                UiLogger.Error("WeChatContact", "clipboard restore failed", ex);
                throw new SwitchStopException("clipboard_restore_failed", "原剪贴板内容恢复失败，请重新复制");
            }
        }
    }
}
