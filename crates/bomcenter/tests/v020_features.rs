//! 0.2.0 新功能集成测试：库存（设置/增减/流水/筛选）、工程状态（草稿/扣减/撤销/锁定）、
//! 设置与 MCP（鉴权、JSON-RPC、9 个工具）、工程图片资产（epro2 提取 → 预览 → 提交 → 读取）。
//!
//! 每个测试使用独立临时 SQLite 库与 `tower::ServiceExt::oneshot`，不占用端口。

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use bomcenter::build_app;
use bomcenter::config::Config;
use bomcenter::db;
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
    _tmp: TempDir,
    app: axum::Router,
}

async fn setup() -> TestApp {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir: PathBuf = tmp.path().join("data");
    let web_dir: PathBuf = tmp.path().join("web");
    let cfg = Config::for_tests(data_dir.clone(), web_dir);
    let pool = db::init_pool(&data_dir.join("bomcenter.db")).await.unwrap();
    let state = AppState::new(cfg, pool);
    TestApp {
        _tmp: tmp,
        app: build_app(state),
    }
}

impl TestApp {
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

    async fn get(&self, uri: &str) -> Resp {
        self.send(Method::GET, uri, None).await
    }

    async fn post(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::POST, uri, Some(body)).await
    }

    async fn patch(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::PATCH, uri, Some(body)).await
    }

    async fn put(&self, uri: &str, body: Value) -> Resp {
        self.send(Method::PUT, uri, Some(body)).await
    }

    async fn delete(&self, uri: &str) -> Resp {
        self.send(Method::DELETE, uri, None).await
    }

    async fn get_json(&self, uri: &str) -> Value {
        let r = self.get(uri).await;
        assert_status(&r, StatusCode::OK, &format!("GET {uri}"));
        r.json()
    }

    /// 取内置分类 id（按名称，找不到则取第一个）。
    async fn category_id(&self, name: &str) -> i64 {
        let cats = self.get_json("/api/categories").await;
        let arr = cats.as_array().expect("categories 应为数组");
        arr.iter()
            .find(|c| c["name"].as_str() == Some(name))
            .or_else(|| arr.first())
            .and_then(|c| c["id"].as_i64())
            .expect("至少有一个分类")
    }

    /// 新建物料并返回 `Part` JSON（带库存三数）。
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

    /// 新建带 MPN 的物料（用于同规格但不同型号，避免去重合并）。
    async fn create_part_mpn(&self, value: &str, package: &str, stock_qty: i64, mpn: &str) -> Value {
        let cat = self.category_id("电阻").await;
        let r = self
            .post(
                "/api/parts",
                json!({
                    "category_id": cat,
                    "value": value,
                    "package": package,
                    "mpn": mpn,
                    "stock_qty": stock_qty,
                }),
            )
            .await;
        assert_status(&r, StatusCode::CREATED, "创建物料（带 MPN）");
        r.json()["part"].clone()
    }

    /// 新建工程（默认 active）并返回 `ProjectSummary` JSON。
    async fn create_project(&self, name: &str, status: Option<&str>) -> Value {
        let mut body = json!({ "name": name, "description": "测试工程" });
        if let Some(s) = status {
            body["status"] = json!(s);
        }
        let r = self.post("/api/projects", body).await;
        assert_status(&r, StatusCode::CREATED, "创建工程");
        r.json()
    }

    /// 给工程加一行 BOM（已有物料）。
    async fn add_item(&self, project_id: i64, part_id: i64, qty: i64, designators: &str) -> Value {
        let r = self
            .post(
                &format!("/api/projects/{project_id}/items"),
                json!({ "part_id": part_id, "qty": qty, "designators": designators }),
            )
            .await;
        assert_status(&r, StatusCode::OK, "加 BOM 行");
        r.json()
    }

    /// MCP JSON-RPC 请求（带 Bearer token）。
    async fn mcp(&self, token: &str, body: Value) -> Resp {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        self.send_raw(req).await
    }

    /// 调用 MCP 工具并断言 `isError=false`，返回 `structuredContent`。
    async fn mcp_tool(&self, token: &str, name: &str, args: Value) -> Value {
        let resp = self
            .mcp(
                token,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                }),
            )
            .await;
        assert_status(&resp, StatusCode::OK, &format!("MCP tools/call {name}"));
        let body = resp.json();
        let result = &body["result"];
        assert_eq!(
            result["isError"],
            json!(false),
            "工具 {name} 应成功，实际：{body}"
        );
        result["structuredContent"].clone()
    }

    /// 调用 MCP 工具并断言 `isError=true`，返回错误文本。
    async fn mcp_tool_err(&self, token: &str, name: &str, args: Value) -> String {
        let resp = self
            .mcp(
                token,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                }),
            )
            .await;
        assert_status(&resp, StatusCode::OK, &format!("MCP tools/call {name}"));
        let body = resp.json();
        let result = &body["result"];
        assert_eq!(
            result["isError"],
            json!(true),
            "工具 {name} 应失败（isError=true），实际：{body}"
        );
        result["content"][0]["text"].as_str().unwrap_or("").to_string()
    }

    /// 开启 MCP 并返回令牌。
    async fn enable_mcp(&self) -> String {
        let r = self
            .patch("/api/settings", json!({ "mcp_enabled": true }))
            .await;
        assert_status(&r, StatusCode::OK, "开启 MCP");
        let r = self.post("/api/settings/mcp-token/rotate", json!({})).await;
        assert_status(&r, StatusCode::OK, "生成 MCP 令牌");
        r.json()["mcp_token"].as_str().unwrap().to_string()
    }
}

fn assert_status(resp: &Resp, expected: StatusCode, ctx: &str) {
    assert_eq!(
        resp.status,
        expected,
        "{ctx}：期望 HTTP {}，实际 {}，响应体：{}",
        expected.as_u16(),
        resp.status.as_u16(),
        String::from_utf8_lossy(&resp.body)
    );
}

fn num(v: &Value) -> i64 {
    v.as_i64()
        .unwrap_or_else(|| panic!("不是整数：{v}"))
}

