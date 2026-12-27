import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { initQuick } from "./quick.ts";

interface Tab {
  id: number;
  title: string;
  url: string;
  favicon: string;
  sleeping: boolean;
  private: boolean;
  muted: boolean;
  zoom: number;
  media: { title: string; artist: string; playing: boolean; pos: number; dur: number } | null;
}

interface Snapshot {
  revision: number;
  tabs: Tab[];
  activeId: number;
  adblock: boolean;
  blocked: number;
  accent: string;
}

type Engine = "google" | "brave" | "duckduckgo" | "startpage";
const DEFAULT_ENGINE: Engine = "brave";

function el<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error(`#${id} bulunamadi`);
  return node as T;
}

const tabList = el<HTMLUListElement>("tab-list");
const address = el<HTMLInputElement>("address");
const adblock = el<HTMLButtonElement>("adblock");
const startPage = el("start");
const startInput = el<HTMLInputElement>("start-input");
const blockedCount = el("blocked-count");
const errorBox = el("error");

let revision = 0;
let activeId = 0;
let errorTimer = 0;
let currentUrl = "";
let currentTitle = "";
let tabs: Tab[] = [];

function applyAccent(color?: string): void {
  if (!color) return;
  document.documentElement.style.setProperty("--accent", color);
}

function showError(error: unknown): void {
  errorBox.textContent = String(error);
  errorBox.hidden = false;
  window.clearTimeout(errorTimer);
  errorTimer = window.setTimeout(() => {
    errorBox.hidden = true;
  }, 5000);
}

function call(command: string, args?: Record<string, unknown>): void {
  invoke(command, args).catch(showError);
}

function normalizeEngine(value: string | null): Engine {
  if (value === "google" || value === "duckduckgo" || value === "startpage" || value === "brave") return value;
  return DEFAULT_ENGINE;
}

function focusAddress(): void {
  if (!startPage.hidden) {
    startInput.focus();
    startInput.select();
    return;
  }
  address.focus();
  address.select();
}

function tabItem(tab: Tab, active: boolean): HTMLLIElement {
  const item = document.createElement("li");
  item.className = "tab";
  item.title = tab.sleeping ? "Uyuyor" : "";
  item.classList.toggle("active", active);
  item.classList.toggle("sleeping", tab.sleeping);
  item.classList.toggle("private", tab.private);
  item.dataset.id = String(tab.id);

  const main = document.createElement("button");
  main.type = "button";
  main.className = "tab-main";
  main.title = tab.url || tab.title;
  main.dataset.switch = String(tab.id);

  const title = document.createElement("span");
  title.className = "tab-title";
  title.textContent = (tab.private ? "🕶 " : "") + (tab.muted ? "🔇 " : "") + (tab.title || tab.url);
  const icon = document.createElement(tab.favicon ? "img" : "span");
  icon.className = "tab-icon";
  if (icon instanceof HTMLImageElement) {
    icon.src = tab.favicon;
    icon.alt = "";
    icon.addEventListener("error", () => {
      icon.style.visibility = "hidden";
    }, { once: true });
  }
  main.append(icon, title);

  const close = document.createElement("button");
  close.type = "button";
  close.className = "tab-close";
  close.innerHTML =
    '<svg width="10" height="10" viewBox="0 0 10 10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7"/></svg>';
  close.setAttribute("aria-label", "Sekmeyi kapat");
  close.dataset.close = String(tab.id);

  item.append(main, close);
  return item;
}

