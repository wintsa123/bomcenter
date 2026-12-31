//! KiCad 工程解析：`.kicad_sch`（原理图）、`.kicad_pcb`（PCB）与工程 ZIP。
//!
//! - 原理图：解析顶层 `(symbol ...)` 实例，读取 `Reference` / `Value` / `Footprint` /
//!   `Datasheet` / `Description` 以及自定义属性（`MPN`、`LCSC Part`、`Supplier Part`、
//!   `Manufacturer` 等）；跳过电源符号（`power:` 库或位号以 `#` 开头）、`in_bom no`、
//!   `dnp yes` 以及位号含 `?` 的未标注实例。
//! - PCB：解析 `(footprint ...)` 得到每颗元件的位号/数值/封装/属性；板框取 `Edge.Cuts`
//!   层的 `gr_rect` / `gr_line` / `gr_arc` / `gr_circle` / `gr_poly` 与 `fp_*`（封装在板边），
//!   元件尺寸取 `JLC_3D_Size` 属性或焊盘包围盒，高度用 [`package_size`] 估算。
//! - 工程 ZIP：优先用 `.kicad_sch`（若其中有可导出器件）生成 BOM，同时用 `.kicad_pcb`
//!   提供 3D 模型；没有原理图时用 PCB 生成 BOM。

use crate::api_types::{ImportWarning, PreviewRow};
use crate::error::AppError;
use crate::import::board3d::{package_size, BoardBuilder, ComponentDraft};
use crate::import::eda::{extract_attributes, finalize, make_row, strip_lib_prefix, EdaParsed};
use crate::import::table::decode_text;
use std::io::Read;

// ---------------------------------------------------------------------------
// 通用 S-expression 解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum SExpr {
    Atom(String),
    List(Vec<SExpr>),
}

impl SExpr {
    fn as_atom(&self) -> Option<&str> {
        match self {
            SExpr::Atom(s) => Some(s.as_str()),
            SExpr::List(_) => None,
        }
    }

    fn as_list(&self) -> Option<&[SExpr]> {
        match self {
            SExpr::List(items) => Some(items),
            SExpr::Atom(_) => None,
        }
    }

    /// 列表头（第一个原子）。
    fn head(&self) -> Option<&str> {
        self.as_list().and_then(|items| items.first()).and_then(|v| v.as_atom())
    }

    fn items(&self) -> &[SExpr] {
        match self {
            SExpr::List(items) => items,
            SExpr::Atom(_) => &[],
        }
    }

    /// 按头查找第一个匹配的子列表。
    fn child(&self, head: &str) -> Option<&SExpr> {
        self.items().iter().find(|it| it.head() == Some(head))
    }

    /// 按头查找所有匹配的子列表。
    fn children<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a SExpr> + 'a {
        self.items().iter().filter(move |it| it.head() == Some(head))
    }

    fn atom_at(&self, index: usize) -> Option<&str> {
        self.items().get(index).and_then(|v| v.as_atom())
    }

    fn f64_at(&self, index: usize) -> Option<f64> {
        self.atom_at(index).and_then(|s| s.trim().parse::<f64>().ok())
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if b == b';' {
                // 行注释
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn parse(&mut self, depth: usize) -> Result<SExpr, AppError> {
        if depth > 128 {return Err(AppError::bad_request("INVALID_FILE", "KiCad 嵌套过深"));}
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err(AppError::bad_request("INVALID_FILE", "KiCad 文件内容为空或提前结束"));
        }
        match self.bytes[self.pos] {
            b'(' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    if self.pos >= self.bytes.len() {
                        return Err(AppError::bad_request(
                            "INVALID_FILE",
                            "KiCad 文件括号不匹配（缺少右括号）",
                        ));
                    }
                    if self.bytes[self.pos] == b')' {
                        self.pos += 1;
                        break;
                    }
                    items.push(self.parse(depth+1)?);
                }
                Ok(SExpr::List(items))
            }
            b')' => Err(AppError::bad_request(
                "INVALID_FILE",
                "KiCad 文件括号不匹配（多余的右括号）",
            )),
            b'"' => {
                let s = self.parse_quoted()?;
                Ok(SExpr::Atom(s))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if b.is_ascii_whitespace() || b == b'(' || b == b')' || b == b'"' {
                        break;
                    }
                    self.pos += 1;
                }
                let atom = String::from_utf8_lossy(&self.bytes[start..self.pos]).to_string();
                Ok(SExpr::Atom(atom))
            }
        }
    }

    fn parse_quoted(&mut self) -> Result<String, AppError> {
        // 跳过开头的引号
        self.pos += 1;
        let mut out: Vec<u8> = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' && self.pos + 1 < self.bytes.len() {
                let next = self.bytes[self.pos + 1];
                let mapped = match next {
                    b'n' => Some(b'\n'),
                    b't' => Some(b'\t'),
                    b'r' => Some(b'\r'),
                    b'"' => Some(b'"'),
                    b'\\' => Some(b'\\'),
                    _ => None,
                };
                if let Some(m) = mapped {
                    out.push(m);
                    self.pos += 2;
                    continue;
                }
                out.push(b);
                self.pos += 1;
                continue;
            }
            if b == b'"' {
                self.pos += 1;
                return Ok(String::from_utf8_lossy(&out).to_string());
            }
            out.push(b);
            self.pos += 1;
        }
        Err(AppError::bad_request("INVALID_FILE", "KiCad 文件字符串未闭合"))
    }
}

fn parse_root(text: &str) -> Result<SExpr, AppError> {
    let mut parser = Parser::new(text);
    parser.parse(0)
}

// ---------------------------------------------------------------------------
// 属性提取
// ---------------------------------------------------------------------------

struct AttrBag {
    reference: String,
    value: String,
    footprint: String,
    datasheet: String,
    description: String,
    mpn: String,
    manufacturer: String,
    supplier_part: String,
    supplier: String,
    jlc_size: Option<(f64, f64)>,
    extras: Vec<(String, String)>,
}

