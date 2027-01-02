// A command's prompts: read from the system's own description of it, and turned
// back into a command. Nothing here draws anything.

const texts = (e, tag) => [...e.children].filter(c => c.tagName === tag).flatMap(c => [...c.children].map(v => ({ text: v.getAttribute("Val"), as: (v.getAttribute("MapTo") ?? "").trim() })));
/** A parameter, or a part of one. */
function node(e) {
  const a = k => e.getAttribute(k), one = texts(e, "SngVal"), special = texts(e, "SpcVal"), values = texts(e, "Values"), type = a("Type");
  return {
    key: a("Kwd"), label: a("Prompt") || a("Kwd") || "", type, min: Number(a("Min") ?? 0), max: Number(a("Max") ?? 1), at: Number(a("PosNbr") ?? 0), length: Number((a("Len") ?? "").split(/[ .,]/)[0]) || 0,
    dft: a("Dft") ?? "", one: one.map(v => v.text), choices: [...special, ...values].map(v => v.text), as: new Map([...one, ...special, ...values].map(v => [v.as, v.text])),
    fixed: a("Rstd") === "YES" && type !== "ELEM" && type !== "QUAL" && values.length + special.length + one.length > 0, secret: a("DspInput") === "NO", mixed: a("Case") === "MIXED", hint: a("Choice") ?? "",
    about: ["IsFile", "IsPgm", "IsDtaAra"].find(n => a(n) && a(n) !== "NO") ?? "",
    more: a("PmtCtl") === "PMTRQS", constant: a("Constant") !== null || type === "NULL" || type === "ZEROELEM",
    parts: [...e.children].filter(c => c.tagName === "Elem" || c.tagName === "Qual").map(node),
    when: [...e.children].filter(c => c.tagName === "PmtCtl").map(c => ({ key: c.getAttribute("CtlKwd"), rel: c.getAttribute("NbrTrueRel"), n: Number(c.getAttribute("NbrTrue") ?? 0), or: c.getAttribute("LglRel") === "OR", tests: [...c.children].map(t => ({ rel: t.getAttribute("Rel"), value: (t.getAttribute("CmpVal") ?? "").trim() })) })),
  };
}
/** What the system says about a command. */
export function read(xml) {
  const doc = new DOMParser().parseFromString(xml, "application/xml"), cmd = doc.querySelector("Cmd");
  if (!cmd || doc.querySelector("parsererror")) throw new Error("The system's description of this command couldn't be read");
  return { name: cmd.getAttribute("CmdName"), prompt: cmd.getAttribute("Prompt") ?? "", batch: cmd.getAttribute("ExecBatch") !== "NO", parms: [...cmd.children].filter(c => c.tagName === "Parm").map(node).filter(p => !p.constant) };
}

/* What has been filled in: "one" a value, "qual" a name and its library, "elem" some parts, and "list" several of those. */
const single = p => p.type === "QUAL" ? { kind: "qual", parts: p.parts.map(q => q.constant ? "" : q.dft) } : p.type === "ELEM" ? { kind: "elem", one: "", parts: p.parts.map(start) } : { kind: "one", value: "" };
/** One more for a list. */
export const another = p => { const v = single(p); if (v.kind === "one" && p.fixed) v.value = p.choices[0] ?? ""; return v; };
/** As the command has it when nothing is said. */
export function start(p) {
  const list = v => p.max > 1 ? { kind: "list", items: [v] } : v;
  if (p.dft && (p.type === "ELEM" || p.type === "QUAL" || p.max > 1)) return take(p, p.dft);
  const v = single(p);
  if (v.kind === "one") v.value = p.dft;
  return list(v);
}

