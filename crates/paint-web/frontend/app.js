// paint-web フロントエンド(vanilla JS)。
// タブ: タイムライン(ステップ一覧+詳細)/ 統計(頻度・シーケンス)/ 差分(任意2ステップ比較)

"use strict";

const state = {
  projects: [],
  project: null, // 選択中プロジェクト(一覧のエントリ)
  steps: [],
  skippedLines: 0,
  selected: null, // 選択中ステップindex
  tab: "timeline",
};

const $ = (sel) => document.querySelector(sel);

function el(tag, attrs = {}, children = []) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === "class") node.className = v;
    else if (k === "text") node.textContent = v;
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else if (v !== null && v !== undefined) node.setAttribute(k, v);
  }
  for (const child of [].concat(children)) {
    if (child) node.append(child);
  }
  return node;
}

async function fetchJSON(url) {
  const res = await fetch(url);
  const body = await res.json();
  if (!res.ok) {
    const msg = body?.error?.message || res.statusText;
    throw new Error(msg);
  }
  return body;
}

function thumbScale() {
  const w = state.project?.width || 32;
  const h = state.project?.height || 32;
  return Math.max(1, Math.min(8, Math.floor(48 / Math.max(w, h))) || 1);
}

// ---- プロジェクト一覧 ----
async function loadProjects() {
  const list = $("#project-list");
  try {
    const data = await fetchJSON("/api/projects");
    state.projects = data.projects;
  } catch (e) {
    list.replaceChildren(el("div", { class: "empty-note", text: `読み込み失敗: ${e.message}` }));
    return;
  }
  if (state.projects.length === 0) {
    list.replaceChildren(
      el("div", { class: "empty-note", text: ".paint ファイルが見つかりません(--root を確認)" })
    );
    return;
  }
  list.replaceChildren(
    ...state.projects.map((p) =>
      el(
        "button",
        {
          class: "project-item" + (state.project?.id === p.id ? " active" : ""),
          onclick: () => selectProject(p),
        },
        [
          el("div", { text: p.name || p.path }),
          el("div", {
            class: "meta",
            text: `${p.width ?? "?"}×${p.height ?? "?"} ・ ${
              p.has_log ? `${p.entry_count} entries` : "ログなし"
            }`,
          }),
        ]
      )
    )
  );
}

async function selectProject(p) {
  state.project = p;
  state.selected = null;
  await loadProjects(); // activeハイライト更新
  await loadTimeline();
  if (state.tab === "stats") await renderStats();
  if (state.tab === "diff") renderDiffControls();
}

// ---- タイムライン ----
async function loadTimeline() {
  const listEl = $("#step-list");
  $("#detail").hidden = true;
  if (!state.project) return;
  if (!state.project.has_log) {
    listEl.replaceChildren(el("div", { class: "note", text: "このプロジェクトには操作ログがありません" }));
    state.steps = [];
    return;
  }
  listEl.replaceChildren(el("div", { class: "note", text: "読み込み中…" }));
  let data;
  try {
    data = await fetchJSON(`/api/projects/${state.project.id}/log`);
  } catch (e) {
    listEl.replaceChildren(el("div", { class: "note", text: `ログ読み込み失敗: ${e.message}` }));
    return;
  }
  state.steps = data.steps;
  state.skippedLines = data.skipped_lines;
  renderStepList();
}

function argsSummary(args) {
  if (!args || typeof args !== "object") return "";
  return Object.entries(args)
    .map(([k, v]) => `${k}=${typeof v === "object" ? JSON.stringify(v) : v}`)
    .join(" ");
}

