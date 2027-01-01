<!-- meshfox:canvas -->
# Meshfox
<!-- meshfox:node id="root" -->

**Documents that do things.**

Write instructions in Markdown, run commands alongside them, and save the results in the same file. Meshfox calls this file a **canvas**.

**You choose how the document reads, how it looks, and what runs first.**

Read it as a page, let Meshfox arrange it as a tree, or lay out cards by hand as a flowchart or Kanban board. You can put **Test** above **Build** to show the test results first and still have the build run before the tests.

[Get started](./docs/get-started.canvas.md) · [Online editor](https://meshfox-editor.orofarne.net/) · [GitHub](https://github.com/orofarne/meshfox)

The online editor lets you read and edit files in your browser. Install Meshfox locally to run commands. Meshfox is in beta.

## Run one step and its dependencies
<!-- meshfox:node id="run-one-step-and-its-dependencies" -->

Suppose your tests need a build. In the [first tutorial](./docs/get-started.canvas.md), two Bash commands print messages so you can see the order without setting up a project.

````markdown
```bash name="build" cache
echo "building..."
```

```bash name="test" cache deps="build"
echo "testing..."
```
````

Ask Meshfox to run `test`. In a fresh session, `deps="build"` makes the build run first.

```text
building...
testing...
```

With `cache`, you can keep each result under its command. Open the file in a Markdown viewer to read the last saved output.

## Get started
<!-- meshfox:node id="get-started" type="file" -->

[Run your first canvas and save the output](./docs/get-started.canvas.md)

## What can you do with a canvas?
<!-- meshfox:node id="what-can-you-do-with-a-canvas" -->

Start with a task you already have. Each example is a Markdown file you can inspect before running it.

### Write a runbook
<!-- meshfox:node id="write-a-runbook" type="file" -->

[Follow a build, test, and deployment sequence across sections](./examples/hello.canvas.md)

### Keep project decisions available to an AI agent
<!-- meshfox:node id="keep-project-decisions-available-to-an-ai-agent" type="file" -->

[Organize notes and check that decisions include a reason](./examples/second-brain.canvas.md)

### Explore a dataset
<!-- meshfox:node id="explore-a-dataset" type="file" -->

[Preview a pandas DataFrame alongside the Python code that produced it](./examples/pandas-dataframe.canvas.md)

### Use cases
<!-- meshfox:node id="use-cases" type="file" -->

[Walk through all three examples with commands and expected results](./docs/use-cases.canvas.md)

## Examples
<!-- meshfox:node id="examples" type="file" -->

[Browse all 29 examples](./examples/README.md)

Choose a task and see what to run, what to expect, and which tools or files you need.

## Documentation
<!-- meshfox:node id="documentation" -->

Use the local web interface to explore a canvas, the terminal to run a named step, or the Model Context Protocol (MCP) to give an agent access to the document.

### Documentation index
<!-- meshfox:node id="docs-index" type="file" -->

[Find a starting point for your task](./DOCS.canvas.md)

### Concepts
<!-- meshfox:node id="concepts" type="file" -->

[See how the document tree, arrows, and dependencies work together](./docs/concepts.canvas.md)

### Guides
<!-- meshfox:node id="guides" type="file" -->

[Find a guide by task](./docs/guides.canvas.md)

### Interfaces
<!-- meshfox:node id="interfaces" type="file" -->

[Compare interfaces for reading, editing, running, and checking a document](./docs/interfaces.canvas.md)

### Command line
<!-- meshfox:node id="command-line" type="file" -->

[Look up commands and options](./CLI.canvas.md)

### Reference
<!-- meshfox:node id="reference" type="file" -->

[Check the file format, variables, and validation rules](./REFERENCE.canvas.md)

### Publishing
<!-- meshfox:node id="publishing" type="file" -->

[Export a PDF, build a static site (experimental), or pack a canvas](./EXPORT.canvas.md)

## Project
<!-- meshfox:node id="project" type="file" -->

[Explore the architecture, build Meshfox, and check dependency notices](./PROJECT.canvas.md)
