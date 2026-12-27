# Dotwright エージェント向け利用ガイド

Dotwright(コマンド名 `dotwright`)はピクセルアートをコマンドラインから編集するツール。全コマンドが stdout に JSON を
1オブジェクト返す(成功時 exit 0、失敗時 exit 1)。このガイドはエージェントがそのまま
プロンプトに取り込める形で、コマンドリファレンスと典型ワークフローをまとめる。

## 基本ルール

- 対象ファイルは `--file <path>`(既定 `./canvas.paint`)。全コマンド共通のグローバルオプション。
- `--no-log`(または環境変数 `PAINT_NO_LOG=1`)で操作ログ `<file>.log.jsonl` を書かない(後述「操作ログ」)。
- `--summary` で応答を要約する(文脈を節約したいとき)。`batch` は操作ごとの `results` を省き、効かなかった操作
  (`no_effect`: `changed_pixels` が 0 の操作の index と command)と警告の出た操作(`warnings`)だけを返す。
  `info` はパレット一覧を省く。他のコマンドは変わらない。既定(`--summary` なし)の出力形式は従来どおり。
- 座標は左上原点、x右方向・y下方向、`0 <= x < width`。
- 色指定は `#RRGGBB` / `#RRGGBBAA`(`#`省略可)/ パレット登録名 / `transparent`。
- 描画は既定で**置換**(アルファ合成なし)。`transparent` を描くと消去になる。`--blend` 指定時のみ alpha over 合成。
- 描画・region系の対象は常に**アクティブレイヤー**(`layer add` / `layer select` で切替)。
- 変更系コマンドは自動で undo 履歴(上限50)に乗る。失敗した操作はファイルを一切変更しない。
  `layer select` / `frame select` は内容を変えないので履歴に乗らない(redo も消さない)。

### 応答フォーマット

```json
{ "ok": true, "command": "draw.rect", "data": { "changed_pixels": 25, "layer": "body", "undo_depth": 3 } }
{ "ok": false, "error": { "code": "OUT_OF_BOUNDS", "message": "point (40, 2) is outside canvas 32x32" } }
```

`changed_pixels` で操作の効果を即確認できる。0 なら見た目は何も変わっていない
(同色上書き、完全に範囲外の rect など)。

### エラーコード

| code | 意味 |
|---|---|
| `FILE_NOT_FOUND` | プロジェクトファイルがない(先に `new`) |
| `INVALID_FORMAT` | ファイル破損・未知の `format_version` |
| `OUT_OF_BOUNDS` | 座標・矩形がキャンバス外 |
| `UNKNOWN_LAYER` / `UNKNOWN_COLOR` / `UNKNOWN_CHECKPOINT` / `UNKNOWN_REGION` | 未登録の名前を指定 |
| `NOTHING_TO_UNDO` / `NOTHING_TO_REDO` | 履歴が空 |
| `DUPLICATE_NAME` | レイヤー・パレットの名前重複 |
| `INVALID_ARGUMENT` | 引数不正(サイズ0、既存ファイルへの `new` など) |

## コマンドリファレンス

### canvas

```sh
dotwright new --width 32 --height 32 [--background <color>] [--palette art/palettes/pawa.gpl] [--force]
dotwright info [--no-palette]    # --no-palette でパレット一覧を省く(件数は palette_size)
```

- `new`: `background` レイヤー1枚で作成。既存ファイルは `--force` なしではエラー。最大 4096x4096。
  `--palette` は作成時に `palette import --replace` 相当を行う(読み込みに失敗したらファイルを作らない)。
  既存の操作ログ `<file>.log.jsonl` は `<file>.log.jsonl.1` へ退避される(既存の `.1` は上書き。作成失敗時は動かさない)。
- `info`: サイズ・レイヤー一覧(タグ・説明含む)・パレット・履歴数・checkpoint名を返す。

### layer

```sh
dotwright layer add --name body [--index <n>]     # 透明レイヤー追加(既定は最上層)+アクティブ化
dotwright layer select --name body                # アクティブ切替
dotwright layer list
dotwright layer show --name body / dotwright layer hide --name body
dotwright layer opacity --name shadow --opacity 128   # 不透明度 0-255(合成・export 時にアルファへ乗算)
dotwright layer describe --name body --tag character_body --description "主人公の胴体"
dotwright layer remove --name body                # 最後の1枚は削除不可
dotwright layer merge --name body --into background   # 上を下へ合成して上を削除
dotwright layer add --name scene --depth-buffer   # 深度付きレイヤー(下の「深度」)
dotwright layer add --name bg --index 0 --shared  # 全フレームで共有するレイヤー(背景・マスク・手前の枠など)
dotwright layer share --name bg                   # 既にあるレイヤーを、アクティブフレームの絵で全フレームの共有にする
dotwright layer unshare --name bg                 # 共有をやめ、今の絵を持つ通常のレイヤーを各フレームに残す
```

- **共有レイヤー**は、どのフレームで描いても全フレームに現れる。動かない物は共有レイヤーに1度だけ描けば、
  フレームごとの `stamp` や `frame add --copy-from` は要らず、後からの修正も1回で済む。
  - 共有されるのは絵・表示/非表示・不透明度・説明・深度。重なりの位置だけはフレームごとで、`--index` は全フレームに同じ番号で使う。
    `frame add` で足した空のフレームにも現れる。`layer remove` は全フレームから消す。
  - 非表示の共有レイヤーを `--mask-layer` に使うと、マスクも1度描くだけで全フレームで使える。
  - 1フレームだけ変えたいときは、その部分を通常のレイヤーに重ねて描くか、`unshare` する。
  - `share` は、ほかのフレームの同名レイヤーを置き換える。違う絵があったフレームは `warnings` に出る(`undo` で戻る)。
  - `quantize` はアクティブレイヤーが対象なので、共有レイヤーは1度、通常のレイヤーはフレームごとに掛ける。
  - `merge` は共有どうし・通常どうしだけ。フレームを1枚に焼き込むには、先に `unshare` する。

- `describe` は VLM 向けメタデータ。空文字 `--tag ""` でクリア。`info` / `analyze` / `layer list` に出る。
- `merge` は `--name` が `--into` より上層である必要がある。上層の opacity は合成時に焼き込まれる。
- `opacity` は undo 可能。GIF 出力ではアルファ 128 未満が透明、以上が不透明に二値化される。

### draw / fill(アクティブレイヤー対象)

```sh
dotwright draw pixel --x 3 --y 4 --color "#ff0000" [--blend]
dotwright draw line --x1 0 --y1 0 --x2 7 --y2 7 --color black [--width 3] [--dash 2,1] [--blend]
dotwright draw rect --x 2 --y 2 --width 5 --height 4 --color "#00ff0080" [--fill] [--stroke outline] [--blend]
dotwright draw ellipse --x 0 --y 0 --width 11 --height 11 --color white [--fill] [--stroke outline]
dotwright draw polygon --points "4,14 10,6 19,3 26,5" --color orange [--fill] [--stroke outline] [--rule evenodd|nonzero]
dotwright draw polygon --smooth --points "16,8 25,9 28,17 22,27 16,26 10,27 4,17 7,9" --color red --fill --stroke outline   # 点を通る滑らかな閉曲線
dotwright draw ellipse --x 4 --y 4 --width 14 --height 14 --color light --fill --mask-layer body   # body の絵の内側だけに描く(陰影・模様)
    # 線と多角形は、--space "横,高さ,奥行き ..." でパース付きでも描ける(下の「パース補助」)
dotwright draw curve --points "12,4 12,17 22,22" --color white [--width 2] [--dash 2,1]   # 3点=2次 / 4点=3次ベジェ
dotwright draw curve --points "20,4 8,20 14,44" --color hair --width-start 12 --width-end 0   # 先細りの帯(毛束・羽根・草・尻尾)。line も同じ
    # [--cap-start flat|round|pointed] [--cap-end flat|round|pointed] で端の形を選ぶ
dotwright draw text --x 5 --y 4 --text "x2" --color white [--font 5x7|3x5] [--scale 2] [--spacing 1]
dotwright draw gradient --x 0 --y 0 --width 32 --height 16 --from sky --to sea [--axis v|h] [--dither none|bayer4]
dotwright fill --x 0 --y 0 --color sky      # 開始点と同色の4連結領域を置換
dotwright fill --x 50 --y 37 --color skin --boundary-layer line [--boundary-layer line2] [--grow 1] [--tolerance 60] [--region head]
    # 別レイヤーの線画を壁にして、囲まれた領域をアクティブレイヤーに塗る
dotwright outline --color outline [--layer glyph] [--corners]   # 不透明部の外周を1px縁取る
dotwright draw ellipse --x 20 --y 24 --width 6 --height 4 --color eye --fill --mirror-x   # 左右対称に両目を描く
dotwright draw grid --x 24 --y 25 --map $'.##.\n#..#' --legend '{".": null, "#": "outline"}' [--blend] [--mirror-x]  # 文字グリッドで一括描画
dotwright draw scatter --stamp '##\n.#' --stamp '#' --legend '{"#": "leaf|leaf_dark", ".": null}' --density 0.3 \
    [--region tree] [--mask-layer foliage] [--spacing 3] [--flip-x] [--flip-y] [--rotate] [--seed 1] [--blend]   # 葉・草・星などを散らす
dotwright draw scatter --stamp '#######.\n#######.\n#######.\n........' --legend '{"#": "brick|brick_dark", ".": "mortar"}' \
    --grid 8,4 [--origin 0,0] [--row-shift 4] [--mask-layer wall]   # 格子状に敷き詰める(レンガ・瓦・タイル・チェック柄)
```

