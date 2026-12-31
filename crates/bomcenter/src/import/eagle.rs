//! Eagle XML 工程解析：`.sch`（原理图）、`.brd`（PCB）与工程 ZIP。
//!
//! - 原理图：`<schematic><parts><part name="R1" library=... deviceset=... device=... value=.../>`
//!   结合 `libraries/library/devicesets/deviceset/devices/device` 找到封装名；
//!   `<part>` 下的 `<attribute name="..." value="..."/>` 提供 MPN/制造商/立创料号等。
//! - PCB：`<board><plain>` 中 `layer="20"`（Dimension）的 `wire` / `circle` / `rectangle`
//!   构成板框；`<elements><element name x y rot library package value/>` 为元件；
//!   `<libraries><library><packages><package>` 中的 `pad` / `smd` / `hole` 给出封装尺寸。
//! - 坐标：Eagle 的 y 轴向上；解析器把 y 取反并传 `-rot`，交给 [`BoardBuilder`] 统一
//!   转回 y 向上显示。

use crate::api_types::{ImportWarning, PreviewRow};
use crate::error::AppError;
use crate::import::board3d::{package_size, BoardBuilder, ComponentDraft};
use crate::import::eda::{extract_attributes, finalize, make_row, EdaParsed};
use crate::import::table::decode_text;
use std::collections::HashMap;
use std::io::Read;

// ---------------------------------------------------------------------------
// 公共：从 <part>/<element> 的 attribute 子节点收集属性
// ---------------------------------------------------------------------------

struct EagleAttrs {
    value: String,
    mpn: String,
    manufacturer: String,
    supplier_part: String,
    supplier: String,
    description: String,
    datasheet: String,
    extras: Vec<(String, String)>,
}