function render(state: Snapshot): void {
  // Surukleme sirasinda sekmeler yeniden cizilmesin.
  if (drag?.active) { pending = state; return; }
  if (state.revision <= revision) return;
  revision = state.revision;
  applyAccent(state.accent);

  const switched = state.activeId !== activeId;
  activeId = state.activeId;

  tabList.replaceChildren(...state.tabs.map((tab) => tabItem(tab, tab.id === activeId)));

  const current = state.tabs.find((tab) => tab.id === activeId);
  if (current && (switched || document.activeElement !== address)) {
    address.value = current.url;
  }

  currentUrl = current?.url ?? "";
  currentTitle = current?.title ?? "";
  drawStar();
  const local = !current?.url;
  startPage.hidden = !local;
  for (const id of ["back", "forward", "reload"]) {
    el<HTMLButtonElement>(id).disabled = local;
  }

  tabs = state.tabs;
  quick.record(state.tabs.filter((tab) => !tab.private));
  const zoom = Math.round((current?.zoom ?? 1) * 100);
  el("zoom-button").hidden = zoom === 100;
  el("zoom-button").textContent = el("zoom-value").textContent = `%${zoom}`;
  el("media-button").hidden = !tabs.some((tab) => tab.media);
  if (view === "media") drawMedia();
  if (switched) {
    quick.close();
    if (view && view !== "setup") showPanel(null);
    else if (view === "setup") call("set_overlay", { visible: true });
    if (!findBar.hidden) closeFind();
    tabList.querySelector(".active")?.scrollIntoView({ inline: "nearest", block: "nearest" });
    startInput.value = "";
    if (local) startInput.focus();
  }

  adblock.setAttribute("aria-pressed", String(state.adblock));
  adblock.title = state.adblock ? "VBlock açık" : "VBlock kapalı";
  const total = state.blocked.toLocaleString("tr-TR");
  blockedCount.textContent = state.blocked > 999 ? "999+" : total;
  siperToggle.setAttribute("aria-checked", String(state.adblock));
  el("siper-info").textContent = state.adblock ? `Açık · ${total} engellendi` : "Kapalı";
  document.body.classList.toggle("siper-off", !state.adblock);
  el("start-siper").lastElementChild!.textContent = state.adblock
    ? `VBlock açık · ${total} engellendi`
    : "VBlock kapalı";
}

tabList.addEventListener("click", (event) => {
  const button = (event.target as HTMLElement).closest("button");
  if (!button) return;
  if (button.dataset.close) call("close_tab", { id: Number(button.dataset.close) });
  else if (button.dataset.switch) call("switch_tab", { id: Number(button.dataset.switch) });
});

tabList.addEventListener("auxclick", (event) => {
  const tab = (event.target as HTMLElement).closest("li")?.querySelector<HTMLButtonElement>("[data-close]");
  if (event.button === 1 && tab) call("close_tab", { id: Number(tab.dataset.close) });
});

el("new-tab").addEventListener("click", () => call("new_tab"));
for (const action of ["back", "forward", "reload"]) {
  el(action).addEventListener("click", () => call("history_action", { action }));
}

function go(input: string): void {
  const trimmed = input.trim();
  if (!trimmed || view === "setup") return;
  if (view) showPanel(null);
  call("navigate", { input: trimmed, engine });
}

for (const [formId, input] of [
  ["address-form", address],
  ["start-form", startInput],
] as const) {
  el(formId).addEventListener("submit", (event) => {
    event.preventDefault();
    go(input.value);
    input.blur();
  });
}

// --- Kart acikken sayfanin donuk goruntusu ---
const frozen = el<HTMLImageElement>("frozen");
let coverSeq = 0;

async function cover(visible: boolean): Promise<void> {
  const seq = ++coverSeq;
  if (visible && frozen.hidden) {
    try {
      frozen.src = await invoke<string>("page_image");
      await frozen.decode();
      if (seq !== coverSeq) return;
      frozen.hidden = false;
    } catch (error) {
      console.warn(error); // goruntu alinamazsa duz arka plan kalir
    }
  }
  if (seq !== coverSeq) return;
  await invoke("set_overlay", { visible }).catch(showError);
  if (!visible && seq === coverSeq) frozen.hidden = true;
}

// --- Kurulum ve ayarlar ---
type View = "setup" | "settings" | "history" | "downloads" | "menu" | "media" | "zoom" | null;
const panel = el("panel");
const done = el<HTMLButtonElement>("panel-done");
const choices = document.querySelectorAll<HTMLButtonElement>("[data-engine]");
let engine = normalizeEngine(localStorage.getItem("engine"));
let view: View = null;

