# Dotwright 詳細設計書

`docs/spec.md` を基に、以下の設計判断を確定した上で詳細化したもの。
`docs/adviser/extend.md`(追加機能仕様)の内容は §8 の方針で取り込み済み。

| 論点 | 決定 |
|---|---|
| インターフェース | CLI先行で実装し、MCPサーバは後続フェーズで同一コア上に構築 |
| 状態管理 | プロジェクトファイル方式(各コマンドが読み込み→操作→保存)。MCP時はメモリ保持+都度保存 |
| 色モデル | ピクセルはRGBA8888直接保持。パレットは命名・制約チェック用の補助機能 |
| 履歴 | undo/redoは差分方式(ピクセル疎差分+全置換フォールバック)、checkpointは完全スナップショット。プロジェクトファイル内に上限付きで永続化 |
| ファイル形式 | JSON単一ファイル(ピクセルはdeflate圧縮+base64) |
| CLI出力 | 全コマンドstdoutへJSON固定 |

---

## 1. アーキテクチャ

### 1.1 クレート構成

Cargoワークスペースとして構成し、エンジンとCLIを分離する。CLIとMCPサーバは共有コマンド実装層 `paint-ops`(引数定義・操作関数・応答構築)を経由して `paint-core` を利用し、フロントエンド側にはロード/保存・履歴に乗せるかの選択・出力形式だけが残る。

```
dotwright/
├ Cargo.toml            # workspace定義
├ crates/
│ ├ paint-core/         # エンジン(状態・描画・履歴・入出力)
│ │ └ src/
│ │   ├ lib.rs
│ │   ├ canvas.rs       # Canvas, Layer
│ │   ├ color.rs        # Color, パース処理
│ │   ├ palette.rs
│ │   ├ draw.rs         # 描画アルゴリズム
│ │   ├ region.rs       # 領域操作
│ │   ├ analyze.rs      # 状態分析(bbox, 色分布)
│ │   ├ diff.rs         # スナップショット間差分
│ │   ├ history.rs      # 差分履歴(undo/redo)+checkpointスナップショット
│ │   │                 #   └ history/ に差分計算(delta)と適用(apply)を分割
│ │   ├ render.rs       # 合成・拡大・PNG出力
│ │   │                 #   └ render/ に全フレームの出力(animation)を分割
│ │   └ project.rs      # .paintファイルI/O
│ │                     #   └ project/ に整合検査(validate)・旧版移行(migrate)・圧縮(pixel_codec)を分割
│ ├ paint-ops/          # CLI/MCP共有のコマンド実装層
│ │ └ src/
│ │   ├ args.rs         # 引数定義(clap + serde + schemars を単一定義で共有)
│ │   ├ draw.rs ほか    # ドメイン別の操作関数+JSON応答構築
│ │   └ batch.rs        # 操作列の一括実行(操作ログ記録込み)
│ ├ paint-cli/          # clapベースCLI
│ │ └ src/
│ │   ├ main.rs
│ │   ├ cli.rs          # サブコマンド構造とCLI固有引数
│ │   ├ commands/       # ディスパッチ(ロード/保存・履歴・操作ログ)
│ │   └ output.rs       # JSON出力整形
│ └ paint-mcp/          # MCPサーバ(rmcp / stdioトランスポート)
│   └ src/
│     ├ main.rs         # --file 引数で対象プロジェクトを固定
│     ├ args.rs         # MCP固有パラメータ(base64画像返却系)のみ
│     └ server.rs       # ツール公開(メモリ保持+操作ごと保存)
└ docs/
```

### 1.2 主要依存クレート

| クレート | 用途 |
|---|---|
| clap (derive) | CLI引数解析 |
| serde / serde_json | プロジェクトファイル・JSON出力 |
| flate2 | ピクセルバッファのdeflate圧縮 |
| base64 | 圧縮バッファのテキスト化 |
| png | PNG書き出し |
| thiserror | エラー型定義 |
| rmcp / tokio / schemars (paint-mcp) | MCP公式SDK・非同期ランタイム・ツールスキーマ生成 |
| assert_cmd / tempfile (dev) | CLI統合テスト |

### 1.3 コマンド実行フロー

```
CLI引数解析
  → プロジェクトファイル読み込み(project.rs)
  → 変更系のみ: 操作前スナップショットを退避
  → 操作実行(paint-core)
  → 変更系のみ: 操作前後の差分(HistoryEntry)をundoスタックへpush
  → プロジェクトファイル保存(アトミック書き込み: temp + rename)
  → 結果JSONをstdoutへ出力
```

書き込みは一時ファイルに保存してからrenameし、中断時の破損を防ぐ。

---

## 2. データモデル

### 2.1 座標系・色

* 原点は左上、xは右方向、yは下方向。範囲は `0 <= x < width`。
* 色は `Color { r: u8, g: u8, b: u8, a: u8 }`。
* CLIでの色指定は次のいずれか:
  * `#RRGGBB` / `#RRGGBBAA`(`#`省略可)
  * パレット色名(例: `black`)。パレット未登録名はエラー。
* 描画の既定モードは**置換**(アルファ合成しない)。ピクセルアート用途では透明ピクセルの上書き・消去が基本操作のため。`--blend` 指定時のみalpha over合成。
* 消去は `a=0` の透明色を描画することで表現する(`--color transparent` を予約語とする)。

