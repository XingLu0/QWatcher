//! 全局快捷键键位处理（M2/P2-1）。
//!
//! 已核实（tauri-plugin-global-shortcut 2.3.2，底层 global-hotkey HotKey::from_str）：
//! 解析按 `+` 切分、大小写不敏感，"Ctrl+Shift+Q"、"KeyQ"、"q"、"Digit1"、"1"、
//! "F5" 均可直接 parse；修饰键 token 接受 ctrl/shift/alt/super（及长名）。
//! 因此这里不做重归一化，仅做「能否解析」校验与显示美化。

use tauri_plugin_global_shortcut::Shortcut;

/// 校验键位串。空串 = 合法（语义为"该动作禁用快捷键"）；
/// 非空必须能被插件解析，否则设置页拒绝保存。
pub fn validate_shortcut(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true; // 禁用
    }
    t.parse::<Shortcut>().is_ok()
}

/// 键位串 -> 显示文本："Control+Shift+KeyQ" -> "Ctrl+Shift+Q"。
/// 非法串原样返回（让用户看到自己输错了什么）。
pub fn pretty_shortcut(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return "已停用".into();
    }
    if !validate_shortcut(t) {
        return t.to_string();
    }
    t.split('+')
        .filter(|p| !p.trim().is_empty())
        .map(|p| pretty_token(p.trim()))
        .collect::<Vec<_>>()
        .join("+")
}

fn pretty_token(token: &str) -> String {
    // 修饰键：长名缩写（大小写不敏感）
    let lower = token.to_lowercase();
    let short = match lower.as_str() {
        "control" | "ctrl" => "Ctrl",
        "shift" => "Shift",
        "alt" | "option" => "Alt",
        "super" | "command" | "cmd" => "Super",
        _ => "",
    };
    if !short.is_empty() {
        return short.to_string();
    }
    // 主键：KeyQ -> Q、Digit1 -> 1；F5/方向键等原样
    if let Some(k) = lower.strip_prefix("key") {
        if k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase() {
            return k.to_uppercase();
        }
    }
    if let Some(d) = lower.strip_prefix("digit") {
        if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() {
            return d.to_string();
        }
    }
    if let Some(n) = lower.strip_prefix("numpad") {
        if n.len() == 1 && n.as_bytes()[0].is_ascii_digit() {
            return format!("Num{n}");
        }
    }
    token.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_cases() {
        // 空串 = 禁用，合法
        assert!(validate_shortcut(""));
        assert!(validate_shortcut("   "));
        // 常规格式（大小写不敏感、长短名皆可）
        assert!(validate_shortcut("Ctrl+Shift+Q"));
        assert!(validate_shortcut("ctrl+shift+q"));
        assert!(validate_shortcut("Ctrl+Shift+KeyQ"));
        assert!(validate_shortcut("Alt+F5"));
        assert!(validate_shortcut("shift+1"));
        // 非法：缺主键 / 未知键 / 乱串
        assert!(!validate_shortcut("Shift+Ctrl"));
        assert!(!validate_shortcut("Ctrl+"));
        assert!(!validate_shortcut("NotAKey"));
        assert!(!validate_shortcut("Ctrl+Shift+"));
    }

    #[test]
    fn pretty_cases() {
        assert_eq!(pretty_shortcut("Ctrl+Shift+Q"), "Ctrl+Shift+Q");
        assert_eq!(pretty_shortcut("ctrl+shift+keyq"), "Ctrl+Shift+Q");
        assert_eq!(pretty_shortcut("Control+Alt+Digit1"), "Ctrl+Alt+1");
        assert_eq!(pretty_shortcut("Alt+F5"), "Alt+F5");
        assert_eq!(pretty_shortcut(""), "已停用");
        // 非法串原样展示，便于用户自查
        assert_eq!(pretty_shortcut("Bad+Key"), "Bad+Key");
    }

    #[test]
    fn combo_equivalence() {
        // 冲突检测依赖：解析后比较，大小写/长短名差异视为同一组合
        // （apply_shortcuts 以 parse 后的 Shortcut == 做重复判定）
        let a: Shortcut = "Ctrl+Shift+Q".parse().unwrap();
        let b: Shortcut = "ctrl+shift+keyq".parse().unwrap();
        let c: Shortcut = "Control+Shift+q".parse().unwrap();
        assert_eq!(a, b);
        assert_eq!(a, c);
        let d: Shortcut = "Ctrl+Alt+Q".parse().unwrap();
        assert_ne!(a, d);
    }
}
