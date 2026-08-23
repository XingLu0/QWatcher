//! UI Automation 读取 QQ(NTQQ) 会话列表的模块。
//! 选择器依据 NTQQ 真实无障碍树（Chromium 网页内容）：
//!   Window(classname=Chrome_WidgetWin_1, 标题随活跃会话变化)
//!     └─ … ≈9 层 Chromium 视图
//!         └─ Pane name="会话列表" classname 含 "recent-contact-list"
//!             └─ Group classname 含 "recent-contact-item" × N
//!                 └─ Text: 群名 / 时间 / 发送者(以冒号结尾) / 预览…
//!
//! 全部使用 UITreeWalker(ControlView) 遍历，不使用 UIMatcher：
//! 实测 uiautomation 0.25 的 UIMatcher::depth(N) 只能到达 from 的第 N-1 层后代
//! （search 从 depth=1 起算、`depth < self.depth` 才下潜、from 自身被 is_matched 排除），
//! depth(1) 永远返回空结果。walker 遍历与 dump_tree 同机制，已在真实环境实证。
//!
//! P0-1（PRD v2.1）：末尾纯数字文本不再无条件当作未读角标——改为四级判定
//! （元数据特征 → 几何结构 → 无法确认则保留为消息文本），避免吞掉 "666"/"233"
//! 这类高频真实消息。

use serde::Serialize;
use uiautomation::types::ControlType;
use uiautomation::{UIAutomation, UIElement};

/// 未读角标节点的 classname/automation_id 特征（小写包含匹配）。
/// 依据 2026-08-22 真机 UI 树实证：QQNT 设计体系角标类名为 q-badge 族
/// （实证样本：顶栏 "+" 按钮的 "q-badge q-badge__red plus-panel-badge"）；
/// 会话项内文本节点 classname 均为空，故角标只能靠该类名族或几何位置识别。
/// QQ 改版后用设置页「导出 UI 树」重新实证，在此收紧/扩充。
const BADGE_CLASS_HINTS: [&str; 2] = ["badge", "unread"];

/// 一条会话（来自 QQ 会话列表的结构化解析结果）
#[derive(Serialize, Clone, Debug)]
pub struct ConversationItem {
    /// 群名/好友昵称
    pub chat_name: String,
    /// 发送者（可能为空）
    pub sender: String,
    /// 最后一条消息预览
    pub preview: String,
    /// 时间文本（如 "20:01"、"昨天"）
    pub time: String,
    /// 全部文本 join（不含未读角标）。仅用于调试日志：
    /// 匹配（P1-9）与 diff 基准（P1-4）均已改用结构化字段，不再使用本值。
    pub raw_name: String,
    /// 未读角标数（"3"/"99+"）；无角标或无法确认为 None
    pub unread: Option<u32>,
}

/// 会话项内收集到的一个文本节点（含判定角标所需的结构信息，P0-1）
#[derive(Clone, Debug)]
pub struct TextNode {
    /// 节点可见文本（非空）
    pub name: String,
    pub classname: String,
    pub automation_id: String,
    /// 屏幕矩形 (left, top, right, bottom)；读取失败为 None
    pub rect: Option<(i32, i32, i32, i32)>,
}

impl TextNode {
    #[cfg(test)]
    fn simple(name: &str) -> Self {
        Self {
            name: name.to_string(),
            classname: String::new(),
            automation_id: String::new(),
            rect: None,
        }
    }
}

/// classname 是否含 "recent-contact"（QQNT 会话列表/会话项独有前缀）
fn is_recent_contact(ele: &UIElement) -> bool {
    matches!(ele.get_classname(), Ok(ref c) if c.contains("recent-contact"))
}

/// DFS 遍历后代，命中 pred 早退。depth_left=可下潜层数，budget=节点预算防失控。
fn find_descendant(
    walker: &uiautomation::UITreeWalker,
    ele: &UIElement,
    pred: &dyn Fn(&UIElement) -> bool,
    depth_left: usize,
    budget: &mut i32,
) -> Option<UIElement> {
    if *budget <= 0 {
        return None;
    }
    for child in walker.get_children(ele).unwrap_or_default() {
        *budget -= 1;
        if pred(&child) {
            return Some(child);
        }
        if depth_left > 0 {
            if let Some(hit) = find_descendant(walker, &child, pred, depth_left - 1, budget) {
                return Some(hit);
            }
        }
    }
    None
}