- `pixel` は範囲外でエラー。それ以外の図形はキャンバス外部分をクリップ(はみ出してもエラーにならない)。
- `rect` は既定で1px枠線、`--fill` で塗りつぶし。`rect` / `polygon` / `ellipse` の `--stroke` は輪郭だけ別色にし、
  `--fill` と併用すると内側(輪郭を除く)を `--color`、輪郭を `--stroke` で1操作で描く。幅・高さ2以下の `rect` は内側が無い。
- **対称描画**: `outline` 以外の描画コマンドと `fill` は `--mirror-x [軸]` / `--mirror-y [軸]` で軸の反対側へ鏡写しを
  描き足す(両方指定で4箇所)。軸を省略するとキャンバス中央(幅64なら 31.5)、数値はピクセル中心を整数とする軸の座標で
  0.5刻み(`--mirror-x 31` は x=31 の列が軸)。描いた結果をそのまま写すので、`text` は鏡文字、`gradient` は色の並びも反転する。
  軸をまたいで本体と鏡写しが重なるピクセルは本体の色が優先され、`--blend` も1回だけ掛かる。`fill` は鏡像の開始点からもう一度
  塗る(開始点がキャンバス外なら `warnings`)。undo は1回で両側とも戻り、応答の `mirror` に解決した軸が入る。
  batch / MCP では `"mirror_x": true`(中央)/ `31.5` / `"center"` を受け付ける。
- **描く範囲の制限**: `outline` 以外の描画コマンドと `fill` は `--mask-layer <レイヤー>` で、そのレイヤーの不透明な画素(半透明を含む)の
  上だけに描く。影・光・模様を、輪郭からはみ出す大まかな図形のまま置ける。アクティブレイヤー自身も指定でき、非表示のレイヤーも使える。
  判定は描く前の状態で行い、鏡写しにも効く。応答の `masked_pixels` はマスクの外で描かなかった画素数。図形全体が外なら `warnings` に出る。
  陰影を別レイヤーに描くときは `layer add --name shade` の後に `--mask-layer body` とする。`fill` では塗る範囲そのものを制限し、
  開始点がマスクの外ならエラー(空のレイヤーで `fill --mask-layer body` とすると、body と同じ形を塗れる)。`draw scatter` でも使える。
- `fill` の拡張:
  - `--boundary-layer`(複数可)は、そのレイヤーで色がある画素を壁にする。半透明の画素も壁で、レイヤーが非表示でも使える。
    壁の上から塗り始めるとエラー。
  - `--grow N` は塗った範囲を斜めも含めて N ピクセル(0〜64)広げ、半透明の縁やぼけた縁に残る隙間を埋める。
    `--boundary-layer` があるときは壁の下だけへ広がり、線を越えない。線の両側を別の色で塗るなら、線の太さの半分までにする。
    `--boundary-layer` がないときは隣の画素を上書きするので、同じレイヤーの線も N ピクセル細る。
  - `--tolerance` は開始点の色に近い色まで塗る。値は RGBA の差の二乗和の平方根(白と `#e0e0e0` で約54、白と黒で約442)。
  - 応答の `filled` に、広げる前の範囲の画素数・`bbox`・端に触れた辺 `touches_edge` が入る。`--boundary-layer` か `--region` を
    指定して端に触れたときは、輪郭に隙間がある疑いとして `warnings` にも出る。囲みのはずなら `undo` して隙間を塞ぐ。
- 座標の整数値はピクセル中心を指す。`polygon` / `curve` の頂点は小数も可。
- `line --width N`(N>=2)は幅 N の帯を塗る。端点は角で、始点・終点ピクセルまで。偶数幅は中心線の上/左へ寄る。
  `--dash on,off` はピクセル単位の破線(`line` / `curve` 共通)。
- `line` / `curve` の `--width-start A --width-end B` は、太さが始点の A から終点の B へ経路の長さに比例して変わる帯を塗る
  (各 0〜256 で `4.4` のような小数も可、省略した側は `--width`。両方 0 はエラー)。1px より細い部分も太さ1の線でつながる。`--width-end 0` で先端が尖る。
  描くのはピクセル単位なので、小数の差は斜めや曲がった線の輪郭と、太さが切り替わる位置に出る(水平・垂直な線では変わらないこともある)。
  太さが一定の線を小数にするには、両方に同じ値を渡す(`--width` は整数のみ)。
  `--cap-start` / `--cap-end` は端の形で、`flat`(既定。端点のピクセルまで)/ `round`(端点を中心とする半円)/
  `pointed`(太さの半分だけ外へ伸びる三角形)。`round` と `pointed` は端点の外側へ伸びる。太さが一定の線にも使える。
  いずれも `--dash` とは併用できない。
- `ellipse` は外接矩形で指定する(中心+半径の半ピクセル問題を避けるため)。ピクセル中心が楕円内のものを塗るので
  偶数幅でも左右対称。既定は1px輪郭、`--fill` で内部も塗り、`--stroke` で輪郭だけ別色にする(輪郭+fill の2段は不要)。
- `polygon --fill` は辺上のピクセルも塗る(`"0,0 4,0 4,4 0,4"` は `rect` と同じ 5x5)。自己交差時の塗りは
  `--rule evenodd`(既定。重なりは穴)/ `nonzero`(重なりも塗る)。
- `polygon --smooth` は、頂点を順に通る滑らかな閉曲線を描く(`curve` の `--points` は通らない制御点を含むが、こちらはすべて通過点)。
  果物・顔・雲・葉など、4〜12点ほどで丸みのある形を作り、点を動かして直す。`--fill` / `--stroke` / `--rule` は多角形と同じ。
  同じ点を2回続けて書くと、そこは角のまま残る(葉の先など。例: `"2,8 2,8 10,3 18,8 18,8 10,13"`)。隣り合う角どうしは直線で結ぶ。
  末尾に先頭と同じ点を書いても1つの点として扱う。曲線は点の外側へ少し膨らむことがある。
- `curve` の太さ1は L 字の角を除いた(pixel perfect)8連結の線になる。
- `text` は内蔵ビットマップフォント(既定 5x7、極小の 3x5)。使える文字は ASCII の数字・英大文字・
  `!?.,:;+-=/%()#*<>'"_` と空白で、英小文字は大文字の字形、改行で次の行。それ以外(日本語など)は `INVALID_ARGUMENT`。
  `--scale` は字形の整数倍(3x5 の 2 倍は小さいアイコン向けの太字代わり)、`--spacing` は倍率前の字間・行間。
  応答の `width` / `height` は文字列の外接寸法(中央寄せの計算に使う)。日本語ラベルは表示側(Godot の Label 等)で付ける。
- `gradient` は矩形を置換で塗る。`--axis v`(既定)は上が from、`h` は左が from。既定は RGBA の線形補間で、
  中間色を作るので palette `locked` では `PALETTE_VIOLATION`(`limited` は警告)。`--dither bayer4` は 4x4 Bayer 行列で
  from / to の2色だけを並べて濃度を表す(locked でも使える。模様はキャンバス絶対座標で揃う)。
- `draw grid` は1文字=1ピクセル。行は改行(シェルでは2文字の `\n` でも可)で区切り、`--legend` は文字→色の JSON
  (パレット名 / `#RRGGBB(AA)` / `transparent`、`null` は描かない)。凡例に無い空白は描かない。それ以外の未定義文字は
  何も描かずに `INVALID_ARGUMENT`(行・列の位置付き)。キャンバス外はクリップ。undo は1回で全体が戻る。
  batch / MCP では `legend` に JSON オブジェクトをそのまま渡す。口・目・装飾など `draw pixel` の列挙になる細部向け。
  `--mirror-x` / `--mirror-y` で片側だけ書いたグリッドを対称にできる(写るのは描いた・消したピクセルだけで、空白と `null` の位置の下地は
  反対側でもそのまま残る)。
