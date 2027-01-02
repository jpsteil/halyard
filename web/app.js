// The frame around every page: the areas at the side, the command line and the
// address of what's on show.
import * as views from "/pages.js";
import { parse } from "/prompts.js";

export const $ = s => document.querySelector(s);
/** Make an element. Text is always text, never markup. */
export function h(tag, set = {}, ...inside) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(set)) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v); else if (k in e && k !== "list" && typeof v !== "string") e[k] = v; else e.setAttribute(k, v === true ? "" : v);
  }
  e.append(...inside.flat(Infinity).filter(x => x !== undefined && x !== null && x !== false));
  return e;
}
const get = async p => { const r = await fetch(p); if (!r.ok) throw new Error(`${p}: ${r.status}`); return r.json(); };
/* Everything about the system is asked for with a token that Halyard gave this browser. */
const key = { get: () => { try { return localStorage.getItem("token") ?? ""; } catch { return key.now ?? ""; } }, set: t => { key.now = t; try { localStorage.setItem("token", t); } catch { /* It lasts as long as the page. */ } } };
export async function ask(what, body = {}) {
  let r;
  try { r = await fetch(`/api/${what}`, { method: "POST", headers: { "Content-Type": "application/json", "X-Halyard": key.get() }, body: JSON.stringify(body) }); }
  catch { throw new Error("Halyard didn't answer. Check that it's running and signed on, then open this page from it again."); }
  const v = await r.json().catch(() => ({ error: `Halyard answered with ${r.status}` }));
  if (r.status === 401) { locked(); throw new Error("Open this page from Halyard"); }
  // A command that failed still has things to say.
  if (v.error && v.ok === undefined) throw new Error(v.error);
  return v;
}
function locked() {
  ask.locked = true;
  $("#popup").replaceChildren();
  $("#main").className = "";
  $("#main").replaceChildren(h("div", { class: "locked" }, h("h1", {}, "Open this page from Halyard"), h("p", {}, `In Halyard, sign on to ${system?.name ?? "the system"} and click Web console under it. That lets this browser in until you sign off or close Halyard.`)));
}
/** Kept in this browser. Each system has a port, so each has its own. */
export const kept = {
  read(k) { try { return JSON.parse(localStorage.getItem(k)) ?? []; } catch { return []; } },
  write(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* Private windows may refuse. */ } },
};
export function toast(text) { $("#toast").textContent = text; clearTimeout(toast.t); toast.t = setTimeout(() => $("#toast").textContent = "", 4000); }

export let catalogue, system, lists, user;
/** Each page by its address, such as `work/active-jobs`. */
export const pages = new Map();
/** The page a command belongs to. */
export const home = new Map();

/* Addresses: #/area/page, with ~COMMAND?KEYWORD=value for a command on top of it. */
export function where() {
  const raw = location.hash.slice(1) || "/", cut = raw.indexOf("~"), [under, over] = cut < 0 ? [raw] : [raw.slice(0, cut), raw.slice(cut + 1)];
  const plain = s => { try { return decodeURIComponent(s); } catch { return s; } };
  const [path, query] = under.split("?");
  const command = over && { name: plain(over.split("?")[0]), given: new URLSearchParams(over.split("?")[1] ?? "") };
  return { path: plain(path).replace(/^\/|\/$/g, ""), query: new URLSearchParams(query ?? ""), command, under };
}
export const commandHere = (name, given = {}) => `#${where().under}~${encodeURIComponent(name)}${views.params(given)}`;