/** Split at blanks, but not inside quotes or parentheses. */
export function split(s, by = /\s/) {
  const out = [""]; let deep = 0, quoted = false;
  for (const c of s) { if (c === "'") quoted = !quoted; else if (!quoted) deep += c === "(" ? 1 : c === ")" ? -1 : 0; if (!quoted && !deep && by.test(c)) out.push(""); else out[out.length - 1] += c; }
  return by.test("/") ? out : out.filter(Boolean);
}
const bare = s => /^\(.*\)$/s.test(s) && split(s).length === 1 ? s.slice(1, -1).trim() : s;
const RAW = /^(CMD|CMDSTR)$/;
/** Read a value as it's written in a command. */
export function take(p, text) {
  text = text.trim();
  if (!text) return start({ ...p, dft: "" });
  const item = s => {
    if (p.type === "QUAL") { const names = p.one.includes(s.toUpperCase()) ? [s] : split(s, /\//).reverse(); return { kind: "qual", parts: p.parts.map((q, i) => names[i] ?? (i && names.length === 1 && !s.startsWith("*") ? q.dft : "")) }; }
    if (p.type === "ELEM") { const t = bare(s); if (p.one.includes(t.toUpperCase())) return { kind: "elem", one: t.toUpperCase(), parts: p.parts.map(start) }; const all = split(t); return { kind: "elem", one: "", parts: p.parts.map((q, i) => all[i] && all[i] !== "*N" ? take(q, all[i]) : start(q)) }; }
    // A list may give a whole name where only the object's is wanted.
    return { kind: "one", value: /NAME$|^GENERIC$/.test(p.type) && /^[^'/]+\/[^'/]+$/.test(s) ? s.split("/")[1] : s };
  };
  if (p.max <= 1) return item(p.type === "ELEM" || RAW.test(p.type) ? text : bare(text));
  const all = split(bare(text));
  return { kind: "list", items: p.type === "ELEM" && all.length > 1 && !all[0].startsWith("(") ? [item(text)] : all.map(item) };
}

const isName = v => /^[A-Z$#@À-ÖØ-Þ][A-Z0-9$#@_.À-ÖØ-Þ]*\*?$/i.test(v);
/** A value as CL has to have it: in quotes if it would be read as something else. */
export function quote(p, v) {
  v = v.trim();
  if (!v || RAW.test(p.type) || /^X?'.*'$/is.test(v)) return v;
  const up = v.toUpperCase();
  if (p.choices.includes(up) || p.one.includes(up) || /^\*[A-Z0-9]*$/.test(up) || /^&[A-Z][A-Z0-9]*$/.test(up)) return up;
  if (/^[+-]?\d+([.,]\d+)?$/.test(v)) return v;
  if (/NAME$|^GENERIC$/.test(p.type) && p.type !== "PNAME" && isName(v)) return up;
  if (/^[A-Z$#@][A-Z0-9$#@_]*$/.test(p.mixed ? v : up)) return p.mixed ? v : up;
  return `'${v.replaceAll("'", "''")}'`;
}
/** What's filled in, as it goes in the command. With `show`, passwords are hidden. */
export function write(p, v, show) {
  if (v.kind === "list") { const all = v.items.map(i => write({ ...p, max: 1 }, i, show)).filter(Boolean); return p.type === "ELEM" ? all.map(t => p.one.includes(t) ? t : `(${t})`).join(" ") : all.join(" "); }
  if (v.kind === "one") { const t = quote(p, v.value); return show && p.secret && t && !t.startsWith("*") ? "(hidden)" : t; }
  if (v.kind === "qual") {
    const all = v.parts.map((x, i) => quote(p.parts[i], x));
    if (!all[0] || p.one.includes(all[0])) return all[0] ?? "";
    // The library isn't worth saying if it's the one the command uses anyway.
    return all.filter((x, i) => x && !(i === all.length - 1 && i > 0 && x === p.parts[i].dft)).reverse().join("/");
  }
  if (v.one) return v.one;
  const all = v.parts.map((x, i) => { const t = write(p.parts[i], x, show); return t && (x.kind === "elem" && !x.one || x.kind === "list" && x.items.length > 1) ? `(${t})` : t; });
  while (all.length && !all.at(-1)) all.pop();
  return all.map(t => t || "*N").join(" ");
}
/** What a parameter is now, as the system says it, ready to show. Null if this prompt couldn't say it that way. */
export function present(p, text) {
  const v = take(p, text);
  const sound = (p, v) => v.kind === "list" ? v.items.length <= p.max && v.items.every(i => sound({ ...p, max: 1 }, i))
    : v.kind === "qual" ? true
    : v.kind === "elem" ? Boolean(v.one) || v.parts.every((x, i) => sound(p.parts[i], x))
    : !p.fixed || [...p.choices, ...p.one].includes(v.value.toUpperCase());
  // Without its quotes, where they'd come back by themselves.
  const plain = (p, v) => {
    if (v.kind === "list") v.items.forEach(i => plain({ ...p, max: 1 }, i));
    else if (v.kind === "elem") v.parts.forEach((x, i) => plain(p.parts[i], x));
    else if (v.kind === "one" && /^'.*'$/s.test(v.value)) { const t = v.value.slice(1, -1).replaceAll("''", "'"), q = quote(p, t); if (q === v.value || q === t) v.value = t; }
    return v;
  };
  return sound(p, v) ? plain(p, v) : null;
}
/* What a name is of, by the parameter it's in. The description doesn't say, other than for files, programs and data areas. */
const OF = [
  [/^(SRVPGM|BNDSRVPGM)$/, "*SRVPGM"], [/PGM$|^(VLDCKR|FMTSLR)$/, "*PGM"], [/^SBSD?$/, "*SBSD"], [/FILE$|^(SAVF|SGNDSPF)$/, "*FILE"], [/MBR$/, "member"],
  [/LIBL?E?$/, "*LIB"], [/JOBD$/, "*JOBD"], [/JOBQ$/, "*JOBQ"], [/OUTQ$/, "*OUTQ"], [/MSGQ$/, "*MSGQ"], [/MSGF$/, "*MSGF"], [/^DTAARA$/, "*DTAARA"], [/DTAQ$/, "*DTAQ"], [/^CLS$/, "*CLS"], [/^CMD$/, "*CMD"],
  [/^(USRPRF|USER|OWNER|NEWOWN|OLDOWN|CUROWN|GRPPRF|SUPGRPPRF|PGP|NEWPGP|REFUSER|TOUSR)$/, "*USRPRF"], [/^AUTL$/, "*AUTL"], [/^JRN$/, "*JRN"], [/^JRNRCV$/, "*JRNRCV"], [/^BNDDIR$/, "*BNDDIR"], [/^MODULE$/, "*MODULE"],
  [/^(DEVD?|PRTDEV|WTR)$/, "*DEVD"], [/^CTLD?$/, "*CTLD"], [/^(LIND|LINE)$/, "*LIND"], [/PNLGRP$/, "*PNLGRP"], [/^(INLMNU|MENU)$/, "*MENU"], [/^(SRTSEQ|TBL)$/, "*TBL"], [/^TIMZON$/, "*TIMZON"], [/^IMGCLG$/, "*IMGCLG"], [/^EDTD$/, "*EDTD"], [/^MODD$/, "*MODD"], [/^COSD$/, "*COSD"], [/^NWSD$/, "*NWSD"], [/^USRSPC$/, "*USRSPC"], [/^USRIDX$/, "*USRIDX"],
  [/^SYSVAL$/, "sysval"], [/^FCNID$/, "function"], [/^OBJ$|OBJ$/, "*"],
];
/** What kind of thing a name is, or "". `key` is the parameter's, and `all` the command's. */
export function kindOf(p, key, all) {
  if (/^NEW(OBJ|MBR|FILE|LIB|PGM)$/.test(key)) return "";
  if (key === "JOB" && p.type === "QUAL") return p.parts.length === 3 ? "job" : "";
  if (key === "SYSVAL" || key === "FCNID") return key === "SYSVAL" ? "sysval" : "function";
  const t = p.type === "QUAL" ? p.parts[0]?.type : p.type;
  if (!/^(S|C)?NAME$|^GENERIC$/.test(t ?? "")) return "";
  // There it's a SPOOL file.
  if (/FILE$/.test(key) && (key === "SPLFILE" || key === "FILE" && all.some(q => q.key === "SPLNBR"))) return "";
  if (p.about) return { IsFile: "*FILE", IsPgm: "*PGM", IsDtaAra: "*DTAARA" }[p.about];
  return OF.find(([r]) => r.test(key))?.[1] ?? "";
}
/** Whether a parameter has a place, given what the others say. */
export function fits(p, now, changed) {
  if (!p.when.length) return true;
  const first = v => v.kind === "list" ? first(v.items[0] ?? { kind: "one", value: "" }) : v.kind === "one" ? v.value : v.kind === "qual" ? v.parts[0] : v.one || (v.parts[0] ? first(v.parts[0]) : "");
  const than = (rel, a, b) => { const [x, y] = a !== "" && b !== "" && !isNaN(a) && !isNaN(b) ? [Number(a), Number(b)] : [a, b]; return { EQ: x === y, NE: x !== y, GT: x > y, GE: x >= y, LT: x < y, LE: x <= y }[rel] ?? false; };
  return p.when.reduce((so, w, i) => {
    const c = now.get(w.key); if (!c) return so;
    const value = first(c.value).toUpperCase(), kept = [...c.parm.as].find(([, t]) => t === value)?.[0] ?? value;
    const n = w.tests.filter(t => t.rel === "SPCFD" ? changed(w.key) : t.rel === "UNSPCFD" ? !changed(w.key) : than(t.rel, value, t.value) || than(t.rel, kept, t.value) && t.rel === "EQ").length;
    const yes = w.rel === "ALL" ? n === w.tests.length : than(w.rel, String(n), String(w.n));
    return i === 0 ? yes : w.or ? so || yes : so && yes;
  }, true);
}
/** `CHGJOB JOB(X) RUNPTY(30)` as a name, its keywords, and values without one. */
export function parse(line) {
  const all = split(line.trim()), given = {}, loose = [];
  const name = (/^[^(]+/.exec(all[0] ?? "")?.[0] ?? "").toUpperCase();
  if (all[0] && all[0].length > name.length) all[0] = all[0].slice(name.length); else all.shift();
  for (const t of all) { const m = /^([A-Za-z][A-Za-z0-9]*)\((.*?)\)?$/s.exec(t); if (m) given[m[1].toUpperCase()] = m[2]; else loose.push(t); }
  return { name, given, loose };
}
