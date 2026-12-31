import fs from "node:fs";
import path from "node:path";
import type { Plugin } from "vite";

const MODULE = "virtual:meshfox-examples";

/** The examples built into the editor: the files of `examples/` that
 * `examples.json` names, by file name. A name that is listed twice, or that no
 * file has, fails the build. */
export function readExamples(list: string, dir: string): Array<{ id: string; text: string }> {
  const ids: unknown = JSON.parse(fs.readFileSync(list, "utf8"));
  if (!Array.isArray(ids)) throw new Error(`${list}: expected a list of file names`);
  const seen = new Set<string>();
  return ids.map((id) => {
    if (typeof id !== "string" || path.basename(id) !== id || !id.endsWith(".md")) {
      throw new Error(`${list}: ${JSON.stringify(id)} is not a Markdown file name`);
    }
    if (seen.has(id)) throw new Error(`${list}: ${id} is listed twice`);
    seen.add(id);
    const file = path.join(dir, id);
    if (!fs.existsSync(file)) throw new Error(`${list}: there is no ${file}`);
    return { id, text: fs.readFileSync(file, "utf8") };
  });
}

export function examplesPlugin(): Plugin {
  const list = path.resolve(import.meta.dirname, "examples.json");
  const dir = path.resolve(import.meta.dirname, "../../examples");
  return {
    name: "meshfox-examples",
    resolveId: (id) => (id === MODULE ? `\0${MODULE}` : undefined),
    load(id) {
      if (id !== `\0${MODULE}`) return undefined;
      const examples = readExamples(list, dir);
      this.addWatchFile(list);
      for (const example of examples) this.addWatchFile(path.join(dir, example.id));
      return `export default ${JSON.stringify(examples)};`;
    },
  };
}