fn element_rect(ele: &UIElement) -> Option<(i32, i32, i32, i32)> {
    ele.get_bounding_rectangle()
        .ok()
        .map(|r| (r.get_left(), r.get_top(), r.get_right(), r.get_bottom()))
}

/// DFS 收集子树内的文本节点：所有非空 Text 控件 + classname 含角标特征的非文本节点。
/// （真机实证：QQNT 会话项文本 classname 为空；未读角标走 q-badge 类名族，
/// 可能以 Group 形态出现——只收 Text 会漏掉 Group 角标，故带特征类名的节点一并收集）
fn collect_nodes(
    walker: &uiautomation::UITreeWalker,
    ele: &UIElement,
    depth_left: usize,
) -> Vec<TextNode> {
    let mut out = Vec::new();
    for child in walker.get_children(ele).unwrap_or_default() {
        let Ok(name) = child.get_name() else { continue };
        if !name.is_empty() {
            let classname = child.get_classname().unwrap_or_default();
            let is_text = matches!(child.get_control_type(), Ok(ControlType::Text));
            let meta = format!(
                "{} {}",
                classname,
                child.get_automation_id().unwrap_or_default()
            )
            .to_lowercase();
            if is_text || BADGE_CLASS_HINTS.iter().any(|h| meta.contains(h)) {
                out.push(TextNode {
                    name,
                    classname,
                    automation_id: child.get_automation_id().unwrap_or_default(),
                    rect: element_rect(&child),
                });
            }
        }
        if depth_left > 0 {
            out.extend(collect_nodes(walker, &child, depth_left - 1));
        }
    }
    out
}

/// 查找 QQ 主窗口：枚举桌面顶层窗口（walker 直连，不用 matcher），
/// 子树内含 "recent-contact" classname 者即为 QQNT 主窗口。
/// （不能用标题匹配：NTQQ 标题是"活跃会话名·…等N个会话"，随操作变化）
fn find_qq_window(
    uia: &UIAutomation,
    walker: &uiautomation::UITreeWalker,
) -> Result<UIElement, String> {
    let root = uia.get_root_element().map_err(|e| e.to_string())?;
    for w in walker.get_children(&root).unwrap_or_default() {
        let is_chrome_win = matches!(w.get_classname(), Ok(ref c) if c == "Chrome_WidgetWin_1")
            && matches!(w.get_control_type(), Ok(ControlType::Window));
        if !is_chrome_win {
            continue;
        }
        let mut budget = 2500i32;
        if find_descendant(walker, &w, &is_recent_contact, 14, &mut budget).is_some() {
            return Ok(w);
        }
    }
    Err("未找到 QQ 主窗口（请确认 QQ 已登录且主界面存在）".to_string())
}

/// 定位"会话列表" Pane（优先 Name 精确匹配，classname 兜底）
fn find_pane(walker: &uiautomation::UITreeWalker, win: &UIElement) -> Option<UIElement> {
    let pred = |e: &UIElement| {
        let name_hit = matches!(e.get_name(), Ok(ref n) if n == "会话列表");
        let class_hit = matches!(e.get_classname(), Ok(ref c) if c.contains("recent-contact-list"));
        name_hit || class_hit
    };
    let mut budget = 4000i32;
    find_descendant(walker, win, &pred, 14, &mut budget)
}

/// 全量发现：定位 QQ 主窗口并返回"会话列表" Pane
fn discover(uia: &UIAutomation) -> Result<UIElement, String> {
    let walker = uia.get_control_view_walker().map_err(|e| e.to_string())?;
    let win = find_qq_window(uia, &walker)?;
    find_pane(&walker, &win).ok_or_else(|| "找到 QQ 窗口但未定位到会话列表".to_string())
}

/// 从 pane 读取会话项（快路径：只遍历 pane 直接子级 + 项内 3 层）
fn read_from_pane(uia: &UIAutomation, pane: &UIElement) -> Result<Vec<ConversationItem>, String> {
    let walker = uia.get_control_view_walker().map_err(|e| e.to_string())?;
    // get_children 返回 Option：None（pane 失效）或空列表均视为失效，由调用方触发重新发现
    let children = walker
        .get_children(pane)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| "会话列表元素已失效".to_string())?;
    let items = children.into_iter().filter(is_recent_contact);

    let mut result = Vec::new();
    for item in items {
        let item_rect = element_rect(&item);
        // 项内 Text：群名/时间/发送者/预览（item→content→Text 共 2 层，留余量到 3）
        let nodes = collect_nodes(&walker, &item, 3);
        if nodes.is_empty() {
            continue;
        }
        result.push(parse_item_nodes(&nodes, item_rect));
    }
    if result.is_empty() {
        return Err("会话列表为空或 QQ UI 结构已变化（请用导出 UI 树功能排查）".to_string());
    }
    Ok(result)
}

