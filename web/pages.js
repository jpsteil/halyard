// What goes inside the frame: the home page, areas, lists and commands.
import { h, $, ask, catalogue, pages, home, system, lists, user, kept, pin, pinned, commandHere, closeCommand, toast, where } from "/app.js";
import { forget, picker } from "/picker.js";
import { kindOf, read, start, another, take, write, fits, present } from "/prompts.js";

// A ~ would end the page's part of the address.
export const params = given => { const q = new URLSearchParams(Object.entries(given)).toString().replaceAll("~", "%7E"); return q ? `?${q}` : ""; };
/** Second-level text has its own marks for a new line. */
const tidy = s => s.replace(/\s*&[NPB]\s?/g, "\n").trim();
const trouble = e => h("p", { class: "trouble", role: "alert" }, e.message ?? e);
const waiting = text => h("div", { class: "wait", role: "status" }, text);
const text = c => catalogue.commands[c]?.[0] ?? c;
const plural = (n, one) => `${n.toLocaleString("en-US")} ${one}${n === 1 ? "" : "s"}`;

/* Commands by what they do */
const KINDS = [["Look", /^(DSP|WRK|PRT|CHK|VFY|RTV|QRY|FND|CMP|PING|NETSTAT|DIG|HOST|NSLOOKUP|TRACEROUTE|ANZ|STATFS|LPR)/], ["Create and add", /^(CRT|ADD|GEN|MKDIR|MD$|CPY|COPY|DUP|INS|LOD)/], ["Change", /^(CHG|EDT|SET|RNM|REN$|MOV|UPD|CFG|GRT|RVK|CVT|MRG)/], ["Start, stop and run", /^(STR|END|HLD|RLS|SBM|RUN|CALL|RSM|VRY|PWR|INZ|TFR|DLY|DSC|RRT|SND|RCV|TRC)/], ["Save and restore", /^(SAV|RST|APY)/], ["Delete and remove", /^(DLT|RMV|CLR|DEL$|ERASE|RMDIR|RD$|RCL|UNMOUNT)/]];
const kind = c => KINDS.find(k => k[1].test(c))?.[0] ?? "Other";
const HARM = /^(DLT|RMV|CLR|DEL$|ERASE|RMDIR|RD$|INZ|ENDSBS|ENDSYS|ENDTCP$|ENDHOSTSVR|ENDJOB|PWRDWN|RCLSTG|RVKPUB|RST)/;
export const harmful = c => HARM.test(c);
const SHORT = { HLD: "Hold", RLS: "Release", END: "End", CHG: "Change", DSP: "Display", DLT: "Delete", CLR: "Clear", STR: "Start", RMV: "Remove", CPY: "Copy", MOV: "Move", RNM: "Rename", EDT: "Edit", SAV: "Save", VRY: "Vary on or off", RVK: "Revoke", GRT: "Grant", RGZ: "Reorganize" };
/** A word if it's clear on its own, or the command's whole name. */
const brief = (c, all) => { const v = c.slice(0, 3), s = SHORT[v]; return s && all.filter(x => x.slice(0, 3) === v).length === 1 ? s : text(c); };
/** A command as a line that opens it. */
const does = (c, given) => h("a", { class: `does${harmful(c) ? " harm" : ""}`, href: commandHere(c, given), "data-command": c }, h("span", {}, text(c)), h("code", {}, c));

function head(title, { crumb = [], actions = [] } = {}) {
  return h("div", { class: "head" }, h("div", {}, crumb.length > 0 && h("div", { class: "crumb" }, crumb), h("h1", {}, title)), actions);
}
const tabs = list => h("nav", { class: "tabs", "aria-label": "Parts of this page" }, list.map(([name, href, on]) => h("a", { href, "aria-current": on && "true" }, name)));

/* Lists */
const GOOD = /^(active|run|enabled|ready|released|printing|installed|available|established|listening|current|attached|scheduled|applied|held$|open$|mounted|varied on)/i;
const BAD = /^(msgw|lckw|failed|error|disabled|refused|needs a reply|waiting for a reply|not saved|open$|stopped$)/i;
const WARN = /^(held|waiting|behind|new|not ready|close wait|on job queue|delete|change)/i;
const tone = (s, page = "") => BAD.test(s) && !(s === "Stopped" && page.startsWith("net/")) ? "bad" : s === "Held" && page.endsWith("locks") ? "" : WARN.test(s) ? "warn" : GOOD.test(s) ? "good" : "";
const cell = (v, c, page) => c.state && v ? h("span", { class: `state ${tone(v, page)}` }, v) : v;
const columns = list => list.map(c => ({ name: c.replace(/[>*!]$/, ""), number: c.endsWith(">"), state: c.endsWith("*"), unseen: c.endsWith("!") }));
const order = (a, b) => { const n = s => s !== "" && !isNaN(s.replaceAll(",", "")) ? Number(s.replaceAll(",", "")) : NaN, x = n(a), y = n(b); return isNaN(x) || isNaN(y) ? a.localeCompare(b) : x - y; };
/** A figure as it's read, but not one that names something. */
const figure = (v, c) => c.number && /^\d{5,}$/.test(v) && !/level|page/i.test(c.name) ? Number(v).toLocaleString("en-US") : v;

/** What a list asks for, before the system is asked. */
const last = name => kept.read("asked").find(x => x[0] === name)?.[1];
const begins = (a, query) => query.get(a.name) ?? (a.value === "@USER" ? user : a.value || (last(a.name) ?? ""));

