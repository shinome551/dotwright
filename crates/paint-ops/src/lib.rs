//! CLIとMCPが共有するコマンド実装層。
//!
//! 引数定義(clap + serde + schemars)と操作関数・JSON応答構築を単一定義に集約する。
//! フロントエンド(paint-cli / paint-mcp)が担うのはロード/保存・履歴に乗せるかの選択・
//! 出力形式(stdout JSON / MCPツール応答)・操作ログの記録タイミングだけ。

pub mod args;
pub mod batch;
pub mod compact;
pub mod definition;
pub mod depth;
pub mod draw;
pub mod frame;
pub mod guide;
pub mod history;
pub mod landmark;
pub mod layer;
pub mod mirror;
pub mod observe;
pub mod palette;
pub mod perspective;
pub mod pixelmap;
pub mod project;
pub mod region;
pub mod scatter;
pub mod share;
pub mod summary;

mod util;