// ---------------------------------------------------------------------------
// 1. 库存：设置 / 增减 / 流水
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stock_update_movements_and_validation() {
    let t = setup().await;

    // 新建物料时带初始库存 → 写一条 set 流水。
    let part = t.create_part("10kΩ", "0603", 100).await;
    let id = num(&part["id"]);
    assert_eq!(num(&part["stock_qty"]), 100);
    assert_eq!(num(&part["reserved_qty"]), 0);
    assert_eq!(num(&part["available_qty"]), 100);

    let mv = t.get_json(&format!("/api/parts/{id}/stock-movements")).await;
    let items = mv["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "set");
    assert_eq!(num(&items[0]["delta"]), 100);
    assert_eq!(items[0]["project_id"], Value::Null);

    // 设为绝对值：100 → 80，写 set 流水（delta=-20），带备注。
    let r = t
        .put(
            &format!("/api/parts/{id}/stock"),
            json!({ "qty": 80, "note": "仓库盘点" }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "PUT stock qty");
    let p = r.json();
    assert_eq!(num(&p["stock_qty"]), 80);
    assert_eq!(num(&p["available_qty"]), 80);

    // 增减：80 → 100，写 adjust 流水（delta=+20）。
    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "delta": 20 }))
        .await;
    assert_status(&r, StatusCode::OK, "PUT stock delta");
    assert_eq!(num(&r.json()["stock_qty"]), 100);

    let mv = t.get_json(&format!("/api/parts/{id}/stock-movements?limit=50")).await;
    let items = mv["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "应为 set(100) / set(-20) / adjust(+20)");
    assert_eq!(items[0]["kind"], "adjust");
    assert_eq!(num(&items[0]["delta"]), 20);
    assert_eq!(items[1]["kind"], "set");
    assert_eq!(num(&items[1]["delta"]), -20);
    assert_eq!(items[1]["note"], "仓库盘点");
    assert_eq!(items[2]["kind"], "set");
    assert_eq!(num(&items[2]["delta"]), 100);

    // 差值为 0 的 set 不写流水。
    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "qty": 100 }))
        .await;
    assert_status(&r, StatusCode::OK, "PUT stock 同值");
    let mv = t.get_json(&format!("/api/parts/{id}/stock-movements")).await;
    assert_eq!(mv["items"].as_array().unwrap().len(), 3);

    // limit 参数生效（取最近 2 条）。
    let mv = t.get_json(&format!("/api/parts/{id}/stock-movements?limit=2")).await;
    assert_eq!(mv["items"].as_array().unwrap().len(), 2);

    // 校验失败分支。
    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "delta": -200 }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "delta 扣成负数");
    assert_eq!(r.error_code(), "INVALID_STOCK");
    assert_eq!(num(&r.json()["error"]["details"]["stock_qty"]), 100);
    assert_eq!(num(&r.json()["error"]["details"]["delta"]), -200);

    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "qty": -1 }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "qty 负数");
    assert_eq!(r.error_code(), "INVALID_STOCK");

    let r = t.put(&format!("/api/parts/{id}/stock"), json!({})).await;
    assert_status(&r, StatusCode::BAD_REQUEST, "qty/delta 都缺");
    assert_eq!(r.error_code(), "INVALID_STOCK_UPDATE");

    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "qty": 1, "delta": 1 }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "qty/delta 同时给");
    assert_eq!(r.error_code(), "INVALID_STOCK_UPDATE");

    let r = t
        .put(&format!("/api/parts/{id}/stock"), json!({ "delta": 0 }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "delta=0");
    assert_eq!(r.error_code(), "INVALID_STOCK_UPDATE");

    // 不存在的物料。
    let r = t
        .put("/api/parts/999999/stock", json!({ "qty": 1 }))
        .await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在物料调库存");
    assert_eq!(r.error_code(), "PART_NOT_FOUND");
    let r = t.get("/api/parts/999999/stock-movements").await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在物料查流水");
    assert_eq!(r.error_code(), "PART_NOT_FOUND");

    // PATCH 物料也可改库存（写 set 流水）。
    let r = t
        .patch(&format!("/api/parts/{id}"), json!({ "stock_qty": 55 }))
        .await;
    assert_status(&r, StatusCode::OK, "PATCH part stock_qty");
    let body = r.json();
    assert_eq!(num(&body["part"]["stock_qty"]), 55);
    let mv = t.get_json(&format!("/api/parts/{id}/stock-movements")).await;
    let items = mv["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["kind"], "set");
    assert_eq!(num(&items[0]["delta"]), -45);

    // 再次读取物料，库存三数一致。
    let p = t.get_json(&format!("/api/parts/{id}")).await;
    assert_eq!(num(&p["stock_qty"]), 55);
    assert_eq!(num(&p["reserved_qty"]), 0);
    assert_eq!(num(&p["available_qty"]), 55);
}

// ---------------------------------------------------------------------------
// 2. 库存筛选与排序
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stock_filters_and_sorting() {
    let t = setup().await;

    // A：充足（stock 100，无占用）
    let a = t.create_part("A-10kΩ", "0603", 100).await;
    // B：超占（stock 10，active 工程占用 15 → available -5）
    let b = t.create_part("B-10kΩ", "0603", 10).await;
    // C：缺货（stock 0）
    let c = t.create_part("C-10kΩ", "0603", 0).await;
    // D：占满（stock 20，active 工程占用 20 → available 0，stock > 0）
    let d = t.create_part("D-10kΩ", "0603", 20).await;

    let pa = t.create_project("工程A", None).await;
    let pa_id = num(&pa["id"]);
    t.add_item(pa_id, num(&b["id"]), 15, "R1").await;
    let pd = t.create_project("工程D", None).await;
    let pd_id = num(&pd["id"]);
    t.add_item(pd_id, num(&d["id"]), 20, "R2").await;

    // 物料接口返回占用与可用量。
    let bj = t.get_json(&format!("/api/parts/{}", num(&b["id"]))).await;
    assert_eq!(num(&bj["stock_qty"]), 10);
    assert_eq!(num(&bj["reserved_qty"]), 15);
    assert_eq!(num(&bj["available_qty"]), -5);
    let u = &bj["usage"][0];
    assert_eq!(u["project_name"], "工程A");
    assert_eq!(u["project_status"], "active");
    assert_eq!(u["consumed"], false);

    // stock=in：可用量 > 0 → A（以及其他默认分类里的物料不会出现，因为库中只有这 4 个）
    let list = t.get_json("/api/parts?stock=in&page_size=100").await;
    let ids: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    assert_eq!(ids, vec![num(&a["id"])]);
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| num(&p["available_qty"]) > 0));

    // in_stock=true 与 stock=in 等价。
    let list2 = t.get_json("/api/parts?in_stock=true&page_size=100").await;
    let ids2: Vec<i64> = list2["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    assert_eq!(ids2, ids);

    // stock=low：可用量 <= 0 且现有库存 > 0 → B、D（B 同时属于 over，low 是「需要补货」的超集）
    let list = t.get_json("/api/parts?stock=low&page_size=100").await;
    let mut ids: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    ids.sort_unstable();
    let mut expect = vec![num(&b["id"]), num(&d["id"])];
    expect.sort_unstable();
    assert_eq!(ids, expect);

    // stock=out：现有库存 = 0 → C
    let list = t.get_json("/api/parts?stock=out&page_size=100").await;
    let ids: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    assert_eq!(ids, vec![num(&c["id"])]);

    // stock=over：可用量 < 0 → B
    let list = t.get_json("/api/parts?stock=over&page_size=100").await;
    let ids: Vec<i64> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| num(&p["id"]))
        .collect();
    assert_eq!(ids, vec![num(&b["id"])]);

    // stock=all 等价于不筛选。
    let list = t.get_json("/api/parts?stock=all&page_size=100").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 4);

    // 非法 stock 值 → 400。
    let r = t.get("/api/parts?stock=weird").await;
    assert_status(&r, StatusCode::BAD_REQUEST, "非法 stock 参数");

    // 排序：available 升序 → B(-5) 最前；available 降序 → A(100) 最前。
    let list = t.get_json("/api/parts?sort=available&order=asc&page_size=100").await;
    assert_eq!(num(&list["items"][0]["id"]), num(&b["id"]));
    let list = t.get_json("/api/parts?sort=available&order=desc&page_size=100").await;
    assert_eq!(num(&list["items"][0]["id"]), num(&a["id"]));
    // 排序：stock 降序 → A(100) 最前。
    let list = t.get_json("/api/parts?sort=stock&order=desc&page_size=100").await;
    assert_eq!(num(&list["items"][0]["id"]), num(&a["id"]));
    // 排序：stock 升序 → C(0) 最前。
    let list = t.get_json("/api/parts?sort=stock&order=asc&page_size=100").await;
    assert_eq!(num(&list["items"][0]["id"]), num(&c["id"]));
    // 排序：reserved 降序 → D(20) 最前。
    let list = t.get_json("/api/parts?sort=reserved&order=desc&page_size=100").await;
    assert_eq!(num(&list["items"][0]["id"]), num(&d["id"]));
}

// ---------------------------------------------------------------------------
// 3. 占用口径：草稿不占库存、扣减后不占、缺料统计
// ---------------------------------------------------------------------------