- `draw scatter` は `--stamp`(`draw grid` の map と同じ形式。最大 64x64)を散らす。1操作・undo 1回で、応答は `placed`(置いた数)と
  `requested` など件数だけ。`draw pixel` / `draw polygon` を何百回も並べる代わりに使う。
  - 量は `--count`(個数。最大10万)か `--density`(スタンプの面積の合計 ÷ 対象の面積)のどちらか。重なるので density 1 でも塗り切らない。
    `--spacing` は中心どうしの最小距離。空きがなくなると、置けた数で止めて警告を返す。
  - `--stamp` を複数渡すと乱数で選ぶ。大きさのばらつきは大小の型を渡して作る(拡大・任意角度の回転はドットが崩れるので無い)。
    `--flip-x` / `--flip-y` / `--rotate`(90度単位)は向きをランダムに混ぜる。草のように上下がある型では `--flip-x` だけにする。
  - 凡例の色を `"leaf|leaf_dark"` と `|` で区切るとスタンプごとに1色を選ぶ。複数の文字に同じ数の色を並べると組で選ばれる
    (`"#": "red|blue"`, `"o": "dark_red|dark_blue"` なら赤には暗い赤)。数が違うと `INVALID_ARGUMENT`。
  - `--region` と `--mask-layer`(そのレイヤーの不透明部分)の外には1画素も描かない。境界にかかるスタンプは途中で切れる。
    輪郭から葉をはみ出させたいときは、マスクを付けずに `--region` だけで散らす。
  - 同じ `--seed`(既定 0)なら同じ結果。`--seed` だけ変えれば別の散らばり方、スタンプや色だけ変えれば `--count` 指定なら配置はそのまま。
    葉は別レイヤーに描き、`undo` とシード変更で見比べると調整しやすい。
  - `--grid 横,縦` を付けると乱数で散らさず、その間隔で格子状に敷き詰める(`--count` / `--density` / `--spacing` とは併用不可)。
    間隔を型と同じ大きさにすると隙間なく並び、大きくすると隙間が空き、小さくすると重なる(下の段・右の升目が上)。
    `--row-shift N` は段ごとに右へ N ずつずらす(横の間隔の半分でレンガ・瓦、1 などの小さい値で斜めの柄)。
  - 格子はキャンバスの座標 `--origin`(既定 0,0)に揃う。範囲を分けて塗っても模様がつながる。型や色を複数渡すと升目ごとに選び、
    同じ `--seed` なら同じ升目には同じものが出る。何も描かない型(`.` を `null` にして `--stamp .` など)を混ぜると、ところどころ空く。`placed` は範囲に1画素以上入った数で、`requested` は付かない。
  - 樹皮のような縦筋は、型の中で筋の上下の位置をずらしておくと、格子でも段の境目が横縞に見えにくい。より不規則にしたいときは
    格子を使わず、縦長の型を `--density` と `--spacing` で散らす。
- `outline` は対象レイヤー(既定はアクティブ)の alpha>0 の部分に4近傍(`--corners` で8近傍)で接する透明ピクセルを塗る。
  外側へ広がるので、同じレイヤーへ繰り返すと太り続ける(冪等ではない)。縁の半分以上が既に同じ色なら、描いたうえで
  `warnings` に重ねがけの疑いを返す。意図していなければ `undo` する。

### region(アクティブレイヤー対象)

```sh
dotwright region copy --x 0 --y 0 --width 8 --height 8 --to-x 16 --to-y 0
dotwright region move --x 0 --y 0 --width 8 --height 8 --to-x 16 --to-y 0   # 移動元は透明化
dotwright region mirror --axis h [--x --y --width --height]    # h=左右反転 v=上下反転。領域省略=全体
dotwright region recolor --from-color "#ff0000" --to-color "#aa0000" [--x --y --width --height]
dotwright region rotate --degrees 90 [--x --y --width --height]   # 時計回り 90/180/270
dotwright region scale --x 0 --y 0 --width 8 --height 8 \
    --to-x 16 --to-y 0 --to-width 4 --to-height 4   # nearest neighbor拡縮。移動元は保持
dotwright region warp --x 40 --y 22 --radius 12 --dx 3 --dy -2 [--falloff smooth|linear]   # 円の中の絵をつまんで動かす
```

- region系は移動元・移動先とも**矩形全体がキャンバス内**でなければ `OUT_OF_BOUNDS`(部分クリップしない)。
- `recolor` は RGBA 完全一致のみ置換。`--from-color transparent` で透明部の塗り込みも可能。
- `mirror` / `recolor` / `rotate` の領域指定は4引数すべて指定するか、すべて省略(=レイヤー全体)。
- `rotate` の90/270度は幅高さが入れ替わる。回転結果は元矩形の**左上起点**に置かれ、
  キャンバスに収まらなければ `OUT_OF_BOUNDS`。元矩形の残りは透明化される。
- `scale` は任意サイズへのnearest neighbor拡縮。**移動元は残る**(copy型)ので、
  不要なら `region move` や `draw rect --color transparent --fill` で消す。
  宛先 `(to-x, to-y)` + `to-width`×`to-height` が収まらなければ `OUT_OF_BOUNDS`。

- `warp` は描いた後の輪郭を局所的に直す。中心 `(x, y)` にある絵が `(dx, dy)` だけ動き、円の縁へ向かって移動量が減る。
  円の外は変わらない。輪郭の上に中心を置き、外向きに動かすと膨らみ、内向きに動かすとへこむ。内側の模様と陰影も一緒に動く。
  - 移動距離は半径の半分まで(絵の折り重なりを防ぐ)。超えると `INVALID_ARGUMENT`。半径を広げるか、中心をずらしながら分ける。
  - 色は元の絵のものだけを使い、中間色は作らない(palette locked でも使える)。キャンバスの外から引き込む所は端の色が延びる。
  - 動かす先の側は絵が縮むので、幅1pxの線や点は途切れることがある。輪郭線は変形の後に描く。
  - 対象はアクティブレイヤーだけ。線画と色を分けているときは、レイヤーを切り替えて同じ引数で繰り返す。

### 名前付きregion(semantic region)

意味的領域(頭・体など)を名前付きbboxとして登録し、以後は座標の代わりに名前で参照する。

```sh
dotwright region define --name head --x 8 --y 2 --width 12 --height 10   # 同名は上書き
dotwright region list
dotwright region undefine --name head
```

登録後は region系操作と観察系コマンドの `--region <name>` で参照できる:

```sh
dotwright region recolor --region head --from-color "#ff0000" --to-color "#cc3333"
dotwright region move --region head --to-x 10 --to-y 2
dotwright analyze --region head          # 統計をregion内に限定
dotwright diff --from cp --region head   # region内の変更だけ数える
dotwright preview --output head.png --region head [--grid]   # regionを切り抜き
```

- 登録しなくても `--region 8,2,12,10`(`x,y,width,height`)のように座標をその場で渡せる。
  同じ綴りの登録名があればそちらが優先。キャンバスに収まらなければ `OUT_OF_BOUNDS`。
- `--region` と座標指定(`--x` 等)の併用はエラー。`copy` / `move` はどちらか一方が必須。
- **bboxは静的**: `region move` などでピクセルを動かしても登録済みbboxは追従しない。
  動かした後は `region define` で再登録する。
- 登録・削除は undo 履歴に乗らず、checkpoint restore でも変化しない(checkpointと同じメタデータ扱い)。
- 自動認識は行わない。領域の同定と登録は常にエージェント側の責任。

### 観察・取得

```sh
dotwright get pixel --x 3 --y 4 [--layer body]    # layer省略時は可視レイヤーの合成結果
dotwright get grid [--region head | --x 20 --y 20 --width 16 --height 12] [--layer body] [--legend '{"o": "outline"}'] [--hex]
    # 領域を文字グリッドで返す(省略時はキャンバス全体。最大16384セル)
dotwright analyze [--layer body] [--region head] [--top-colors 16] [--fields non_transparent_bbox,symmetry]
    # --fields: 応答を指定フィールドだけに絞る(カンマ区切り・繰り返し可。未知の名前は有効な名前付きで INVALID_ARGUMENT)
    # --background auto|<color>: 画像の外周に接するその色の連結領域を透明扱いにして集計する
    #   (auto は四隅のうち3つ以上が同じ不透明色ならその色。揃わなければ INVALID_ARGUMENT)
    # --exclude-layer background: 指定レイヤーを合成から外して集計する(複数指定可。--layer とは併用不可)
    # --bands: 周波数帯域比 frequency_bands も計算する(--fields frequency_bands でも可)
    # --lines: 線の質 lines も調べる。--line-color <color> でその色の線だけに絞る(--lines は省略可)
    # --guide: 絵の代わりに参照ガイドを分析する(--layer / --exclude-layer とは併用不可)
dotwright diff --from <checkpoint> [--to <checkpoint>] [--region head] [--output diff.png] [--scale <n>]
dotwright export --output final.png [--scale 8]           # 既定scale=1
dotwright compact --output share.paint [--drop palette,definitions] [--flatten] [--force]   # 配布用の小さい .paint(下記)
dotwright preview --output preview.png [--region head | --region 8,2,12,10] [--scale <n>] [--grid] [--guide] [--landmarks] [--landmark-line top:chin] [--onion]
    # 既定scale=長辺256px以上になる最小整数倍率
    # --grid: ピクセル境界線+座標ラベルを焼き込む(既定scaleは最低8)
    # --region: 指定した矩形に切り抜き(--gridのラベルは絶対座標のまま)
    # --layer body: そのレイヤーだけを表示(非表示でも可。不透明度は掛けない)
    # --exclude-layer background: 指定レイヤーを合成から外す(複数指定可。--layer とは併用不可)
    # --guide: 参照ガイドを半透明で重ねる(下の「参照ガイド」)
    # --onion: 前後フレームの動いた画素を染めて重ねる(下の「動きの確認」)
    # --landmarks / --landmark-line: ランドマークの印と補助線を重ねる(下の「ランドマークと比率」)
    # 評価用の変換(表示だけでファイルは変わらない。併用可):
    #   --flip [h|v]: 左右(既定)/ 上下に反転。--grid の座標ラベルは元の座標のままなので、そのまま修正箇所の指定に使える
    #   --grayscale: 明暗だけにする(BT.601 輝度)
    #   --blur 1.5: ガウスぼかし(標準偏差。キャンバスのピクセル単位。切り抜く前に掛ける)
    #   --downscale 4: 4x4 ごとに平均して縮小し、その結果を拡大表示する(--max-side / --grid とは併用不可)
    # --background "#282c34": 透明部をその色で埋める(UI の背景色上での見え方の確認。--grid と併用可)
    # --max-side 640: 長辺を 640px 以下に収める。大判(背景など)は整数分の1へ平均縮小(応答の downscale)、
    #   小さい素材は収まる最大の整数倍で拡大。--scale / --grid とは併用不可。export には影響しない
dotwright montage --files "art/icons/pitch/*.paint" "art/icons/trait/*.png" --output sheet.png \
    [--scale 4] [--with-1x] [--columns 8] [--padding 8] [--background "#282c34"]
```