### 2.2 構造体

```rust
struct Project {
    width: u32,
    height: u32,
    frames: Vec<Frame>,        // アニメーションフレーム列(1枚以上)
    active_frame: FrameId,     // id参照(並べ替えに追従)
    palette: Vec<PaletteEntry>,
    history: History,
    metadata: Metadata,
}

// 各フレームが独立したレイヤースタックを持つ。パレット・named region・履歴は
// プロジェクト全体で共有。描画・観察は常にアクティブフレームが対象で、
// Project は Deref/DerefMut でアクティブフレームへ委譲する
// (project.layers / project.active_layer で従来どおりアクセスできる)。
struct Frame {
    id: FrameId,               // 連番u32
    duration_ms: u32,          // アニメーション表示時間(既定100、1〜65535)
    active_layer: LayerId,
    layers: Vec<Layer>,        // index 0 が最下層
}

struct Layer {
    id: LayerId,               // 連番u32。名前変更に影響されない参照用
    name: String,              // 一意。CLIからは名前で指定
    visible: bool,
    opacity: u8,               // 0-255。MVPでは合成時に乗算のみ
    semantic_tag: Option<String>,   // VLM向け意味タグ(例: "character_head")
    description: Option<String>,    // VLM向け自由記述
    shared: bool,              // 全フレームで共有するか。共有のときだけ保存する
    pixels: Vec<Color>,        // width * height 固定長
    depth: Option<DepthBuffer>, // 深度付きレイヤーのみ(f32、大きいほど手前、未描画は -∞)。無ければ保存しない
}

struct PaletteEntry {
    name: String,
    color: Color,
}

struct History {
    undo: Vec<HistoryEntry>,   // 上限 history_limit(既定50)
    redo: Vec<HistoryEntry>,
    checkpoints: BTreeMap<String, Snapshot>,
    history_limit: usize,
}

// checkpoint専用の完全スナップショット(名前でランダムアクセスされるため差分化しない)
struct Snapshot {
    frames: Vec<Frame>,
    active_frame: FrameId,
    palette: Vec<PaletteEntry>,
}

// 1操作分の可逆差分。undoはbefore側、redoはafter側を適用する
struct HistoryEntry {
    frames: FramesDelta,
    active_frame: Option<FieldChange<FrameId>>,
    palette: Option<FieldChange<Vec<PaletteEntry>>>,
}

// フレーム列の差分。レイヤーと同じ構造で、Modified の中に LayersDelta が入れ子になる
enum FramesDelta {
    Patch { changes: Vec<FrameChange> },            // 通常経路
    Replace { before: Vec<Frame>, after: Vec<Frame> }, // 並べ替え(frame move)時のフォールバック
}

enum FrameChange {
    Added { index: usize, frame: Frame },
    Removed { index: usize, frame: Frame },
    Modified {
        id: FrameId,
        duration_ms: Option<FieldChange<u32>>,
        active_layer: Option<FieldChange<LayerId>>,
        layers: Option<LayersDelta>,
    },
}

enum LayersDelta {
    Patch { changes: Vec<LayerChange> },            // 通常経路
    Replace { before: Vec<Layer>, after: Vec<Layer> }, // 並べ替え検出時のフォールバック
}

enum LayerChange {
    Added { index: usize, layer: Layer },    // undo: idで削除 / redo: indexへ挿入
    Removed { index: usize, layer: Layer },  // undo: indexへ挿入 / redo: idで削除
    Modified {
        id: LayerId,
        attrs: Option<FieldChange<LayerAttrs>>,  // name/visible/opacity/タグ類
        pixels: Option<PixelDelta>,
        depth: Option<DepthDelta>,           // 値の変更は PixelDelta と同じ形式、着脱は両側を丸ごと持つ
    },
}

enum PixelDelta {
    Sparse { edits: Vec<PixelEdit> },  // (index, before, after)。deflate+base64でバイナリ保持
    Dense { before: Vec<Color>, after: Vec<Color> },  // 変更率が2/3超のときの全置換
}
```

`semantic_tag` / `description` はエージェント(または人間)が明示的に登録するもので、自動認識は行わない。`layer list` / `info` / `analyze` の出力に含め、VLMが「頭部レイヤーだけ修正する」といった判断に使えるようにする。

**共有レイヤー**(`shared: true`)は、全フレームに同じ id・同じ内容で存在する。重なりの位置だけはフレームごとに決まる。合成・マスク・シート出力などの読み出す側が通常のレイヤーと区別せずに済むよう、メモリ上では各フレームが実体を持ち、アクティブフレームでの変更を、フレームの切替前と履歴への記録・保存の前にほかのフレームへ写す。

### 2.3 履歴のセマンティクス

* 変更系コマンドの完了時に、操作前スナップショットとの差分(`HistoryEntry`)を `undo` へpush、`redo` をクリア。変更が空でも1ステップとして数える。
* `undo` 実行: `undo` からpopした差分のbefore側を適用し、同じ差分を `redo` へpush。`redo` は逆方向(after側を適用)。
* 差分の適用は退避付きで行い、破損した履歴でも中途半端な状態を残さずエラーを返す(適用後に「レイヤー非空・active_layer存在」の不変条件を検証)。
* `checkpoint save --name` は名前付き完全スナップショットを別枠で保持(履歴上限の対象外)。履歴の切り詰めと独立に復元できる必要があるため差分化しない。`checkpoint restore` も変更系操作として通常のundo履歴に乗る(restore自体をundoできる)。
* 共有レイヤーの変更は1フレーム分の差分だけを記録し、適用後にほかのフレームへ写す。
* 上限超過時は最古のundo差分を破棄。
* キャンバスサイズは上限 4096x4096 とする。undo 履歴は差分なので小さな編集では大判でも膨らまないが、checkpoint は完全スナップショットなので 1 個あたり「幅×高さ×4B×レイヤー数×フレーム数」(圧縮前)を消費する。

