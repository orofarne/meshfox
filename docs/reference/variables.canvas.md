<!-- meshfox:canvas -->
# Variables and forms
<!-- meshfox:node id="root" -->

A **variable** names a value that a block can request. A **form** lets a reader submit several values together. A block can also supply a value to another block.

Use [Inputs and forms](../guides/inputs.canvas.md) for step-by-step examples. The tables below describe what Meshfox does when it prepares a run.

## Declarations and scope
<!-- meshfox:node id="declarations-and-scope" -->

Place a declaration in the body of the node that owns it. Here the default limit is 3.

```html
<!-- meshfox:var name="LIMIT" type="int" default="3" -->
```

| Declaration | Visible to | Lifetime |
| --- | --- | --- |
| In the root | The whole document | Ordinary answers can be cached for later runs |
| In a child node | That node and its descendants | Implicitly `session`, excluded from document-wide configuration |
| Block argument | One application of the block | Supplied for that call |

Use `env="LIMIT"` on a block to request the variable. A declaration alone does not export the value to every process. Run `meshfox validate` to find references outside the declaring node’s subtree. Use `meshfox configure` to review document-wide inputs.

## Value resolution
<!-- meshfox:node id="value-resolution" -->

For an ordinary input, read the table from top to bottom. The first available value wins. An invalid supplied value produces an error identifying its source. Meshfox does not silently fall back to the next row.

| Order | Source | Example or exception |
| --- | --- | --- |
| 1 | Explicit input | `--set LIMIT=2` or a submitted run value |
| 2 | Process environment | `LIMIT=4` in the environment Meshfox reads |
| 3 | Document cache | `.meshfox/<filename>.env`. Skipped for `session` |
| 4 | Saved secret | For a secret without a cache entry. Skipped for `session` |
| 5 | Shared configuration | Matching `[[env]]` defaults still apply to `session` |
| 6 | Declaration | `default=` or `default_var=`, unless confirmation is required |
| 7 | Interactive input | Ask for a value if the client supports prompts |

For example, with a cached limit of 5 and an environment value of 4, the block receives 4. Add `--set LIMIT=2` and it receives 2. A value of `two` fails integer validation even if the default is valid.

**Exceptions.** A variable declared with `from=` gets its value from a producer. A variable declared with `content=` reads the text of a named code fence without executing it. Neither accepts an ordinary override.

## Types
<!-- meshfox:node id="types" -->

| Type | Example | Behavior |
| --- | --- | --- |
| `string` | `London` | Default type. Suggestions can help with entry. |
| `int` | `3` | Accepts integers. |
| `bool` | `true` | Supplies a true or false value. |
| `select` | `debug` | Restricts input to the available choices. |
| `dir` | `./reports` | Selects a directory. |
| `file` | `data.csv` | Use `mode="open"` or `mode="save"`. The `ext` attribute hints at file extensions. |
| `date` | `2026-01-03` | Calendar date without a time zone. |
| `datetime` | `2026-01-03T09:00:00+03:00` | Timestamp with a UTC offset. |
| `list` | `[3,1,2]` | Ordered values. Use `of="int"` for these integers. |

**Paths.** A selected file grants the canvas access to that file. A selected directory can grant access to files beneath it. The local web UI browses the filesystem of the machine running Meshfox.

**Null.** With `nullable`, `--set NAME=@null` explicitly supplies no value. Resolution stops there. The shell variable is unset. An empty string and an empty list are different from null. Use `@@null` for the literal text `@null`.

## Defaults, choices, and storage
<!-- meshfox:node id="defaults-choices-and-storage" -->

| Attribute | Effect |
| --- | --- |
| `required` | A default becomes a suggestion that needs confirmation. An explicit value, environment value, or cached answer can still satisfy the input. |
| `session` | Skip the variable cache. The same answer can serve several blocks in one invocation. |
| `required session` | Ask again on the next invocation unless a higher-priority source supplies the value. |
| `default_var="REGION"` | Take the fallback from another variable. |
| `choices="test,prod"` | Offer a fixed set of allowed values for a selection. |
| `choices_var="REGIONS"` | Build the choices from another variable. |
| `suggest=` or `suggest_var=` | Offer completions for text while allowing other answers. |

