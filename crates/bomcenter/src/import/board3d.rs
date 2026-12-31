//! PCB 3D 模型构建：把各格式解析出的板框线段/多边形与元件位置统一成
//! 前端 Three.js 可直接渲染的 JSON 结构。
//!
//! 坐标约定：`unit = "mm"`，原点在板框左下角，x 向右、y 向上（右手坐标系）。
//! 解析器传入的坐标使用“x 向右、y 向下”的源坐标（KiCad 约定）；[`BoardBuilder`]
//! 会统一翻转到 y 向上并平移原点，同时把旋转角取反。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::f64::consts::PI;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardModel {
    pub unit: String,
    pub board: Board,
    pub components: Vec<BoardComponent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    /// 板框外轮廓点（闭合多边形，不重复首点），mm。
    pub outline: Vec<[f64; 2]>,
    pub thickness: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardComponent {
    pub designator: String,
    pub x: f64,
    pub y: f64,
    /// 逆时针角度（度）。
    pub rotation: f64,
    /// top | bottom
    pub side: String,
    /// 板面内 X 方向尺寸。
    pub width: f64,
    /// 板面内 Y 方向尺寸。
    pub height: f64,
    /// 元件高度（垂直板面）。
    pub height_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

impl BoardModel {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// 解析器提供的元件草稿（源坐标，y 向下）。
#[derive(Debug, Clone)]
pub struct ComponentDraft {
    pub designator: String,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    /// top | bottom
    pub side: String,
    pub width: f64,
    pub depth: f64,
    pub height_mm: f64,
    pub package: String,
}

type Point = [f64; 2];
type Segment = (Point, Point);

const SEG_TOLERANCE: f64 = 0.05;

/// 板框与元件构建器。
#[derive(Debug, Default)]
pub struct BoardBuilder {
    polygon: Option<Vec<Point>>,
    segments: Vec<Segment>,
    thickness: Option<f64>,
    components: Vec<ComponentDraft>,
}

impl BoardBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// 直接提供一个闭合多边形轮廓（源坐标）。
    pub fn set_polygon(&mut self, points: &[Point]) {
        if points.len() >= 3 {
            self.polygon = Some(points.to_vec());
        }
    }

    /// 添加一条板框线段（源坐标）。
    pub fn add_segment(&mut self, a: Point, b: Point) {
        if !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite() && b[1].is_finite()) {
            return;
        }
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        if (dx * dx + dy * dy).sqrt() < 1e-6 {
            return;
        }
        self.segments.push((a, b));
    }

    /// 添加一个轴对齐矩形轮廓（源坐标）。
    pub fn add_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let (x0, x1) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (y0, y1) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        let p0 = [x0, y0];
        let p1 = [x1, y0];
        let p2 = [x1, y1];
        let p3 = [x0, y1];
        self.add_segment(p0, p1);
        self.add_segment(p1, p2);
        self.add_segment(p2, p3);
        self.add_segment(p3, p0);
    }

    /// 板厚（mm）；解析器可覆盖，默认 1.6。
    pub fn set_thickness(&mut self, thickness: f64) {
        if thickness.is_finite() && thickness > 0.0 && thickness < 20.0 {
            self.thickness = Some(thickness);
        }
    }

    pub fn add_component(&mut self, draft: ComponentDraft) {
        if draft.designator.trim().is_empty() {
            return;
        }
        if !(draft.x.is_finite() && draft.y.is_finite()) {
            return;
        }
        self.components.push(draft);
    }

    /// 解析板框并生成标准化模型；没有任何可用几何时返回 None。
    pub fn build(self) -> Option<BoardModel> {
        self.build_with_origin(false).map(|(model,_)| model)
    }

    pub fn build_with_origin(self, y_up: bool) -> Option<(BoardModel, Point)> {
        let outline = self.resolve_outline()?;
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for p in &outline {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
        let width = max_x - min_x;
        let height = max_y - min_y;
        if !(width.is_finite() && height.is_finite()) || width <= 0.0 || height <= 0.0 {
            return None;
        }
        if width > 2000.0 || height > 2000.0 {
            // 明显不是正常板框（单位换算错误等），不生成 3D 模型
            return None;
        }
        let normalize_y = |y| round3(if y_up {y - min_y} else {max_y - y});
        let mut normalized_outline: Vec<[f64; 2]> = Vec::with_capacity(outline.len());
        for p in outline {
            let q = [round3(p[0] - min_x), normalize_y(p[1])];
            if normalized_outline
                .last()
                .map(|last| (last[0] - q[0]).abs() < 1e-6 && (last[1] - q[1]).abs() < 1e-6)
                .unwrap_or(false)
            {
                continue;
            }
            normalized_outline.push(q);
        }
        if normalized_outline.len() >= 2 {
            let first = normalized_outline[0];
            let last = *normalized_outline.last().unwrap();
            if (first[0] - last[0]).abs() < 1e-6 && (first[1] - last[1]).abs() < 1e-6 {
                normalized_outline.pop();
            }
        }
        if normalized_outline.len() < 3 {
            return None;
        }

        let mut components: Vec<BoardComponent> = Vec::new();
        for c in self.components {
            let w = if c.width.is_finite() && c.width > 0.05 {
                c.width
            } else {
                1.6
            };
            let d = if c.depth.is_finite() && c.depth > 0.05 {
                c.depth
            } else {
                0.8
            };
            let h = if c.height_mm.is_finite() && c.height_mm > 0.05 {
                c.height_mm
            } else {
                package_size(&c.package, "", "").2
            };
            components.push(BoardComponent {
                designator: c.designator.trim().to_string(),
                x: round3(c.x - min_x),
                y: normalize_y(c.y),
                rotation: round3(if y_up {c.rotation} else {-c.rotation}),
                side: if c.side.eq_ignore_ascii_case("bottom") {
                    "bottom".to_string()
                } else {
                    "top".to_string()
                },
                width: round3(w),
                height: round3(d),
                height_mm: round3(h),
                package: if c.package.trim().is_empty() {
                    None
                } else {
                    Some(c.package.trim().to_string())
                },
            });
        }
        components.sort_by(|a, b| a.designator.cmp(&b.designator));

        Some((BoardModel {
            unit: "mm".to_string(),
            board: Board {
                outline: normalized_outline,
                thickness: round3(self.thickness.unwrap_or(1.6)),
                width: round3(width),
                height: round3(height),
            },
            components,
        },[min_x,min_y]))
    }

    /// 解析板框：优先显式多边形 → 线段首尾相连闭合成环（取面积最大者）→ 线段包围盒
    /// → 无板框时退化为元件包围盒（外扩 2mm）。
    fn resolve_outline(&self) -> Option<Vec<Point>> {
        if let Some(points) = &self.polygon {
            if points.len() >= 3 && polygon_area(points).abs() > 0.01 {
                return Some(points.clone());
            }
        }
        if !self.segments.is_empty() {
            if let Some(loop_points) = chain_segments(&self.segments) {
                return Some(loop_points);
            }
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for (a, b) in &self.segments {
                for p in [a, b] {
                    min_x = min_x.min(p[0]);
                    min_y = min_y.min(p[1]);
                    max_x = max_x.max(p[0]);
                    max_y = max_y.max(p[1]);
                }
            }
            if max_x > min_x && max_y > min_y {
                return Some(vec![
                    [min_x, min_y],
                    [max_x, min_y],
                    [max_x, max_y],
                    [min_x, max_y],
                ]);
            }
        }
        // 兜底：元件中心包围盒
        if self.components.is_empty() {
            return None;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for c in &self.components {
            let half_w = (c.width.max(0.2)) / 2.0;
            let half_d = (c.depth.max(0.2)) / 2.0;
            min_x = min_x.min(c.x - half_w);
            max_x = max_x.max(c.x + half_w);
            min_y = min_y.min(c.y - half_d);
            max_y = max_y.max(c.y + half_d);
        }
        if !(max_x > min_x && max_y > min_y) {
            return None;
        }
        let pad = 2.0;
        Some(vec![
            [min_x - pad, min_y - pad],
            [max_x + pad, min_y - pad],
            [max_x + pad, max_y + pad],
            [min_x - pad, max_y + pad],
        ])
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// 鞋带公式求多边形面积（带符号）。
fn polygon_area(points: &[Point]) -> f64 {
    let mut sum = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum / 2.0
}

fn points_close(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() <= SEG_TOLERANCE && (a[1] - b[1]).abs() <= SEG_TOLERANCE
}

/// 把线段列表首尾相连成闭合环，返回面积最大的环（不含重复首点）。
fn chain_segments(segments: &[Segment]) -> Option<Vec<Point>> {
    let mut used = vec![false; segments.len()];
    let mut best: Option<(f64, Vec<Point>)> = None;
    for start_idx in 0..segments.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let (a, b) = segments[start_idx];
        let mut poly: Vec<Point> = vec![a, b];
        let start = a;
        loop {
            let current = *poly.last().unwrap();
            if poly.len() >= 4 && points_close(current, start) {
                poly.pop();
                break;
            }
            let mut found: Option<(usize, Point)> = None;
            for (idx, (p, q)) in segments.iter().enumerate() {
                if used[idx] {
                    continue;
                }
                if points_close(*p, current) {
                    found = Some((idx, *q));
                    break;
                }
                if points_close(*q, current) {
                    found = Some((idx, *p));
                    break;
                }
            }
            match found {
                Some((idx, next)) => {
                    used[idx] = true;
                    poly.push(next);
                    if poly.len() > segments.len() + 2 {
                        break;
                    }
                }
                None => break,
            }
        }
        if poly.len() >= 3 && points_close(poly[0], *poly.last().unwrap()) {
            poly.pop();
        }
        if poly.len() >= 3 {
            let area = polygon_area(&poly).abs();
            if area > 0.01 && best.as_ref().map(|(a, _)| area > *a).unwrap_or(true) {
                best = Some((area, poly));
            }
        }
    }
    best.map(|(_, points)| points)
}

/// 由封装名/型号/描述估算元件尺寸：`(宽, 深, 高)`，单位 mm。
pub fn package_size(package: &str, value: &str, description: &str) -> (f64, f64, f64) {
    let text = format!("{package} {value} {description}").to_uppercase();
    let has = |needle: &str| text.contains(needle);

    // 片式阻容感
    let chip = [
        ("0201", (0.6, 0.3, 0.3)),
        ("0402", (1.0, 0.5, 0.5)),
        ("0603", (1.6, 0.8, 0.8)),
        ("0805", (2.0, 1.25, 1.0)),
        ("1206", (3.2, 1.6, 1.1)),
        ("1210", (3.2, 2.5, 1.8)),
        ("1812", (4.5, 3.2, 2.0)),
        ("2010", (5.0, 2.5, 2.0)),
        ("2512", (6.3, 3.2, 2.5)),
    ];
    for (name, dims) in chip {
        if has(name) {
            return dims;
        }
    }

    // 晶体管/功率
    let discrete = [
        ("SOT-223", (6.5, 3.5, 1.6)),
        ("SOT-89", (4.5, 2.5, 1.5)),
        ("SOT-23-5", (2.9, 1.6, 1.1)),
        ("SOT-23-6", (2.9, 1.6, 1.1)),
        ("SOT-23", (2.9, 1.3, 1.1)),
        ("SOT23", (2.9, 1.3, 1.1)),
        ("SOT-323", (2.0, 1.25, 0.9)),
        ("SOD-123", (2.7, 1.6, 1.2)),
        ("SOD-323", (1.7, 1.25, 0.8)),
        ("SOD-523", (1.2, 0.8, 0.6)),
        ("TO-252", (6.6, 6.1, 2.3)),
        ("DPAK", (6.6, 6.1, 2.3)),
        ("TO-220", (10.0, 4.5, 15.0)),
        ("TO-247", (16.0, 5.0, 21.0)),
        ("SMA", (5.0, 3.0, 2.5)),
        ("SMB", (4.5, 3.6, 2.2)),
        ("SMC", (7.0, 6.0, 2.3)),
        ("DIP-", (10.0, 7.0, 5.0)),
    ];
    for (name, dims) in discrete {
        if has(name) {
            return dims;
        }
    }

    // 集成电路
    let ic = [
        ("SSOP", (6.2, 5.3, 1.8)),
        ("TSSOP", (6.4, 4.4, 1.1)),
        ("HTSSOP", (6.4, 4.4, 1.1)),
        ("SOIC-16", (9.9, 3.9, 1.5)),
        ("SOIC-14", (8.7, 3.9, 1.5)),
        ("SOIC-8", (4.9, 3.9, 1.5)),
        ("SOP-16", (9.9, 3.9, 1.5)),
        ("SOP-14", (8.7, 3.9, 1.5)),
        ("SOP-8", (4.9, 3.9, 1.5)),
        ("SOIC", (4.9, 3.9, 1.5)),
        ("LQFP", (10.0, 10.0, 1.4)),
        ("TQFP", (10.0, 10.0, 1.4)),
        ("QFP", (10.0, 10.0, 1.4)),
        ("QFN", (4.0, 4.0, 0.9)),
        ("DFN", (3.0, 3.0, 0.9)),
        ("BGA", (8.0, 8.0, 1.2)),
    ];
    for (name, dims) in ic {
        if has(name) {
            return dims;
        }
    }

    // 晶振/连接器/其他
    let misc = [
        ("HC-49", (11.4, 4.5, 4.0)),
        ("3225", (3.2, 2.5, 0.8)),
        ("2520", (2.5, 2.0, 0.8)),
        ("2016", (2.0, 1.6, 0.7)),
        ("TYPE-C", (9.0, 7.5, 3.2)),
        ("USB", (9.0, 8.0, 3.5)),
        ("HDR", (5.0, 2.5, 8.0)),
        ("HEADER", (5.0, 2.5, 8.0)),
        ("PIN", (5.0, 2.5, 8.0)),
        ("CONN", (5.0, 2.5, 4.0)),
        ("LED", (2.0, 1.6, 1.0)),
        ("IND", (3.0, 3.0, 2.0)),
    ];
    for (name, dims) in misc {
        if has(name) {
            return dims;
        }
    }
    (2.5, 2.0, 1.2)
}

/// 保留首板的原始字段，兼容已保存的单板模型。
pub fn combine_boards(mut boards: Vec<Value>) -> Option<Value> {
    if boards.is_empty() {return None;}
    let mut first = boards.remove(0);
    if !boards.is_empty() {first["other_boards"] = Value::Array(boards);}
    Some(first)
}

pub fn deg_to_rad(deg: f64) -> f64 {
    deg * PI / 180.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rect_board_and_normalizes() {
        let mut b = BoardBuilder::new();
        b.add_rect(100.0, 200.0, 130.0, 240.0);
        b.set_thickness(1.6);
        b.add_component(ComponentDraft {
            designator: "R1".into(),
            x: 105.0,
            y: 210.0,
            rotation: 90.0,
            side: "top".into(),
            width: 1.6,
            depth: 0.8,
            height_mm: 0.5,
            package: "0603".into(),
        });
        let model = b.build().expect("model");
        assert_eq!(model.board.width, 30.0);
        assert_eq!(model.board.height, 40.0);
        assert_eq!(model.board.outline.len(), 4);
        let comp = &model.components[0];
        // y 翻转：y' = max_y - y = 240 - 210 = 30
        assert_eq!(comp.x, 5.0);
        assert_eq!(comp.y, 30.0);
        assert_eq!(comp.rotation, -90.0);
    }

    #[test]
    fn chains_outline_segments() {
        let mut b = BoardBuilder::new();
        b.add_segment([0.0, 0.0], [10.0, 0.0]);
        b.add_segment([10.0, 0.0], [10.0, 5.0]);
        b.add_segment([10.0, 5.0], [0.0, 5.0]);
        b.add_segment([0.0, 5.0], [0.0, 0.0]);
        let model = b.build().expect("model");
        assert_eq!(model.board.width, 10.0);
        assert_eq!(model.board.height, 5.0);
        assert_eq!(model.board.outline.len(), 4);
    }

    #[test]
    fn package_sizes_cover_common_packages() {
        assert_eq!(package_size("0603", "", ""), (1.6, 0.8, 0.8));
        assert_eq!(package_size("SOT-23", "", ""), (2.9, 1.3, 1.1));
        assert_eq!(package_size("LQFP-48", "", ""), (10.0, 10.0, 1.4));
    }
}
