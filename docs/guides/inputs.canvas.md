<!-- meshfox:canvas -->
# Inputs and forms
<!-- meshfox:node id="root" -->

Collect values from a reader, work with dates, and run a block once for each item in a list.

## Collect values in a form
<!-- meshfox:node id="typed-variables-forms-and-file-pickers" -->

Open [the purchase log](../../examples/forms.canvas.md) in the local web interface. Choose a shop, enter an item, and select **Add**. The form submits the fields you edited together. A successful run clears the item and keeps the shop because its field has `keep`. **Reset** clears the remembered answers, including the shop, without recording a purchase.

To inspect the values a script receives, open [Typed values](../../examples/typed-vars.canvas.md). Compare the text environment with `MESHFOX_ENV_JSON`, which preserves numbers, booleans, and lists. [Variables](../../examples/vars.canvas.md) shows how to share settings between blocks.

For paths, open [Video toolbox](../../examples/ffmpeg.canvas.md) with FFmpeg and ffprobe installed. Generate a sample clip, then use **Browse** to choose the input and a new output path. The picker shows files on the computer running Meshfox. In the terminal, use Ctrl+O.

## Measure calendar days and elapsed time
<!-- meshfox:node id="dates-times-and-calendars" -->

In [Dates and times](../../examples/dates.canvas.md), open **Days between two dates**. Set the start to 2026-01-01 and the end to 2026-01-03. Select **Apply**. The difference is two days, or three if you count both dates.

For elapsed time, use **Hours between two moments**. The sample starts at 09:00 with offset +03:00 and ends at 18:30 with offset +01:00 on the same day. That is 06:00 to 17:30 UTC, or 11 hours and 30 minutes. Use `datetime` when those offsets matter.

## Run one step per list item
<!-- meshfox:node id="lists-map-and-reduce" -->

In [Lists](../../examples/lists.canvas.md), the `numbers` block supplies 3, 1, and 2. The dependency `square[n=*$NUMBERS]` binds one value at a time to the argument `n`.

```sh norun
meshfox examples/lists.canvas.md run map total
```

Look for the squares 9, 1, and 4 in that order, followed by a total of 14. The final block receives the original list and computes the sum itself. It does not parse the printed messages from the previous steps.
