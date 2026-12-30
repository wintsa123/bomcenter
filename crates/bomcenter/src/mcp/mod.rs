//! MCP（Model Context Protocol）服务端：JSON-RPC 2.0 over stateless Streamable HTTP。
//!
//! 协议版本：`2025-03-26`。无会话状态：每个 POST 独立处理，不返回 `Mcp-Session-Id`，
//! 响应为 `application/json`（不提供 SSE 流）。
//!
//! 支持的方法：
//! - `initialize`（返回 protocolVersion / capabilities / serverInfo / instructions）
//! - `notifications/initialized` 等通知（不返回 JSON-RPC 响应，HTTP 202）
//! - `ping`
//! - `tools/list`
//! - `tools/call`（工具业务失败用 `result.isError = true`，不用 JSON-RPC error）

pub mod tools;

use crate::state::AppState;
use serde_json::{json, Value};

/// 对外声明的 MCP 协议版本。
pub const PROTOCOL_VERSION: &str = "2025-03-26";
/// 服务名（serverInfo.name）。
pub const SERVER_NAME: &str = "bomcenter";

/// 首次 initialize 时返回给客户端的使用说明。
pub fn instructions() -> String {
    "bomcenter 是本地电子元器件物料库与工程 BOM 管理服务。\
     库存口径：stock_qty=现有库存，reserved_qty=已占用（正式且未扣减工程的 BOM 用量合计），\
     available_qty=可用量（现有 − 已占用，可为负）。\
     推荐流程：inventory_overview → search_parts（优先 available_qty 充足）→ check_bom（校验新 BOM 与替代料）\
     → save_draft_bom（保存草稿工程，不扣库存、不创建新物料）→ 用户在网页端确认转正式。\
     所有库存数据以工具返回为准，不要编造。"
        .to_string()
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

/// 处理单条 JSON-RPC 消息。
///
/// 返回 `None` 表示通知（无 `id` 或 `notifications/*`），HTTP 层应回 202 且不带 body。
pub async fn dispatch(state: &AppState, msg: &Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request：消息必须是 JSON 对象"));
    };
    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    // 通知：无 id，或 method 以 notifications/ 开头 → 不回复
    let is_notification = id.is_none() || method.starts_with("notifications/");
    if is_notification {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    if method.is_empty() {
        return Some(rpc_error(id, -32600, "Invalid Request：缺少 method"));
    }

    let result = match method {
        "initialize" => {
            // 客户端可能请求旧协议版本；统一按服务端支持的版本响应。
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": state.cfg.version,
                },
                "instructions": instructions(),
            })
        }
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<Value> = tools::tool_infos()
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "inputSchema": t.input_schema,
                        "annotations": { "readOnlyHint": t.read_only }
                    })
                })
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if name.is_empty() {
                return Some(rpc_error(
                    id,
                    -32602,
                    "Invalid params：tools/call 需要 params.name",
                ));
            }
            match tools::call_tool(state, &name, &args).await {
                Ok(value) => {
                    let text = serde_json::to_string_pretty(&value)
                        .unwrap_or_else(|_| value.to_string());
                    json!({
                        "content": [ { "type": "text", "text": text } ],
                        "structuredContent": value,
                        "isError": false
                    })
                }
                Err(err) => {
                    // 工具业务失败：用 result.isError=true 返回，保持协议层成功。
                    let text = format!("错误：{}（{}）", err.message, err.code);
                    json!({
                        "content": [ { "type": "text", "text": text } ],
                        "isError": true
                    })
                }
            }
        }
        "resources/list" => json!({ "resources": [] }),
        "resources/templates/list" => json!({ "resourceTemplates": [] }),
        "prompts/list" => json!({ "prompts": [] }),
        other => {
            return Some(rpc_error(
                id,
                -32601,
                format!("Method not found：{other}"),
            ))
        }
    };

    Some(rpc_result(id, result))
}

/// 解析失败时的 JSON-RPC 错误体（id 为 null）。
pub fn parse_error_body() -> Value {
    rpc_error(Value::Null, -32700, "Parse error：请求体不是合法的 JSON")
}

/// 非法请求错误体（id 为 null）。
pub fn invalid_request_body(message: &str) -> Value {
    rpc_error(Value::Null, -32600, message)
}