### 2.4 プロジェクトファイル形式(.paint / format_version 3)

```json
{
  "format_version": 3,
  "width": 32,
  "height": 32,
  "active_frame": 0,
  "frames": [
    {
      "id": 0,
      "duration_ms": 100,
      "active_layer": 1,
      "layers": [
        {
          "id": 0,
          "name": "background",
          "visible": true,
          "opacity": 255,
          "semantic_tag": null,
          "description": null,
          "pixels": "<base64(deflate(RGBA連続バイト列))>"
        }
      ]
    }
  ],
  "palette": [
    { "name": "black", "color": "#000000ff" }
  ],
  "history": {
    "limit": 50,
    "undo": [
      {
        "frames": {
          "patch": {
            "changes": [
              { "modified": { "id": 0, "layers": { "patch": { "changes": [
                { "modified": { "id": 0, "pixels": { "sparse": { "edits": "<base64(deflate(12Bレコード列))>" } } } }
              ] } } } }
            ]
          }
        },
        "active_frame": { "before": 0, "after": 1 }
      }
    ],
    "redo": [],
    "checkpoints": { "before-shading": "<Snapshot>" }
  },
  "metadata": {
    "created_at": "2026-07-12T00:00:00Z",
    "updated_at": "2026-07-12T00:00:00Z",
    "app_version": "0.1.0"
  }
}
```

* `format_version` が未知の場合は読み込みを拒否し、明確なエラーを返す。
* version 1 / 2(単一レイヤースタック)は読み込み時に undo/redo を破棄し、レイヤースタックを1フレーム(id 0, duration 100ms)へ包んで移行する。checkpoint(v1/v2とも `{layers, active_layer, palette}` 形式)は同じ変換で引き継ぎ、保存時に version 3 として書き出す。
* 後方互換の範囲(省略可能フィールド追加。例: `palette_mode`)はversionを上げずserdeのdefaultで吸収し、非互換変更時のみversionを上げる。
* 共有レイヤーは、`frames`(checkpoint 内も同じ)の最初のフレームにだけ画素と属性を書き、ほかのフレームには `id` と `shared: true` だけが意味を持つ、画素の無い項目を位置の目印として置く。読み込み時に実体で埋め、全フレームで一致しなければ拒否する。共有レイヤーを知らない旧版は、画素数の不一致として読み込みを拒否する(共有レイヤーを使わないファイルの形式は変わらない)。
* ピクセル列は行優先(y=0の行から順にx昇順)。疎差分のレコードは1件12バイト(LE index 4B + before RGBA 4B + after RGBA 4B)。

---

## 3. CLI設計

### 3.1 共通仕様

* バイナリ名: `dotwright`
* グローバルオプション: `--file <path>`(既定 `./canvas.paint`)
* 全コマンドはstdoutにJSONを1オブジェクト出力。成功時exit 0、失敗時exit 1。

成功:

```json
{ "ok": true, "command": "draw.rect", "data": { ... } }
```

失敗(stderrではなくstdoutに出す。エージェントのパース経路を一本化するため):

```json
{ "ok": false, "error": { "code": "OUT_OF_BOUNDS", "message": "x=40 exceeds canvas width 32" } }
```

エラーコード(初期セット): `FILE_NOT_FOUND` / `INVALID_FORMAT` / `OUT_OF_BOUNDS` / `UNKNOWN_LAYER` / `UNKNOWN_COLOR` / `NOTHING_TO_UNDO` / `NOTHING_TO_REDO` / `UNKNOWN_CHECKPOINT` / `DUPLICATE_NAME` / `INVALID_ARGUMENT`

### 3.2 コマンド一覧(MVP)

#### canvas

| コマンド | 引数 | 動作 |
|---|---|---|
| `dotwright new` | `--width --height [--background <color>]` | プロジェクトファイル新規作成。`background` レイヤー1枚を持つ。既存ファイルがある場合はエラー(`--force`で上書き) |
| `dotwright info` | – | サイズ・レイヤー一覧(メタデータ含む)・パレット・履歴数などをJSONで返す(spec §9.2の観察機能) |

#### layer

| コマンド | 引数 | 動作 |
|---|---|---|
| `dotwright layer depth-reset` | `--name [--region <r>]` | 深度を未描画に戻す(色は残す) |
| `dotwright layer depth-remove` | `--name` | 深度を捨てて通常のレイヤーにする |
| `dotwright layer add` | `--name [--index <n>] [--depth-buffer] [--shared]` | 透明レイヤー追加(既定は最上層)。追加後アクティブ化。`--shared` は全フレームで共有するレイヤーを全フレームに追加する |
| `dotwright layer share / unshare` | `--name` | アクティブフレームのレイヤーを全フレームの共有にする / 共有をやめ、今の絵を各フレームに残す |
| `dotwright layer select` | `--name` | アクティブレイヤー切替 |
| `dotwright layer list` | – | 一覧(id/name/visible/opacity/active/semantic_tag/description、該当するときだけ depth_buffer/shared) |
| `dotwright layer show / hide` | `--name` | 表示切替 |
| `dotwright layer describe` | `--name [--tag <tag>] [--description <text>]` | 意味タグ・説明の登録/更新(空文字指定でクリア) |
| `dotwright layer remove` | `--name` | 削除。最後の1枚は削除不可 |
| `dotwright layer merge` | `--name <上> --into <下>` | 上を下へalpha over合成し、上を削除 |

