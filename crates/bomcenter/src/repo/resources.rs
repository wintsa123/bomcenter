use crate::{
    api_types::Part,
    domain::value::{parse_engineering, parse_for_unit},
    error::AppError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Candidate {
    pub code: String,
    model: String,
    brand: String,
    package: String,
    description: String,
    pub reason: String,
    pub image: Option<String>,
}
#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Matching {
    pub code: Option<String>,
    pub source: String,
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub uploaded: bool,
}
pub fn is_code(s: &str) -> bool {
    (2..=13).contains(&s.len()) && s.starts_with('C') && s[1..].bytes().all(|x| x.is_ascii_digit())
}
fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_uppercase()
}
fn package(s: &str) -> String {
    let s = s.rsplit(':').next().unwrap_or(s);
    let s = s
        .strip_prefix("R_")
        .or_else(|| s.strip_prefix("C_"))
        .or_else(|| s.strip_prefix("L_"))
        .unwrap_or(s);
    normalized(s.split(['(', '_']).next().unwrap_or(s))
}
fn reason(p: &Part, item: &Value, candidate: &Candidate) -> &'static str {
    let pkg = package(&p.package);
    let brand = normalized(&p.manufacturer);
    let other = normalized(&candidate.brand);
    if !brand.is_empty()
        && !(brand == other
            || (brand == "ST" && other == "STMICROELECTRONICS")
            || (brand == "TI" && other == "TEXASINSTRUMENTS"))
    {
        return "厂商待核对";
    }
    if !pkg.is_empty() && pkg != package(&candidate.package) {
        return "封装待核对";
    }
    let attrs = item["attributes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let attr = |key: &str| {
        attrs
            .iter()
            .find(|a| a["attribute_name_en"] == key)
            .and_then(|a| a["attribute_value_name"].as_str())
    };
    let mut rated = false;
    for (key, name, unit) in [
        ("voltage_rating", "Voltage Rating", "V"),
        ("tolerance", "Tolerance", "%"),
    ] {
        if let Some(n) = p
            .attributes
            .iter()
            .find(|a| a.key == key)
            .and_then(|a| a.value_num)
        {
            if attr(name).and_then(|s| parse_for_unit(s, unit)) != Some(n) {
                return "电气参数待核对";
            }
            rated |= key == "voltage_rating"
                || parse_engineering(&p.value).is_some_and(|q| q.unit == "Ω");
        }
    }
    let mpn = if p.mpn.is_empty() {
        p.value.trim()
    } else {
        p.mpn.trim()
    };
    if mpn.len() >= 3 && mpn.eq_ignore_ascii_case(&candidate.model) {
        return "型号精确匹配";
    }
    if p.mpn.is_empty() && !pkg.is_empty() && rated {
        if let Some(q) = parse_engineering(&p.value) {
            if ["Capacitance", "Resistance", "Inductance"]
                .iter()
                .any(|name| {
                    attr(name).and_then(parse_engineering).is_some_and(|c| {
                        q.unit == c.unit && (q.value - c.value).abs() <= q.value.abs() * 1e-8
                    })
                })
            {
                return "规格匹配";
            }
        }
    }
    "候选"
}
// 模糊排序仅影响候选展示，不能把参数冲突或多解升级成自动匹配。
fn relevance(p: &Part, candidates: &[Candidate]) -> Vec<f64> {
    fn tokens(s: &str) -> Vec<String> {
        s.to_lowercase()
            .replace(['μ', 'µ'], "u")
            .split(|c: char| !c.is_alphanumeric() && c != '.')
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect()
    }
    fn grams(s: &str) -> std::collections::HashSet<[char; 3]> {
        let chars: Vec<_> = normalized(s).chars().collect();
        chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
    }
    let q = tokens(&format!(
        "{} {} {} {}",
        p.mpn,
        p.value,
        p.manufacturer,
        package(&p.package)
    ));
    let model = grams(if p.mpn.is_empty() { &p.value } else { &p.mpn });
    let docs: Vec<_> = candidates
        .iter()
        .map(|c| {
            tokens(&format!(
                "{} {} {} {}",
                c.model, c.brand, c.package, c.description
            ))
        })
        .collect();
    let n = docs.len().max(1) as f64;
    let avg = docs.iter().map(Vec::len).sum::<usize>() as f64 / n;
    let mut scores = vec![0.; docs.len()];
    for term in q {
        let df = docs.iter().filter(|d| d.contains(&term)).count() as f64;
        let idf = (1. + (n - df + 0.5) / (df + 0.5)).ln();
        for (i, doc) in docs.iter().enumerate() {
            let tf = doc.iter().filter(|w| **w == term).count() as f64;
            scores[i] +=
                idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * doc.len() as f64 / avg.max(1.)));
        }
    }
    for (i, c) in candidates.iter().enumerate() {
        let other = grams(&c.model);
        scores[i] += model.intersection(&other).count() as f64
            / ((model.len() * other.len()).max(1) as f64).sqrt();
    }
    scores
}
pub fn rank(p: &Part, list: Vec<Value>) -> Matching {
    let mut candidates = Vec::new();
    for item in list {
        let field = |k: &str| item[k].as_str().unwrap_or("").trim().to_string();
        let code = field("componentCode");
        if !is_code(&code) || candidates.iter().any(|c: &Candidate| c.code == code) {
            continue;
        }
        let mut c = Candidate {
            code,
            model: field("componentModelEn"),
            brand: field("componentBrandEn"),
            package: field("componentSpecificationEn"),
            description: field("describe").chars().take(160).collect(),
            image: super::images::image_url_from_item(&item),
            reason: String::new(),
        };
        c.reason = reason(p, &item, &c).into();
        candidates.push(c);
    }
    let score = |c: &Candidate| match c.reason.as_str() {
        "型号精确匹配" => 0,
        "规格匹配" => 1,
        _ => 2,
    };
    let mut sorted: Vec<_> = relevance(p, &candidates)
        .into_iter()
        .zip(candidates)
        .collect();
    sorted.sort_by(|(a, x), (b, y)| score(x).cmp(&score(y)).then_with(|| b.total_cmp(a)));
    let candidates: Vec<_> = sorted.into_iter().map(|(_, c)| c).collect();
    let best = candidates
        .first()
        .filter(|c| score(c) < 2 && candidates.get(1).is_none_or(|d| score(d) > score(c)));
    Matching {
        code: best.map(|c| c.code.clone()),
        source: best
            .map(|c| c.reason.as_str())
            .unwrap_or(if candidates.is_empty() {
                "未匹配"
            } else {
                "待确认"
            })
            .into(),
        candidates,
        uploaded: false,
    }
}

