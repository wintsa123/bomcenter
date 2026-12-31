//! 0.3.0 新功能集成测试：
//! - 导入工程默认物料不入物料库（in_library=false），工程 `pending_part_count`；
//! - 添加到物料库（按数量入库、再次入库 skipped、库存流水）；
//! - 缺料口径（is_shortage / shortage_qty）；
//! - KiCad/Eagle 原生导入预览与 PCB 3D 模型（/board3d）；
//! - 物料图片接口（无图 404、上传、读取、清除）；
//! - 物料库默认隐藏可用量 <= 0 的物料（stock=all / include_unavailable 放开）。
//!
//! 每个测试使用独立临时 PostgreSQL 库与 `tower::ServiceExt::oneshot`，不占用端口。

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use bomcenter::build_app;
use bomcenter::config::Config;
mod common;
use bomcenter::state::AppState;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;
use tower::ServiceExt;

// ---------------------------------------------------------------------------
// 测试脚手架
// ---------------------------------------------------------------------------

struct Resp {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "响应不是合法 JSON（{e}）：{}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn error_code(&self) -> String {
        self.json()
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_str())
            .unwrap_or_else(|| {
                panic!(
                    "错误响应缺少 error.code：{}",
                    String::from_utf8_lossy(&self.body)
                )
            })
            .to_string()
    }
}

struct TestApp {
    pool: sqlx::PgPool,
    _tmp: TempDir,
    app: axum::Router,
}

async fn setup() -> TestApp {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir: PathBuf = tmp.path().join("data");
    let web_dir: PathBuf = tmp.path().join("web");
    let cfg = Config::for_tests(data_dir.clone(), web_dir);
    let pool = common::test_pool().await;
    let state = AppState::new(cfg, pool.clone());
    TestApp {
        pool,
        _tmp: tmp,
        app: build_app(state),
    }
}

fn assert_status(r: &Resp, expected: StatusCode, what: &str) {
    assert_eq!(
        r.status,
        expected,
        "{what}：期望 {expected}，实际 {}，响应：{}",
        r.status,
        String::from_utf8_lossy(&r.body)
    );
}

fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or_else(|| panic!("期望整数，实际：{v}"))
}

const BOUNDARY: &str = "----bomcenterV030";

fn field_part(name: &str, filename: Option<&str>, content_type: &str, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    match filename {
        Some(file) => out.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        ),
        None => out.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        ),
    }
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
    out
}

impl TestApp {
    async fn send_raw(&self, req: Request<Body>) -> Resp {
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
        Resp {
            status,
            headers,
            body: bytes,
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Resp {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(v) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(serde_json::to_vec(&v).unwrap())
            }
            None => Body::empty(),
        };
        self.send_raw(builder.body(body).unwrap()).await
    }

    async fn get(&self, uri: &str) -> Resp {
        self.send(Method::GET, uri, None).await
    }