#### draw(対象は常にアクティブレイヤー)

| コマンド | 引数 |
|---|---|
| `dotwright draw pixel` | `--x --y --color` |
| `dotwright draw line` | `--x1 --y1 --x2 --y2 --color`(Bresenham)。`--space` で登録したパースの空間の点も可 |
| `dotwright draw scatter` | `--stamp --legend --count/--density/--grid [--region --mask-layer --spacing --origin --row-shift --flip-x --flip-y --rotate --seed]`(シード固定の散布。`--grid` は格子配置で、型の選択は升目の番号とシードだけで決まる。乱数は SplitMix64 で固定し、生成法や引く順番を変えるとログのリプレイ結果が変わるため変更しない) |
| `dotwright draw polygon` | `--points --color [--fill --stroke --rule --smooth]`(`--smooth` は頂点を通る閉曲線。向心 Catmull-Rom で、連続する同じ頂点は角) |
| 共通 | `outline` 以外の描画と `fill` は `--mask-layer <name>` で、そのレイヤーの不透明部分だけに描く(判定は描画前の状態) |
| `dotwright draw rect` | `--x --y --width --height --color [--fill]`(既定は枠線のみ) |
| `dotwright fill` | `--x --y --color`(4方向flood fill。開始点と同色の連結領域を置換) |

#### region(対象はアクティブレイヤー)

| コマンド | 引数 | 動作 |
|---|---|---|
| `dotwright region copy` | `--x --y --width --height --to-x --to-y` | 矩形を同一レイヤー内で複製(重なりは事前バッファ経由で安全に処理) |
| `dotwright region move` | `--x --y --width --height --to-x --to-y` | 矩形を移動。移動元は透明化、移動先は上書き |
| `dotwright region mirror` | `--axis h\|v [--x --y --width --height]` | 領域省略時はレイヤー全体を反転 |
| `dotwright region recolor` | `--from-color --to-color [--x --y --width --height]` | 領域内(省略時はレイヤー全体)で `from-color` に完全一致するピクセルを `to-color` へ置換 |
| `dotwright region scale` | `--x --y --width --height --to-x --to-y --to-width --to-height` | 矩形をnearest neighborで任意サイズに拡縮し `(to-x, to-y)` 起点に配置。移動元は保持(copy型)。宛先矩形が収まらない場合は `OUT_OF_BOUNDS` |

境界ポリシー: region系コマンドは移動元・移動先とも矩形全体がキャンバス内に収まらない場合 `OUT_OF_BOUNDS` エラー(部分クリップしない。エージェントに座標間違いを明示するため)。

#### 観察・取得

| コマンド | 引数 | 動作 |
|---|---|---|
| `dotwright get pixel` | `--x --y [--layer <name>]` | 指定位置の色を返す。layer省略時は合成結果 |
| `dotwright analyze` | `[--layer <name>] [--top-colors <n>]` | 構造化状態分析(§3.4)。layer省略時は可視レイヤー合成結果を対象 |
| `dotwright diff` | `--from <checkpoint> [--to <checkpoint>] [--region <r>] [--output <path>] [--scale <n>]` | チェックポイントと現在(または別のチェックポイント)の合成結果を比較(§3.5) |
| `dotwright perspective set / info / clear` | `--horizon --vp --origin [--vp2] [--distance]` | 一点・二点透視の登録。`Project.perspective` に持つ履歴外メタデータ。`draw line / polygon --space` の結果を決めるので、式を変えるとログのリプレイ結果が変わる。操作ログの seed に含め、リプレイでも適用する |
| `dotwright perspective project / locate` | `--points [--x \| --y \| --z]` | 空間の座標⇔画面の座標。式は `paint-core/src/perspective.rs` の冒頭に記載。batch では使えない(結果を後続の操作へ渡せないため) |
| `dotwright define / undefine / definitions` | `--input <json>` / `--name` / `[--name]` | 操作列の定義(名前・大きさ・パラメータ・操作列)。`Project.definitions` に持つ履歴外メタデータ。操作ログには読み込んだ内容を記録し、リプレイでも適用する |
| `dotwright place` | `--name --x --y [--params <json>] [--flip-x] [--flip-y] [--blend]` | 定義を透明な別キャンバスに描いてからアクティブレイヤーへ貼る。参照は残さない。式の文法は `paint-core/src/definition.rs` の冒頭に記載し、変えるとリプレイ結果が変わる |
| `dotwright guide set / adjust / info / clear` | `--input <png> [--x --y --scale --opacity --background]` | 参照ガイド画像の埋め込みと配置。`Project.guide` に持つ履歴外メタデータ(checkpoint・export・操作ログの seed には含めない) |
| `dotwright landmark add / list / remove` | `--name <n> --x <x> --y <y> [--on canvas\|guide] [--source-coords]` | ランドマークの登録。絵の側は `Project.landmarks`(キャンバス座標)、見本側は `Guide.landmarks`(元画像の画素座標。配置に追随)に持つ履歴外メタデータ |
| `dotwright measure` | `--pair <組> --ratio <式>`(複数可) | ランドマーク間の距離と比率、絵と見本のずれ |
| `dotwright frame diff` | `[--region <r>] [--layer \| --exclude-layer] [--no-loop]` | 隣り合うフレームとループ継ぎ目の差(変化画素数・割合・平均色差・bbox)と最大の箇所 |
| `dotwright guide diff` | `[--mode silhouette\|heatmap] [--region <r>] [--layer \| --exclude-layer] [--output <path>] [--scale <n>]` | ガイドと絵の形の重なり・色の差を測る |
| `dotwright export` | `--output <path> [--scale <n>]` | 全可視レイヤーを合成しPNG出力(既定scale=1) |
| `dotwright compact` | `--output <path> [--drop <項目,…>] [--flatten] [--force]` | 履歴・checkpoint・ガイドを落とした `.paint` を別ファイルへ書き出す(形式は同じ。元ファイルは変更しない)。`--drop` は `palette` / `regions` / `definitions` / `landmarks` / `perspective` / `hidden-layers` / `depth`、`--flatten` はフレームごとに1枚へ統合 |
| `dotwright preview` | `--output <path> [--scale <n>] [--region <r>] [--layer \| --exclude-layer] [--guide] [--onion [<n>]] [--flip [h\|v]] [--grayscale] [--blur <sigma>] [--downscale <n>]` | nearest neighbor拡大PNG。既定scaleは「長辺が256px以上になる最小の整数倍率」 |