/** The list of a page: search, filter, sort, choose rows and act on them. */
function listing(page, about, given0) {
  const l = { ...about, columns: columns(about.columns), rows: [], complete: true };
  const row = new Set(), box = h("div", { class: "split" }), bar = h("div", { class: "bar" }), scroll = h("div", { class: "scroll", tabIndex: 0, role: "region", "aria-label": page.name });
  const q = where().query, hidden = new Set(kept.read(`hide:${page.path}`));
  let sort = null, find = q.get("find") ?? "", only = "", shown = null, most = 500, state = "loading", turn = 0;
  const values = given0 ?? l.ask.map(a => begins(a, q));
  const given = r => Object.fromEntries(l.key.map(([k, v]) => [k, v.replace(/\{(\d+)\}/g, (_, n) => r[n])]));
  const actions = l.actions.filter(c => c in catalogue.commands);
  const act = (c, rows) => h("button", { class: harmful(c) ? "harm" : undefined, title: `${text(c)} (${c})`, onclick: () => { several = rows.length > 1 ? { command: c, rows: rows.map(given), names: rows.map(r => r[0]) } : null; location.hash = commandHere(c, given(rows[0])); openedHere(); } }, brief(c, l.actions));
  const match = () => {
    const f = l.columns.findIndex(c => c.name === l.filter), t = find.toLowerCase();
    const v = l.rows.filter(r => (!only || r[f] === only) && (!t || r.some(x => x.toLowerCase().includes(t))));
    return sort ? [...v].sort((a, b) => order(a[sort.at], b[sort.at]) * (sort.down ? -1 : 1)) : v;
  };
  const search = h("input", { type: "text", "aria-label": "Filter this list", placeholder: "Filter this list", oninput: e => { find = e.target.value; most = 500; rows(); } });
  search.value = find;
  const f = l.columns.findIndex(c => c.name === l.filter);
  const filter = f >= 0 && h("select", { "aria-label": l.filter, onchange: e => { only = e.target.value; rows(); } });
  const count = h("span", { class: "dim", role: "status" });
  const seen = l.columns.filter(c => !c.unseen);
  const choose = h("details", { class: "columns" }, h("summary", { class: "button" }, "Columns"), h("div", {}, seen.slice(1).map(c => { const b = h("input", { type: "checkbox", onchange: () => { if (b.checked) hidden.delete(c.name); else hidden.add(c.name); kept.write(`hide:${page.path}`, [...hidden]); rows(); } }); b.checked = !hidden.has(c.name); return h("label", {}, b, c.name); })));
  const again = h("button", { onclick: () => load() }, "Refresh");
  const tools = h("div", { class: "end" }, count, again, choose, h("button", { onclick: save }, "Export CSV"));
  function save() {
    const line = r => r.map(v => `"${(/^[=+\-@]/.test(v) && isNaN(v) ? `'${v}` : v).replaceAll('"', '""')}"`).join(",");
    const a = h("a", { href: URL.createObjectURL(new Blob(["\ufeff", [l.columns.map(c => c.name), ...match()].map(line).join("\r\n")], { type: "text/csv" })), download: `${page.id}.csv` });
    a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
  /** Ask the system. What was chosen stays chosen if it's still there. */
  async function load() {
    const empty = l.ask.find((a, i) => !values[i]?.trim());
    if (empty) { state = "asks"; rows(); return; }
    const mine = ++turn, same = r => JSON.stringify(l.key.length ? given(r) : r);
    const had = new Set([...row].map(same)), was = shown && same(shown);
    again.disabled = true;
    if (!l.rows.length) { state = "loading"; rows(); } else count.textContent = "Refreshing";
    try {
      const got = await ask("list", { name: page.path, values });
      if (mine !== turn) return;
      l.rows = got.rows; l.complete = got.complete; state = "";
      row.clear(); for (const r of l.rows) if (had.has(same(r))) row.add(r);
      shown = was ? l.rows.find(r => same(r) === was) ?? null : null;
      if (filter) {
        const all = [...new Set(l.rows.map(r => r[f]).filter(Boolean))].sort();
        if (!all.includes(only)) only = "";
        filter.replaceChildren(h("option", { value: "" }, `${l.filter}: all`), ...all.map(v => h("option", { value: v }, v)));
        filter.value = only;
      }
    } catch (e) { if (mine !== turn) return; l.rows = []; row.clear(); shown = null; state = e; }
    again.disabled = false;
    rows();
  }
  function top() {
    const chosen = l.rows.filter(r => row.has(r));
    // The same height either way, so the list doesn't jump.
    if (chosen.length) bar.replaceChildren(h("strong", {}, `${chosen.length} selected`), ...actions.map(c => act(c, chosen)), h("button", { class: "plain", onclick: () => { row.clear(); rows(); } }, "Clear"));
    else if (!bar.contains(search)) bar.replaceChildren(search, ...(filter ? [filter] : []), tools);
  }
  function details(r) {
    shown = r;
    box.querySelector(".panel")?.remove();
    for (const t of box.querySelectorAll("tbody tr")) t.setAttribute("aria-selected", String(t.of === r));
    if (!r) return;
    const g = given(r), rest = page.commands.filter(c => !l.actions.includes(c) && c !== l.create && !/^(WRK|CRT)/.test(c));
    const go = l.open.map(([name, to]) => h("a", { class: "button", href: `#/${to.replace(/\{(\d+)\}/g, (_, n) => encodeURIComponent(r[n]))}` }, name));
    if (g.JOB && l.key[0][0] === "JOB") go.unshift(h("a", { class: "button", href: `#/job/${g.JOB.split("/").map(encodeURIComponent).join("/")}` }, "Open this job"));
    const panel = h("aside", { class: "panel", "aria-label": "Details" }, h("header", {}, h("h2", {}, r[0]), h("button", { class: "plain", onclick: () => details(null) }, "Close")),
      go.length > 0 && h("p", { class: "fields" }, go),
      h("dl", {}, l.columns.flatMap((c, i) => i && r[i] && !c.unseen ? [h("dt", {}, c.name), h("dd", { class: "help" }, cell(tidy(figure(r[i], c)), c, page.path))] : [])),
      actions.length > 0 && [h("h3", {}, "Actions"), actions.map(c => does(c, g))],
      rest.length > 0 && [h("h3", {}, "More"), rest.slice(0, 12).map(c => does(c, g)), rest.length > 12 && h("a", { class: "does", href: `#/${page.path}?tab=commands` }, `All ${page.commands.length} commands`)]);
    box.append(panel);
    allow(panel, g);
  }
  /** Mark what the user isn't authorized to do to this one. */
  async function allow(panel, g) {
    const links = [...panel.querySelectorAll("a[data-command]")];
    if (!links.length || !l.key.length) return;
    const { no } = await ask("may", { commands: links.map(a => a.dataset.command), given: g }).catch(() => ({ no: {} }));
    for (const a of links) if (no[a.dataset.command]) a.replaceWith(h("span", { class: "does off", title: no[a.dataset.command] }, h("span", {}, text(a.dataset.command)), h("span", { class: "dim" }, "Not authorized")));
  }
  function rows() {
    const v = match(), see = l.columns.map((c, i) => [c, i]).filter(([c]) => !c.unseen && !hidden.has(c.name)), part = v.slice(0, most);
    for (const r of row) if (!v.includes(r)) row.delete(r);
    const all = h("input", { type: "checkbox", "aria-label": "Select all", onchange: () => { for (const r of v) if (all.checked) row.add(r); else row.delete(r); rows(); } });
    all.checked = v.length > 0 && v.every(r => row.has(r));
    all.indeterminate = row.size > 0 && !all.checked;
    const order = i => () => { sort = sort?.at !== i ? { at: i, down: l.columns[i].number } : sort.down === l.columns[i].number ? { at: i, down: !sort.down } : null; rows(); };
    const at = [scroll.scrollLeft, scroll.scrollTop];
    const nothing = () => state === "loading" ? waiting("Asking the system") : state === "asks" ? h("div", { class: "empty" }, `Fill in ${l.ask.filter((a, i) => !values[i]?.trim()).map(a => a.name.toLowerCase()).join(" and ")} above, then press Show.`) : state ? trouble(state) : h("div", { class: "empty" }, l.rows.length ? "Nothing matches that filter." : "Nothing here.");
    scroll.replaceChildren(...(part.length ? [h("table", {}, h("thead", {}, h("tr", {}, actions.length > 0 && h("th", {}, all), see.map(([c, i]) => h("th", { class: c.number && "number", "aria-sort": sort?.at === i && (sort.down ? "descending" : "ascending") }, h("button", { onclick: order(i) }, c.name))))),
      h("tbody", {}, part.map(r => {
        const pick = h("input", { type: "checkbox", "aria-label": `Select ${r[0]}`, onclick: e => e.stopPropagation(), onchange: () => { if (pick.checked) row.add(r); else row.delete(r); rows(); } });
        pick.checked = row.has(r);
        const t = h("tr", { onclick: () => details(shown === r ? null : r) }, actions.length > 0 && h("td", { onclick: e => e.stopPropagation() }, pick),
          see.map(([c, i]) => h("td", { class: c.number && "number", title: r[i].length > 40 && tidy(r[i]) }, i === 0 ? h("button", { class: "plain name", "aria-haspopup": "true" }, r[i] || "(blank)") : cell(figure(r[i].slice(0, 300), c), c, page.path))));
        t.of = r;
        return t;
      }))), v.length > most && h("div", { class: "empty" }, h("button", { onclick: () => { most += 1000; rows(); } }, `Show more of the ${v.length.toLocaleString("en-US")} rows`))].filter(Boolean) : [nothing()]));
    scroll.scrollTo(...at);
    const n = v.length === l.rows.length ? plural(v.length, "row") : `${v.length.toLocaleString("en-US")} of ${plural(l.rows.length, "row")}`;
    count.textContent = state ? "" : l.complete ? n : `${n}, and there are more`;
    top();
    details(v.includes(shown) ? shown : null);
  }
  const out = [bar, box];
  if (l.ask.length && !given0) {
    const fields = l.ask.map((a, i) => { const e = h("input", { type: "text", spellcheck: false, autocapitalize: "off", class: a.kind === "path" && "wide", inputMode: a.kind === "number" ? "numeric" : "text" }); e.value = values[i]; return h("label", {}, a.name, e); });
    out.unshift(h("form", { class: "asks", onsubmit: e => {
      e.preventDefault();
      const v = fields.map(f => f.querySelector("input").value.trim()), set = Object.fromEntries(l.ask.map((a, i) => [a.name, a.kind === "path" ? v[i] : v[i].toUpperCase()]));
      kept.write("asked", [...Object.entries(set).filter(x => x[1] && !x[1].startsWith("*")), ...kept.read("asked").filter(x => !(x[0] in set))].slice(0, 20));
      const to = `#/${page.path}${params(set)}`;
      if (location.hash === to) load(); else location.hash = to;
    } }, fields, h("button", { class: "main" }, "Show")));
  }
  box.append(scroll);
  const ran = () => { if (box.isConnected) load(); else removeEventListener("ran", ran); };
  addEventListener("ran", ran);
  load();
  return out;
}
/** Rows that were chosen for the command that's about to open. */
let several = null;
const openedHere = () => dispatchEvent(new CustomEvent("opened"));

function groups(p) {
  const by = new Map();
  for (const c of p.commands) { const k = kind(c); by.set(k, [...(by.get(k) ?? []), c]); }
  return h("div", { class: "groups" }, [...KINDS.map(k => k[0]), "Other"].filter(k => by.has(k)).map(k => h("section", { class: "group" }, h("h3", {}, k), by.get(k).map(c => does(c)))));
}
export function page(p, query) {
  const l = lists[p.path], tab = l ? query.get("tab") ?? "list" : "commands", on = pinned(p.path);
  const star = h("button", { "aria-pressed": String(on), onclick: () => { pin(p.path); const now = pinned(p.path); star.setAttribute("aria-pressed", String(now)); star.textContent = now ? "Pinned" : "Pin"; } }, on ? "Pinned" : "Pin");
  const create = l?.create && l.create in catalogue.commands && h("button", { class: "main", title: l.create, onclick: () => { several = null; location.hash = commandHere(l.create); openedHere(); } }, text(l.create));
  const top = head(p.name, { crumb: [h("a", { href: `#/${p.area.id}` }, p.area.name)], actions: [star, create] });
  if (!l) return h("div", {}, top, groups(p));
  const bar = tabs([["List", `#/${p.path}`, tab === "list"], [`Commands (${p.commands.length})`, `#/${p.path}?tab=commands`, tab === "commands"]]);
  if (tab === "commands") return h("div", {}, top, bar, groups(p));
  $("#main").className = "fixed";
  const f = document.createDocumentFragment();
  f.append(top, bar, ...listing(p, l));
  return f;
}
export function area(a) {
  return h("div", {}, head(a.name), h("div", { class: "area-pages" }, a.pages.map(p => h("a", { href: `#/${p.path}` }, h("strong", {}, p.name), h("code", {}, p.commands.slice(0, 6).join("  "))))));
}
export const missing = () => h("div", {}, head("There's no such page"), h("p", { class: "dim" }, "Pick an area on the left, or type a command at the top."));

/* One job */
export function jobPage(name, tab) {
  tab ??= "overview";
  const parts = [["overview", "Overview"], ["log", "Job log"], ["stack", "Call stack"], ["locks", "Locks"], ["files", "Open files"], ["spool", "SPOOL files"]];
  const can = ["HLDJOB", "RLSJOB", "CHGJOB", "ENDJOB"], part = parts.find(p => p[0] === tab), path = `job/${tab}`;
  const top = [head(name.split("/").pop(), { crumb: [h("a", { href: "#/work" }, "Work management"), " / ", h("a", { href: "#/work/active-jobs" }, "Active jobs"), " / ", h("span", { class: "mono" }, name)], actions: can.map(c => h("button", { class: harmful(c) && "harm", onclick: () => { several = null; location.hash = commandHere(c, { JOB: name }); openedHere(); } }, brief(c, can))) }),
    tabs(parts.map(([id, label]) => [label, `#/job/${name.split("/").map(encodeURIComponent).join("/")}${id === "overview" ? "" : `?tab=${id}`}`, id === tab]))];
  if (!part) return missing();
  if (tab !== "overview") { $("#main").className = "fixed"; const f = document.createDocumentFragment(); f.append(...top, ...listing({ path, id: tab, name: part[1], commands: [] }, lists[path], [name])); return f; }
  const facts = h("div", {}, waiting("Asking the system")), cs = columns(lists[path].columns);
  const fill = () => ask("list", { name: path, values: [name] }).then(({ rows: [r] }) => facts.replaceChildren(r ? h("dl", { class: "facts" }, cs.flatMap((c, i) => r[i] ? [h("dt", {}, c.name), h("dd", {}, cell(figure(r[i], c), c))] : [])) : h("p", { class: "empty" }, "The system has nothing about this job any more.")), e => facts.replaceChildren(trouble(e)));
  const ran = () => { if (facts.isConnected) fill(); else removeEventListener("ran", ran); };
  addEventListener("ran", ran);
  fill();
  return h("div", {}, top, facts);
}

/* Home */
const SAMPLE = 20_000;
/** Processor use while the console has been open: [time, percent]. */
const trend = [];
export function front() {
  const meter = n => { const i = h("i"); i.style.width = `${Math.min(100, Math.max(0, n))}%`; return h("div", { class: "meter" }, i); };
  const figure = (name, value, unit, share, note, href) => h("a", { class: "figure", href }, h("span", {}, name), h("b", {}, value, h("small", {}, ` ${unit}`)), share !== undefined && meter(share), h("small", {}, note));
  const line = (name, note, state, toneOf, href) => h("a", { href }, h("strong", {}, name), h("span", { class: `state ${toneOf}` }, state), h("span", { class: "dim" }, note));
  const part = (title, link, href, ...inside) => h("section", {}, h("header", {}, h("h2", {}, title), link && h("a", { href }, link)), inside);
  const recent = kept.read("recent").filter(p => pages.has(p)).slice(0, 5), n = s => Number(s).toLocaleString("en-US", { maximumFractionDigits: 1 });
  const figures = h("div", { class: "figures" }, waiting("Asking the system")), wait = h("div", { class: "lines" }, waiting("Looking")), subs = h("div", { class: "lines" }, waiting("Looking")), graph = h("div", {});
  const el = h("div", {}, head("Home"), h("div", { class: "home" }, figures,
    part("Waiting for someone", "All messages", "#/msg/messages", wait), part("Subsystems", "All", "#/work/subsystems", subs), part("Processor use", "", "", graph),
    part(recent.length ? "Recent pages" : "Start here", "", "", h("div", { class: "lines" }, (recent.length ? recent : ["work/active-jobs", "print/spool-files", "sec/user-profiles", "obj/objects", "work/job-schedule"]).map(p => pages.get(p)).map(p => h("a", { href: `#/${p.path}` }, h("strong", {}, p.name), h("span", { class: "dim" }, p.area.name)))))));
  const get = async name => (await ask("list", { name, values: [] })).rows, job = j => `#/job/${j.split("/").map(encodeURIComponent).join("/")}`;
  const now = async () => {
    const [cpu, cpus, pool, mb, jobs, signed, batch, stuck, kb] = (await get("home/figures"))[0] ?? [];
    if (jobs === undefined) throw new Error("The system didn't give its figures");
    if (cpu) { trend.push([Date.now(), Number(cpu)]); if (trend.length > 180) trend.shift(); }
    figures.replaceChildren(
      figure("Processor", cpu ? n(cpu) : "Not known", cpu ? "%" : "", cpu ? Number(cpu) : undefined, plural(Number(cpus), "processor"), "#/work/active-jobs"),
      figure("System disk pool", n(pool), "%", Number(pool), `of ${n(mb / 1000)} GB`, "#/hw/disks-and-disk-pools"),
      figure("Active jobs", n(jobs), "", undefined, `${n(signed)} signed on, ${n(batch)} in batch${Number(stuck) ? `, ${n(stuck)} waiting for a message` : ""}`, "#/work/active-jobs"),
      figure("Memory", n(kb / 1024 / 1024), "GB", undefined, "Main storage", "#/work/memory-and-status"));
    graph.replaceChildren(trend.length > 2 ? chart(trend) : h("p", { class: "dim" }, "This fills in while the page is open."));
  };
  const rest = async () => {
    await Promise.all([
      Promise.all([get("home/waiting"), get("home/stuck")]).then(([w, s]) => wait.replaceChildren(...(w.length + s.length ? [...w.map(r => line(r[0], `From ${r[2] || r[1]}, ${r[3]}`, "Needs a reply", "bad", "#/msg/messages")), ...s.map(r => line(r[0].split("/").pop(), `${r[2]} ${r[3]}`, r[1] === "MSGW" ? "Waiting for a reply" : "Waiting for a lock", r[1] === "MSGW" ? "bad" : "warn", job(r[0])))] : [h("p", { class: "dim" }, "Nothing is waiting.")]))).catch(e => wait.replaceChildren(trouble(e))),
      get("work/subsystems").then(v => subs.replaceChildren(...v.filter(r => /^active$/i.test(r[2])).sort((a, b) => b[3] - a[3]).slice(0, 6).map(r => line(r[0], plural(Number(r[3]), "job"), "Active", "good", "#/work/subsystems")))).catch(e => subs.replaceChildren(trouble(e)))]);
  };
  const tick = async () => {
    if (!document.hidden) try { await now(); } catch (e) { if (!figures.querySelector(".figure")) figures.replaceChildren(trouble(e)); }
    if (el.isConnected) setTimeout(() => el.isConnected && tick(), trend.length ? SAMPLE : 3000);
  };
  // After it's on the page, so that it knows when it has gone.
  setTimeout(() => { tick(); rest(); });
  return el;
}
/** Processor use since the console was opened. */
function chart(v) {
  const svg = (tag, set) => { const e = document.createElementNS("http://www.w3.org/2000/svg", tag); for (const k in set) e.setAttribute(k, set[k]); return e; };
  const from = v[0][0], span = v.at(-1)[0] - from, x = t => (t - from) / span * 100, now = Math.round(v.at(-1)[1]), all = v.map(p => p[1]), top = Math.max(100, ...all);
  const s = svg("svg", { viewBox: "0 0 100 100", preserveAspectRatio: "none", role: "img", "aria-label": `Between ${Math.round(Math.min(...all))}% and ${Math.round(Math.max(...all))}%, and ${now}% now` });
  for (const y of [0, 50, 100]) s.append(svg("line", { class: "grid", x1: 0, x2: 100, y1: 100 - y / top * 100, y2: 100 - y / top * 100 }));
  s.append(svg("path", { d: `M${v.map(([t, n]) => `${x(t)} ${100 - n / top * 100}`).join("L")}` }));
  const at = h("div", { class: "at", hidden: true }), tip = h("div", { class: "tip", hidden: true }), clock = t => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return h("div", { class: "chart", onpointermove: e => {
    const b = s.getBoundingClientRect(), t = from + (e.clientX - b.left) / b.width * span, p = v.reduce((a, c) => Math.abs(c[0] - t) < Math.abs(a[0] - t) ? c : a);
    at.hidden = tip.hidden = false; at.style.left = tip.style.left = `${x(p[0])}%`; tip.classList.toggle("left", x(p[0]) > 60);
    tip.textContent = `${Math.round(p[1])}% at ${clock(p[0])}`;
  }, onpointerleave: () => { at.hidden = tip.hidden = true; } }, s, at, tip, h("div", { class: "axis" }, h("span", {}, clock(from)), h("span", {}, "Lines at 0, 50 and 100%"), h("span", {}, "Now")));
}

/* A command's prompts */
export function command(c, given, over) {
  const many = over && several?.command === c ? several : null; several = null;
  const [about, how = "", releases] = catalogue.commands[c] ?? [], place = home.get(c);
  if (!/^([^/\s]{1,10}\/)?[A-Z$#@À-ÞÄÖÜ][^/\s]{0,9}$/.test(c)) return h("div", { class: "command" }, head(c ? `${c} isn't a command` : "Type a command at the top"));
  const title = h("h1", {}, about ?? c), form = h("div", { class: "form" }, waiting("Asking the system for its prompts")), foot = h("div", { class: "build", hidden: true }), answer = h("div", { class: "answer", hidden: true, tabIndex: -1, role: "region", "aria-label": "What the system said" });
  const buttons = h("span", { class: "fields" });
  const el = h("section", { class: "command" }, h("div", { class: "head" }, h("div", {}, h("div", { class: "crumb" }, h("span", { class: "mono" }, c), place && [" in ", h("a", { href: `#/${place.path}` }, place.name)]), title), buttons, releases && h("a", { class: "button", target: "_blank", rel: "noopener noreferrer", href: `https://www.ibm.com/docs/en/ssw_ibm_i_7${releases.at(-1)}/cl/${c.toLowerCase()}.htm` }, "IBM manual"), over && h("button", { type: "button", class: "plain", onclick: closeCommand }, "Close")), form, answer, foot);
  ask("command", { name: c }).then(({ xml, present: keys }) => { const d = read(xml); if (!about && d.prompt) title.textContent = d.prompt; prompts(d, keys); }).catch(e => form.replaceChildren(trouble(e)));
  return el;

  function prompts(d, keys0) {
    forget();
    const ps = d.parms, now = new Map(), usual = new Map(ps.map(p => [p.key, write(p, start(p))]));
    const begin = () => { for (const p of ps) { const v = given.get(p.key) ?? (p.at ? given.get(String(p.at)) : null); now.set(p.key, { parm: p, value: v ? take(p, v) : start(p) }); } };
    begin();
    /* What's set now, for a change command. Only what differs from it goes in the command. */
    const key = many ? null : keys0, set = new Map(), told = h("p", { class: "note", role: "status", hidden: true });
    let about0 = null, turn = 0, wait = 0;
    const changed = k => { if (!now.has(k)) return false; const t = write(now.get(k).parm, now.get(k).value); return t !== usual.get(k) && t !== set.get(k); };
    const tell = t => { told.hidden = !t; told.textContent = t; };
    const subject = () => JSON.stringify(key.map(k => now.has(k) ? write(now.get(k).parm, now.get(k).value) : ""));
    /** Ask what's set now. After a change, `fresh` takes the system's word over what was typed. */
    async function ask0(fresh) {
      const mine = ++turn, what = subject(), given = Object.fromEntries(key.filter(k => now.has(k)).map((k, i) => [k, JSON.parse(what)[i]]));
      if (key.length) { const ready = key.every(k => given[k] || !(now.get(k)?.parm.min > 0)); if (!ready) return; }
      tell("Reading what's set now");
      let r, e; try { r = await ask("present", { name: c, given }); } catch (x) { e = x; }
      if (mine !== turn || what !== subject()) return;
      if (e) tell(`What's set now couldn't be read, so *SAME stands for it. ${e.message}`);
      else if (!r.values) tell(r.missing ? "The system didn't say what's set now, so *SAME stands for it. Check the name, or it may not be yours to see." : "");
      else {
        for (const [k, t] of Object.entries(r.values)) {
          const p = now.get(k)?.parm;
          if (!p || p.secret || key.includes(k) || !(p.min > 0 || /(^|[ (])\*SAME\b/.test(usual.get(k)))) continue;
          const v = present(p, t), touched = changed(k); if (!v) continue;
          set.set(k, write(p, v));
          if (!touched || fresh) now.get(k).value = v;
        }
        tell(set.size ? `This is how ${r.of || "it"} is set now. Only what you change is sent.` : "");
      }
      asked = null; build();
    }
    /** When it's about something else, what was set on the last one no longer counts. */
    function follow() {
      const s = subject(); if (s === about0) return;
      const first = about0 === null; about0 = s; turn++;
      for (const k of set.keys()) if (!changed(k)) now.get(k).value = start(now.get(k).parm);
      if (set.size) asked = null;
      set.clear(); tell(""); clearTimeout(wait); wait = setTimeout(() => el.isConnected && ask0(), first ? 0 : 500);
    }
    // The rows say what these are.
    const each = p => many && many.rows[0][p.key] !== undefined;
    const shows = p => !each(p) && (fits(p, now, changed) || changed(p.key));
    let more = ps.some(p => p.more && changed(p.key)), keys = false, asked = "";
    const line = (show, row) => c + ps.flatMap(p => {
      const v = row?.[p.key] !== undefined ? write(p, take(p, row[p.key]), show) : shows(p) && (changed(p.key) || p.min > 0) ? write(p, now.get(p.key).value, show) : "";
      return v ? [` ${p.key}(${v})`] : [];
    }).join("");
    const pre = h("pre", { "aria-label": "The command" }), left = h("span", { class: "dim", role: "status" });
    const lacking = () => ps.filter(p => p.min > 0 && shows(p) && !write(p, now.get(p.key).value));
    /** What's on show depends on what other parameters say. */
    const shape = () => ps.filter(shows).map(p => p.key).join();
    function build() {
      if (key) follow();
      const s = shape();
      if (s !== asked) { const a = document.activeElement, id = form.contains(a) && a.id, at = a?.selectionStart; draw(); const e = id && form.querySelector(`#${CSS.escape(id)}`); if (e) { e.focus(); try { if (at !== undefined && at !== null) e.setSelectionRange(at, at); } catch { /* Not a text field. */ } } }
      const t = line(true, many?.rows[0]);
      pre.replaceChildren(h("b", {}, c), t.slice(c.length), many && h("span", { class: "dim" }, `  and ${many.rows.length - 1} more`) || "");
      if (gate.for && gate.for !== JSON.stringify(facts())) { gate.for = ""; gate.replaceChildren(); gate.hidden = true; run.disabled = screen || batch; if (submit) submit.disabled = false; }
      const l = lacking();
      left.textContent = l.length ? `Still needed: ${l.map(p => p.label.toLowerCase()).join(", ")}` : "";
      for (const e of form.querySelectorAll(".parm")) { const k = e.dataset.key, is = changed(k), was = e.querySelector(".was"); e.classList.toggle("changed", is); was.hidden = !is || !set.has(k); was.textContent = was.hidden ? "" : `Set to ${set.get(k)} now`; }
    }

    /* A control for each kind of value. `v` is changed in place. */
    /** There's nothing to choose for what's about to be made. */
    const kindHere = (p, key) => !key || /^CRT/.test(c) && key === ps[0]?.key ? "" : kindOf(p, key, ps);
    /** Which names to ask for. Some depend on what other prompts say. */
    function ask1(of) {
      const said = k => { const f = v => !v ? "" : v.kind === "list" ? f(v.items[0]) : v.kind === "qual" ? v.parts : v.kind === "elem" ? f(v.parts[0]) : v.value; return f(now.get(k)?.value); };
      const at = { kind: of.kind, library: (of.library?.() ?? "").toUpperCase() };
      if (of.kind === "*") { const t = said("OBJTYPE"); at.kind = typeof t === "string" && /^\*[A-Z0-9]+$/i.test(t) ? t.toUpperCase() : "*ALL"; if (at.kind === "*LIB") at.library = ""; }
      if (of.kind === "member") { const k = of.key.replace(/MBR$/, "FILE"), f = said(now.has(k) ? k : "FILE"); if (!Array.isArray(f) || !f[0]) return null; at.file = f[0].toUpperCase(); at.library = (f[1] ?? "").toUpperCase(); }
      return at;
    }
    function one(p, v, id, label, of) {
      const all = [...new Set([...p.one, ...p.choices])], set = e => { v.value = e.target.value; build(); };
      if (p.fixed) {
        const s = h("select", { id, "aria-label": label, onchange: set }, [...(all.includes(v.value) ? [] : [v.value]), ...all].map(o => h("option", { value: o }, o || "Choose")));
        s.value = v.value; return s;
      }
      const i = h("input", { id, "aria-label": label, type: p.secret ? "password" : "text", autocomplete: p.secret ? "new-password" : "off", spellcheck: false, autocapitalize: "off", title: p.hint || undefined, oninput: set, "aria-required": p.min > 0 && "true" });
      // Dots would look like a password someone had typed.
      if (p.secret) { i.placeholder = p.dft; i.value = v.value === p.dft ? "" : v.value; i.addEventListener("input", () => { if (!i.value) { v.value = p.dft; build(); } }); return i; }
      i.value = v.value;
      const names = of?.kind ? () => ask1(of) : () => null;
      if (!all.length && !of?.kind) return i;
      return picker(i, { values: all, about: names, picked: r => { i.value = r[0]; v.value = r[0]; of?.picked?.(r); i.dispatchEvent(new Event("change")); build(); } });
    }
    function control(p, v, id, label, key = p.key) {
      if (v.kind === "one") return h("div", { class: "fields" }, one(p, v, id, label, { kind: kindHere(p, key), key }));
      if (v.kind === "list") {
        const box = h("div", { class: "items" });
        const fill = at => {
          box.replaceChildren(...v.items.map((x, i) => h("div", { class: "fields" }, control({ ...p, max: 1 }, x, i ? undefined : id, i ? `${p.label} ${i + 1}` : label, key), v.items.length > 1 && h("button", { type: "button", class: "plain", "aria-label": `Remove ${i + 1} from ${p.label}`, onclick: () => { v.items.splice(i, 1); fill(); build(); } }, "Remove"))),
            v.items.length < p.max && h("button", { type: "button", onclick: () => { v.items.push(another(p)); fill(true); build(); } }, "Add another") || "");
          if (at) box.children[v.items.length - 1].querySelector("input, select")?.focus();
        };
        fill();
        return box;
      }
      if (v.kind === "qual") {
        const names = p.parts.map((q, i) => i ? q.label || "Library" : label ?? p.label);
        const fields = [], kind = kindHere(p, key);
        const parts = v.parts.map((x, i) => {
          const it = { get value() { return v.parts[i]; }, set value(t) { v.parts[i] = t; } };
          // A name chosen from the library list says which library it was found in.
          const fill = vs => vs.forEach((t, n) => { v.parts[n] = t; const f = fields[n]; if (f) f.value = t; });
          const of = kind === "job" ? { kind, picked: r => fill(r[0].split("/").reverse()) }
            : i === v.parts.length - 1 && i > 0 ? { kind: v.parts.length === 2 ? "*LIB" : "" } : i ? null : { kind, key, library: () => v.parts.length === 2 ? v.parts[1] : "", picked: r => { if (r[1] && v.parts.length === 2) fill([r[0], r[1]]); } };
          const e = one({ ...p.parts[i], min: i ? 0 : p.min, one: i ? [] : p.one }, it, i ? undefined : id, i ? `${names[i]} for ${p.label}` : label, of);
          const input = e.matches("input, select") ? e : e.querySelector("input"); fields[i] = input;
          if (!i) input.addEventListener("change", () => { if (/^[^'/]+(\/[^'/]+)+$/.test(v.parts[0])) { const t = v.parts[0].split("/").reverse(); if (t.length <= p.parts.length) { t.forEach((s, n) => { v.parts[n] = s; }); draw(); build(); } } });
          if (i && p.parts.length > 2) input.placeholder = names[i];
          return e;
        });
        return h("div", { class: "fields" }, parts.map((e, i) => [i > 0 && h("span", {}, p.parts.length === 2 ? "in" : "/"), e]));
      }
      const box = h("div", { class: "items" });
      const fill = () => {
        const pick = p.one.length > 0 && h("select", { id, "aria-label": label, onchange: e => { v.one = e.target.value; fill(); build(); } }, p.one.map(o => h("option", { value: o }, o)), h("option", { value: "" }, "Fill in each part"));
        if (pick) pick.value = v.one;
        box.replaceChildren(...[pick, !v.one && h("div", { class: "group-of", role: "group", "aria-label": p.label }, p.parts.map((q, i) => h("div", { class: "part" }, h("span", {}, q.label, q.min > 0 && h("span", { class: "need" }, " *")), control(q, v.parts[i], !pick && !i ? id : undefined, `${q.label || p.label}`, q.key ?? (i ? undefined : key)))))].filter(Boolean));
      };
      fill();
      return box;
    }
    function draw() {
      asked = shape();
      const row = p => h("div", { class: "parm", "data-key": p.key }, h("label", { for: `p-${p.key}` }, p.label, p.min > 0 && h("span", { class: "need", title: "Required" }, " *"), keys && h("code", {}, p.key)), control(p, now.get(p.key).value, `p-${p.key}`), h("div", { class: "was", hidden: true }));
      const list = ps.filter(shows), at = form.scrollTop;
      form.replaceChildren(...[told, many && h("p", { class: "note" }, `For ${many.rows.length}: ${many.names.slice(0, 8).join(", ")}${many.names.length > 8 ? ` and ${many.names.length - 8} more` : ""}`), ...list.filter(p => !p.more).map(row), !ps.length && h("p", { class: "empty" }, "This command has no parameters."), ...(more && extra ? [h("h3", {}, "Additional parameters"), ...list.filter(p => p.more).map(row)] : [])].filter(Boolean));
      form.scrollTop = at;
    }
    const extra = ps.filter(p => p.more).length;
    const showMore = h("button", { type: "button", "aria-pressed": String(more), title: "F10", onclick: () => { more = !more; showMore.setAttribute("aria-pressed", String(more)); draw(); build(); } }, `Additional parameters (${extra})`);
    const showKeys = h("button", { type: "button", "aria-pressed": "false", title: "F11", onclick: () => { keys = !keys; showKeys.setAttribute("aria-pressed", String(keys)); draw(); build(); } }, "Keywords");
    buttons.replaceWith(...[extra > 0 && showMore, ps.length > 0 && showKeys].filter(Boolean));
    el.addEventListener("keydown", e => {
      if (e.key === "F10" && extra) { e.preventDefault(); showMore.click(); } else if (e.key === "F11" && ps.length) { e.preventDefault(); showKeys.click(); } else if (e.key === "F4") e.preventDefault();
      else if (e.key === "Enter" && e.target.matches("input") && !run.disabled) { e.preventDefault(); run.click(); }
    });

    /* Whether the user may, and whose it is */
    const gate = h("div", { class: "gate", role: "status", hidden: true });
    const facts = row => Object.fromEntries(ps.map(p => [p.key, row?.[p.key] ?? (p.secret ? "" : (t => t === set.get(p.key) ? "" : t)(write(p, now.get(p.key).value)))]).filter(x => x[1]));
    const may = row => ask("may", { commands: [c], given: { ...facts(row), ...(row ?? {}) } }).then(r => ({ no: r.no[c.split("/").pop()], owner: harmful(c) ? r.owner : "" }), () => ({}));
    async function look() {
      if (many) return;
      const f = JSON.stringify(facts()), r = await may();
      if (f !== JSON.stringify(facts()) || !(r.no || r.owner)) return;
      gate.for = f; gate.hidden = false;
      gate.replaceChildren(h("span", { class: `state ${r.no ? "bad" : "warn"}` }, r.no ? `${r.no}.` : `This belongs to ${r.owner}, not to you, and the system would let you do this.`));
      if (r.no) { run.disabled = true; if (submit) submit.disabled = true; }
    }

    /* Running it */
    const harm = harmful(c), screen = how === "screen", batch = how === "batch";
    const run = h("button", { type: "button", class: `main${harm ? " harm" : ""}`, disabled: screen || batch, onclick: () => go(false) }, many ? `Run for ${many.rows.length}` : "Run");
    const submit = !screen && d.batch && c !== "SBMJOB" && h("button", { type: "button", class: batch ? "main" : undefined, title: "Run it in a batch job of its own (SBMJOB)", onclick: () => go(true) }, "Submit as a job");
    const stop = h("button", { type: "button", hidden: true, onclick: () => ask("stop").then(() => toast("Asked the system to stop it"), e => toast(e.message)) }, "Stop");
    function confirm(why, n = many?.rows.length) {
      return new Promise(done => {
        const say = v => { box.remove(); foot.querySelectorAll("button").forEach(b => { b.disabled = false; }); run.disabled = screen || batch; if (v) left.textContent = "Running"; done(v); };
        const no = h("button", { type: "button", onclick: () => say(false) }, "Don't run it");
        const box = h("div", { class: "sure", role: "alertdialog", "aria-label": "Check before running" }, h("p", {}, why), h("div", {}, h("button", { type: "button", class: "main harm", onclick: () => say(true) }, many ? `Run it for ${n}` : "Run it"), no));
        foot.querySelectorAll("button").forEach(b => { b.disabled = true; });
        foot.prepend(box); no.focus();
      });
    }
    async function go(job) {
      const l = lacking();
      if (l.length) { toast(`Fill in ${l[0].label.toLowerCase()} first`); form.querySelector(`#${CSS.escape(`p-${l[0].key}`)}`)?.focus(); return; }
      const wrap = s => job ? `SBMJOB CMD(${s})` : s;
      let sure = false, bad = 0, rows = many?.rows ?? [undefined];
      run.disabled = true; left.textContent = "Checking your authority";
      const can = []; for (const r of rows) can.push(await may(r));
      const named = i => many?.names[i] ?? "This", others = can.map((r, i) => !r.no && r.owner && `${named(i)} belongs to ${r.owner}`).filter(Boolean), refused = can.map((r, i) => r.no && (many ? `${named(i)}: ${r.no}` : r.no)).filter(Boolean);
      run.disabled = screen || batch; build();
      const first = (v, n) => `${v.slice(0, n).join(". ")}${v.length > n ? `, and ${v.length - n} more` : ""}.`;
      if (refused.length) { answer.hidden = false; answer.replaceChildren(trouble(first(refused, 8))); if (refused.length === rows.length) return; }
      rows = rows.filter((_, i) => !can[i].no);
      const all = rows.map(r => [wrap(line(false, r)), wrap(line(true, r))]);
      if (others.length) { if (!await confirm(`${first(others, 6)} ${others.length > 1 ? "They aren't" : "It isn't"} yours, and this may not be possible to undo.`, rows.length)) return; sure = true; }
      else if (job && harm) { if (!await confirm("A job will do this by itself, and it may not be possible to undo.")) return; sure = true; }
      const began = Date.now(), clock = setInterval(() => { left.textContent = `Running, ${Math.round((Date.now() - began) / 1000)} s`; }, 1000);
      const work = on => { run.disabled = on || screen || batch; if (submit) submit.disabled = on; stop.hidden = !on; if (!on) { clearInterval(clock); build(); } };
      work(true); left.textContent = "Running"; answer.hidden = false; if (!refused.length) answer.replaceChildren();
      try {
        for (const [i, [cl, show]] of all.entries()) {
          let r = await ask("run", { command: cl, sure });
          if (r.ask) { stop.hidden = true; left.textContent = ""; clearInterval(clock); if (!await confirm(`This ${r.ask}.`)) { answer.hidden = !answer.childElementCount; break; } sure = true; run.disabled = true; if (submit) submit.disabled = true; stop.hidden = false; r = await ask("run", { command: cl, sure }); }
          if (!r.ok) bad++;
          answer.append(result(r, all.length > 1 && show, /^(DSP|PRT)/.test(c) && !job));
          if (all.length > 1) left.textContent = `${i + 1} of ${all.length}`;
          if (r.ok && !/^(DSP|WRK)/.test(c)) forget();
          if (r.ok && !/^(DSP|WRK)/.test(c)) dispatchEvent(new CustomEvent("ran"));
        }
      } catch (e) { answer.append(trouble(e)); }
      work(false);
      if (key && !job && !bad) ask0(true);
      if (bad && all.length > 1) left.textContent = `${bad} of ${all.length} failed`;
      if (!answer.hidden) answer.focus({ preventScroll: over });
      if (!over) answer.scrollIntoView({ block: "nearest" });
    }
    foot.replaceChildren(pre, gate, ...(screen ? [h("p", { class: "note" }, "This one only works on a 5250 screen. Copy it, then paste it in a terminal tab in Halyard.")] : []), h("div", {}, batch ? [submit, run] : [!screen && run, submit], stop,
      h("button", { type: "button", onclick: () => navigator.clipboard.writeText(line(true, many?.rows[0])).then(() => toast("Copied"), () => toast("The browser didn't allow copying")) }, "Copy"),
      h("button", { type: "button", onclick: () => { begin(); set.clear(); about0 = null; draw(); build(); } }, "Reset"),
      over && !many && h("a", { class: "button", href: `#/command/${encodeURIComponent(c)}${params(Object.fromEntries(given))}` }, "Open as a page"), left));
    foot.hidden = false;
    draw(); build(); look();
    // On what's still to fill in, or else the first prompt.
    if (over) ([...form.querySelectorAll("[aria-required]")].find(i => !i.value) ?? form.querySelector("input, select") ?? run).focus();
  }
}
/** What a command said and printed. */
function result(r, title, shows) {
  const said = (r.messages ?? []).filter(m => m.text !== r.error), out = r.printed ?? [];
  return h("div", {}, title && h("p", { class: "mono dim" }, title),
    r.ok ? !said.length && !out.length && h("p", {}, h("span", { class: "state good" }, "Done"), shows ? " It printed nothing that could be shown here." : " The system had nothing to add.") : h("p", {}, h("span", { class: "state bad" }, "It didn't work"), ` ${r.error}`),
    said.map(m => h("div", { class: `said${m.severity >= 30 ? " bad" : ""}` }, m.id && h("code", {}, m.id), m.text, m.more && h("details", {}, h("summary", {}, "More"), h("div", { class: "help" }, m.more)))),
    out.map(f => h("div", {}, f.error ? trouble(f.error) : h("pre", { tabIndex: 0, "aria-label": f.name }, f.lines.join("\n")),
      f.complete === false && h("p", { class: "note" }, "Only the first part is shown."), f.kept && h("p", { class: "note" }, `Kept as SPOOL file ${f.name}, number ${f.number}, of job ${f.job}.`))));
}
/** A command over the page it was opened from. */
export function popup(c, given) {
  const box = h("div", { class: "box", tabIndex: -1, role: "dialog", "aria-modal": "true", "aria-label": text(c) }, command(c, given, true));
  const shade = h("div", { onpointerdown: e => { if (e.target === shade) closeCommand(); }, onkeydown: e => {
    if (e.key !== "Tab") return;
    const all = [...box.querySelectorAll("a, button, input, select")].filter(x => x.offsetParent), first = all[0], last = all.at(-1);
    if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); } else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
  } }, box);
  // Until its prompts are there.
  requestAnimationFrame(() => { if (!box.contains(document.activeElement)) box.focus(); });
  return shade;
}
