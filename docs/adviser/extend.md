# AIエージェント向けペイントツール 追加機能仕様書

## 1. 目的

本仕様は、AIエージェント（VLM）がペイントツールを利用する際に必要となる観察能力、修正効率、状態理解能力を向上させるための追加機能を定義する。

既存仕様では描画操作能力を中心に設計されているが、VLMエージェントが効率的に制作するためには以下の能力が必要となる。

* 現在状態の構造化された取得
* 変更結果の評価
* 局所的な編集
* 試行錯誤コストの削減

---

# 2. 追加機能一覧

| 機能                | 優先度 | 目的          |
| ----------------- | --- | ----------- |
| analyzeコマンド       | A   | 画像状態の構造化取得  |
| region操作拡張        | A   | 局所修正効率向上    |
| diff機能            | A   | 変更結果の確認     |
| state metadata    | A   | VLM向け状態理解   |
| batch/script実行    | B   | tool call削減 |
| palette制約モード      | B   | ピクセルアート品質向上 |
| semantic metadata | C   | 高レベル操作への発展  |

---

# 3. analyze機能

## 3.1 目的

VLMが画像を見るだけでは取得しにくい情報を、構造化データとして提供する。

追加コマンド:

```bash
paint analyze
```

---

## 3.2 出力仕様

例:

```json
{
  "ok": true,
  "command": "analyze",
  "data": {
    "canvas": {
      "width":32,
      "height":32
    },
    "layers": [
      {
        "name":"character",
        "visible":true
      }
    ],
    "non_transparent_bbox":{
      "x":5,
      "y":3,
      "width":22,
      "height":26
    },
    "transparent_ratio":0.43,
    "color_distribution":[
      {
        "color":"#00ff00",
        "count":120
      }
    ]
  }
}
```

---

## 3.3 取得情報

必須:

* キャンバスサイズ
* レイヤー一覧
* アクティブレイヤー
* 不透明領域BBox
* 透明ピクセル割合
* 色使用数
* 色別ピクセル数

将来:

* エッジ情報
* 対称性
* 主要領域推定

---

# 4. Region操作拡張

## 4.1 目的

ピクセル単位操作を減らし、局所編集を効率化する。

---

## 4.2 region move

追加:

```bash
paint region move
```

引数:

```
--x
--y
--width
--height
--to-x
--to-y
```

動作:

指定矩形領域を移動する。

仕様:

* 移動元は透明化
* 同一レイヤー内のみ
* 移動先は上書き
* 範囲外はエラー

---

## 4.3 region recolor

追加:

```bash
paint region recolor
```

引数:

```
--region
--from-color
--to-color
```

動作:

指定領域内の色置換。

用途:

* 装備色変更
* UIテーマ変更
* 配色調整

---

## 4.4 region rotate

追加:

```bash
paint region rotate
```

対応:

* 90度
* 180度
* 270度

---

## 4.5 region scale

将来対応。

用途:

* 部分的な拡大縮小
* アイコン調整

---

# 5. Diff機能

## 5.1 目的

エージェント自身の変更結果を確認する。

追加:

```bash
paint diff
```

---

## 5.2 checkpoint比較

例:

```bash
paint checkpoint save --name before

paint draw ...

paint diff --from before
```

---

## 5.3 出力

JSON:

```json
{
 "changed_pixels":34,
 "added_pixels":20,
 "removed_pixels":14,
 "bbox":{
   "x":10,
   "y":5,
   "width":8,
   "height":12
 }
}
```

---

## 5.4 差分画像

オプション:

```bash
paint diff \
 --from before \
 --output diff.png
```

生成内容:

* 変更なし: グレー
* 追加: 強調表示
* 削除: 別色表示

---

# 6. VLM向け状態メタデータ

## 6.1 目的

画像以外の意味情報を保持する。

Layerにmetadataを追加する。

---

## 6.2 Layer拡張

```rust
struct LayerMetadata {
    semantic_tag: Option<String>,
    description: Option<String>,
}
```

例:

```json
{
 "name":"head",
 "semantic_tag":"character_head",
 "description":"main character face area"
}
```

---

## 6.3 利用例

VLM:

「頭部だけ修正する」

↓

```json
{
 "layer":"head"
}
```

を選択可能。

---

# 7. Batch Script機能

## 7.1 目的

多数のtool callを削減する。

追加:

```bash
paint batch script.json
```

---

## 7.2 入力例

```json
[
 {
  "command":"draw.rect",
  "args":{
    "x":10,
    "y":10,
    "width":5,
    "height":5
  }
 },
 {
  "command":"draw.line",
  "args":{
    "x1":0,
    "y1":0,
    "x2":10,
    "y2":10
  }
 }
]
```

---

## 7.3 実行仕様

* 全操作成功時のみcommit
* 途中失敗時rollback
* 結果は操作単位で返却

---

# 8. Palette Constraint Mode

## 8.1 目的

ピクセルアート向け色制約。

---

## 8.2 モード

追加:

```bash
paint palette mode
```

種類:

```
free
limited
locked
```

---

## 8.3 locked

指定色以外を禁止する。

例:

```json
{
 "palette":"gameboy",
 "colors":4
}
```

---

# 9. Semantic Region（将来）

## 9.1 目的

高レベルAPIへの発展基盤。

---

## 9.2 Object Metadata

例:

```json
{
 "objects":[
  {
   "name":"head",
   "bbox":[8,2,12,10]
  }
 ]
}
```

---

## 9.3 注意

自動認識は行わない。

初期段階ではエージェントまたは外部ツールが登録する。

---

# 10. MCP対応時の状態管理変更

## 10.1 CLI

現仕様:

```
load
 ↓
execute
 ↓
save
```

を維持。

---

## 10.2 MCP

状態保持型に変更。

```
paint-mcp

Project instance
      |
 operations
      |
 periodic save
```

理由:

* tool call頻度増加
* ファイルI/O削減
* undo管理容易化

---

# 11. MVP追加実装優先順位

## Phase 1

必須:

* analyze
* region move
* region recolor
* diff
* metadata

## Phase 2

効率化:

* batch script
* palette constraint
* region rotate

## Phase 3

高度化:

* semantic region
* sprite object model
* animation support

---

# 12. 設計方針

本ツールでは、高レベルな「キャラクター生成API」を最初から提供しない。

理由:

* 用途依存性が高い
* エージェントの操作傾向が未知
* 後からログ解析で抽出可能

低レベル操作、中間操作、状態観察機能を提供し、利用ログから必要な抽象化を形成する。