#### palette

| コマンド | 引数 |
|---|---|
| `dotwright palette add` | `--name --color` |
| `dotwright palette remove` | `--name` |
| `dotwright palette list` | – |
| `dotwright quantize` | `[--region <name>] [--x --y --width --height]` | 領域内(省略時はアクティブレイヤー全体)の不透明ピクセルをパレット最近傍色(RGBユークリッド距離、同距離は登録順先勝ち)へ置換する減色。完全透明(a=0)は保持。パレットが空なら `INVALID_ARGUMENT` |

#### frame / sheet / animate

| コマンド | 引数 | 動作 |
|---|---|---|
| `dotwright frame add` | `[--index <n>] [--copy-from <n>] [--duration-ms <ms>]` | フレーム追加(既定は末尾)+アクティブ化。既定はアクティブフレームのレイヤー構造(名前・表示状態・メタデータ)を引き継ぎ全面透明。`--copy-from` でピクセル込み複製。duration は複製元を引き継ぐ |
| `dotwright frame select` | `--index <n>` | アクティブフレーム切替。以後の描画・観察はこのフレームが対象 |
| `dotwright frame list` | – | index / duration_ms / active / layer_count の一覧 |
| `dotwright frame remove` | `--index <n>` | 削除。最後の1枚は削除不可。アクティブを消したら直前へ切替 |
| `dotwright frame move` | `--index <n> --to <n>` | 並べ替え(履歴上は FramesDelta::Replace) |
| `dotwright frame duration` | `--ms <n> [--index <n>]` | 表示時間変更(1〜65535ms。APNGのfcTL delayがu16分数のため) |
| `dotwright sheet export` | `--output <path> [--columns <n>] [--scale <n>] [--region <名前\|x,y,w,h>] [--frames <0-11,20,0-47:4>]` | 各フレームの合成結果を行優先で並べたスプライトシートPNG。既定は全フレームの全画面を横一列。`--region` は各フレームの切り抜き、`--frames` は並べるフレームと順番。`columns` はフレーム数へ切り詰め、端数セルは透明 |
| `dotwright animate export` | `--output <path> [--scale <n>] [--loops <n>]` | APNG出力。フレームごとの duration_ms を反映。`loops` 省略時は0=無限ループ |

フレーム操作は通常のundo履歴に乗る。checkpoint は全フレームを保存・復元し、diff は「双方のアクティブフレーム」の合成結果を比較する。

#### history

| コマンド | 引数 |
|---|---|
| `dotwright undo` / `dotwright redo` | `[--steps <n>]`(既定1) |
| `dotwright checkpoint save` | `--name` |
| `dotwright checkpoint restore` | `--name` |
| `dotwright checkpoint list` | – |

### 3.3 変更系コマンドの応答データ

エージェントが操作結果を即確認できるよう、変更系コマンドの `data` に以下を含める:

```json
{
  "changed_pixels": 25,
  "layer": "character",
  "undo_depth": 12
}
```

### 3.4 analyze出力仕様

VLMが画像だけでは取得しにくい情報を構造化して返す。