#[tokio::test]
async fn reservation_draft_semantics_and_shortage_counts() {
    let t = setup().await;
    let part = t.create_part("100nF", "0603", 10).await;
    let pid = num(&part["id"]);

    // 正式工程 A 占 4 → reserved 4 / available 6。
    let pa = t.create_project("正式工程A", None).await;
    let pa_id = num(&pa["id"]);
    assert_eq!(pa["status"], "active");
    assert_eq!(pa["stock_consumed"], false);
    assert_eq!(pa["consumed_at"], Value::Null);
    t.add_item(pa_id, pid, 4, "C1").await;

    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 4);
    assert_eq!(num(&p["available_qty"]), 6);

    // 草稿工程 D 要 8：不占库存，但缺料行数 = 1（8 > 可用 6）。
    let pd = t.create_project("草稿工程D", Some("draft")).await;
    let pd_id = num(&pd["id"]);
    assert_eq!(pd["status"], "draft");
    t.add_item(pd_id, pid, 8, "C2").await;

    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 4, "草稿不占用库存");
    assert_eq!(num(&p["available_qty"]), 6);
    // usage 里能看到草稿工程状态。
    let usage = p["usage"].as_array().unwrap();
    let draft_usage = usage
        .iter()
        .find(|u| u["project_id"] == json!(pd_id))
        .expect("草稿工程应出现在 usage 中");
    assert_eq!(draft_usage["project_status"], "draft");
    assert_eq!(draft_usage["consumed"], false);

    let list = t.get_json("/api/projects").await;
    let projects = list.as_array().unwrap();
    let sa = projects
        .iter()
        .find(|x| x["id"] == json!(pa_id))
        .expect("工程 A");
    assert_eq!(num(&sa["shortage_count"]), 0);
    assert_eq!(num(&sa["asset_count"]), 0);
    let sd = projects
        .iter()
        .find(|x| x["id"] == json!(pd_id))
        .expect("工程 D");
    assert_eq!(num(&sd["shortage_count"]), 1, "草稿需求 8 > 可用 6");

    // 正式工程 B 也占 8：reserved 变 12，available -2；正式工程 A、B 都缺料。
    let pb = t.create_project("正式工程B", None).await;
    let pb_id = num(&pb["id"]);
    t.add_item(pb_id, pid, 8, "C3").await;
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 12);
    assert_eq!(num(&p["available_qty"]), -2);

    let list = t.get_json("/api/projects").await;
    let projects = list.as_array().unwrap();
    for id in [pa_id, pb_id] {
        let s = projects.iter().find(|x| x["id"] == json!(id)).unwrap();
        assert_eq!(num(&s["shortage_count"]), 1, "正式工程 {id} 应缺料");
    }

    // facets stats：total_stock / low_stock_parts / draft_projects。
    let facets = t.get_json("/api/facets").await;
    let stats = &facets["stats"];
    assert_eq!(num(&stats["parts"]), 1);
    assert_eq!(num(&stats["total_stock"]), 10);
    assert_eq!(num(&stats["low_stock_parts"]), 1, "可用量 -2 <= 0");
    assert_eq!(num(&stats["draft_projects"]), 1);
    assert_eq!(num(&stats["projects"]), 3);
}

// ---------------------------------------------------------------------------
// 4. 装配扣减 / 撤销 / BOM 锁定 / 强制扣减
// ---------------------------------------------------------------------------

