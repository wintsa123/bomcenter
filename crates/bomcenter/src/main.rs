use bomcenter::build_app;
use bomcenter::config::Config;
use bomcenter::db;
use bomcenter::error::AppError;
use bomcenter::state::AppState;
use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    // 容器 HEALTHCHECK 入口：`/app/bomcenter --healthcheck`。
    // 运行镜像是 distroless（没有 curl / sh），由二进制自己探测 /api/health，
    // 健康退出 0、不健康退出 1；必须在初始化日志与数据库之前处理。
    if std::env::args().skip(1).any(|arg| arg == "--healthcheck") {
        std::process::exit(bomcenter::healthcheck::run());
    }

    let cfg = Config::from_env();
    let filter = std::env::var("BOM_LOG").unwrap_or_else(|_| "info,bomcenter=info,tower_http=info".to_string());
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .or_else(|_| tracing_subscriber::EnvFilter::try_new(&filter))
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    if let Err(err) = run(cfg).await {
        eprintln!("bomcenter 启动失败: {}", err.message);
        tracing::error!("bomcenter 启动失败: status={} code={} message={}", err.status, err.code, err.message);
        std::process::exit(1);
    }
}

async fn run(cfg: Config) -> Result<(), AppError> {
    std::fs::create_dir_all(&cfg.data_dir)
        .map_err(|e| AppError::internal("create data_dir", e))?;
    let staging = cfg.data_dir.join("staging");
    std::fs::create_dir_all(&staging).map_err(|e| AppError::internal("create staging", e))?;

    let pool = db::init_pool().await?;
    if std::env::args().any(|arg| arg == "--repair-pcb-previews") {
        println!("补齐 PCB 预览 {} 张", bomcenter::repo::assets::repair_pcb_previews(&pool).await?);
        return Ok(());
    }
    if std::env::args().any(|arg| arg == "--migrate-only") {
        return Ok(());
    }
    let state = AppState::new(cfg.clone(), pool);
    let app = build_app(state);

    if let Some(socket_path) = cfg.socket.clone() {
        if let Some(parent) = std::path::Path::new(&socket_path).parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::internal("create socket dir", e))?;
        }
        let _ = std::fs::remove_file(&socket_path);
        let listener = tokio::net::UnixListener::bind(&socket_path)
            .map_err(|e| AppError::internal("bind unix socket", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o660));
        }
        tracing::info!("bomcenter {} listening on unix:{}", cfg.version, socket_path);
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .map_err(|e| AppError::internal("serve unix", e))?;
    } else {
        let addr: SocketAddr = cfg
            .bind
            .parse()
            .map_err(|e| AppError::internal("parse BOM_BIND", e))?;
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| AppError::internal("bind tcp", e))?;
        tracing::info!("bomcenter {} listening on http://{}", cfg.version, addr);
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .map_err(|e| AppError::internal("serve tcp", e))?;
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