/// 带 pane 缓存的读取器（轮询线程用）：
/// 缓存命中走快路径；pane 失效或首次调用时全量重新发现。
/// UIElement 为 COM 包装可长期持有；QQ 重渲染后旧指针调用报错，自动触发重发现。
pub struct ConversationReader {
    pane: Option<UIElement>,
}

impl ConversationReader {
    pub fn new() -> Self {
        Self { pane: None }
    }

    pub fn read(&mut self, uia: &UIAutomation) -> Result<Vec<ConversationItem>, String> {
        if let Some(p) = self.pane.as_ref() {
            if let Ok(v) = read_from_pane(uia, p) {
                return Ok(v);
            }
        }
        let pane = discover(uia)?;
        let v = read_from_pane(uia, &pane)?;
        self.pane = Some(pane);
        Ok(v)
    }
}

/// 判断文本是否为时间（"20:01"、"昨天"、"星期三"、"周五" 等）。
/// 原实现对 "周五"（按字节长度判定）漏判，导致跨天时间文本混入预览、
/// 触发 P1-4 要防的误报；改为按字符数限定，且长句中的相对日期词不再误判为时间。
fn is_time_text(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    if t.len() <= 6 && t.contains(':') && t.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return true;
    }
    let char_count = t.chars().count();
    // 短标签才算时间："周五"/"周三"算；"下周一起"（4 字）与长句不算
    (t.contains("昨天") || t.contains("今天") || t.contains("星期") || t.contains('周'))
        && char_count <= 3
}

/// 未读角标文本模式："3" / "99+" -> 未读数；其余返回 None（纯文本形态判断）
fn parse_badge(s: &str) -> Option<u32> {
    let t = s.trim();
    let (digits, plus) = match t.strip_suffix('+') {
        Some(d) => (d, true),
        None => (t, false),
    };
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match digits.parse::<u32>() {
        Ok(n) => Some(if plus { 99 } else { n }),
        Err(_) => None,
    }
}

/// 判定会话项末尾节点是否为未读角标（四级判定，P0-1）：
/// ① 文本本身必须像角标（"3"/"99+"），否则任何层级都不成立；
/// ② 元数据：classname/automation_id 含已知角标特征（BADGE_CLASS_HINTS）；
/// ③ 几何结构：位于会话项右侧区域且尺寸很小；
/// ④ 兜底：无法确认时**不当角标、保留为消息文本**——宁可多显示一条数字消息，
///    也不吞掉真实内容并把未读数记错（真机角标特征待导出 UI 树实证后收紧②）。
fn classify_badge(node: &TextNode, item_rect: Option<(i32, i32, i32, i32)>) -> Option<u32> {
    let count = parse_badge(&node.name)?;
    let meta = format!("{} {}", node.classname, node.automation_id).to_lowercase();
    if BADGE_CLASS_HINTS.iter().any(|h| meta.contains(h)) {
        return Some(count);
    }
    if let (Some((il, it_, ir, ib)), Some((nl, nt, nr, nb))) = (item_rect, node.rect) {
        let item_w = (ir - il).max(1);
        let item_h = (ib - it_).max(1);
        let in_right_zone = nl >= il + item_w * 6 / 10;
        let small_enough =
            (nr - nl) <= (item_w / 4).max(60) && (nb - nt) <= (item_h * 4 / 5).max(44);
        if in_right_zone && small_enough {
            return Some(count);
        }
    }
    None
}