#[tokio::test]
async fn consume_unconsume_lock_and_force() {
    let t = setup().await;
    let part = t.create_part("1uF", "0805", 10).await;
    let pid = num(&part["id"]);

    let proj = t.create_project("装配测试工程", None).await;
    let proj_id = num(&proj["id"]);
    let item = t.add_item(proj_id, pid, 4, "C1,C2").await;
    let item_id = num(&item["id"]);

    // 扣减前：reserved 4 / available 6。
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["available_qty"]), 6);

    // 装配扣减：stock 10 → 6；工程标记已扣减；占用归零。
    let r = t
        .post(&format!("/api/projects/{proj_id}/consume"), json!({ "note": "首件装配" }))
        .await;
    assert_status(&r, StatusCode::OK, "装配扣减");
    let c = r.json();
    assert_eq!(num(&c["project_id"]), proj_id);
    assert_eq!(num(&c["lines"]), 1);
    assert_eq!(num(&c["total_qty"]), 4);
    assert_eq!(c["allow_negative"], false);
    assert_eq!(c["shortages"].as_array().unwrap().len(), 0);
    assert!(c["batch_id"].as_str().unwrap().len() > 8);
    let batch_id = c["batch_id"].as_str().unwrap().to_string();

    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["stock_qty"]), 6);
    assert_eq!(num(&p["reserved_qty"]), 0, "已扣减工程不再占用");
    assert_eq!(num(&p["available_qty"]), 6);
    let usage = p["usage"].as_array().unwrap();
    assert_eq!(usage[0]["consumed"], true);

    let detail = t.get_json(&format!("/api/projects/{proj_id}")).await;
    assert_eq!(detail["project"]["stock_consumed"], true);
    assert!(detail["project"]["consumed_at"].as_str().is_some());
    assert_eq!(num(&detail["project"]["shortage_count"]), 0);

    // 扣减流水。
    let mv = t.get_json(&format!("/api/parts/{pid}/stock-movements")).await;
    let items = mv["items"].as_array().unwrap();
    assert_eq!(items[0]["kind"], "consume");
    assert_eq!(num(&items[0]["delta"]), -4);
    assert_eq!(items[0]["batch_id"], batch_id);
    assert_eq!(num(&items[0]["project_id"]), proj_id);
    assert_eq!(items[0]["project_name"], "装配测试工程");
    assert_eq!(items[0]["note"], "首件装配");

    // 已扣减 → BOM 锁定：加行 / 改数量 / 改位号 / 删行 / 换料 都 409 PROJECT_CONSUMED。
    let r = t
        .post(
            &format!("/api/projects/{proj_id}/items"),
            json!({ "part_id": pid, "qty": 1 }),
        )
        .await;
    assert_status(&r, StatusCode::CONFLICT, "锁定后加行");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    let r = t
        .patch(
            &format!("/api/projects/{proj_id}/items/{item_id}"),
            json!({ "qty": 5 }),
        )
        .await;
    assert_status(&r, StatusCode::CONFLICT, "锁定后改数量");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    let r = t
        .patch(
            &format!("/api/projects/{proj_id}/items/{item_id}"),
            json!({ "designators": "C9" }),
        )
        .await;
    assert_status(&r, StatusCode::CONFLICT, "锁定后改位号");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    let r = t
        .delete(&format!("/api/projects/{proj_id}/items/{item_id}"))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "锁定后删行");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    // 已扣减工程改状态（→ draft）也 409。
    let r = t
        .patch(&format!("/api/projects/{proj_id}"), json!({ "status": "draft" }))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "锁定后改状态");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    // 重复扣减 → 409 PROJECT_CONSUMED。
    let r = t
        .post(&format!("/api/projects/{proj_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "重复扣减");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    // 撤销扣减：库存恢复 6 → 10，写 unconsume 流水，BOM 解锁。
    let r = t
        .post(&format!("/api/projects/{proj_id}/unconsume"), json!({}))
        .await;
    assert_status(&r, StatusCode::OK, "撤销扣减");
    let u = r.json();
    assert_eq!(num(&u["restored_lines"]), 1);
    assert_eq!(num(&u["restored_qty"]), 4);
    assert_eq!(u["restored_batch_id"], json!(batch_id));

    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["stock_qty"]), 10);
    assert_eq!(num(&p["reserved_qty"]), 4, "撤销后恢复占用");
    assert_eq!(num(&p["available_qty"]), 6);

    let mv = t.get_json(&format!("/api/parts/{pid}/stock-movements")).await;
    let items = mv["items"].as_array().unwrap();
    assert_eq!(items[0]["kind"], "unconsume");
    assert_eq!(num(&items[0]["delta"]), 4);

    let detail = t.get_json(&format!("/api/projects/{proj_id}")).await;
    assert_eq!(detail["project"]["stock_consumed"], false);
    assert_eq!(detail["project"]["consumed_at"], Value::Null);

    // 再撤销 → 409 PROJECT_NOT_CONSUMED。
    let r = t
        .post(&format!("/api/projects/{proj_id}/unconsume"), json!({}))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "重复撤销");
    assert_eq!(r.error_code(), "PROJECT_NOT_CONSUMED");

    // 解锁后可改 BOM。
    let r = t
        .patch(
            &format!("/api/projects/{proj_id}/items/{item_id}"),
            json!({ "qty": 5 }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "解锁后改数量");
    assert_eq!(num(&r.json()["qty"]), 5);

    // 库存不足：库存 3，需求 5 → 409 INSUFFICIENT_STOCK + details.shortages；不部分扣减。
    let r = t
        .put(&format!("/api/parts/{pid}/stock"), json!({ "qty": 3 }))
        .await;
    assert_status(&r, StatusCode::OK, "把库存设为 3");

    let r = t
        .post(&format!("/api/projects/{proj_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "库存不足扣减");
    assert_eq!(r.error_code(), "INSUFFICIENT_STOCK");
    let shortages = r.json()["error"]["details"]["shortages"].clone();
    assert_eq!(shortages.as_array().unwrap().len(), 1);
    assert_eq!(num(&shortages[0]["part_id"]), pid);
    assert_eq!(num(&shortages[0]["required"]), 5);
    assert_eq!(num(&shortages[0]["stock_qty"]), 3);
    assert_eq!(num(&shortages[0]["shortage"]), 2);

    // 失败后库存与工程状态都不变。
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["stock_qty"]), 3);
    let detail = t.get_json(&format!("/api/projects/{proj_id}")).await;
    assert_eq!(detail["project"]["stock_consumed"], false);

    // allow_negative=true 强制扣减 → 200，库存 -2，shortages 记录缺口。
    let r = t
        .post(
            &format!("/api/projects/{proj_id}/consume"),
            json!({ "allow_negative": true, "note": "缺料先装" }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "强制扣减");
    let c = r.json();
    assert_eq!(c["allow_negative"], true);
    assert_eq!(c["shortages"].as_array().unwrap().len(), 1);
    assert_eq!(num(&c["shortages"][0]["shortage"]), 2);

    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["stock_qty"]), -2);
    assert_eq!(num(&p["available_qty"]), -2);

    // 强制扣减后撤销 → 库存回到 3。
    let r = t
        .post(&format!("/api/projects/{proj_id}/unconsume"), json!({}))
        .await;
    assert_status(&r, StatusCode::OK, "撤销强制扣减");
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["stock_qty"]), 3);

    // 草稿工程不能扣减 → 409 PROJECT_DRAFT。
    let draft = t.create_project("草稿扣减测试", Some("draft")).await;
    let draft_id = num(&draft["id"]);
    t.add_item(draft_id, pid, 1, "C1").await;
    let r = t
        .post(&format!("/api/projects/{draft_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::CONFLICT, "草稿扣减");
    assert_eq!(r.error_code(), "PROJECT_DRAFT");

    // 空 BOM 工程扣减 → 400 EMPTY_BOM。
    let empty = t.create_project("空工程", None).await;
    let empty_id = num(&empty["id"]);
    let r = t
        .post(&format!("/api/projects/{empty_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "空工程扣减");
    assert_eq!(r.error_code(), "EMPTY_BOM");

    // 不存在工程 → 404。
    let r = t.post("/api/projects/999999/consume", json!({})).await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在工程扣减");
    assert_eq!(r.error_code(), "PROJECT_NOT_FOUND");

    // 删除已扣减工程不自动返还库存。
    let p2 = t.create_part("2uF", "0805", 10).await;
    let p2_id = num(&p2["id"]);
    let proj2 = t.create_project("删除已扣减工程", None).await;
    let proj2_id = num(&proj2["id"]);
    t.add_item(proj2_id, p2_id, 3, "C1").await;
    let r = t
        .post(&format!("/api/projects/{proj2_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::OK, "扣减工程2");
    let r = t.delete(&format!("/api/projects/{proj2_id}")).await;
    assert_status(&r, StatusCode::NO_CONTENT, "删除已扣减工程");
    let p2j = t.get_json(&format!("/api/parts/{p2_id}")).await;
    assert_eq!(num(&p2j["stock_qty"]), 7, "删除工程不返还库存");
}

// ---------------------------------------------------------------------------
// 5. 工程状态：草稿 → 正式、正式 → 草稿、非法状态
// ---------------------------------------------------------------------------

#[tokio::test]
async fn project_status_transitions() {
    let t = setup().await;
    let part = t.create_part("22pF", "0402", 5).await;
    let pid = num(&part["id"]);

    // 手工新建草稿工程。
    let draft = t.create_project("草稿转正式", Some("draft")).await;
    let did = num(&draft["id"]);
    assert_eq!(draft["status"], "draft");
    t.add_item(did, pid, 2, "C1").await;

    // 草稿不占库存。
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 0);

    // 转为正式 → 占用 2。
    let r = t
        .patch(&format!("/api/projects/{did}"), json!({ "status": "active" }))
        .await;
    assert_status(&r, StatusCode::OK, "草稿转正式");
    assert_eq!(r.json()["status"], "active");
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 2);

    // 正式 → 草稿（未扣减允许）→ 占用归零。
    let r = t
        .patch(&format!("/api/projects/{did}"), json!({ "status": "draft" }))
        .await;
    assert_status(&r, StatusCode::OK, "正式转草稿");
    assert_eq!(r.json()["status"], "draft");
    let p = t.get_json(&format!("/api/parts/{pid}")).await;
    assert_eq!(num(&p["reserved_qty"]), 0);

    // 非法状态 → 400 INVALID_PROJECT_STATUS。
    let r = t
        .patch(&format!("/api/projects/{did}"), json!({ "status": "archived" }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "非法状态");
    assert_eq!(r.error_code(), "INVALID_PROJECT_STATUS");
    let r = t
        .post("/api/projects", json!({ "name": "非法状态工程", "status": "weird" }))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "创建时非法状态");
    assert_eq!(r.error_code(), "INVALID_PROJECT_STATUS");

    // 导入为草稿：as_draft=true 的新建工程 → status=draft。
    let csv = "序号,数量,位号,数值或型号,封装\n1,2,C1,22pF,0402\n";
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----bomcenterV020")
        .body(Body::from(format!(
            "------bomcenterV020\r\nContent-Disposition: form-data; name=\"file\"; filename=\"draft.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n------bomcenterV020--\r\n"
        )))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::OK, "上传 CSV");
    let token = r.json()["token"].as_str().unwrap().to_string();

    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token,
                "project": { "name": "导入草稿工程", "description": "" },
                "mode": "create",
                "as_draft": true
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "提交导入为草稿");
    let committed = r.json();
    let new_id = num(&committed["project_id"]);
    assert_eq!(num(&committed["assets_saved"]), 0);
    let detail = t.get_json(&format!("/api/projects/{new_id}")).await;
    assert_eq!(detail["project"]["status"], "draft");
    assert_eq!(num(&detail["project"]["total_qty"]), 2);
}

// ---------------------------------------------------------------------------
// 6. 设置：默认值、修改、校验、令牌轮换、mcp-info
// ---------------------------------------------------------------------------

#[tokio::test]
async fn settings_defaults_patch_rotate_and_mcp_info() {
    let t = setup().await;

    let s = t.get_json("/api/settings").await;
    assert_eq!(s["site_name"], "BOM 配件库");
    assert_eq!(s["mcp_enabled"], false);
    assert_eq!(s["mcp_token"], "");
    assert_eq!(s["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(s["mcp_endpoint"], "/mcp");

    // 修改站点名与开关。
    let r = t
        .patch("/api/settings", json!({ "site_name": "  我的物料库  ", "mcp_enabled": true }))
        .await;
    assert_status(&r, StatusCode::OK, "PATCH settings");
    let s = r.json();
    assert_eq!(s["site_name"], "我的物料库", "应 trim");
    assert_eq!(s["mcp_enabled"], true);
    assert_eq!(s["mcp_token"], "", "开启 MCP 不应自动生成令牌");

    // 校验：空名 / 超长。
    let r = t.patch("/api/settings", json!({ "site_name": "   " })).await;
    assert_status(&r, StatusCode::BAD_REQUEST, "空站点名");
    assert_eq!(r.error_code(), "SITE_NAME_REQUIRED");
    let long = "长".repeat(61);
    let r = t.patch("/api/settings", json!({ "site_name": long })).await;
    assert_status(&r, StatusCode::BAD_REQUEST, "超长站点名");
    assert_eq!(r.error_code(), "SITE_NAME_TOO_LONG");

    // 令牌轮换：bom_mcp_ + 32 hex；轮换后旧令牌变化。
    let r = t.post("/api/settings/mcp-token/rotate", json!({})).await;
    assert_status(&r, StatusCode::OK, "rotate token");
    let tok1 = r.json()["mcp_token"].as_str().unwrap().to_string();
    assert!(tok1.starts_with("bom_mcp_"), "令牌前缀：{tok1}");
    assert_eq!(tok1.len(), "bom_mcp_".len() + 32);
    assert!(tok1["bom_mcp_".len()..]
        .chars()
        .all(|c| c.is_ascii_hexdigit()));

    let r = t.post("/api/settings/mcp-token/rotate", json!({})).await;
    let tok2 = r.json()["mcp_token"].as_str().unwrap().to_string();
    assert_ne!(tok1, tok2);

    // mcp-info：端点、协议、9 个工具与 inputSchema。
    let info = t.get_json("/api/settings/mcp-info").await;
    assert_eq!(info["enabled"], true);
    assert_eq!(info["endpoint_path"], "/mcp");
    assert_eq!(info["protocol_version"], "2025-03-26");
    assert_eq!(info["server_name"], "bomcenter");
    assert_eq!(info["server_version"], env!("CARGO_PKG_VERSION"));
    let tools = info["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);
    let names: Vec<&str> = tools.iter().map(|x| x["name"].as_str().unwrap()).collect();
    for expected in [
        "inventory_overview",
        "search_parts",
        "get_part",
        "find_alternatives",
        "list_projects",
        "get_project_bom",
        "check_bom",
        "save_draft_bom",
        "get_guides",
    ] {
        assert!(names.contains(&expected), "缺少工具 {expected}");
    }
    for tool in tools {
        assert!(tool["description"].as_str().unwrap().len() > 10);
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool["readOnly"].is_boolean());
        if tool["name"] == "save_draft_bom" {
            assert_eq!(tool["readOnly"], false);
        } else {
            assert_eq!(tool["readOnly"], true);
        }
    }
    assert_eq!(
        tools
            .iter()
            .find(|x| x["name"] == "check_bom")
            .unwrap()["inputSchema"]["required"],
        json!(["items"])
    );
}

// ---------------------------------------------------------------------------
// 7. MCP：鉴权、协议方法、JSON-RPC 错误
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mcp_auth_and_protocol() {
    let t = setup().await;

    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });

    // 默认关闭 → 403 MCP_DISABLED。
    let r = t.mcp("whatever", ping.clone()).await;
    assert_status(&r, StatusCode::FORBIDDEN, "MCP 关闭");
    assert_eq!(r.error_code(), "MCP_DISABLED");

    // 开启但未生成令牌 → 401 MCP_UNAUTHORIZED。
    let r = t.patch("/api/settings", json!({ "mcp_enabled": true })).await;
    assert_status(&r, StatusCode::OK, "开启 MCP");
    let r = t.mcp("whatever", ping.clone()).await;
    assert_status(&r, StatusCode::UNAUTHORIZED, "未生成令牌");
    assert_eq!(r.error_code(), "MCP_UNAUTHORIZED");

    // 生成令牌后：缺令牌 / 错令牌 → 401。
    let r = t.post("/api/settings/mcp-token/rotate", json!({})).await;
    let token = r.json()["mcp_token"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&ping).unwrap()))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::UNAUTHORIZED, "缺令牌");
    assert_eq!(r.error_code(), "MCP_UNAUTHORIZED");
    let r = t.mcp("bom_mcp_wrong", ping.clone()).await;
    assert_status(&r, StatusCode::UNAUTHORIZED, "错令牌");
    assert_eq!(r.error_code(), "MCP_UNAUTHORIZED");

    // 轮换后旧令牌失效。
    let r = t.post("/api/settings/mcp-token/rotate", json!({})).await;
    let new_token = r.json()["mcp_token"].as_str().unwrap().to_string();
    let r = t.mcp(&token, ping.clone()).await;
    assert_status(&r, StatusCode::UNAUTHORIZED, "旧令牌失效");
    let token = new_token;

    // X-API-Key 鉴权同样有效。
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-api-key", &token)
        .body(Body::from(serde_json::to_vec(&ping).unwrap()))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::OK, "X-API-Key 鉴权");

    // 同一端点也挂在 /api/mcp。
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&ping).unwrap()))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::OK, "POST /api/mcp");

    // initialize。
    let r = t
        .mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "test", "version": "1.0" }
                }
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "initialize");
    let body = r.json();
    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["id"], 1);
    assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(body["result"]["serverInfo"]["name"], "bomcenter");
    assert_eq!(body["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["result"]["capabilities"]["tools"].is_object());
    assert!(body["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("available_qty"));

    // notifications/initialized → 202 且无 body。
    let r = t
        .mcp(
            &token,
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
    assert_status(&r, StatusCode::ACCEPTED, "notifications/initialized");
    assert!(r.body.is_empty(), "通知不应有响应体");

    // ping → result 为 {}。
    let r = t.mcp(&token, ping.clone()).await;
    assert_status(&r, StatusCode::OK, "ping");
    assert_eq!(r.json()["result"], json!({}));

    // tools/list → 9 个工具，带 inputSchema 与 readOnlyHint。
    let r = t
        .mcp(&token, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let body = r.json();
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);
    for tool in tools {
        assert!(tool["name"].is_string());
        assert!(tool["description"].is_string());
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool["annotations"]["readOnlyHint"].is_boolean());
    }
    let save = tools.iter().find(|x| x["name"] == "save_draft_bom").unwrap();
    assert_eq!(save["annotations"]["readOnlyHint"], false);

    // 未知方法 → -32601。
    let r = t
        .mcp(&token, json!({ "jsonrpc": "2.0", "id": 3, "method": "no/such" }))
        .await;
    assert_eq!(r.json()["error"]["code"], -32601);

    // 非法 JSON → -32700（HTTP 200）。
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from("{not json"))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::OK, "非法 JSON");
    assert_eq!(r.json()["error"]["code"], -32700);

    // tools/call 缺 name → -32602。
    let r = t
        .mcp(
            &token,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {} }),
        )
        .await;
    assert_eq!(r.json()["error"]["code"], -32602);

    // 未知工具 → result.isError=true（协议层仍成功）。
    let text = t.mcp_tool_err(&token, "no_such_tool", json!({})).await;
    assert!(text.contains("UNKNOWN_TOOL"), "错误文本：{text}");

    // 批量请求：[ping, tools/list] → 2 个响应；纯通知批量 → 202。
    let r = t
        .mcp(
            &token,
            json!([
                { "jsonrpc": "2.0", "id": 10, "method": "ping" },
                { "jsonrpc": "2.0", "id": 11, "method": "tools/list" }
            ]),
        )
        .await;
    assert_status(&r, StatusCode::OK, "批量请求");
    let arr = r.json();
    assert_eq!(arr.as_array().unwrap().len(), 2);
    assert_eq!(arr[0]["id"], 10);
    assert_eq!(arr[1]["id"], 11);

    let r = t
        .mcp(
            &token,
            json!([{ "jsonrpc": "2.0", "method": "notifications/initialized" }]),
        )
        .await;
    assert_status(&r, StatusCode::ACCEPTED, "纯通知批量");

    // GET /mcp → 405 + Allow；OPTIONS → 204 + CORS。
    let r = t.get("/mcp").await;
    assert_status(&r, StatusCode::METHOD_NOT_ALLOWED, "GET /mcp");
    assert_eq!(r.headers.get(header::ALLOW).unwrap(), "POST, OPTIONS");
    let req = Request::builder()
        .method(Method::OPTIONS)
        .uri("/mcp")
        .body(Body::empty())
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::NO_CONTENT, "OPTIONS /mcp");
    assert_eq!(r.headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), "*");
}