```json
{
  "ok": true,
  "command": "analyze",
  "data": {
    "canvas": { "width": 32, "height": 32 },
    "target": "composite",
    "active_layer": "character",
    "layers": [
      { "name": "character", "visible": true, "semantic_tag": "character_body", "description": null }
    ],
    "non_transparent_bbox": { "x": 5, "y": 3, "width": 22, "height": 26 },
    "transparent_ratio": 0.43,
    "color_count": 12,
    "color_distribution": [
      { "color": "#00ff00ff", "count": 120, "palette_name": "green", "palette_index": 0 }
    ],
    "other_colors_count": 3,
    "edges": { "outline_pixels": 48, "color_boundary_pixels": 30 },
    "symmetry": {
      "left_right": { "color": 0.92, "silhouette": 1.0 },
      "top_bottom": { "color": 0.31, "silhouette": 0.45 }
    },
    "dominant_region_count": 9,
    "dominant_regions": [
      { "color": "#00ff00ff", "palette_name": "green", "palette_index": 0, "pixel_count": 80,
        "bbox": { "x": 8, "y": 4, "width": 12, "height": 10 } }
    ]
  }
}
```

* `--layer` 指定時は単一レイヤー、省略時は可視レイヤーの合成結果を対象とする(`target` に反映)。
* 全ピクセル透明の場合 `non_transparent_bbox` は `null`。
* `color_distribution` は透明(a=0)を除き出現数降順で上位N件(`--top-colors`、既定16)。溢れた色数は `other_colors_count` に集約。RGBA自由描画では色種が発散しうるため上限を設ける。
* パレット登録色と一致する場合は `palette_name` と `palette_index`(パレット登録順の位置)を付す(`dominant_regions`・`get pixel` も同様。未登録色は `null`)。
* `edges`: `outline_pixels` = 透明または分析範囲外に4近傍で接する不透明ピクセル数(シルエット輪郭)、`color_boundary_pixels` = 異なる色の不透明ピクセルに接する不透明ピクセル数(色境界)。両方に該当するピクセルは両方に数える。
* `symmetry`: 不透明領域bboxの中心軸基準の対称性スコア(0〜1)。`color` は完全色一致率(透明同士は一致扱い)、`silhouette` は不透明/透明パターンの一致率。全透明時は `null`。
* `dominant_regions`: 同色4連結成分をピクセル数降順で上位5件(同数時は走査順で決定的)。総数は `dominant_region_count`。bboxはキャンバス絶対座標。
* `clusters`: 同色4連結成分の大きさの分布(区間は 1 / 2-4 / 5-16 / 17-64 / 65-256 / 257-)と中央値(偶数個なら小さい方)。`isolated_pixels` は8近傍に同色がない不透明ピクセル数(1px幅の斜め線をノイズと数えないため、4近傍ではなく8近傍で判定)。
* `frequency_bands`(`--bands` 指定時のみ。全透明なら `null`): 明るさの変化の細かさ。値を比較できるよう定義を次に固定する。
  * 入力はキャンバス等倍の BT.601 輝度(0〜255、丸めない)。参照ガイド(`--guide`)はキャンバスへ写した画素(縮小は覆う面積の alpha 加重平均、拡大は最近傍)を同じ式に通す。埋め込み時に `reduction` で整数分の1へ平均縮小された画像も、この写像の入力になる。
  * σ=1, 2, 4 画素のガウスぼかし G1, G2, G4 を元画像から作り(半径 3σ で打ち切り)、`ultra_high` = 元−G1、`high` = G1−G2、`mid` = G2−G4、`low` = G4−平均(G4)。ガウス応答が半分になる周期 5.34σ を境界とみなし、約 5.3 / 10.7 / 21.3 画素周期で分かれる(なだらかに重なる)。
  * ぼかし・平均は alpha を重みとする正規化畳み込み。透明画素と分析範囲外は計算に入らないので、シルエットの段差は混ざらず、窓関数も使わない(FFT を使わないのはこのため。外部の FFT による帯域比とは値が一致しない)。
  * `rms` は各帯域の alpha 加重二乗平均の平方根、`ratio` は各帯域のエネルギー(rms²)の4帯域合計に対する割合。合計が 1e-6 未満(単色)なら `ratio` は `null`。
* `lines`(`--lines` / `--line-color` 指定時のみ): 1画素幅の線の質。同色の 2x2 に含まれる画素は面とみなして除く。色は完全一致で判定する。
  * `doubles`: 同色の4近傍がちょうど2つで直角をなす画素を候補とし、候補どうしの4連結を「連なり」とする。長さの区間は 1 / 2 / 3-7 / 8-15 / 16-。角の埋まった45度線は全体が1つの連なり、より緩い(急な)線は段差ごとに長さ2の連なりになる。検出だけで、除去の要否は判断しない。
  * `jaggies`: 同じ向きに1行(急な線では1列)ずつ進む段の並びについて、両端を除く段が3つ以上あるものを評価する。段の長さは次の段の始点までの距離(角が埋まっていても同じ値)。等しい長さの続きを1つにまとめ、前後の両方より長い、または短いものを `uneven_steps` に数える。45度の並びは `horizontal` としてだけ数える。
  * `top_chains` / `top_staircases` は上位5件(同数なら走査順で決定的)。`steps` は32段まで(超える並びは最初の乱れの直前から)。bbox はキャンバス絶対座標。
* `--region` 指定時はこれらの統計もregion内に限定される(範囲外は透明とみなす)。

### 3.5 diff出力仕様

チェックポイント保存時と現在(`--to` 指定時はそのチェックポイント)の可視レイヤー合成結果をピクセル単位で比較する。

```json
{
  "ok": true,
  "command": "diff",
  "data": {
    "from": "before-shading",
    "changed_pixels": 34,
    "added_pixels": 20,
    "removed_pixels": 14,
    "recolored_pixels": 0,
    "bbox": { "x": 10, "y": 5, "width": 8, "height": 12 }
  }
}
```