function markEngine(value: Engine | null): void {
  for (const button of choices) {
    button.setAttribute("aria-pressed", String(button.dataset.engine === value));
  }
}

function showPanel(next: View): void {
  view = next;
  panel.hidden = next !== "setup" && next !== "settings";
  for (const id of ["downloads", "menu", "media", "zoom"]) el(id).hidden = next !== id;
  el("history").hidden = next !== "history";
  void cover(next !== null);
  if (next !== "setup" && next !== "settings") return;
  const setup = next === "setup";
  el("panel-title").textContent = setup ? "Velo'ya hoş geldin" : "Ayarlar";
  el("panel-text").textContent = setup
    ? "Varsayılan arama motorunu seç. Sonradan Ayarlar'dan değiştirebilirsin."
    : "Varsayılan arama motoru";
  el("panel-extra").hidden = setup;
  done.textContent = setup ? "Başla" : "Kapat";
  done.disabled = setup;
  markEngine(setup ? null : engine);
}

for (const button of choices) {
  button.addEventListener("click", () => {
    engine = normalizeEngine(button.dataset.engine ?? null);
    markEngine(engine);
    done.disabled = false;
    if (view === "settings") localStorage.setItem("engine", engine);
  });
}
done.addEventListener("click", () => {
  if (view === "setup") {
    localStorage.setItem("engine", engine);
    localStorage.setItem("setupDone", "1");
  }
  showPanel(null);
});
el("settings").addEventListener("click", () => {
  if (view !== "setup") showPanel(view ? null : "settings");
});

adblock.addEventListener("click", () => {
  siperBar.hidden = !siperBar.hidden;
  layoutRows();
});
el("siper-toggle").addEventListener("click", () =>
  call("set_adblock", { enabled: adblock.getAttribute("aria-pressed") !== "true" }),
);

// Yedek yol: asil yakalama lib.rs icindeki WebView2 kancasinda.
window.addEventListener("keydown", (event) => {
  if (event.altKey || event.metaKey) return;
  const key = event.key.toLowerCase();
  const combo = `${event.ctrlKey ? "c+" : ""}${event.shiftKey ? "s+" : ""}${key}`;
  const keys: Record<string, string> = {
    "c+t": "new_tab",
    "c+w": "close_tab",
    "c+l": "focus_address",
    "c+s+t": "reopen_tab",
    "c+tab": "next_tab",
    "c+s+tab": "prev_tab",
    "c+r": "reload",
    "c+d": "bookmark",
    "c+f": "find",
    "c+h": "history",
    "c+j": "downloads",
    "c+s+n": "new_private",
    f5: "reload",
  };
  const action = keys[combo];
  if (!action) return;
  event.preventDefault();
  if (!event.repeat) call("shortcut", { action });
});

el("drag").addEventListener("mousedown", (event) => {
  if (event.button !== 0) return;
  call("window_action", { action: event.detail === 2 ? "maximize" : "drag" });
});
for (const button of document.querySelectorAll<HTMLButtonElement>("[data-win]")) {
  button.addEventListener("click", () => call("window_action", { action: button.dataset.win }));
}

// --- Yer imleri ---
interface Mark {
  title: string;
  url: string;
}

const markList = el<HTMLUListElement>("mark-list");
const importFile = el<HTMLInputElement>("import-file");
const marksBar = markList.parentElement as HTMLElement;
const siperBar = el("siperbar");
const siperToggle = el<HTMLButtonElement>("siper-toggle");

// Siper paneli acikken yer imi satirinin yerini alir.
function layoutRows(): void {
  marksBar.hidden = !siperBar.hidden || marks.length === 0;
  const visible = !siperBar.hidden || !marksBar.hidden;
  document.body.classList.toggle("has-marks", visible);
  call("set_marks_bar", { visible });
}
const star = el<HTMLButtonElement>("star");
const isWeb = (url: string) => /^https?:\/\//i.test(url);

function loadMarks(): Mark[] {
  try {
    const data: unknown = JSON.parse(localStorage.getItem("marks") ?? "[]");
    return Array.isArray(data) ? (data as Mark[]) : [];
  } catch {
    return [];
  }
}

