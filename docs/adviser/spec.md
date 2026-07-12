# AIエージェント向けペイントツール 設計書

## 1. 目的

本ツールは、VLM（Vision Language Model）を搭載したAIエージェントが、CLI/APIを通じて2D画像を制作するためのペイント環境を提供する。

主な用途は以下を想定する。

* ゲーム用キャラクタースプライト生成
* UIパーツ生成
* アイコン生成
* 低解像度ピクセルアート制作
* エージェントによる反復的な画像編集

本システムは画像生成モデルの代替ではなく、エージェントが人間のペイント作業に近い形で「観察・操作・修正」を繰り返すための制作環境として設計する。

---

# 2. 基本コンセプト

## 2.1 エージェントによる反復制作

制作フローは以下を基本とする。

```
ユーザー要求
    ↓
VLMエージェント
    ↓
ペイントツール操作
    ↓
レンダリング結果取得
    ↓
VLMによる評価
    ↓
修正操作
    ↓
完成
```

評価は外部評価器ではなく、ツールを利用するVLMエージェント自身が行う。

---

# 3. システム構成

```
+----------------+
| VLM Agent      |
+-------+--------+
        |
        | Tool Call
        |
+-------v--------+
| Paint CLI/API  |
+-------+--------+
        |
        |
+-------v----------------+
| Paint Engine           |
|                        |
| - Canvas Manager       |
| - Layer Manager        |
| - Drawing Engine       |
| - History Manager      |
| - Renderer             |
+------------------------+
        |
        |
+-------v--------+
| PNG / Preview |
+----------------+
```

---

# 4. 実装方針

## 4.1 使用言語

ペイントエンジンおよびCLIはRustで実装する。

理由:

* クロスプラットフォーム対応が容易
* 単一バイナリ配布が可能
* 描画処理性能が高い
* 状態管理を安全に実装できる
* MCPサーバ/APIサーバとして利用可能

AIモデル制御や評価処理はPython側で実装することも可能。

---

# 5. 内部データモデル

## 5.1 Canvas

```
Canvas
 ├ width
 ├ height
 ├ layers
 ├ palette
 └ metadata
```

基本単位はピクセルバッファとする。

例:

```rust
struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<Color>
}
```

---

## 5.2 Layer

画像は複数レイヤーで管理する。

```
Canvas

 ├ background
 ├ character
 ├ shadow
 └ effect
```

レイヤー単位で編集、表示、非表示を制御可能にする。

---

## 5.3 Palette

ピクセルアートでは色数制限が重要であるため、パレット管理を提供する。

例:

```
Palette

black
white
red
blue
green
```

---

# 6. Tool API設計

## 6.1 設計方針

APIは低レベル操作を基本とする。

理由:

* 高レベル操作は用途依存性が高い
* 初期設計で意味的APIを定義することは困難
* エージェントの利用ログから後から抽出可能

ただし、効率化のため領域操作などの中間APIを提供する。

---

# 7. API階層

## Level 1: ピクセル操作

最小単位。

```
pixel.set(x,y,color)

pixel.get(x,y)
```

---

## Level 2: 図形・領域操作

主要操作。

```
line.draw()

rectangle.draw()

circle.draw()

region.fill()

region.copy()

region.move()

region.mirror()

region.rotate()
```

---

## Level 3: 意味的操作

将来的な拡張。

例:

```
sprite.create_outline()

sprite.add_shadow()

sprite.adjust_pose()
```

初期実装では必須としない。

---

# 8. CLI例

## Canvas生成

```
paint canvas create \
    --width 32 \
    --height 32
```

---

## 描画

```
paint draw rectangle \
    --x 10 \
    --y 10 \
    --width 5 \
    --height 5 \
    --color ff0000
```

---

## レンダリング

```
paint render \
    --scale 8 \
    output.png
```

---

# 9. 観察機能

VLMが状態判断できるよう、以下を提供する。

## 9.1 Preview

低解像度画像を拡大表示する。

例:

```
32x32
 ↓
256x256
```

補間方式はnearest neighborを使用する。

---

## 9.2 Metadata

画像以外の情報を提供する。

例:

```
Canvas:
32x32

Layer:
character

Palette:
12 colors

Objects:
none
```

---

## 9.3 Grid表示

座標判断のため、以下を提供する。

* ピクセル境界
* 座標
* 色情報

---

# 10. 履歴管理

AIエージェントは試行錯誤を行うため、Undo/Redoを必須機能とする。

```
checkpoint.save()

operation

render()

evaluate()

checkpoint.restore()
```

実装方式:

* 完全スナップショット
* 差分保存

を検討する。

---

# 11. エージェント連携方式

候補:

* MCP Server
* JSON-RPC
* HTTP API
* Function Calling

推奨:

```
VLM Agent
    |
    MCP
    |
Rust Paint Server
```

---

# 12. 課題

## 12.1 操作回数問題

ピクセル単位操作のみでは効率が悪い。

対策:

* 領域操作
* スクリプト実行
* マクロ化

を提供する。

---

## 12.2 高レベルAPI設計

事前定義ではなく、利用ログから抽出する。

例:

頻出操作:

```
draw silhouette
fill color
mirror
shade
```

↓

新規API:

```
sprite.base()
sprite.shade()
```

---

## 12.3 評価能力

VLMによる評価では以下が課題。

* 指示理解
* デザイン品質判断
* ピクセルアート特有の評価

評価精度向上のため、

* 拡大画像
* 元画像
* メタデータ
* 操作履歴

を利用可能にする。

---

# 13. 初期実装範囲

MVPでは以下を実装する。

## Canvas

* 作成
* 保存
* 読み込み

## Drawing

* pixel
* line
* rectangle
* fill
* copy
* mirror

## Layer

* 作成
* 選択
* merge

## History

* undo
* redo
* checkpoint

## Output

* PNG export
* preview render

---

# 14. 将来拡張

* アニメーションフレーム管理
* スプライトシート生成
* パレット最適化
* オブジェクト認識
* エージェント学習用環境化
* 制作ログ解析によるDSL生成
