# TODO

`docs/design.md` に基づく実装タスク。上から順に着手する。

## M0: プロジェクト基盤
- [x] Cargoワークスペース作成(`crates/paint-core`, `crates/paint-cli`)
- [x] 依存クレート導入(clap, serde, serde_json, flate2, base64, png, thiserror)
- [x] エラー型 `PaintError` とエラーコード定義(design §3.1)
- [x] CI相当の基本コマンド確認(`cargo build`, `cargo test`, `cargo clippy`)

## M1: データモデルとファイルI/O
- [x] `Color` 型と色文字列パース(`#RRGGBB` / `#RRGGBBAA` / `transparent`)
- [x] `Layer`(semantic_tag / description 含む)/ `Project` / `PaletteEntry` 構造体
- [x] ピクセルバッファの deflate+base64 シリアライズ / デシリアライズ
- [x] `.paint` ファイルの読み込み・保存(アトミック書き込み: temp + rename)
- [x] `format_version` 検証と round-trip テスト

## M2: 描画エンジン(paint-core)
- [x] `pixel.set` / `pixel.get`(境界チェック含む)
- [x] Bresenham線分描画
- [x] 矩形描画(枠線 / `--fill`、キャンバス外クリップ)
- [x] スキャンライン flood fill(4連結)
- [x] region系の共通境界チェック(全体がキャンバス内でなければ `OUT_OF_BOUNDS`)
- [x] `region copy`(重なり安全)
- [x] `region move`(複製→移動元透明化、重なり安全)
- [x] `region mirror`(h/v軸、領域指定・全体)
- [x] `region recolor`(完全一致置換、領域省略=レイヤー全体)
- [x] 各アルゴリズムの期待ピクセル配列によるユニットテスト

## M3: レイヤーとパレット
- [x] レイヤー add / select / list / show / hide / remove(最終1枚は削除不可)
- [x] レイヤー merge(alpha over合成 + 上層削除)
- [x] レイヤー describe(semantic_tag / description の登録・更新・クリア)
- [x] パレット add / remove / list(重複名エラー)
- [x] 描画コマンドでのパレット色名解決

## M4: 履歴管理
- [x] `Snapshot` 生成と `History`(undo/redo スタック、上限50・最古破棄)
- [x] 変更系操作前の自動push・redoクリアのフック実装
- [x] undo / redo(`--steps` 対応)
- [x] checkpoint save / restore / list(restore自体もundo可能)
- [x] 履歴のファイル永続化テスト(プロセスをまたぐundo)

## M5: レンダリング・出力
- [x] 可視レイヤーのalpha over合成(opacity乗算込み)
- [x] nearest neighbor整数倍拡大
- [x] PNG export(`--scale`)
- [x] preview(既定scale=長辺256px以上になる最小整数倍率)
- [x] PNGデコードによるピクセル値検証テスト

## M6: 観察・分析(analyze / diff)
- [x] analyze: 不透明領域bbox・透明率の算出
- [x] analyze: 色分布(透明除外、出現数降順、上位N件+`other_colors_count`、`palette_name` 付与)
- [x] analyze: `--layer` 指定 / 合成結果の切替、レイヤー一覧(メタデータ含む)出力
- [x] diff: checkpointと現在合成結果の比較(added / removed / recolored 分類、bbox)
- [x] diff: 差分可視化PNG(減光グレー / 緑 / 赤 / 黄、`--scale` 対応)
- [x] 期待統計値によるユニットテスト(空キャンバス・全透明・色数超過ケース含む)

## M7: CLI(paint-cli)
- [x] clapサブコマンド定義一式(design §3.2)
- [x] グローバル `--file` オプション(既定 `./canvas.paint`)
- [x] JSON出力整形(`ok` / `error`、変更系は `changed_pixels` / `undo_depth`)
- [x] `paint new`(`--force` 含む)/ `paint info`
- [x] `paint get pixel`(レイヤー指定 / 合成結果)
- [x] assert_cmd統合テスト: new → draw → checkpoint → draw → diff → undo → export シナリオ
- [x] 異常系統合テスト(範囲外座標、未知レイヤー、未知色名、未知checkpoint、壊れたファイル)

## M8: ドキュメント
- [x] README(インストール・クイックスタート)
- [x] エージェント向け利用ガイド(コマンドリファレンス+典型ワークフロー例: checkpoint→編集→diff→評価→undo/採用)→ `docs/agent-guide.md`

## Phase 2: 効率化(MVP外)
- [x] batch実行(`paint batch <script.json>`、全成功時のみ保存、単一undoエントリ、操作単位の結果配列)
- [x] palette制約モード(free / limited=警告 / locked=`PALETTE_VIOLATION` エラー、`palette_mode` フィールド追加)
- [x] region rotate(90/180/270度、左上起点配置、収まらない場合エラー)

## Phase 3以降(優先順)
- [x] MCPサーバ(`paint-mcp`、stdio、メモリ保持+操作ごと保存、preview/diffはbase64返却)
- [x] grid付きpreview(ピクセル境界・座標ラベル)
- [x] semantic region(名前付きbbox登録・参照: `region define/list/undefine`、region系+analyze/diff/previewの`--region`)
- [x] analyze拡張(エッジ=輪郭/色境界ピクセル数・対称性=bbox中心軸の色/シルエット一致率・主要領域=同色4連結成分上位5件)
- [x] region scale(任意サイズnearest neighbor拡縮、copy型)/ quantize(パレット最近傍減色)/ 観察系へのpalette_index付与
- [x] 操作ログ(JSONL)出力と高レベルAPI抽出(`<project>.log.jsonl` へ全コマンド常時記録、batchは操作単位+batch_id、MCPも記録、`paint log analyze` で頻度・頻出シーケンス集計)
- [x] スプライトシート・アニメーションフレーム管理(フレーム=独立レイヤースタック、format_version 3、`frame add/select/list/remove/move/duration`、`sheet export`(--columns折返し)、`animate export`(APNG・duration_ms反映)、MCPツール+batch対応)
- [x] `sheet export` の範囲指定 `--region` とフレーム指定 `--frames`(小さな動きをコマ順に拡大して確認する)
- [x] 全フレームで共有するレイヤー(`layer add --shared` / `share` / `unshare`。保存と履歴は1フレーム分だけ持つ)