fn read_attributes(node: roxmltree::Node<'_, '_>) -> EagleAttrs {
    let mut out = EagleAttrs {
        value: String::new(),
        mpn: String::new(),
        manufacturer: String::new(),
        supplier_part: String::new(),
        supplier: String::new(),
        description: String::new(),
        datasheet: String::new(),
        extras: Vec::new(),
    };
    for attr in node.children().filter(|n| n.has_tag_name("attribute")) {
        let Some(name) = attr.attribute("name") else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let value = attr.attribute("value").unwrap_or("").trim();
        if value.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "value" => {
                if out.value.is_empty() {
                    out.value = value.to_string();
                }
            }
            "mpn" | "manufacturer part number" | "mfr part number" => {
                if out.mpn.is_empty() {
                    out.mpn = value.to_string();
                }
            }
            "manufacturer" | "mfr" | "manufacturer name" => {
                if out.manufacturer.is_empty() {
                    out.manufacturer = value.to_string();
                }
            }
            "lcsc" | "lcsc part" | "lcsc part #" | "lcsc part number" | "jlcpcb part #"
            | "jlcpcb part" | "supplier part" | "supplier part number" | "supplier_part"
            | "supplier part#" => {
                if out.supplier_part.is_empty() {
                    out.supplier_part = value.to_string();
                }
            }
            "supplier" | "supplier name" => {
                if out.supplier.is_empty() {
                    out.supplier = value.to_string();
                }
            }
            "description" => {
                if out.description.is_empty() {
                    out.description = value.to_string();
                }
            }
            "datasheet" | "datasheet url" | "datasheet link" => {
                if out.datasheet.is_empty() {
                    out.datasheet = value.to_string();
                }
            }
            _ => {
                // 忽略 Eagle 内部属性
                if name.starts_with("_")
                    || lower.starts_with("eagle")
                    || lower.starts_with("package")
                {
                    continue;
                }
                out.extras.push((name.to_string(), value.to_string()));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 原理图
// ---------------------------------------------------------------------------

/// 原理图库中 deviceset/device → 封装名 的映射。
struct SchLibraries {
    /// 键: `library|deviceset|device` → package 名（不含库前缀）
    device_package: HashMap<String, String>,
    /// 键: `library|deviceset|device` → 器件描述（deviceset 的 description / device 的 name）
    device_desc: HashMap<String, String>,
}

fn collect_sch_libraries(root: roxmltree::Node<'_, '_>) -> SchLibraries {
    let mut out = SchLibraries {
        device_package: HashMap::new(),
        device_desc: HashMap::new(),
    };
    for library in root
        .descendants()
        .filter(|n| n.has_tag_name("library") && n.parent().map(|p| p.has_tag_name("libraries")).unwrap_or(false))
    {
        let lib_name = library.attribute("name").unwrap_or("").to_string();
        for deviceset in library
            .children()
            .filter(|n| n.has_tag_name("devicesets"))
            .flat_map(|ds| ds.children().filter(|n| n.has_tag_name("deviceset")))
        {
            let ds_name = deviceset.attribute("name").unwrap_or("").to_string();
            let ds_desc = deviceset.attribute("description").unwrap_or("").to_string();
            for device in deviceset
                .children()
                .filter(|n| n.has_tag_name("devices"))
                .flat_map(|d| d.children().filter(|n| n.has_tag_name("device")))
            {
                let dev_name = device.attribute("name").unwrap_or("").to_string();
                let package = device
                    .attribute("package")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let key = format!("{lib_name}|{ds_name}|{dev_name}");
                if !package.is_empty() {
                    out.device_package.insert(key.clone(), package);
                }
                let desc = {
                    let d = ds_desc.trim();
                    if !d.is_empty() {
                        d.to_string()
                    } else {
                        String::new()
                    }
                };
                if !desc.is_empty() {
                    out.device_desc.insert(key, desc);
                }
            }
        }
    }
    out
}

/// 允许带 `<!DOCTYPE ...>` 的 XML（Eagle 标准文件带 `eagle.dtd`）。
fn parse_xml(text: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    let trimmed = text.trim_start_matches('\u{feff}');
    roxmltree::Document::parse_with_options(
        trimmed,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
}

fn parse_sch_xml(text: &str) -> Result<EdaParsed, AppError> {
    let doc = parse_xml(text)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("Eagle 原理图 XML 解析失败：{e}")))?;
    let root = doc.root_element();
    if !root.has_tag_name("eagle") {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是 Eagle 原理图文件（缺少 eagle 根节点）",
        ));
    }
    let libraries = collect_sch_libraries(root);
    let parts_node = root
        .descendants()
        .find(|n| n.has_tag_name("parts") && n.parent().map(|p| p.has_tag_name("schematic")).unwrap_or(false))
        .ok_or_else(|| AppError::bad_request("INVALID_FILE", "Eagle 原理图中没有 parts 节点"))?;

    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut skipped = 0usize;
    for part in parts_node.children().filter(|n| n.has_tag_name("part")) {
        let name = part.attribute("name").unwrap_or("").trim().to_string();
        if name.is_empty() || name.starts_with('#') || name.contains('?') {
            skipped += 1;
            continue;
        }
        let library = part.attribute("library").unwrap_or("").trim();
        let deviceset = part.attribute("deviceset").unwrap_or("").trim();
        let device = part.attribute("device").unwrap_or("").trim();
        let key = format!("{library}|{deviceset}|{device}");
        let package = libraries
            .device_package
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let mut attrs = read_attributes(part);
        if attrs.value.is_empty() {
            attrs.value = part.attribute("value").unwrap_or("").trim().to_string();
        }
        if attrs.value.is_empty() {
            attrs.value = deviceset.to_string();
        }
        if attrs.description.is_empty() {
            if let Some(desc) = libraries.device_desc.get(&key) {
                attrs.description = desc.clone();
            }
        }
        // 没有封装（电源符号等）且 value 含 # 的跳过
        if package.is_empty() && name.starts_with('#') {
            skipped += 1;
            continue;
        }
        let attributes = extract_attributes(&attrs.extras, &attrs.value, &attrs.description);
        let row = make_row(
            &name,
            &attrs.value,
            &package,
            &attrs.mpn,
            &attrs.manufacturer,
            &attrs.supplier,
            &attrs.supplier_part,
            &attrs.description,
            &attrs.datasheet,
            "",
            attributes,
            None,
        );
        candidates.push(row);
    }
    if candidates.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "未在 Eagle 原理图中识别到可导入的器件",
        ));
    }
    let mut warnings: Vec<ImportWarning> = Vec::new();
    if skipped > 0 {
        warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个无位号 / 位号未标注的器件"),
        ));
    }
    Ok(finalize(candidates, warnings))
}