fn read_properties(sym: &SExpr) -> AttrBag {
    let mut bag = AttrBag {
        reference: String::new(),
        value: String::new(),
        footprint: String::new(),
        datasheet: String::new(),
        description: String::new(),
        mpn: String::new(),
        manufacturer: String::new(),
        supplier_part: String::new(),
        supplier: String::new(),
        jlc_size: None,
        extras: Vec::new(),
    };
    for prop in sym.children("property") {
        let key = prop.atom_at(1).unwrap_or("").trim();
        let val = prop.atom_at(2).unwrap_or("").trim();
        if key.is_empty() {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        match lower.as_str() {
            "reference" => {
                if bag.reference.is_empty() {
                    bag.reference = val.to_string();
                }
            }
            "value" => {
                if bag.value.is_empty() {
                    bag.value = val.to_string();
                }
            }
            "footprint" => {
                if bag.footprint.is_empty() {
                    bag.footprint = val.to_string();
                }
            }
            "datasheet" => {
                if bag.datasheet.is_empty() && val != "~" {
                    bag.datasheet = val.to_string();
                }
            }
            "description" => {
                if bag.description.is_empty() {
                    bag.description = val.to_string();
                }
            }
            "mpn" | "manufacturer part number" | "mfr part number" | "manufacturer_part_number" => {
                if bag.mpn.is_empty() {
                    bag.mpn = val.to_string();
                }
            }
            "manufacturer" | "mfr" => {
                if bag.manufacturer.is_empty() {
                    bag.manufacturer = val.to_string();
                }
            }
            "lcsc" | "lcsc part" | "lcsc part #" | "lcsc part number" | "jlcpcb part #"
            | "jlcpcb part" | "jlc part" | "supplier part" | "supplier part number"
            | "supplier_part" | "supplier part#" => {
                if bag.supplier_part.is_empty() {
                    bag.supplier_part = val.to_string();
                }
            }
            "supplier" => {
                if bag.supplier.is_empty() {
                    bag.supplier = val.to_string();
                }
            }
            "jlc_3d_size" | "jlc 3d size" => {
                let parts: Vec<f64> = val
                    .split_whitespace()
                    .filter_map(|p| p.parse::<f64>().ok())
                    .collect();
                if parts.len() >= 2 {
                    bag.jlc_size = Some((parts[0], parts[1]));
                }
            }
            _ => {
                // 忽略 KiCad 内部属性与 3D 模型引用
                if key.starts_with("ki_")
                    || lower.starts_with("jlc_3dmodel")
                    || lower.starts_with("jlc 3dmodel")
                    || lower.starts_with("jlc_3d_model")
                {
                    continue;
                }
                bag.extras.push((key.to_string(), val.to_string()));
            }
        }
    }
    bag
}

/// 是否为电源符号、无 BOM 或 DNP 的实例。
fn skip_instance(sym: &SExpr, bag: &AttrBag) -> bool {
    if let Some(lib_id) = sym.child("lib_id").and_then(|v| v.atom_at(1)) {
        let lib_id = lib_id.trim();
        if lib_id.starts_with("power:") || lib_id.starts_with("power ") {
            return true;
        }
    }
    let refdes = bag.reference.trim();
    if refdes.is_empty() || refdes.starts_with('#') || refdes.contains('?') {
        return true;
    }
    let flag = |name: &str| -> Option<bool> {
        sym.child(name).and_then(|v| v.atom_at(1)).map(|s| {
            s.eq_ignore_ascii_case("yes") || s == "1" || s.eq_ignore_ascii_case("true")
        })
    };
    if flag("in_bom") == Some(false) {
        return true;
    }
    if flag("dnp") == Some(true) {
        return true;
    }
    false
}

fn row_from_bag(bag: &AttrBag, refdes: &str, source_ref: Option<String>) -> PreviewRow {
    let package = strip_lib_prefix(&bag.footprint);
    let value = if bag.value.trim() == "~" {
        String::new()
    } else {
        bag.value.clone()
    };
    let datasheet = if bag.datasheet.trim() == "~" {
        ""
    } else {
        bag.datasheet.as_str()
    };
    let attributes = extract_attributes(&bag.extras, &value, &bag.description);
    make_row(
        refdes,
        &value,
        &package,
        &bag.mpn,
        &bag.manufacturer,
        &bag.supplier,
        &bag.supplier_part,
        &bag.description,
        datasheet,
        "",
        attributes,
        source_ref,
    )
}

fn empty_parsed_error() -> AppError {
    AppError::bad_request(
        "NO_VALID_ROWS",
        "未在工程中识别到可导入的物料（需要带位号且 in_bom/dnp 允许的器件）",
    )
}

// ---------------------------------------------------------------------------
// 原理图
// ---------------------------------------------------------------------------

/// 解析 `.kicad_sch` 文本。
pub fn parse_netlist(text: &str) -> Result<EdaParsed, AppError> {
    let root = parse_root(text)?;
    let components = root.child("components").ok_or_else(empty_parsed_error)?;
    let mut rows = Vec::new();
    for part in components.children("comp") {
        let field = |name: &str| part.child(name).and_then(|v| v.atom_at(1)).unwrap_or("").to_string();
        let mut bag = read_properties(part);
        bag.reference = field("ref");
        bag.value = field("value");
        bag.footprint = field("footprint");
        bag.datasheet = field("datasheet");
        if skip_instance(part,&bag) || part.children("property").any(|p| matches!(p.child("name").and_then(|n|n.atom_at(1)),Some("dnp" | "exclude_from_bom"))) {continue;}
        if let Some(fields) = part.child("fields") {
            for f in fields.children("field") {
                let value = f.atom_at(2).unwrap_or_default().to_string();
                match f.child("name").and_then(|n|n.atom_at(1)).unwrap_or("").to_lowercase().as_str() {
                    "mpn" => bag.mpn = value,
                    "manufacturer" => bag.manufacturer = value,
                    "lcsc" | "lcsc part #" | "supplier part" => bag.supplier_part = value,
                    _ => {}
                }
            }
        }
        rows.push(row_from_bag(&bag,&bag.reference,None));
    }
    if rows.is_empty() {return Err(empty_parsed_error());}
    Ok(finalize(rows,vec![]))
}

pub fn parse_kicad_sch(text: &str) -> Result<EdaParsed, AppError> {
    let root = parse_root(text)?;
    if root.head() != Some("kicad_sch") {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是 KiCad 原理图文件（缺少 kicad_sch 根节点）",
        ));
    }
    let mut candidates: Vec<PreviewRow> = Vec::new();
    let sheet_ref: Option<String> = root
        .child("title_block")
        .and_then(|tb| tb.child("title").or_else(|| tb.child("rev")))
        .and_then(|t| t.atom_at(1))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut skipped = 0usize;
    for sym in root.children("symbol") {
        // 顶层 symbol 才是放置的实例；lib_symbols 里的 symbol 在 lib_symbols 下
        let bag = read_properties(sym);
        if skip_instance(sym, &bag) {
            if !bag.reference.trim().is_empty() {
                skipped += 1;
            }
            continue;
        }
        let refdes = bag.reference.trim().to_string();
        let row = row_from_bag(&bag, &refdes, sheet_ref.clone());
        candidates.push(row);
    }
    let mut warnings: Vec<ImportWarning> = Vec::new();
    if skipped > 0 {
        warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个电源符号 / 无位号 / DNP / in_bom=no 的器件"),
        ));
    }
    if candidates.is_empty() {
        return Err(empty_parsed_error());
    }
    Ok(finalize(candidates, warnings))
}