function renderStepList() {
  const listEl = $("#step-list");
  const scale = thumbScale();
  const rows = state.steps.map((s) => {
    // ブラウザネイティブの遅延読み込みで画面外サムネイルのfetchを抑える
    const thumb = s.replayable
      ? el("img", {
          class: "step-thumb",
          alt: "",
          loading: "lazy",
          src: `/api/projects/${state.project.id}/steps/${s.index}/image.png?scale=${scale}`,
        })
      : el("div", { class: "step-thumb placeholder", text: "–", title: "この時点の画像は再現できません" });
    const badges = [];
    if (s.source === "mcp") badges.push(el("span", { class: "badge mcp", text: "mcp" }));
    if (s.kind === "batch-op") badges.push(el("span", { class: "badge batch", text: "batch" }));
    if (!s.ok) badges.push(el("span", { class: "badge error", text: s.error_code || "error" }));
    if (s.desynced && s.ok) badges.push(el("span", { class: "badge", text: "desync", title: "リプレイが実状態と乖離している可能性" }));
    return el(
      "button",
      {
        class:
          "step-row" +
          (s.kind === "batch-op" ? " batch-op" : "") +
          (state.selected === s.index ? " selected" : ""),
        onclick: () => selectStep(s.index),
      },
      [
        el("span", { class: "step-index", text: String(s.index) }),
        thumb,
        el("span", { class: "step-cmd", text: s.command }),
        ...badges,
        el("span", { class: "step-args", text: argsSummary(s.args) }),
        s.changed_pixels != null
          ? el("span", { class: "step-px", text: `${s.changed_pixels}px` })
          : null,
      ]
    );
  });
  const header = [];
  if (state.skippedLines > 0) {
    header.push(el("div", { class: "hint", text: `壊れた行を ${state.skippedLines} 行スキップしました` }));
  }
  listEl.replaceChildren(...header, ...rows);
}

async function selectStep(index) {
  state.selected = index;
  for (const [i, row] of [...$("#step-list").querySelectorAll(".step-row")].entries()) {
    row.classList.toggle("selected", state.steps[i]?.index === index || i === index);
  }
  const detail = $("#detail");
  detail.hidden = false;
  detail.replaceChildren(el("div", { class: "hint", text: "読み込み中…" }));
  let d;
  try {
    d = await fetchJSON(`/api/projects/${state.project.id}/steps/${index}`);
  } catch (e) {
    detail.replaceChildren(el("div", { class: "error-box", text: e.message }));
    return;
  }
  const children = [
    el("h2", { text: `#${d.index} ${d.command}` }),
    el("div", { class: "sub", text: `${d.ts} ・ ${d.source}${d.session_id ? " ・ session " + d.session_id.slice(0, 8) : ""}` }),
  ];
  if (d.replayable) {
    children.push(
      el("img", {
        class: "main-image",
        alt: `step ${d.index} の状態`,
        src: `/api/projects/${state.project.id}/steps/${d.index}/image.png`,
      })
    );
  } else {
    children.push(el("div", { class: "no-image", text: "この時点の画像は再現できません(シード以前/desync)" }));
  }
  if (!d.ok) {
    children.push(el("div", { class: "error-box", text: `${d.error_code}: ${d.error}` }));
  }
  if (d.args && Object.keys(d.args).length > 0) {
    const pre = el("pre");
    pre.textContent = JSON.stringify(d.args, null, 2);
    children.push(pre);
  }
  const kv = el("dl", { class: "kv" });
  const addKV = (k, v) => {
    kv.append(el("dt", { text: k }), el("dd", { text: String(v) }));
  };
  if (d.changed_pixels != null) addKV("changed_pixels", d.changed_pixels);
  if (d.canvas) addKV("canvas", `${d.canvas.width}×${d.canvas.height}`);
  if (d.batch_id) addKV("batch_id", d.batch_id);
  const p = d.diff_from_prev;
  if (p) {
    addKV(`diff (← #${p.prev_index})`, `+${p.stats.added_pixels} −${p.stats.removed_pixels} ~${p.stats.recolored_pixels}`);
    if (p.stats.bbox) {
      addKV("diff bbox", `(${p.stats.bbox.x}, ${p.stats.bbox.y}) ${p.stats.bbox.width}×${p.stats.bbox.height}`);
    }
  }
  children.push(kv);
  children.push(el("div", { class: "hint", text: "←/→ で前後のステップへ移動。差分タブでこのステップを比較できます" }));
  detail.replaceChildren(...children);
}