// ---------------------------------------------------------------------------
// PCB
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
struct PackageBounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    any: bool,
}

impl PackageBounds {
    fn extend_circle(&mut self, x: f64, y: f64, diameter: f64) {
        let r = diameter.max(0.0) / 2.0;
        self.extend_rect(x - r, y - r, x + r, y + r);
    }

    fn extend_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let (hw, hh) = (w / 2.0, h / 2.0);
        self.extend_box(x - hw, y - hh, x + hw, y + hh);
    }

    fn extend_box(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        if !self.any {
            self.min_x = x0.min(x1);
            self.max_x = x0.max(x1);
            self.min_y = y0.min(y1);
            self.max_y = y0.max(y1);
            self.any = true;
        } else {
            self.min_x = self.min_x.min(x0).min(x1);
            self.max_x = self.max_x.max(x0).max(x1);
            self.min_y = self.min_y.min(y0).min(y1);
            self.max_y = self.max_y.max(y0).max(y1);
        }
    }

    fn size(&self) -> Option<(f64, f64)> {
        if !self.any {
            return None;
        }
        let w = self.max_x - self.min_x;
        let h = self.max_y - self.min_y;
        if w > 0.0 && h > 0.0 {
            Some((w, h))
        } else {
            None
        }
    }
}

fn f64_attr(node: roxmltree::Node<'_, '_>, name: &str) -> Option<f64> {
    node.attribute(name).and_then(|v| v.trim().parse::<f64>().ok())
}

/// 解析 Eagle 元件旋转字符串：`R90`、`MR90`、`SMR180` → `(角度, 是否镜像)`。
fn parse_rot(raw: &str) -> (f64, bool) {
    let mut mirror = false;
    let mut rest = raw.trim();
    let upper = rest.to_ascii_uppercase();
    if upper.contains('M') {
        mirror = true;
    }
    // 取第一组数字（可带负号）
    if let Some(start) = rest.find(|c: char| c.is_ascii_digit() || c == '-') {
        rest = &rest[start..];
        let mut end = 0;
        for (i, ch) in rest.char_indices() {
            if ch.is_ascii_digit() || (i == 0 && ch == '-') || ch == '.' {
                end = i + ch.len_utf8();
            } else {
                break;
            }
        }
        if let Ok(deg) = rest[..end].parse::<f64>() {
            return (deg, mirror);
        }
    }
    (0.0, mirror)
}

/// 收集 Eagle PCB 库中每个封装的焊盘包围盒（单位 mm；Eagle 默认 mil，<grid ... mil>）。
fn collect_packages(root: roxmltree::Node<'_, '_>, unit_scale: f64) -> HashMap<String, PackageBounds> {
    let mut out: HashMap<String, PackageBounds> = HashMap::new();
    for library in root
        .descendants()
        .filter(|n| n.has_tag_name("library") && n.parent().map(|p| p.has_tag_name("libraries")).unwrap_or(false))
    {
        let lib_name = library.attribute("name").unwrap_or("");
        for package in library
            .children()
            .filter(|n| n.has_tag_name("packages"))
            .flat_map(|p| p.children().filter(|n| n.has_tag_name("package")))
        {
            let pkg_name = package.attribute("name").unwrap_or("");
            let mut bounds = PackageBounds::default();
            for child in package.children() {
                match child.tag_name().name() {
                    "pad" => {
                        let (Some(x), Some(y)) = (f64_attr(child, "x"), f64_attr(child, "y")) else {
                            continue;
                        };
                        let diameter = f64_attr(child, "diameter").unwrap_or(0.0);
                        let drill = f64_attr(child, "drill").unwrap_or(0.0);
                        let d = if diameter > 0.0 { diameter } else { drill };
                        bounds.extend_circle(x * unit_scale, y * unit_scale, d * unit_scale);
                    }
                    "smd" => {
                        let (Some(x), Some(y), Some(dx), Some(dy)) = (
                            f64_attr(child, "x"),
                            f64_attr(child, "y"),
                            f64_attr(child, "dx"),
                            f64_attr(child, "dy"),
                        ) else {
                            continue;
                        };
                        bounds.extend_rect(
                            x * unit_scale,
                            y * unit_scale,
                            dx * unit_scale,
                            dy * unit_scale,
                        );
                    }
                    "hole" => {
                        let (Some(x), Some(y), Some(drill)) = (
                            f64_attr(child, "x"),
                            f64_attr(child, "y"),
                            f64_attr(child, "drill"),
                        ) else {
                            continue;
                        };
                        bounds.extend_circle(x * unit_scale, y * unit_scale, drill * unit_scale);
                    }
                    _ => {}
                }
            }
            if bounds.any {
                out.insert(format!("{lib_name}|{pkg_name}"), bounds.clone());
                out.entry(format!("|{pkg_name}")).or_insert(bounds);
            }
        }
    }
    out
}

