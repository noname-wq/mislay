.pragma library

// Turns a line of `mislay ctl watch` into what the widget shows. Everything in it is checked and
// cut to size here: the corrections are text somebody typed or pasted.

var switches = ["auto", "short_words", "spellcheck"]
var cautions = ["low", "normal", "high"]
var maxLine = 65536
var maxRecent = 5
var maxExceptions = 50
var maxText = 80

function label(value) {
  var text = String(value === undefined || value === null ? "" : value).replace(/[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069]+/g, " ").trim()
  return text.length > maxText ? text.slice(0, maxText - 1) + "…" : text
}

function list(value) {
  return Array.isArray(value) ? value : []
}

// null: not a state, keep the last one.
function parse(line) {
  if (String(line).length > maxLine) return null
  var raw
  try { raw = JSON.parse(line) } catch (e) { return null }
  if (!raw || raw.ok !== true) return null

  var info = {
    paused: raw.paused === true,
    excluded: raw.window_excluded === true,
    caution: cautions.indexOf(raw.caution) >= 0 ? raw.caution : "normal",
    until: Number.isSafeInteger(raw.paused_until) && raw.paused_until > 0 ? raw.paused_until * 1000 : 0,
    app: label(raw.app),
    appEnabled: raw.app_enabled === true,
    appLocked: raw.app_locked === true,
    missing: [],
    exceptions: [],
    recent: []
  }
  for (var i = 0; i < switches.length; i++) info[switches[i]] = raw[switches[i]] === true

  list(raw.languages).slice(0, 8).forEach(function(l) {
    if (l && l.installed === false && /^[a-z]{2,3}$/.test(String(l.code))) info.missing.push(l.code)
  })
  list(raw.exception_list).slice(0, maxExceptions).forEach(function(e) {
    if (e && typeof e.word === "string" && /^\S{1,200}$/.test(e.word)) info.exceptions.push({ word: e.word, text: label(e.text) })
  })
  list(raw.history).slice(0, maxRecent).forEach(function(c) {
    if (!c || !Number.isSafeInteger(c.id) || c.id < 0) return
    info.recent.push({ id: c.id, from: label(c.from), to: label(c.to), undone: c.undone === true, manual: c.kind === "manual" })
  })
  return info
}

// The commands the widget may run; "" for anything else.
function setCommand(key, value) {
  var known = key === "caution" ? cautions.indexOf(value) >= 0 : switches.indexOf(key) >= 0 && typeof value === "boolean"
  return known ? "mislay ctl set " + key + " " + value : ""
}

function neverCommand(id) {
  return Number.isSafeInteger(id) && id >= 0 ? "mislay ctl never " + id : ""
}

// Like chained .arg(), but a "%2" inside the first value stays as it is.
function fill(text, values) {
  return text.replace(/%([1-9])/g, function(all, n) { return n <= values.length ? values[n - 1] : all })
}

// The card below its header, top to bottom. Every row is a stop for the cursor; `section` starts a
// new group.
function rows(info, expanded) {
  var out = switches.map(function(key) { return { id: key, kind: "switch", checked: info[key] } })
  out.push({ id: "caution", kind: "caution" })
  if (info.app !== "" && !info.appLocked) out.push({ id: "app", kind: "app", checked: info.appEnabled, section: true })
  if (!info.paused) out.push({ id: "pause", kind: "pause", section: info.app === "" || info.appLocked })
  if (info.exceptions.length > 0) {
    out.push({ id: "exceptions", kind: "exceptions", count: info.exceptions.length })
    if (expanded) info.exceptions.forEach(function(e) { out.push({ id: "word " + e.word, kind: "exception", word: e.word, text: e.text }) })
  }
  info.recent.forEach(function(c, i) {
    out.push({ id: "change " + c.id, kind: "change", change: c, checked: false, section: i === 0 })
  })
  return out
}

function nextCaution(current, step, wrap) {
  var i = cautions.indexOf(current) + step
  return cautions[wrap ? (i + cautions.length) % cautions.length : Math.max(0, Math.min(cautions.length - 1, i))]
}