document.addEventListener("keydown", (e) => {
  if (state.tab !== "timeline" || state.selected === null) return;
  if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
  const next = state.selected + (e.key === "ArrowRight" ? 1 : -1);
  if (next >= 0 && next < state.steps.length) {
    e.preventDefault();
    selectStep(next);
  }
});

// ---- 統計 ----
async function renderStats() {
  const pane = $("#stats-pane");
  if (!state.project?.has_log) {
    pane.replaceChildren(el("div", { class: "note", text: "操作ログのあるプロジェクトを選択してください" }));
    return;
  }
  pane.replaceChildren(el("div", { class: "note", text: "読み込み中…" }));
  let a;
  try {
    a = await fetchJSON(`/api/projects/${state.project.id}/analysis`);
  } catch (e) {
    pane.replaceChildren(el("div", { class: "note", text: `分析失敗: ${e.message}` }));
    return;
  }
  const errRate = a.total_entries > 0 ? ((a.error_entries / a.total_entries) * 100).toFixed(1) : "0.0";
  const tiles = el("div", { class: "tile-row" }, [
    tile("総操作数", a.total_entries),
    tile("エラー", a.error_entries, a.error_entries > 0),
    tile("エラー率", `${errRate}%`, a.error_entries > 0),
    ...Object.entries(a.sources).map(([src, n]) => tile(`source: ${src}`, n)),
  ]);

  // コマンド頻度: 単一系列の横棒(値ラベル直接表示)
  const commands = a.commands.slice(0, 15);
  const maxCount = Math.max(...commands.map((c) => c.count), 1);
  const chart = el("section", { class: "chart" }, [
    el("h3", { text: `コマンド頻度(上位${commands.length}件)` }),
    ...commands.map((c) =>
      el("div", { class: "bar-row" }, [
        el("span", { class: "bar-label", text: c.command, title: c.command }),
        el("div", { class: "bar-track" }, [
          el("div", { class: "bar-fill", style: `width:${(c.count / maxCount) * 100}%` }),
        ]),
        el("span", { class: "bar-value" }, [
          document.createTextNode(String(c.count)),
          c.errors > 0 ? el("span", { class: "err", text: `✕${c.errors}` }) : null,
        ]),
      ])
    ),
  ]);

  const seq = el("section", { class: "chart" }, [
    el("h3", { text: "頻出操作シーケンス(高レベルAPI候補)" }),
    a.sequences.length === 0
      ? el("div", { class: "hint", text: "頻出シーケンスはまだありません" })
      : el("table", { class: "seq" }, [
          el("thead", {}, el("tr", {}, [el("th", { text: "シーケンス" }), el("th", { text: "回数" })])),
          el(
            "tbody",
            {},
            a.sequences.map((s) =>
              el("tr", {}, [
                el(
                  "td",
                  { class: "seq-cmds" },
                  s.commands.flatMap((c, i) => [
                    i > 0 ? el("span", { class: "arrow", text: "→" }) : null,
                    el("span", { text: c }),
                  ])
                ),
                el("td", { class: "n", text: String(s.count) }),
              ])
            )
          ),
        ]),
  ]);
  pane.replaceChildren(tiles, chart, seq);
}

function tile(label, value, bad = false) {
  return el("div", { class: "tile" }, [
    el("div", { class: "label", text: label }),
    el("div", { class: "value" + (bad ? " bad" : ""), text: String(value) }),
  ]);
}