fn parse_brd_xml(text: &str) -> Result<EdaParsed, AppError> {
    let doc = parse_xml(text)
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("Eagle PCB XML 解析失败：{e}")))?;
    let root = doc.root_element();
    if !root.has_tag_name("eagle") {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是 Eagle PCB 文件（缺少 eagle 根节点）",
        ));
    }
    let board = root
        .descendants()
        .find(|n| n.has_tag_name("board"))
        .ok_or_else(|| AppError::bad_request("INVALID_FILE", "Eagle PCB 中没有 board 节点"))?;

    // 单位换算：Eagle 9.x 的 board 坐标始终是 mm（与 <grid> 的显示单位无关）；
    // 若板框 Dimension 图层（20）的坐标值看起来像 mil（> 1000 且换算后 > 2000mm），
    // 再退回 mil 换算。
    let mut unit_scale = 1.0_f64;
    if let Some(plain) = board.children().find(|n| n.has_tag_name("plain")) {
        let mut max_coord = 0.0_f64;
        for shape in plain.children() {
            if shape.attribute("layer").map(|l| l.trim() == "20").unwrap_or(false) {
                for attr in ["x1", "x2", "y1", "y2", "x", "y", "radius"] {
                    if let Some(v) = f64_attr(shape, attr) {
                        max_coord = max_coord.max(v.abs());
                    }
                }
            }
        }
        if max_coord > 1000.0 {
            unit_scale = 0.0254;
        }
    }

    let mut builder = BoardBuilder::new();
    let mut thickness = None;
    // 板厚：<param name="thickness" value="..."/> 或在 designrules / board 属性中
    for param in root.descendants().filter(|n| n.has_tag_name("param")) {
        let name = param.attribute("name").unwrap_or("").to_ascii_lowercase();
        if name.contains("thickness") {
            if let Some(v) = param
                .attribute("value")
                .and_then(|s| s.trim().parse::<f64>().ok())
            {
                // 板上 param 单位通常是 mm
                if v > 0.0 && v < 20.0 {
                    thickness = Some(v);
                }
            }
        }
    }
    if let Some(t) = thickness {
        builder.set_thickness(t);
    }

    // 板框：<plain> 下 layer 20 的 wire / circle / rectangle / polygon
    if let Some(plain) = board.children().find(|n| n.has_tag_name("plain")) {
        for shape in plain.children() {
            match shape.tag_name().name() {
                "wire" => {
                    let layer = shape.attribute("layer").unwrap_or("");
                    if layer.trim() != "20" {
                        continue;
                    }
                    let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                        f64_attr(shape, "x1"),
                        f64_attr(shape, "y1"),
                        f64_attr(shape, "x2"),
                        f64_attr(shape, "y2"),
                    ) else {
                        continue;
                    };
                    builder.add_segment(
                        [x1 * unit_scale, -y1 * unit_scale],
                        [x2 * unit_scale, -y2 * unit_scale],
                    );
                }
                "circle" => {
                    let layer = shape.attribute("layer").unwrap_or("");
                    if layer.trim() != "20" {
                        continue;
                    }
                    let (Some(cx), Some(cy), Some(radius)) = (
                        f64_attr(shape, "x"),
                        f64_attr(shape, "y"),
                        f64_attr(shape, "radius"),
                    ) else {
                        continue;
                    };
                    let cx = cx * unit_scale;
                    let cy = -cy * unit_scale;
                    let r = radius * unit_scale;
                    if r > 0.0 {
                        let steps = 32usize;
                        let mut prev = [cx + r, cy];
                        for step in 1..=steps {
                            let a = std::f64::consts::TAU * (step as f64) / (steps as f64);
                            let cur = [cx + r * a.cos(), cy + r * a.sin()];
                            builder.add_segment(prev, cur);
                            prev = cur;
                        }
                    }
                }
                "rectangle" => {
                    let layer = shape.attribute("layer").unwrap_or("");
                    if layer.trim() != "20" {
                        continue;
                    }
                    let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                        f64_attr(shape, "x1"),
                        f64_attr(shape, "y1"),
                        f64_attr(shape, "x2"),
                        f64_attr(shape, "y2"),
                    ) else {
                        continue;
                    };
                    let pts = [
                        [x1 * unit_scale, -y1 * unit_scale],
                        [x2 * unit_scale, -y1 * unit_scale],
                        [x2 * unit_scale, -y2 * unit_scale],
                        [x1 * unit_scale, -y2 * unit_scale],
                    ];
                    builder.set_polygon(&pts);
                }
                "polygon" => {
                    let layer = shape.attribute("layer").unwrap_or("");
                    if layer.trim() != "20" {
                        continue;
                    }
                    let mut points: Vec<[f64; 2]> = Vec::new();
                    for vertex in shape.children().filter(|n| n.has_tag_name("vertex")) {
                        if let (Some(x), Some(y)) = (f64_attr(vertex, "x"), f64_attr(vertex, "y")) {
                            points.push([x * unit_scale, -y * unit_scale]);
                        }
                    }
                    if points.len() >= 3 {
                        builder.set_polygon(&points);
                    }
                }
                _ => {}
            }
        }
    }

    let packages = collect_packages(root, unit_scale);
    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut skipped = 0usize;
    let mut warnings: Vec<ImportWarning> = Vec::new();
    if let Some(elements) = board.children().find(|n| n.has_tag_name("elements")) {
        for element in elements.children().filter(|n| n.has_tag_name("element")) {
            let name = element.attribute("name").unwrap_or("").trim().to_string();
            if name.is_empty() || name.starts_with('#') || name.contains('?') {
                skipped += 1;
                continue;
            }
            let value = element
                .attribute("value")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| element.attribute("package").unwrap_or("").trim().to_string());
            let package = element.attribute("package").unwrap_or("").trim().to_string();
            let library = element.attribute("library").unwrap_or("").trim();
            let mut attrs = read_attributes(element);
            if attrs.value.is_empty() {
                attrs.value = value.clone();
            }
            let (ex, ey) = (
                f64_attr(element, "x").unwrap_or(0.0) * unit_scale,
                f64_attr(element, "y").unwrap_or(0.0) * unit_scale,
            );
            let (rot_deg, mirror) = parse_rot(element.attribute("rot").unwrap_or(""));
            let element_layer = element.attribute("layer").unwrap_or("1").trim();
            let side = if element_layer == "16" || mirror {
                "bottom"
            } else {
                "top"
            };
            // 尺寸
            let (mut width, mut depth, height_mm) =
                package_size(&package, &value, &attrs.description);
            if let Some(bounds) = packages
                .get(&format!("{library}|{package}"))
                .or_else(|| packages.get(&format!("|{package}")))
            {
                if let Some((w, d)) = bounds.size() {
                    if w > 0.0 && d > 0.0 && w < 500.0 && d < 500.0 {
                        width = w;
                        depth = d;
                    }
                }
            }
            builder.add_component(ComponentDraft {
                designator: name.clone(),
                x: ex,
                // Eagle y 向上 → 取反传入 BoardBuilder（其要求 y 向下源坐标）
                y: -ey,
                // Eagle 逆时针为正；y 取反后方向相反，传 -rot 让 Builder 取反得到 +rot
                rotation: -rot_deg,
                side: side.to_string(),
                width,
                depth,
                height_mm,
                package: package.clone(),
            });

            let attributes = extract_attributes(&attrs.extras, &attrs.value, &attrs.description);
            let row = make_row(
                &name,
                &attrs.value,
                &package,
                &attrs.mpn,
                &attrs.manufacturer,
                &attrs.supplier,
                &attrs.supplier_part,
                &attrs.description,
                &attrs.datasheet,
                "",
                attributes,
                None,
            );
            candidates.push(row);
        }
    }
    if candidates.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "未在 Eagle PCB 中识别到可导入的元件",
        ));
    }
    if skipped > 0 {
        warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个无位号 / 位号未标注的元件"),
        ));
    }
    let mut parsed = finalize(candidates, warnings);
    if let Some(model) = builder.build() {
        parsed.board_model = Some(model.to_value());
    }
    Ok(parsed)
}

