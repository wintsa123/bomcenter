//! 没有内置预览的嘉立创图页。只输出固定 SVG 元素，输入文本始终转义。
use super::jlc::{ExtractedAsset, MAX_ASSETS_TOTAL_BYTES, MAX_ASSET_BYTES, MAX_ASSET_COUNT};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};

#[derive(Default)]
struct Page {
    id: String,
    title: String,
    body: String,
    bounds: Option<[f64; 4]>,
    symbols: Vec<(String, f64, f64, f64, i32)>,
}
impl Page {
    fn point(&mut self, x: f64, y: f64) {
        let b = self.bounds.get_or_insert([x, y, x, y]);
        b[0] = b[0].min(x);
        b[1] = b[1].min(y);
        b[2] = b[2].max(x);
        b[3] = b[3].max(y);
    }
    fn draw(&mut self, t: &str, v: &Value) {
        let num = |k: &str| v[k].as_f64().unwrap_or_default().clamp(-1e6, 1e6);
        let (x, y, a) = (num("x"), -num("y"), -num("rotation"));
        let part = v["partId"].as_str().unwrap_or_default();
        if self.body.len() > MAX_ASSET_BYTES {
            return;
        }
        match t {
            "META" => self.title = v["title"].as_str().unwrap_or_default().to_owned(),
            "COMPONENT" => {
                self.point(x, y);
                self.symbols.push((
                    part.to_owned(),
                    x,
                    y,
                    a,
                    if v["isMirror"] == true { -1 } else { 1 },
                ));
            }
            "RECT" | "LINE" | "PIN" => {
                let (x, y, u, w) = match t {
                    "RECT" => (num("dotX1"), -num("dotY1"), num("dotX2"), -num("dotY2")),
                    "PIN" => (
                        x,
                        y,
                        x - num("length") * a.to_radians().cos(),
                        y - num("length") * a.to_radians().sin(),
                    ),
                    _ => (num("startX"), -num("startY"), num("endX"), -num("endY")),
                };
                self.point(x, y);
                self.point(u, w);
                if t == "RECT" {
                    let _ = write!(self.body, r#"<path d="M{x} {y}H{u}V{w}H{x}Z"/>"#);
                } else {
                    let _ = write!(self.body, r#"<path d="M{x} {y}L{u} {w}"/>"#);
                }
            }
            "POLY" => {
                self.body.push_str("<polyline points=\"");
                for p in v["points"].as_array().into_iter().flatten().take(10000) {
                    let (x, y) = (
                        p["x"].as_f64().unwrap_or_default(),
                        -p["y"].as_f64().unwrap_or_default(),
                    );
                    if x.abs() > 1e6 || y.abs() > 1e6 {
                        continue;
                    }
                    self.point(x, y);
                    let _ = write!(self.body, "{x},{y} ");
                }
                self.body.push_str("\"/>");
            }
            "TEXT" | "ATTR" if (t == "TEXT" || v["valueVisible"] == true) && v["x"].is_number() => {
                let Some(text) = v["value"].as_str() else {
                    return;
                };
                let text = text
                    .chars()
                    .take(300)
                    .collect::<String>()
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let size = num("fontSize").clamp(9., 60.);
                self.point(x, y);
                let _ = write!(
                    self.body,
                    r##"<text transform="translate({x} {y}) rotate({a})" font-size="{size}" fill="#183457" stroke="none">{text}</text>"##
                );
            }
            _ => (),
        }
    }
}

pub fn render(streams: &[&str]) -> Vec<ExtractedAsset> {
    let mut symbols = HashMap::<String, Page>::new();
    let mut pages = Vec::new();
    for stream in streams {
        let mut doc = String::new();
        for line in stream.lines() {
            let Some((head, body)) = line.trim().split_once("||") else {
                continue;
            };
            let Ok(h) = serde_json::from_str::<Value>(head) else {
                continue;
            };
            let t = h["type"].as_str().unwrap_or_default();
            if t != "DOCHEAD" && doc != "SCH_PAGE" && doc != "SYMBOL" {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(body.trim_end_matches('|')) else {
                continue;
            };
            if t == "DOCHEAD" {
                doc = v["docType"]
                    .as_str()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if doc == "SCH_PAGE" {
                    if pages.len() >= MAX_ASSET_COUNT {
                        doc.clear();
                        continue;
                    }
                    pages.push(Page {
                        id: v["uuid"].as_str().unwrap_or_default().to_lowercase(),
                        ..Page::default()
                    });
                }
            } else if doc == "SCH_PAGE" {
                pages.last_mut().unwrap().draw(t, &v);
            } else if let Some(id) = v["partId"].as_str() {
                symbols.entry(id.to_owned()).or_default().draw(t, &v);
            }
        }
    }
    let mut remaining = MAX_ASSETS_TOTAL_BYTES;
    let mut result = vec![];
    for (i, mut page) in pages.into_iter().enumerate() {
        let Some([x, y, u, v]) = page.bounds else {
            continue;
        };
        for (part, cx, cy, a, m) in page.symbols {
            if page.body.len() > MAX_ASSET_BYTES {
                break;
            }
            let shape = symbols
                .get(&part)
                .map(|p| p.body.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(r#"<rect x="-7" y="-5" width="14" height="10"/>"#);
            let _ = write!(
                page.body,
                r##"<g stroke="#983b30" transform="translate({cx} {cy}) rotate({a}) scale({m} 1)">{shape}</g>"##
            );
        }
        let (w, h) = (u - x + 160., v - y + 160.);
        let data=format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {w} {h}" width="{w}" height="{h}"><rect x="{}" y="{}" width="{w}" height="{h}" fill="white"/><g stroke="#087468" fill="none" stroke-width="1.2">{}</g></svg>"##,x-80.,y-80.,x-80.,y-80.,page.body).into_bytes();
        if data.len() > remaining.min(MAX_ASSET_BYTES) {
            continue;
        }
        remaining -= data.len();
        result.push(ExtractedAsset {
            key: format!("sheet-{i}.svg"),
            kind: "schematic".into(),
            name: if page.title.is_empty() {
                format!("原理图 {}", i + 1)
            } else {
                page.title
            },
            doc_uuid: page.id,
            mime: "image/svg+xml".into(),
            width: Some(w as i64),
            height: Some(h as i64),
            data,
        });
    }
    result
}

#[test]
fn escapes_sheet_text() {
    let pages = render(&[r#"{"type":"DOCHEAD"}||{"docType":"SCH_PAGE"}|
{"type":"TEXT"}||{"x":10,"value":"<script>&"}|"#]);
    let svg = std::str::from_utf8(&pages[0].data).unwrap();
    assert!(svg.contains("&lt;script&gt;&amp;"));
}