let marks = loadMarks();

function saveMarks(): void {
  try {
    localStorage.setItem("marks", JSON.stringify(marks));
  } catch (error) {
    showError(error);
  }
  drawMarks();
}

function drawStar(): void {
  star.classList.toggle("on", marks.some((m) => m.url === currentUrl));
}

function drawMarks(): void {
  layoutRows();
  drawStar();
  markList.replaceChildren(
    ...marks.map((mark) => {
      const item = document.createElement("li");
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = mark.title || mark.url;
      button.title = `${mark.url}\nSilmek için sağ tıkla`;
      button.addEventListener("click", () => {
        if (view && view !== "setup") showPanel(null);
        call("navigate", { input: mark.url, engine });
      });
      button.addEventListener("contextmenu", (event) => {
        event.preventDefault();
        marks = marks.filter((m) => m.url !== mark.url);
        saveMarks();
      });
      item.append(button);
      return item;
    }),
  );
}

function toggleMark(): void {
  if (!isWeb(currentUrl)) return;
  const rest = marks.filter((m) => m.url !== currentUrl);
  marks = rest.length < marks.length ? rest : [...rest, { title: currentTitle, url: currentUrl }];
  saveMarks();
}

star.addEventListener("click", () => toggleMark());
el("import").addEventListener("click", () => importFile.click());
importFile.addEventListener("change", async () => {
  const file = importFile.files?.[0];
  if (!file) return;
  const doc = new DOMParser().parseFromString(await file.text(), "text/html");
  const known = new Set(marks.map((m) => m.url));
  for (const link of doc.querySelectorAll("a[href]")) {
    const url = link.getAttribute("href") ?? "";
    if (!isWeb(url) || known.has(url) || marks.length >= 500) continue;
    known.add(url);
    marks.push({ title: link.textContent?.trim() ?? "", url });
  }
  importFile.value = "";
  saveMarks();
});
drawMarks();

// --- Sayfada arama ---
const findBar = el("findbar");
const findInput = el<HTMLInputElement>("find-input");
const findCount = el("find-count");
function find(action: string): void {
  call("find_in_page", { action, term: findInput.value });
}

function openFind(): void {
  if (view) return;
  findBar.hidden = false;
  findInput.focus();
  findInput.select();
  if (findInput.value) find("start");
}

function closeFind(): void {
  findBar.hidden = true;
  findCount.textContent = "0/0";
  if (currentUrl) find("stop");
}

findInput.addEventListener("input", () => {
  findCount.textContent = "0/0";
  find("start");
});
findInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") find(event.shiftKey ? "prev" : "next");
  else if (event.key === "Escape") closeFind();
});
for (const button of document.querySelectorAll<HTMLButtonElement>("[data-find]")) {
  button.addEventListener("click", () => {
    const action = button.dataset.find ?? "stop";
    if (action === "stop") closeFind();
    else find(action);
  });
}

const quick = initQuick({
  go,
  isPrivate: () => tabs.some((tab) => tab.id === activeId && tab.private),
  cover: (visible) => {
    if (!view) void cover(visible);
  },
});
// --- Gecmis sayfasi (Ctrl+H) ---
const historySearch = el<HTMLInputElement>("history-search");
const historyList = el("history-list");

function drawHistory(): void {
  const q = historySearch.value.trim().toLocaleLowerCase("tr");
  const rows: HTMLLIElement[] = [];
  let day = "";
  const add = (cls: string, text: string) => {
    const li = document.createElement("li");
    li.className = cls;
    li.textContent = text;
    rows.push(li);
    return li;
  };
  for (const v of quick.visits()) {
    if (q && !`${v.url} ${v.title}`.toLocaleLowerCase("tr").includes(q)) continue;
    const date = new Date(v.last);
    const label = date.toLocaleDateString("tr-TR", { day: "numeric", month: "long", year: "numeric" });
    if (label !== day) add("day", (day = label));
    const li = add("", "");
    const time = document.createElement("span");
    time.className = "h-time";
    time.textContent = date.toLocaleTimeString("tr-TR", { hour: "2-digit", minute: "2-digit" });
    const link = document.createElement("button");
    link.type = "button";
    link.className = "h-link";
    link.textContent = v.title || v.url;
    link.title = v.url;
    link.addEventListener("click", () => go(v.url));
    const del = document.createElement("button");
    del.type = "button";
    del.className = "h-del";
    del.textContent = "×";
    del.title = "Geçmişten sil";
    del.addEventListener("click", () => { quick.remove(v.url); drawHistory(); });
    li.append(time, link, del);
  }
  if (!rows.length) add("day", "Kayıt yok");
  historyList.replaceChildren(...rows);
}

