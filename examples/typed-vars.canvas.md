<!-- meshfox:canvas -->
# Typed values
<!-- meshfox:node id="root" -->

Environment variables are text. A block that wants real numbers, booleans and
lists reads `MESHFOX_ENV_JSON`, and a `from=` block can answer in JSON by
writing one object to `MESHFOX_VARS_OUT_JSON`. See SPEC.md's "Typed values".

Each section below is the same round trip in another language: `scan` computes
two variables, `report` reads them next to two declared ones. Run one with
`meshfox examples/typed-vars.canvas.md run python report`.

<!-- meshfox:var name="LIMIT" type="int" default="3" -->
<!-- meshfox:var name="VERBOSE" type="bool" default="true" -->

## Python
<!-- meshfox:node id="python" parent="root" -->

Needs `python3`.

<!-- meshfox:var name="PY_FILES" type="list" from="python/scan" -->
<!-- meshfox:var name="PY_TOTAL" type="int" from="python/scan" -->

```python name="scan" interpreter="python3"
import json, os

files = ["notes.txt", "my report, final.txt", "data.csv"]
with open(os.environ["MESHFOX_VARS_OUT_JSON"], "w") as out:
    json.dump({"PY_FILES": files, "PY_TOTAL": len(files)}, out)
```

```python name="report" interpreter="python3" env="LIMIT,VERBOSE,PY_FILES,PY_TOTAL" default
import json, os

env = json.loads(os.environ["MESHFOX_ENV_JSON"])
for name in env["PY_FILES"][: env["LIMIT"]]:
    print(name)
if env["VERBOSE"]:
    print(f"{env['PY_TOTAL']} files in all")
```

## Node
<!-- meshfox:node id="node" parent="root" -->

Needs `node`.

<!-- meshfox:var name="JS_FILES" type="list" from="node/scan" -->
<!-- meshfox:var name="JS_TOTAL" type="int" from="node/scan" -->

```js name="scan" interpreter="node"
const fs = require("fs");

const files = ["notes.txt", "my report, final.txt", "data.csv"];
fs.writeFileSync(
  process.env.MESHFOX_VARS_OUT_JSON,
  JSON.stringify({ JS_FILES: files, JS_TOTAL: files.length }),
);
```

```js name="report" interpreter="node" env="LIMIT,VERBOSE,JS_FILES,JS_TOTAL" default
const env = JSON.parse(process.env.MESHFOX_ENV_JSON);

for (const name of env.JS_FILES.slice(0, env.LIMIT)) console.log(name);
if (env.VERBOSE) console.log(`${env.JS_TOTAL} files in all`);
```

## Nushell
<!-- meshfox:node id="nushell" parent="root" -->

Needs `nu`. The fence's language has to be spelled with `interpreter="nu"`.

<!-- meshfox:var name="NU_FILES" type="list" from="nushell/scan" -->
<!-- meshfox:var name="NU_TOTAL" type="int" from="nushell/scan" -->

```nu name="scan" interpreter="nu"
let files = ["notes.txt" "my report, final.txt" "data.csv"]
{NU_FILES: $files, NU_TOTAL: ($files | length)}
| to json
| save --force $env.MESHFOX_VARS_OUT_JSON
```

```nu name="report" interpreter="nu" env="LIMIT,VERBOSE,NU_FILES,NU_TOTAL" default
let vars = $env.MESHFOX_ENV_JSON | from json

for name in ($vars.NU_FILES | first $vars.LIMIT) { print $name }
if $vars.VERBOSE { print $"($vars.NU_TOTAL) files in all" }
```