// ---------------------------------------------------------------------------
// 8. MCP 工具：库存查询、替代料、工程 BOM
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mcp_read_tools_inventory_search_part_alternatives_projects() {
    let t = setup().await;
    let token = t.enable_mcp().await;

    // 准备数据：
    // - 10kΩ 0603 stock 100（无占用）
    // - 10kΩ 0603 stock 10（另一颗，无占用，可做替代）
    // - 100nF 0603 stock 20，被正式工程占 20 → available 0
    let p1 = t.create_part_mpn("10kΩ", "0603", 100, "RC0603-10K-A").await;
    let p1_id = num(&p1["id"]);
    let p2 = t.create_part_mpn("10kΩ", "0603", 10, "RC0603-10K-B").await;
    let p2_id = num(&p2["id"]);
    let p3 = t.create_part("100nF", "0603", 20).await;
    let p3_id = num(&p3["id"]);

    let proj = t.create_project("主控板 RevA", None).await;
    let proj_id = num(&proj["id"]);
    t.add_item(proj_id, p1_id, 5, "R1,R2").await;
    t.add_item(proj_id, p3_id, 20, "C1").await;

    // inventory_overview。
    let ov = t.mcp_tool(&token, "inventory_overview", json!({})).await;
    assert_eq!(num(&ov["stats"]["parts"]), 3);
    assert_eq!(num(&ov["stats"]["projects"]), 1);
    assert_eq!(num(&ov["stats"]["total_stock"]), 130);
    assert_eq!(num(&ov["stats"]["low_stock_parts"]), 1, "100nF 被占满");
    assert_eq!(num(&ov["stats"]["draft_projects"]), 0);
    assert!(ov["stock_semantics"]["available_qty"]
        .as_str()
        .unwrap()
        .contains("可用量"));
    let low = ov["low_stock_parts"].as_array().unwrap();
    assert_eq!(low.len(), 1);
    assert_eq!(num(&low[0]["part_id"]), p3_id);
    assert_eq!(num(&low[0]["available_qty"]), 0);

    // search_parts：关键词 + in_stock_only。
    let res = t
        .mcp_tool(&token, "search_parts", json!({ "q": "10k", "in_stock_only": true }))
        .await;
    assert_eq!(num(&res["total"]), 2);
    let items = res["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    // 默认按 available 降序：100 的在前。
    assert_eq!(num(&items[0]["part_id"]), p1_id);
    assert_eq!(num(&items[0]["stock_qty"]), 100);
    assert_eq!(num(&items[0]["reserved_qty"]), 5);
    assert_eq!(num(&items[0]["available_qty"]), 95);
    assert!(items[0]["used_by"].as_array().unwrap().iter().any(|u| {
        u["project_name"] == "主控板 RevA" && u["status"] == "active" && u["consumed"] == false
    }));

    // search_parts：不存在的分类 → 空列表 + note。
    let res = t
        .mcp_tool(&token, "search_parts", json!({ "category": "不存在的分类" }))
        .await;
    assert_eq!(num(&res["total"]), 0);
    assert!(res["note"].as_str().unwrap().contains("没有名为"));

    // search_parts：非法 sort → isError。
    let text = t
        .mcp_tool_err(&token, "search_parts", json!({ "sort": "weird" }))
        .await;
    assert!(text.contains("sort"), "错误文本：{text}");

    // get_part：按 part_id / mpn / supplier_part。
    let res = t.mcp_tool(&token, "get_part", json!({ "part_id": p1_id })).await;
    assert_eq!(res["found"], true);
    assert_eq!(num(&res["part"]["part_id"]), p1_id);
    assert_eq!(num(&res["part"]["available_qty"]), 95);
    assert_eq!(res["part"]["used_by"][0]["project_name"], "主控板 RevA");

    let text = t
        .mcp_tool_err(&token, "get_part", json!({ "mpn": "NOPE-123" }))
        .await;
    assert!(text.contains("PART_NOT_FOUND"), "错误文本：{text}");

    // find_alternatives：以 p1 为目标 → p2 是同规格同封装替代。
    let res = t
        .mcp_tool(&token, "find_alternatives", json!({ "part_id": p1_id }))
        .await;
    assert_eq!(res["found"], true);
    let alts = res["alternatives"].as_array().unwrap();
    assert!(!alts.is_empty(), "应有替代料");
    assert_eq!(num(&alts[0]["part_id"]), p2_id);
    assert_eq!(alts[0]["reason"], "同规格同封装");

    // list_projects。
    let res = t.mcp_tool(&token, "list_projects", json!({})).await;
    assert_eq!(num(&res["count"]), 1);
    let pj = &res["projects"][0];
    assert_eq!(num(&pj["project_id"]), proj_id);
    assert_eq!(pj["status"], "active");
    assert_eq!(pj["stock_consumed"], false);
    // 100nF 被本工程占满（available = 0，但未超占）→ 不算缺料；active 工程缺料看 available < 0。
    assert_eq!(num(&pj["shortage_count"]), 0);

    // get_project_bom：按名称（不区分大小写）。
    let res = t
        .mcp_tool(&token, "get_project_bom", json!({ "project_name": "主控板 reva" }))
        .await;
    assert_eq!(num(&res["project"]["project_id"]), proj_id);
    let lines = res["items"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    let c_line = lines.iter().find(|l| l["value"] == "100nF").unwrap();
    assert_eq!(num(&c_line["stock_qty"]), 20);
    assert_eq!(num(&c_line["available_qty"]), 0);
    assert_eq!(c_line["designators"], "C1");

    let text = t
        .mcp_tool_err(&token, "get_project_bom", json!({ "project_name": "不存在工程" }))
        .await;
    assert!(text.contains("PROJECT_NOT_FOUND"), "错误文本：{text}");

    // get_guides。
    let res = t.mcp_tool(&token, "get_guides", json!({})).await;
    assert_eq!(res["server"]["name"], "bomcenter");
    assert_eq!(res["server"]["protocol_version"], "2025-03-26");
    assert!(!res["workflow"].as_array().unwrap().is_empty());
    assert!(!res["prompt_example"].as_str().unwrap().is_empty());
    assert_eq!(res["tool_summary"].as_array().unwrap().len(), 9);
}

// ---------------------------------------------------------------------------
// 9. MCP 工具：check_bom 与 save_draft_bom
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mcp_check_bom_and_save_draft_bom() {
    let t = setup().await;
    let token = t.enable_mcp().await;

    let p1 = t.create_part_mpn("10kΩ", "0603", 100, "RC0603-10K-A").await;
    let p1_id = num(&p1["id"]);
    let p2 = t.create_part_mpn("10kΩ", "0603", 10, "RC0603-10K-B").await;
    let _p2_id = num(&p2["id"]);
    let p3 = t.create_part("100nF", "0603", 20).await;
    let p3_id = num(&p3["id"]);

    // check_bom：一行够（10kΩ 需求 50）、一行缺（100nF 需求 30 > 20）、一行未匹配。
    let res = t
        .mcp_tool(
            &token,
            "check_bom",
            json!({
                "items": [
                    { "value": "10kΩ", "package": "0603", "qty": 50, "designators": "R1-R50" },
                    { "value": "100nF", "package": "0603", "qty": 30, "designators": "C1-C30" },
                    { "value": "不存在的器件", "package": "SOT-23", "qty": 2 }
                ]
            }),
        )
        .await;
    let summary = &res["summary"];
    assert_eq!(num(&summary["total_lines"]), 3);
    assert_eq!(num(&summary["enough_lines"]), 1);
    assert_eq!(num(&summary["shortage_lines"]), 1);
    assert_eq!(num(&summary["unmatched_lines"]), 1);
    assert_eq!(num(&summary["total_qty"]), 82);
    assert_eq!(num(&summary["shortage_qty"]), 10);

    let lines = res["lines"].as_array().unwrap();
    let enough = &lines[0];
    assert_eq!(enough["status"], "enough");
    assert_eq!(enough["matched_by"], "value");
    assert_eq!(num(&enough["part"]["part_id"]), p1_id);
    assert_eq!(num(&enough["available_before"]), 100);
    assert_eq!(num(&enough["available_after"]), 50);

    let shortage = &lines[1];
    assert_eq!(shortage["status"], "shortage");
    assert_eq!(num(&shortage["shortage_qty"]), 10);
    let alts = shortage["alternatives"].as_array().unwrap();
    assert!(!alts.is_empty(), "缺料行应带替代料");
    assert!(alts.iter().all(|a| a["part_id"] != json!(p3_id)));

    let unmatched = &lines[2];
    assert_eq!(unmatched["status"], "unmatched");
    assert!(unmatched["similar_in_stock"].is_array());

    // 同物料多行按顺序消耗剩余可用量：100nF 两行各 15 → 第一行 enough、第二行 shortage 10。
    let res = t
        .mcp_tool(
            &token,
            "check_bom",
            json!({
                "allow_alternatives": false,
                "items": [
                    { "value": "100nF", "package": "0603", "qty": 15 },
                    { "value": "100nF", "package": "0603", "qty": 15 }
                ]
            }),
        )
        .await;
    let lines = res["lines"].as_array().unwrap();
    assert_eq!(lines[0]["status"], "enough");
    assert_eq!(num(&lines[0]["available_after"]), 5);
    assert_eq!(lines[1]["status"], "shortage");
    assert_eq!(num(&lines[1]["shortage_qty"]), 10);
    assert!(lines[1].get("alternatives").is_none(), "allow_alternatives=false 不返回替代料");

    // 参数校验：空 items / 缺字段 / qty 非法。
    let text = t.mcp_tool_err(&token, "check_bom", json!({ "items": [] })).await;
    assert!(text.contains("items 不能为空"), "错误文本：{text}");
    let text = t
        .mcp_tool_err(&token, "check_bom", json!({ "items": [{ "qty": 1 }] }))
        .await;
    assert!(text.contains("至少要提供"), "错误文本：{text}");
    let text = t
        .mcp_tool_err(
            &token,
            "check_bom",
            json!({ "items": [{ "value": "10kΩ", "qty": 0 }] }),
        )
        .await;
    assert!(text.contains("qty"), "错误文本：{text}");

    // save_draft_bom：只匹配已有物料、不建物料、不扣库存、不占库存。
    let before_parts = num(&t.get_json("/api/facets").await["stats"]["parts"]);
    let res = t
        .mcp_tool(
            &token,
            "save_draft_bom",
            json!({
                "project_name": "AI 新主板 RevA",
                "description": "由 MCP 生成",
                "note": "仅用库存现有料",
                "items": [
                    { "value": "10kΩ", "package": "0603", "qty": 12, "designators": "R1-R12" },
                    { "value": "100nF", "package": "0603", "qty": 30, "designators": "C1-C30" },
                    { "value": "不存在的器件", "package": "SOT-23", "qty": 2 }
                ]
            }),
        )
        .await;
    let new_id = num(&res["project_id"]);
    assert_eq!(res["status"], "draft");
    assert_eq!(num(&res["lines_created"]), 2);
    assert_eq!(num(&res["matched_lines"]), 2);
    assert_eq!(res["unmatched_lines"].as_array().unwrap().len(), 1);
    assert_eq!(res["unmatched_lines"][0]["value"], "不存在的器件");
    let shortages = res["shortages"].as_array().unwrap();
    assert_eq!(shortages.len(), 1, "100nF 需求 30 > 可用 20");
    assert_eq!(num(&shortages[0]["part_id"]), p3_id);
    assert_eq!(num(&shortages[0]["required"]), 30);
    assert_eq!(num(&shortages[0]["available_qty"]), 20);
    assert_eq!(num(&shortages[0]["shortage"]), 10);

    // 数据库校验：草稿工程、source_type=mcp、说明合并 note、不建新物料、库存不变、不占库存。
    let detail = t.get_json(&format!("/api/projects/{new_id}")).await;
    assert_eq!(detail["project"]["status"], "draft");
    assert_eq!(detail["project"]["source_type"], "mcp");
    assert_eq!(detail["project"]["stock_consumed"], false);
    assert_eq!(detail["project"]["description"], "由 MCP 生成\n\n仅用库存现有料");
    assert_eq!(num(&detail["project"]["line_count"]), 2);
    assert_eq!(detail["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        num(&t.get_json("/api/facets").await["stats"]["parts"]),
        before_parts,
        "save_draft_bom 不应创建物料"
    );
    let p1_now = t.get_json(&format!("/api/parts/{p1_id}")).await;
    assert_eq!(num(&p1_now["stock_qty"]), 100);
    assert_eq!(num(&p1_now["reserved_qty"]), 0, "草稿不占库存");
    let p3_now = t.get_json(&format!("/api/parts/{p3_id}")).await;
    assert_eq!(num(&p3_now["reserved_qty"]), 0);

    // 重名 → isError（PROJECT_NAME_EXISTS）。
    let text = t
        .mcp_tool_err(
            &token,
            "save_draft_bom",
            json!({
                "project_name": "AI 新主板 RevA",
                "items": [{ "value": "10kΩ", "package": "0603", "qty": 1 }]
            }),
        )
        .await;
    assert!(text.contains("PROJECT_NAME_EXISTS"), "错误文本：{text}");

    // 非法参数。
    let text = t
        .mcp_tool_err(&token, "save_draft_bom", json!({ "items": [] }))
        .await;
    assert!(text.contains("project_name"), "错误文本：{text}");
    let text = t
        .mcp_tool_err(
            &token,
            "save_draft_bom",
            json!({ "project_name": "   ", "items": [{ "value": "10kΩ", "qty": 1 }] }),
        )
        .await;
    assert!(text.contains("project_name"), "错误文本：{text}");

    // 转为正式后开始占用库存。
    let r = t
        .patch(&format!("/api/projects/{new_id}"), json!({ "status": "active" }))
        .await;
    assert_status(&r, StatusCode::OK, "草稿转正式");
    let p1_now = t.get_json(&format!("/api/parts/{p1_id}")).await;
    assert_eq!(num(&p1_now["reserved_qty"]), 12);
    let p3_now = t.get_json(&format!("/api/parts/{p3_id}")).await;
    assert_eq!(num(&p3_now["reserved_qty"]), 30);
    assert_eq!(num(&p3_now["available_qty"]), -10);
}

// ---------------------------------------------------------------------------
// 10. 工程图片资产：epro2 提取 → 预览 → 提交 → 读取 → 覆盖/合并
// ---------------------------------------------------------------------------

/// 1×1 透明 PNG（68 字节）。
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn rec(rtype: &str, id: Option<&str>, body: Value) -> String {
    let mut head = serde_json::Map::new();
    head.insert("type".to_string(), json!(rtype));
    if let Some(id) = id {
        head.insert("id".to_string(), json!(id));
    }
    format!(
        "{}||{}|",
        Value::Object(head),
        serde_json::to_string(&body).unwrap()
    )
}

/// 带两张 IMAGE 的 .epro2：原理图页（SCH_PAGE uuid page-1 → 标题 P1）与 PCB（PCB uuid pcb-1 → 标题 PCB1）。
fn epro2_with_images() -> Vec<u8> {
    let device_name = serde_json::to_string(&json!({
        "name": "HGC0805R5106K500NSLJ", "source": "", "uuid": "dev-c"
    }))
    .unwrap();
    let lines = vec![
        rec("DOCHEAD", None, json!({ "docType": "DEVICE", "uuid": "dev-c" })),
        rec(
            "META",
            None,
            json!({
                "title": "HGC",
                "attributes": {
                    "Value": "10uF",
                    "Supplier Part": "C22367830",
                    "Manufacturer": "Chinocera(华瓷)",
                    "Manufacturer Part": "HGC0805R5106K500NSLJ",
                    "Supplier Footprint": "0805",
                    "Supplier": "LCSC",
                    "Description": "容值:10uF;精度:±10%;额定电压:50V;",
                    "Add into BOM": "yes",
                    "Designator": "C?"
                }
            }),
        ),
        rec("DOCHEAD", None, json!({ "docType": "SCH_PAGE", "uuid": "page-1" })),
        rec("META", None, json!({ "title": "P1" })),
        rec(
            "COMPONENT",
            Some("c1"),
            json!({
                "partId": "HGC0805R5106K500NSLJ.1",
                "attrs": { "DeviceName": device_name }
            }),
        ),
        rec(
            "ATTR",
            Some("a1"),
            json!({ "parentId": "c1", "key": "Designator", "value": "C1" }),
        ),
        rec(
            "ATTR",
            Some("a2"),
            json!({ "parentId": "c1", "key": "Device", "value": "dev-c" }),
        ),
        rec("DOCHEAD", None, json!({ "docType": "PCB", "uuid": "pcb-1" })),
        rec("META", None, json!({ "title": "PCB1" })),
    ];
    let stream = lines.join("\n");
    let project2 = r#"{"title":"JLC Demo Board.epro2","editorVersion":"4.1.78"}"#;
    build_zip(&[
        ("project2.json", project2.as_bytes()),
        ("board.epru", stream.as_bytes()),
        ("IMAGE/page-1.png", TINY_PNG),
        ("IMAGE/pcb-1.png", TINY_PNG),
    ])
}

const ASSET_BOUNDARY: &str = "----bomcenterAssetBoundary";

fn multipart_upload(filename: &str, content: &[u8]) -> Request<Body> {
    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice(
        format!(
            "--{ASSET_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{ASSET_BOUNDARY}--\r\n").as_bytes());
    Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={ASSET_BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn project_assets_preview_commit_fetch_replace_merge() {
    let t = setup().await;
    let zip = epro2_with_images();

    // 1) 上传预览：assets 元数据（kind/name/mime/宽高/大小）。
    let r = t.send_raw(multipart_upload("demo.epro2", &zip)).await;
    assert_status(&r, StatusCode::OK, "上传 .epro2");
    let preview = r.json();
    let token = preview["token"].as_str().unwrap().to_string();
    assert_eq!(preview["kind"], "jlc_project");
    let assets = preview["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 2, "应提取 2 张图片：{preview}");
    let sch = assets.iter().find(|a| a["kind"] == "schematic").unwrap();
    assert_eq!(sch["name"], "P1");
    assert_eq!(sch["doc_uuid"], "page-1");
    assert_eq!(sch["mime"], "image/png");
    assert_eq!(num(&sch["width"]), 1);
    assert_eq!(num(&sch["height"]), 1);
    assert_eq!(num(&sch["byte_size"]), TINY_PNG.len() as i64);
    let pcb = assets.iter().find(|a| a["kind"] == "pcb").unwrap();
    assert_eq!(pcb["name"], "PCB1");
    assert_eq!(pcb["doc_uuid"], "pcb-1");
    let sch_key = sch["key"].as_str().unwrap().to_string();

    // 2) 预览图字节。
    let r = t
        .get(&format!("/api/import/preview-asset/{token}/{sch_key}"))
        .await;
    assert_status(&r, StatusCode::OK, "预览资产字节");
    assert_eq!(r.body, TINY_PNG);
    assert_eq!(
        r.headers.get(header::CONTENT_TYPE).unwrap(),
        "image/png"
    );

    // 预览资产错误：不存在的 key → 404；非法 key → 400；非法 token → 400。
    let r = t
        .get(&format!("/api/import/preview-asset/{token}/nope.png"))
        .await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在的预览资产");
    assert_eq!(r.error_code(), "ASSET_NOT_FOUND");
    let r = t
        .get(&format!("/api/import/preview-asset/{token}/..%2Fsecret"))
        .await;
    assert_status(&r, StatusCode::BAD_REQUEST, "非法资产 key");
    assert_eq!(r.error_code(), "INVALID_ASSET_KEY");
    let r = t.get("/api/import/preview-asset/not-a-token/x.png").await;
    assert_status(&r, StatusCode::BAD_REQUEST, "非法 token");
    assert_eq!(r.error_code(), "INVALID_TOKEN");

    // 3) 提交（新建，正式工程）→ assets_saved=2；工程详情带 assets；可读取字节。
    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token,
                "project": { "name": "带图的工程", "description": "含原理图与 PCB" },
                "mode": "create"
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "提交带图工程");
    let committed = r.json();
    let project_id = num(&committed["project_id"]);
    assert_eq!(num(&committed["assets_saved"]), 2);

    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(detail["project"]["status"], "active");
    assert_eq!(num(&detail["project"]["asset_count"]), 2);
    let d_assets = detail["assets"].as_array().unwrap();
    assert_eq!(d_assets.len(), 2);
    let d_sch = d_assets
        .iter()
        .find(|a| a["kind"] == "schematic")
        .expect("详情应含原理图");
    assert_eq!(d_sch["name"], "P1");
    assert_eq!(d_sch["mime"], "image/png");
    assert_eq!(num(&d_sch["width"]), 1);
    let asset_id = num(&d_sch["id"]);
    assert!(d_sch.get("data").is_none(), "元数据不应包含图片字节");

    let r = t
        .get(&format!("/api/projects/{project_id}/assets/{asset_id}"))
        .await;
    assert_status(&r, StatusCode::OK, "读取工程资产");
    assert_eq!(r.body, TINY_PNG);
    assert_eq!(
        r.headers.get(header::CONTENT_TYPE).unwrap(),
        "image/png"
    );
    assert!(r
        .headers
        .get(header::CACHE_CONTROL)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("private"));
    assert_eq!(
        r.headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );

    // 不存在的资产 / 不存在的工程 → 404。
    let r = t
        .get(&format!("/api/projects/{project_id}/assets/999999"))
        .await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在的资产");
    assert_eq!(r.error_code(), "ASSET_NOT_FOUND");
    let r = t.get("/api/projects/999999/assets/1").await;
    assert_status(&r, StatusCode::NOT_FOUND, "不存在的工程资产");
    assert_eq!(r.error_code(), "ASSET_NOT_FOUND");

    // 4) 覆盖导入（replace）：旧资产被替换，仍为 2 张。
    let r = t.send_raw(multipart_upload("demo.epro2", &zip)).await;
    assert_status(&r, StatusCode::OK, "再次上传");
    let token2 = r.json()["token"].as_str().unwrap().to_string();
    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token2,
                "project": { "name": "带图的工程", "description": "" },
                "mode": "replace",
                "target_project_id": project_id
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "覆盖导入");
    assert_eq!(num(&r.json()["assets_saved"]), 2);
    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(num(&detail["project"]["asset_count"]), 2, "覆盖后仍为 2 张");
    assert_eq!(detail["assets"].as_array().unwrap().len(), 2);

    // 5) 合并导入（merge）：按 doc_uuid upsert，不重复。
    let r = t.send_raw(multipart_upload("demo.epro2", &zip)).await;
    assert_status(&r, StatusCode::OK, "第三次上传");
    let token3 = r.json()["token"].as_str().unwrap().to_string();
    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token3,
                "project": { "name": "带图的工程", "description": "" },
                "mode": "merge",
                "target_project_id": project_id
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "合并导入");
    assert_eq!(num(&r.json()["assets_saved"]), 2);
    let detail = t.get_json(&format!("/api/projects/{project_id}")).await;
    assert_eq!(num(&detail["project"]["asset_count"]), 2, "合并后不重复");

    // 6) 已扣减工程禁止覆盖/合并导入（409 PROJECT_CONSUMED）。
    // 先把物料库存补足（导入的物料初始库存为 0），再装配扣减。
    let detail_now = t.get_json(&format!("/api/projects/{project_id}")).await;
    let imp_part_id = num(&detail_now["items"][0]["part_id"]);
    let r = t
        .put(&format!("/api/parts/{imp_part_id}/stock"), json!({ "qty": 10 }))
        .await;
    assert_status(&r, StatusCode::OK, "补足导入物料库存");
    let r = t
        .post(&format!("/api/projects/{project_id}/consume"), json!({}))
        .await;
    assert_status(&r, StatusCode::OK, "扣减带图工程");
    let r = t.send_raw(multipart_upload("demo.epro2", &zip)).await;
    let token4 = r.json()["token"].as_str().unwrap().to_string();
    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token4,
                "project": { "name": "带图的工程", "description": "" },
                "mode": "merge",
                "target_project_id": project_id
            }),
        )
        .await;
    assert_status(&r, StatusCode::CONFLICT, "已扣减工程合并导入");
    assert_eq!(r.error_code(), "PROJECT_CONSUMED");

    // 7) 删除工程后资产级联删除（资产接口 404，数据库无残留）。
    let r = t.delete(&format!("/api/projects/{project_id}")).await;
    assert_status(&r, StatusCode::NO_CONTENT, "删除带图工程");
    let r = t
        .get(&format!("/api/projects/{project_id}/assets/{asset_id}"))
        .await;
    assert_status(&r, StatusCode::NOT_FOUND, "工程删除后资产不可读");
}