function toggleHistory(): void {
  if (view === "setup") return;
  if (view === "history") return showPanel(null);
  if (!findBar.hidden) closeFind();
  quick.close();
  historySearch.value = "";
  el("clear-history").textContent = "Geçmişi temizle";
  drawHistory();
  showPanel("history");
  historySearch.focus();
}

historySearch.addEventListener("input", drawHistory);
el("history-close").addEventListener("click", () => showPanel(null));
window.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && view && view !== "setup") showPanel(null);
});

// --- Indirmeler (Ctrl+J) ---
interface Download { url: string; name: string; state: "started" | "done" | "failed"; size?: number; time?: number }

let downloads: Download[] = [];
try { downloads = JSON.parse(localStorage.getItem("downloads") ?? "[]"); } catch { downloads = []; }
// Onceki oturumdan yarim kalanlar artik surmuyor.
for (const d of downloads) if (d.state === "started") d.state = "failed";
const labels = { started: "İndiriliyor…", done: "Tamamlandı", failed: "Yarım kaldı" };
let noticeTimer = 0;

function drawDownloads(): void {
  localStorage.setItem("downloads", JSON.stringify(downloads));
  el("downloads-list").replaceChildren(...downloads.map((d) => {
    const li = document.createElement("li");
    const name = document.createElement("strong");
    name.className = "h-link";
    name.textContent = d.name;
    name.title = d.url;
    const state = document.createElement("span");
    const parts = [labels[d.state]];
    if (d.state === "done") {
      parts.length = 0;
      if (d.size) parts.push(d.size < 1048576 ? `${Math.ceil(d.size / 1024)} KB` : `${(d.size / 1048576).toFixed(1)} MB`);
      const min = Math.floor((Date.now() - (d.time ?? Date.now())) / 60000);
      parts.push(min < 1 ? "Bitti" : min < 60 ? `${min} dakika önce` : new Date(d.time!).toLocaleDateString("tr-TR"));
    }
    state.textContent = parts.join(" • ");
    const badge = document.createElement("i");
    badge.textContent = (d.name.includes(".") ? d.name.split(".").pop()! : "?").slice(0, 4);
    li.append(badge, name, state);
    return li;
  }));
}

function onDownload(url: string, name: string | null, state: Download["state"], size: number | null): void {
  let item = downloads.find((d) => d.url === url && d.state === "started");
  if (state === "started" || !item) {
    item = { url, name: name ?? url.split("/").pop() ?? url, state };
    downloads = [item, ...downloads].slice(0, 100);
  }
  item.state = state;
  item.time = Date.now();
  if (size) item.size = size;
  drawDownloads();
  const notice = el("notice");
  notice.textContent = `${labels[state]} ${item.name} (Ctrl+J)`;
  notice.hidden = false;
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => { notice.hidden = true; }, 4000);
}

function toggleDownloads(): void {
  if (view === "setup") return;
  if (view === "downloads") return showPanel(null);
  if (!findBar.hidden) closeFind();
  quick.close();
  drawDownloads();
  showPanel("downloads");
}

el("downloads-folder").addEventListener("click", () => call("open_downloads"));
el("downloads-clear").addEventListener("click", () => { downloads = []; drawDownloads(); });
el("downloads-close").addEventListener("click", () => showPanel(null));

el("history-button").addEventListener("click", () => toggleHistory());
el("downloads-button").addEventListener("click", () => toggleDownloads());

