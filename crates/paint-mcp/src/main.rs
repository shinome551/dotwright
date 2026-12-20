//! paint-mcp: AIエージェント向けペイントツールのMCPサーバ(stdioトランスポート)。
//!
//! 起動引数 `--file` で操作対象の .paint ファイルを固定する(design.md §6.4)。

mod args;
mod server;

use std::path::PathBuf;

use clap::Parser;
use rmcp::transport::stdio;
use rmcp::ServiceExt;

use server::PaintServer;

#[derive(Parser)]
#[command(name = "dotwright-mcp", version)]
struct Cli {
    /// 操作対象のプロジェクトファイル(存在しない場合は 'new' ツールで作成する)
    #[arg(long, default_value = "./canvas.paint")]
    file: PathBuf,
    /// 操作ログ(<file>.log.jsonl)へ記録しない。環境変数 PAINT_NO_LOG=1 でも同じ
    #[arg(long)]
    no_log: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    if cli.no_log {
        paint_core::oplog::disable();
    }
    let service = PaintServer::new(cli.file).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