// ---------------------------------------------------------------------------
// 11. CSV 导入无资产（兼容回归）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn csv_import_has_no_assets() {
    let t = setup().await;
    let csv = "序号,数量,位号,数值或型号,封装\n1,3,\"C1,C2,C3\",10uF,0805\n";
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/import/preview")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={ASSET_BOUNDARY}"),
        )
        .body(Body::from(format!(
            "--{ASSET_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"bom.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--{ASSET_BOUNDARY}--\r\n"
        )))
        .unwrap();
    let r = t.send_raw(req).await;
    assert_status(&r, StatusCode::OK, "上传 CSV");
    let preview = r.json();
    assert_eq!(preview["assets"].as_array().unwrap().len(), 0);
    let token = preview["token"].as_str().unwrap().to_string();
    let r = t
        .post(
            "/api/import/commit",
            json!({
                "token": token,
                "project": { "name": "CSV 工程", "description": "" },
                "mode": "create"
            }),
        )
        .await;
    assert_status(&r, StatusCode::OK, "提交 CSV 工程");
    let committed = r.json();
    assert_eq!(num(&committed["assets_saved"]), 0);
    let detail = t
        .get_json(&format!("/api/projects/{}", num(&committed["project_id"])))
        .await;
    assert_eq!(detail["assets"].as_array().unwrap().len(), 0);
    assert_eq!(num(&detail["project"]["asset_count"]), 0);
}