- `montage` は複数の `.paint`(可視レイヤーの合成結果)/ `.png` を格子状に並べた一覧画像を出す観察系コマンド。
  `--files` は `*` / `?` を含むパターン可で、パターンごとに名前順・パターンの指定順に並ぶ(一致なしは `INVALID_ARGUMENT`)。
  セルは最大の幅・高さに揃え、各画像はセル左上に置く。`--with-1x` で拡大行の下に等倍の行を添える。
  `--file` のプロジェクトは読まず、操作ログにも記録しない。

- `compact` は、完成した `.paint` を渡すための小さいコピーを書き出す。元のファイルは変わらず、見えている絵・フレーム数・表示時間も同じ。
  - 履歴・チェックポイント・参照ガイドは常に落ちる。ほかは残り、`--drop` に挙げた物だけ落ちる:
    `palette` / `regions` / `definitions` / `landmarks` / `perspective` / `hidden-layers` / `depth`(コンマ区切り)。
  - 非表示レイヤーも既定で残るので、下描きを渡したくないときは `--drop hidden-layers` を付ける。残っていれば `warnings` に名前が出る。
  - `--flatten` はフレームごとに1枚のレイヤー(`flattened`)へ統合する。最も小さくなるが、レイヤー単位の編集はできなくなる。
  - 出力先に既存のファイルがあれば `--force` が必要。編集中のファイル自身には書き出せない。
  - 応答の `input_bytes` / `output_bytes` が元と書き出し後のサイズ、`dropped` が落とした件数。batch では使えない。

`get grid` の data は `rows`(1行1文字列)、`legend`(文字→色。そのまま `draw grid --legend` に渡せる)、
`colors`(文字ごとの色・`palette_name`・出現数)と、対象の `x` / `y` / `width` / `height`。透明は `.`、
それ以外は出現数の多い色から、パレット名の頭文字(空いていれば)か記号・英数字を割り当てる。`--legend` で文字を固定できる。
`rows` を改行で連結した文字列と `legend` を `draw grid` に渡すと同じ絵が再現される。
`legend` はパレットにある色をパレット名で書くので、パレットの無い別のキャンバスへ移すときは `--hex`
(色を `#RRGGBBAA` で書く。文字の割り当てと `rows` は変わらない)で書き出す。

`analyze` の data(画像を見ずに状態を把握するための構造化情報):

```json
{
  "canvas": { "width": 32, "height": 32 },
  "target": "composite",
  "active_layer": "body",
  "layers": [ { "name": "body", "visible": true, "semantic_tag": "character_body", "..." : "..." } ],
  "regions": [ { "name": "head", "x": 8, "y": 2, "width": 12, "height": 10 } ],
  "non_transparent_bbox": { "x": 5, "y": 3, "width": 22, "height": 26 },
  "transparent_ratio": 0.43,
  "color_count": 12,
  "color_distribution": [ { "color": "#00ff00ff", "count": 120, "palette_name": "green", "palette_index": 0 } ],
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
  ],
  "clusters": {
    "isolated_pixels": 2, "median_size": 14,
    "size_distribution": [ { "min_size": 1, "max_size": 1, "clusters": 2, "pixels": 2 }, "..." ]
  },
  "frequency_bands": {
    "low": { "ratio": 0.61, "rms": 38.2 }, "mid": { "ratio": 0.17, "rms": 20.1 },
    "high": { "ratio": 0.12, "rms": 16.9 }, "ultra_high": { "ratio": 0.10, "rms": 15.4 }
  },
  "lines": {
    "color": "#000000ff",
    "doubles": {
      "candidates": 15, "chains": 4, "longest_chain": 12,
      "length_distribution": [ { "min_length": 1, "max_length": 1, "chains": 3, "pixels": 3 }, "..." ],
      "top_chains": [ { "color": "#000000ff", "length": 12, "bbox": { "x": 8, "y": 4, "width": 7, "height": 7 } }, "..." ]
    },
    "jaggies": {
      "staircases": 6, "uneven_staircases": 1, "uneven_steps": 2,
      "top_staircases": [ { "color": "#000000ff", "axis": "horizontal", "uneven_steps": 2, "step_count": 4, "steps": [3, 2, 4, 3],
                            "bbox": { "x": 2, "y": 20, "width": 18, "height": 6 } } ]
    }
  }
}
```

- 不透明な背景を塗った絵は bbox が全面・対称度が常に 1.0 になり情報が無い。`--background auto` か
  `--exclude-layer <背景レイヤー>` で主題だけを集計する。指定時は応答に `background`
  (`color` / `source` / `excluded_pixels`)/ `excluded_layers` が付く。背景色の除外は外周からの連結領域だけなので、
  主題の内側にある同色(白背景に白目など)は残る。
- 全透明なら `non_transparent_bbox` は `null`。色分布は透明を除き出現数降順で上位N件(既定16)。
- `edges.outline_pixels` = 透明に接する不透明ピクセル数(シルエット輪郭)、
  `edges.color_boundary_pixels` = 異なる色に接する不透明ピクセル数(色境界、ディテール量の指標)。
- `symmetry` は不透明領域bboxの中心軸基準の対称度(0〜1)。`silhouette` が高く `color` が低ければ
  「形は対称だが配色が非対称」。全透明なら `null`。
- `dominant_regions` は同色4連結の塊をピクセル数降順で上位5件(総数は `dominant_region_count`)。
  「帽子の赤い塊」のような局所参照や、意図しない飛び地の検出に使える。
- `clusters` は同色4連結の塊の統計。`isolated_pixels` は周囲8画素に同じ色がない画素(ノイズやゴミの疑い。
  1px 幅の斜め線は数えない)、`size_distribution` は大きさの区間(1 / 2-4 / 5-16 / 17-64 / 65-256 / 257-)ごとの塊の数と画素数。
- `frequency_bands`(`--bands` 指定時)は明るさの変化を細かさで4つに分けた割合 `ratio`(合計1)と振れ幅 `rms`(輝度 0〜255)。
  境目は約 5 / 11 / 21 画素周期で固定。`ultra_high` はドット単位の細部やノイズ、`low` は大きな明暗の塊。
  透明部分は計算に入らないので輪郭の段差は混ざらない。単色なら `ratio` は `null`。平坦な絵ではわずかなゴミでも
  `ultra_high` の割合が大きくなるので、`rms` と合わせて読む。厳密な定義は design.md §3.4。
- 見本と比べるときは `analyze --guide --bands` と `analyze --bands` を並べる。見本は絵と同じ解像度へ写してから測るので、
  定義も解像度も揃う。見本を縮小したときの中間色は塊を細かくするので、`clusters` と `color_count` は直接比べない。
  絵に不透明な背景があるなら `--exclude-layer` / `--background` で両方の条件を揃える。
- `lines`(`--lines` / `--line-color` 指定時)は同じ色が1画素幅でつながる線だけを調べる。2画素以上の太さの線や、
  塗りの縁そのものは対象外。模様の多い絵では `--line-color` で輪郭の色に絞る。
  - `doubles`: L字の角の画素(候補)。個数より連なりの長さを見る。長い連なりは斜めの線が太った階段になっている疑い、
    長さ1の候補は矩形の角や先端など意図した形のことが多い。緩い傾きの線では、太っていても段差ごとに長さ2で分かれる。
    `outline` は既定で角の埋まらない輪郭、`--corners` 付きで角の埋まった輪郭を描く。`outline` の重ねがけでも太った階段になる。
  - `jaggies`: 段の長さが 3,2,3 や 2,5,2 のように前後の両方より長い(短い)箇所を `uneven_steps` に数える。
    `steps` は両端を除く段の長さ(32段を超える線では最初の乱れの直前から32段)。一定の直線と、長さが単調に変わる曲線は 0。S字の曲がり目は 1 と数えることがある。
- `--region` 指定時は統計がregion内に限定され、`region` フィールドに対象のbboxが入る
  (`non_transparent_bbox` や `dominant_regions` のbboxはキャンバス絶対座標のまま)。

