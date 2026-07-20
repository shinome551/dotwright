//! paint-web: 操作ログ(JSONL)可視化のローカルWebサーバ。
//! ルート以下の .paint プロジェクトを列挙し、ログのリプレイで各ステップの
//! 中間画像・差分・統計を配信する。事後解析専用(ライブ更新なし)。

pub mod api;
pub mod assets;
pub mod projects;
pub mod replay;
pub mod state;
