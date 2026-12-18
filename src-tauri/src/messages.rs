//! 两个采集线程共用这里的纯内存处理，不在锁内做 COM、磁盘或窗口操作。
//! 命中数只在消息通过去重时增加。拉取快照、初次建基线以及另一通道回声都不计数。

use std::collections::{HashMap, VecDeque};

use crate::{config::AppConfig, notify_listener::NotifyItem, uia::ConversationItem, Channel};

/// 推送给前端 overlay 的新消息事件。
/// P3-9：后端直接给结构化 sender/text，前端不再二次解析（消灭 URL 误拆）。
#[derive(Clone, serde::Serialize)]
pub struct MessageEvent {
    /// 同一毫秒可以到达多条消息，时间戳和数组下标都不适合作为卡片标识。
    pub id: u64,
    pub chat: String,
    pub sender: String,
    pub text: String,
    pub at: i64,
}

/// FNV-1a 64 位哈希（P1-2：去重 key 用完整内容哈希，
/// 替代旧"内容前 20 字符"——10s 内同前缀的不同长消息不再被误吞）
fn fnv1a_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9f8c_e484_2225;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 把通知通道的"发送者：内容"全文拆成 (sender, text)（P3-9 后端结构化）。
/// 规则：只看第一个冒号，保留正文里的冒号；ASCII 冒号仅在不像 URL/时间时拆分
/// （防 "https://…"、"20:01" 被误拆出假发送者）。
fn split_sender(body: &str) -> (String, String) {
    if let Some((i, sep)) = body.match_indices(['：', ':']).next() {
        let sender = body[..i].trim();
        let text = body[i + sep.len()..].trim();
        let ambiguous = sep == ":"
            && (body[i..].starts_with("://")
                || sender.contains('.')
                || sender.chars().all(|c| c.is_ascii_digit()));
        if !sender.is_empty() && !text.is_empty() && !ambiguous && sender.chars().count() <= 30 {
            return (sender.to_string(), text.to_string());
        }
    }
    (String::new(), body.to_string())
}

/// 去重双窗口（P1-10）：同通道短窗口防连报；跨通道长窗口压制"回声"。
/// 实测场景：QQ 隐藏期间通知通道已弹过的消息，置前台后 UIA 用旧基线对比出
/// "变化"再次上报，21s 后旧的单窗口（10s）已失效导致重复弹卡。
const DEDUP_SAME_CHANNEL_MS: i64 = 10_000;
const DEDUP_CROSS_CHANNEL_MS: i64 = 600_000;

const DAY_MS: i64 = 86_400_000;

#[derive(Default)]
struct WatchList(Vec<(String, Vec<String>)>);

impl WatchList {
    fn new(entries: &[String]) -> Self {
        Self(
            entries
                .iter()
                .map(|entry| {
                    let aliases = entry
                        .split('|')
                        .map(str::trim)
                        .filter(|word| word.chars().nth(1).is_some())
                        .map(str::to_lowercase)
                        .collect();
                    (entry.clone(), aliases)
                })
                .collect(),
        )
    }

    fn matching(&self, chat: &str) -> Option<&str> {
        let name = chat.trim().to_lowercase();
        // 反向包含也至少需要两个字符，防止单字会话误中多个长词。
        name.chars().nth(1)?;
        self.0
            .iter()
            .find(|(_, aliases)| {
                aliases
                    .iter()
                    .any(|w| name.contains(w) || w.contains(&name))
            })
            .map(|(entry, _)| entry.as_str())
    }
}

#[derive(Default)]
pub struct Inbox {
    watch: WatchList,
    baseline: HashMap<String, (String, String, u32)>,
    generation: u64,
    uia_active: bool,
    notify_since: Option<i64>,
    emitted: HashMap<u64, (i64, Channel)>,
    hits: HashMap<String, VecDeque<i64>>,
    last_gc: i64,
    next_id: u64,
}