// Kartin disina tiklayinca kapanir.
el("downloads").addEventListener("click", (event) => {
  if (event.target === event.currentTarget) showPanel(null);
});

// --- Sekme menusu, surukle-sirala, medya ve yakinlastirma ---
function menuButton(text: string, run: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = text;
  button.addEventListener("click", run);
  return button;
}

tabList.addEventListener("contextmenu", (event) => {
  event.preventDefault();
  const id = Number((event.target as HTMLElement).closest("li")?.dataset.id);
  const tab = tabs.find((t) => t.id === id);
  if (!tab || view === "setup") return;
  const act = (action: string) => () => { showPanel(null); call("tab_action", { id, action }); };
  const box = el("menu").firstElementChild as HTMLElement;
  box.style.left = `${Math.max(4, Math.min(event.clientX, window.innerWidth - 224))}px`;
  box.replaceChildren(
    menuButton("Yenile", act("reload")),
    menuButton("Çoğalt", act("duplicate")),
    menuButton(tab.muted ? "Sesi aç" : "Sesi kapat", act("mute")),
    menuButton("Yeni gizli sekme", act("private")),
    menuButton("Sekmeyi kapat", () => { showPanel(null); call("close_tab", { id }); }),
    menuButton("Diğerlerini kapat", () => {
      showPanel(null);
      for (const other of tabs) if (other.id !== id) call("close_tab", { id: other.id });
      call("switch_tab", { id });
    }),
  );
  showPanel("menu");
});

// Chrome gibi surukleme: tutulan sekme fareyi izler, digerleri kayar.
interface Drag { id: number; x: number; active: boolean; items: HTMLElement[]; from: number; to: number; step: number }
var drag: Drag | null = null;
var pending: Snapshot | null = null;

tabList.addEventListener("pointerdown", (event) => {
  const target = event.target as HTMLElement;
  const item = target.closest("li");
  if (event.button !== 0 || !item || target.closest(".tab-close") || drag) return;
  drag = { id: Number(item.dataset.id), x: event.clientX, active: false, items: [], from: 0, to: 0, step: 0 };
});

window.addEventListener("pointermove", (event) => {
  if (!drag) return;
  const dx = event.clientX - drag.x;
  if (!drag.active) {
    if (Math.abs(dx) < 5) return;
    const items = [...tabList.children] as HTMLElement[];
    const from = items.findIndex((item) => Number(item.dataset.id) === drag!.id);
    if (from < 0 || items.length < 2) { drag = null; return; }
    const step = items[1].offsetLeft - items[0].offsetLeft;
    Object.assign(drag, { active: true, items, from, to: from, step });
    tabList.setPointerCapture(event.pointerId);
    items.forEach((item, i) => item.classList.add(i === from ? "dragging" : "shift"));
  }
  const { items, from, step } = drag;
  const x = Math.max(-from * step, Math.min(dx, (items.length - 1 - from) * step));
  const to = from + Math.round(x / step);
  drag.to = to;
  items.forEach((item, i) => {
    const move = i === from ? x : i > from && i <= to ? -step : i < from && i >= to ? step : 0;
    item.style.transform = `translateX(${move}px)`;
  });
});

let settling = false;
function drop(): void {
  if (!drag || settling) return;
  if (!drag.active) { drag = null; return; }
  const { id, items, from, to, step } = drag;
  const item = items[from];
  settling = true;
  item.classList.add("settling");
  item.style.transform = `translateX(${(to - from) * step}px)`;
  window.setTimeout(() => {
    for (const other of items) {
      other.classList.remove("dragging", "shift", "settling");
      other.style.transform = "";
    }
    if (to !== from) tabList.insertBefore(item, to > from ? items[to].nextSibling : items[to]);
    drag = null;
    settling = false;
    const last = pending;
    pending = null;
    // Sira degistiyse Rust yeni durumu gonderir; eskisini cizme.
    if (to !== from) call("move_tab", { id, target: Number(items[to].dataset.id) });
    else if (last) render(last);
  }, 160);
}
window.addEventListener("pointerup", drop);
window.addEventListener("pointercancel", drop);
window.addEventListener("blur", drop);

