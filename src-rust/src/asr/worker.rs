//! One background thread that turns sentences into text, strictly in the order they were spoken.
use super::alone::Around;
use super::language::Spoken;
use super::{AsrOutput, AsrRequest, AsrRouter};
use crate::logger;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// A sentence that sends is handed on no sooner than this after it ended. Whoever takes it back at once
/// (「确认发送……停」) is heard by then (`daemon::voice::is_superseded`).
pub const TAKE_BACK: Duration = Duration::from_millis(600);
/// An answer later than this would surprise the user. A cold model needs up to about five seconds.
const MAX_AGE: Duration = Duration::from_secs(8);

pub struct AsrJob<T> {
    /// Handed back untouched with the text.
    pub tag: T,
    /// The session the sound belongs to; the job is dropped as soon as a newer one begins.
    pub epoch: u64,
    pub pcm: Arc<Vec<f32>>,
    pub hotwords: Arc<Vec<String>>,
    pub context_hint: &'static str,
    pub language: Spoken,
    /// Dictation waits for the model however long that takes; its own watchdog ends it.
    pub patient: bool,
}

enum Message<T> {
    Warm,
    Reconfigure(Box<crate::config::AppConfig>),
    Job(AsrJob<T>, Instant),
}

pub struct AsrWorker<T> {
    tx: mpsc::Sender<Message<T>>,
}

impl<T: Send + 'static> AsrWorker<T> {
    /// `read` says what a sentence is read for; all its readings are finished before the next one is touched. `done` runs on the worker thread. Jobs of a finished session never reach it.
    pub fn start(
        mut router: AsrRouter,
        session_epoch: Arc<AtomicU64>,
        read: impl Fn(&mut AsrRouter, &T, &AsrRequest) -> Result<AsrOutput, String> + Send + 'static,
        done: impl Fn(T, Result<AsrOutput, String>) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Message<T>>();
        std::thread::spawn(move || {
            for message in rx {
                let (job, queued) = match message {
                    Message::Warm => {
                        router.warm();
                        continue;
                    }
                    Message::Reconfigure(cfg) => {
                        router.reconfigure(&cfg);
                        continue;
                    }
                    Message::Job(job, queued) => (job, queued),
                };
                let current = || session_epoch.load(Ordering::SeqCst) == job.epoch;
                if !current() {
                    continue;
                }
                let request = AsrRequest { pcm_16k: &job.pcm, hotwords: &job.hotwords, context_hint: job.context_hint, language: job.language };
                let result = read(&mut router, &job.tag, &request);
                if result.as_ref().is_ok_and(|o| o.around == Some(Around::Nothing)) {
                    std::thread::sleep(TAKE_BACK.saturating_sub(queued.elapsed()));
                }
                let late = !job.patient && queued.elapsed() > MAX_AGE;
                logger::log_event(
                    "sentence_transcribed",
                    json!({
                        "provider": result.as_ref().map_or("none", |o| o.provider),
                        "decode_ms": result.as_ref().map_or(0, |o| o.elapsed_ms),
                        "total_ms": queued.elapsed().as_millis() as u64,
                        "second": result.as_ref().is_ok_and(|o| o.second.is_some()),
                        "around": result.as_ref().ok().and_then(|o| o.around).map(|a| format!("{a:?}")),
                        "audio_ms": job.pcm.len() / 16,
                        "error": result.as_ref().err(),
                        "late": late,
                    }),
                );
                if current() && !late {
                    done(job.tag, result);
                }
            }
        });
        Self { tx }
    }

    /// Loads the model before the first sentence is finished.
    pub fn warm(&self) {
        let _ = self.tx.send(Message::Warm);
    }

    pub fn reconfigure(&self, cfg: &crate::config::AppConfig) {
        let _ = self.tx.send(Message::Reconfigure(Box::new(cfg.clone())));
    }

    pub fn submit(&self, job: AsrJob<T>) {
        let _ = self.tx.send(Message::Job(job, Instant::now()));
    }
}