`diff` の data(checkpoint `--from` と、現在または `--to` の checkpoint の合成結果の比較):

```json
{
  "from": "before-shading",
  "changed_pixels": 34, "added_pixels": 20, "removed_pixels": 14, "recolored_pixels": 0,
  "bbox": { "x": 10, "y": 5, "width": 8, "height": 12 },
  "layers": [
    { "name": "body", "status": "modified", "changed_pixels": 34, "added_pixels": 20, "removed_pixels": 14,
      "recolored_pixels": 0, "bbox": { "x": 10, "y": 5, "width": 8, "height": 12 }, "opacity": [255, 200] }
  ]
}
```

- `layers` は変更のあったレイヤーだけ(`status` は `added` / `removed` / `modified`)。生の画素の比較なので、
  非表示レイヤーや隠れた部分の変更も数える。表示状態・不透明度が変わると `visible` / `opacity` に [変更前, 変更後] が付く。
- `added` = 透明→不透明、`removed` = 不透明→透明、`recolored` = 不透明同士の色変化。
- `--output` 指定で差分可視化PNGも生成: 不変=減光グレー、added=緑、removed=赤、recolored=黄。

### 深度(--depth-buffer / --depth)

クォータービューの街のように物が重なる場面では、深度付きレイヤーに描くと、描く順番によらず手前の画素が残る。
画素ごとに比べるので、奥行きのある建物と車の前後も、面を切り分けずに正しく出る。

```sh
dotwright layer add --name scene --depth-buffer
dotwright draw polygon --points "48,36 112,68 112,44 48,12" --fill --color wall --depth "48,36,4 112,68,12 48,12,4"
dotwright draw polygon --points "60,30 66,33 66,24 60,21" --fill --color window --depth "48,36,4 112,68,12 48,12,4"   # 壁と同じ値
dotwright draw ellipse --x 48 --y 30 --width 17 --height 17 --fill --color leaf --depth 9     # 木・人などは一定値でよい
dotwright preview --depth --output depth.png      # 深度の表示。手前ほど明るく、描かれていない画素は透明
dotwright layer depth-reset --name scene [--region 0,0,32,32]   # 深度だけを戻す(色は残る)
dotwright layer depth-remove --name scene         # 描き終えたら通常のレイヤーにして仕上げる
```

- 深度は**大きいほど手前**。保存済みの深度以上の画素だけが書かれ、同じ深度なら後から描いた方が勝つ。
- `--depth` は一定値か、平面を決める3点 `"x,y,深度 x,y,深度 x,y,深度"`(画面座標)。図形の頂点と一致させる必要はなく、
  平面は3点の外側にも延びる。傾いた壁・床・屋根は3点、正面を向いた物は一定値で指定する。
- **壁に付く物(窓・扉・看板)には、壁と同じ `--depth` をそのまま渡し、壁の後に描く**。別の3点から計算した深度は
  丸めで少しずれ、窓が点々と欠ける。
- 地面の座標が X・Y の 2:1 の平行投影なら、深度は `X + Y`(画面の手前へ進むほど大きい値)でよい。地面は接する物と
  深度が並ぶので、少し(`0.5` など)奥にする。
- 2つの面が接する稜線では、半画素のずれでどちらの面の色も出て、点々に見えることがある。片方の深度を少し足すと揃う
  (上の投影で X・Y の1単位が縦4画素なら、屋根に `+0.2`)。
- 深度付きレイヤーでは `draw.*` / `fill` / `stamp` / `place` に `--depth` が必須で、ほかのレイヤーでは使えない。色と深度が食い違う
  `region copy|move|mirror|rotate|scale|warp`・`outline`・透明色での描画・そのレイヤーへの `merge` はエラーになる
  (`region recolor` と `quantize` は使える)。必要なら `depth-remove` の後に行う。
- 半透明の色は、手前の物に隠れるが、深度は変えない。後から奥の物を描くと上書きされるので、ガラスや影は最後に `--blend` で描く。
- 応答の `hidden_pixels` は隠れて描かれなかった画素数、`depth_changed_pixels` は深度が変わった画素数。
  `analyze --layer scene` の `depth` に深度の範囲、`get pixel --layer scene` に画素の深度が入る。
- `--mirror-x` / `--mirror-y` では深度も鏡写しになる(`fill` の対称描画は一定値だけ)。
- 定義(下の節)の中でも `depth` を使える。座標は定義の左上が `0,0`。`place --depth <値>` で全体をずらすと、同じ建物を奥行きを変えて
  並べられる。1つでも `depth` を使う定義では、中の描画すべてに必要になる。`depth` を使わない定義は1枚の絵として、一定値か平面で置く。
- レイヤーどうしは従来どおり重ね順で合成され、深度は比べない。前後を比べたい物は同じレイヤーに描く。
- 深度は `.paint` に保存され、undo・checkpoint で色と一緒に戻る。`export` は色だけを出す。この機能より前の版で保存し直すと深度は失われる。
- batch / MCP では `"depth": 5` のように数値でも渡せる。操作名は `layer.depth_reset` / `layer.depth_remove`。

### 定義と配置(define / place)

操作列に名前とパラメータを付けて登録し、値を変えながら何度でも描く。目・窓・リボンなどの部品、模様、フラクタルに使う。

```sh
dotwright define --input tri.json                  # 登録(同じ名前は置き換え)
dotwright place --name tri --x 0 --y 0 [--params '{"n": 6}'] [--flip-x] [--flip-y] [--blend]
dotwright definitions [--name tri]                 # 一覧。--name で全内容を define に渡せる形で返す
dotwright undefine --name tri
```

`tri.json`(シェルピンスキーの三角形。深さは `n` だけで変わる):

```json
{ "name": "tri", "width": "{s}", "height": "{s}", "params": { "s": 256, "n": 6 },
  "operations": [
    { "when": "n == 0", "command": "draw.polygon",
      "args": { "points": "0,{s-1} {s/2},0 {s-1},{s-1}", "color": "#3366cc", "fill": true } },
    { "when": "n > 0", "command": "place",
      "args": { "name": "tri", "x": "{s/4}", "y": 0, "params": { "s": "{s/2}", "n": "{n-1}" } } },
    { "when": "n > 0", "command": "place",
      "args": { "name": "tri", "x": 0, "y": "{s/2}", "params": { "s": "{s/2}", "n": "{n-1}" } } },
    { "when": "n > 0", "command": "place",
      "args": { "name": "tri", "x": "{s/2}", "y": "{s/2}", "params": { "s": "{s/2}", "n": "{n-1}" } } }
  ] }
```

- 定義は `width` × `height` の透明なキャンバスに描かれ、その左上を `--x` / `--y` に合わせてアクティブレイヤーへ貼られる。
  定義の中の座標はその左上が `0,0`。範囲の外には描かれず、透明なままの画素は元の絵を変えない。反転もこの範囲の中で行う。
- **配置した時点で通常のピクセルになる**。定義を直しても配置済みの絵は変わらないので、反映するには undo などで戻して配置し直す。
  定義は `.paint` に保存され、`perspective` と同じく undo・checkpoint・export の対象外。
- `params` は名前と既定値(数値・文字列・真偽値)。配置のときに既定値と同じ型の値で上書きできる。
- 引数の文字列の中の `{式}` は配置のときに計算される。使えるのは数値・パラメータ・`+ - * / %`・比較・`&& || !`・括弧・
  `floor` `ceil` `round` `abs` `min` `max`。文字列全体が1つの `{式}` なら数値として渡る。波括弧そのものは `{{` `}}` と書く。
- 整数が要る引数(`x` や `width` など)で端数が出るとエラーになる。`floor` などで丸める。
- `when` を付けた操作は、その条件が成り立つときだけ実行される(波括弧は付けない)。自分自身を `place` すると再帰になる。
- 大きさはパラメータで渡して描き直す。描いた絵を拡大するわけではないので、ドットの大きさは揃ったままになる。
- 定義の中で使えるのは `draw.*` / `fill` / `outline` / `region.copy|move|mirror|recolor|rotate|scale` / `quantize` / `stamp` / `place`。
  元の絵・レイヤー・名前付き region は参照できない。パレットの色名は使える。
- `space`(パース)は、配置する場所によらず元のキャンバスの同じ位置に写る。窓の列などは、キャンバスと同じ大きさの定義に奥行きを
  パラメータで渡し、`--x 0 --y 0` に配置する。反転とは併用できない。
- 上限: 入れ子は 64 段、1回の配置で 100,000 操作。超えると何も描かずに `INVALID_ARGUMENT`。
- 応答は、展開した操作を並べずに `changed_pixels` / `placements`(入れ子を含む配置の数)/ `operations`(実行した操作の数)を返す。

### パース補助(perspective)

消失点を登録しておき、奥行きのある座標で壁・窓・道路を描く。画面の座標だけを計算することもできる。

