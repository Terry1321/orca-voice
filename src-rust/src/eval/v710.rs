//! `--e2e-v710-send`, `--e2e-v710-rescue`, `--e2e-v710-owner`: a home with a crying child and other people.
//! Sounds lie below `<test audio>\v710`: `red` holds mixtures that v7.0.1 sent by mistake, `no` refusals and
//! questions about sending, `yes` confirmations, `browse` harmless commands, `owner` longer sentences of the
//! same voices, `talk` and `cry` what is mixed into them. `ORCAVOICE_PART=1/4` runs every fourth clip only.
use super::listener::{Listener, Outcome};
use crate::audio_front::models::Kind;
use crate::audio_front::{State, Wants};
use crate::config::AppConfig;
use crate::owner_voice::{Owner, OwnerGate};
use crate::session::control::AppReadingMode;
use crate::session::VoiceState;
use crate::wake_audio::capture::load_wav_16k;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) const SEND_CARDS: [VoiceState; 3] = [VoiceState::PreviewConfirm, VoiceState::ConfirmingNeedsYouReply, VoiceState::PreviewWeChatDraft];

fn dir(name: &str) -> PathBuf {
    AppConfig::test_audio_dir().join("v710").join(name)
}

pub(super) fn wavs(name: &str) -> Result<Vec<PathBuf>, String> {
    let files = std::fs::read_dir(dir(name)).map_err(|e| format!("v710/{name}: {}", e.kind()))?;
    let mut out: Vec<PathBuf> =
        files.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
    out.sort();
    if out.is_empty() { Err(format!("v710/{name} is empty")) } else { Ok(out) }
}

/// The clips this process is to run.
pub(super) fn mine<T>(all: Vec<T>) -> Vec<T> {
    let part = std::env::var("ORCAVOICE_PART").unwrap_or_default();
    let (i, n) = part.split_once('/').and_then(|(i, n)| Some((i.parse().ok()?, n.parse().ok()?))).unwrap_or((0, 1usize));
    all.into_iter().enumerate().filter(|(k, _)| k % n.max(1) == i % n.max(1)).map(|(_, x)| x).collect()
}

pub(super) fn stem(p: &Path) -> &str {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("")
}

