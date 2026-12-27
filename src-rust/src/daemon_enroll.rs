use crate::audio::{compute_rms, SmoothHoldAgc, FRAME_SAMPLES};
use crate::audio_pipeline::AudioPipeline;
use crate::config::AppConfig;
use crate::daemon_bg::make_settings_snapshot;
use crate::enrollment::{self, EnrollmentProfile};
use crate::ipc::{AudioLevelEvent, EnrollStatusEvent, IpcBroadcaster};
use crate::llama::LlamaServerManager;
use crate::state_machine::VoiceStateMachine;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct EnrollmentSession {
    pub recordings: Vec<(Vec<f32>, f32)>,
    pub in_speech: bool,
    pub buf: Vec<f32>,
    pub silence_frames: u32,
    pub preroll: Vec<f32>,
}

impl EnrollmentSession {
    pub fn new() -> Self {
        Self {
            recordings: Vec::new(),
            in_speech: false,
            buf: Vec::with_capacity(16000 * 4),
            silence_frames: 0,
            preroll: Vec::with_capacity(4096),
        }
    }

    pub fn reset_all(&mut self) {
        self.recordings.clear();
        self.in_speech = false;
        self.buf.clear();
        self.silence_frames = 0;
    }

    pub fn reset_current_pass(&mut self) {
        self.in_speech = false;
        self.buf.clear();
        self.silence_frames = 0;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn process_enrollment_frame(
    frame: &[f32],
    pipeline: &mut AudioPipeline,
    cfg: &mut AppConfig,
    sm: &mut VoiceStateMachine,
    enroll_profile: &mut Option<EnrollmentProfile>,
    session: &mut EnrollmentSession,
    last_level_push: &mut Instant,
    session_epoch: &Arc<AtomicU64>,
    llama: &Arc<LlamaServerManager>,
    ipc: &IpcBroadcaster,
) {
    let (_agc_f, vad_f, st) = pipeline.agc.process_frame(frame);
    pipeline.vad.accept_waveform(&vad_f);
    let vad_sp = pipeline.vad.is_speech_detected();
    pipeline.vad.drain_segments();

    if last_level_push.elapsed() >= Duration::from_millis(50) {
        *last_level_push = Instant::now();
        ipc.broadcast_levels(&AudioLevelEvent {
            event: "levels",
            raw_rms: st.raw_rms,
            bars: st.bars,
            speech_active: vad_sp || st.speech_energy,
        });
    }

    if vad_sp {
        if !session.in_speech {
            session.in_speech = true;
            session.buf.clear();
            session.buf.extend_from_slice(&session.preroll);
        }
        session.silence_frames = 0;
        if session.buf.len() < 16000 * 4 {
            session.buf.extend_from_slice(frame);
        }
    } else if session.in_speech {
        if session.buf.len() < 16000 * 4 {
            session.buf.extend_from_slice(frame);
        }
        session.silence_frames += 1;
        if session.silence_frames >= 14 {
            let trimmed = enrollment::trim_speech_edges(&session.buf);
            let dur_sec = trimmed.len() as f32 / 16000.0;
            let seg_rms = compute_rms(trimmed);
            let step = session.recordings.len() + 1;
            if dur_sec < 0.35 || seg_rms < 0.00045 {
                ipc.broadcast_json(&EnrollStatusEvent {
                    event: "enroll_status",
                    active: true,
                    step,
                    total: 3,
                    hint: format!(
                        "声音偏轻或偏短，请再自然说一遍「{}」（第 {}/3 遍）",
                        cfg.wake_word, step
                    ),
                    completed: false,
                    ok: false,
                    kws_hits: 0,
                    threshold: 0.0,
                    median_rms: 0.0,
                });
            } else if dur_sec > 3.0 {
                ipc.broadcast_json(&EnrollStatusEvent {
                    event: "enroll_status",
                    active: true,
                    step,
                    total: 3,
                    hint: format!("停顿偏长，请只说「{}」（第 {}/3 遍）", cfg.wake_word, step),
                    completed: false,
                    ok: false,
                    kws_hits: 0,
                    threshold: 0.0,
                    median_rms: 0.0,
                });
            } else {
                session.recordings.push((session.buf.clone(), seg_rms));
                if session.recordings.len() < 3 {
                    let next_step = session.recordings.len() + 1;
                    ipc.broadcast_json(&EnrollStatusEvent {
                        event: "enroll_status",
                        active: true,
                        step: next_step,
                        total: 3,
                        hint: format!("很好！请再说一遍「{}」（第 {}/3 遍）", cfg.wake_word, next_step),
                        completed: false,
                        ok: true,
                        kws_hits: 0,
                        threshold: 0.0,
                        median_rms: 0.0,
                    });
                } else {
                    let mut kws_hits = 0usize;
                    for (rec_s, _) in &session.recordings {
                        pipeline.kws_wake.reset_stream();
                        let mut tmp_agc = SmoothHoldAgc::new(cfg);
                        let mut stream = rec_s.clone();
                        stream.resize(stream.len() + 8000, 0.0);
                        let mut hit = false;
                        for chunk in stream.chunks(FRAME_SAMPLES) {
                            let mut f = chunk.to_vec();
                            if f.len() < FRAME_SAMPLES {
                                f.resize(FRAME_SAMPLES, 0.0);
                            }
                            let (af, _, _) = tmp_agc.process_frame(&f);
                            if pipeline.kws_wake.accept_and_decode(&af).is_some() {
                                hit = true;
                                break;
                            }
                        }
                        if hit {
                            kws_hits += 1;
                        }
                    }
                    pipeline.kws_wake.reset_stream();

                    match EnrollmentProfile::build_from_recordings(
                        &AppConfig::enrollment_dir(),
                        &cfg.wake_word,
                        &session.recordings,
                        kws_hits,
                    ) {
                        Ok(prof) => {
                            cfg.noise_floor_gate =
                                (prof.median_raw_rms * 0.12).clamp(0.00025, 0.00045);
                            let _ = cfg.save();
                            pipeline.agc.apply_calibration(cfg);
                            let thr = prof.dtw_threshold;
                            let med = prof.median_raw_rms;
                            *enroll_profile = Some(prof);
                            let ep = session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                            sm.cancel_to_standby(ep, "enrollment_done");
                            ipc.broadcast_json(&sm.snapshot());
                            ipc.broadcast_json(&make_settings_snapshot(
                                cfg,
                                enroll_profile.as_ref(),
                                llama.is_running(),
                            ));
                            ipc.broadcast_json(&EnrollStatusEvent {
                                event: "enroll_status",
                                active: false,
                                step: 3,
                                total: 3,
                                hint: format!(
                                    "已完成 3 遍校准 · 专属声学匹配已生效（流式自检 {}/3）",
                                    kws_hits
                                ),
                                completed: true,
                                ok: true,
                                kws_hits,
                                threshold: thr,
                                median_rms: med,
                            });
                        }
                        Err(e) => {
                            session.recordings.clear();
                            ipc.broadcast_json(&EnrollStatusEvent {
                                event: "enroll_status",
                                active: true,
                                step: 1,
                                total: 3,
                                hint: format!("建库失败（{}），请重新开始第 1/3 遍", e),
                                completed: false,
                                ok: false,
                                kws_hits: 0,
                                threshold: 0.0,
                                median_rms: 0.0,
                            });
                        }
                    }
                }
            }
            session.reset_current_pass();
        }
    } else {
        session.preroll.extend_from_slice(frame);
        if session.preroll.len() > 4096 {
            let drop_n = session.preroll.len() - 4096;
            session.preroll.drain(0..drop_n);
        }
    }
}