```sh
dotwright perspective set --horizon 40 --vp 64 --origin 20,90 [--distance 60]   # 一点透視(正面から見た街路)
dotwright perspective set --horizon 40 --vp -30 --vp2 220 --origin 60,100       # 二点透視(建物を角から見た構図)
dotwright perspective info
dotwright perspective clear
dotwright draw polygon --space "0,0,0 0,40,0 0,40,30 0,0,30" --color brick --fill   # 奥へ伸びる壁を直接描く
dotwright draw line --space "0,40,0 0,40,30" --color black [--width 2]               # 3点以上は折れ線
dotwright perspective project --points "0,0,0 0,40,0 0,40,30 0,0,30"   # 空間 → 画面(描かずに計算だけ)
dotwright perspective locate --points "35,70" [--x 0 | --y 0 | --z 10] # 画面 → 空間(省略時は地面の上)
```

- 空間の座標は `横,高さ,奥行き`。`--origin` の点(地面の上)が `0,0,0` で、そこでの1画素が長さの単位。高さは上が正、奥行きは奥が正。
- `--space` は `--points`(線では `--x1` など)の代わりに指定し、塗り・縁取り・破線などの指定はそのまま使える。線の太さは画面上の
  画素数で、奥でも細くならない。奥ほど細くしたい柱などは多角形で描く。奥のものから手前へ順に描くと、重なりが正しくなる。
- 奥行きは実際の距離。同じ間隔で並べた窓や街灯は、奥ほど詰まって写る。
- 一点透視: 横は右が正。`--distance` だけ奥へ進むと大きさが半分になる(省略時はキャンバスの幅。小さいほど遠近が強い)。
- 二点透視: `--origin` は建物の手前の角にするとよい。奥行きは `--vp` へ、横は `--vp2` へ向かう(どちらも正が奥)。2方向が直角で
  縮尺も揃うように計算するので、2つの消失点はキャンバスの中央をはさんで反対側に置く。`--distance` は自動で決まる。縦の線は常に垂直。
- `project` の data: `points`(`x` / `y`、丸めた `pixel`、大きさの倍率 `scale`、キャンバス内か `inside`)と `polygon`。
  `polygon` は `draw polygon --points` にそのまま渡せ、`--space` で描いた場合と同じ画素になる。線の太さや人物の背丈は `scale` を掛けて決める。
- 手前の壁や道路を画面の外まで伸ばすには奥行きを負にする。視点より後ろになる点は `INVALID_ARGUMENT`。
- `locate` は画面の点がどの奥行き・位置かを調べる。1点だけでは決まらないので、地面(既定)か `--x` の壁、`--y` の高さ、`--z` の奥行きの面を決めて求める。
- 登録は `.paint` に1つだけ保存される。`export` / `checkpoint` に影響せず、undo でも変わらない。`info` にも載る。
- batch では `perspective.set` / `perspective.clear` と、`draw.polygon` / `draw.line` の `space` が使える。登録と描画を1回にまとめられる。
  `project` / `locate` は結果を後続の操作へ渡せないので使えない。

### 参照ガイド(guide)

見本の画像を下絵として `.paint` に埋め込み、重ねて見る・差を測る。

```sh
dotwright guide set --input ref.png [--x 0 --y 0] [--scale 0.25] [--opacity 128] [--background auto]
dotwright guide adjust [--x 2] [--y -1] [--scale 0.3] [--opacity 96]   # 指定した項目だけ変える
dotwright guide info
dotwright guide clear
dotwright preview --output over.png --guide [--region 8,2,12,10] [--grid]
dotwright guide diff [--mode silhouette|heatmap] [--region head] [--layer body | --exclude-layer background] \
    [--output gd.png] [--scale <n>]
```

- `--scale` は元画像に対する倍率(小数可)。省略時はキャンバスに収まる最大倍率で中央に置く。`--x` / `--y` は画像の左上。
- ガイドはレイヤーではない: `export` / `analyze` / `diff` / `checkpoint` に影響せず、undo でも変わらない。
- 画像は埋め込むので元ファイルは不要になる。長辺が 1024px(キャンバスの方が大きければその長辺)を超える画像は
  整数分の1へ縮小して持つ(`reduction`)。`x` / `y` / `scale` の意味は変わらない。
- `guide diff` の data: `silhouette`(`overlap_pixels` / `canvas_only_pixels`=はみ出し / `guide_only_pixels`=描き足りない /
  `iou` / `canvas_bbox` / `guide_bbox`)と `color`(両方が塗られた画素の色の差。0=同色〜1=白と黒。`mean_error` / `max_error`)。
- 画像の色: `silhouette` は 灰=重なり・赤=はみ出し・青=描き足りない。`heatmap` は 黒(同色)→赤→黄→白(最大)、片方だけの所はマゼンタ。
- **背景が不透明だと形の比較にならない**(応答の `warnings` で知らせる)。見本側は `guide set --background auto`
  (外周に接する単色の背景を透明にする。完全に同じ色の画素だけ)、絵の側は `--exclude-layer` で背景を外す。

### ランドマークと比率(landmark / measure)

頭頂・顎・目などの目印を見本と絵の両方に置き、比率がどれだけずれているかを数値で得る。点は自分で置く(自動検出はしない)。

```sh
dotwright landmark add --name top --x 52 --y 14 --on guide                    # 見本の上の点(キャンバス座標)
dotwright landmark add --name top --x 410 --y 96 --on guide --source-coords   # 同じく、元画像の画素座標で指定
dotwright landmark add --name top --x 50 --y 12                               # 絵の上の点(--on canvas が既定)
dotwright landmark list
dotwright landmark remove --name top [--on canvas|guide]                      # --on の省略時は両側
dotwright measure --pair y:top:chin --ratio "eye=y:top:eye/y:top:chin" --ratio "shoulder=x:sh_l:sh_r/y:top:chin"
dotwright preview --output marks.png --guide --landmarks [--landmark-line top:chin]
```

- 座標は整数がピクセルの中心で、小数も使える。見本の上の位置は `preview --guide --grid` で読むとキャンバス座標になる。
  見本の画像を直接見て決めた点は `--source-coords` でそのまま渡せる。
- **見本側の点は画像に結び付く**: `guide adjust` で位置・倍率を変えると、キャンバス座標の値も一緒に動く。絵の側の点は動かない。
  `guide set` で画像を入れ替えると、同じ大きさなら残り(`kept_landmarks`)、違う大きさなら消える(`removed_landmarks`)。`guide clear` でも消える。
- 絵の側の点は全フレーム共通。どちらの側も undo・checkpoint・`export` の対象外。絵を描き直して目印が動いたら登録し直す。
- 距離の書き方: `a:b` は直線距離、`x:a:b` / `y:a:b` は横 / 縦の差(b - a。符号付き)。高さの比には `y:` を使う
  (直線距離では、2点の横のずれまで長さに入る)。比率は `[名前=]組/組`。
- `measure` の data(`delta` は 絵 - 見本。点が片側だけのときは、もう片側が null になり `warnings` で知らせる):

```json
{
  "distances": [{ "pair": "y:top:chin", "canvas": 40.0, "guide": 25.0, "delta": 15.0, "delta_percent": 60.0 }],
  "ratios": [{ "name": "eye", "ratio": "eye=y:top:eye/y:top:chin", "canvas": 0.5, "guide": 0.6,
               "delta": -0.1, "delta_percent": -16.67,
               "numerator": { "canvas": 20.0, "expected": 24.0, "delta": -4.0 } }]
}
```

- 比率は見本の位置・倍率に依らない。`distances` の差は見本を絵と同じ大きさに重ねているときだけ意味を持つ。
- **直す量は `numerator.delta` を見る**: 分母の長さを今の絵のままにしたとき、分子が何px長いか(負なら短いか)。上の例では目を4px下げる。
- 印は絵が赤の `+`(補助線は実線)、見本が青の `x`(破線)。拡大後の画像に描くので、反転・切り抜き・縮小・グリッドと併用できる。
  内蔵フォントに無い文字(日本語など)の名前は `#番号` で示し、応答の `landmarks[].label` と対応する。

### 部品の流用(stamp / import png)

```sh
dotwright stamp --from art/parts/badge.paint [--layer badge] [--frame 0] --x 0 --y 0 [--blend]
dotwright import png --input ref.png --layer ref [--x 0 --y 0] [--quantize] [--scale 0.5 | --fit] [--resample average|nearest] \
    [--background <色|auto>] [--background-all] [--background-tolerance 250]
```

- `stamp` は他の `.paint` の合成結果(`--layer` 指定時はそのレイヤー。非表示でも可)をアクティブレイヤーへ貼る。
  参照ではなく**コピー**(貼った後に部品を変えても追従しない。部品を更新したら再生成する)。
  完全透明のピクセルは貼らない(貼り先を消さない)。`--blend` で半透明を合成。はみ出しはクリップ。
