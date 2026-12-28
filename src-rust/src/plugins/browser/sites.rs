//! Spoken site names. The built-in list holds public sites only; the user's own names live in
//! `%LOCALAPPDATA%\OrcaVoice\site_aliases.json` (see config/site_aliases.example.json).
use crate::host::normalize;
use crate::plugins::windows_desktop::apps::{local_config_paths, log_config_error, read_small_text};
use serde_json::Value;

const PUBLIC: &[(&[&str], &str)] = &[
    (&["百度"], "https://www.baidu.com/"),
    (&["必应", "bing"], "https://cn.bing.com/"),
    (&["谷歌", "google"], "https://www.google.com/"),
    // The others are how the recogniser spells it.
    (&["github", "gihub", "gitthub", "gthub", "dthub", "gitopub", "gitub"], "https://github.com/"),
    (&["gitee", "码云"], "https://gitee.com/"),
    (&["知乎"], "https://www.zhihu.com/"),
    (&["哔哩哔哩", "b站", "bilibili"], "https://www.bilibili.com/"),
    (&["微博"], "https://weibo.com/"),
    (&["小红书"], "https://www.xiaohongshu.com/"),
    (&["抖音"], "https://www.douyin.com/"),
    (&["豆瓣"], "https://www.douban.com/"),
    (&["淘宝"], "https://www.taobao.com/"),
    (&["京东"], "https://www.jd.com/"),
    (&["天猫"], "https://www.tmall.com/"),
    (&["qq邮箱"], "https://mail.qq.com/"),
    (&["网易邮箱", "163邮箱"], "https://mail.163.com/"),
    (&["gmail", "谷歌邮箱"], "https://mail.google.com/"),
    (&["腾讯文档"], "https://docs.qq.com/"),
    (&["飞书"], "https://www.feishu.cn/"),
    (&["语雀"], "https://www.yuque.com/"),
    (&["高德地图"], "https://www.amap.com/"),
    (&["百度地图"], "https://map.baidu.com/"),
    (&["维基百科"], "https://zh.wikipedia.org/"),
    (&["百度百科"], "https://baike.baidu.com/"),
    (&["youtube", "油管"], "https://www.youtube.com/"),
    (&["stackoverflow"], "https://stackoverflow.com/"),
];

#[derive(Debug, Clone)]
pub struct SiteBook {
    /// Normalised name and address; the user's own come first.
    names: Vec<(String, String)>,
}

impl Default for SiteBook {
    fn default() -> Self {
        let names = PUBLIC.iter().flat_map(|(names, url)| names.iter().map(|n| (normalize(n), url.to_string())));
        Self { names: names.collect() }
    }
}

fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let fits = matches!(scheme.to_lowercase().as_str(), "http" | "https")
        && !rest.is_empty()
        && url.len() <= 2000
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    fits.then(|| url.to_string())
}

/// 「example点com」 or `example.com/path`: a host with a dot and a plausible ending.
fn spoken_domain(text: &str) -> Option<String> {
    let text = text.replace(['点', '。'], ".").to_lowercase();
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let text = text.trim_matches('.');
    if let Some(url) = web_address(text) {
        return Some(url);
    }
    let host = text.split('/').next()?;
    let labels: Vec<&str> = host.split('.').collect();
    let is_label = |l: &&str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let ending = labels.last()?;
    let fits = labels.len() >= 2
        && labels.iter().all(is_label)
        && (2..=12).contains(&ending.len())
        && ending.chars().all(|c| c.is_ascii_alphabetic());
    fits.then(|| web_address(&format!("https://{text}")))?
}

impl SiteBook {
    pub fn load() -> Self {
        let mut book = Self::default();
        for path in local_config_paths("site_aliases.json") {
            match read_small_text(&path) {
                Ok(None) => continue,
                Ok(Some(text)) => {
                    if let Err(e) = book.add_json(&text) {
                        log_config_error("site_aliases", &e);
                    }
                }
                Err(e) => log_config_error("site_aliases", &e),
            }
            break;
        }
        book
    }

    /// `{"sites": {"周报": "https://example.com/weekly"}}`. Entries that are not web addresses are skipped.
    pub fn add_json(&mut self, text: &str) -> Result<(), String> {
        let root: Value = serde_json::from_str(text).map_err(|e| format!("bad_json:{:?}", e.classify()))?;
        let map = root.get("sites").and_then(Value::as_object).ok_or("missing_sites")?;
        let own = map.iter().filter_map(|(name, url)| {
            let name = normalize(name);
            let url = url.as_str().and_then(web_address)?;
            (!name.is_empty()).then_some((name, url))
        });
        let mut names: Vec<_> = own.collect();
        names.append(&mut self.names);
        self.names = names;
        Ok(())
    }

    /// A name from the lists, exactly.
    pub fn by_name(&self, spoken: &str) -> Option<&str> {
        let key = normalize(spoken);
        self.names.iter().find(|(n, _)| *n == key).map(|(_, url)| url.as_str())
    }

    pub fn resolve(&self, spoken: &str) -> Option<String> {
        self.by_name(spoken).map(str::to_string).or_else(|| spoken_domain(spoken))
    }
}
