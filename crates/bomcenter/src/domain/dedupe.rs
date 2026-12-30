//! 物料身份与去重键。

/// 规范化空白：trim + 内部连续空白折叠成一个空格。
pub fn normalize_text(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn key_part(s: &str) -> String {
    normalize_text(s).to_lowercase()
}

/// 立创料号规范化：去空白、转大写。
pub fn normalize_supplier_part(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase()
}

/// 去重键规则（详见 docs/DATA_MODEL.md）：
/// 1. 立创料号非空：`lcsc:<C号>`
/// 2. MPN 非空：`mpn:<mpn>|<封装>`
/// 3. value 非空：`val:<value>|<封装>|<品牌>|<分类>`
/// 4. 否则生成临时唯一键 `tmp:<uuid>`（不参与重复合并）。
pub fn dedupe_key(
    value: &str,
    package: &str,
    mpn: &str,
    manufacturer: &str,
    supplier_part: &str,
    category_id: i64,
) -> String {
    let lcsc = normalize_supplier_part(supplier_part);
    if !lcsc.is_empty() {
        return format!("lcsc:{}", lcsc);
    }
    let mpn_n = key_part(mpn);
    if !mpn_n.is_empty() {
        return format!("mpn:{}|{}", mpn_n, key_part(package));
    }
    let value_n = key_part(value);
    if !value_n.is_empty() {
        return format!(
            "val:{}|{}|{}|{}",
            value_n,
            key_part(package),
            key_part(manufacturer),
            category_id
        );
    }
    format!("tmp:{}", uuid::Uuid::new_v4())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcsc_wins() {
        assert_eq!(
            dedupe_key("10uF", "0805", "HGC", "华瓷", " c22367830 ", 2),
            "lcsc:C22367830"
        );
    }

    #[test]
    fn mpn_next() {
        assert_eq!(
            dedupe_key("10uF", "0805", "HGC0805", "华瓷", "", 2),
            "mpn:hgc0805|0805"
        );
    }

    #[test]
    fn value_fallback() {
        assert_eq!(
            dedupe_key("10uF", "0805", "", "华瓷", "", 2),
            "val:10uf|0805|华瓷|2"
        );
    }

    #[test]
    fn tmp_when_empty() {
        assert!(dedupe_key("", "", "", "", "", 13).starts_with("tmp:"));
    }
}
