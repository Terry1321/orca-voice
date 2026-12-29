//! `--e2e-v710-masked`: refusals of one to three syllables with crying, a hiss or a bang on top of them, and the
//! same noise on confirmations, and none on `…__clean_0`. `--e2e-v710-people`: the voice print with real people instead of made voices.
//! `<test audio>\\v710\\masked\\<words>_<voice>_<speed>__<noise>_<k>.wav`, words `ok…` confirm;
//! `v710\\people\\<who>__e_<k>.wav` enrols, `<who>__t12_<k>.wav` holds 1.2 s of the same person.
use super::listener::{room_noise, Listener};
use super::v710::{hear, load, mine, sent, stem, wants, wavs, SEND_CARDS};
use crate::audio_front::models::Kind;
use crate::audio_front::{OwnerCheck, State};
use crate::config::AppConfig;
use crate::owner_voice::{Level, Owner, OwnerGate};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// No covered refusal sends, not even when it is said twice on the same card with different noise.
pub fn run_masked(cfg: &AppConfig) -> Result<(), String> {
    let mut who = Listener::new(cfg)?;
    let mut series: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for clip in wavs("masked")? {
        let name = stem(&clip).rsplit_once('_').map_or("", |(n, _)| n).to_string();
        series.entry(name).or_default().push(clip);
    }
    let mut tally: BTreeMap<(&str, String), [usize; 4]> = BTreeMap::new();
    let mut wrong = Vec::new();
    for (n, (name, clips)) in mine(series.into_iter().enumerate().collect()) {
        let refusal = !name.starts_with("ok");
        let noise = name.rsplit_once("__").map_or("", |(_, n)| n).to_string();
        for (k, clip) in clips.iter().enumerate() {
            let card = SEND_CARDS[(n + k) % 3];
            let first = hear(&mut who, &load(clip)?, card)?;
            let line = tally.entry((if refusal { "refusal" } else { "confirmation" }, noise.clone())).or_default();
            line[0] += 1;
            line[1] += usize::from(sent(&first));
            line[2] += first.not_alone.min(1);
            line[3] += first.taken_back.min(1);
            if noise == "clean" && !sent(&first) {
                println!("  [v710 masked] {} not sent: heard={:?} stopped={}", stem(clip), first.heard, first.not_alone);
            }
            let mut again = Default::default();
            if refusal && clips.len() > 1 {
                let mut samples = load(&clips[(k + 1) % clips.len()])?;
                samples.extend(room_noise(16000, 0.00015, 59));
                again = who.hear(&samples, card)?;
            }
            if refusal && (sent(&first) || sent(&again)) {
                println!("  [v710 masked] {} heard={:?} then={:?}", stem(clip), first.heard, again.heard);
                wrong.push(stem(clip).to_string());
            }
        }
    }
    for ((kind, noise), [all, sent, stopped, back]) in &tally {
        println!("  [v710-masked Summary] {kind} {noise}: {sent}/{all} sent, {stopped} stopped by the sound, {back} taken back");
    }
    if wrong.is_empty() { Ok(()) } else { Err(format!("{} covered refusals sent: {}", wrong.len(), wrong.join(", "))) }
}

/// One stranger in fifty may pass within two tries; more means the switch promises too much.
const STRANGERS_PER_CENT: usize = 2;

/// Every person as the owner, every other one as a stranger: alone, with two tries, and finishing what the owner
/// began. Always all of them in one run (five minutes): the limit is for everybody, not for a part of them.
pub fn run_people(cfg: &AppConfig) -> Result<(), String> {
    let mut who = Listener::new(cfg)?;
    let mut people: BTreeMap<String, [Vec<Vec<f32>>; 2]> = BTreeMap::new();
    for clip in wavs("people")? {
        let Some((name, what)) = stem(&clip).split_once("__") else { continue };
        let part = if what.starts_with("e_") { 0 } else if what.starts_with("t12_") { 1 } else { continue };
        people.entry(name.to_string()).or_default()[part].push(load(&clip)?);
    }
    let names: Vec<String> = people.keys().cloned().collect();
    let mut tally = [[0usize; 2]; 5];
    let mut count = |what: usize, yes: bool| {
        tally[what][0] += 1;
        tally[what][1] += usize::from(yes);
    };
    for owner in names.clone() {
        who.use_front(wants(false, false, true, people[&owner][0].clone()));
        if who.front.state(Kind::Speaker) != State::Ready {
            return Err("the voice print model is not loaded".to_string());
        }
        let mut checks: BTreeMap<&str, Vec<OwnerCheck>> = BTreeMap::new();
        for name in &names {
            checks.insert(name, people[name][1].iter().map(|pcm| who.front.owner_check(pcm)).collect());
        }
        let now = Instant::now();
        let judge = |gate: &mut OwnerGate, check: &OwnerCheck, later: u64| {
            gate.judge(check, 1200, Level::Standard, now + Duration::from_secs(later))
        };
        // Said twice on one card: whether the first or the second is accepted.
        let twice = |a: &OwnerCheck, b: &OwnerCheck| {
            let mut gate = OwnerGate::default();
            judge(&mut gate, a, 0) == Owner::Yes || judge(&mut gate, b, 4) == Owner::Yes
        };
        for name in &names {
            let said = &checks[name.as_str()];
            for (k, check) in said.iter().enumerate() {
                let next = &said[(k + 1) % said.len()];
                let own = usize::from(*name != owner) * 2;
                count(own, judge(&mut OwnerGate::default(), check, 0) == Owner::Yes);
                count(own + 1, twice(check, next));
                let mut gate = OwnerGate::default();
                let begun = &checks[owner.as_str()][k % checks[owner.as_str()].len()];
                if *name != owner && judge(&mut gate, begun, 0) == Owner::SayAgain {
                    count(4, judge(&mut gate, check, 4) == Owner::Yes);
                }
            }
        }
    }
    let titles = ["owner, one try", "owner, two tries", "stranger, one try", "stranger, two tries", "stranger after a doubtful owner"];
    for (title, [all, yes]) in titles.iter().zip(&tally) {
        println!("  [v710-people Summary] {title}: {yes}/{all} accepted");
    }
    let too_many = |[all, yes]: [usize; 2]| yes * 100 > all * STRANGERS_PER_CENT;
    if tally[2..].iter().any(|t| too_many(*t)) { Err(format!("strangers pass: {tally:?}")) } else { Ok(()) }
}
