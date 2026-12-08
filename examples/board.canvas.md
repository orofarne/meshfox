<!-- meshfox:canvas -->
# Free board
<!-- meshfox:node id="root" type="group" -->

## Notes
<!-- meshfox:node id="notes" x=40 y=40 w=520 -->

The root of this file is a `group`, so there is no frame and no card around
the document: the three things below are simply placed on a canvas, the way
they would be on a Miro or Obsidian board. Their `x` and `y` are plain canvas
coordinates, because the root's own anchor is the origin.

Open the canvas in the browser and press **Edit** to see the root's frame
(with its add-child and properties buttons) around everything; it is drawn
only while editing and cannot be dragged.

## Placed by hand
<!-- meshfox:node id="placed" x=620 y=40 w=360 -->

This card has an authored position, so it stays where it is.

## Placed automatically
<!-- meshfox:node id="auto" -->

No `x`/`y`: members like this one are stacked in a single column starting at
the origin.

## Backlog
<!-- meshfox:node id="backlog" type="group" x=40 y=320 -->

### Triage
<!-- meshfox:node id="triage" x=0 y=0 w=300 -->

**Backlog** is a group inside the free board (a group's own body is always
empty, so this explanation lives in its members). Its anchor is `(40, 320)`,
its members are placed relative to it, and its frame wraps all of them. This
card is at `(0, 0)` of the group, so at `(40, 320)` on the board.

### Later
<!-- meshfox:node id="later" type="group" x=340 y=0 -->

#### Ideas
<!-- meshfox:node id="ideas" x=0 y=0 w=280 -->

**Later** is a group inside a group: its anchor `(340, 0)` is relative to
**Backlog**, and its members are relative to *it*. This card is at `(0, 0)` of
**Later**, so at `(380, 320)` on the board: 40 + 340 across, 320 + 0 down.

#### Someday
<!-- meshfox:node id="someday" x=0 y=160 w=280 -->

Same group, 160 further down.
