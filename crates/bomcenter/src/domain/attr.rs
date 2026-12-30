//! 属性键规范化、内置属性、从描述/数值文本中保守推断属性。

use crate::domain::value::{infer_unit, parse_engineering, parse_for_unit};
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrSpec {
    pub key: String,
    pub label: String,
    /// Some("number") / Some("text") 表示内置已知属性；None 表示未知属性，需要按样本值推断
    pub data_type: Option<&'static str>,
    pub unit: Option<&'static str>,
    pub sort_order: i32,
}

impl AttrSpec {
    pub fn is_known(&self) -> bool {
        self.data_type.is_some()
    }
}

fn norm(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn fnv1a_hex(input: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

fn slugify(label: &str) -> String {
    let mut out = String::new();
    let mut last_us = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_us = false;
        } else if !last_us && !out.is_empty() {
            out.push('_');
            last_us = true;
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() || !out.chars().any(|c| c.is_ascii_alphabetic()) {
        return format!("a_{}", fnv1a_hex(label.trim()));
    }
    let mut key = if out.as_bytes()[0].is_ascii_digit() {
        format!("a_{}", out)
    } else {
        out
    };
    if key.len() > 64 {
        let prefix: String = key.chars().take(52).collect();
        key = format!("{}_{}", prefix.trim_end_matches('_'), fnv1a_hex(label.trim()));
    }
    key
}

fn known(key: &'static str) -> AttrSpec {
    let (label, data_type, unit, sort_order): (&'static str, &'static str, &'static str, i32) =
        match key {
            "voltage_rating" => ("耐压", "number", "V", 10),
            "tolerance" => ("容差", "number", "%", 20),
            "tempco" => ("温度系数", "text", "", 30),
            "power" => ("功率", "number", "W", 40),
            "operating_temp" => ("工作温度", "text", "", 50),
            "rated_voltage_max" => ("最大额定电压", "number", "V", 60),
            "rated_current" => ("额定电流", "number", "A", 70),
            "impedance" => ("阻抗", "number", "Ω", 80),
            _ => ("", "text", "", 500),
        };
    AttrSpec {
        key: key.to_string(),
        label: label.to_string(),
        data_type: Some(data_type),
        unit: Some(unit),
        sort_order,
    }
}

/// 内置属性定义。属性管理页默认展示这些。
pub fn builtin_specs() -> Vec<AttrSpec> {
    [
        "voltage_rating",
        "tolerance",
        "tempco",
        "power",
        "operating_temp",
        "rated_voltage_max",
        "rated_current",
        "impedance",
    ]
    .into_iter()
    .map(known)
    .collect()
}

/// 把任意属性名（中文/英文/已规范化的 key）映射为属性规格。
pub fn attr_spec(label: &str) -> AttrSpec {
    let n = norm(label);
    let canonical = match n.as_str() {
        "voltagerating" | "ratedvoltage" | "额定电压" | "耐压" | "工作电压" | "额定工作电压" => {
            Some("voltage_rating")
        }
        "tolerance" | "精度" | "容差" | "误差" => Some("tolerance"),
        "temperaturecoefficient" | "tempco" | "温度系数" | "温漂" | "温度系数温漂" => Some("tempco"),
        "powerwatts" | "power" | "功率" | "额定功率" => Some("power"),
        "operatingtemperature" | "operatingtemperaturerange" | "operatingtemp" | "工作温度"
        | "工作温度范围" => Some("operating_temp"),
        "ratedvoltagemax" | "最大额定电压" | "额定电压max" => Some("rated_voltage_max"),
        "ratedcurrent" | "额定电流" => Some("rated_current"),
        "impedance" | "阻抗" => Some("impedance"),
        _ => None,
    };
    if let Some(k) = canonical {
        return known(k);
    }
    let display = label.trim();
    AttrSpec {
        key: slugify(display),
        label: display.to_string(),
        data_type: None,
        unit: None,
        sort_order: 500,
    }
}

/// 为一组属性定义猜测数值化条件：内置数值属性使用其单位；未知属性只有在值可识别出单位时
/// 才建议变成 number。
pub fn suggest_data_type(spec: &AttrSpec, sample_value: &str) -> (&'static str, String) {
    if let Some(dt) = spec.data_type {
        return (dt, spec.unit.unwrap_or("").to_string());
    }
    if let Some(unit) = infer_unit(sample_value) {
        return ("number", unit.to_string());
    }
    let t = sample_value.trim().trim_start_matches(['±', '+', '-']).trim();
    if t.parse::<f64>().is_ok() {
        return ("number", String::new());
    }
    ("text", String::new())
}

/// 计算属性值对应的数值（用于筛选）；文本属性返回 None。
pub fn compute_value_num(value_text: &str, data_type: &str, unit: &str) -> Option<f64> {
    if data_type != "number" {
        return None;
    }
    parse_for_unit(value_text, unit)
}

fn boundary_ok(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    let bad = |c: Option<char>| {
        c.map(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
            .unwrap_or(false)
    };
    !bad(before) && !bad(after)
}

fn find_quantity(text: &str, re: &Regex) -> Option<(usize, usize, String)> {
    for caps in re.captures_iter(text) {
        let m = caps.get(0)?;
        if boundary_ok(text, m.start(), m.end()) {
            return Some((m.start(), m.end(), m.as_str().trim().to_string()));
        }
    }
    None
}

/// 从 `Value` / `Description` 文本保守抽取：耐压、容差、功率、温度系数（介质代码）。
/// 仅作为缺失属性的补充，调用方不得覆盖已存在属性。
pub fn extract_from_text(text: &str) -> Vec<(AttrSpec, String)> {
    let mut out: Vec<(AttrSpec, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |spec: AttrSpec, value: String| {
        if !value.trim().is_empty() && seen.insert(spec.key.clone()) {
            out.push((spec, value.trim().to_string()));
        }
    };

    static VOLT: OnceLock<Regex> = OnceLock::new();
    let volt_re = VOLT.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(kV|mV|V)").unwrap());
    if let Some((_, _, v)) = find_quantity(text, volt_re) {
        // 纯数字 + V 统一成 X V 形式由原文本保留
        push(known("voltage_rating"), v);
    }

    static TOL: OnceLock<Regex> = OnceLock::new();
    let tol_re = TOL.get_or_init(|| Regex::new(r"(±\s*\d+(?:\.\d+)?\s*%|\d+(?:\.\d+)?\s*%)").unwrap());
    if let Some((_, _, v)) = find_quantity(text, tol_re) {
        push(known("tolerance"), v);
    }

    static POW: OnceLock<Regex> = OnceLock::new();
    let pow_re = POW.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(kW|mW|W)").unwrap());
    if let Some((_, _, v)) = find_quantity(text, pow_re) {
        push(known("power"), v);
    }

    static TEMPCO: OnceLock<Regex> = OnceLock::new();
    let tc_re = TEMPCO.get_or_init(|| {
        Regex::new(r"(?i)(X5R|X7R|X7S|X6S|X5R|Y5V|NP0|C0G|NPO)").unwrap()
    });
    for caps in tc_re.captures_iter(text) {
        if let Some(m) = caps.get(1) {
            if boundary_ok(text, m.start(), m.end()) {
                push(known("tempco"), m.as_str().to_uppercase());
                break;
            }
        }
    }
    out
}

/// 从嘉立创 `Description`（`容值:10uF;精度:±10%;额定电压:50V;温度系数:X5R;`）
/// 中抽取已知属性键值。
pub fn extract_from_description(description: &str) -> Vec<(AttrSpec, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in description.split([';', '；']) {
        let Some((k, v)) = part.split_once(':').or_else(|| part.split_once('：')) else {
            continue;
        };
        let key_raw = k.trim();
        let value = v.trim();
        if key_raw.is_empty() || value.is_empty() || matches!(value, "-" | "—" | "--" | "N/A") {
            continue;
        }
        let spec = attr_spec(key_raw);
        if !spec.is_known() {
            continue;
        }
        if seen.insert(spec.key.clone()) {
            out.push((spec, value.to_string()));
        }
    }
    out
}

/// 仅解析单个数值，用于批量重算数值属性。
pub fn numeric_for(value_text: &str, data_type: &str, unit: &str) -> Option<f64> {
    if data_type != "number" {
        return None;
    }
    if let Some(q) = parse_engineering(value_text) {
        let hint = crate::domain::value::canonical_unit(unit);
        if hint.is_empty() || hint == q.unit {
            return Some(q.value);
        }
        return None;
    }
    value_text
        .trim()
        .trim_start_matches(['±', '+', '-'])
        .trim()
        .parse::<f64>()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_keys() {
        assert_eq!(attr_spec("Voltage Rating").key, "voltage_rating");
        assert_eq!(attr_spec("工作电压").key, "voltage_rating");
        assert_eq!(attr_spec("Power(Watts)").key, "power");
        assert_eq!(attr_spec("Operating Temperature Range").key, "operating_temp");
        assert_eq!(attr_spec("Rated Voltage (Max)").key, "rated_voltage_max");
        assert_eq!(attr_spec("精度").key, "tolerance");
        assert_eq!(attr_spec("Impedance").key, "impedance");
        assert_eq!(attr_spec("Connector Type").key, "connector_type");
    }

    #[test]
    fn description_pairs() {
        let pairs = extract_from_description(
            "电阻类型:厚膜电阻;阻值:453kΩ;精度:±1%;功率:125mW;工作电压:150V;温度系数:±100ppm/℃;",
        );
        let map: std::collections::HashMap<_, _> = pairs
            .iter()
            .map(|(s, v)| (s.key.clone(), v.clone()))
            .collect();
        assert_eq!(map.get("tolerance").unwrap(), "±1%");
        assert_eq!(map.get("power").unwrap(), "125mW");
        assert_eq!(map.get("voltage_rating").unwrap(), "150V");
        assert_eq!(map.get("tempco").unwrap(), "±100ppm/℃");
    }

    #[test]
    fn text_extraction() {
        let pairs = extract_from_text("10uF 50V X7R ±10% 0805");
        let map: std::collections::HashMap<_, _> = pairs
            .iter()
            .map(|(s, v)| (s.key.clone(), v.clone()))
            .collect();
        assert_eq!(map.get("voltage_rating").unwrap(), "50V");
        assert_eq!(map.get("tolerance").unwrap(), "±10%");
        assert_eq!(map.get("tempco").unwrap(), "X7R");
        // 0805 不应被识别为功率
        assert!(!map.contains_key("power"));
    }

    #[test]
    fn no_false_power_from_mpn_like_text() {
        let pairs = extract_from_text("0805W8F5101T5E");
        assert!(pairs.is_empty(), "{:?}", pairs);
    }

    #[test]
    fn numeric_units() {
        assert_eq!(compute_value_num("50V", "number", "V"), Some(50.0));
        assert_eq!(compute_value_num("±10%", "number", "%"), Some(10.0));
        assert_eq!(compute_value_num("X5R", "text", ""), None);
    }
}