// ---------------------------------------------------------------------------
// PCB
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
struct FpPadBounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    any: bool,
}

impl FpPadBounds {
    fn extend(&mut self, x: f64, y: f64, rot_deg: f64, w: f64, h: f64) {
        // 焊盘中心在封装坐标系内 (x, y)，尺寸 (w, h)，绕中心旋转 rot_deg
        // 取旋转后的包围盒半宽/半高
        let rad = rot_deg.to_radians();
        let (s, c) = (rad.sin().abs(), rad.cos().abs());
        let half_w = (w / 2.0) * c + (h / 2.0) * s;
        let half_h = (w / 2.0) * s + (h / 2.0) * c;
        self.extend_rect(x - half_w, y - half_h, x + half_w, y + half_h);
    }

    fn extend_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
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
        Some((self.max_x - self.min_x, self.max_y - self.min_y))
    }
}

/// 解析 `.kicad_pcb` 文本。
pub fn parse_kicad_pcb(text: &str) -> Result<EdaParsed, AppError> {
    let root = parse_root(text)?;
    if root.head() != Some("kicad_pcb") {
        return Err(AppError::bad_request(
            "INVALID_FILE",
            "不是 KiCad PCB 文件（缺少 kicad_pcb 根节点）",
        ));
    }
    let mut builder = BoardBuilder::new();
    if let Some(thickness) = root
        .child("general")
        .and_then(|g| g.child("thickness"))
        .and_then(|t| t.f64_at(1))
    {
        builder.set_thickness(thickness);
    }

    // ---- 板框：Edge.Cuts 层的图形 ----
    for gr in root.items().iter() {
        let head = gr.head().unwrap_or("");
        if !matches!(
            head,
            "gr_rect" | "gr_line" | "gr_arc" | "gr_circle" | "gr_poly" | "gr_curve"
        ) {
            continue;
        }
        let is_edge = gr
            .child("layer")
            .and_then(|l| l.atom_at(1))
            .map(|s| s.eq_ignore_ascii_case("Edge.Cuts"))
            .unwrap_or(false);
        if !is_edge {
            continue;
        }
        add_graphic(gr, head, &mut builder, [0.0, 0.0], 0.0);
    }

    // ---- 元件 ----
    let mut candidates: Vec<PreviewRow> = Vec::new();
    let mut skipped = 0usize;
    let nets: std::collections::HashMap<_,_> = root.children("net")
        .filter_map(|n| Some((n.atom_at(1)?,n.atom_at(2)?))).collect();
    let net_name = |item:&SExpr| -> String {
        let Some(net) = item.child("net") else {return String::new()};
        let id=net.atom_at(1).unwrap_or("");
        net.atom_at(2).or_else(||nets.get(id).copied())
            .unwrap_or(if id.parse::<u32>().is_ok() {""} else {id}).to_string()
    };
    let mut pads = Vec::new();
    let mut pins = Vec::new();
    let mut pin_names = Vec::new();
    let mut models = std::collections::HashMap::new();
    for via in root.children("via") {
        if let Some(at)=via.child("at") {
            let size=via.child("size").and_then(|v|v.f64_at(1)).unwrap_or(0.);
            let drill=via.child("drill").and_then(|v|v.f64_at(1)).unwrap_or(0.);
            pads.push([at.f64_at(1).unwrap_or(0.),at.f64_at(2).unwrap_or(0.),size,size,0.,drill,0.]);
            pin_names.push(None);
            pins.push((String::new(),String::new(),net_name(via)));
        }
    }
    for fp in root.children("footprint").chain(root.children("module")) {
        let mut bag = read_properties(fp);
        // 封装名（无属性时用作封装字段）
        let fp_name = fp.atom_at(1).unwrap_or("").trim().to_string();
        // 位号：优先 Reference 属性，其次 fp_text reference
        if bag.reference.trim().is_empty() {
            for text_node in fp.children("fp_text") {
                if text_node.atom_at(1).map(|s| s.eq_ignore_ascii_case("reference")).unwrap_or(false)
                {
                    bag.reference = text_node.atom_at(2).unwrap_or("").trim().to_string();
                    break;
                }
            }
        }
        if bag.value.trim().is_empty() {
            for text_node in fp.children("fp_text") {
                if text_node.atom_at(1).map(|s| s.eq_ignore_ascii_case("value")).unwrap_or(false) {
                    bag.value = text_node.atom_at(2).unwrap_or("").trim().to_string();
                    break;
                }
            }
        }
        if bag.footprint.trim().is_empty() {
            bag.footprint = fp_name.clone();
        }
        let refdes = bag.reference.trim().to_string();
        if refdes.is_empty() || refdes.starts_with('#') || refdes.contains('?') {
            skipped += 1;
            continue;
        }
        // 板边元件不在 Edge.Cuts 上，直接用 (fp_*) 图形汇总到板框
        for child in fp.items() {
            let head = child.head().unwrap_or("");
            if head.starts_with("fp_") && matches!(
                head,
                "fp_line" | "fp_arc" | "fp_circle" | "fp_poly" | "fp_rect" | "fp_curve"
            ) {
                let is_edge = child
                    .child("layer")
                    .and_then(|l| l.atom_at(1))
                    .map(|s| s.eq_ignore_ascii_case("Edge.Cuts"))
                    .unwrap_or(false);
                if is_edge {
                    let at = fp
                        .child("at")
                        .map(|a| [a.f64_at(1).unwrap_or(0.0), a.f64_at(2).unwrap_or(0.0)])
                        .unwrap_or([0.0, 0.0]);
                    // fp 坐标相对封装原点；kicad_pcb 中封装内的图形坐标是封装本地坐标
                    add_graphic(child, head, &mut builder, at, 0.0);
                }
            }
        }

        // 3D 元件放置（位置/角度/层）
        let at = fp.child("at");
        let fx = at.and_then(|a| a.f64_at(1)).unwrap_or(0.0);
        let fy = at.and_then(|a| a.f64_at(2)).unwrap_or(0.0);
        let frot = at.and_then(|a| a.f64_at(3)).unwrap_or(0.0);
        let side = fp
            .child("layer")
            .and_then(|l| l.atom_at(1))
            .map(|l| if l.eq_ignore_ascii_case("B.Cu") { "bottom" } else { "top" })
            .unwrap_or("top");

        // 元件尺寸：JLC_3D_Size 优先，其次 pad 包围盒，再次按封装名估算
        let mut bounds = FpPadBounds::default();
        for pad in fp.children("pad") {
            let (Some(px), Some(py)) = (
                pad.child("at").and_then(|a| a.f64_at(1)),
                pad.child("at").and_then(|a| a.f64_at(2)),
            ) else {
                continue;
            };
            let prot = pad
                .child("at")
                .and_then(|a| a.f64_at(3))
                .unwrap_or(0.0);
            let pw = pad.child("size").and_then(|s| s.f64_at(1)).unwrap_or(0.0);
            let ph = pad.child("size").and_then(|s| s.f64_at(2)).unwrap_or(0.0);
            if pw > 0.0 && ph > 0.0 {
                bounds.extend(px, py, prot - frot, pw, ph);
                let (s,c)=frot.to_radians().sin_cos();
                let drill=pad.child("drill").and_then(|v|v.f64_at(1).or_else(||v.f64_at(2))).unwrap_or(0.);
                let layer=if drill>0. {12.} else if side=="bottom" {2.} else {1.};
                pads.push([fx+px*c+py*s,fy+py*c-px*s,pw,ph,prot,drill,layer]);
                pin_names.push(pad.child("pinfunction").and_then(|v|v.atom_at(1)).map(str::to_owned));
                pins.push((refdes.clone(),pad.atom_at(1).unwrap_or_default().to_string(),net_name(pad)));
            }
        }
        let value = if bag.value.trim() == "~" {
            String::new()
        } else {
            bag.value.clone()
        };
        let package = strip_lib_prefix(&bag.footprint);
        let (mut width, mut depth, height_mm) =
            package_size(&package, &value, &bag.description);
        let (mut cx, mut cy) = (fx, fy);
        if let Some((sx, sy)) = bag.jlc_size {
            if sx > 0.0 && sy > 0.0 && sx < 500.0 && sy < 500.0 {
                width = sx;
                depth = sy;
            }
        } else if let Some((bw, bh)) = bounds.size() {
            if bw > 0.0 && bh > 0.0 && bw < 500.0 && bh < 500.0 {
                width = bw;
                depth = bh;
                // KiCad 封装原点可能在 1 号引脚，焊盘中心需转到板坐标。
                let dx = (bounds.min_x + bounds.max_x) / 2.0;
                let dy = (bounds.min_y + bounds.max_y) / 2.0;
                let (sin, cos) = frot.to_radians().sin_cos();
                cx += dx * cos + dy * sin;
                cy += dy * cos - dx * sin;
            }
        }
        // BOM 行（DNP/in_bom 字段判断）：被排除的封装既不入 BOM 也不进 3D 模型
        let excluded = fp
            .child("attr")
            .map(|attr| {
                attr.items().iter().any(|it| match it.as_atom() {
                    Some(s) => s == "dnp" || s == "exclude_from_bom" || s == "board_only",
                    None => false,
                })
            })
            .unwrap_or(false);
        if excluded {
            skipped += 1;
            continue;
        }
        if let Some(shape)=fp.child("model") {
            if let Some(path)=shape.atom_at(1) {
                let path=path.replace('\\',"/");
                let file=path.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
                let xyz=|key:&str,default:f64| {
                    let vec=shape.child(key).and_then(|node|node.child("xyz"));
                    [1,2,3].map(|i|vec.and_then(|n|n.f64_at(i)).filter(|x|x.is_finite() && x.abs()<10000.).unwrap_or(default))
                };
                models.insert(refdes.clone(),(fx,fy,serde_json::json!({
                    "path":file,"offset":xyz("offset",0.),"scale":xyz("scale",1.),"rotate":xyz("rotate",0.)
                })));
            }
        }
        builder.add_component(ComponentDraft {
            designator: refdes.clone(),
            x: cx,
            y: cy,
            // KiCad 使用逆时针角度，Builder 接收屏幕坐标系的顺时针角度。
            rotation: -frot,
            side: side.to_string(),
            width,
            depth,
            height_mm,
            package: package.clone(),
        });
        let mut extra_attrs = bag.extras.clone();
        // PCB 的封装名作为 package 用；把 FP 本身的描述合并进 description
        if bag.description.trim().is_empty() {
            if let Some(descr) = fp.child("descr").and_then(|d| d.atom_at(1)) {
                bag.description = descr.trim().to_string();
            }
        }
        extra_attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("Footprint"));
        let attributes = extract_attributes(&extra_attrs, &value, &bag.description);
        let row = make_row(
            &refdes,
            &value,
            &package,
            &bag.mpn,
            &bag.manufacturer,
            &bag.supplier,
            &bag.supplier_part,
            &bag.description,
            if bag.datasheet.trim() == "~" { "" } else { bag.datasheet.as_str() },
            "",
            attributes,
            None,
        );
        candidates.push(row);
    }

    if candidates.is_empty() {
        return Err(empty_parsed_error());
    }
    let mut parsed = finalize(candidates, Vec::new());
    if let Some((model,[x,y])) = builder.build_with_origin(false) {
        let top = y+model.board.height;
        let mut value = model.to_value();
        for p in &mut pads {
            p[0] -= x;
            p[1] = top-p[1];
        }
        let mut traces = Vec::new();
        let mut trace_nets = Vec::new();
        let mut layers = std::collections::BTreeMap::new();
        let mut copper_layer = |item: &SExpr| -> Option<u8> {
            let name = item.child("layer")?.atom_at(1)?;
            match name {
                "F.Cu" => Some(1),
                "B.Cu" => Some(2),
                _ => {
                    let i = name.strip_prefix("In")?.strip_suffix(".Cu")?.parse::<u8>().ok()?;
                    if !(1..=32).contains(&i) { return None; }
                    layers.entry(i + 14).or_insert_with(|| name.to_owned());
                    Some(i + 14)
                }
            }
        };
        for line in root.children("segment") {
            let (Some(a),Some(b))=(line.child("start"),line.child("end")) else {continue};
            let Some(layer) = copper_layer(line) else { continue };
            let width=line.child("width").and_then(|v|v.f64_at(1)).unwrap_or(0.15);
            if let (Some(x1),Some(y1),Some(x2),Some(y2))=(a.f64_at(1),a.f64_at(2),b.f64_at(1),b.f64_at(2)){
                traces.push([x1-x,top-y1,x2-x,top-y2,width,layer as f64]);
                trace_nets.push(net_name(line));
            }
        }
        // 仅使用已填充铜区，设计边界可能包含实际避空或禁止布铜的部分。
        let mut zones = Vec::new();
        for zone in root.children("zone") {
            let net = zone.child("net_name").and_then(|v| v.atom_at(1))
                .map(str::to_owned).unwrap_or_else(|| net_name(zone));
            for fill in zone.children("filled_polygon") {
                use std::fmt::Write;
                let Some(layer) = copper_layer(fill).or_else(|| copper_layer(zone)) else { continue };
                let Some(pts) = fill.child("pts") else { continue };
                let mut path = String::new();
                let mut count = 0;
                for xy in pts.children("xy") {
                    let (Some(u), Some(v)) = (xy.f64_at(1), xy.f64_at(2)) else { count = 0; break };
                    if !u.is_finite() || !v.is_finite() { count = 0; break; }
                    let cmd = if count == 0 { 'M' } else { 'L' };
                    write!(path, "{cmd}{:.4} {:.4}", u - x, top - v).unwrap();
                    count += 1;
                }
                if count >= 3 {
                    path.push('Z');
                    zones.push((layer, net.clone(), path));
                }
            }
        }
        value["zones"] = serde_json::json!(zones);
        for c in value["components"].as_array_mut().into_iter().flatten() {
            if let Some((fx,fy,model))=models.get(c["designator"].as_str().unwrap_or("")) {
                c["cad"]=model.clone();
                c["cad"]["origin"]=serde_json::json!([fx-x,top-fy]);
            }
        }
        value["layers"]=serde_json::json!(layers);
        value["pads"]=serde_json::json!(pads);
        value["pins"]=serde_json::json!(pins);
        value["pin_names"]=serde_json::json!(pin_names);
        value["traces"]=serde_json::json!(traces);
        value["trace_nets"]=serde_json::json!(trace_nets);
        parsed.board_model = Some(value);
    }
    if skipped > 0 {
        parsed.warnings.push(crate::import::warning(
            None,
            "info",
            "EDA_SKIPPED",
            format!("已跳过 {skipped} 个无位号 / DNP / 仅板图的封装"),
        ));
    }
    Ok(parsed)
}

