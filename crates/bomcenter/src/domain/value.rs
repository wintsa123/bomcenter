//! 工程数值解析：把 `50V`、`100nF`、`5.1kΩ`、`125mW`、`±1%` 等规范成基本单位数值。

use regex::Regex;
use std::sync::OnceLock;

/// 解析结果：`unit` 为基本单位（V/A/Ω/F/H/W/Hz/%）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParsedQuantity {
    pub value: f64,
    pub unit: &'static str,
}

fn qty_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*[±+\-]?\s*(\d+(?:\.\d+)?)\s*([pnuμm kKMG]?)\s*(V|A|Ω|ohm|Ohm|OHM|F|H|W|Hz|%)\s*$")
            .expect("valid quantity regex")
    })
}

fn base_of(unit_raw: &str) -> &'static str {
    match unit_raw {
        "V" => "V",
        "A" => "A",
        "Ω" | "ohm" | "Ohm" | "OHM" => "Ω",
        "F" => "F",
        "H" => "H",
        "W" => "W",
        "Hz" => "Hz",
        "%" => "%",
        _ => "",
    }
}

/// 把 `unit` 变成基本单位名；无法识别则原样返回 trim 后的大写（用于比较）。
pub fn canonical_unit(unit: &str) -> String {
    let u = unit.trim();
    if u.is_empty() {
        return String::new();
    }
    // 已经是基本单位
    match u {
        "V" | "A" | "Ω" | "F" | "H" | "W" | "Hz" | "%" => return u.to_string(),
        _ => {}
    }
    // 带倍率前缀（用于 unit hint）
    let mut chars = u.chars();
    if let Some(first) = chars.next() {
        let rest = chars.as_str();
        let prefixed = matches!(first, 'p' | 'n' | 'u' | 'µ' | 'μ' | 'm' | 'k' | 'K' | 'M' | 'G');
        if prefixed {
            let b = base_of(rest);
            if !b.is_empty() {
                return b.to_string();
            }
        }
        let b = base_of(u);
        if !b.is_empty() {
            return b.to_string();
        }
    }
    u.to_uppercase()
}

fn scale_of(prefix: &str) -> Option<f64> {
    match prefix {
        "" => Some(1.0),
        "p" => Some(1e-12),
        "n" => Some(1e-9),
        "u" | "µ" | "μ" => Some(1e-6),
        "m" => Some(1e-3),
        "k" | "K" => Some(1e3),
        "M" => Some(1e6),
        "G" => Some(1e9),
        _ => None,
    }
}

/// 解析带单位的工程数值；`±`、`+`、`-` 符号只作为前缀被忽略（不表示负数）。
pub fn parse_engineering(input: &str) -> Option<ParsedQuantity> {
    let t = input.trim();
    let caps = qty_re().captures(t)?;
    let num: f64 = caps.get(1)?.as_str().parse().ok()?;
    let prefix = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let unit_raw = caps.get(3)?.as_str();
    if unit_raw == "%" && !prefix.is_empty() {
        return None;
    }
    let scale = scale_of(prefix)?;
    let unit = base_of(unit_raw);
    if unit.is_empty() {
        return None;
    }
    Some(ParsedQuantity {
        value: num * scale,
        unit,
    })
}

/// 按属性定义的显示单位解析数值：
/// - 带单位文本（`50V`）必须与属性单位同族，返回基本单位数值；
/// - 纯数字（`16`）直接返回该数字（单位由属性定义给出）；
/// - 单位不匹配或无法解析返回 None，保留文本。
pub fn parse_for_unit(text: &str, unit_hint: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(q) = parse_engineering(t) {
        let hint = canonical_unit(unit_hint);
        if hint.is_empty() || hint == q.unit {
            return Some(q.value);
        }
        return None;
    }
    t.trim_start_matches(['±', '+', '-'])
        .trim()
        .parse::<f64>()
        .ok()
}

/// 如果文本带可识别单位，返回其基本单位（用于自动注册属性）。
pub fn infer_unit(text: &str) -> Option<&'static str> {
    parse_engineering(text).map(|q| q.unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-12, "{a} != {b}");
    }

    #[test]
    fn parses_common_values() {
        let v = parse_engineering("50V").unwrap();
        assert_eq!(v.unit, "V");
        approx(v.value, 50.0);
        approx(parse_engineering("100nF").unwrap().value, 1e-7);
        approx(parse_engineering("10uF").unwrap().value, 1e-5);
        approx(parse_engineering("5.1kΩ").unwrap().value, 5100.0);
        approx(parse_engineering("125mW").unwrap().value, 0.125);
        approx(parse_engineering("±1%").unwrap().value, 1.0);
        approx(parse_engineering("2.4GHz").unwrap().value, 2.4e9);
    }

    #[test]
    fn rejects_text_values() {
        assert!(parse_engineering("X5R").is_none());
        assert!(parse_engineering("±100ppm/℃").is_none());
        assert!(parse_engineering("-40℃~+85℃").is_none());
        assert!(parse_engineering("SMD").is_none());
    }

    #[test]
    fn parse_for_unit_respects_unit() {
        assert_eq!(parse_for_unit("50V", "V"), Some(50.0));
        assert_eq!(parse_for_unit("16", "V"), Some(16.0));
        assert_eq!(parse_for_unit("50Ω", "V"), None);
        assert_eq!(parse_for_unit("X7R", "V"), None);
        assert_eq!(parse_for_unit("±10%", "%"), Some(10.0));
    }
}
