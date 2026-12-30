//! 位号（Designator）解析与自然排序。
//!
//! 支持 `C1,C2,C3`、`C1 C2`、`C1-C3`、`R1~R5` 等常见写法；输出统一为大写、
//! 去重且按自然顺序排列的位号列表。

use regex::Regex;
use std::cmp::Ordering;
use std::sync::OnceLock;

fn range_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^([A-Z]+)(\d+)\s*[-~–—]\s*([A-Z]*)(\d+)$").expect("valid designator range regex")
    })
}

fn split_raw(input: &str) -> Vec<String> {
    input
        .split(|c: char| {
            matches!(c, ',' | '，' | ';' | '；' | '、' | '|')
                || c.is_whitespace()
                || c == '\u{3000}'
        })
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_uppercase())
        .collect()
}

/// 解析位号字符串。返回按自然顺序排序、去重后的位号。
pub fn parse_designators(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in split_raw(input) {
        if let Some(caps) = range_re().captures(&token) {
            let prefix1 = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let start_s = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let prefix2 = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let end_s = caps.get(4).map(|m| m.as_str()).unwrap_or("");
            let same_prefix = prefix2.is_empty() || prefix2.eq_ignore_ascii_case(prefix1);
            let start = start_s.parse::<u64>().ok();
            let end = end_s.parse::<u64>().ok();
            if same_prefix {
                if let (Some(start), Some(end)) = (start, end) {
                    if start <= end && end.saturating_sub(start) <= 500 {
                        let width = if start_s.len() > 1 && start_s.starts_with('0') {
                            start_s.len()
                        } else {
                            0
                        };
                        for n in start..=end {
                            let num = if width > 0 {
                                format!("{:0width$}", n, width = width)
                            } else {
                                n.to_string()
                            };
                            out.push(format!("{}{}", prefix1, num));
                        }
                        continue;
                    }
                }
            }
        }
        out.push(token);
    }
    out.sort_by(|a, b| natural_cmp(a, b));
    out.dedup();
    out
}

/// 规范化位号：大写、展开区间、去重、自然排序，以英文逗号连接。
pub fn normalize_designators(input: &str) -> String {
    parse_designators(input).join(",")
}

pub fn count_designators(input: &str) -> usize {
    parse_designators(input).len()
}

fn natural_chunks(s: &str) -> Vec<(bool, &str)> {
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut prev_digit: Option<bool> = None;
    for (idx, ch) in s.char_indices() {
        let is_digit = ch.is_ascii_digit();
        if let Some(p) = prev_digit {
            if p != is_digit {
                chunks.push((p, &s[start..idx]));
                start = idx;
            }
        }
        prev_digit = Some(is_digit);
    }
    if start < s.len() {
        chunks.push((prev_digit.unwrap_or(false), &s[start..]));
    }
    chunks
}

/// 自然排序：`C2 < C10`，非数字段不区分 ASCII 大小写。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ca = natural_chunks(a);
    let cb = natural_chunks(b);
    for i in 0..ca.len().max(cb.len()) {
        match (ca.get(i), cb.get(i)) {
            (Some(&(da, sa)), Some(&(db, sb))) => {
                let ord = if da && db {
                    let ta = sa.trim_start_matches('0');
                    let tb = sb.trim_start_matches('0');
                    ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb))
                } else {
                    sa.to_ascii_lowercase().cmp(&sb.to_ascii_lowercase())
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => break,
        }
    }
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commas_and_spaces() {
        assert_eq!(normalize_designators(" c1, C2  c3 "), "C1,C2,C3");
        assert_eq!(normalize_designators("R1；R2、R3"), "R1,R2,R3");
    }

    #[test]
    fn expands_ranges() {
        assert_eq!(normalize_designators("C1-C3"), "C1,C2,C3");
        assert_eq!(normalize_designators("R01~R03"), "R01,R02,R03");
        assert_eq!(normalize_designators("C1-3"), "C1,C2,C3");
        assert_eq!(normalize_designators("C3-C1"), "C3-C1");
    }

    #[test]
    fn natural_order() {
        assert_eq!(normalize_designators("C10,C2,C1"), "C1,C2,C10");
        assert_eq!(normalize_designators("R19,R6,R7,R8"), "R6,R7,R8,R19");
        assert_eq!(count_designators("C1,C2,C3"), 3);
    }
}
