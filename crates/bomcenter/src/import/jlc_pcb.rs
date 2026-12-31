//! 嘉立创 EDA 专业版 PCB 3D 模型提取：从 `.epru` 记录流中读取 PCB 文档的
//! `COMPONENT`/`ATTR`/`POLY` 与 `FOOTPRINT` 文档的 `PAD`/`META`，构建
//! 板框轮廓、元件位置与尺寸。
//!
//! 坐标单位为 mil；`BoardBuilder` 统一缩放/翻转。板框取 PCB 文档
//! `layerId = 11`（OUTLINE 层）的 `POLY.path`：
//! - `["R", x, y, width, height, rot, round]` 矩形（旧格式）；
//! - 扁平序列：起始点 `x y` 后跟 `"L" endX endY` / `"ARC" angle endX endY`
//!   （angle 为有符号扫掠角，度）/ `"C" c1x c1y c2x c2y endX endY` 等。

use crate::import::board3d::{package_size, BoardBuilder, ComponentDraft};
use serde_json::Value;
use std::collections::HashMap;

/// 嘉立创坐标单位：mil。
const UNIT_MM: f64 = 0.0254;
/// 元件包围盒在焊盘外扩的边距（毫米）。
const PAD_MARGIN_MM: f64 = 0.25;

#[derive(Debug, Clone)]
struct JlcComponent {
    id: String,
    x: f64,
    y: f64,
    angle: f64,
    layer_id: i64,
}

#[derive(Debug, Clone)]
struct JlcPad {
    id: String,
    number: String,
    center_x: f64,
    center_y: f64,
    width: f64,
    height: f64,
    relative_angle: f64,
    hole: f64,
}

#[derive(Debug, Default)]
struct FootprintData {
    pads: Vec<JlcPad>,
    title: String,
}

#[derive(Debug, Default)]
struct Scan {
    doc_uuid: String,
    components: Vec<JlcComponent>,
    attrs_by_parent: HashMap<String, HashMap<String, String>>,
    title: String,
    pads: Vec<[f64; 7]>,
    traces: Vec<[f64; 6]>,
    outline_paths: Vec<Value>,
    panel: Value,
    pad_nets: HashMap<(String, String), String>,
    pins: Vec<[String; 3]>,
    trace_nets: Vec<String>,
    layers: HashMap<i64, String>,
    pours: HashMap<String, (i64, String)>,
    fills: Vec<(String, Value)>,
}

fn f64_of(body: &Value, key: &str) -> Option<f64> {
    body.get(key).and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    })
}