- `import png` は PNG を新規レイヤー(最上層・アクティブ)として取り込む。RGB / インデックス / グレー / 16bit も可。
  `--quantize` でパレット最近傍色へ減色する。palette `locked` では `--quantize` なしの取り込みは `PALETTE_VIOLATION`。
  - 大きさ: `--scale` は倍率(小数可)。`--fit` はキャンバスより大きい画像を縦横比を保って収め、中央に置く(小さい画像は等倍)。
    縮小の補間は `average`(既定。細い線が途切れにくいが、中間色と半透明が生まれる)か `nearest`(元の色だけを使う)。拡大は常に nearest。
  - 背景: `--background` は `guide set` と同じく、外周に接するその色の連結領域を透明にする。`--background-all` で輪郭の内側も透明にする。
    `--background-tolerance` は背景色に近い色も含める(距離は `fill` の `--tolerance` と同じ)。透明にしてから縮小するので、白は線に混ざらない。
  - 応答の `placed` に実際の配置と大きさ、`background.excluded_pixels` に透明にした画素数(元画像で数える)が入る。
- 白地に黒い線の絵を取り込んで着色する手順:
  ```sh
  dotwright import png --input line.png --layer line --fit --background auto --background-all --background-tolerance 250
  dotwright layer add --name color --index 0     # 線画の下に色レイヤーを敷く
  dotwright fill --x 50 --y 37 --color skin --boundary-layer line --grow 1
  ```
- どちらも palette の制約(limited=警告 / locked=エラー)を貼り込む色に適用する。

### palette

```sh
dotwright palette add --name skin --color "#f0c8a0"
dotwright palette remove --name skin
dotwright palette list
dotwright palette mode [--set free|limited|locked]   # 省略時は現在値を表示
dotwright quantize [--region head] [--x --y --width --height]   # パレット最近傍色へ減色
dotwright palette import --from art/palettes/pawa.gpl [--replace]   # .gpl / .hex / 他の .paint
dotwright palette export --output art/palettes/pawa.gpl            # .gpl / .hex
```

- `palette import` は同名の色を更新し、未登録を末尾へ追加する(`--replace` で既存を捨てる)。undo 可能。
  `.gpl` の名前なしの行と `.hex` の各行は `c<位置>` と命名する。ファイル内の重複名・`transparent`・`#` 始まりの名前はエラー。
- `palette export` の `.gpl` は alpha を持てないため、半透明の登録色があるとエラー(`.hex` は `RRGGBBAA` で書ける)。

登録後は描画コマンドの `--color skin` で参照できる。観察系(`analyze` の色分布・主要領域、
`get pixel`)にはパレット一致色に `palette_name` と `palette_index`(登録順の位置)が付く。

`quantize` は領域内(省略時はアクティブレイヤー全体)の不透明ピクセルを
パレット最近傍色(RGB距離)へ置換する。完全透明は保持。パレットが空だとエラー。
フリーハンドで描いた後に配色をパレットへ揃える用途に使う(lockedモードと組み合わせると再発防止になる)。

パレット制約モード(配色を固定して作業したいときに使う):

- `free`(既定): チェックなし。
- `limited`: パレット外の色で描くと成功するが応答に `warnings` が付く。
- `locked`: パレット外の色指定は `PALETTE_VIOLATION` エラー。`transparent`(消去)は常に許可。

### batch(複数操作の一括実行)

```sh
dotwright batch ops.json
dotwright batch --create --width 32 --height 32 [--palette art/palettes/pawa.gpl] [--background <color>] [--force] ops.json
dotwright --summary batch ops.json    # 結果を要約(no_effect / warnings だけ)。MCP では batch の summary: true
```

`ops.json` は操作の配列。`command` はサブコマンド名をドット区切り、`args` はCLIオプションと同名
(ハイフンはアンダースコア、フラグは `true`):

```json
[
  { "command": "layer.add",  "args": { "name": "body" } },
  { "command": "draw.rect",  "args": { "x": 1, "y": 1, "width": 4, "height": 4, "color": "#ff0000", "fill": true } },
  { "command": "region.move", "args": { "x": 1, "y": 1, "width": 4, "height": 4, "to_x": 3, "to_y": 3 } }
]
```

- 使用可能なのは変更系のみ: `draw.*` / `fill` / `outline` / `region.*`(`region.define` / `region.undefine` 含む)/
  `layer.*`(`layer.list` を除く)/ `frame.*`(`frame.list` を除く)/ `palette.add` / `palette.remove` /
  `palette.import` / `palette.mode` / `perspective.set` / `perspective.clear` / `landmark.add` / `landmark.remove` / `define` / `undefine` / `place` /
  `quantize` / `stamp` / `import.png`。
- `layer.select` / `frame.select` は batch 内では後続操作の対象を切り替える。batch 全体の1エントリに含まれ、
  undo で batch 前の選択に戻る。
- `palette.mode` / `perspective.*` / `landmark.*` / `define` / `undefine` は undo 履歴外だが、batch 内では途中失敗時に他の操作と一緒に元へ戻る。
- `--create` は新規作成と実行を1回で行う。全操作が成功したときだけファイルを作る(既存ファイルは `--force` が必要で、
  失敗時は既存ファイルも操作ログも変えない)。成功時は `new` と同様に既存ログを `.1` へ退避し、作成直後の状態を
  リプレイ起点(`log.seed`)として記録する。undo 1回で作成直後の空キャンバスに戻る。
  `--width` などの作成用オプションを `--create` なしで渡すと `INVALID_ARGUMENT`。
- **全操作成功時のみ保存**。途中で失敗するとファイルは一切変更されず、エラーメッセージに
  失敗した操作のインデックスとコマンド名が入る(`operation 3 (draw.pixel) failed: ...`)。
- undo 履歴にはバッチ全体が**1エントリ**で乗る(`undo` 1回で全部戻る)。
- 応答は操作単位の結果配列(`results[i].data.changed_pixels` など)。
- tool call 数とファイルI/Oを削減できるため、まとまった描画はbatchを推奨。

### history

```sh
dotwright undo [--steps 3]      # 履歴が足りなければ可能な分だけ戻し steps_applied を返す
dotwright redo [--steps 3]
dotwright checkpoint save --name before-shading     # 同名は上書き。undo履歴の上限(50)とは別枠
dotwright checkpoint restore --name before-shading  # restore自体もundo可能
dotwright checkpoint list
```

### frame / sheet / animate(アニメーション)

各フレームは独立したレイヤースタックを持つ(背景など全フレームで同じ絵は `layer add --shared`)。パレット・named region・undo履歴は
プロジェクト全体で共有。描画・観察(draw / region / analyze / preview / diff /
export など)は常に**アクティブフレーム**が対象。

```sh
dotwright frame add                          # 末尾に追加してアクティブ化(レイヤー構造を引き継ぎ全面透明。共有レイヤーの絵は残る)
dotwright frame add --copy-from 0            # ピクセル込みの複製(duration も引き継ぐ)
dotwright frame add --index 1 --duration-ms 150  # 挿入位置・表示時間の指定
dotwright frame select --index 0             # アクティブフレーム切替
dotwright frame list                         # index・duration_ms・active・layer_count
dotwright frame remove --index 2             # 最後の1枚は削除不可
dotwright frame move --index 0 --to 2        # 並べ替え
dotwright frame duration --ms 80             # アクティブフレームの表示時間(1〜65535ms)
```

```sh
dotwright sheet export --output sheet.png                # 全フレーム横一列のスプライトシート
dotwright sheet export --output sheet.png --columns 4    # 4列で折り返し(端数セルは透明)
dotwright sheet export --output tail.png --region 55,105,50,45 --frames 12-24 --columns 5 --scale 6   # 動く部分だけを拡大してコマ順に並べる
dotwright animate export --output anim.png               # APNG出力(duration_ms反映、既定は無限ループ)
dotwright animate export --output anim.png --scale 8 --loops 3
dotwright animate export --output anim.gif               # 拡張子 .gif ならGIF(--format apng|gif で明示も可)
```

- フレーム操作は通常のundo履歴に乗る(`frame add` → `undo` で追加が取り消される)。`frame select` だけは履歴外
- GIF は全フレーム合わせて255色まで(超過は減色せず `INVALID_ARGUMENT`。`quantize` で減らすか APNG を使う)。
  透明は二値(アルファ128未満が透明)、表示時間は10ms単位で最小20ms。半透明の二値化や時間の丸めが起きると
  応答の `warnings` に出る。応答の `color_count` は使用色数
- checkpoint は全フレームを保存・復元する。diff は「双方のアクティブフレーム」の合成結果を比較する

#### 動きの確認(frame diff / preview --onion)

```sh
dotwright frame diff [--region 8,2,12,10] [--layer bird | --exclude-layer sky] [--no-loop]   # 隣り合うコマの差の一覧
dotwright preview --output onion.png --onion [2] [--onion-opacity 128] [--no-loop]           # アクティブフレームの前後を重ねる
```

- 形の変化をコマ順に見るには `sheet export --region --frames` を使う。`--region` は各コマから切り抜く範囲(登録名か `x,y,幅,高さ`)、
  `--frames` は並べるコマで、`3` / `0-11`(両端を含む)/ `0-47:4`(4枚おき)をカンマで並べて書き、書いた順に並ぶ。
  ループの継ぎ目は `46-47,0-1` のように両側を並べる。同じコマの重複と、存在しない番号は `INVALID_ARGUMENT`。
  応答の `frames` が左上から行優先のコマ番号、`region` が切り抜いた範囲(どちらも指定したときだけ付く)。