/// 解析会话项节点：[群名, 时间, 发送者：, 预览..., 角标?] -> ConversationItem
/// （替代旧 parse_item_texts：入参升级为带结构信息的 TextNode，P0-1）
fn parse_item_nodes(
    nodes: &[TextNode],
    item_rect: Option<(i32, i32, i32, i32)>,
) -> ConversationItem {
    let mut owned: Vec<TextNode> = nodes.to_vec();
    let mut unread: Option<u32> = None;
    if owned.len() > 1 {
        if let Some(n) = classify_badge(owned.last().unwrap(), item_rect) {
            unread = Some(n);
            owned.pop();
        }
    }

    let texts: Vec<String> = owned.iter().map(|t| t.name.clone()).collect();
    let chat_name = texts.first().cloned().unwrap_or_default();
    let mut time = String::new();
    let mut sender = String::new();

    // texts[1..]：先跳过时间，再找发送者（首个以冒号结尾且较短的文本），其余为预览
    let rest = if texts.len() > 1 && is_time_text(&texts[1]) {
        time = texts[1].trim().to_string();
        &texts[2..]
    } else {
        &texts[1..]
    };

    let sender_idx = rest.iter().position(|t| {
        let trimmed = t.trim_end();
        let ends_colon = trimmed.ends_with('：') || trimmed.ends_with(':');
        ends_colon && trimmed.chars().count() <= 30
    });

    let preview_parts: Vec<&str> = match sender_idx {
        Some(i) => {
            sender = rest[i].trim_end_matches(['：', ':']).to_string();
            rest[i + 1..].iter().map(|s| s.as_str()).collect()
        }
        None => rest.iter().map(|s| s.as_str()).collect(),
    };

    ConversationItem {
        chat_name,
        sender,
        preview: preview_parts.join(""),
        time,
        raw_name: texts.join(" "),
        unread,
    }
}

/// 读取会话列表（每次全量发现，供手动扫描/调试命令在独立线程调用）
pub fn read_conversations() -> Result<Vec<ConversationItem>, String> {
    let uia = UIAutomation::new().map_err(|e| e.to_string())?;
    let pane = discover(&uia)?;
    read_from_pane(&uia, &pane)
}

/// dump 树节点（调试用）
#[derive(Serialize, Debug)]
struct NodeInfo {
    depth: usize,
    control_type: String,
    classname: String,
    name: String,
}

/// 导出无障碍树 JSON（调试用）。
/// 范围：仅 QQ 主窗口子树（cap 3000 节点）；
/// 找不到 QQ 时只输出顶层窗口摘要 + 提示，避免导出整个桌面。
pub fn dump_tree(max_depth: usize, max_children: usize) -> Result<String, String> {
    let uia = UIAutomation::new().map_err(|e| e.to_string())?;
    let walker = uia.get_control_view_walker().map_err(|e| e.to_string())?;

    match find_qq_window(&uia, &walker) {
        Ok(win) => {
            let mut out = Vec::new();
            let mut visited = 0usize;
            walk_dump(
                &walker,
                &win,
                0,
                max_depth,
                max_children,
                &mut visited,
                &mut out,
            );
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
        }
        Err(e) => {
            // 未找到 QQ：只列顶层窗口摘要，帮助确认 QQ 窗口是否暴露
            let root = uia.get_root_element().map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for w in walker
                .get_children(&root)
                .unwrap_or_default()
                .into_iter()
                .take(40)
            {
                out.push(NodeInfo {
                    depth: 0,
                    control_type: w
                        .get_control_type()
                        .map(|t| format!("{t:?}"))
                        .unwrap_or_default(),
                    classname: w.get_classname().unwrap_or_default(),
                    name: w.get_name().unwrap_or_default(),
                });
            }
            let mut obj = serde_json::Map::new();
            obj.insert("error".into(), serde_json::json!(e));
            obj.insert(
                "hint".into(),
                serde_json::json!("未找到 QQ 主窗口，以下为当前顶层窗口摘要（classname/name）"),
            );
            obj.insert("windows".into(), serde_json::json!(out));
            serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())
        }
    }
}