// ---------------------------------------------------------------------------
// 公共入口
// ---------------------------------------------------------------------------

/// 解析 `.sch`（Eagle 原理图 XML）文本。
pub fn parse_eagle_sch(text: &str) -> Result<EdaParsed, AppError> {
    parse_sch_xml(text)
}

/// 解析 `.brd`（Eagle PCB XML）文本。
pub fn parse_eagle_brd(text: &str) -> Result<EdaParsed, AppError> {
    parse_brd_xml(text)
}

/// 解析 Eagle 工程 ZIP（内含 `.sch` / `.brd`）。
pub fn parse_eagle_zip(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("压缩包解析失败：{e}")))?;
    let mut sch_text: Option<String> = None;
    let mut brd_texts = Vec::new();
    for index in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let lower = name.to_ascii_lowercase();
        if lower.contains("__macosx/") || lower.ends_with("/.ds_store") {
            continue;
        }
        let is_sch = lower.ends_with(".sch");
        let is_brd = lower.ends_with(".brd");
        if !is_sch && !is_brd {
            continue;
        }
        let mut data = Vec::new();
        if entry.read_to_end(&mut data).is_err() {
            continue;
        }
        if data.len() > 64 * 1024 * 1024 {
            continue;
        }
        let text = decode_text(&data);
        if is_sch && sch_text.is_none() {
            sch_text = Some(text);
        } else if is_brd {
            brd_texts.push((name,text));
        }
    }
    let mut parsed = match &sch_text {
        Some(sch) => match parse_sch_xml(sch) {
            Ok(p) => Some(p),
            Err(err) if err.code == "NO_VALID_ROWS" => None,
            Err(err) => return Err(err),
        },
        None => None,
    };
    let mut pcb = None;
    let mut boards = Vec::new();
    for (name,brd) in brd_texts {
        match parse_brd_xml(&brd) {
            Ok(mut p) => {
                if let Some(mut model) = p.board_model.take() {
                    model["name"] = name.into();
                    boards.push(model);
                }
                pcb.get_or_insert(p);
            }
            Err(err) if err.code == "NO_VALID_ROWS" => (),
            Err(err) => return Err(err),
        }
    }
    if let Some(p) = &mut pcb {p.board_model = super::board3d::combine_boards(boards);}
    if parsed.is_none() {
        return pcb.ok_or_else(|| {
            AppError::bad_request(
                "NO_VALID_ROWS",
                "ZIP 中没有可导入的 Eagle 原理图或 PCB（.sch / .brd）",
            )
        });
    }
    if let Some(mut p) = parsed.take() {
        if let Some(board) = pcb.as_mut() {
            if p.board_model.is_none() {
                p.board_model = board.board_model.take();
            }
            p.warnings.append(&mut board.warnings);
        }
        return Ok(p);
    }
    parsed.ok_or_else(|| AppError::bad_request("NO_VALID_ROWS", "未识别到 Eagle 器件"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCH: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<eagle version="9.6.2">
  <drawing>
    <schematic>
      <libraries>
        <library name="rcl">
          <devicesets>
            <deviceset name="R" description="Resistor">
              <devices>
                <device name="0603" package="R0603"/>
                <device name="" package="R0402"/>
              </devices>
            </deviceset>
            <deviceset name="C">
              <devices>
                <device name="0402" package="C0402"/>
              </devices>
            </deviceset>
          </devicesets>
        </library>
      </libraries>
      <parts>
        <part name="R1" library="rcl" deviceset="R" device="0603" value="10k">
          <attribute name="MPN" value="RC0603FR-0710KL"/>
          <attribute name="Manufacturer" value="Yageo"/>
          <attribute name="LCSC Part" value="C25804"/>
        </part>
        <part name="R2" library="rcl" deviceset="R" device="0603" value="10k">
          <attribute name="MPN" value="RC0603FR-0710KL"/>
          <attribute name="Manufacturer" value="Yageo"/>
          <attribute name="LCSC Part" value="C25804"/>
        </part>
        <part name="C1" library="rcl" deviceset="C" device="0402" value="100nF"/>
        <part name="R?" library="rcl" deviceset="R" device="0603" value="1k"/>
        <part name="#PWR1" library="rcl" deviceset="R" device="0603" value="GND"/>
      </parts>
    </schematic>
  </drawing>
</eagle>"##;

    #[test]
    fn parses_eagle_schematic() {
        let parsed = parse_eagle_sch(SCH).expect("eagle sch parsed");
        assert_eq!(parsed.items.len(), 2, "items: {:?}", parsed.items.iter().map(|i| &i.value).collect::<Vec<_>>());
        let r = parsed.items.iter().find(|row| row.value == "10k").expect("10k row");
        assert_eq!(r.designators, "R1,R2");
        assert_eq!(r.qty, 2);
        assert_eq!(r.package, "R0603");
        assert_eq!(r.mpn, "RC0603FR-0710KL");
        assert_eq!(r.manufacturer, "Yageo");
        assert_eq!(r.supplier_part, "C25804");
        let c = parsed.items.iter().find(|row| row.value == "100nF").expect("100nF row");
        assert_eq!(c.designators, "C1");
        assert_eq!(c.package, "C0402");
    }

    const BRD: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<eagle version="9.6.2">
  <drawing>
    <board>
      <plain>
        <wire x1="0" y1="0" x2="25.4" y2="0" width="0.254" layer="20"/>
        <wire x1="25.4" y1="0" x2="25.4" y2="12.7" width="0.254" layer="20"/>
        <wire x1="25.4" y1="12.7" x2="0" y2="12.7" width="0.254" layer="20"/>
        <wire x1="0" y1="12.7" x2="0" y2="0" width="0.254" layer="20"/>
        <wire x1="2.54" y1="2.54" x2="5.08" y2="2.54" width="0.254" layer="21"/>
      </plain>
      <libraries>
        <library name="rcl">
          <packages>
            <package name="R0603">
              <smd name="1" x="-0.8" y="0" dx="0.9" dy="0.8" layer="1"/>
              <smd name="2" x="0.8" y="0" dx="0.9" dy="0.8" layer="1"/>
            </package>
          </packages>
        </library>
      </libraries>
      <elements>
        <element name="R1" library="rcl" package="R0603" value="10k" x="5" y="2.5" rot="R90"/>
        <element name="R2" library="rcl" package="R0603" value="10k" x="8" y="5" rot="MR0"/>
        <element name="H1" library="rcl" package="R0603" value="Hole" x="12" y="7"/>
      </elements>
    </board>
  </drawing>
</eagle>"##;

    #[test]
    fn parses_eagle_board_and_builds_3d() {
        let parsed = parse_eagle_brd(BRD).expect("eagle brd parsed");
        // R1、R2 同型号同封装合并为一行；H1 单独一行
        assert_eq!(parsed.items.len(), 2, "items: {:?}", parsed.items.iter().map(|i| (&i.designators, &i.value)).collect::<Vec<_>>());
        let r = parsed.items.iter().find(|row| row.designators == "R1,R2").expect("R1,R2");
        assert_eq!(r.value, "10k");
        assert_eq!(r.package, "R0603");
        assert_eq!(r.qty, 2);
        let model = parsed.board_model.expect("board model");
        assert_eq!(model["unit"], "mm");
        // Eagle 9.x 板坐标单位为 mm
        assert!((model["board"]["width"].as_f64().unwrap() - 25.4).abs() < 0.01);
        assert!((model["board"]["height"].as_f64().unwrap() - 12.7).abs() < 0.01);
        let comps = model["components"].as_array().unwrap();
        let r1 = comps.iter().find(|c| c["designator"] == "R1").unwrap();
        assert_eq!(r1["side"], "top");
        // 焊盘包围盒 (0.8*2 + 0.9) mm = 2.5mm
        assert!((r1["width"].as_f64().unwrap() - 2.5).abs() < 0.02);
        let r2 = comps.iter().find(|c| c["designator"] == "R2").unwrap();
        assert_eq!(r2["side"], "bottom");
    }
}