For a one-time confirmation of an installation path, use `required`. For a deployment target that should not reuse a cached answer, use `required session`. Check the process environment and shared settings if the prompt still does not appear.

**Secrets.** The `secret` flag masks input. When you choose to save a secret, the default `secret_store = "plaintext"` can put it in the document’s local environment file. With `secret_store = "keychain"`, Meshfox uses macOS Keychain or the Linux Secret Service. A value already in the document cache takes precedence over the system store.

## Pass typed values between blocks
<!-- meshfox:node id="pass-typed-values-between-blocks" -->

In [Typed values](../../examples/typed-vars.canvas.md), the Python block `scan` produces a list of filenames and their count. The declaration `from="python/scan"` on both variables tells Meshfox to prepare them before `report` runs.

| Channel | Direction | Data |
| --- | --- | --- |
| `MESHFOX_VARS_OUT` | Producer writes to this file | Text assignments such as `TOTAL=3` |
| `MESHFOX_VARS_OUT_JSON` | Producer writes to this file | One JSON object with variable names as keys |
| `MESHFOX_ENV_JSON` | Consumer reads this environment variable | JSON object containing requested values and block arguments |

A producer may use both files if each name appears in only one. The consumer still receives ordinary environment variables as text. The JSON object preserves integers, booleans, lists, and null. Dates remain strings. If the object exceeds 96 KiB, Meshfox omits the environment variable and reports the omission.

From a checkout with Python 3 available, run:

```sh norun
meshfox examples/typed-vars.canvas.md run --fresh --set LIMIT=2 --set VERBOSE=true python report
```

```text
notes.txt
my report, final.txt
3 files in all
```

The comma stays inside the second filename because the producer wrote a JSON array. The limit controls how many names appear. The count still covers all three files.

## Submit and reset a form
<!-- meshfox:node id="submit-and-reset-a-form" -->

Each `field` refers to a variable visible from the form’s node. Its type determines the input control. An optional `label` overrides the prompt. Variables supplied through `from=` or `content=` cannot be form fields.

The [purchase log](../../examples/forms.canvas.md) defines this form:

````markdown
```form name="purchase" send="Add" reset
field var="ITEM" label="What did you buy?"
field var="AMOUNT"
field var="SHOP" keep
```
````

| Action | Result |
| --- | --- |
| Type in a field | Edit a draft. No block starts. |
| Select **Add** | Submit the values together. Blocks marked `autorun` that consume them start. |
| All triggered blocks succeed | The form’s `reset` flag restores defaults except for fields marked `keep`. |
| A triggered block fails | Values remain available for correction. |
| Select **Reset** | Restore all fields, including the shop. No block starts. |

Try submitting an empty item in the local web interface. The error leaves the form intact. Enter an item and submit again. The amount returns to 1 and the shop stays selected.

From the CLI, address the form by node ID and form name. This example writes a purchase to a temporary TSV file.

```sh norun
meshfox form submit --canvas examples/forms.canvas.md add-a-purchase purchase --set ITEM=bread --set AMOUNT=2
meshfox form reset --canvas examples/forms.canvas.md add-a-purchase purchase
```

## Pause a run for input
<!-- meshfox:node id="pause-a-run-for-input" -->

When a block lists a form in `deps=`, the chain waits at that step for a fresh answer. **Send** resumes the chain. **Cancel** ends the run with exit code 1 and skips later steps.

In [Lists](../../examples/lists.canvas.md), `rollout` depends on `pick`. Select two regions and keep the two default architectures. Expect four simulated deployments, one for each pair. The commands only print messages.

A submitted form value belongs to the running session. Resetting a field clears that submitted value. The `session` declaration flag separately controls whether ordinary variable resolution consults the document’s variable cache.

For the full syntax, see **Form fences** and **Variables** in the [file specification](../../SPEC.md).
