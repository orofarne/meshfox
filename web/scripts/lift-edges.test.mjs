import assert from "node:assert/strict";
import test from "node:test";
import { liftEdges } from "../src/tree.ts";

// root ─ back (group) ─ { api, db (group) ─ { schema } }
//      └ front (group) ─ { ui, form }
const canvas = { nodes: [
  { id: "root", title: "Root", level: 1 },
  { id: "back", title: "Back", level: 2, parent: "root" },
  { id: "api", title: "API", level: 3, parent: "back" },
  { id: "db", title: "DB", level: 3, parent: "back" },
  { id: "schema", title: "Schema", level: 4, parent: "db" },
  { id: "front", title: "Front", level: 2, parent: "root" },
  { id: "ui", title: "UI", level: 3, parent: "front" },
  { id: "form", title: "Form", level: 3, parent: "front" },
] };
const edge = (id, source, target, extra = true) => ({ id, source, target, extra });
const all = new Set(canvas.nodes.map((n) => n.id));
const without = (...ids) => new Set([...all].filter((id) => !ids.includes(id)));

test("an edge with both ends shown is kept as is", () => {
  const r = liftEdges(canvas, all, [edge("e", "api", "ui")]);
  assert.deepEqual(r, { keep: ["e"], lifted: [] });
});

test("an end hidden by a fold lifts to the folded ancestor", () => {
  const r = liftEdges(canvas, without("api", "db", "schema"), [edge("e", "api", "ui")]);
  assert.deepEqual(r.keep, []);
  assert.deepEqual(r.lifted, [{ source: "back", target: "ui", members: ["e"], hiders: ["back"] }]);
});

test("edges landing on the same pair merge, and remember what hides them", () => {
  const visible = without("api", "db", "schema", "ui", "form");
  const r = liftEdges(canvas, visible, [edge("a", "api", "ui"), edge("b", "schema", "form")]);
  assert.equal(r.lifted.length, 1);
  assert.deepEqual(r.lifted[0].members, ["a", "b"]);
  assert.deepEqual(r.lifted[0].hiders.sort(), ["back", "front"]);
});

test("an edge inside one folded group, or from a folded group to its own member, disappears", () => {
  const visible = without("api", "db", "schema");
  const r = liftEdges(canvas, visible, [edge("a", "api", "schema"), edge("b", "back", "api")]);
  assert.deepEqual(r, { keep: [], lifted: [] });
});

test("a hidden structural edge is dropped, never lifted", () => {
  const r = liftEdges(canvas, without("api", "db", "schema"), [edge("s", "back", "api", false)]);
  assert.deepEqual(r, { keep: [], lifted: [] });
});