- `frame diff` は隣り合うコマの差と、**最終→先頭のループ継ぎ目**(`"loop": true`)を `pairs` に並べる。
  `largest` が最も大きく変わる箇所で、`times_median`(中央値の何倍か)が目立って大きければ、そこで動きが跳んでいる疑いがある。

```json
{
  "frame_count": 5,
  "pairs": [{ "from": 0, "to": 1, "loop": false, "changed_pixels": 4, "changed_ratio": 0.0625,
              "mean_difference": 20.6764, "mean_changed_difference": 330.8217,
              "bbox": { "x": 2, "y": 1, "width": 3, "height": 2 } }],
  "median_difference": 20.6764,
  "largest": { "from": 4, "to": 0, "loop": true, "mean_difference": 41.3527, "times_median": 2.0 }
}
```

- `mean_difference` は範囲全体での色の差の平均(変わらない画素は 0)、`mean_changed_difference` は変わった画素だけの平均。
  距離は `fill` の `--tolerance` と同じ 0〜510。`largest` と `median_difference` は `mean_difference` で決める。
- 差は「変わった画素の量と色」で、移動距離ではない。重ならないほど離れて動くと、どこまで跳んでも値は同じになるので、
  跳びの向きと距離は `--onion` か `bbox` で見る。動く物が複数あるときは `--region` / `--layer` で1つずつ測る。
- `--onion [N]` は前後 N 枚(既定1、最大8)のうち、**今のコマと違う画素だけ**を染めて重ねる: 前=赤、後=青、
  前後の両方が今と違う所=紫。遠いコマほど薄い。不透明な背景の上では、今だけある物も「前後の両方と違う」ので紫がかる。
  背景を `--exclude-layer` で外すと、今の絵は染まらない。
- どちらも先頭と末尾をつないで扱う(`animate export` の既定が無限ループのため)。繰り返さない動きでは `--no-loop` を付ける。
- 1コマだけなら `pairs` は空で、`warnings` で知らせる。ファイルも `export` も変わらない。

### 操作ログ(log)

全コマンド(観察系・失敗した操作・MCPツール呼び出し含む)は自動で
`<プロジェクトファイル>.log.jsonl` へ1行1操作のJSONLとして追記される。設定は不要。
`--no-log`(CLI / `dotwright-mcp` 共通)か環境変数 `PAINT_NO_LOG=1` で記録しない(`0` / `false` / 空は無効化しない)。
無効中に変更系操作をすると、既存のログは `<file>.log.jsonl.1` へ退避される(記録されない変更の後で古いログが
実状態の履歴として再生されるのを防ぐ)。ログを再開すると、その時点の状態をリプレイ起点として新しく記録し直す。

```sh
dotwright log analyze                                # コマンド頻度と頻出操作シーケンスを集計
dotwright log analyze --max-length 6 --top 20 --min-count 3
```

- `commands`: コマンド別の件数・エラー数・合計 `changed_pixels`(出現数降順)
- `sequences`: 頻出する連続コマンド列。繰り返しているパターンは高レベルAPI(マクロ・batch化)の候補
- batch 内の操作は `source: "batch"` + 共通の `batch_id` で個別記録される。
  親の batch エントリが失敗(`ok: false`)なら、その `batch_id` の操作はロールバック済み

## 典型ワークフロー

### 1. 新規作成 → 下絵 → 確認

```sh
dotwright new --width 32 --height 32 --background transparent
dotwright palette add --name outline --color "#1a1a2e"
dotwright layer add --name body
dotwright draw rect --x 10 --y 8 --width 12 --height 16 --color outline
dotwright preview --output wip.png     # VLMで目視確認
dotwright analyze                      # bbox・色分布で数値確認
```

### 2. checkpoint → 編集 → diff → 評価 → undo/採用

試行錯誤の基本ループ。編集前に checkpoint を打ち、diff で「意図した場所だけ変わったか」を検証する。

```sh
dotwright checkpoint save --name before-shading
dotwright draw line --x1 12 --y1 20 --x2 20 --y2 20 --color "#8a6a4a"
dotwright diff --from before-shading --output diff.png
# → changed_pixels が想定と一致し bbox が編集領域内なら採用(そのまま次へ)
# → 想定外の変更(bboxが広すぎる等)なら:
dotwright undo
# または checkpoint まで一気に巻き戻し:
dotwright checkpoint restore --name before-shading
```

別案を比べるときは、案ごとに checkpoint を保存して戻ると分岐になる:

```sh
dotwright checkpoint save --name plan-a              # 案Aを保存
dotwright checkpoint restore --name before-shading   # 分岐点へ戻って案Bを描く
dotwright checkpoint save --name plan-b
dotwright diff --from plan-a --to plan-b --output ab.png
dotwright checkpoint restore --name plan-a           # 採用する案へ
```

### 3. 誤描画の修正

```sh
# 特定色だけ塗り替え(輪郭は残る)
dotwright region recolor --from-color "#ff0000" --to-color "#cc3333"
# はみ出しを消す(透明で上書き)
dotwright draw rect --x 0 --y 28 --width 32 --height 4 --color transparent --fill
# 位置ずれはまとめて移動
dotwright region move --x 4 --y 4 --width 12 --height 12 --to-x 6 --to-y 4
```

### 4. レイヤーを使った安全な編集

```sh
dotwright layer add --name effects           # 追加分を別レイヤーに描く
dotwright draw pixel --x 5 --y 5 --color "#ffff00"
dotwright preview --output check.png         # 合成結果を確認
# 気に入らなければレイヤーごと破棄 / 良ければ統合
dotwright layer remove --name effects
dotwright layer merge --name effects --into body
```

## 運用のヒント

- 各操作後の `changed_pixels` を必ず確認する。0 は「効いていない」シグナル。
- 大きな編集の前には必ず `checkpoint save`。undo は50回で最古から消える。
- 座標に迷ったら `analyze` の `non_transparent_bbox` と `get pixel` で確かめてから描く。
  領域のピクセル配置をまとめて確かめるなら `get grid`(`get pixel` を何度も呼ぶより速く、テキストで比較できる)。
- パーツ単位で作業するなら最初に `region define` で名前付きbboxを登録し、
  以後の編集・確認(`--region`)を名前参照にすると座標ミスが減る。移動したら再登録を忘れずに。
- `preview` は整数倍率の nearest neighbor 拡大なのでドットの境界が正確に見える。
- 座標を正確に読みたいときは `preview --grid`(MCPでは `grid: true`)。ピクセルがグリッド線で区切られ、上端・左端に座標ラベルが付く。
- 人物などを見本のとおりに描くときは、`guide diff`(重なり)だけでなく `landmark` と `measure` で比率のずれを測る。
- アニメーションは `frame diff` で跳んでいるコマを探し、そのコマを `frame select` して `preview --onion` で位置関係を見る。
- 見慣れて粗に気づきにくくなったら、`preview --flip`(左右の歪み)、`--grayscale`(明暗の分離)、
  `--blur` / `--downscale`(大きな形の読みやすさ)で見直す。
- プロジェクトファイルは履歴込みで保存されるため、プロセスをまたいでも undo / checkpoint が使える。

## MCPサーバ経由の利用

CLIと同じ機能を `dotwright-mcp`(stdioトランスポート)のMCPツールとして利用できる。
サーバは起動引数 `--file` で対象プロジェクトを1つ固定する(既定 `./canvas.paint`)。

```sh
# Claude Code への登録例
claude mcp add dotwright -- /path/to/dotwright-mcp --file ./canvas.paint
```

### CLIとの対応

- ツール名はサブコマンドのドットをアンダースコアにしたもの:
  `draw pixel` → `draw_pixel`、`region move` → `region_move`、`checkpoint save` → `checkpoint_save`。
  引数名はCLIのロングオプションと同じ(`--to-x` → `to_x`)。
- 応答はCLIの `data` 相当がstructured contentで返る(変更系は `changed_pixels` / `undo_depth` / `warnings` も同様)。
  エラーはツールエラーとして `code` / `message` が返る。
- `preview` / `diff` / `guide_diff` はPNGファイルを書かず **base64画像コンテンツ** で返す
  (`diff` / `guide_diff` は `image: false` で統計のみ)。
  `export` / `animate_export` はファイル出力。`sheet_export` は `output` 省略時にbase64画像で返る
  (全フレームの見た目を一度に確認する用途に便利)。
- `batch` はスクリプトファイルではなく `operations` 配列を直接渡す
  (中身の形式はCLIのbatchスクリプトと同一: `{"command": "draw.pixel", "args": {...}}`)。
  `--create` 相当は無い(`new` ツールの後に `batch` を呼ぶ)。
- `montage` は CLI のみ(複数ファイルを読む観察系で、サーバの対象ファイルと無関係なため)。

### CLIとの違い(状態管理)

- サーバはプロジェクトをメモリに保持し、変更系操作の成功ごとにファイルへ保存する。
- 操作が失敗した場合はディスクの最終保存状態へ戻る(CLIの「失敗時は保存しない」と同じ)。
- ファイルが存在しない場合、最初に `new` ツールでキャンバスを作成する。
- 同じファイルをCLIと同時に編集しない(サーバのメモリ状態が優先され、CLIの変更は上書きされうる)。