pub async fn resolve(
    pool: &PgPool,
    client: &reqwest::Client,
    id: i64,
    allow: bool,
    refresh: bool,
) -> Result<Matching, AppError> {
    let (cached, uploaded): (Option<String>, bool) =
        sqlx::query_as("SELECT resource_match,step_model IS NOT NULL FROM parts WHERE id=$1")
            .bind(id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| AppError::not_found("物料不存在"))?;
    if !refresh {
        if uploaded && cached.is_none() && !allow {
            return Ok(Matching {
                uploaded,
                source: "本地 STEP".into(),
                ..Default::default()
            });
        }
        if let Some(mut m) = cached
            .as_ref()
            .and_then(|s| serde_json::from_str::<Matching>(s).ok())
        {
            m.uploaded = uploaded;
            return Ok(m);
        }
    }
    let p = {
        let mut conn = pool.acquire().await?;
        super::parts::load_part(&mut conn, id)
            .await?
            .ok_or_else(|| AppError::not_found("物料不存在"))?
    };
    let code = p.supplier_part.trim().to_ascii_uppercase();
    let mut m = Matching {
        uploaded,
        ..Default::default()
    };
    if is_code(&code) {
        m.code = Some(code.clone());
        m.source = "原始料号".into();
        if !refresh || !allow {
            return Ok(m);
        }
    }
    let query = if !p.mpn.is_empty() {
        p.mpn.clone()
    } else if parse_engineering(&p.value).is_some() {
        let attrs = p
            .attributes
            .iter()
            .filter(|a| matches!(a.key.as_str(), "voltage_rating" | "tolerance"))
            .map(|a| a.value_text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        format!("{} {} {}", p.value, package(&p.package), attrs)
    } else {
        p.value.clone()
    };
    if !allow || query.trim().is_empty() {
        m.source = "未匹配".into();
        return Ok(m);
    }
    let list = super::images::search(client, query.trim())
        .await
        .map_err(|e| AppError::new(axum::http::StatusCode::BAD_GATEWAY, "CATALOG_OFFLINE", e))?;
    let mut result = rank(&p, list);
    result.uploaded = uploaded;
    if let Some(code) = m.code {
        result.code = Some(code);
        result.source = m.source;
    }
    store(pool, id, &result, cached.as_deref(), &p.updated_at, refresh).await?;
    Ok(result)
}
pub async fn store(
    pool: &PgPool,
    id: i64,
    result: &Matching,
    old: Option<&str>,
    version: &str,
    clear: bool,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let changed=sqlx::query("UPDATE parts SET resource_match=$1 WHERE id=$2 AND resource_match IS NOT DISTINCT FROM $3 AND updated_at=$4")
        .bind(serde_json::to_string(result).map_err(|e|AppError::internal("保存匹配",e))?).bind(id).bind(old).bind(version).execute(&mut *tx).await?.rows_affected();
    if clear && changed == 1 {
        sqlx::query("DELETE FROM part_images WHERE part_id=$1 AND source='jlc'")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if clear && changed == 0 {
        return Err(AppError::conflict("PART_CHANGED", "物料已变更，请重试"));
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn never_take_the_first_similar_part() {
        let mut part:Part=serde_json::from_value(json!({"id":1,"category_id":1,"category_name":"","value":"100nF","package":"C_0603_1608Metric","mpn":"","manufacturer":"","supplier":"","supplier_part":"","description":"","datasheet_url":"","stock_qty":0,"reserved_qty":0,"available_qty":0,"attributes":[{"attribute_id":1,"key":"voltage_rating","label":"","unit":"V","data_type":"number","value_num":16.0,"value_text":"16V"}],"usage":[],"created_at":"","updated_at":""})).unwrap();
        let item = |code: &str, v: &str| json!({"componentCode":code,"componentSpecificationEn":"0603","attributes":[{"attribute_name_en":"Voltage Rating","attribute_value_name":v},{"attribute_name_en":"Capacitance","attribute_value_name":"0.1uF"}]});
        let a = item("C11", "16V");
        assert_eq!(
            rank(&part, vec![item("C21", "25V"), a.clone()])
                .code
                .as_deref(),
            Some("C11")
        );
        assert!(rank(&part, vec![a.clone(), item("C31", "16V")])
            .code
            .is_none());
        part.mpn = "IC123".into();
        assert!(rank(&part, vec![a]).code.is_none());
        part.attributes.clear();
        let ic = json!({"componentCode":"C32","componentSpecificationEn":"0603","componentModelEn":"IC123"});
        assert_eq!(rank(&part, vec![ic.clone()]).code.as_deref(), Some("C32"));
        part.package = "0402".into();
        assert!(rank(&part, vec![ic]).code.is_none());
    }
}