/// 把一个 KiCad 图形节点（gr_*/fp_*）转换到板坐标并加入板框。
/// `offset` 是封装原点（fp_* 在 kicad_pcb 顶层坐标下本身已是绝对坐标；此参数为 0）。
fn add_graphic(node: &SExpr, head: &str, builder: &mut BoardBuilder, _offset: [f64; 2], _rot: f64) {
    let point_at = |name: &str, _idx: usize| -> Option<(f64, f64)> {
        node.child(name).and_then(|p| {
            let x = p.f64_at(1)?;
            let y = p.f64_at(2)?;
            Some((x, y))
        })
    };
    let kind = head.trim_start_matches("gr_").trim_start_matches("fp_");
    match kind {
        "rect" => {
            if let (Some((x0, y0)), Some((x1, y1))) = (point_at("start", 0), point_at("end", 0)) {
                builder.add_segment([x0, y0], [x1, y0]);
                builder.add_segment([x1, y0], [x1, y1]);
                builder.add_segment([x1, y1], [x0, y1]);
                builder.add_segment([x0, y1], [x0, y0]);
            }
        }
        "line" => {
            if let (Some((x0, y0)), Some((x1, y1))) = (point_at("start", 0), point_at("end", 0)) {
                builder.add_segment([x0, y0], [x1, y1]);
            }
        }
        "arc" => {
            // start / mid / end：采样成折线
            if let (Some((x0, y0)), Some((xm, ym)), Some((x1, y1))) =
                (point_at("start", 0), point_at("mid", 0), point_at("end", 0))
            {
                if let Some(center) = circle_from_3_points([x0, y0], [xm, ym], [x1, y1]) {
                    let (cx, cy, r) = center;
                    let a0 = (y0 - cy).atan2(x0 - cx);
                    let am = (ym - cy).atan2(xm - cx);
                    let a1 = (y1 - cy).atan2(x1 - cx);
                    // 判断弧方向：mid 在中点路径上
                    let mut sweep = a1 - a0;
                    while sweep <= -std::f64::consts::PI {
                        sweep += std::f64::consts::TAU;
                    }
                    while sweep > std::f64::consts::PI {
                        sweep -= std::f64::consts::TAU;
                    }
                    let ccw_sweep = {
                        let mut s = a1 - a0;
                        while s < 0.0 {
                            s += std::f64::consts::TAU;
                        }
                        s
                    };
                    let mid_ccw = {
                        let mut s = am - a0;
                        while s < 0.0 {
                            s += std::f64::consts::TAU;
                        }
                        s
                    };
                    let total = if mid_ccw <= ccw_sweep { ccw_sweep } else { sweep };
                    let steps = 16usize;
                    let mut prev = [cx + r * a0.cos(), cy + r * a0.sin()];
                    for step in 1..=steps {
                        let a = a0 + total * (step as f64) / (steps as f64);
                        let cur = [cx + r * a.cos(), cy + r * a.sin()];
                        builder.add_segment(prev, cur);
                        prev = cur;
                    }
                } else {
                    builder.add_segment([x0, y0], [xm, ym]);
                    builder.add_segment([xm, ym], [x1, y1]);
                }
            }
        }
        "circle" => {
            if let (Some((cx, cy)), Some((ex, ey))) = (point_at("center", 0), point_at("end", 0)) {
                let r = ((ex - cx).powi(2) + (ey - cy).powi(2)).sqrt();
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
        }
        "poly" => {
            if let Some(pts) = node.child("pts") {
                let mut prev: Option<[f64; 2]> = None;
                let mut first: Option<[f64; 2]> = None;
                for xy in pts.children("xy") {
                    if let (Some(x), Some(y)) = (xy.f64_at(1), xy.f64_at(2)) {
                        let p = [x, y];
                        if let Some(pp) = prev {
                            builder.add_segment(pp, p);
                        } else {
                            first = Some(p);
                        }
                        prev = Some(p);
                    }
                }
                if let (Some(pp), Some(f)) = (prev, first) {
                    builder.add_segment(pp, f);
                }
            }
        }
        _ => {}
    }
}

/// 由弧上三点求圆心与半径。
fn circle_from_3_points(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<(f64, f64, f64)> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-9 {
        return None;
    }
    let ux = ((a[0] * a[0] + a[1] * a[1]) * (b[1] - c[1])
        + (b[0] * b[0] + b[1] * b[1]) * (c[1] - a[1])
        + (c[0] * c[0] + c[1] * c[1]) * (a[1] - b[1]))
        / d;
    let uy = ((a[0] * a[0] + a[1] * a[1]) * (c[0] - b[0])
        + (b[0] * b[0] + b[1] * b[1]) * (a[0] - c[0])
        + (c[0] * c[0] + c[1] * c[1]) * (b[0] - a[0]))
        / d;
    let r = ((a[0] - ux).powi(2) + (a[1] - uy).powi(2)).sqrt();
    if !r.is_finite() || r <= 0.0 {
        return None;
    }
    Some((ux, uy, r))
}

// ---------------------------------------------------------------------------
// 工程 ZIP
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct ProjectArchive {
    sch_texts: Vec<(String, String)>,
    pcb_texts: Vec<(String,String)>,
    steps: std::collections::BTreeMap<String,String>,
}

fn read_zip_texts(bytes: &[u8]) -> Result<ProjectArchive, AppError> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| AppError::bad_request("INVALID_FILE", format!("压缩包解析失败：{e}")))?;
    let mut out = ProjectArchive::default();
    let mut remaining=16*1024*1024usize;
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
        if lower.ends_with(".step") || lower.ends_with(".stp") {
            use base64::Engine;
            let limit=remaining.min(8<<20);
            if entry.size()>limit as u64 {continue}
            let mut data=Vec::new();
            if entry.take(limit as u64+1).read_to_end(&mut data).is_ok() && data.len()<=limit && data.starts_with(b"ISO-10303-21;") {
                remaining-=data.len();
                let key=lower.rsplit('/').next().unwrap_or("").to_string();
                // 不猜测同名模型的目录归属。
                out.steps.entry(key).and_modify(|s|s.clear()).or_insert_with(||base64::engine::general_purpose::STANDARD.encode(data));
            }
            continue;
        }
        let is_sch = lower.ends_with(".kicad_sch");
        let is_pcb = lower.ends_with(".kicad_pcb");
        if !is_sch && !is_pcb {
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
        if is_sch {
            out.sch_texts.push((name, text));
        } else {
            out.pcb_texts.push((name,text));
        }
    }
    Ok(out)
}

