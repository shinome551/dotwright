use clap::Parser;
use paint_web::{api, state};

/// ペイントツール操作ログの可視化サーバ
#[derive(Parser)]
#[command(name = "paint-web", version)]
struct Args {
    /// .paint ファイルを探索するルートディレクトリ
    #[arg(long, default_value = ".")]
    root: std::path::PathBuf,
    /// 待ち受けポート
    #[arg(long, default_value_t = 8735)]
    port: u16,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let root = args
        .root
        .canonicalize()
        .unwrap_or_else(|e| panic!("cannot resolve root {}: {e}", args.root.display()));
    let app = api::router(state::AppState::shared(root.clone()));
    let addr = format!("127.0.0.1:{}", args.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));
    println!("paint-web: http://{addr}/  (root: {})", root.display());
    axum::serve(listener, app).await.expect("server error");
}