* 分類: `added` = 透明→不透明、`removed` = 不透明→透明、`recolored` = 不透明同士で色が異なる。`changed_pixels` は3分類の合計。
* 変更なしの場合 `bbox` は `null`。
* `layers` に変更のあったレイヤーの内訳(生の画素の統計と、表示状態・不透明度の変化)を載せる。レイヤーは名前で対応づける(id は削除後に再利用されうるため)。
* `--output <path>` 指定時は差分可視化PNGも生成: 変更なし=現在色を減光グレースケール、added=緑 `#00ff00`、removed=赤 `#ff0000`、recolored=黄 `#ffff00`。`--scale` はpreviewと同じ既定(長辺256px以上)。
* 読み取り専用コマンドであり、undo履歴には乗らない。

---

## 4. 描画アルゴリズム仕様

* **line**: 整数Bresenham。始点・終点を含む。
* **rect**: `--fill` なしは1px枠。幅・高さ1以上。キャンバス外にはみ出す部分はクリップ(エラーにしない)。ただし始点自体が完全に範囲外ならエラーでなく `changed_pixels: 0`。
* **flood fill**: 4連結・スキャンライン方式。開始点が範囲外の場合のみ `OUT_OF_BOUNDS`。
* **pixel / get pixel**: 範囲外は `OUT_OF_BOUNDS` エラー(座標間違いをエージェントに明示的に伝える)。
* **region系(copy/move/mirror/recolor/scale)**: §3.2の境界ポリシー(全体がキャンバス内でなければ `OUT_OF_BOUNDS`)。moveは「複製→移動元矩形を透明化」の順で実装し、重なりも正しく処理する。scaleは移動元を事前バッファに読んでから書くため自己重なりも安全。
* **合成(export/preview/merge/analyze/diff)**: 下層から順に、`visible=true` のレイヤーを opacity を乗じたalpha overで合成。背景は透明(PNGはRGBAで出力)。
* **拡大**: nearest neighbor、整数倍率のみ。

---

## 5. テスト方針

* `paint-core`: 描画アルゴリズム・領域操作・analyze/diff・履歴・ファイルI/Oのユニットテスト。小さなキャンバスに対する期待ピクセル配列・期待統計値の直接比較を基本とする。
* round-tripテスト: `Project` → JSON → `Project` の同値性。
* `paint-cli`: `assert_cmd` + `tempfile` による統合テスト。代表シナリオ「new → draw → checkpoint → draw → diff → undo → export」でJSON応答とPNGピクセル値を検証。
* PNG出力はデコードしてピクセル比較(バイト列比較はエンコーダ依存で壊れやすいため避ける)。

---

## 6. 後続フェーズ(MVP外)

優先順(extend.md §11のPhase区分に準拠):

### Phase 2: 効率化

1. **batch実行**: `dotwright batch <script.json>`。§3.2のコマンドをJSON配列で一括実行。ファイル読み込み・保存を1回に集約し、tool call数とI/Oを削減する。
   * 全操作成功時のみ保存(途中失敗時は何も書き込まずロールバック)。
   * undo履歴にはバッチ全体を1エントリとして積む。
   * 応答は操作単位の結果配列+失敗時は失敗インデックスとエラー内容。
2. **palette制約モード**: `dotwright palette mode --set free|limited|locked`。プロジェクトファイルに `palette_mode` フィールド追加(省略時 `free`、format_version 1のまま)。
   * `free`: チェックなし(既定)。
   * `limited`: パレット外の色使用を許可するが、応答に `warnings` を付す。
   * `locked`: パレット外の色指定をエラー(`PALETTE_VIOLATION` を追加)。
3. **region rotate**: 90/180/270度。90/270度は幅高さが入れ替わるため、回転結果を元矩形の左上起点で配置し、キャンバスに収まらない場合は `OUT_OF_BOUNDS`。

### Phase 3以降

4. **MCPサーバ**(実装済み): `dotwright-mcp` クレート。公式SDK rmcp + stdioトランスポート。起動引数 `--file`(既定 `./canvas.paint`)で対象プロジェクトを固定する。
   * CLIと同じコマンド体系をツールとして公開(`draw_pixel` / `region_move` / `checkpoint_save` などドットをアンダースコアにした名前)。パラメータはschemarsでJSONスキーマ化し、未知フィールドは拒否。
   * Projectはメモリ保持し、変更系操作の成功ごとに保存(extend.md §10)。操作失敗時(保存失敗含む)はメモリを破棄し、次の操作でディスクの最終保存状態から再読込する = CLIの「失敗時は保存しない」と同じ意味論。
   * preview / diff はファイルを介さずbase64 PNG(image content)+統計(structured content)で返却。export はファイル出力のまま。
   * 応答はCLIの `data` / `error`(code / message)相当をstructured contentで返し、業務エラーはツールレベルエラー(isError)、引数スキーマ違反はプロトコルエラーにマップ。
   * batch は `operations` 配列を直接受け、CLIのbatchスクリプトと同じドット区切りコマンド名でディスパッチ(全成功時のみ保存・単一undoエントリ)。