    async fn post(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::POST, uri, Some(body)).await
    }

    async fn get_json(&self, uri: &str) -> Value {
        let r = self.get(uri).await;
        assert_status(&r, StatusCode::OK, &format!("GET {uri}"));
        r.json()
    }

    /// multipart 上传 `/api/import/preview`，返回 `PreviewResponse` JSON（成功时）。
    async fn upload_preview(&self, filename: &str, content_type: &str, content: &[u8]) -> Resp {
        let mut body = Vec::new();
        body.extend_from_slice(&field_part("file", Some(filename), content_type, content));
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/import/preview")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .unwrap();
        self.send_raw(req).await
    }

    async fn upload_image(&self, part_id: i64, mime: &str, bytes: &[u8]) -> Resp {
        let mut body = Vec::new();
        body.extend_from_slice(&field_part("file", Some("pic.png"), mime, bytes));
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        let req = Request::builder()
            .method(Method::PUT)
            .uri(format!("/api/parts/{part_id}/image"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(Body::from(body))
            .unwrap();
        self.send_raw(req).await
    }

    async fn category_id(&self, name: &str) -> i64 {
        let cats = self.get_json("/api/categories").await;
        let arr = cats.as_array().expect("categories 应为数组");
        arr.iter()
            .find(|c| c["name"].as_str() == Some(name))
            .or_else(|| arr.first())
            .and_then(|c| c["id"].as_i64())
            .expect("至少有一个分类")
    }

    async fn create_part(&self, value: &str, package: &str, stock_qty: i64) -> Value {
        let cat = self.category_id("电阻").await;
        let r = self
            .post(
                "/api/parts",
                json!({
                    "category_id": cat,
                    "value": value,
                    "package": package,
                    "stock_qty": stock_qty,
                }),
            )
            .await;
        assert_status(&r, StatusCode::CREATED, "创建物料");
        r.json()["part"].clone()
    }

    async fn create_project(&self, name: &str) -> Value {
        let r = self
            .post("/api/projects", json!({ "name": name, "description": "测试工程" }))
            .await;
        assert_status(&r, StatusCode::CREATED, "创建工程");
        r.json()
    }

    /// 上传 → 提交（新建工程），返回 preview 与 commit 响应。
    async fn import_new_project(
        &self,
        filename: &str,
        content_type: &str,
        content: &[u8],
        project_name: &str,
    ) -> (Value, Value) {
        let r = self.upload_preview(filename, content_type, content).await;
        assert_status(&r, StatusCode::OK, "上传预览");
        let preview = r.json();
        let token = preview["token"].as_str().expect("preview.token").to_string();
        let r = self
            .post(
                "/api/import/commit",
                json!({
                    "token": token,
                    "project": { "name": project_name, "description": "" },
                    "mode": "create"
                }),
            )
            .await;
        assert_status(&r, StatusCode::OK, "提交导入");
        (preview, r.json())
    }
}

fn tiny_png() -> Vec<u8> {
    // 1x1 红色 PNG（最小合法 PNG）
    const DATA: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    DATA.to_vec()
}

const MINI_CSV: &[u8] = b"Designator,Comment,Footprint,MPN,Quantity\n\"R1,R2\",10k,0603,RC0603,2\nC1,100nF,0402,CL05,1\n";

const MINI_KICAD_PCB: &str = r#"(kicad_pcb
  (version 20241229)
  (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts") (stroke (width 0.15) (type solid)))
  (footprint "Resistor_SMD:R_0603"
    (layer "F.Cu")
    (at 5 5 90)
    (property "Reference" "R1" (at 0 0 0))
    (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "Resistor_SMD:R_0603" (at 0 0 0))
    (property "LCSC Part" "C25804" (at 0 0 0))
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
)"#;

const MINI_EAGLE_SCH: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2">
  <drawing>
    <schematic>
      <libraries>
        <library name="rcl">
          <devicesets>
            <deviceset name="R" description="Resistor">
              <devices>
                <device name="0603" package="R0603"/>
              </devices>
            </deviceset>
          </devicesets>
        </library>
      </libraries>
      <parts>
        <part name="R1" library="rcl" deviceset="R" device="0603" value="10k">
          <attribute name="LCSC Part" value="C25804"/>
        </part>
        <part name="R2" library="rcl" deviceset="R" device="0603" value="10k">
          <attribute name="LCSC Part" value="C25804"/>
        </part>
      </parts>
    </schematic>
  </drawing>
</eagle>"#;

const MINI_EAGLE_BRD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2">
  <drawing>
    <board>
      <plain>
        <wire x1="0" y1="0" x2="25.4" y2="0" width="0.1" layer="20"/>
        <wire x1="25.4" y1="0" x2="25.4" y2="15.24" width="0.1" layer="20"/>
        <wire x1="25.4" y1="15.24" x2="0" y2="15.24" width="0.1" layer="20"/>
        <wire x1="0" y1="15.24" x2="0" y2="0" width="0.1" layer="20"/>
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
        <element name="R1" library="rcl" package="R0603" value="10k" x="10" y="8" rot="R90"/>
        <element name="R2" library="rcl" package="R0603" value="10k" x="15" y="8"/>
      </elements>
    </board>
  </drawing>
</eagle>"#;

// ---------------------------------------------------------------------------
// 1. 导入工程默认不入物料库；添加到物料库
// ---------------------------------------------------------------------------

#[tokio::test]
async fn imported_project_parts_stay_pending_until_added_to_library() {
    let t = setup().await;
    let (preview, commit) = t
        .import_new_project("pending.csv", "text/csv", MINI_CSV, "待入库工程")
        .await;
    assert_eq!(num(&commit["parts_created"]), 2);
    let project_id = num(&commit["project_id"]);

    // 工程详情：pending_part_count=2，物料 in_library=false
    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(num(&detail["project"]["pending_part_count"]), 2);
    let items = detail["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["part"]["in_library"], json!(false));
        assert_eq!(num(&item["part"]["stock_qty"]), 0);
    }
    // preview 也有 has_board_model=false（CSV 无 PCB）
    assert_eq!(preview["has_board_model"], json!(false));

    // 物料库默认列表：看不到未入库物料（即便 include_unavailable=true）
    assert_eq!(num(&t.get_json("/api/parts").await["total"]), 0);
    assert_eq!(
        num(&t.get_json("/api/parts?include_unavailable=true").await["total"]),
        0
    );
    // facets 统计也只统计已入库物料
    let facets = t.get_json("/api/facets").await;
    assert_eq!(num(&facets["stats"]["parts"]), 0);
    assert_eq!(num(&facets["stats"]["unused_parts"]), 0);

    // 缺料：物料库存 0，BOM 用量 R1,R2=2 / C1=1 → is_shortage=true shortage_qty=用量
    let r_item = items.iter().find(|i| i["designators"] == "R1,R2").unwrap();
    assert_eq!(num(&r_item["qty"]), 2);
    assert_eq!(r_item["is_shortage"], json!(true));
    assert_eq!(num(&r_item["shortage_qty"]), 2);
    // 工程 shortage_count = 2（两行缺料）
    assert_eq!(num(&detail["project"]["shortage_count"]), 2);

    // 添加到物料库：R1,R2 入库 5 件；C1 入库 1 件
    let part_a = num(&r_item["part_id"]);
    let c_item = items.iter().find(|i| i["designators"] == "C1").unwrap();
    let part_c = num(&c_item["part_id"]);
    let r = t
        .post(
            &format!("/api/projects/{project_id}/parts/add-to-library"),
            json!({ "items": [
                { "part_id": part_a, "qty": 5 },
                { "part_id": part_c, "qty": 1 }
            ] }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "添加到物料库");
    let resp = r.json();
    assert_eq!(num(&resp["added"]), 2);
    assert_eq!(num(&resp["skipped"]), 0);
    assert_eq!(resp["parts"].as_array().unwrap().len(), 2);
    for p in resp["parts"].as_array().unwrap() {
        assert_eq!(p["in_library"], json!(true));
    }

    // 物料库列表现在可见（可用量 = 库存 − 占用：R1,R2 库存 5 − 占用 2 = 3 > 0；C1 1 − 1 = 0 < 1 → 隐藏）
    let list = t.get_json("/api/parts").await;
    assert_eq!(num(&list["total"]), 1, "只剩可用量 > 0 的 R 可见");
    let only = &list["items"][0];
    assert_eq!(only["value"], "10k");
    assert_eq!(num(&only["stock_qty"]), 5);
    assert_eq!(num(&only["reserved_qty"]), 2);
    assert_eq!(num(&only["available_qty"]), 3);

    // stock=all 能看到可用量 0 的 C1
    let all = t.get_json("/api/parts?stock=all").await;
    assert_eq!(num(&all["total"]), 2);

    // 工程详情 pending_part_count 归零；缺料状态更新（R1,R2 充足、C1 可用 0 被占满 → 不再缺料？）
    let detail2 = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(num(&detail2["project"]["pending_part_count"]), 0);
    let items2 = detail2["items"].as_array().unwrap();
    let r2 = items2.iter().find(|i| i["designators"] == "R1,R2").unwrap();
    assert_eq!(r2["is_shortage"], json!(false));
    assert_eq!(num(&r2["shortage_qty"]), 0);
    // C1：库存 1、占用 1 → available 0 → active 工程 available < 0 才缺料，这里是 0 → 不缺料
    let c2 = items2.iter().find(|i| i["designators"] == "C1").unwrap();
    assert_eq!(c2["is_shortage"], json!(false));

    // 再次调用 add-to-library：全部已入库 → added=0 skipped=2，不改变库存
    let r = t
        .post(
            &format!("/api/projects/{project_id}/parts/add-to-library"),
            json!({ "items": [
                { "part_id": part_a, "qty": 99 },
                { "part_id": part_c, "qty": 99 }
            ] }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "再次入库");
    let again = r.json();
    assert_eq!(num(&again["added"]), 0);
    assert_eq!(num(&again["skipped"]), 2);
    let p = t.get_json(&format!("/api/parts/{part_a}")).await;
    assert_eq!(num(&p["stock_qty"]), 5, "已入库物料库存不被再次修改");

    // 库存流水记录了入库（set 类型，关联工程）
    let mv = t.get_json(&format!("/api/parts/{part_a}/stock-movements")).await;
    let items_mv = mv["items"].as_array().unwrap();
    assert_eq!(items_mv[0]["kind"], "set");
    assert_eq!(num(&items_mv[0]["delta"]), 5);
    assert_eq!(items_mv[0]["project_id"], json!(project_id));
}

#[tokio::test]
async fn add_to_library_validates_input() {
    let t = setup().await;
    let (_preview, commit) = t
        .import_new_project("pending2.csv", "text/csv", MINI_CSV, "校验工程")
        .await;
    let project_id = num(&commit["project_id"]);
    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    let part_id = num(&detail["items"][0]["part_id"]);
    let other = t.create_part("9kΩ", "0603", 10).await;
    let other_id = num(&other["id"]);

    // 不在该工程 BOM 中的物料 → 400 PART_NOT_IN_PROJECT
    let r = t
        .post(
            &format!("/api/projects/{project_id}/parts/add-to-library"),
            json!({ "items": [{ "part_id": other_id, "qty": 1 }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "PART_NOT_IN_PROJECT");

    // qty=0 / 负数 → 400 INVALID_QTY
    let r = t
        .post(
            &format!("/api/projects/{project_id}/parts/add-to-library"),
            json!({ "items": [{ "part_id": part_id, "qty": 0 }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.error_code(), "INVALID_QTY");

    // 不存在的工程 → 404 PROJECT_NOT_FOUND
    let r = t
        .post(
            "/api/projects/999999/parts/add-to-library",
            json!({ "items": [{ "part_id": part_id, "qty": 1 }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    // 重复 part_id 只处理一次
    let r = t
        .post(
            &format!("/api/projects/{project_id}/parts/add-to-library"),
            json!({ "items": [
                { "part_id": part_id, "qty": 1 },
                { "part_id": part_id, "qty": 2 }
            ] }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "重复 part_id");
    let resp = r.json();
    assert_eq!(num(&resp["added"]), 1);
    let p = t.get_json(&format!("/api/parts/{part_id}")).await;
    assert_eq!(num(&p["stock_qty"]), 1, "重复项只按第一项处理");
}

// ---------------------------------------------------------------------------
// 2. 物料库默认隐藏可用量 <= 0
// ---------------------------------------------------------------------------

#[tokio::test]
async fn library_hides_zero_availability_by_default() {
    let t = setup().await;
    let a = t.create_part("10kΩ", "0603", 100).await;
    let b = t.create_part("22kΩ", "0603", 0).await;
    let c = t.create_part("33kΩ", "0603", 10).await;
    let a_id = num(&a["id"]);
    let b_id = num(&b["id"]);
    let c_id = num(&c["id"]);
    let proj = t.create_project("占用工程").await;
    let proj_id = num(&proj["id"]);
    // 占用 C 10 件 → available 0；A 占用 5 → 95
    for (pid, designators) in [(c_id, "R1-R10"), (a_id, "R11-R15")] {
        let r = t
            .post(
                &format!("/api/projects/{proj_id}/items"),
                json!({ "part_id": pid, "designators": designators }),
            )
            .await;
        assert_status(&r, StatusCode::OK, "加 BOM 行");
    }
    let list = t.get_json("/api/parts").await;
    let ids: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    assert!(ids.contains(&a_id));
    assert!(!ids.contains(&b_id), "库存 0 的物料默认隐藏");
    assert!(!ids.contains(&c_id), "可用 0 的物料默认隐藏");
    assert_eq!(num(&list["total"]), 1);

    // 仍显示已占满的实物，但隐藏零库存
    assert_eq!(num(&t.get_json("/api/parts?include_unavailable=true").await["total"]), 2);
    assert_eq!(num(&t.get_json("/api/parts?stock=all").await["total"]), 2);
    // 显式 stock 筛选仍能查到
    assert_eq!(num(&t.get_json("/api/parts?stock=out").await["total"]), 0);
    assert_eq!(num(&t.get_json("/api/parts?stock=low").await["total"]), 1);
    assert_eq!(num(&t.get_json("/api/parts?stock=in").await["total"]), 1);
}

// ---------------------------------------------------------------------------
// 3. KiCad 原生导入 + 3D 模型
// ---------------------------------------------------------------------------

#[tokio::test]
async fn kicad_pcb_import_builds_board3d() {
    let t = setup().await;
    let (preview, commit) = t
        .import_new_project(
            "Board.kicad_pcb",
            "text/plain",
            MINI_KICAD_PCB.as_bytes(),
            "KiCad 三层板",
        )
        .await;
    assert_eq!(preview["kind"], "jlc_project");
    assert_eq!(preview["detected_format"], "kicad_pcb");
    assert_eq!(preview["has_board_model"], json!(true));
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let r1 = items.iter().find(|i| i["designators"] == "R1").unwrap();
    assert_eq!(r1["value"], "10k");
    assert_eq!(r1["supplier_part"], "C25804");
    assert_eq!(r1["package"], "R_0603");

    let project_id = num(&commit["project_id"]);
    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(detail["project"]["has_board_model"], json!(true));
    assert_eq!(num(&detail["project"]["pending_part_count"]), 2);

    let model = t.get_json(&format!("/api/projects/{project_id}/board3d")).await;
    assert_eq!(model["unit"], "mm");
    assert!((model["board"]["width"].as_f64().unwrap() - 20.0).abs() < 0.01);
    assert!((model["board"]["height"].as_f64().unwrap() - 10.0).abs() < 0.01);
    assert!((model["board"]["thickness"].as_f64().unwrap() - 1.6).abs() < 0.01);
    assert_eq!(model["board"]["outline"].as_array().unwrap().len(), 4);
    let comps = model["components"].as_array().unwrap();
    assert_eq!(comps.len(), 2);
    let u1 = comps.iter().find(|c| c["designator"] == "U1").unwrap();
    assert_eq!(u1["side"], "bottom");
    assert!((u1["width"].as_f64().unwrap() - 6.6).abs() < 0.01);
    assert!((u1["height"].as_f64().unwrap() - 4.4).abs() < 0.01);

    // 没有模型的工程 → 404 BOARD3D_NOT_FOUND
    let plain = t.create_project("无 PCB 工程").await;
    let plain_id = num(&plain["id"]);
    let r = t.get(&format!("/api/projects/{plain_id}/board3d")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "BOARD3D_NOT_FOUND");
    let r = t.get("/api/projects/999999/board3d").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");
}

#[tokio::test]
async fn kicad_sch_preview_has_bom_without_board() {
    let t = setup().await;
    let sch = r#"(kicad_sch
  (version 20250114)
  (symbol
    (lib_id "Device:R")
    (at 10 10 0)
    (unit 1)
    (in_bom yes)
    (dnp no)
    (property "Reference" "R1" (at 0 0 0))
    (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 0 0 0))
    (property "MPN" "RC0603FR-0710KL" (at 0 0 0))
  )
)"#;
    let r = t
        .upload_preview("sch.kicad_sch", "text/plain", sch.as_bytes())
        .await;
    assert_status(&r, StatusCode::OK, "上传 kicad_sch");
    let preview = r.json();
    assert_eq!(preview["detected_format"], "kicad_sch");
    assert_eq!(preview["has_board_model"], json!(false));
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["value"], "10k");
    assert_eq!(items[0]["mpn"], "RC0603FR-0710KL");
    assert_eq!(items[0]["package"], "R_0603_1608Metric");
}

// ---------------------------------------------------------------------------
// 4. Eagle 原理图/PCB 原生导入
// ---------------------------------------------------------------------------

#[tokio::test]
async fn eagle_sch_and_brd_import() {
    let t = setup().await;
    let (preview, commit) = t
        .import_new_project(
            "eagle.sch",
            "application/xml",
            MINI_EAGLE_SCH.as_bytes(),
            "Eagle 原理图",
        )
        .await;
    assert_eq!(preview["detected_format"], "eagle_sch");
    assert_eq!(preview["has_board_model"], json!(false));
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["designators"], "R1,R2");
    assert_eq!(num(&items[0]["qty"]), 2);
    assert_eq!(items[0]["package"], "R0603");
    assert_eq!(items[0]["supplier_part"], "C25804");
    assert!(num(&commit["project_id"]) > 0);

    let (preview, commit) = t
        .import_new_project(
            "eagle.brd",
            "application/xml",
            MINI_EAGLE_BRD.as_bytes(),
            "Eagle PCB",
        )
        .await;
    assert_eq!(preview["detected_format"], "eagle_brd");
    assert_eq!(preview["has_board_model"], json!(true));
    let items = preview["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["designators"], "R1,R2");
    let project_id = num(&commit["project_id"]);
    let model = t.get_json(&format!("/api/projects/{project_id}/board3d")).await;
    assert!((model["board"]["width"].as_f64().unwrap() - 25.4).abs() < 0.01);
    assert!((model["board"]["height"].as_f64().unwrap() - 15.24).abs() < 0.01);
    let comps = model["components"].as_array().unwrap();
    assert_eq!(comps.len(), 2);
    let r1 = comps.iter().find(|c| c["designator"] == "R1").unwrap();
    assert!((r1["width"].as_f64().unwrap() - 2.5).abs() < 0.02);
    assert!((r1["x"].as_f64().unwrap() - 10.0).abs() < 0.01);
}

// ---------------------------------------------------------------------------
// 5. 物料图片接口（不联网：image_fetch=false）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn part_image_upload_get_and_delete() {
    let t = setup().await;
    let p = t.create_part("10uF", "0805", 20).await;
    let pid = num(&p["id"]);

    // 未上传 → 404 IMAGE_NOT_FOUND（测试配置 image_fetch=false 不抓外网）
    let r = t.get(&format!("/api/parts/{pid}/image")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "IMAGE_NOT_FOUND");

    // 上传 PNG → 返回 Part（in_library=true）
    let r = t.upload_image(pid, "image/png", &tiny_png()).await;
    assert_status(&r, StatusCode::OK, "上传物料图片");
    let part = r.json();
    assert_eq!(num(&part["id"]), pid);
    assert_eq!(part["in_library"], json!(true));

    // GET 返回图片字节
    let r = t.get(&format!("/api/parts/{pid}/image")).await;
    assert_status(&r, StatusCode::OK, "读取物料图片");
    assert_eq!(
        r.headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/png"
    );
    assert_eq!(r.body, tiny_png());

    // 上传非图片 → 400
    let r = t.upload_image(pid, "text/plain", b"hello").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // 上传超大（>2MB）→ 413 或 400（按后端实现返回错误码即可）
    let big = vec![0u8; 2 * 1024 * 1024 + 10];
    let r = t.upload_image(pid, "image/png", &big).await;
    assert!(r.status.is_client_error(), "超大图片应被拒绝：{}", r.status);

    // DELETE 清除缓存 → 再次 GET 404
    let r = t.delete_image(pid).await;
    assert_status(&r, StatusCode::NO_CONTENT, "删除物料图片");
    let r = t.get(&format!("/api/parts/{pid}/image")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // 不存在物料 → 404 PART_NOT_FOUND（上传）
    let r = t.upload_image(999999, "image/png", &tiny_png()).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
}

impl TestApp {
    async fn delete_image(&self, part_id: i64) -> Resp {
        let req = Request::builder()
            .method(Method::DELETE)
            .uri(format!("/api/parts/{part_id}/image"))
            .body(Body::empty())
            .unwrap();
        self.send_raw(req).await
    }
}

#[tokio::test]
async fn library_import_merges_without_creating_projects_or_restocking() {
    let t = setup().await;
    let csv = b"Designator,Comment,Footprint,MPN,Quantity\nR1,10k,0603,RC0603,3\nR2,10k,0603,RC0603,4\n";
    for (added, skipped, qty) in [(1, 0, 7), (0, 1, 0)] {
        let preview = t.upload_preview("stock.csv", "text/csv", csv).await.json();
        let result = t.post("/api/import/library", json!({"token": preview["token"]})).await;
        assert_status(&result, StatusCode::OK, "清单入库");
        let data = result.json();
        assert_eq!(data["added"], added);
        assert_eq!(data["skipped"], skipped);
        assert_eq!(data["total_qty"], qty);
    }
    let stats = &t.get_json("/api/facets").await["stats"];
    assert_eq!(stats["projects"], 0);
    assert_eq!(stats["parts"], 1);
    assert_eq!(stats["total_stock"], 7);
}

#[tokio::test]
async fn library_quantities_restock_and_zero_preserve_project() {
    let t = setup().await;
    let (_, commit) = t.import_new_project("test.csv", "text/csv", MINI_CSV, "实物测试").await;
    let id = num(&commit["project_id"]);
    let detail = t.get_json(&format!("/api/projects/{id}")).await;
    let part = num(&detail["items"][0]["part_id"]);
    let url = format!("/api/projects/{id}/parts/add-to-library");
    for qty in [4, 3] {
        let r = t.post(&url, json!({"restock":true,"items":[{"part_id":part,"qty":qty}]})).await;
        assert_eq!(r.json()["added"], 1);
    }
    assert_eq!(t.get_json(&format!("/api/parts/{part}")).await["stock_qty"], 7);
    let r = t.send(Method::PUT, &format!("/api/parts/{part}/stock"), Some(json!({"qty":0}))).await;
    assert_eq!(r.json()["in_library"], false);
    let rows = t.get_json(&format!("/api/projects/{id}")).await;
    assert_eq!(rows["items"].as_array().unwrap().len(), 2);
    let preview = t.upload_preview("test.csv","text/csv",MINI_CSV).await.json();
    let token = &preview["token"];
    let rows = t.post("/api/import/library/rows",json!({"token":token})).await.json();
    assert_eq!(rows.as_array().unwrap().len(),2);
    let result = t.post("/api/import/library",json!({"token":token,"quantities":[2,0]})).await.json();
    assert_eq!(result["total_qty"],2);
    assert_eq!(t.get_json("/api/projects").await.as_array().unwrap().len(),1);
}

#[tokio::test]
async fn project_tags_require_matching_voltage_and_batch_removal_is_atomic() {
    let t = setup().await;
    let mut ids = vec![];
    for (mpn, voltage) in [("A","16V"),("B","50V"),("C","0.05kV")] {
        let r = t.post("/api/parts", json!({"value":"10uF","package":"0603","mpn":mpn,
            "stock_qty":5,"attributes":{"voltage_rating":voltage}})).await;
        ids.push(num(&r.json()["part"]["id"]));
    }
    let csv = "位号,数值或型号,封装,数量,耐压\nC1,10uF,0603,1,50V\n";
    let (_, project) = t.import_new_project("p.csv","text/csv",csv.as_bytes(),"电源板").await;
    let pid = num(&project["project_id"]);
    let list = t.get_json(&format!("/api/parts?project_id={pid}&stock=all")).await;
    assert_eq!(list["total"],2, "{list}");
    let tags = &list["projects_by_part"];
    assert!(tags[ids[0].to_string()].is_null());
    for id in &ids[1..] {assert_eq!(tags[id.to_string()][0]["name"],"电源板");}
    let url = "/api/parts/remove";
    let r = t.post(url,json!([{"id":ids[0],"stock_qty":5},{"id":ids[1],"stock_qty":6}])).await;
    assert_status(&r,StatusCode::CONFLICT,"库存已变更");
    assert_eq!(t.get_json("/api/parts?stock=all").await["total"],3);
    let r = t.post(url,json!([{"id":ids[0],"stock_qty":5},{"id":ids[1],"stock_qty":5}])).await;
    assert_status(&r,StatusCode::NO_CONTENT,"批量删除");
    assert_eq!(t.get_json("/api/parts?stock=all").await["total"],1);
    assert_eq!(t.get_json(&format!("/api/projects/{pid}")).await["items"].as_array().unwrap().len(),1);
}

#[tokio::test]
async fn clear_only_old_downloads_and_preserve_uploads() {
    let t = setup().await;
    let url = "/api/settings/image-cache/clear";
    for (name, source, age) in [("1k", "jlc", 45), ("2k", "jlc", 1), ("3k", "upload", 45)] {
        let id = num(&t.create_part(name, "0603", 1).await["id"]);
        t.upload_image(id, "image/png", &tiny_png()).await;
        sqlx::query("UPDATE part_images SET source=$1, checked_at=to_char(now() - $2::int * interval '1 day', 'YYYY-MM-DD\"T\"HH24:MI:SSOF') WHERE part_id=$3")
            .bind(source).bind(age).bind(id).execute(&t.pool).await.unwrap();
        assert_eq!(t.get(&format!("/api/parts/{id}/image")).await.body, tiny_png());
    }
    for invalid in [json!({}), json!({"older_than_days":-1}), json!({"older_than_days":36501})] {
        assert!(t.post(url, invalid).await.status.is_client_error());
    }
    for (days, removed) in [(30, 1), (30, 0), (0, 1)] {
        assert_eq!(t.post(url, json!({"older_than_days":days})).await.json()["removed"], removed);
    }
    let source: String = sqlx::query_scalar("SELECT source FROM part_images").fetch_one(&t.pool).await.unwrap();
    assert_eq!(source, "upload");
}

#[tokio::test]
async fn part_search_ranks_exact_codes_then_bm25_before_paging() {
    let t = setup().await;
    for value in ["XYZ", "XYZ-XYZ", "XYZ-ABC"] {
        t.create_part(value, "0603", 3).await;
    }
    let result = t.get_json("/api/parts?q=xyz%200603&page_size=2").await;
    assert_eq!(result["total"], 3);
    assert_eq!(result["items"][0]["value"], "XYZ");
    assert_eq!(result["items"][1]["value"], "XYZ-XYZ");
    let second = t.get_json("/api/parts?q=xyz%200603&page_size=2&page=2").await;
    assert_eq!(second["items"][0]["value"], "XYZ-ABC");
}
