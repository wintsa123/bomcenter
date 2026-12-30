//! 内置分类与自动归类规则。

pub const BUILTIN_CATEGORIES: [&str; 13] = [
    "电阻",
    "电容",
    "电感/变压器",
    "二极管/LED",
    "晶体管/MOS",
    "集成电路/模块",
    "连接器",
    "开关/按键",
    "晶振/振荡器",
    "传感器",
    "射频/天线",
    "保护器件",
    "机电/其他",
];

pub const DEFAULT_CATEGORY: &str = "机电/其他";

fn category_from_keywords(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    let has = |kw: &str| t.contains(kw);
    // 越具体的类别越先判断
    if has("保护") || has("tvs") || has("esd") || has("浪涌") || has("保险丝") || has("压敏") || has("气体放电") {
        return Some("保护器件");
    }
    if has("三极管") || has("mos") || has("晶体管") || has("场效应") || has("igbt") {
        return Some("晶体管/MOS");
    }
    if has("二极管") || has("led") || has("发光") {
        return Some("二极管/LED");
    }
    if has("电容") {
        return Some("电容");
    }
    if has("电阻") {
        return Some("电阻");
    }
    if has("电感") || has("变压器") || has("磁珠") || has("线圈") {
        return Some("电感/变压器");
    }
    if has("连接器") || has("端子") || has("插座") || has("排针") || has("排母") {
        return Some("连接器");
    }
    if has("开关") || has("按键") {
        return Some("开关/按键");
    }
    if has("晶振") || has("振荡") || has("晶体") {
        return Some("晶振/振荡器");
    }
    if has("传感器") {
        return Some("传感器");
    }
    if has("射频") || has("天线") {
        return Some("射频/天线");
    }
    if has("芯片")
        || has("集成电路")
        || has("模块")
        || has("mcu")
        || has("单片机")
        || has("电源管理")
        || has("稳压")
        || has("逻辑")
        || has("通信")
        || has("物联网")
        || has("dcdc")
        || has("ldo")
        || has("存储器")
    {
        return Some("集成电路/模块");
    }
    if has("机电") || has("结构") || has("电池") || has("测试点") || has("蜂鸣") {
        return Some("机电/其他");
    }
    None
}

/// 嘉立创 DEVICE tags 或显式分类列 → 内置分类。
/// 嘉立创的 tags 通常第一项是大类、后一项更具体，所以从后往前匹配。
pub fn category_from_hint(hint: &str) -> Option<&'static str> {
    let h = hint.trim();
    if h.is_empty() {
        return None;
    }
    if let Some(c) = BUILTIN_CATEGORIES.iter().find(|c| **c == h) {
        return Some(c);
    }
    category_from_keywords(h)
}

pub fn category_from_tags(tags: &[String]) -> Option<&'static str> {
    for tag in tags.iter().rev() {
        if let Some(c) = category_from_hint(tag) {
            return Some(c);
        }
    }
    None
}

/// 位号前缀 → 分类（推断不到返回 None，由调用方回落）。
pub fn category_from_designator(designator: &str) -> Option<&'static str> {
    let d = designator.trim().to_uppercase();
    if d.is_empty() {
        return None;
    }
    let prefix: String = d.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let first = prefix.chars().next()?;
    // 先匹配多字母前缀
    let multi = match prefix.as_str() {
        "LED" => Some("二极管/LED"),
        "TVS" | "ESD" | "FUSE" | "FU" => Some("保护器件"),
        "FPC" => Some("连接器"),
        "USB" => Some("连接器"),
        "CON" | "CN" | "XS" | "XP" => Some("连接器"),
        "SW" => Some("开关/按键"),
        "KEY" | "BTN" => Some("开关/按键"),
        "ANT" => Some("射频/天线"),
        "XTAL" | "OSC" => Some("晶振/振荡器"),
        "MOS" => Some("晶体管/MOS"),
        "IC" => Some("集成电路/模块"),
        "FB" => Some("电感/变压器"),
        "TP" => Some("机电/其他"),
        "BAT" | "BT" | "BZ" => Some("机电/其他"),
        "RF" => Some("连接器"),
        "RN" | "RA" | "RP" => Some("电阻"),
        "VD" | "ZD" | "DZ" => Some("二极管/LED"),
        _ => None,
    };
    if multi.is_some() {
        return multi;
    }
    match first {
        'R' => Some("电阻"),
        'C' => Some("电容"),
        'L' | 'T' => Some("电感/变压器"),
        'D' => Some("二极管/LED"),
        'Q' => Some("晶体管/MOS"),
        'U' => Some("集成电路/模块"),
        'J' | 'P' | 'X' => Some("连接器"),
        'S' | 'K' => Some("开关/按键"),
        'Y' => Some("晶振/振荡器"),
        'F' => Some("保护器件"),
        'M' | 'B' | 'H' => Some("机电/其他"),
        _ => None,
    }
}

/// 综合归类：显式分类 → 标签 → 位号 → 文本 → 默认「机电/其他」。
pub fn infer_category(
    explicit: Option<&str>,
    tags: &[String],
    designator: &str,
    text: &str,
) -> &'static str {
    if let Some(c) = explicit.and_then(category_from_hint) {
        return c;
    }
    if let Some(c) = category_from_tags(tags) {
        return c;
    }
    if let Some(c) = category_from_designator(designator) {
        return c;
    }
    if let Some(c) = category_from_keywords(text) {
        return c;
    }
    DEFAULT_CATEGORY
}

pub fn sort_index(name: &str) -> i32 {
    BUILTIN_CATEGORIES
        .iter()
        .position(|c| *c == name)
        .map(|i| (i as i32 + 1) * 10)
        .unwrap_or(500)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_map_to_specific_category() {
        let tags = vec![
            "三极管/MOS管/晶体管".to_string(),
            "静电和浪涌保护(TVS/ESD)".to_string(),
        ];
        assert_eq!(category_from_tags(&tags), Some("保护器件"));
        let tags = vec!["电容".to_string(), "贴片电容(MLCC)".to_string()];
        assert_eq!(category_from_tags(&tags), Some("电容"));
        let tags = vec!["物联网/通信模块".to_string(), "WiFi模块".to_string()];
        assert_eq!(category_from_tags(&tags), Some("集成电路/模块"));
    }

    #[test]
    fn designator_prefix_fallback() {
        assert_eq!(category_from_designator("C12"), Some("电容"));
        assert_eq!(category_from_designator("R3"), Some("电阻"));
        assert_eq!(category_from_designator("FPC1"), Some("连接器"));
        assert_eq!(category_from_designator("U4"), Some("集成电路/模块"));
        assert_eq!(category_from_designator("Y1"), Some("晶振/振荡器"));
        assert_eq!(category_from_designator("SW1"), Some("开关/按键"));
    }

    #[test]
    fn explicit_wins() {
        let tags = vec!["电容".to_string()];
        assert_eq!(infer_category(Some("电阻"), &tags, "C1", ""), "电阻");
        assert_eq!(infer_category(None, &tags, "C1", ""), "电容");
    }
}
