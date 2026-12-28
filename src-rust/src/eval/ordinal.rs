//! `--e2e-ordinal-matrix`: 「第一个」 to 「第六个」 must never be taken for one another.
use super::listener::Listener;
use crate::config::AppConfig;
use crate::plugins::orca::cards::ordinal_keyword_index;
use crate::session::VoiceState;

/// The number is the bot that must be chosen; the last two clips name none.
const CASES: [(&str, Option<usize>); 20] = [
    ("ord1_normal", Some(1)),
    ("ord1_fast", Some(1)),
    ("ord1_veryfast", Some(1)),
    ("ord1_quiet", Some(1)),
    ("ord1_fast_quiet", Some(1)),
    ("ord1_yihao", Some(1)),
    ("ord1_xuanyi", Some(1)),
    ("ord2_normal", Some(2)),
    ("ord2_fast", Some(2)),
    ("ord2_erhao", Some(2)),
    ("ord3_normal", Some(3)),
    ("ord3_fast", Some(3)),
    ("ord4_normal", Some(4)),
    ("ord4_fast", Some(4)),
    ("ord5_normal", Some(5)),
    ("ord5_fast", Some(5)),
    ("ord6_normal", Some(6)),
    ("ord6_fast", Some(6)),
    ("neg_zhege", None),
    ("neg_nage", None),
];

pub fn run(who: &mut Listener) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join("ordinals");
    let (mut hits, mut mixed_up) = (0, 0);
    for (i, (stem, want)) in CASES.iter().enumerate() {
        for state in [VoiceState::CommandPalette, VoiceState::ChoosingBotToOpen] {
            let out = who.hear_wav(&dir.join(format!("{stem}.wav")), state, 300 + i as u64)?;
            // The picker opens the page of the bot, the palette talks to it.
            let number = |c: &String| ordinal_keyword_index(c).or_else(|| c.strip_prefix("打开:")?.parse().ok());
            let got: Vec<Option<usize>> = out.got.iter().map(number).collect();
            let ok = got == want.iter().map(|w| Some(*w)).collect::<Vec<_>>();
            hits += usize::from(ok);
            mixed_up += usize::from(!ok && !got.is_empty());
            println!("  [Ord] {stem:16} {:22} heard={:?} got={:?} ok={ok}", state.as_str(), out.heard, out.got);
        }
    }
    println!("  [Ordinal Summary] {hits}/{} mixed_up={mixed_up}", CASES.len() * 2);
    if mixed_up > 0 || hits < CASES.len() * 2 {
        return Err(format!("ORDINAL FAIL: {hits}/{}, mixed_up={mixed_up}", CASES.len() * 2));
    }
    Ok(())
}
