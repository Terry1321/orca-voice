using System;
using System.Drawing;
using System.Linq;
using System.Threading;
using System.Windows.Threading;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0.1: while the bar of WeChat, the browser or WPS is open, its chats, tabs or documents carry numbers
    /// without being asked. They follow what happens in that window and are gone with the bar.
    /// </summary>
    internal sealed partial class BubbleWindow {
        private const int LookMs = 600, AfterFailureMs = 2500;

        private DispatcherTimer _numbersTimer;
        /// <summary>Counts the requests and readings that are under way; numbers are not touched meanwhile.</summary>
        private int _numbersBusy;
        /// <summary>The user hid them; they stay away until another bar opens or numbers are asked for.</summary>
        private bool _numbersOff;
        private bool _skipLook;
        private int _numbersMissed;
        private DateTime _nextLook = DateTime.MinValue;

        /// <summary>A numbered list on the card has the numbers for itself.</summary>
        internal static bool WantsNumbers(StateDto st) { return st != null && IsAppBar(st.State) && st.Choices.Count == 0; }

        /// <summary>The bar and the program in front belong together, so its own numbers can be shown.</summary>
        internal static bool HasNumbers(string state, string process) {
            string app = DesktopPlanRunner.AppOf(process);
            return state == "reading_wechat" && app == "wechat" || state == "reading_browser" && app == "browser" || state == "reading_screen" && OfficeBridge.IsWps(process);
        }

        /// <summary>Called with every state, before it replaces `old`.</summary>
        private void FollowNumbers(StateDto old, StateDto st) {
            if (!KeepsNumbers(st.State) || IsAppBar(st.State) && !WantsNumbers(st)) VisualNumberOverlay.Clear();
            if (!WantsNumbers(st)) {
                if (_numbersTimer != null) _numbersTimer.Stop();
                return;
            }
            if (old == null || old.State != st.State) _numbersOff = false;
            if (_numbersTimer == null) {
                _numbersTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(LookMs) };
                _numbersTimer.Tick += (s, e) => LookAtNumbers();
            }
            _numbersTimer.Start();
            LookSoon();
        }

        private void LookSoon() {
            _nextLook = DateTime.MinValue;
            _skipLook = false;
            Dispatcher.BeginInvoke(new Action(LookAtNumbers), DispatcherPriority.Background);
        }

        private void LookAtNumbers() {
            // Without the core this is a self-test, which must not look at the user's windows.
            if (_ipc == null || _numbersBusy > 0 || _numbersOff || _composing || !WantsNumbers(_current) || DateTime.UtcNow < _nextLook) return;
            var shown = VisualNumberOverlay.Current;
            // Numbers in a page were asked for. They go by themselves when the page changes.
            if (shown != null && !shown.IsStanding) return;
            _skipLook = shown != null && !_skipLook;
            if (_skipLook) return;
            string state = _current.State;
            Func<bool> cancelled = () => _current.State != state;
            _numbersBusy++;
            ThreadPool.QueueUserWorkItem(_ => {
                bool here;
                var seen = DesktopPlanRunner.Standing(state, cancelled, out here);
                Dispatcher.BeginInvoke(new Action(() => {
                    _numbersBusy--;
                    if (cancelled() || !WantsNumbers(_current) || VisualNumberOverlay.Current != shown || !here) return;
                    if (seen != null) {
                        _numbersMissed = 0;
                        if (!SameNumbers(shown, seen)) VisualNumberOverlay.Show(seen);
                    } else if (++_numbersMissed > 1) {
                        // One reading may fail while something moves. After two nobody knows where the numbers belong.
                        VisualNumberOverlay.Clear();
                        _nextLook = DateTime.UtcNow.AddMilliseconds(AfterFailureMs);
                    }
                }));
            });
        }

        internal static bool SameNumbers(NumberLayer a, NumberLayer b) {
            return a != null && b != null && a.Window == b.Window && a.Marks.Count == b.Marks.Count
                && a.Marks.Zip(b.Marks, (x, y) => x.Number == y.Number && VisualNumberOverlay.SamePlace(x.Place, y.Place)).All(same => same);
        }

        /// <summary>A request that may move things begins. Ends with `NumbersDone`, both on the UI thread.</summary>
        private void NumbersWait() { _numbersBusy++; }

        private void NumbersDone() {
            _numbersBusy--;
            LookSoon();
        }
    }
}