function route() {
  if (/^#code=/.test(location.hash)) { enter().then(begin); return; }
  if (ask.locked) return;
  const at = where(), main = $("#main"), [area, page] = at.path.split("/");
  const drawn = route.drawn !== at.under;
  if (drawn) {
    route.drawn = at.under;
    main.className = "";
    let view;
    if (!area) view = views.front();
    else if (area === "command") view = views.command(at.path.slice(8).toUpperCase(), at.query, false);
    else if (area === "job") view = views.jobPage(at.path.slice(4), at.query.get("tab"));
    else if (pages.has(at.path)) { view = views.page(pages.get(at.path), at.query); remember(at.path); }
    else { const a = catalogue.areas.find(a => a.id === area && !page); view = a ? views.area(a) : views.missing(); }
    main.replaceChildren(view);
    main.scrollTop = 0;
    // A command or a job is found under the page it belongs to.
    mark(area === "command" ? home.get(at.path.slice(8).toUpperCase())?.path ?? "" : area === "job" ? "work/active-jobs" : at.path);
  }
  $("#popup").replaceChildren();
  if (at.command) {
    route.back ??= document.activeElement;
    $("#popup").append(views.popup(at.command.name.toUpperCase(), at.command.given));
  } else if (route.back) { if (route.back.isConnected) route.back.focus(); route.back = undefined; }
  // Tell a screen reader about a new page, but leave the keyboard alone at first.
  else if (drawn && route.ready) main.focus({ preventScroll: true });
  const title = main.querySelector("h1")?.textContent;
  document.title = `${title && area ? `${title} - ` : ""}${system.name}`;
  route.ready = true;
  sideways(false);
}
export function closeCommand() { if (history.length > 1 && route.opened) { route.opened = false; history.back(); } else location.replace(`#${where().under}`); }
addEventListener("click", e => { if (e.target.closest?.('a[href*="~"]')) route.opened = true; });
addEventListener("opened", () => { route.opened = true; });
function remember(path) { kept.write("recent", [path, ...kept.read("recent").filter(p => p !== path)].slice(0, 8)); }

/* The sidebar */
function nav() {
  const open = where().path.split("/")[0], pins = kept.read("pins").filter(p => pages.has(p));
  const link = (href, name) => h("a", { href }, name);
  const out = [link("#/", "Home")];
  if (pins.length) out.push(h("h2", {}, "Pinned"), ...pins.map(p => link(`#/${p}`, pages.get(p).name)));
  let group;
  for (const a of catalogue.areas) {
    if (a.group !== group) out.push(h("h2", {}, group = a.group));
    const list = h("div", { class: "pages", id: `pages-${a.id}`, hidden: a.id !== open }, a.pages.map(p => link(`#/${a.id}/${p.id}`, p.name)));
    // Opening an area shows its page too, so one click is never wasted.
    out.push(h("button", { class: "area", "data-area": a.id, "aria-expanded": String(a.id === open), "aria-controls": list.id, onclick: () => { const shut = list.hidden; expand(shut ? a.id : ""); if (shut) location.hash = `#/${a.id}`; } }, a.name), list);
  }
  $("#nav").replaceChildren(...out);
}
function expand(id) { for (const b of document.querySelectorAll("#nav .area")) { const on = b.dataset.area === id; b.setAttribute("aria-expanded", String(on)); b.nextElementSibling.hidden = !on; } }
function mark(path) {
  const area = path.split("/")[0];
  if (catalogue.areas.some(a => a.id === area)) expand(area);
  for (const a of document.querySelectorAll("#nav a, #nav button")) {
    const on = a.dataset.area ? a.dataset.area === path : a.getAttribute("href") === `#/${path}`;
    if (on) { a.setAttribute("aria-current", "page"); a.scrollIntoView({ block: "nearest" }); } else a.removeAttribute("aria-current");
  }
}
export function pin(path) { const p = kept.read("pins"); kept.write("pins", p.includes(path) ? p.filter(x => x !== path) : [...p, path]); nav(); mark(where().path); }
export const pinned = path => kept.read("pins").includes(path);
function sideways(on) { $("#side").classList.toggle("open", on); $("#shade").hidden = !on; $("#menu").setAttribute("aria-expanded", String(on)); if (on) $("#system").focus(); }

/* The command line: a command, or words to search by */
const MEANS = { kill: "end", stop: "end", show: "display", list: "work", remove: "delete", erase: "delete", edit: "change", reset: "change", make: "create", new: "create", printer: "writer", password: "user profile", login: "user profile", spool: "spooled", reboot: "power", restart: "power", ipl: "power", shutdown: "power" };
const DOING = /^(kill|stop|reset|end|start|show|display|list|work|with|remove|delete|erase|edit|change|make|create|new|add|hold|release|a|an|the|my|all|of|to|in)$/;
export function search(text) {
  const t = text.trim().toLowerCase(), words = t.split(/\s+/).filter(Boolean);
  if (!words.length) return { commands: [], pages: [] };
  // Without its ending, so "library" finds "libraries". 2 for a whole word, 1 for part of one.
  const stem = w => w.length > 3 ? w.replace(/(ies|y|s)$/, "") : w;
  const fit = (s, w) => Math.max(...[w, MEANS[w]].filter(Boolean).map(stem).map(w => !s.includes(w) ? 0 : ` ${s.replace(/[^a-z0-9]+/g, " ")} `.replace(/(ies|y|s)(?= )/g, "").includes(` ${w} `) ? 2 : 1));
  const fits = (s, ws) => { const n = ws.map(w => fit(s, w)); return n.length && n.every(Boolean) ? n.reduce((a, b) => a + b) / n.length : 0; };
  // A page is named for a thing, not for what's done to it.
  const nouns = words.filter(w => !DOING.test(w));
  const commands = [];
  for (const [name, [about]] of Object.entries(catalogue.commands)) {
    const n = name.toLowerCase(), a = about.toLowerCase();
    const score = n === words[0] ? 0 : words.length === 1 && n.startsWith(t) ? 1 : fits(a, words) ? 6 - 2 * fits(a, words) + a.length / 100 - (/^(WRK|CHGUSRPRF)/.test(name) ? 0.5 : 0) : words.length === 1 && n.includes(t) ? 7 : -1;
    if (score >= 0) commands.push([score, name]);
  }
  const found = [...pages.values()].map(p => [fits(p.name.toLowerCase(), nouns) * 2 || fits(`${p.name} ${p.area.name}`.toLowerCase(), nouns), p]).filter(x => x[0]).sort((a, b) => b[0] - a[0] || a[1].name.length - b[1].name.length).map(x => x[1]);
  return { commands: commands.sort((a, b) => a[0] - b[0] || a[1].localeCompare(b[1])).map(c => c[1]), pages: found };
}
const field = $("#command"), found = $("#found");
function suggest() {
  const text = field.value, out = [];
  const page = p => h("a", { role: "option", class: "page", href: `#/${p.path}` }, h("span", {}, p.name), h("span", { class: "dim" }, p.area.name));
  if (!text.trim()) {
    const r = kept.read("recent").filter(p => pages.has(p));
    if (r.length) out.push(h("h3", {}, "Recent"), ...r.map(p => page(pages.get(p))));
    else out.push(h("p", {}, "Type a command, such as WRKACTJOB, or what you want to do."));
  } else {
    const s = search(text), typed = parse(text), exact = typed.name in catalogue.commands;
    const command = n => h("a", { role: "option", href: `#/command/${encodeURIComponent(n)}${views.params(n === typed.name ? { ...typed.given, ...Object.fromEntries(typed.loose.map((v, i) => [`${i + 1}`, v])) } : {})}` }, h("code", {}, n), h("span", {}, catalogue.commands[n]?.[0] ?? "Prompt this command"), h("span", { class: "dim" }, home.get(n)?.name ?? ""));
    const c = s.commands.filter(n => n !== typed.name); if (exact) c.unshift(typed.name);
    const show = [s.pages.length && [h("h3", {}, "Pages"), ...s.pages.slice(0, 5).map(page)], c.length && [h("h3", {}, c.length > 12 ? `Commands, 12 of ${c.length}` : "Commands"), ...c.slice(0, 12).map(command)]].filter(Boolean);
    out.push(...(exact ? show.reverse() : show).flat());
    // One of their own, perhaps.
    if (!exact && /^([A-Z$#@][A-Z0-9$#@_.]{0,9}\/)?[A-Z$#@][A-Z0-9$#@_.]{0,9}$/.test(typed.name) && (!out.length || /[/(]/.test(text))) out.push(command(typed.name));
    if (!out.length) out.push(h("p", {}, "Nothing matches. Try a shorter word."));
  }
  found.replaceChildren(...out);
  found.querySelectorAll("a").forEach((a, i) => { a.id = `found-${i}`; a.tabIndex = -1; });
  open(true);
  pick(text.trim() ? 0 : -1);
}
function open(on) { found.hidden = !on; field.setAttribute("aria-expanded", String(on)); if (!on) field.removeAttribute("aria-activedescendant"); }
function pick(n) {
  const all = [...found.querySelectorAll("a")];
  all.forEach((a, i) => a.setAttribute("aria-selected", String(i === n)));
  if (all[n]) { field.setAttribute("aria-activedescendant", all[n].id); all[n].scrollIntoView({ block: "nearest" }); } else field.removeAttribute("aria-activedescendant");
}
function go() {
  const a = found.hidden ? null : found.querySelector("[aria-selected=true]");
  if (!a) return;
  location.hash = a.getAttribute("href");
  field.value = ""; open(false); field.blur();
}
field.addEventListener("input", suggest);
field.addEventListener("focus", suggest);
field.addEventListener("blur", () => setTimeout(() => { if (document.activeElement !== field) open(false); }, 150));
field.addEventListener("keydown", e => {
  const all = [...found.querySelectorAll("a")], now = all.findIndex(a => a.getAttribute("aria-selected") === "true");
  if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); if (found.hidden) suggest(); else pick((now + (e.key === "ArrowDown" ? 1 : -1) + all.length) % all.length); }
  else if (e.key === "F4") { e.preventDefault(); go(); }
  else if (e.key === "Escape") { e.stopPropagation(); if (field.value) { field.value = ""; suggest(); } else field.blur(); }
});
found.addEventListener("click", e => { if (e.target.closest("a")) { field.value = ""; open(false); field.blur(); } });
$("#line").addEventListener("submit", e => { e.preventDefault(); go(); });

addEventListener("keydown", e => {
  const typing = /^(INPUT|SELECT|TEXTAREA)$/.test(document.activeElement?.tagName);
  if (e.key.toLowerCase() === "k" && (e.ctrlKey || e.metaKey) || e.key === "/" && !typing) { e.preventDefault(); field.focus(); field.select(); }
  else if ((e.key === "Escape" || e.key === "F12" && where().command) && !e.defaultPrevented) { if (where().command) { e.preventDefault(); closeCommand(); } else sideways(false); }
});
$("#menu").addEventListener("click", () => sideways(!$("#side").classList.contains("open")));
$("#shade").addEventListener("click", () => sideways(false));
$(".skip").addEventListener("click", e => { e.preventDefault(); $("#main").focus(); });

/** Trade the code in the address for a token. It works once, so it's taken out of the address. */
async function enter() {
  const code = location.hash.slice(6);
  history.replaceState(null, "", "#/");
  try { key.set((await ask("enter", { code })).token); } catch { /* A token from before may still do. */ }
}
async function begin() {
  try {
    if (!catalogue) {
      [catalogue, system, lists] = await Promise.all([get("/catalogue.json"), get("/system.json"), get("/lists.json")]);
      for (const area of catalogue.areas) for (const p of area.pages) {
        p.area = area; p.path = `${area.id}/${p.id}`;
        pages.set(p.path, p);
        for (const c of p.commands) home.set(c, p);
      }
      $("#system-name").textContent = document.title = system.name;
      $("#production").hidden = !system.production;
      nav();
      addEventListener("hashchange", route);
    }
    ask.locked = false;
    user = (await ask("state")).user;
    $("#user").textContent = user;
    route.drawn = undefined;
    route();
  } catch (e) { if (!ask.locked) $("#main").replaceChildren(h("h1", {}, "The console couldn't start"), h("p", { class: "dim" }, e.message)); }
}
if (/^#code=/.test(location.hash)) await enter();
await begin();
