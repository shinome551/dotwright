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
#[command(name = "paint-mcp", version)]
struct Cli {
    /// 操作対象のプロジェクトファイル(存在しない場合は 'new' ツールで作成する)
    #[arg(long, default_value = "./canvas.paint")]
    file: PathBuf,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let service = PaintServer::new(cli.file).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
