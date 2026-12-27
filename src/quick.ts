// Adres onerileri, gecmis ve yeni sekme kisayollari. Her sey yalnizca bu bilgisayarda tutulur.
interface Visit { url: string; title: string; icon: string; count: number; last: number; search?: boolean }
interface Link { title: string; url: string }
interface Options {
  go: (input: string) => void;
  cover: (visible: boolean) => void; // web sayfasini gizle/goster
  isPrivate: () => boolean;
}

const read = <T>(key: string, fallback: T): T => {
  try { return (JSON.parse(localStorage.getItem(key) ?? "null") as T) ?? fallback; }
  catch { return fallback; }
};
const write = (key: string, value: unknown) => {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* depo dolu */ }
};
const short = (url: string) => url.replace(/^https?:\/\/(www\.)?/i, "").replace(/\/$/, "");
const host = (url: string) => short(url).split(/[/?#]/)[0];
const node = <K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = "") => {
  const e = document.createElement(tag);
  e.className = cls;
  e.textContent = text;
  return e;
};

export function initQuick({ go, cover, isPrivate }: Options) {
  let history = read<Visit[]>("history", []);
  let saved = read<Link[] | null>("shortcuts", null);
  const lastUrl = new Map<number, string>();
  let first = true;

  function save(): void {
    history.sort((a, b) => b.last - a.last);
    history = history.slice(0, 500);
    write("history", history);
  }

  function visit(url: string, title: string, icon: string, fresh: boolean, search = false): boolean {
    let v = history.find((h) => h.url === url);
    if (!v) {
      if (!fresh) return false;
      history.push((v = { url, title, icon, count: 0, last: 0, search }));
    }
    const changed = fresh || (!!title && v.title !== title) || (!!icon && v.icon !== icon);
    if (fresh) { v.count++; v.last = Date.now(); }
    v.title = title || v.title;
    v.icon = icon || v.icon;
    return changed;
  }

  function record(tabs: { id: number; url: string; title: string; favicon: string }[]): void {
    let changed = false;
    for (const t of tabs) {
      if (!/^https?:\/\//i.test(t.url)) continue;
      const fresh = !first && lastUrl.get(t.id) !== t.url;
      lastUrl.set(t.id, t.url);
      changed = visit(t.url, t.title, t.favicon, fresh) || changed;
    }
    first = false;
    if (changed) { save(); drawTiles(); }
  }

  const icon = (src: string, letter: string) => {
    if (!src) return node("span", "q-icon", letter.slice(0, 1).toUpperCase());
    const img = node("img", "q-icon");
    img.src = src;
    img.alt = "";
    return img;
  };

  // --- Oneri listesi ---
  const box = node("div");
  box.id = "suggest";
  box.hidden = true;
  document.body.append(box);
  let input: HTMLInputElement | null = null;
  let typed = "";
  let items: { value: string; visit?: Visit; direct?: boolean }[] = [];
  let selected = 0;

  function close(): void {
    if (box.hidden) return;
    box.hidden = true;
    cover(false);
  }

  function pick(value: string): void {
    const field = input;
    close();
    if (!isPrivate() && !/^https?:\/\//i.test(value) && !(value.includes(".") && !value.includes(" "))) {
      visit(value, value, "", true, true);
      save();
    }
    field?.blur();
    go(value);
  }

  function paint(): void {
    const engine = localStorage.getItem("engine") ?? "brave";
    const names: Record<string, string> = { google: "Google", brave: "Brave", duckduckgo: "DuckDuckGo", startpage: "Startpage" };
    box.replaceChildren(...items.map((item, i) => {
      const row = node("div", i === selected ? "q-row on" : "q-row");
      const v = item.visit;
      if (item.direct) {
        row.append(node("span", "q-icon", "↗"), node("span", "q-url", short(item.value)));
      } else if (v && !v.search) {
        row.append(icon(v.icon, host(v.url)), node("span", "q-title", v.title || short(v.url)), node("span", "q-url", short(v.url)));
      } else {
        const label = v ? item.value : `${item.value} - ${names[engine] ?? "Brave"} araması`;
        row.append(node("span", "q-icon", v ? "↺" : "⌕"), node("span", "q-title", label));
      }
      if (v) {
        const del = node("button", "q-del", "×");
        del.title = "Geçmişten sil";
        del.addEventListener("mousedown", (e) => {
          e.preventDefault();
          e.stopPropagation();
          history = history.filter((h) => h !== v);
          save();
          drawTiles();
          suggest(false);
        });
        row.append(del);
      }
      row.addEventListener("mousedown", (e) => { e.preventDefault(); pick(item.value); });
      return row;
    }));
  }

  function suggest(complete: boolean): void {
    if (!input) return;
    const q = typed.trim().toLocaleLowerCase("tr");
    if (!q) return close();
    const starts = (v: Visit) => (v.search ? v.url : short(v.url)).toLocaleLowerCase("tr").startsWith(q);
    const found = history
      .filter((v) => `${v.url} ${v.title}`.toLocaleLowerCase("tr").includes(q))
      .sort((a, b) => Number(starts(b)) - Number(starts(a)) || b.count - a.count || b.last - a.last)
      .slice(0, 7);
    items = found.map((v) => ({ value: v.url, visit: v }));
    const best = found[0] && !found[0].search && starts(found[0]) ? found[0] : null;
    items.splice(best ? 1 : 0, 0, { value: typed.trim() });
    selected = 0;
    // Adres satir ici tamamlanir; eklenen kisim secili kalir.
    if (complete && best && !typed.includes(" ")) {
      const full = host(best.url);
      if (full.startsWith(q) && full !== q) {
        // En iyi sonuc zaten sitenin ana sayfasiysa ayrica satir ekleme.
        if (short(best.url).toLocaleLowerCase("tr") !== full) items.unshift({ value: `https://${full}`, direct: true });
        input.value = typed + full.slice(typed.length);
        input.setSelectionRange(typed.length, input.value.length);
      }
    }
    const r = input.getBoundingClientRect();
    Object.assign(box.style, { left: `${r.left}px`, top: `${r.bottom + 2}px`, width: `${r.width}px` });
    if (box.hidden) { box.hidden = false; cover(true); }
    paint();
  }

  for (const field of document.querySelectorAll<HTMLInputElement>("#address, #start-input")) {
    field.addEventListener("input", (e) => {
      input = field;
      typed = field.value;
      suggest((e as InputEvent).inputType?.startsWith("insert") ?? false);
    });
    field.addEventListener("blur", close);
    field.addEventListener("keydown", (e) => {
      if (box.hidden) return;
      if (e.key === "Escape") { field.value = typed; close(); }
      else if (e.key === "Enter") { e.preventDefault(); pick(items[selected].value); }
      else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        selected = (selected + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length;
        field.value = selected ? items[selected].value : typed;
        paint();
      }
    });
  }

  // --- Yeni sekme kisayollari ---
  const tiles = node("div");
  tiles.id = "tiles";
  const form = node("form");
  form.id = "tile-form";
  form.hidden = true;
  const name = node("input");
  name.placeholder = "Ad";
  const address = node("input");
  address.placeholder = "Adres (youtube.com)";
  form.append(name, address, node("button", "", "Ekle"));
  document.getElementById("start-siper")?.before(tiles, form);

  // Elle duzenlenene kadar en cok gidilen siteler gosterilir.
  function links(): Link[] {
    if (saved) return saved;
    const totals = new Map<string, number>();
    for (const v of history) if (!v.search) totals.set(host(v.url), (totals.get(host(v.url)) ?? 0) + v.count);
    return [...totals].sort((a, b) => b[1] - a[1]).slice(0, 8)
      .map(([h]) => ({ title: h.split(".")[0], url: `https://${h}` }));
  }

  function drawTiles(): void {
    const list = links();
    tiles.replaceChildren(...list.map((link) => {
      const tile = node("button", "tile");
      tile.type = "button";
      tile.title = link.url;
      const src = history.find((v) => v.icon && host(v.url) === host(link.url))?.icon ?? "";
      tile.append(icon(src, link.title || host(link.url)), node("span", "", link.title || host(link.url)));
      tile.addEventListener("click", () => go(link.url));
      const x = node("span", "tile-x", "×");
      x.title = "Kısayolu kaldır";
      tile.append(x);
      x.addEventListener("click", (e) => {
        e.stopPropagation();
        saved = links().filter((l) => l.url !== link.url);
        write("shortcuts", saved);
        drawTiles();
      });
      return tile;
    }));
    if (list.length < 10) {
      const add = node("button", "tile");
      add.type = "button";
      add.append(node("span", "q-icon", "+"), node("span", "", "Kısayol ekle"));
      add.addEventListener("click", () => { form.hidden = !form.hidden; name.focus(); });
      tiles.append(add);
    }
  }

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    let url = address.value.trim();
    if (!url) return;
    if (!/^https?:\/\//i.test(url)) url = `https://${url}`;
    saved = [...links(), { title: name.value.trim() || host(url).split(".")[0], url }];
    write("shortcuts", saved);
    form.reset();
    form.hidden = true;
    drawTiles();
  });
  drawTiles();

  return {
    record,
    close,
    clear(): void { history = []; write("history", history); drawTiles(); },
    // Gecmis sayfasi icin: en yeni en ustte.
    visits: (): Visit[] => history.filter((v) => !v.search).sort((a, b) => b.last - a.last),
    remove(url: string): void { history = history.filter((h) => h.url !== url); save(); drawTiles(); },
  };
}
