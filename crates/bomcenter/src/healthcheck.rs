//! `--healthcheck` 子命令：给容器 `HEALTHCHECK` 用。
//!
//! 运行镜像是 distroless（没有 curl、没有 shell、没有 wget），所以由二进制自己探活：
//! 向本机 `/api/health` 发一次 HTTP/1.1 GET，状态码 2xx 时退出码 0，否则 1。
//!
//! 探测目标：
//! - 默认取 `BOM_BIND` 的端口并固定走回环地址（`0.0.0.0:8080` → `127.0.0.1:8080`）；
//! - `BOM_HEALTHCHECK_ADDR` 非空时直接用它（`host:port`）；
//! - 设置了 `BOM_SOCKET` 时改为通过 Unix Socket 探测；
//! - `BOM_BASE_PATH` 非空时请求 `<base>/api/health`。

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// 探测超时（连接、读、写各自的上限）。
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(4);

/// 解析探测目标地址：优先 `override_addr`，否则用 `bind` 的端口并固定走回环地址。
///
/// - `0.0.0.0:8080` → `127.0.0.1:8080`
/// - `[::]:8080` → `[::1]:8080`
/// - `127.0.0.1:8787` → 原样
/// - 解析不了时尽量取出 `:port`；连端口都没有则回退 `127.0.0.1:8080`
pub fn resolve_addr(bind: &str, override_addr: Option<&str>) -> String {
    if let Some(addr) = override_addr.map(str::trim).filter(|s| !s.is_empty()) {
        return addr.to_string();
    }
    let bind = bind.trim();
    if let Ok(sa) = bind.parse::<SocketAddr>() {
        let ip = match sa.ip() {
            IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            other => other,
        };
        return SocketAddr::new(ip, sa.port()).to_string();
    }
    match bind.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
        Some(port) => format!("127.0.0.1:{port}"),
        None => "127.0.0.1:8080".to_string(),
    }
}

/// 通过 TCP 探测 `addr`（`host:port`，host 可为 IP 或主机名）上的 `path`，返回是否 2xx。
pub fn probe(addr: &str, path: &str, timeout: Duration) -> bool {
    let target = match addr.to_socket_addrs() {
        Ok(mut addrs) => match addrs.next() {
            Some(a) => a,
            None => return false,
        },
        Err(_) => return false,
    };
    match TcpStream::connect_timeout(&target, timeout) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(timeout));
            let _ = stream.set_write_timeout(Some(timeout));
            exchange(&mut stream, addr, path)
        }
        Err(_) => false,
    }
}

/// 通过 Unix Socket 探测（`BOM_SOCKET` 模式）。
#[cfg(unix)]
pub fn probe_unix(socket: &str, path: &str, timeout: Duration) -> bool {
    use std::os::unix::net::UnixStream;
    match UnixStream::connect(socket) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(timeout));
            let _ = stream.set_write_timeout(Some(timeout));
            exchange(&mut stream, "localhost", path)
        }
        Err(_) => false,
    }
}

fn exchange<S: Read + Write>(stream: &mut S, host: &str, path: &str) -> bool {
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: bomcenter-healthcheck\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut buf: Vec<u8> = Vec::with_capacity(256);
    let mut chunk = [0u8; 256];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= 512 || buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    status_is_success(&buf)
}

/// 响应首行是 `HTTP/1.x 2xx ...` 时视为健康。
pub fn status_is_success(resp: &[u8]) -> bool {
    let text = String::from_utf8_lossy(resp);
    let line = text.lines().next().unwrap_or("");
    let mut parts = line.split_whitespace();
    let version = parts.next().unwrap_or("");
    let code = parts.next().unwrap_or("");
    version.starts_with("HTTP/1.") && code.len() == 3 && code.starts_with('2')
}

/// 健康检查入口：返回进程退出码（0 健康 / 1 不健康）。
pub fn run() -> i32 {
    let base_path =
        crate::config::normalize_base_path(&std::env::var("BOM_BASE_PATH").unwrap_or_default());
    let path = format!("{base_path}/api/health");
    let socket = std::env::var("BOM_SOCKET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    #[cfg(unix)]
    if let Some(socket) = socket {
        if probe_unix(&socket, &path, DEFAULT_TIMEOUT) {
            return 0;
        }
        eprintln!("healthcheck 失败：unix:{socket}{path} 未返回 2xx");
        return 1;
    }
    #[cfg(not(unix))]
    let _ = socket;

    let bind = std::env::var("BOM_BIND").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let override_addr = std::env::var("BOM_HEALTHCHECK_ADDR").ok();
    let addr = resolve_addr(&bind, override_addr.as_deref());
    if probe(&addr, &path, DEFAULT_TIMEOUT) {
        0
    } else {
        eprintln!("healthcheck 失败：http://{addr}{path} 未返回 2xx");
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve_once(status: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        addr
    }

    #[test]
    fn probe_ok_on_200() {
        let addr = serve_once("200 OK");
        assert!(probe(&addr, "/api/health", Duration::from_secs(3)));
    }

    #[test]
    fn probe_fails_on_503() {
        let addr = serve_once("503 Service Unavailable");
        assert!(!probe(&addr, "/api/health", Duration::from_secs(3)));
    }

    #[test]
    fn probe_fails_when_nothing_listens() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        drop(listener);
        assert!(!probe(&addr, "/api/health", Duration::from_millis(500)));
    }

    #[test]
    fn status_line_parsing() {
        assert!(status_is_success(b"HTTP/1.1 200 OK\r\n\r\n"));
        assert!(status_is_success(b"HTTP/1.0 204 No Content\r\n\r\n"));
        assert!(!status_is_success(b"HTTP/1.1 500 Internal Server Error\r\n\r\n"));
        assert!(!status_is_success(b"HTTP/1.1 404 Not Found\r\n\r\n"));
        assert!(!status_is_success(b""));
        assert!(!status_is_success(b"garbage"));
    }

    #[test]
    fn resolve_addr_uses_loopback() {
        assert_eq!(resolve_addr("0.0.0.0:8080", None), "127.0.0.1:8080");
        assert_eq!(resolve_addr("[::]:8080", None), "[::1]:8080");
        assert_eq!(resolve_addr("127.0.0.1:8787", None), "127.0.0.1:8787");
        assert_eq!(
            resolve_addr("0.0.0.0:8080", Some(" 10.0.0.1:9999 ")),
            "10.0.0.1:9999"
        );
        assert_eq!(resolve_addr("garbage", None), "127.0.0.1:8080");
        assert_eq!(resolve_addr(":9090", None), "127.0.0.1:9090");
        assert_eq!(resolve_addr("0.0.0.0:8080", Some("   ")), "127.0.0.1:8080");
    }

    #[cfg(unix)]
    #[test]
    fn probe_unix_socket_ok() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("bomcenter.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });
        assert!(probe_unix(
            sock.to_str().unwrap(),
            "/api/health",
            Duration::from_secs(3)
        ));
        assert!(!probe_unix(
            dir.path().join("missing.sock").to_str().unwrap(),
            "/api/health",
            Duration::from_millis(300)
        ));
    }
}