impl Inbox {
    pub fn configure(&mut self, cfg: &AppConfig, now: i64) {
        let active = !cfg.paused && cfg.uia_enabled;
        if self.uia_active != active {
            self.uia_active = active;
            self.generation += 1;
            self.baseline.clear();
        }
        if cfg.paused || !cfg.notify_enabled {
            self.notify_since = None;
        } else if self.notify_since.is_none() {
            self.notify_since = Some(now);
        }
        if !self.watch.0.iter().map(|(k, _)| k).eq(&cfg.watchlist) {
            self.watch = WatchList::new(&cfg.watchlist);
            self.baseline
                .retain(|chat, _| self.watch.matching(chat).is_some());
            self.hits.retain(|entry, _| cfg.watchlist.contains(entry));
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn notification(&mut self, n: NotifyItem, now: i64) -> Option<MessageEvent> {
        let since = self.notify_since?;
        // 在两次通知轮询之间快速暂停、恢复时，seen 集合还没来得及见到这条旧通知。
        if n.created_at.is_some_and(|t| t < since) {
            return None;
        }
        let entry = self.watch.matching(&n.chat)?.to_owned();
        let (sender, text) = split_sender(&n.body);
        let event = MessageEvent {
            id: 0,
            chat: n.chat,
            sender,
            text,
            at: now,
        };
        self.accept(entry, event, Channel::Notify)
    }

    pub fn snapshot(
        &mut self,
        generation: u64,
        items: Vec<ConversationItem>,
        now: i64,
    ) -> Vec<MessageEvent> {
        let mut out = Vec::new();
        // 慢速 COM 读取可能跨越一次暂停/恢复，作废整个旧批次。
        if !self.uia_active || generation != self.generation || self.watch.0.is_empty() {
            return out;
        }
        let mut current = HashMap::new();
        for item in items {
            let Some(entry) = self.watch.matching(&item.chat_name) else {
                continue;
            };
            let unread = item.unread.unwrap_or_default();
            if let Some((sender, preview, old_unread)) = self.baseline.get(&item.chat_name) {
                if *sender != item.sender || *preview != item.preview || unread > *old_unread {
                    let missed = unread.saturating_sub(*old_unread).saturating_sub(1);
                    let event = MessageEvent {
                        id: 0,
                        chat: item.chat_name.clone(),
                        sender: item.sender.clone(),
                        text: item.preview.clone(),
                        at: now,
                    };
                    if let Some(mut msg) = self.accept(entry.to_owned(), event, Channel::Uia) {
                        // 先按原文去重，再给卡片加说明，避免另一通道的原文重复提醒。
                        if missed > 0 {
                            msg.text.push_str(&format!("（另有 {missed} 条未展示）"));
                        }
                        out.push(msg);
                    }
                }
            }
            current.insert(item.chat_name, (item.sender, item.preview, unread));
        }
        self.baseline = current;
        out
    }

    fn accept(
        &mut self,
        entry: String,
        mut msg: MessageEvent,
        channel: Channel,
    ) -> Option<MessageEvent> {
        let now = msg.at;
        if now - self.last_gc >= 60_000 || now < self.last_gc {
            self.last_gc = now;
            self.emitted
                .retain(|_, (t, _)| (0..DEDUP_CROSS_CHANNEL_MS).contains(&(now - *t)));
            self.prune_hits(now);
        }
        // 同一个宽泛的关注词可能匹配多个群，禁止它们互相吞掉相同内容。
        let key = fnv1a_hash(&format!(
            "{}\0{}\0{}",
            msg.chat.trim().to_lowercase(),
            msg.sender.trim(),
            msg.text.trim()
        ));
        if !take_emit_slot(&mut self.emitted, key, channel, now) {
            return None;
        }
        self.hits.entry(entry).or_default().push_back(now);
        self.next_id += 1;
        msg.id = self.next_id;
        Some(msg)
    }

    fn prune_hits(&mut self, now: i64) {
        self.hits.retain(|_, times| {
            while times.front().is_some_and(|&t| t < now - DAY_MS) {
                times.pop_front();
            }
            !times.is_empty()
        });
    }

    pub fn hits(&mut self, now: i64) -> Vec<(String, u32)> {
        self.prune_hits(now);
        let mut counts: Vec<_> = self
            .hits
            .iter()
            .map(|(k, v)| (k.clone(), v.len() as u32))
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts
    }
}

/// 内容去重：同一 key 在窗口内只允许一次上报。
/// 双窗口：同通道按短窗口（连发相同内容 10s 后仍可正常上报）；
/// 跨通道按长窗口（P1-10：压制另一通道数分钟后的回声/补报）。
fn take_emit_slot(
    map: &mut HashMap<u64, (i64, Channel)>,
    key: u64,
    channel: Channel,
    now: i64,
) -> bool {
    if let Some((t, ch)) = map.get(&key) {
        let window = if *ch == channel {
            DEDUP_SAME_CHANNEL_MS
        } else {
            DEDUP_CROSS_CHANNEL_MS
        };
        if (0..window).contains(&(now - *t)) {
            return false;
        }
    }
    map.insert(key, (now, channel));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn match_watch(watchlist: &[String], chat_name: &str) -> Option<String> {
        WatchList::new(watchlist)
            .matching(chat_name)
            .map(str::to_owned)
    }

    #[test]
    fn fnv1a_hash_stable_and_discriminating() {
        assert_eq!(fnv1a_hash("abc"), fnv1a_hash("abc"));
        assert_ne!(fnv1a_hash("abc"), fnv1a_hash("abd"));
    }

    #[test]
    fn take_emit_slot_window() {
        let mut map = HashMap::new();
        assert!(take_emit_slot(
            &mut map,
            fnv1a_hash("k"),
            Channel::Notify,
            NOW
        ));
        // 同通道窗口内拒绝
        assert!(!take_emit_slot(
            &mut map,
            fnv1a_hash("k"),
            Channel::Notify,
            NOW
        ));
        // 不同 key 互不影响
        assert!(take_emit_slot(
            &mut map,
            fnv1a_hash("other"),
            Channel::Notify,
            NOW
        ));
    }

    #[test]
    fn take_emit_slot_cross_channel_suppression() {
        // P1-10 回归：通知通道弹过 21s 后（已超同通道短窗），
        // UIA 通道补报同一内容必须被跨通道长窗压制
        let mut map = HashMap::new();
        map.insert(fnv1a_hash("k"), (NOW - 21_000, Channel::Notify));
        // 同通道：已过 10s 短窗 → 允许再次上报（连发相同内容不被误吞）
        assert!(take_emit_slot(
            &mut map,
            fnv1a_hash("k"),
            Channel::Notify,
            NOW
        ));
        // 换个 key 重放同场景，验证跨通道压制
        map.insert(fnv1a_hash("k2"), (NOW - 21_000, Channel::Notify));
        assert!(!take_emit_slot(
            &mut map,
            fnv1a_hash("k2"),
            Channel::Uia,
            NOW
        ));
        // 跨通道超过长窗（10min）→ 放行（用户真的又收到一条相同消息）
        map.insert(fnv1a_hash("k3"), (NOW - 601_000, Channel::Notify));
        assert!(take_emit_slot(
            &mut map,
            fnv1a_hash("k3"),
            Channel::Uia,
            NOW
        ));
    }

    #[test]
    fn match_watch_cases() {
        let wl = vec!["开黑小队".to_string()];
        // 精确命中
        assert_eq!(match_watch(&wl, "开黑小队").as_deref(), Some("开黑小队"));
        // 子串：会话名包含关注词
        assert_eq!(
            match_watch(&wl, "[开黑小队]（五排）").as_deref(),
            Some("开黑小队")
        );
        // 反向：关注词包含会话名（用户粘贴了带后缀的完整名）
        assert_eq!(match_watch(&wl, "开黑").as_deref(), Some("开黑小队"));
        // 不相关会话
        assert_eq!(match_watch(&wl, "闲聊群"), None);
        // P1-9 回归：关注词仅出现在消息预览中不再命中（匹配只针对会话名）
        assert_eq!(match_watch(&["会议".to_string()], "摸鱼群"), None);
        // 1 字符关注词不参与匹配
        assert_eq!(match_watch(&["1".to_string()], "群123"), None);
        // P2-7：英文大小写不敏感
        let wl = vec!["Ranked Squad".to_string()];
        assert_eq!(
            match_watch(&wl, "ranked squad").as_deref(),
            Some("Ranked Squad")
        );
        assert_eq!(
            match_watch(&wl, "RANKED SQUAD（5 排）").as_deref(),
            Some("Ranked Squad")
        );
        // P2-7：「主词|别名」任一命中即算该条命中，返回整条目
        let wl = vec!["开黑小队|黑店".to_string()];
        assert_eq!(
            match_watch(&wl, "黑店2群").as_deref(),
            Some("开黑小队|黑店")
        );
        assert_eq!(
            match_watch(&wl, "开黑小队").as_deref(),
            Some("开黑小队|黑店")
        );
        // 别名里的 1 字符词不参与匹配，但主词仍可用
        let wl = vec!["开黑小队|A".to_string()];
        assert_eq!(match_watch(&wl, "开黑").as_deref(), Some("开黑小队|A"));
        assert_eq!(match_watch(&wl, "A群"), None);
        // 空关注列表 / 空会话名
        assert_eq!(match_watch(&[], "任意"), None);
        assert_eq!(match_watch(&wl, ""), None);
    }

    #[test]
    fn split_sender_cases() {
        assert_eq!(
            split_sender("张三：你好"),
            ("张三".to_string(), "你好".to_string())
        );
        assert_eq!(
            split_sender("李四: hi"),
            ("李四".to_string(), "hi".to_string())
        );
        // P3-9 回归：URL 不误拆出发送者
        assert_eq!(
            split_sender("https://example.com/a:b"),
            (String::new(), "https://example.com/a:b".to_string())
        );
        // 纯数字前缀（时间）不误拆
        assert_eq!(split_sender("20:01"), (String::new(), "20:01".to_string()));
        // 无冒号原样返回
        assert_eq!(split_sender("666"), (String::new(), "666".to_string()));
        // 空发送者（冒号开头）不拆
        assert_eq!(
            split_sender("：正文"),
            (String::new(), "：正文".to_string())
        );
    }

    fn config() -> AppConfig {
        AppConfig {
            watchlist: vec!["开黑|组队".into()],
            ..Default::default()
        }
    }

    fn item(text: &str, unread: u32) -> ConversationItem {
        ConversationItem {
            chat_name: "开黑群".into(),
            sender: "小白".into(),
            preview: text.into(),
            time: String::new(),
            raw_name: String::new(),
            unread: Some(unread),
        }
    }

    fn notification(chat: &str) -> NotifyItem {
        NotifyItem {
            chat: chat.into(),
            body: "小白：集合".into(),
            created_at: Some(NOW),
        }
    }

    #[test]
    fn count_only_delivered_cards_and_expire_after_one_day() {
        let mut inbox = Inbox::default();
        inbox.configure(&config(), NOW);
        let epoch = inbox.generation();
        for _ in 0..100 {
            assert!(inbox
                .snapshot(epoch, vec![item("旧消息", 1)], NOW)
                .is_empty());
        }
        assert!(inbox.hits(NOW).is_empty());
        let messages = inbox.snapshot(epoch, vec![item("集合", 4)], NOW);
        assert_eq!(messages[0].text, "集合（另有 2 条未展示）");
        assert!(inbox
            .notification(notification("开黑群"), NOW + 21_000)
            .is_none());
        assert_eq!(inbox.hits(NOW + 21_000), [("开黑|组队".into(), 1)]);
        assert!(inbox.hits(NOW + DAY_MS + 1).is_empty());
    }

    #[test]
    fn independent_chats_and_ids_in_same_millisecond() {
        let mut inbox = Inbox::default();
        inbox.configure(&config(), NOW);
        let a = inbox.notification(notification("开黑一群"), NOW).unwrap();
        let b = inbox.notification(notification("开黑二群"), NOW).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(inbox.hits(NOW)[0].1, 2);
        assert!(inbox.notification(notification("开"), NOW).is_none());
    }

    #[test]
    fn stale_results_cannot_cross_a_pause_or_disabled_channel() {
        let mut inbox = Inbox::default();
        let mut cfg = config();
        inbox.configure(&cfg, NOW - 10);
        let old = inbox.generation();
        inbox.snapshot(old, vec![item("之前", 0)], NOW - 10);
        cfg.paused = true;
        inbox.configure(&cfg, NOW - 1);
        assert!(inbox.notification(notification("开黑群"), NOW).is_none());
        cfg.paused = false;
        inbox.configure(&cfg, NOW + 1);
        assert!(inbox
            .notification(notification("开黑群"), NOW + 2)
            .is_none());
        assert!(inbox
            .snapshot(old, vec![item("旧读取", 1)], NOW + 2)
            .is_empty());
        let new = inbox.generation();
        assert!(inbox
            .snapshot(new, vec![item("暂停期间", 1)], NOW + 2)
            .is_empty());
        cfg.uia_enabled = false;
        cfg.notify_enabled = false;
        inbox.configure(&cfg, NOW + 3);
        assert!(inbox
            .notification(notification("开黑群"), NOW + 4)
            .is_none());
        assert!(inbox
            .snapshot(new, vec![item("停用", 2)], NOW + 4)
            .is_empty());
    }

    #[test]
    fn ambiguous_prefixes_keep_the_original_text() {
        for text in [
            ":笑",
            "备注：",
            "https://example.com/：",
            "20:01 提示：集合",
        ] {
            assert_eq!(split_sender(text), (String::new(), text.to_owned()));
        }
        assert_eq!(
            split_sender("小白: 备注：集合"),
            ("小白".into(), "备注：集合".into())
        );
    }
}