const time = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
function drawMedia(): void {
  const box = el("media").firstElementChild as HTMLElement;
  box.replaceChildren(...tabs.flatMap((tab) => {
    const media = tab.media;
    if (!media) return [];
    const card = document.createElement("div");
    const title = document.createElement("strong");
    title.textContent = media.title;
    const info = document.createElement("span");
    info.textContent = `${media.artist} • ${time(media.pos)} / ${time(media.dur)}`;
    const bar = document.createElement("progress");
    bar.max = media.dur || 1;
    bar.value = media.pos;
    const row = document.createElement("div");
    row.className = "pop-row";
    const send = (action: string) => () => call("media_action", { id: tab.id, action });
    row.append(menuButton("−10 sn", send("back")), menuButton(media.playing ? "⏸" : "▶", send("toggle")), menuButton("+10 sn", send("forward")));
    card.append(title, info, bar, row);
    return [card];
  }));
}

for (const name of ["media", "zoom"] as const) {
  el(`${name}-button`).addEventListener("click", () => {
    if (view === "setup") return;
    if (view === name) return showPanel(null);
    if (name === "media") drawMedia();
    showPanel(name);
  });
}
for (const name of ["menu", "media", "zoom"]) {
  el(name).addEventListener("click", (event) => {
    if (event.target === event.currentTarget) showPanel(null);
  });
}
for (const button of document.querySelectorAll<HTMLButtonElement>("[data-zoom]")) {
  button.addEventListener("click", () => call("set_zoom", { step: Number(button.dataset.zoom) }));
}

let confirmClear = false;
el("clear-history").addEventListener("click", (event) => {
  const button = event.target as HTMLButtonElement;
  // Ilk tiklama uyarir: cerezler silinince sitelerden cikis yapilir.
  if (!confirmClear) {
    confirmClear = true;
    button.textContent = "Sitelerden çıkış yapılacak, tekrar bas";
    window.setTimeout(() => {
      if (!confirmClear) return;
      confirmClear = false;
      button.textContent = "Geçmişi temizle";
    }, 5000);
    return;
  }
  confirmClear = false;
  quick.clear();
  drawHistory();
  downloads = [];
  drawDownloads();
  invoke("clear_data")
    .then(() => { button.textContent = "Hepsi temizlendi"; })
    .catch(() => { button.textContent = "Çerezler için önce bir site aç"; });
});

const update = el<HTMLButtonElement>("update");
update.addEventListener("click", () => {
  update.disabled = true;
  update.textContent = "İndiriliyor…";
  invoke("install_update").catch((error) => {
    update.disabled = false;
    update.textContent = "Güncelle";
    showError(error);
  });
});
// Internet yoksa ya da henuz yayin yoksa sessizce gec.
invoke<string | null>("check_update")
  .then((version) => {
    if (!version) return;
    update.textContent = "Güncelle";
    update.title = `Yeni sürüm: ${version}`;
    update.hidden = false;
  })
  .catch(console.warn);

void (async () => {
  await listen<Snapshot>("state-changed", (event) => render(event.payload));
  await listen<string>("accent-changed", (event) => applyAccent(event.payload));
  await listen("focus-address", () => focusAddress());
  await listen("bookmark-toggle", () => toggleMark());
  await listen("find-open", () => openFind());
  await listen("history-open", () => toggleHistory());
  await listen("downloads-open", () => toggleDownloads());
  await listen<[string, string | null, Download["state"], number | null]>("download", ({ payload: [url, name, state, size] }) => onDownload(url, name, state, size));
  await listen<[number, number]>("find-count", ({ payload: [current, total] }) => {
    findCount.textContent = `${current}/${total}`;
  });
  await listen<string>("find-error", () => showError("Bu sürümde sayfada arama desteklenmiyor"));
  await listen<boolean>("maximized", ({ payload }) => {
    document.body.classList.toggle("maximized", payload);
  });
  const initial = await invoke<Snapshot>("init");
  render(initial);
  if (!localStorage.getItem("setupDone")) showPanel("setup");
})();