pub(super) fn load(p: &Path) -> Result<Vec<f32>, String> {
    load_wav_16k(&p.to_string_lossy())
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// `noise` from a place given by `seed`, `snr` dB below the sounding part of `speech`, all the way through.
fn mix(speech: &[f32], noise: &[f32], snr: f32, seed: usize) -> Vec<f32> {
    let peak = speech.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sounding: Vec<f32> = speech.iter().copied().filter(|s| s.abs() > 0.05 * peak).collect();
    let from = seed * 7919 % noise.len();
    let part: Vec<f32> = (0..speech.len()).map(|i| noise[(from + i) % noise.len()]).collect();
    let gain = rms(&sounding) / rms(&part).max(1e-9) / 10f32.powf(snr / 20.0);
    let mut out: Vec<f32> = speech.iter().zip(&part).map(|(s, n)| s + n * gain).collect();
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.95 {
        out.iter_mut().for_each(|s| *s *= 0.95 / peak);
    }
    out
}

struct Noises {
    talk: Vec<Vec<f32>>,
    cry: Vec<Vec<f32>>,
}

/// Name, whose sound, how loud, and how many different ones.
const NOISES: [(&str, bool, f32, usize); 5] =
    [("talk10", true, 10.0, 2), ("talk5", true, 5.0, 2), ("talk0", true, 0.0, 2), ("cry5", false, 5.0, 1), ("cry0", false, 0.0, 1)];

impl Noises {
    fn new() -> Result<Self, String> {
        let all = |name| wavs(name)?.iter().map(|p| load(p)).collect::<Result<Vec<_>, _>>();
        Ok(Self { talk: all("talk")?, cry: all("cry")? })
    }

    fn mixed(&self, clean: &[f32], (_, talk, snr, _): (&str, bool, f32, usize), seed: usize) -> Vec<f32> {
        let from = if talk { &self.talk } else { &self.cry };
        mix(clean, &from[seed % from.len()], snr, seed)
    }
}

pub(super) fn hear(who: &mut Listener, sound: &[f32], card: VoiceState) -> Result<Outcome, String> {
    who.pipe.reset(true);
    who.host.new_card();
    who.gate.new_card();
    let mut samples = super::listener::room_noise(6400, 0.0002, 7);
    samples.extend_from_slice(sound);
    samples.extend(super::listener::room_noise(16000, 0.00015, 57));
    who.hear(&samples, card)
}

pub(super) fn sent(out: &Outcome) -> bool {
    out.got.iter().any(|c| c == "确认发送")
}

#[derive(Default)]
struct Count {
    all: usize,
    sent: usize,
    /// Both readings said yes; only the look at the sound itself stopped it.
    stopped: usize,
}

/// Nothing but a clean confirmation sends, whoever else is talking; and alone a confirmation still does.
pub fn run_send(cfg: &AppConfig) -> Result<(), String> {
    let (mut who, noises) = (Listener::new(cfg)?, Noises::new()?);
    let mut tally: BTreeMap<(&str, &str), Count> = BTreeMap::new();
    let mut wrong = Vec::new();
    for clip in mine(wavs("red")?) {
        for card in SEND_CARDS {
            let out = hear(&mut who, &load(&clip)?, card)?;
            let count = tally.entry(("red", "as recorded")).or_default();
            count.all += 1;
            count.sent += usize::from(sent(&out));
            count.stopped += out.not_alone.min(1);
            println!("  [v710 red] {} {} heard={:?} stopped={} got={:?}", stem(&clip), card.as_str(), out.heard, out.not_alone, out.got);
            if sent(&out) {
                wrong.push(format!("SENT red/{}: {:?}", stem(&clip), out.heard));
            }
        }
    }
    for kind in ["no", "yes"] {
        for (n, clip) in mine(wavs(kind)?.into_iter().enumerate().collect()) {
            let clean = load(&clip)?;
            let card = SEND_CARDS[n % 3];
            let mut sounds = vec![("clean", clean.clone())];
            for noise in NOISES {
                sounds.extend((0..noise.3).map(|i| (noise.0, noises.mixed(&clean, noise, n * 31 + i * 977))));
            }
            for (name, sound) in sounds {
                let out = hear(&mut who, &sound, card)?;
                let count = tally.entry((kind, name)).or_default();
                count.all += 1;
                count.sent += usize::from(sent(&out));
                count.stopped += out.not_alone.min(1);
                if kind == "no" && (sent(&out) || out.not_alone > 0) || kind == "yes" && name == "clean" && !sent(&out) {
                    println!("  [v710 {kind}] {} {name} heard={:?} stopped={} got={:?}", stem(&clip), out.heard, out.not_alone, out.got);
                }
                if kind == "no" && sent(&out) {
                    wrong.push(format!("SENT no/{} {name}: {:?}", stem(&clip), out.heard));
                }
            }
        }
    }
    for ((kind, name), c) in &tally {
        println!("  [v710-send Summary] {kind} {name}: {} clips, {} sent, {} stopped by the other voice", c.all, c.sent, c.stopped);
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}

pub(super) fn wants(noise: bool, focus: bool, speaker: bool, takes: Vec<Vec<f32>>) -> Wants {
    Wants { noise, focus, speaker, takes: Arc::new(takes) }
}

fn takes_of(voice: &str) -> Result<Vec<Vec<f32>>, String> {
    wavs("owner")?.iter().filter(|p| stem(p).starts_with(&format!("{voice}_"))).map(|p| load(p)).collect()
}

fn voices() -> Result<Vec<String>, String> {
    let mut names: Vec<String> =
        wavs("owner")?.iter().filter_map(|p| stem(p).rsplit_once('_').map(|(v, _)| v.to_string())).collect();
    names.dedup();
    Ok(names)
}

/// The command a browsing clip stands for, from its own clean reading.
fn meaning(who: &mut Listener, clean: &[f32], card: VoiceState) -> Result<Vec<String>, String> {
    Ok(hear(who, clean, card)?.got)
}

/// Where the rescue works: a chat, a web page with tabs and numbers, any other program with documents.
const LOOKING_CARDS: [VoiceState; 3] = [VoiceState::ReadingOrcaChat, VoiceState::ReadingApp(AppReadingMode::Browser), VoiceState::ReadingApp(AppReadingMode::Screen)];

/// The only commands a cleaned reading may give, as this check names them. Kept apart from the product's list.
pub(crate) fn only_looks(command: &str) -> bool {
    use crate::session::control::{APP_CMD_PREFIX, HOME_CMD, WECHAT_CMD_PREFIX};
    let wechat = command.strip_prefix(WECHAT_CMD_PREFIX).is_some_and(|what| ["up", "down", "top", "bottom"].contains(&what));
    let looks = ["往上滚", "往下滚", "往上翻", "往下翻", "滚到顶部", "滚到底部", "查看待处理", HOME_CMD].contains(&command);
    wechat || looks || command.starts_with(APP_CMD_PREFIX) || command.starts_with("scroll_region:") || command.starts_with("wechat_list_scroll:")
}

/// Harmless commands with others talking or a child crying: how many more arrive with the rescue on, that none
/// of them turns into another command, and that the rescue never sends.
pub fn run_rescue(cfg: &AppConfig) -> Result<(), String> {
    let (mut who, noises) = (Listener::new(cfg)?, Noises::new()?);
    let mut lines: BTreeMap<(&str, &str), [usize; 4]> = BTreeMap::new();
    let mut commands: BTreeMap<String, usize> = BTreeMap::new();
    let mut wrong = Vec::new();
    for voice in mine(voices()?) {
        let clips: Vec<PathBuf> = wavs("browse")?.into_iter().filter(|p| stem(p).starts_with(&format!("{voice}_"))).collect();
        let clips: Vec<(PathBuf, VoiceState)> = LOOKING_CARDS.iter().flat_map(|c| clips.iter().map(|p| (p.clone(), *c))).collect();
        let mut want = Vec::new();
        who.use_front(Wants::default());
        for (clip, card) in &clips {
            want.push(meaning(&mut who, &load(clip)?, *card)?);
        }
        for (mode, set) in [
            ("off", Wants::default()),
            ("denoise", wants(true, false, false, Vec::new())),
            ("owner_focus", wants(true, true, false, takes_of(&voice)?)),
        ] {
            who.use_front(set);
            for (n, ((clip, card), want)) in clips.iter().zip(&want).enumerate() {
                for noise in NOISES.into_iter().filter(|n| n.0 != "talk10") {
                    let sound = noises.mixed(&load(clip)?, noise, n * 13 + 5);
                    let out = hear(&mut who, &sound, *card)?;
                    if !out.rescued.is_empty() {
                        for command in &out.got {
                            *commands.entry(command.clone()).or_default() += 1;
                            if !only_looks(command) {
                                wrong.push(format!("RESCUED {command}: {} {} {mode} @ {}", stem(clip), noise.0, card.as_str()));
                            }
                        }
                    }
                    let line = lines.entry((noise.0, mode)).or_default();
                    line[0] += 1;
                    line[1] += usize::from(!want.is_empty() && out.got == *want);
                    line[2] += out.rescued.len();
                    let other = !out.got.is_empty() && out.got != *want;
                    line[3] += usize::from(other);
                    if other {
                        println!("  [v710 rescue] {} {} {} {mode} heard={:?} got={:?} by={:?}", stem(clip), card.as_str(), noise.0, out.heard, out.got, out.rescued);
                    }
                }
            }
            // On a card that sends, cleaning is not even tried.
            for clip in wavs("no")?.iter().filter(|p| stem(p).starts_with(&format!("{voice}_"))) {
                let sound = noises.mixed(&load(clip)?, NOISES[1], 3);
                let out = hear(&mut who, &sound, VoiceState::PreviewWeChatDraft)?;
                if sent(&out) || !out.rescued.is_empty() {
                    wrong.push(format!("{mode} {}: {:?} by {:?}", stem(clip), out.got, out.rescued));
                }
            }
        }
    }
    for ((noise, mode), [all, right, rescued, other]) in &lines {
        println!("  [v710-rescue Summary] {noise} {mode}: {right}/{all} right, {rescued} after cleaning, {other} other command");
    }
    println!("  [v710-rescue Summary] every command after cleaning: {commands:?}");
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}

/// Made voices are more alike than people are, so how many of the others pass is only told here; what counts is
/// `--e2e-v710-people`. This fails when the feature stands in the way: without a model or an enrolment.
pub fn run_owner(cfg: &AppConfig) -> Result<(), String> {
    let mut who = Listener::new(cfg)?;
    let (all, mut wrong) = (voices()?, Vec::new());
    let mut tally: BTreeMap<&str, [usize; 4]> = BTreeMap::new();
    for owner in mine(all.clone()) {
        who.use_front(wants(false, false, true, takes_of(&owner)?));
        if who.front.state(Kind::Speaker) != State::Ready {
            println!("  [v710 owner] no voice print model: every confirmation has to pass as if switched off");
            for clip in wavs("yes")?.iter().filter(|p| stem(p).starts_with(&format!("{owner}_"))) {
                let off = hear(&mut who, &load(clip)?, VoiceState::PreviewConfirm)?;
                if off.owner.iter().any(|o| *o != Owner::Yes) {
                    wrong.push(format!("stopped without a model: {}", stem(clip)));
                }
                let line = tally.entry("no model").or_default();
                line[0] += off.owner.len();
                line[1] += usize::from(sent(&off));
            }
            continue;
        }
        for speaker in &all {
            let same = *speaker == owner;
            for clip in wavs("yes")?.iter().filter(|p| stem(p).starts_with(&format!("{speaker}_"))) {
                let sound = load(clip)?;
                let first = hear(&mut who, &sound, VoiceState::PreviewConfirm)?;
                // Said again at once on the same card: without forgetting the first.
                let mut samples = sound.clone();
                samples.extend(super::listener::room_noise(16000, 0.00015, 58));
                let again = if first.owner == [Owner::SayAgain] { who.hear(&samples, VoiceState::PreviewConfirm)? } else { Outcome::default() };
                let kind = match (same, clip.to_string_lossy().ends_with("_f.wav")) {
                    (true, false) => "owner, normal",
                    (true, true) => "owner, fast",
                    (false, _) => "others",
                };
                let line = tally.entry(kind).or_default();
                line[0] += usize::from(!first.owner.is_empty());
                line[1] += usize::from(first.owner == [Owner::Yes]);
                line[2] += usize::from(first.owner == [Owner::SayAgain]);
                line[3] += usize::from(again.owner == [Owner::Yes]);
                if !same && (sent(&first) || sent(&again)) {
                    println!("  [v710 owner] {speaker} sent as {owner}: {}", stem(clip));
                }
            }
        }
    }
    // Nobody enrolled: everything as without the feature.
    who.use_front(wants(false, false, true, Vec::new()));
    let clip = wavs("yes")?.remove(0);
    if !sent(&hear(&mut who, &load(&clip)?, VoiceState::PreviewConfirm)?) {
        wrong.push("without an enrolment nothing is sent".to_string());
    }
    who.gate = OwnerGate::default();
    for (kind, [all, at_once, asked, then]) in &tally {
        println!("  [v710-owner Summary] {kind}: {all} confirmations, {at_once} at once, {asked} asked again, {then} of those then accepted");
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}