fn string_of(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn scan_stream(
    stream: &str,
    boards: &mut Vec<Scan>,
    footprints: &mut HashMap<String, FootprintData>,
) {
    let mut current_type = String::new();
    let mut current_uuid = String::new();
    for raw_line in stream.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((head_str, body_str)) = line.split_once("||") else {
            continue;
        };
        let Ok(head) = serde_json::from_str::<Value>(head_str.trim()) else {
            continue;
        };
        let record_type = head.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if record_type.is_empty() {
            continue;
        }
        let body_text = body_str.trim().trim_end_matches('|').trim();
        let body: Value = if body_text.is_empty() {
            Value::Null
        } else {
            match serde_json::from_str(body_text) {
                Ok(v) => v,
                Err(_) => continue,
            }
        };
        if record_type == "DOCHEAD" {
            current_type = body
                .get("docType")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            current_uuid = body
                .get("uuid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            if current_type == "PCB" {
                boards.push(Scan { doc_uuid: current_uuid.clone(), ..Default::default() });
            }
            continue;
        }
        let scan = boards.last_mut().unwrap();
        match current_type.as_str() {
            "PCB" => match record_type {
                "META" => scan.title = body["title"].as_str().unwrap_or_default().to_string(),
                "PANELIZE" if body["on"] == true => scan.panel = body,
                "LAYER" => {
                    if let (Some(id), Some(name)) = (body["layerId"].as_i64(), body["layerName"].as_str()) {
                        if (15..=46).contains(&id) && body["use"] == true {
                            scan.layers.insert(id, name.into());
                        }
                    }
                }
                "POUR" => {
                    if let (Some(id), Some(layer)) = (head["id"].as_str(), body["layerId"].as_i64()) {
                        scan.pours.insert(id.into(), (layer, string_of(&body["netName"]).unwrap_or_default()));
                    }
                }
                "PAD_NET" | "POURED" => {
                    let Ok(key) = serde_json::from_str::<Value>(head["id"].as_str().unwrap_or("")) else { continue };
                    let Some(parent) = key[1].as_str() else {continue};
                    if record_type == "POURED" {
                        scan.fills.push((parent.into(), body));
                    } else if let Some(net) = body["padNet"].as_str() {
                        if let Some(pad) = string_of(&key[3]).or_else(|| string_of(&key[2])) {
                            scan.pad_nets.insert((parent.into(),pad),net.into());
                        }
                    }
                }
                "PAD" | "VIA" => {
                    scan.pins.push([String::new(), string_of(&body["num"]).unwrap_or_default(), string_of(&body["netName"]).unwrap_or_default()]);
                    let n = |k| f64_of(&body, k).unwrap_or_default();
                    let size = |k| f64_of(&body["defaultPad"], k).unwrap_or(n("viaDiameter"));
                    let hole = f64_of(&body["hole"], "width").unwrap_or(n("holeDiameter"));
                    scan.pads.push([
                        n("centerX"),
                        n("centerY"),
                        size("width"),
                        size("height"),
                        n("padAngle"),
                        hole,
                        n("layerId"),
                    ]);
                }
                "LINE" => {
                    let n = |k| f64_of(&body, k).unwrap_or_default();
                    if matches!(body["layerId"].as_i64(), Some(1 | 2 | 3 | 4 | 11 | 15..=46)) {
                        scan.trace_nets.push(string_of(&body["netName"]).unwrap_or_default());
                        scan.traces.push([
                            n("startX"),
                            n("startY"),
                            n("endX"),
                            n("endY"),
                            n("width"),
                            n("layerId"),
                        ]);
                    }
                }
                "COMPONENT" => {
                    let id = head
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let (Some(x), Some(y)) = (f64_of(&body, "x"), f64_of(&body, "y")) else {
                        continue;
                    };
                    let angle = f64_of(&body, "angle").unwrap_or(0.0);
                    let layer_id = body.get("layerId").and_then(|v| v.as_i64()).unwrap_or(1);
                    if id.is_empty() {
                        continue;
                    }
                    scan.components.push(JlcComponent {
                        id,
                        x,
                        y,
                        angle,
                        layer_id,
                    });
                }
                "ATTR" => {
                    let Some(parent) = body.get("parentId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(key) = body.get("key").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(value) = body.get("value").and_then(string_of) else {
                        continue;
                    };
                    if parent.is_empty() || key.trim().is_empty() || value.is_empty() {
                        continue;
                    }
                    scan.attrs_by_parent
                        .entry(parent.to_string())
                        .or_default()
                        .insert(key.trim().to_string(), value);
                }
                "POLY" => {
                    let layer_id = body.get("layerId").and_then(|v| v.as_i64()).unwrap_or(0);
                    if layer_id == 11 {
                        if let Some(path) = body.get("path") {
                            if path.is_array() {
                                scan.outline_paths.push(path.clone());
                            }
                        }
                    }
                }
                _ => {}
            },
            "FOOTPRINT" => match record_type {
                "PAD" => {
                    let fp = footprints.entry(current_uuid.clone()).or_default();
                    let (Some(cx), Some(cy)) = (f64_of(&body, "centerX"), f64_of(&body, "centerY"))
                    else {
                        continue;
                    };
                    let default_pad = body.get("defaultPad");
                    let width = default_pad.and_then(|p| f64_of(p, "width")).unwrap_or(0.0);
                    let height = default_pad.and_then(|p| f64_of(p, "height")).unwrap_or(0.0);
                    let relative_angle = f64_of(&body, "padAngle")
                        .or_else(|| f64_of(&body, "relativeAngle"))
                        .unwrap_or(0.0);
                    fp.pads.push(JlcPad {
                        id: string_of(&head["id"]).unwrap_or_default(),
                        number: string_of(&body["num"]).unwrap_or_default(),
                        center_x: cx,
                        center_y: cy,
                        width,
                        height,
                        relative_angle,
                        hole: f64_of(&body["hole"], "width").unwrap_or_default(),
                    });
                }
                "META" => {
                    if let Some(title) = body.get("title").and_then(|v| v.as_str()) {
                        let title = title.trim();
                        if !title.is_empty() {
                            footprints.entry(current_uuid.clone()).or_default().title =
                                title.to_string();
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// 解析一个板框 POLY.path 到线段集合。
fn add_path_segments(path: &Value, builder: &mut BoardBuilder) -> bool {
    let Some(items) = path.as_array() else {
        return false;
    };
    if items.is_empty() {
        return false;
    }
    let num = |idx: usize| -> Option<f64> {
        items.get(idx).and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        })
    };
    let corner_cases = |builder: &mut BoardBuilder, x: f64, y: f64, w: f64, h: f64| {
        builder.add_rect(
            x * UNIT_MM,
            y * UNIT_MM,
            (x + w) * UNIT_MM,
            (y + h) * UNIT_MM,
        );
    };
    // 旧格式：["R", x, y, w, h, rot, round]
    if items[0]
        .as_str()
        .map(|s| s.eq_ignore_ascii_case("R"))
        .unwrap_or(false)
    {
        if let (Some(x), Some(y), Some(w), Some(h)) = (num(1), num(2), num(3), num(4)) {
            corner_cases(builder, x, y, w, h);
            return true;
        }
        return false;
    }
    // 扁平序列：x y 后跟命令
    let (Some(mut cur_x), Some(mut cur_y)) = (num(0), num(1)) else {
        return false;
    };
    let mut added = false;
    let mut idx = 2usize;
    while idx < items.len() {
        let Some(token) = items[idx].as_str() else {
            if let (Some(x), Some(y)) = (num(idx), num(idx + 1)) {
                builder.add_segment(
                    [cur_x * UNIT_MM, cur_y * UNIT_MM],
                    [x * UNIT_MM, y * UNIT_MM],
                );
                cur_x = x;
                cur_y = y;
                added = true;
                idx += 2;
            } else {
                idx += 1;
            }
            continue;
        };
        let token = token.to_ascii_uppercase();
        match token.as_str() {
            "R" => {
                // 序列中出现的矩形命令：x y w h [rot round]
                let (Some(x), Some(y), Some(w), Some(h)) =
                    (num(idx + 1), num(idx + 2), num(idx + 3), num(idx + 4))
                else {
                    break;
                };
                corner_cases(builder, x, y, w, h);
                added = true;
                idx += 5;
            }
            "L" | "LINE" => {
                let (Some(ex), Some(ey)) = (num(idx + 1), num(idx + 2)) else {
                    break;
                };
                builder.add_segment(
                    [cur_x * UNIT_MM, cur_y * UNIT_MM],
                    [ex * UNIT_MM, ey * UNIT_MM],
                );
                cur_x = ex;
                cur_y = ey;
                added = true;
                idx += 3;
            }
            "ARC" => {
                let (Some(angle), Some(ex), Some(ey)) = (num(idx + 1), num(idx + 2), num(idx + 3))
                else {
                    break;
                };
                add_arc(
                    builder,
                    [cur_x * UNIT_MM, cur_y * UNIT_MM],
                    [ex * UNIT_MM, ey * UNIT_MM],
                    angle,
                );
                cur_x = ex;
                cur_y = ey;
                added = true;
                idx += 4;
            }
            "C" | "BEZIER" => {
                let (Some(c1x), Some(c1y), Some(c2x), Some(c2y), Some(ex), Some(ey)) = (
                    num(idx + 1),
                    num(idx + 2),
                    num(idx + 3),
                    num(idx + 4),
                    num(idx + 5),
                    num(idx + 6),
                ) else {
                    break;
                };
                let p0 = [cur_x * UNIT_MM, cur_y * UNIT_MM];
                let p1 = [c1x * UNIT_MM, c1y * UNIT_MM];
                let p2 = [c2x * UNIT_MM, c2y * UNIT_MM];
                let p3 = [ex * UNIT_MM, ey * UNIT_MM];
                let steps = 8;
                let mut prev = p0;
                for s in 1..=steps {
                    let t = s as f64 / steps as f64;
                    let mt = 1.0 - t;
                    let pt = [
                        mt * mt * mt * p0[0]
                            + 3.0 * mt * mt * t * p1[0]
                            + 3.0 * mt * t * t * p2[0]
                            + t * t * t * p3[0],
                        mt * mt * mt * p0[1]
                            + 3.0 * mt * mt * t * p1[1]
                            + 3.0 * mt * t * t * p2[1]
                            + t * t * t * p3[1],
                    ];
                    builder.add_segment(prev, pt);
                    prev = pt;
                }
                cur_x = ex;
                cur_y = ey;
                added = true;
                idx += 7;
            }
            _ => {
                idx += 1;
            }
        }
    }
    added
}

/// 按有符号扫掠角（度）把圆弧采样为 8 段折线。
fn add_arc(builder: &mut BoardBuilder, p0: [f64; 2], p1: [f64; 2], sweep_deg: f64) {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let chord = (dx * dx + dy * dy).sqrt();
    if chord < 1e-6 {
        return;
    }
    if sweep_deg.abs() < 1e-3 || sweep_deg.abs() >= 359.9 {
        builder.add_segment(p0, p1);
        return;
    }
    let theta = sweep_deg.to_radians();
    let half = theta / 2.0;
    let tan_half = half.tan();
    if !tan_half.is_finite() || tan_half.abs() < 1e-9 {
        builder.add_segment(p0, p1);
        return;
    }
    let mx = (p0[0] + p1[0]) / 2.0;
    let my = (p0[1] + p1[1]) / 2.0;
    // 左法线（对弦逆时针旋转 90°）
    let nx = -dy / chord;
    let ny = dx / chord;
    let d = (chord / 2.0) / tan_half;
    let cx = mx + nx * d;
    let cy = my + ny * d;
    let radius = ((p0[0] - cx).powi(2) + (p0[1] - cy).powi(2)).sqrt();
    if !radius.is_finite() {
        builder.add_segment(p0, p1);
        return;
    }
    let start_angle = (p0[1] - cy).atan2(p0[0] - cx);
    let steps = 8;
    let mut prev = p0;
    for s in 1..=steps {
        let a = start_angle + theta * (s as f64 / steps as f64);
        let pt = [cx + radius * a.cos(), cy + radius * a.sin()];
        builder.add_segment(prev, pt);
        prev = pt;
    }
}

fn rotated_aabb_half(w: f64, h: f64, angle_deg: f64) -> (f64, f64) {
    let a = angle_deg.to_radians();
    let (s, c) = (a.sin().abs(), a.cos().abs());
    ((w * c + h * s) / 2.0, (w * s + h * c) / 2.0)
}

/// 从嘉立创工程记录流中提取 PCB 3D 模型；没有 PCB 数据时返回 None。
pub fn parse_jlc_board(streams: &[&str]) -> Option<Value> {
    let mut boards = vec![Scan::default()];
    let mut footprints = HashMap::new();
    for stream in streams {
        scan_stream(stream, &mut boards, &mut footprints);
    }
    super::board3d::combine_boards(
        boards
            .into_iter()
            .filter_map(|s| build_board(s, &footprints))
            .collect(),
    )
}

// 只输出数值构成的 SVG 路径，保留覆铜轮廓、弧线和避空孔。
// POURED 坐标以 10 mil 为单位，LINE 和 PAD 为 1 mil。
fn copper_path(points: &[Value], x: f64, y: f64) -> Option<String> {
    use std::fmt::Write;
    let mut data = points.iter().peekable();
    let mut path = String::new();
    let mut last = (0.,0.);
    while let Some(token) = data.peek() {
        let mut angle = 0.;
        match token.as_str() {
            Some("L") => {data.next();}
            Some("ARC") => {data.next(); angle = data.next()?.as_f64()?;}
            Some(_) => return None,
            None => {}
        }
        let u = data.next()?.as_f64()? * (10. * UNIT_MM) - x;
        let v = data.next()?.as_f64()? * (10. * UNIT_MM) - y;
        if angle.abs() > 0.001 && angle.abs() < 360. {
            let r = (u-last.0).hypot(v-last.1)/(2.*(angle.to_radians()/2.).sin().abs());
            write!(path,"A{r:.4} {r:.4} 0 {} {} {u:.4} {v:.4}",u8::from(angle.abs()>180.),u8::from(angle>0.)).ok()?;
        } else {
            let cmd = if path.is_empty() {'M'} else {'L'};
            write!(path,"{cmd}{u:.4} {v:.4}").ok()?;
        }
        last = (u,v);
    }
    path.push('Z');
    Some(path)
}

fn build_board(mut scan: Scan, footprints: &HashMap<String, FootprintData>) -> Option<Value> {
    if scan.components.is_empty() && scan.outline_paths.is_empty() {
        return None;
    }
    let mut builder = BoardBuilder::new();
    for path in &scan.outline_paths {
        add_path_segments(path, &mut builder);
    }
    for &[x, y, u, v, _, layer] in &scan.traces {
        if layer == 11. {
            builder.add_segment([x * UNIT_MM, y * UNIT_MM], [u * UNIT_MM, v * UNIT_MM]);
        }
    }
    let mut devices = HashMap::new();
    let mut budget = 100_000usize;
    for comp in &scan.components {
        let attrs = scan.attrs_by_parent.get(&comp.id);
        let designator = attrs
            .and_then(|m| m.get("Designator"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if designator.is_empty() {
            continue;
        }
        if let Some(device) = attrs.and_then(|a|a.get("Device")) {
            devices.insert(designator.clone(),(device.clone(),comp.x,comp.y));
        }
        let footprint_uuid = attrs
            .and_then(|m| m.get("Footprint"))
            .map(|s| s.trim().to_lowercase())
            .unwrap_or_default();
        let fp = footprints.get(&footprint_uuid);
        let fp_title = fp.map(|f| f.title.clone()).unwrap_or_default();
        let (mut width, mut depth, height_mm) = {
            let (w, d, h) = package_size(&fp_title, "", "");
            (w, d, h)
        };
        let mut center_x = comp.x * UNIT_MM;
        let mut center_y = comp.y * UNIT_MM;
        if let Some(footprint) = fp {
            if !footprint.pads.is_empty() {
                let mut min_x = f64::INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                budget = budget.checked_sub(footprint.pads.len())?;
                let mirror = if comp.layer_id == 2 { -1. } else { 1. };
                let (s, c) = comp.angle.to_radians().sin_cos();
                for pad in &footprint.pads {
                    let net = scan.pad_nets.get(&(comp.id.clone(),pad.id.clone()))
                        .or_else(|| scan.pad_nets.get(&(comp.id.clone(),pad.number.clone())))
                        .cloned().unwrap_or_default();
                    scan.pins.push([designator.clone(),pad.number.clone(),net]);
                    let x = pad.center_x * mirror;
                    let y = pad.center_y;
                    scan.pads.push([
                        comp.x + x * c - y * s,
                        comp.y + x * s + y * c,
                        pad.width,
                        pad.height,
                        comp.angle + mirror * pad.relative_angle,
                        pad.hole,
                        comp.layer_id as f64,
                    ]);
                    let (hw, hh) = rotated_aabb_half(
                        pad.width * UNIT_MM,
                        pad.height * UNIT_MM,
                        pad.relative_angle,
                    );
                    let cx = x * UNIT_MM;
                    let cy = pad.center_y * UNIT_MM;
                    min_x = min_x.min(cx - hw);
                    max_x = max_x.max(cx + hw);
                    min_y = min_y.min(cy - hh);
                    max_y = max_y.max(cy + hh);
                }
                if max_x > min_x && max_y > min_y {
                    width = (max_x - min_x) + PAD_MARGIN_MM * 2.0;
                    depth = (max_y - min_y) + PAD_MARGIN_MM * 2.0;
                    // 焊盘包围盒中心（相对元件原点）按元件旋转角旋转到板坐标
                    let local_cx = (min_x + max_x) / 2.0;
                    let local_cy = (min_y + max_y) / 2.0;
                    let a = comp.angle.to_radians();
                    let (sin_a, cos_a) = (a.sin(), a.cos());
                    center_x += local_cx * cos_a - local_cy * sin_a;
                    center_y += local_cx * sin_a + local_cy * cos_a;
                }
            }
        }
        builder.add_component(ComponentDraft {
            designator,
            x: center_x,
            y: center_y,
            rotation: comp.angle,
            side: if comp.layer_id == 2 {
                "bottom".to_string()
            } else {
                "top".to_string()
            },
            width,
            depth,
            height_mm,
            package: fp_title,
        });
    }
    let (model, [x, y]) = builder.build_with_origin(true)?;
    let mm = |n: f64| (n * UNIT_MM * 1000.).round() / 1000.;
    for p in &mut scan.pads {
        p[0] = mm(p[0]) - x;
        p[1] = mm(p[1]) - y;
        for i in [2, 3, 5] {
            p[i] = mm(p[i]);
        }
    }
    for t in &mut scan.traces {
        for i in [0, 2] {
            t[i] = mm(t[i]) - x;
            t[i + 1] = mm(t[i + 1]) - y;
        }
        t[4] = mm(t[4]);
    }
    let mut value = model.to_value();
    for c in value["components"].as_array_mut()? {
        if let Some((id,u,v)) = devices.get(c["designator"].as_str()?) {
            c["device"] = id.clone().into();
            c["anchor"] = serde_json::json!([mm(*u)-x,mm(*v)-y]);
        }
    }
    let panel = &scan.panel;
    let rows = panel["row"].as_u64().unwrap_or(1);
    let cols = panel["column"].as_u64().unwrap_or(1);
    let copies = rows.saturating_mul(cols);
    if (2..=64).contains(&copies) && (scan.pads.len()+scan.traces.len()) * copies as usize <= 150_000 {
        let dx = value["board"]["width"].as_f64()? + mm(f64_of(panel,"columnSpacing").unwrap_or(0.));
        let dy = value["board"]["height"].as_f64()? + mm(f64_of(panel,"rowSpacing").unwrap_or(0.));
        let mut offsets = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                offsets.push([col as f64 * dx,row as f64 * dy]);
            }
        }
        value["offsets"] = serde_json::json!(offsets);
    }
    let mut zones = Vec::new();
    for (id, fill) in scan.fills {
        let Some((layer,net))=scan.pours.get(&id) else {continue};
        for region in fill["pourFill"].as_array().into_iter().flatten() {
            let mut path = String::new();
            for contour in region["path"].as_array().into_iter().flatten() {
                if let Some(points) = contour.as_array() {
                    if let Some(d) = copper_path(points,x,y) { path.push_str(&d); }
                }
            }
            if !path.is_empty() { zones.push((layer,net,path)); }
        }
    }
    value["zones"] = serde_json::json!(zones);
    value["layers"] = serde_json::json!(scan.layers);
    value["pins"] = serde_json::json!(scan.pins);
    value["trace_nets"] = serde_json::json!(scan.trace_nets);
    value["name"] = scan.title.into();
    value["doc_uuid"] = scan.doc_uuid.into();
    value["pads"] = serde_json::json!(scan.pads);
    value["traces"] = serde_json::json!(scan.traces);
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(head: Value, body: Value) -> String {
        format!("{}||{}|", head, body)
    }

    #[test]
    fn extracts_outline_and_component() {
        let wire = vec![
            line(
                json!({"type":"DOCHEAD"}),
                json!({"docType":"PCB","uuid":"pcb1"}),
            ),
            line(
                json!({"type":"COMPONENT","id":"c1"}),
                json!({"x":1000,"y":1000,"angle":90,"layerId":1}),
            ),
            line(
                json!({"type":"ATTR"}),
                json!({"parentId":"c1","key":"Designator","value":"R1"}),
            ),
            line(
                json!({"type":"ATTR"}),
                json!({"parentId":"c1","key":"Footprint","value":"fp1"}),
            ),
            line(
                json!({"type":"POLY"}),
                json!({"layerId":11,"path":["R",0,0,3000,2000,0,0]}),
            ),
            line(
                json!({"type":"DOCHEAD"}),
                json!({"docType":"FOOTPRINT","uuid":"fp1"}),
            ),
            line(
                json!({"type":"PAD"}),
                json!({"centerX":20,"centerY":0,"relativeAngle":0,"defaultPad":{"width":80,"height":80}}),
            ),
            line(
                json!({"type":"PAD"}),
                json!({"centerX":180,"centerY":0,"relativeAngle":0,"defaultPad":{"width":80,"height":80}}),
            ),
            line(json!({"type":"META"}), json!({"title":"R0603"})),
        ]
        .join("\n");
        let model = parse_jlc_board(&[wire.as_str()]).expect("board model");
        assert_eq!(model["unit"], "mm");
        assert_eq!(model["board"]["width"], 76.2);
        assert_eq!(model["board"]["height"], 50.8);
        assert_eq!(model["components"][0]["designator"], "R1");
        // 焊盘中心偏移 2.54 mm，旋转后沿源坐标 Y 轴移动。
        assert_eq!(model["components"][0]["x"], 25.4);
        assert_eq!(model["components"][0]["y"], 27.94);
        assert!(model["components"][0]["width"].as_f64().unwrap() > 2.0);
    }

    #[test]
    fn separate_boards_and_continuous_path() {
        let stream = r#"{"type":"DOCHEAD"}||{"docType":"PCB"}|
{"type":"META"}||{"title":"A"}|
{"type":"POLY"}||{"layerId":11,"path":[0,0,"L",1000,0,1000,500,0,500,0,0]}|
{"type":"DOCHEAD"}||{"docType":"PCB"}|
{"type":"META"}||{"title":"B"}|
{"type":"POLY"}||{"layerId":11,"path":["R",0,0,1000,1000]}|"#;
        let model=parse_jlc_board(&[stream]).unwrap();
        assert_eq!(model["board"]["height"],12.7);
        assert_eq!(model["other_boards"][0]["name"],"B");
    }

    #[test]
    fn parses_arc_outline() {
        let pcb = line(
            json!({"type":"DOCHEAD"}),
            json!({"docType":"PCB","uuid":"pcb1"}),
        ) + "\n"
            + &line(
                json!({"type":"POLY"}),
                json!({"layerId":11,"path":[0,0,"L",1000,0,"ARC",-90,1041.42,-41.42,"L",1041.42,-1000,"L",0,-1000,"L",0,0]}),
            );
        let model = parse_jlc_board(&[pcb.as_str()]).expect("board model");
        assert!(model["board"]["outline"].as_array().unwrap().len() >= 6);
        assert!((model["board"]["width"].as_f64().unwrap() - 26.452).abs() < 0.05);
        assert!((model["board"]["height"].as_f64().unwrap() - 25.4).abs() < 0.05);
    }
}