fn walk_dump(
    walker: &uiautomation::UITreeWalker,
    ele: &UIElement,
    depth: usize,
    max_depth: usize,
    max_children: usize,
    visited: &mut usize,
    out: &mut Vec<NodeInfo>,
) {
    if depth > max_depth || *visited > 3000 {
        return;
    }
    *visited += 1;
    out.push(NodeInfo {
        depth,
        control_type: ele
            .get_control_type()
            .map(|t| format!("{t:?}"))
            .unwrap_or_else(|_| "Unknown".into()),
        classname: ele.get_classname().unwrap_or_default(),
        name: ele.get_name().unwrap_or_default(),
    });
    let children = walker.get_children(ele).unwrap_or_default();
    for child in children.into_iter().take(max_children) {
        walk_dump(
            walker,
            &child,
            depth + 1,
            max_depth,
            max_children,
            visited,
            out,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_badge_patterns() {
        assert_eq!(parse_badge("3"), Some(3));
        assert_eq!(parse_badge("99+"), Some(99));
        assert_eq!(parse_badge(" 12 "), Some(12));
        assert_eq!(parse_badge(""), None);
        assert_eq!(parse_badge("abc"), None);
        assert_eq!(parse_badge("1000+"), None); // 超 3 位不是角标形态
    }

    #[test]
    fn is_time_text_cases() {
        assert!(is_time_text("20:01"));
        assert!(is_time_text("昨天"));
        assert!(is_time_text("星期三"));
        assert!(is_time_text("周五"));
        assert!(!is_time_text(""));
        assert!(!is_time_text("开黑小队"));
        assert!(!is_time_text("下周一起")); // 4 字，不是时间标签
        assert!(!is_time_text("星期天聚会的照片发我")); // 长句中的相对日期词不算时间
    }

    #[test]
    fn parse_standard_item() {
        let nodes = vec![
            TextNode::simple("开黑小队"),
            TextNode::simple("20:01"),
            TextNode::simple("张三："),
            TextNode::simple("今晚八点集合"),
            TextNode::simple("3"),
        ];
        // 末尾纯数字但无元数据/几何佐证 → 保留为消息（P0-1 核心）
        let item = parse_item_nodes(&nodes, None);
        assert_eq!(item.chat_name, "开黑小队");
        assert_eq!(item.time, "20:01");
        assert_eq!(item.sender, "张三");
        assert_eq!(item.preview, "今晚八点集合3"); // 数字留在预览，不被吞
        assert_eq!(item.unread, None);
    }

    #[test]
    fn parse_badge_with_metadata_hint() {
        let mut badge = TextNode::simple("3");
        badge.classname = "recent-contact-item__unreadBadge".into();
        let nodes = vec![
            TextNode::simple("开黑小队"),
            TextNode::simple("20:01"),
            TextNode::simple("张三："),
            TextNode::simple("今晚八点集合"),
            badge,
        ];
        let item = parse_item_nodes(&nodes, None);
        assert_eq!(item.unread, Some(3));
        assert_eq!(item.preview, "今晚八点集合");
    }

    #[test]
    fn parse_badge_by_geometry() {
        // 无元数据，但节点位于项右侧且很小 → 几何层级判为角标
        let mut badge = TextNode::simple("5");
        badge.rect = Some((280, 10, 296, 26));
        let nodes = vec![
            TextNode::simple("开黑小队"),
            TextNode::simple("20:01"),
            TextNode::simple("张三："),
            TextNode::simple("今晚八点集合"),
            badge,
        ];
        let item = parse_item_nodes(&nodes, Some((0, 0, 300, 60)));
        assert_eq!(item.unread, Some(5));
        assert_eq!(item.preview, "今晚八点集合");
    }

    #[test]
    fn parse_numeric_message_kept() {
        // "666" 作为最后一条消息：无元数据无几何 → 必须保留（回归 P0-1）
        let nodes = vec![
            TextNode::simple("摸鱼群"),
            TextNode::simple("20:01"),
            TextNode::simple("李四："),
            TextNode::simple("这波操作"),
            TextNode::simple("666"),
        ];
        let item = parse_item_nodes(&nodes, None);
        assert_eq!(item.unread, None);
        assert_eq!(item.preview, "这波操作666");
    }

    #[test]
    fn parse_no_sender_and_no_time() {
        let nodes = vec![TextNode::simple("好友"), TextNode::simple("在吗")];
        let item = parse_item_nodes(&nodes, None);
        assert_eq!(item.chat_name, "好友");
        assert_eq!(item.sender, "");
        assert_eq!(item.preview, "在吗");
        assert_eq!(item.time, "");
    }

    #[test]
    fn parse_plus_badge_capped() {
        let mut badge = TextNode::simple("99+");
        badge.classname = "x-unread".into();
        let nodes = vec![TextNode::simple("群"), TextNode::simple("a"), badge];
        let item = parse_item_nodes(&nodes, None);
        assert_eq!(item.unread, Some(99));
        assert_eq!(item.preview, "a");
    }
}
