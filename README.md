# paint-tool

AIエージェント向けのピクセルアート編集CLI。全コマンドが stdout に JSON を1オブジェクト返すため、
LLMエージェントがパース・自己検証しながらドット絵を作成できる。

## 特徴

- **JSON固定出力**: 成功・失敗ともに stdout へ JSON(`ok` / `error.code`)。exit 0 / 1
- **プロジェクトファイル方式**: 状態は単一の `.paint` ファイル(JSON、ピクセルはdeflate+base64)に保存
- **レイヤー・パレット・undo/redo・checkpoint** を完備
- **アニメーション**: フレームごとに独立したレイヤースタック。スプライトシートPNG・APNG出力
- **観察API**: `analyze`(bbox・透明率・色分布)/ `diff`(checkpoint比較・差分可視化PNG)/ `preview`(拡大PNG)
- **MCPサーバ**: `paint-mcp`(stdio)。CLIと同じコマンド体系をMCPツールとして公開し、preview/diffはbase64画像で返却
- **操作ログ**: 全操作(CLI / MCP / batch内)を `<project>.log.jsonl` へ自動記録。`log analyze` で高レベルAPI候補となる頻出操作列を集計

## インストール

```sh
git clone <this-repo>
cd paint-tool
cargo install --path crates/paint-cli
# または開発中はビルドのみ
cargo build --release   # → target/release/paint
```

## クイックスタート

```sh
# 32x32 のキャンバスを作成(既定ファイル ./canvas.paint)
paint new --width 32 --height 32

# パレット登録と描画
paint palette add --name skin --color "#f0c8a0"
paint draw rect --x 8 --y 8 --width 16 --height 16 --color skin --fill
paint draw line --x1 8 --y1 8 --x2 23 --y2 23 --color "#000000"
paint fill --x 0 --y 0 --color "#87ceeb"

# 変更前の状態を保存 → 編集 → 差分確認 → 気に入らなければ undo
paint checkpoint save --name before-shading
paint draw rect --x 8 --y 20 --width 16 --height 4 --color "#c89878" --fill
paint diff --from before-shading --output diff.png
paint undo

# 確認・出力
paint analyze
paint preview --output preview.png     # 長辺256px以上に自動拡大
paint export --output final.png --scale 8
```

すべてのコマンドは `--file <path>` で対象ファイルを指定できる(既定 `./canvas.paint`)。

## コマンド一覧

| グループ | コマンド |
|---|---|
| canvas | `new`, `info` |
| layer | `layer add / select / list / show / hide / describe / remove / merge` |
| draw | `draw pixel / line / rect`, `fill` |
| region | `region copy / move / mirror / recolor / rotate / scale / define / list / undefine` |
| 観察 | `get pixel`, `analyze`, `diff`, `export`, `preview` |
| palette | `palette add / remove / list / mode`, `quantize`(パレット最近傍減色) |
| frame | `frame add / select / list / remove / move / duration`, `sheet export`, `animate export`(APNG) |
| history | `undo`, `redo`, `checkpoint save / restore / list` |
| batch | `batch <script.json>`(一括実行・単一undoエントリ) |
| log | `log analyze`(操作ログの頻度・頻出シーケンス集計) |

詳細は [docs/agent-guide.md](docs/agent-guide.md)(エージェント向けコマンドリファレンス)と
[docs/design.md](docs/design.md)(設計書)を参照。

## MCPサーバ

`paint-mcp` は同じエンジンをMCP(Model Context Protocol)ツールとして公開するstdioサーバ。
対象ファイルは起動引数で固定し、状態はメモリ保持しつつ変更系操作ごとに保存する。

```sh
cargo build --release   # → target/release/paint-mcp
```

MCPクライアント設定例(Claude Code):

```sh
claude mcp add paint -- /path/to/paint-mcp --file /path/to/canvas.paint
```

- ツール名はCLIコマンドに対応(`draw_pixel`, `region_move`, `checkpoint_save`, `batch` など)
- `preview` / `diff` は PNG を base64 画像コンテンツで返す(ファイル出力不要)
- ファイルが無い場合は最初に `new` ツールでキャンバスを作成する

## 開発

```sh
cargo build
cargo test          # paint-core ユニットテスト + CLI/MCP統合テスト
cargo clippy --workspace --all-targets
```

ワークスペース構成:

- `crates/paint-core` — エンジン(データモデル・描画・履歴・分析・入出力)
- `crates/paint-ops` — CLI/MCP共有のコマンド実装層(引数定義・操作関数・JSON応答構築・batch)
- `crates/paint-cli` — clapベースCLI(バイナリ名 `paint`)
- `crates/paint-mcp` — MCPサーバ(rmcp / stdio、バイナリ名 `paint-mcp`)
