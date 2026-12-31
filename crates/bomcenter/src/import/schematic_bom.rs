//! 只读取器件属性，不执行仿真命令或打开外部库。
use super::eda::{self, EdaParsed};
use crate::error::AppError;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

type Fields<'a> = HashMap<&'a str, &'a str>;

pub fn parse(text: &str, mut format: &'static str) -> Result<(EdaParsed, &'static str), AppError> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |fields: Fields<'_>| {
        let get = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| {
                    fields
                        .get(k)
                        .copied()
                        .filter(|v| !v.is_empty() && *v != "~")
                })
                .unwrap_or("")
                .trim()
        };
        let id = get(&["refdes", "InstName", "Prefix", "pre"]);
        if id.is_empty()
            || id.starts_with('#')
            || id.contains('?')
            || !seen.insert(id.to_uppercase())
        {
            return;
        }
        let value = get(&["Value", "value", "name", "device"]);
        let package = get(&["package", "footprint", "Footprint"]);
        let code = get(&["Supplier Part", "LCSC", "LCSC Part #"]);
        let mpn = get(&["Manufacturer Part", "MPN", "mpn"]);
        if value.is_empty() && code.is_empty() && mpn.is_empty() && package.is_empty() {
            return;
        }
        rows.push(eda::make_row(
            id,
            value,
            &eda::strip_lib_prefix(package),
            mpn,
            get(&["Manufacturer"]),
            get(&["Supplier"]),
            code,
            get(&["Description"]),
            get(&["Datasheet"]),
            "",
            eda::extract_attributes(&[], value, ""),
            None,
        ));
    };
    match format {
        "pads_net" => {
            let mut parts = false;
            for line in text.lines().map(str::trim) {
                if line.starts_with('*') {
                    parts = line.starts_with("*PART*");
                } else if parts {
                    let mut tokens = line.split_whitespace();
                    if let (Some(id), Some(value)) = (tokens.next(), tokens.next()) {
                        let (value, package) = value.split_once('@').unwrap_or((value, ""));
                        add(Fields::from([
                            ("refdes", id),
                            ("value", value),
                            ("package", package),
                        ]));
                    }
                }
            }
        }
        "protel_net" => {
            for block in text.split('[').skip(1) {
                let Some((body, _)) = block.split_once(']') else {
                    continue;
                };
                let mut lines = body.trim_start_matches(['\r', '\n']).lines().map(str::trim);
                if let (Some(id), Some(pkg), Some(v)) = (lines.next(), lines.next(), lines.next()) {
                    add(Fields::from([
                        ("refdes", id),
                        ("package", pkg),
                        ("value", v),
                    ]));
                }
            }
        }
        "xml" => {
            let doc = roxmltree::Document::parse_with_options(
                text,
                roxmltree::ParsingOptions {
                    nodes_limit: 500_000,
                    ..Default::default()
                },
            )
            .map_err(|_| AppError::bad_request("INVALID_FILE", "XML 文件解析失败"))?;
            let root = doc.root_element();
            let tag = match root.tag_name().name() {
                "module" => {
                    format = "fritzing";
                    "instance"
                }
                "export" => {
                    format = "kicad_net";
                    "comp"
                }
                "IPC-2581" => {
                    format = "ipc2581";
                    "Component"
                }
                _ => {
                    return Err(AppError::bad_request(
                        "INVALID_FILE",
                        "支持 Fritzing、KiCad XML 网表和 IPC-2581",
                    ))
                }
            };
            for node in root.descendants().filter(|n| n.tag_name().name() == tag) {
                if node.attribute("populate") == Some("false")
                    || node.children().any(|n| {
                        n.has_tag_name("property")
                            && matches!(n.attribute("name"), Some("dnp" | "exclude_from_bom"))
                    })
                {
                    continue;
                }
                let mut fields = Fields::new();
                if let Some(id) = node.attribute("ref").or_else(|| node.attribute("refDes")) {
                    fields.insert("refdes", id);
                }
                if let Some(pkg) = node.attribute("packageRef") {
                    fields.insert("package", pkg);
                }
                if let Some(value) = node
                    .attribute("part")
                    .or_else(|| node.attribute("moduleIdRef"))
                {
                    fields.insert("device", value);
                }
                for child in node.children().filter(|n| n.is_element()) {
                    let text = child.text().unwrap_or_default();
                    match child.tag_name().name() {
                        "title" => {
                            fields.insert("refdes", text);
                        }
                        "value" | "footprint" => {
                            fields.insert(child.tag_name().name(), text);
                        }
                        "fields" => {
                            for f in child.children().filter(|n| n.has_tag_name("field")) {
                                if let Some(k) = f.attribute("name") {
                                    fields.insert(k, f.text().unwrap_or_default());
                                }
                            }
                        }
                        "property" | "NonstandardAttribute" => {
                            if let (Some(k), Some(v)) =
                                (child.attribute("name"), child.attribute("value"))
                            {
                                let k = match k {
                                    "resistance" | "capacitance" | "inductance" | "VALUE" => {
                                        "value"
                                    }
                                    "manufacturer" => "Manufacturer",
                                    _ => k,
                                };
                                fields.insert(k, v);
                            }
                        }
                        _ => {}
                    }
                }
                add(fields);
            }
        }
        "kicad_legacy" => {
            for chunk in text.split("$Comp").skip(1) {
                let Some((body, _)) = chunk.split_once("$EndComp") else {
                    continue;
                };
                let mut fields = Fields::new();
                for line in body.lines().map(str::trim) {
                    let Some((key, rest)) = line.split_once('"') else {
                        continue;
                    };
                    let Some((v, tail)) = rest.split_once('"') else {
                        continue;
                    };
                    let k = match key.trim() {
                        "F 0" => "refdes",
                        "F 1" => "value",
                        "F 2" => "footprint",
                        "F 3" => "Datasheet",
                        s if s.starts_with("F ") => tail.split('"').nth(1).unwrap_or(""),
                        _ => continue,
                    };
                    fields.insert(k, v);
                }
                add(fields);
            }
        }
        "ltspice_sch" => {
            let mut fields = Fields::new();
            for line in text.lines().map(str::trim) {
                if line.starts_with("SYMBOL ") {
                    add(std::mem::take(&mut fields));
                } else if let Some((k, v)) = line
                    .strip_prefix("SYMATTR ")
                    .and_then(|s| s.split_once(' '))
                {
                    fields.insert(k, v);
                }
            }
            add(fields);
        }
        "geda_sch" => {
            let mut component = false;
            let mut fields = Fields::new();
            for line in text.lines().map(str::trim) {
                if line.starts_with("C ") {
                    component = true;
                    fields.clear();
                } else if line == "}" && component {
                    add(std::mem::take(&mut fields));
                    component = false;
                } else if component {
                    if let Some((k, v)) = line.split_once('=') {
                        fields.insert(k, v);
                    }
                }
            }
        }
        "easyeda" => {
            let root: Value = serde_json::from_str(text)
                .map_err(|_| AppError::bad_request("INVALID_FILE", "标准版 JSON 解析失败"))?;
            format = match root["head"]["docType"].to_string().trim_matches('"') {
                "1" => "easyeda_sch",
                "3" => "easyeda_pcb",
                _ => {
                    return Err(AppError::bad_request(
                        "INVALID_FILE",
                        "仅支持嘉立创标准版单页原理图或 PCB JSON",
                    ))
                }
            };
            for shape in root["shape"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let Some(lib) = shape.strip_prefix("LIB~") else {
                    continue;
                };
                let mut records = lib.split("#@$");
                let raw = records
                    .next()
                    .unwrap_or_default()
                    .split('~')
                    .nth(2)
                    .unwrap_or_default();
                let mut attrs = raw.trim_matches('`').split('`');
                let mut fields = Fields::new();
                while let (Some(k), Some(v)) = (attrs.next(), attrs.next()) {
                    fields.insert(k, v);
                }
                for child in records {
                    let f: Vec<_> = child.split('~').take(24).collect();
                    let content = match f.first() {
                        // 不同标准版导出含有不同数量的字体字段，文本紧邻可见性和对齐方式。
                        Some(&"T") => f
                            .windows(3)
                            .skip(10)
                            .find(|w| {
                                matches!(w[1], "0" | "1")
                                    && matches!(w[2], "start" | "middle" | "end")
                            })
                            .map(|w| &w[0])
                            .or_else(|| f.get(12)),
                        Some(&"TEXT") => f.get(10),
                        _ => None,
                    };
                    if let Some(v) = content {
                        match f[1] {
                            "P" => {
                                fields.insert("Prefix", v);
                            }
                            "N" => {
                                fields.insert("Value", v);
                            }
                            _ => {}
                        }
                    }
                }
                add(fields);
            }
        }
        _ => unreachable!(),
    }
    if rows.is_empty() {
        return Err(AppError::bad_request(
            "NO_VALID_ROWS",
            "未找到具有位号和物料信息的器件，请检查工程或导出 BOM",
        ));
    }
    Ok((eda::finalize(rows, vec![]), format))
}