// ---- 差分 ----
function renderDiffControls() {
  const pane = $("#diff-pane");
  if (!state.project?.has_log) {
    pane.replaceChildren(el("div", { class: "note", text: "操作ログのあるプロジェクトを選択してください" }));
    return;
  }
  const last = state.steps.length - 1;
  const defTo = state.selected ?? last;
  const defFrom = defTo > 0 ? findPrevReplayable(defTo) : -1;
  const fromInput = el("input", { type: "number", min: "-1", max: String(last), value: String(defFrom) });
  const toInput = el("input", { type: "number", min: "0", max: String(last), value: String(defTo) });
  const result = el("div");
  const update = () => renderDiffResult(result, Number(fromInput.value), Number(toInput.value));
  pane.replaceChildren(
    el("div", { class: "diff-controls" }, [
      el("label", { text: "from:" }),
      fromInput,
      el("label", { text: "to:" }),
      toInput,
      el("button", { class: "tab", text: "比較", onclick: update }),
      el("span", { class: "hint", text: "from=-1 は空キャンバス(初期状態)との比較" }),
    ]),
    el("div", { class: "diff-legend" }, [
      legendItem("#00ff00", "追加"),
      legendItem("#ff0000", "削除"),
      legendItem("#ffff00", "変色"),
      el("span", { text: "変化なし: 減光グレー" }),
    ]),
    result
  );
  update();
}

function findPrevReplayable(n) {
  for (let i = n - 1; i >= 0; i--) {
    if (state.steps[i]?.replayable) return i;
  }
  return -1;
}

function legendItem(color, label) {
  return el("span", {}, [
    el("span", { class: "chip", style: `background:${color}` }),
    document.createTextNode(label),
  ]);
}

async function renderDiffResult(container, from, to) {
  container.replaceChildren(el("div", { class: "hint", text: "読み込み中…" }));
  let d;
  try {
    d = await fetchJSON(`/api/projects/${state.project.id}/diff?from=${from}&to=${to}`);
  } catch (e) {
    container.replaceChildren(el("div", { class: "error-box", text: e.message }));
    return;
  }
  const id = state.project.id;
  const cell = (caption, src) =>
    el("div", { class: "diff-cell" }, [
      el("div", { class: "caption", text: caption }),
      src
        ? el("img", { src, alt: caption })
        : el("div", { class: "no-image", style: "width:200px", text: "空キャンバス" }),
    ]);
  const s = d.stats;
  container.replaceChildren(
    el("div", { class: "diff-images" }, [
      cell(`before (#${from})`, from >= 0 ? `/api/projects/${id}/steps/${from}/image.png` : null),
      cell(`after (#${to})`, `/api/projects/${id}/steps/${to}/image.png`),
      cell("diff", `/api/projects/${id}/diff/image.png?from=${from}&to=${to}`),
    ]),
    el("div", { class: "diff-stats" }, [
      tile("変更", s.changed_pixels, false),
      tile("追加", s.added_pixels),
      tile("削除", s.removed_pixels),
      tile("変色", s.recolored_pixels),
    ])
  );
}

// ---- タブ切り替え(URLハッシュ #stats / #diff でも選択可能) ----
async function switchTab(tab) {
  state.tab = tab;
  location.hash = tab === "timeline" ? "" : tab;
  for (const b of document.querySelectorAll(".tab[data-tab]")) {
    b.classList.toggle("active", b.dataset.tab === tab);
  }
  $("#timeline-pane").hidden = tab !== "timeline";
  $("#stats-pane").hidden = tab !== "stats";
  $("#diff-pane").hidden = tab !== "diff";
  if (tab === "stats") await renderStats();
  if (tab === "diff") renderDiffControls();
}

for (const button of document.querySelectorAll(".tab[data-tab]")) {
  button.addEventListener("click", () => switchTab(button.dataset.tab));
}

loadProjects().then(async () => {
  // プロジェクトが1つだけなら自動選択
  if (state.projects.length === 1) await selectProject(state.projects[0]);
  const hash = location.hash.replace("#", "");
  if (hash === "stats" || hash === "diff") await switchTab(hash);
});
