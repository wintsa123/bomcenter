//! 嘉立创的 IMAGE 目录可能只有部分 PCB 缩略图。按文档补齐缺图。
use super::jlc::{ExtractedAsset, MAX_ASSETS_TOTAL_BYTES, MAX_ASSET_BYTES, MAX_ASSET_COUNT};
use serde_json::Value;
use std::fmt::Write;

pub fn missing(
    model: &Value,
    existing: &[(String, String)],
    mut bytes: usize,
    count: usize,
) -> Vec<ExtractedAsset> {
    let mut result = Vec::new();
    let others = model["other_boards"].as_array().into_iter().flatten();
    for (i, m) in std::iter::once(model).chain(others).enumerate() {
        if count + result.len() >= MAX_ASSET_COUNT {
            break;
        }
        let id = m["doc_uuid"].as_str().unwrap_or_default();
        let name = m["name"].as_str().unwrap_or_default().trim();
        if existing.iter().any(|(uuid, title)| {
            if id.is_empty() {
                title == name
            } else {
                uuid.eq_ignore_ascii_case(id)
            }
        }) {
            continue;
        }
        let Some(data) = render(m) else { continue };
        if bytes + data.len() > MAX_ASSETS_TOTAL_BYTES {
            continue;
        }
        bytes += data.len();
        result.push(ExtractedAsset {
            key: format!("board-{i}.svg"),
            kind: "pcb".into(),
            name: if name.is_empty() {
                format!("PCB {}", i + 1)
            } else {
                name.into()
            },
            doc_uuid: if id.is_empty() {
                format!("board-{i}")
            } else {
                id.into()
            },
            mime: "image/svg+xml".into(),
            width: None,
            height: None,
            data,
        });
    }
    result
}

fn render(m: &Value) -> Option<Vec<u8>> {
    let board = &m["board"];
    let w = board["width"].as_f64()?;
    let h = board["height"].as_f64()?;
    let offsets = m["offsets"].as_array();
    let last = offsets.and_then(|a| a.last());
    let w = w + last.and_then(|p|p[0].as_f64()).unwrap_or(0.);
    let h = h + last.and_then(|p|p[1].as_f64()).unwrap_or(0.);
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{}" height="{}"><g transform="translate(0 {h}) scale(1 -1)"><g id="unit"><polygon fill="#125941" points=""##,
        w * 20.,
        h * 20.
    );
    for p in board["outline"].as_array()? {
        write!(svg, "{:.3},{:.3} ", p[0].as_f64()?, p[1].as_f64()?).ok()?;
    }
    svg.push_str("\"/>");
    for t in m["traces"].as_array().into_iter().flatten() {
        if svg.len() > MAX_ASSET_BYTES / 2 {
            break;
        }
        let color = match t[5].as_f64()? as i32 {
            1 => "#348860",
            3 => "#e4f0df",
            _ => continue,
        };
        write!(
            svg,
            r#"<path stroke="{color}" stroke-width="{}" d="M{:.3} {:.3}L{:.3} {:.3}"/>"#,
            t[4].as_f64()?,
            t[0].as_f64()?,
            t[1].as_f64()?,
            t[2].as_f64()?,
            t[3].as_f64()?
        )
        .ok()?;
    }
    for p in m["pads"].as_array().into_iter().flatten() {
        if svg.len() > MAX_ASSET_BYTES * 9 / 10 {
            break;
        }
        if !matches!(p[6].as_f64()? as i32, 0 | 1 | 12) {
            continue;
        }
        let (x, y, a, b, r, d) = (
            p[0].as_f64()?,
            p[1].as_f64()?,
            p[2].as_f64()?,
            p[3].as_f64()?,
            p[4].as_f64()?,
            p[5].as_f64()?,
        );
        write!(svg,r##"<rect transform="translate({x:.3} {y:.3}) rotate({r})" x="{}" y="{}" width="{a}" height="{b}" rx="{}" fill="#edc778"/>"##,-a/2.,-b/2.,if d>0.{a/2.}else{0.08}).ok()?;
        if d > 0. {
            write!(
                svg,
                r##"<circle cx="{x:.3}" cy="{y:.3}" r="{}" fill="#142229"/>"##,
                d / 2.
            )
            .ok()?;
        }
    }
    for c in m["components"].as_array().into_iter().flatten() {
        if svg.len() > MAX_ASSET_BYTES - 512 {
            break;
        }
        if c["side"] == "bottom" {
            continue;
        }
        let label: String = c["designator"]
            .as_str()?
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(20)
            .collect();
        write!(svg,r##"<text x="{}" y="{}" transform="scale(1 -1)" text-anchor="middle" fill="white" font-family="sans-serif" font-size=".65">{label}</text>"##,c["x"].as_f64()?,-c["y"].as_f64()?).ok()?;
    }
    svg.push_str("</g>");
    for offset in offsets.into_iter().flatten().skip(1) {
        write!(svg,r##"<use href="#unit" x="{}" y="{}"/>"##,offset[0].as_f64()?,offset[1].as_f64()?).ok()?;
    }
    svg.push_str("</g></svg>");
    (svg.len() <= MAX_ASSET_BYTES).then(|| svg.into_bytes())
}
