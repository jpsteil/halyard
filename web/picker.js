// The list under a prompt: the values it always takes, and names from the system.
import { h, ask } from "/app.js";

const MOST = 200;
/** Names already asked for, while a command is open. */
let known = new Map();
export const forget = () => { known = new Map(); };
/** Names of a kind that start with something. What came back whole is enough for anything typed after it. */
async function names(about, start) {
  const at = s => JSON.stringify([about, s]), find = async (s, b) => { const k = at(s); if (!known.has(k)) known.set(k, ask("names", b).catch(e => { known.delete(k); throw e; })); return known.get(k); };
  const all = await find("", { ...about, start: "" });
  return all.complete || !start ? all : find(start, { ...about, start });
}

let shut = null;
/** Put a list on a text field. `values` are always there; `about` says which names to ask for, or null for none. */
export function picker(input, { values, about, picked }) {
  const open = h("button", { type: "button", class: "drop", tabIndex: -1, title: "F4", "aria-label": `Choose ${input.getAttribute("aria-label") ?? ""}`.trim() });
  const box = h("div", { class: "picks" }, input, open), id = `list-${picker.n = (picker.n ?? 0) + 1}`;
  let list = null, at = -1, turn = 0, rows = [], wait = 0;
  for (const [k, v] of [["role", "combobox"], ["aria-expanded", "false"], ["aria-autocomplete", "list"]]) input.setAttribute(k, v);
  const close = () => { turn++; clearTimeout(wait); list?.remove(); list = null; at = -1; if (shut === close) shut = null; input.setAttribute("aria-expanded", "false"); input.removeAttribute("aria-controls"); input.removeAttribute("aria-activedescendant"); removeEventListener("scroll", moved, true); removeEventListener("resize", close); };
  const moved = e => { if (!list?.contains(e.target)) close(); };
  function place() {
    const b = input.getBoundingClientRect(), under = innerHeight - b.bottom - 12, over = b.top - 12, up = under < 220 && over > under;
    const width = Math.min(Math.max(b.width, 380), innerWidth - 24);
    Object.assign(list.style, { left: `${Math.max(12, Math.min(b.left, innerWidth - width - 12))}px`, width: `${width}px`, maxHeight: `${Math.min(320, up ? over : under)}px`, top: up ? "auto" : `${b.bottom + 4}px`, bottom: up ? `${innerHeight - b.top + 4}px` : "auto" });
  }
  const mark = i => { at = i; const all = [...list.querySelectorAll("[role=option]")]; all.forEach((o, n) => o.setAttribute("aria-selected", String(n === i))); if (all[i]) { all[i].scrollIntoView({ block: "nearest" }); input.setAttribute("aria-activedescendant", all[i].id); } else input.removeAttribute("aria-activedescendant"); };
  function take(r) { close(); input.focus(); picked(r); }
  function fill(typed, found, note) {
    const t = typed.toUpperCase(), fixed = values.filter(v => v.toUpperCase().includes(t)).map(v => [v, "", ""]);
    const got = (found?.rows ?? []).filter(r => r[0].toUpperCase().includes(t) || r[2].toUpperCase().includes(t));
    // What starts with it comes first.
    if (t) got.sort((a, b) => b[0].startsWith(t) - a[0].startsWith(t));
    rows = [...fixed, ...got.slice(0, MOST)];
    const more = got.length > MOST || found && !found.complete;
    const say = note || (found?.near ? "From your own libraries. Type to look in the system's too." : more ? "There are more. Type to narrow it down." : rows.length ? "" : t ? "Nothing matches. You can still use what you typed." : "There's nothing to choose from here.");
    list.replaceChildren(...rows.map((r, i) => h("div", { role: "option", id: `${id}-${i}`, "aria-selected": "false", onpointerdown: e => e.preventDefault(), onclick: () => take(r) }, h("b", {}, r[0]), h("span", {}, r[2]), h("span", {}, r[1]))), ...(say ? [h("p", { role: "status" }, say)] : []));
    place();
    const same = rows.findIndex(r => r[0] === input.value.trim().toUpperCase());
    // Nothing is marked for what's only part of a name, so Enter keeps what was typed.
    mark(same);
  }
  async function show(typed) {
    if (shut && shut !== close) shut();
    if (!list) {
      list = h("div", { class: "pick", role: "listbox", id });
      (input.closest("[role=dialog]") ?? document.body).append(list);
      input.setAttribute("aria-expanded", "true"); input.setAttribute("aria-controls", id);
      shut = close; addEventListener("scroll", moved, true); addEventListener("resize", close);
    }
    const mine = ++turn, what = about();
    if (!what) { fill(typed, null, ""); return; }
    // Something to look at only if it takes a moment.
    clearTimeout(wait); wait = setTimeout(() => { if (mine === turn && list) fill(typed, null, "Asking the system"); }, 120);
    let found = null, note = "";
    try { found = await names(what, typed.toUpperCase()); } catch (e) { note = e.message; }
    clearTimeout(wait);
    if (mine === turn && list && input.isConnected) fill(typed, found, note);
  }
  open.addEventListener("pointerdown", e => e.preventDefault());
  open.addEventListener("click", () => { if (list) close(); else { input.focus(); show(""); } });
  let typing = 0;
  input.addEventListener("input", () => { clearTimeout(typing); turn++; typing = setTimeout(() => { if (document.activeElement === input) { if (input.value.trim()) show(input.value.trim()); else if (list) show(""); } }, 200); });
  input.addEventListener("blur", () => { clearTimeout(typing); close(); });
  input.addEventListener("keydown", e => {
    const down = e.key === "ArrowDown", up = e.key === "ArrowUp", stop = () => { e.preventDefault(); e.stopPropagation(); };
    if (e.key === "F4" || down && e.altKey) { stop(); if (list) close(); else show(""); }
    else if (down || up) { stop(); if (!list) show(""); else if (rows.length) mark((at + (down ? 1 : -1) + rows.length) % rows.length); }
    else if (!list) return;
    else if (e.key === "Escape") { stop(); close(); }
    else if (e.key === "Enter") { const r = rows[at]; if (r && r[0] !== input.value.trim().toUpperCase()) { stop(); clearTimeout(typing); take(r); } else close(); }
  });
  return box;
}
