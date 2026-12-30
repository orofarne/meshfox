<!-- meshfox:canvas -->
# Documents and navigation
<!-- meshfox:node id="root" -->

Choose a reading layout, link documents, and build a summary that follows the contents of a canvas.

## Keep a document on one page
<!-- meshfox:node id="reading-a-single-node-canvas-as-a-document" -->

Open [the single-node example](../../examples/single-node.canvas.md) in the web interface. The headings inside the root are ordinary Markdown. You can scroll through the whole page and run the example locally.

In a copy, select **Edit** and add a child node. Leave edit mode to see the graph. To read a multi-node canvas as a page, select **Document**. [Concepts](../concepts.canvas.md) shows how to make that view the default.

## Arrange cards on a free-form board
<!-- meshfox:node id="a-free-board-a-group-as-the-root-and-groups-inside-groups" -->

Open [Nested groups](../../examples/nested-groups.canvas.md) and locate **API** in **Backend**. The root is a group, so the board has no outer card in view mode. Each group contains cards or smaller groups.

In a copy, move **Backend** in edit mode. Its children keep their positions relative to the group. Try arranging three groups as a Kanban board. Draw an arrow between cards to show a connection without changing the order in which commands run.

## Open a related canvas
<!-- meshfox:node id="navigating-between-canvases" -->

Open [Hello Project](../../examples/hello.canvas.md) with its neighboring files. Under **Links**, select **Related Canvas**. Its `file` node points to [Variables](../../examples/vars.canvas.md). Use the open control in the local web interface to open another tab, or press `o` in the terminal interface.

If a link breaks after moving a file, check the path from the linking canvas. To run an application in the other document, use the [automation guide](./automation.canvas.md).

## Build a table from tags
<!-- meshfox:node id="computing-a-markdown-table-from-document-tags" -->

Open **Computed tag summary** in [Constraints Demo](../../examples/constraints.canvas.md). A `starlark render` block counts tags and calls `md.table()` to display the counts.

In a copy, give one node a new tag. Check the summary for the new row. The live view updates as you edit. A PDF or static site contains the table as it appeared during export, so export again to publish the change.
