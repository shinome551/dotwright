# Dotwright

AIエージェント向けのピクセルアート編集CLI。全コマンドが stdout に JSON を1オブジェクト返すため、
LLMエージェントがパース・自己検証しながらドット絵を作成できる。

> **0.10.0 以前から更新する場合**: 名前を Dotwright に改め、バイナリ `paint` / `paint-mcp` / `paint-web` は
> `dotwright` / `dotwright-mcp` / `dotwright-web` になった。旧名のバイナリは同梱しないので、スクリプトと MCP 設定のパスを
> 書き換える。`.paint` ファイルと操作ログの形式、サブコマンド、MCP のツール名、環境変数 `PAINT_NO_LOG` は変わらない。

## 特徴

- **JSON固定出力**: 成功・失敗ともに stdout へ JSON(`ok` / `error.code`)。exit 0 / 1
- **プロジェクトファイル方式**: 状態は単一の `.paint` ファイル(JSON、ピクセルはdeflate+base64)に保存
- **レイヤー・パレット・undo/redo・checkpoint** を完備
- **アニメーション**: フレームごとに独立したレイヤースタック。スプライトシートPNG・APNG / GIF出力
- **観察API**: `analyze`(bbox・透明率・色分布・色面クラスタ・周波数帯域比・線の質)/ `diff`(checkpoint比較・レイヤー別内訳・差分可視化PNG)/ `preview`(拡大PNG。反転・グレースケール・ぼかし・縮小でも見られる)/ `guide`(参照画像の重ね合わせと差分測定)
- **MCPサーバ**: `dotwright-mcp`(stdio)。CLIと同じコマンド体系をMCPツールとして公開し、preview/diffはbase64画像で返却
- **操作ログ**: 全操作(CLI / MCP / batch内)を `<project>.log.jsonl` へ自動記録(session_id・リプレイ起点シード付き)。`log analyze` で高レベルAPI候補となる頻出操作列を集計。`--no-log` / `PAINT_NO_LOG=1` で無効化
- **出力の要約**: `--summary`(batch は効かなかった操作と警告だけ、info はパレット省略)、`analyze --fields`、`info --no-palette`
- **Web UI**: `dotwright-web` がログをリプレイして各ステップの中間画像・差分・統計をブラウザで可視化

## インストール

### ビルド済みバイナリ(Rust 環境不要)