fn parse_zip(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    let archive = read_zip_texts(bytes)?;
    let mut warnings: Vec<ImportWarning> = Vec::new();

    // PCB 3D 模型（单独解析，即使 BOM 来自原理图也要带上）
    let mut boards = Vec::new();
    let mut pcb_bom: Option<EdaParsed> = None;
    for (name,pcb) in &archive.pcb_texts {
        match parse_kicad_pcb(pcb) {
            Ok(parsed) => {
                if let Some(mut model) = parsed.board_model.clone() {
                    model["name"] = name.clone().into();
                    boards.push(model);
                }
                pcb_bom.get_or_insert(parsed);
            }
            Err(err) => {
                warnings.push(crate::import::warning(
                    None,
                    "warn",
                    "PCB_PARSE_FAILED",
                    format!("PCB 文件解析失败，3D 预览不可用：{}", err.message),
                ));
            }
        }
    }

    // 原理图 BOM：多个 .kicad_sch 可能包含子图/层级；把每个顶层实例都放进来（去重交给 finalize）
    let mut sch_candidates: Vec<PreviewRow> = Vec::new();
    let mut sch_ok = false;
    for (name, text) in &archive.sch_texts {
        match parse_kicad_sch(text) {
            Ok(parsed) => {
                if !parsed.items.is_empty() {
                    sch_ok = true;
                    sch_candidates.extend(parsed.items);
                }
                warnings.extend(parsed.warnings);
            }
            Err(err) if err.code == "NO_VALID_ROWS" => {
                // 子图或空原理图：忽略
                tracing::debug!(name, "kicad 子图未找到器件");
            }
            Err(err) => {
                warnings.push(crate::import::warning(
                    None,
                    "warn",
                    "SCH_PARSE_FAILED",
                    format!("{name}：{}", err.message),
                ));
            }
        }
    }

    if !archive.steps.is_empty() && !boards.is_empty() {
        let mut embedded=serde_json::Map::new();
        for board in &boards {
            for part in board["components"].as_array().into_iter().flatten() {
                if let Some(file)=part["cad"]["path"].as_str().and_then(|p|p.rsplit('/').next()) {
                    let key=file.to_lowercase();
                    if let Some(data)=archive.steps.get(&key).filter(|s|!s.is_empty()) {
                        embedded.entry(key).or_insert_with(||data.clone().into());
                    }
                }
            }
        }
        boards[0]["embedded_steps"]=serde_json::Value::Object(embedded);
    }
    if sch_ok {
        let mut parsed = finalize(sch_candidates, warnings);
        parsed.board_model = super::board3d::combine_boards(boards);
        return Ok(parsed);
    }
    if let Some(mut pcb) = pcb_bom {
        pcb.board_model = super::board3d::combine_boards(boards);
        pcb.warnings.extend(warnings);
        return Ok(pcb);
    }
    Err(empty_parsed_error())
}