5. **grid付きpreview**(spec §9.3、実装済み): `--grid` オプションでピクセル境界線・座標ラベルを拡大画像に焼き込む。セルは scale×scale のまま保ち、セル間と外周に1pxのグリッド線を挿入する(色情報は欠けない)。上端・左端の余白に3x5ビットマップ数字で座標ラベルを描き、重なる場合は2冪間隔で間引く(ラベル位置の線は濃色)。既定scaleは通常previewの既定と8の大きい方(出力長辺16384pxに収まるよう減少)。MCPの `preview` ツールも `grid` パラメータで同機能。
6. **semantic region**(extend.md §9): 名前付きbboxオブジェクトの登録・参照。自動認識はせずエージェントが登録する。高レベルAPI抽出の基盤。
7. **analyze拡張**(実装済み): エッジ情報(輪郭=透明隣接・色境界=異色隣接の不透明ピクセル数)、対称性(不透明bbox中心軸基準の色一致率・シルエット一致率、左右/上下)、主要領域推定(同色4連結成分のピクセル数上位5件、色・bbox・palette_name付き)。analyze出力に常時含める(§3.4)。`--region` 指定時はregion内に限定。
8. **region scale / 減色・パレットインデックス**(実装済み): `region scale` = nearest neighborの任意サイズ拡縮(copy型・移動元保持)。`quantize` = パレット最近傍色(RGB距離)への減色、完全透明は保持。パレットインデックスは観察系(analyzeの色分布・主要領域、get pixel)へ `palette_index` として常時付与。いずれもMCPツール(`region_scale` / `quantize`)とbatch(`region.scale` / `quantize`)でも利用可能。
9. **スプライトシート・アニメーションフレーム**(spec §14、実装済み): フレーム=独立レイヤースタック方式(§2.2)。`frame add/select/list/remove/move/duration` + `sheet export`(横一列・`--columns` 折返し)+ `animate export`(APNG、pngクレートの `set_animated` / `set_frame_delay`)。format_version 3 へ移行(§2.4)。MCPツール(`frame_*` / `sheet_export` / `animate_export`。`sheet_export` は output 省略でbase64画像返却)とbatch(`frame.*`)にも対応。
10. **操作ログ出力と高レベルAPI抽出**(実装済み): 全コマンド・全MCPツール呼び出しを `<project>.log.jsonl`(プロジェクトファイル隣接、常時追記)へJSONLで記録し、高レベルAPI抽出(spec §12.2)の材料にする。実装は paint-core の `oplog` モジュール。
    * 1行 = 1操作: `ts`(RFC3339 UTC)/ `source`(`cli` | `mcp` | `batch`)/ `command`(CLI形式。MCPツール名は最初の `_` を `.` に置換して正規化)/ `args`(未指定のOption引数は省く)/ `ok` / `error_code` / `error` / `changed_pixels` / `batch_id`。観察系・失敗した操作も記録する。
    * batch はスクリプト全体のエントリ(source: cli / mcp)に加えて内部の各操作を `source: "batch"` + 共通の `batch_id` で記録する。途中失敗時、成功として記録済みの先行操作はロールバックされている(親エントリの `ok` で判別)。
    * ログ書き込みの失敗は操作を失敗させない(stderr警告のみ)。壊れた行は読み込み時にスキップし件数を報告する。
    * `dotwright log analyze [--max-length <n>] [--top <n>] [--min-count <n>]`: コマンド別頻度(件数・エラー数・合計changed_pixels)、source別件数、頻出する連続コマンド列(2〜max-length長のn-gram、closed patternのみ)を集計する。log系コマンド自身は記録しない。MCPツールとしては公開しない(分析はエージェントの制作ループ外のため)。

---

## 7. 未確定事項・リスク

* 履歴込みJSONのファイルサイズ: undo/redoの差分化(format_version 2)で解消済み。残るのはcheckpointの完全スナップショット分のみで、必要なら個数上限の導入で対応。
* Windows環境でのrenameによるアトミック書き込みは同一ボリューム内でのみ保証される点に注意。
* opacityのMVP実装は合成時乗算のみで、レイヤーモード(乗算・スクリーン等)は持たない。

---

## 8. extend.md(追加機能仕様)の取り込み方針

| 提案 | 判断 | 補足 |
|---|---|---|
| analyze | **MVPに採用** | 色分布は上位N件に制限、`palette_name` 付与を追加(§3.4) |
| region move | **MVPに採用** | 境界は仕様通りエラー。境界ポリシーをregion系全体に統一 |
| region recolor | **MVPに採用** | 引数を他のregion系と同じ `--x/--y/--width/--height` 形式に正規化。領域省略=レイヤー全体 |
| diff | **MVPに採用** | `recolored_pixels` を追加し added/removed の定義を明確化(§3.5) |
| layerメタデータ | **MVPに採用** | `layer describe` コマンドで登録。format_version 1の省略可能フィールドとして追加 |
| batch script | Phase 2 | 単一undoエントリ・全成功時のみ保存として設計済み(§6) |
| palette制約モード | Phase 2 | limited=警告 / locked=エラーと具体化(§6) |
| region rotate | Phase 2 | 非正方領域の90/270度時の配置規則を定義(§6) |
| region scale | **実装済み** | 任意サイズ指定(`--to-width/--to-height`)のnearest neighbor拡縮に拡張。copy型で移動元保持(§6) |
| semantic region | Phase 3 | 提案通り(自動認識なし) |
| MCP状態保持型 | 採用 | 既存の後続フェーズ方針と一致 |