[Releases](https://github.com/shinome551/dotwright/releases) から環境に合うアーカイブを取得して展開する。
`dotwright`(CLI)・`dotwright-mcp`(MCPサーバ)・`dotwright-web`(ログビューア)と、README・`docs/agent-guide.md` が入っている。

| 環境 | アーカイブ |
|---|---|
| Linux x86_64(静的リンク) | `dotwright-<版>-x86_64-unknown-linux-musl.tar.gz` |
| macOS Apple Silicon | `dotwright-<版>-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `dotwright-<版>-x86_64-apple-darwin.tar.gz` |
| Windows x86_64 | `dotwright-<版>-x86_64-pc-windows-msvc.zip` |

```sh
# 例: Linux x86_64 で最新リリースを取得する(gh が無ければ Releases ページから直接ダウンロード)
gh release download --repo shinome551/dotwright --pattern "*x86_64-unknown-linux-musl.tar.gz"
tar xzf dotwright-*-x86_64-unknown-linux-musl.tar.gz
./dotwright-*-x86_64-unknown-linux-musl/dotwright --help
```

`SHA256SUMS` で改ざんや破損を確認できる(`sha256sum -c SHA256SUMS --ignore-missing`)。
macOS で「開発元を確認できない」と表示された場合は `xattr -d com.apple.quarantine dotwright dotwright-mcp dotwright-web` で隔離属性を外す。

### ソースからビルド

```sh
git clone <this-repo>
cd dotwright
cargo install --path crates/paint-cli
# または開発中はビルドのみ
cargo build --release   # → target/release/dotwright
```

## クイックスタート

```sh
# 32x32 のキャンバスを作成(既定ファイル ./canvas.paint)
dotwright new --width 32 --height 32

# パレット登録と描画
dotwright palette add --name skin --color "#f0c8a0"
dotwright draw rect --x 8 --y 8 --width 16 --height 16 --color skin --fill
dotwright draw line --x1 8 --y1 8 --x2 23 --y2 23 --color "#000000"
dotwright fill --x 0 --y 0 --color "#87ceeb"

# 変更前の状態を保存 → 編集 → 差分確認 → 気に入らなければ undo
dotwright checkpoint save --name before-shading
dotwright draw rect --x 8 --y 20 --width 16 --height 4 --color "#c89878" --fill
dotwright diff --from before-shading --output diff.png
dotwright undo

# 確認・出力
dotwright analyze
dotwright preview --output preview.png     # 長辺256px以上に自動拡大
dotwright export --output final.png --scale 8
```

すべてのコマンドは `--file <path>` で対象ファイルを指定できる(既定 `./canvas.paint`)。

## コマンド一覧

| グループ | コマンド |
|---|---|
| canvas | `new`, `info` |
| layer | `layer add / share / unshare / select / list / show / hide / opacity / describe / remove / merge / depth-reset / depth-remove`(`--depth-buffer` で、描く順番によらず手前の画素が残るレイヤー。`--shared` で、背景やマスクなど全フレームで共有するレイヤー) |
| draw | `draw pixel / line / rect / ellipse / polygon / curve / text / gradient / grid / scatter`, `fill`, `outline`(`--mirror-x / --mirror-y` で対称描画、`--mask-layer` で既存の絵の内側だけに描画、`draw polygon --smooth` で滑らかな閉曲線) |
| region | `region copy / move / mirror / recolor / rotate / scale / warp / define / list / undefine` |
| 観察 | `get pixel`, `get grid`(文字グリッドで書き出し), `analyze`, `diff`, `export`, `compact`(履歴などを落とした配布用の `.paint`), `preview`, `montage`(複数素材の一覧画像) |
| define | `define / undefine / definitions / place`(操作列に名前とパラメータを付けて登録し、値を変えて配置する。計算式・条件・再帰) |
| perspective | `perspective set / info / clear / project / locate`(消失点の登録と、奥行きのある座標⇔画面座標の計算。描画は `draw polygon / line --space`) |
| guide | `guide set / adjust / info / clear / diff`(参照画像の埋め込み、形と色の差分測定。重ね合わせは `preview --guide`) |
| landmark | `landmark add / list / remove`, `measure`(絵と参照画像に置いた目印から比率のずれを測る。表示は `preview --landmarks`) |
| palette | `palette add / remove / list / mode / import / export`, `quantize`(パレット最近傍減色) |
| 部品 | `stamp`(他の .paint を貼る)、`import png`(PNG をレイヤーとして取り込む) |
| frame | `frame add / select / list / remove / move / duration / diff`(`diff` はコマ間とループ継ぎ目の差。重ね表示は `preview --onion`), `sheet export`(`--region` と `--frames` で動く部分だけをコマ順に拡大), `animate export`(APNG / GIF) |
| history | `undo`, `redo`, `checkpoint save / restore / list` |
| batch | `batch <script.json>`(一括実行・単一undoエントリ。`--create` で新規作成から) |
| log | `log analyze`(操作ログの頻度・頻出シーケンス集計)、`log seed`(リプレイ起点の追記) |

詳細は [docs/agent-guide.md](docs/agent-guide.md)(エージェント向けコマンドリファレンス)と
[docs/design.md](docs/design.md)(設計書)を参照。

## MCPサーバ

`dotwright-mcp` は同じエンジンをMCP(Model Context Protocol)ツールとして公開するstdioサーバ。
対象ファイルは起動引数で固定し、状態はメモリ保持しつつ変更系操作ごとに保存する。

```sh
cargo build --release   # → target/release/dotwright-mcp
```

MCPクライアント設定例(Claude Code):

```sh
claude mcp add dotwright -- /path/to/dotwright-mcp --file /path/to/canvas.paint
```

- ツール名はCLIコマンドに対応(`draw_pixel`, `region_move`, `checkpoint_save`, `batch` など)
- `preview` / `diff` / `guide_diff` は PNG を base64 画像コンテンツで返す(ファイル出力不要)
- ファイルが無い場合は最初に `new` ツールでキャンバスを作成する

## Web UI(操作ログビューア)

`dotwright-web` は操作ログを可視化するローカルWebサーバ。ログを `log.seed` / `new` を起点に
リプレイして各ステップ直後のキャンバスを再構成する(`.paint` の現在状態には触れない)。

```sh
cargo run -p paint-web -- --root . --port 8735
# → http://127.0.0.1:8735/
```

- **タイムライン**: 全操作をサムネイル付きで一覧。ステップ選択で拡大画像・引数・直前との差分を表示(←/→で移動)
- **統計**: コマンド頻度・エラー率・頻出操作シーケンス(`log analyze` 相当)
- **差分**: 任意の2ステップ間の diff 画像(追加=緑 / 削除=赤 / 変色=黄)と統計。`from=-1` で初期状態と比較
- `--root` 以下の複数 `.paint` を横断して閲覧できる
- ログ導入以前から存在するプロジェクトは、次の変更操作時に現在状態がシードとして自動記録される
  (または `dotwright log seed` で手動追記)。シード以前のステップは画像なしで一覧のみ表示

## 開発

```sh
cargo build
cargo test          # paint-core ユニットテスト + CLI/MCP統合テスト
cargo clippy --workspace --all-targets
```

リリース: ワークスペースの `version`(`Cargo.toml`)と同じ `v<版>` のタグを push すると、`.github/workflows/release.yml` が
4 プラットフォーム分をビルド・スモークテスト(`scripts/release-smoke.sh`)し、Release を作ってアーカイブと `SHA256SUMS` を添付する。

ワークスペース構成:

- `crates/paint-core` — エンジン(データモデル・描画・履歴・分析・入出力)
- `crates/paint-ops` — CLI/MCP共有のコマンド実装層(引数定義・操作関数・JSON応答構築・batch)
- `crates/paint-cli` — clapベースCLI(バイナリ名 `dotwright`)
- `crates/paint-mcp` — MCPサーバ(rmcp / stdio、バイナリ名 `dotwright-mcp`)
- `crates/paint-web` — 操作ログ可視化Webサーバ(axum、バイナリ名 `dotwright-web`)