// ---------------------------------------------------------------------------
// 公共别名（供 import/mod.rs 调用）
// ---------------------------------------------------------------------------

/// 解析 KiCad 工程 ZIP（`.zip` 内含 `.kicad_sch` / `.kicad_pcb`）。
pub fn parse_kicad_zip(bytes: &[u8]) -> Result<EdaParsed, AppError> {
    parse_zip(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCH: &str = r##"(kicad_sch
  (version 20250114)
  (generator "eeschema")
  (title_block (title "Demo"))
  (lib_symbols
    (symbol "Device:R"
      (property "Reference" "R" (at 0 0 0))
      (property "Value" "R" (at 0 0 0))
    )
  )
  (symbol
    (lib_id "Device:R")
    (at 10 10 0)
    (unit 1)
    (in_bom yes)
    (dnp no)
    (property "Reference" "R1" (at 0 0 0))
    (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 0 0 0))
    (property "Datasheet" "~" (at 0 0 0))
    (property "Manufacturer" "Yageo" (at 0 0 0))
    (property "MPN" "RC0603FR-0710KL" (at 0 0 0))
    (property "LCSC Part" "C25804" (at 0 0 0))
  )
  (symbol
    (lib_id "Device:C")
    (at 20 10 0)
    (unit 1)
    (in_bom yes)
    (dnp no)
    (property "Reference" "C1" (at 0 0 0))
    (property "Value" "100nF" (at 0 0 0))
    (property "Footprint" "Capacitor_SMD:C_0402_1005Metric" (at 0 0 0))
  )
  (symbol
    (lib_id "Device:R")
    (at 30 10 0)
    (unit 1)
    (in_bom no)
    (property "Reference" "R99" (at 0 0 0))
    (property "Value" "0" (at 0 0 0))
  )
  (symbol
    (lib_id "power:+3V3")
    (at 0 0 0)
    (property "Reference" "#PWR01" (at 0 0 0))
    (property "Value" "+3V3" (at 0 0 0))
  )
  (symbol
    (lib_id "Device:R")
    (at 40 10 0)
    (unit 1)
    (in_bom yes)
    (dnp yes)
    (property "Reference" "R2" (at 0 0 0))
    (property "Value" "4.7k" (at 0 0 0))
  )
  (symbol
    (lib_id "Device:R")
    (at 50 10 0)
    (unit 1)
    (in_bom yes)
    (dnp no)
    (property "Reference" "R?" (at 0 0 0))
    (property "Value" "1k" (at 0 0 0))
  )
  (symbol
    (lib_id "Device:R")
    (at 60 10 0)
    (unit 1)
    (in_bom yes)
    (dnp no)
    (property "Reference" "R3" (at 0 0 0))
    (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 0 0 0))
    (property "Manufacturer" "Yageo" (at 0 0 0))
    (property "MPN" "RC0603FR-0710KL" (at 0 0 0))
    (property "LCSC Part" "C25804" (at 0 0 0))
  )
)"##;

    #[test]
    fn parses_schematic_and_filters_special_symbols() {
        let parsed = parse_kicad_sch(SCH).expect("sch parsed");
        // R1 + R3 合并为一行；C1 单独一行
        assert_eq!(parsed.items.len(), 2, "items: {:?}", parsed.items);
        let r = parsed
            .items
            .iter()
            .find(|row| row.value == "10k")
            .expect("10k row");
        assert_eq!(r.designators, "R1,R3");
        assert_eq!(r.qty, 2);
        assert_eq!(r.mpn, "RC0603FR-0710KL");
        assert_eq!(r.manufacturer, "Yageo");
        assert_eq!(r.supplier_part, "C25804");
        assert_eq!(r.package, "R_0603_1608Metric");
        let c = parsed
            .items
            .iter()
            .find(|row| row.value == "100nF")
            .expect("100nF row");
        assert_eq!(c.designators, "C1");
        assert_eq!(c.qty, 1);
    }

    #[test]
    fn rejects_non_kicad_text() {
        let err = parse_kicad_sch("(foo)").unwrap_err();
        assert_eq!(err.code, "INVALID_FILE");
        let err = parse_kicad_sch("not s-expr").unwrap_err();
        assert_eq!(err.code, "INVALID_FILE");
    }

    #[test]
    fn empty_schematic_returns_no_valid_rows() {
        let text = r#"(kicad_sch (version 1) (lib_symbols))"#;
        let err = parse_kicad_sch(text).unwrap_err();
        assert_eq!(err.code, "NO_VALID_ROWS");
    }

    const PCB: &str = r#"(kicad_pcb
  (version 20241229)
  (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts") (stroke (width 0.15) (type solid)))
  (footprint "Resistor_SMD:R_0603"
    (layer "F.Cu")
    (at 5 5 90)
    (property "Reference" "R1" (at 0 0 0))
    (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "Resistor_SMD:R_0603" (at 0 0 0))
    (property "JLC_3D_Size" "1.6 0.8" (at 0 0 0))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.8))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.8))
  )
  (footprint "Package_SO:SOIC-8_3.9x4.9mm"
    (layer "B.Cu")
    (at 15 5 0)
    (attr smd)
    (property "Reference" "U1" (at 0 0 0))
    (property "Value" "LM358" (at 0 0 0))
    (pad "1" smd rect (at -2.7 -1.9) (size 1.2 0.6))
    (pad "2" smd rect (at 2.7 1.9) (size 1.2 0.6))
  )
  (footprint "Mounting:Hole"
    (layer "F.Cu")
    (at 10 10 0)
    (attr board_only)
    (property "Reference" "H1" (at 0 0 0))
  )
)"#;

    #[test]
    fn parses_pcb_and_builds_board_model() {
        let parsed = parse_kicad_pcb(PCB).expect("pcb parsed");
        assert_eq!(parsed.items.len(), 2);
        let u1 = parsed.items.iter().find(|r| r.designators == "U1").expect("U1");
        assert_eq!(u1.value, "LM358");
        assert_eq!(u1.package, "SOIC-8_3.9x4.9mm");
        let r1 = parsed.items.iter().find(|r| r.designators == "R1").expect("R1");
        assert_eq!(r1.value, "10k");
        let model = parsed.board_model.expect("board model");
        assert_eq!(model["unit"], "mm");
        assert_eq!(model["board"]["width"], 20.0);
        assert_eq!(model["board"]["height"], 10.0);
        assert_eq!(model["board"]["thickness"], 1.6);
        let comps = model["components"].as_array().unwrap();
        assert_eq!(comps.len(), 2);
        let u1m = comps.iter().find(|c| c["designator"] == "U1").unwrap();
        assert_eq!(u1m["side"], "bottom");
        // 焊盘包围盒：(2.7*2 + 1.2) x (1.9*2 + 0.6) = 6.6 x 4.4
        assert!((u1m["width"].as_f64().unwrap() - 6.6).abs() < 0.01);
        assert!((u1m["height"].as_f64().unwrap() - 4.4).abs() < 0.01);
    }

    #[test]
    fn only_filled_copper_is_exported_for_highlighting() {
        let pcb = PCB.replace("(version 20241229)", r#"
            (zone (net_name "VDD") (layer "In2.Cu")
              (polygon (pts (xy 0 0) (xy 12 0) (xy 12 10)))
              (filled_polygon (pts (xy 1 2) (xy 3 4) (xy 1 5))))
        "#);
        let model = parse_kicad_pcb(&pcb).unwrap().board_model.unwrap();
        assert_eq!(model["zones"], serde_json::json!([
            [16, "VDD", "M1.0000 8.0000L3.0000 6.0000L1.0000 5.0000Z"]
        ]));
    }

    #[test]
    fn offset_pad_center_follows_footprint_rotation() {
        let pcb = PCB.replace("(at 15 5 0)", "(at 15 5 90)")
            .replace("(at -2.7 -1.9)", "(at -1.7 -1.9 90)")
            .replace("(at 2.7 1.9)", "(at 3.7 1.9 90)");
        let model = parse_kicad_pcb(&pcb).unwrap().board_model.unwrap();
        let u = &model["components"][1];
        assert_eq!(u["rotation"], 90.0);
        assert_eq!(u["x"], 15.0);
        assert_eq!(u["y"], 6.0);
        assert_eq!(u["width"], 6.6);
    }

    #[test]
    fn parses_arc_board_outline() {
        let text = r#"(kicad_pcb
  (gr_line (start 0 0) (end 10 0) (layer "Edge.Cuts"))
  (gr_arc (start 10 0) (mid 11 1) (end 10 2) (layer "Edge.Cuts"))
  (gr_line (start 10 2) (end 0 2) (layer "Edge.Cuts"))
  (gr_line (start 0 2) (end 0 0) (layer "Edge.Cuts"))
)"#;
        // 没有元件是否返回 NO_VALID_ROWS？
        let err = parse_kicad_pcb(text).unwrap_err();
        assert_eq!(err.code, "NO_VALID_ROWS");
    }
}
