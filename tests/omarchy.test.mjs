// node --test tests/omarchy.test.mjs
import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import vm from "node:vm"

const dir = new URL("../omarchy/", import.meta.url)
const read = (name) => readFileSync(new URL(name, dir), "utf8")
const Model = vm.createContext({})
vm.runInContext(read("Model.js").replace(".pragma library", ""), Model)
const parse = (raw) => JSON.parse(JSON.stringify(Model.parse(typeof raw === "string" ? raw : JSON.stringify({ ok: true, ...raw }))))

test("bad input keeps the last state", () => {
  for (const line of ["", "nonsense", "null", "[]", '{"ok":false}', " ".repeat(70000)]) assert.equal(parse(line), null)
})

test("odd values fall back to safe ones", () => {
  const s = parse({ caution: "$(id)", auto: "yes", history: "x", languages: [{ code: "en; id", installed: false }, { code: "uk", installed: false }, null] })
  assert.deepEqual(s, { paused: false, excluded: false, caution: "normal", until: 0, app: "", appEnabled: false, appLocked: false, missing: ["uk"], exceptions: [], recent: [], auto: false, short_words: false, spellcheck: false })
})

test("corrections are bounded and markup stays text", () => {
  const markup = '<img src="https://example.invalid/t">'
  const s = parse({ history: [{ id: 1, from: markup, to: "a\nb\u202e", kind: "typo" }, { id: "2", from: "x" }, ...Array(20).fill({ id: 3, from: "y".repeat(999), to: "" })] })
  assert.equal(s.recent[0].from, markup)
  assert.equal(s.recent[0].to, "a b")
  assert.ok(s.recent.length <= 5 && s.recent.every((c) => c.from.length <= 80))
})

test("only known commands are built", () => {
  assert.equal(Model.setCommand("auto", false), "mislay ctl set auto false")
  assert.equal(Model.setCommand("caution", "high"), "mislay ctl set caution high")
  assert.equal(Model.neverCommand(7), "mislay ctl never 7")
  for (const c of [Model.setCommand("caution", "high; id"), Model.setCommand("auto", "true; id"), Model.setCommand("x", true), Model.neverCommand("7; id")]) assert.equal(c, "")
})

test("words left alone are bounded and cannot split a command", () => {
  const s = parse({ exception_list: [{ word: "$(id);'`", text: "<b>x</b>" }, { word: "two words", text: "" }, { word: 1 }, ...Array(80).fill({ word: "ghbdsn", text: "привіт" })] })
  assert.deepEqual(s.exceptions[0], { word: "$(id);'`", text: "<b>x</b>" })
  assert.ok(s.exceptions.length <= 50 && s.exceptions.every((e) => !/\s/.test(e.word)))
  assert.match(read("BarWidget.qml"), /execArgv\(\["mislay", "ctl", "forget", row\.word\]\)/)
})

test("rows follow the state", () => {
  const ids = (raw, expanded) => Model.rows(Model.parse(JSON.stringify({ ok: true, ...raw })), expanded).map((r) => r.id).join()
  assert.equal(ids({}), "auto,short_words,spellcheck,caution,pause")
  assert.equal(ids({ paused: true, app: "firefox", app_locked: true }), "auto,short_words,spellcheck,caution")
  const full = { app: "firefox", exception_list: [{ word: "a", text: "ф" }], history: [{ id: 3, from: "a", to: "b" }] }
  assert.equal(ids(full), "auto,short_words,spellcheck,caution,app,pause,exceptions,change 3")
  assert.equal(ids(full, true), "auto,short_words,spellcheck,caution,app,pause,exceptions,word a,change 3")
  assert.deepEqual([Model.nextCaution("high", 1, true), Model.nextCaution("high", 1, false), Model.nextCaution("low", -1, false)], ["low", "high", "low"])
})

test("a placeholder inside a value is not filled", () => {
  assert.equal(Model.fill("%1 → %2", ["100%2", "b"]), "100%2 → b")
})

test("every Text shows plain text", () => {
  const blocks = read("BarWidget.qml").split(/(?<!component )\bText \{/).slice(1)
  assert.ok(blocks.length > 0)
  for (const b of blocks) assert.match(b.split("\n").slice(0, 4).join("\n"), /textFormat: Text\.PlainText/)
})

test("catalogs have the same keys and every key used exists", () => {
  const [en, uk] = ["en", "uk"].map((l) => JSON.parse(read(`i18n/${l}.json`)))
  assert.deepEqual(Object.keys(uk), Object.keys(en))
  for (const [, key] of read("BarWidget.qml").matchAll(/strings\.t\("([\w.]+)"\)/g)) assert.ok(key in en, key)
  for (const k of [...Model.switches, ...Model.switches.map((k) => k + ".hint"), ...Model.cautions.map((c) => "caution." + c)]) assert.ok(k in en, k)
})
