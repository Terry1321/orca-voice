//! Command line checks that run recorded sound through the production microphone layer, recogniser,
//! planner and policy gate. Nothing is ever clicked, typed or sent.
pub mod app_switch;
pub mod asr_dir;
pub mod chaos;
pub mod gate1;
pub mod listener;
pub mod ordinal;
pub mod v631;
pub mod v700;
pub mod v701;
pub mod v701_yue;
pub mod v710;
pub mod v710_masked;

use crate::config::AppConfig;
use crate::plugins::orca::cli::BotEntry;

pub fn default_eval_bots(cfg: &AppConfig) -> Vec<BotEntry> {
    let raw = vec![
        ("1", "主助理", "本机日常配置", None, "本机"),
        ("2", "OpsBot", "自动化运维部署", Some("Remote-Server"), "Remote-Server"),
        ("3", "研究助手", "技术调研与复盘", Some("Workstation-B"), "Workstation-B"),
        ("4", "运维助手", "环境监控与巡检", Some("Workstation-B"), "Workstation-B"),
        ("5", "开发助手", "研发任务推进", Some("Workstation-B"), "Workstation-B"),
        ("6", "助理", "轻量日常事务", Some("Workstation-B"), "Workstation-B"),
    ];
    raw.into_iter()
        .enumerate()
        .map(|(i, (id, name, spec, srv, loc))| BotEntry {
            index: i + 1,
            id: id.to_string(),
            name: name.to_string(),
            specialty: spec.to_string(),
            server_on: srv.map(|s| s.to_string()),
            location_label: loc.to_string(),
            high_risk: cfg.is_high_risk(name),
        })
        .collect()
}
