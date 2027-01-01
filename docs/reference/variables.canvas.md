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
| In the root | The whole document | Answers are remembered; the value can also be configured |
| In a child node | That node and its descendants | Answers are remembered until `session reset`; not part of configuration |
| Block argument | One application of the block | Supplied for that call |

Use `env="LIMIT"` on a block to request the variable. A declaration alone does not export the value to every process. Run `meshfox validate` to find references outside the declaring node’s subtree. Use `meshfox configure` to review document-wide inputs.

## Value resolution
<!-- meshfox:node id="value-resolution" -->

For an ordinary input, read the table from top to bottom. The first available value wins. An invalid supplied value produces an error identifying its source. Meshfox does not silently fall back to the next row.

| Order | Source | Example or exception |
| --- | --- | --- |
| 1 | A value for this run | `--var LIMIT=2`, or `--var-from-env LIMIT:CI_LIMIT`. Never saved |
| 2 | Remembered answer | What was typed at a prompt or sent with a form. Not for `ephemeral` |
| 3 | Configured value | `meshfox configure`, or a saved secret. Not for `ephemeral` or child nodes |
| 4 | Shared configuration | Matching `[[env]]` entries |
| 5 | Declaration | `default=` or `default_var=`, unless confirmation is required |
| 6 | Interactive input | Ask for a value if the client supports prompts |

For example, with a configured limit of 5, the block receives 5. After a prompt or form answer of 4 it receives 4. Add `--var LIMIT=2` and that one run receives 2. A value of `two` fails integer validation even if the default is valid.

**The process environment is not a source.** A shell variable reaches a declared variable only through `--var-from-env`, which names it. Blocks still inherit the environment as usual.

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

**Null.** With `nullable`, `--var NAME=@null` explicitly supplies no value. Resolution stops there. The shell variable is unset. An empty string and an empty list are different from null. Use `@@null` for the literal text `@null`.

## Defaults, choices, and storage
<!-- meshfox:node id="defaults-choices-and-storage" -->

| Attribute | Effect |
| --- | --- |
| `required` | A default becomes a suggestion that needs confirmation. A run value, a remembered answer, a configured value, or shared configuration also satisfies it. |
| `ephemeral` | Never remember an answer. It serves the current run only. |
| `required ephemeral` | Ask on every run unless `--var` or shared configuration supplies the value. |
| `default_var="REGION"` | Take the fallback from another variable. |
| `choices="test,prod"` | Offer a fixed set of allowed values for a selection. |
| `choices_var="REGIONS"` | Build the choices from another variable. |
| `suggest=` or `suggest_var=` | Offer completions for text while allowing other answers. |

For a one-time confirmation of an installation path, use `required`. For a deployment target that should not reuse an earlier answer, use `required ephemeral`. Check shared settings if the prompt still does not appear. `session` is the deprecated name of `ephemeral`.

**Forgetting.** A form’s **Reset** removes the answers for its fields. `session reset` removes the answers for child-node variables. Clearing a variable in configuration (`meshfox configure --clear NAME`) removes both its answer and its configured value.

**One run.** `ephemeral` takes precedence over a form field’s `keep` flag. The answer can reach all runs started by that submission. It cannot supply a later run or a file preview. A non-secret answer can still appear in the run history or block output.

**Secrets.** The `secret` flag masks input. A form answer stays in the document worker’s memory. When the worker exits, the answer disappears. Submitting a form never updates the secret store. When you choose to save a secret, the default `secret_store = "plaintext"` can put it in the document’s local environment file. With `secret_store = "keychain"`, Meshfox uses macOS Keychain or the Linux Secret Service. A value already in the document’s environment file takes precedence over the system store.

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
meshfox examples/typed-vars.canvas.md run --fresh --var LIMIT=2 --var VERBOSE=true python report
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
| Select **Add** | Submit the changed values together. Blocks marked `autorun` that consume them start. |
| All triggered blocks succeed | The form’s `reset` flag clears remembered answers except for fields marked `keep`. |
| A triggered block fails | Values remain available for correction. |
| Select **Reset** | Forget all the form’s answers, including the shop. No block starts. |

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

A field you set overrides even `--var` for the rest of the chain. An untouched field keeps its current value. Sending the form also confirms a displayed `required` default when no other source supplies a value.

For example, suppose Meshfox remembers `REGION=eu`. Start a run with `--var REGION=us` and edit only `TARGET` in the form. The remaining steps see `us`. The next run without an override sees `eu` again.

For the full syntax, see **Form fences** and **Variables** in the [file specification](../../SPEC.md).
