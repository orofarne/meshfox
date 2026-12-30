<!-- meshfox:canvas -->
# bash vs nushell
<!-- meshfox:node id="root" -->

The same five jobs a canvas block usually does, written twice. Each pair prints
or publishes the same result, so what differs is only the code. Needs `bash`,
`jq` and `nu`.

<!-- meshfox:var name="SLOW_MS" type="int" default="200" -->
<!-- meshfox:var name="SKIP" type="list" default='["health"]' -->

## Summarize JSON
<!-- meshfox:node id="summary" parent="root" -->

A log of requests: average time per route, slowest first.

```bash name="requests"
cat <<'JSON'
[{"route":"search","ms":420},{"route":"login","ms":90},{"route":"search","ms":380},
 {"route":"health","ms":2},{"route":"export page","ms":900},{"route":"login","ms":110}]
JSON
```
```bash name="bash" deps="requests" env="SKIP|lines"
jq -r --arg skip "$SKIP" '
  ($skip | split("\n")) as $skip
  | group_by(.route)
  | map({route: .[0].route, calls: length, avg: (map(.ms) | add / length)})
  | map(select(.route as $r | $skip | index($r) | not))
  | sort_by(-.avg)
  | (["route","calls","avg"], (.[] | [.route, .calls, .avg]))
  | @tsv
' <<'JSON' | column -t -s "$(printf '\t')"
[{"route":"search","ms":420},{"route":"login","ms":90},{"route":"search","ms":380},
 {"route":"health","ms":2},{"route":"export page","ms":900},{"route":"login","ms":110}]
JSON
```

```nu name="nu" env="SKIP"
let skip = ($env.MESHFOX_ENV_JSON | from json).SKIP

'[{"route":"search","ms":420},{"route":"login","ms":90},{"route":"search","ms":380},
  {"route":"health","ms":2},{"route":"export page","ms":900},{"route":"login","ms":110}]'
| from json
| group-by route --to-table
| each {|g| {route: $g.route, calls: ($g.items | length), avg: ($g.items.ms | math avg)} }
| where route not-in $skip
| sort-by avg --reverse
```

## Publish a list
<!-- meshfox:node id="publish" parent="root" -->

The slow routes become a variable, and one application runs per element. Route
names may contain spaces.

<!-- meshfox:var name="BASH_SLOW" type="list" from="publish/bash" -->
<!-- meshfox:var name="NU_SLOW" type="list" from="publish/nu" -->

```bash name="bash" env="SLOW_MS"
printf '%s' '[["search",400],["login",100],["export page",900]]' |
  jq -c --argjson limit "$SLOW_MS" '{BASH_SLOW: map(select(.[1] > $limit) | .[0])}' \
  > "$MESHFOX_VARS_OUT_JSON"
```

```nu name="nu" env="SLOW_MS"
let limit = ($env.MESHFOX_ENV_JSON | from json).SLOW_MS
let slow = [[route ms]; [search 400] [login 100] ["export page" 900]] | where ms > $limit

{NU_SLOW: $slow.route} | to json | save --force $env.MESHFOX_VARS_OUT_JSON
```

```bash name="show" env="BASH_SLOW,NU_SLOW" default
echo "$MESHFOX_ENV_JSON"
```

## Walk files
<!-- meshfox:node id="files" parent="root" -->

Total size per extension in a scratch directory.

```bash name="make"
mkdir -p "${TMPDIR:-/tmp}/mf-vs" && cd "${TMPDIR:-/tmp}/mf-vs" && rm -f ./*
head -c 3000 /dev/zero > a.log
head -c 1000 /dev/zero > b.log
head -c 500 /dev/zero > "my notes.txt"
```

```bash name="bash" deps="make"
cd "${TMPDIR:-/tmp}/mf-vs"
for f in *; do printf '%s %s\n' "${f##*.}" "$(wc -c < "$f")"; done |
  awk '{sum[$1] += $2; n[$1]++} END {for (e in sum) print e, n[e], sum[e]}' |
  sort -k3 -rn
```

```nu name="nu" deps="make"
cd ($env.TMPDIR? | default /tmp | path join mf-vs)
ls
| insert ext {|f| $f.name | path parse | get extension }
| group-by ext --to-table
| each {|g| {ext: $g.ext, files: ($g.items | length), size: ($g.items.size | math sum)} }
| sort-by size --reverse
```

## Fail in the middle
<!-- meshfox:node id="fail" parent="root" -->

The first command of a pipeline fails. Does the block say so?

```bash name="bash"
cat /no/such/file | wc -l
echo "still going"
```

```nu name="nu"
^cat /no/such/file | lines | length
print "still going"
```

## Rich Markdown output
<!-- meshfox:node id="report" parent="root" -->

With `output="markdown"` what a block prints is rendered: here a heading, a
summary line, a table and a checklist. One route has a `|` in its name, which a
table cell has to escape.

```bash name="bash" output="markdown" cache
data='[{"route":"search","ms":400},{"route":"a|b","ms":120},{"route":"export page","ms":900}]'

printf '### Latency report\n\n'
jq -r '"**\(length)** routes, slowest: `\(max_by(.ms).route)`\n"' <<<"$data"
printf '| route | ms |\n| --- | ---: |\n'
jq -r 'sort_by(-.ms)[] | "| \(.route | gsub("\\|"; "\\|")) | \(.ms) |"' <<<"$data"
echo
jq -r '.[] | "- [\(if .ms < 500 then "x" else " " end)] \(.route) is under 500 ms"' <<<"$data"
```

```nu name="nu" output="markdown" cache
let data = [[route ms]; [search 400] ["a|b" 120] ["export page" 900]]

print "### Latency report\n"
print $"**($data | length)** routes, slowest: `($data | sort-by ms | last | get route)`\n"
print ($data | sort-by ms --reverse | to md --pretty)
print ""
for r in $data { print $"- [(if $r.ms < 500 { 'x' } else { ' ' })] ($r.route) is under 500 ms" }
```
