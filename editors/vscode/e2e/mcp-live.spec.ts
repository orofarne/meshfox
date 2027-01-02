import { test, expect } from "@playwright/test";
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { launchVSCode, openMeshfoxCanvas } from "./helpers";

const MESHFOX_BIN = join(import.meta.dirname, "../../../target/debug/meshfox");

class McpClient {
  private nextId = 1;
  private buffer = "";
  private pending = new Map<number, { resolve: (value: any) => void; reject: (error: Error) => void }>();

  private constructor(private process: ChildProcessWithoutNullStreams) {
    process.stdout.setEncoding("utf8");
    process.stdout.on("data", (chunk: string) => {
      this.buffer += chunk;
      for (let newline; (newline = this.buffer.indexOf("\n")) >= 0;) {
        const line = this.buffer.slice(0, newline);
        this.buffer = this.buffer.slice(newline + 1);
        if (!line.trim()) continue;
        const message = JSON.parse(line);
        const pending = this.pending.get(message.id);
        if (!pending) continue;
        this.pending.delete(message.id);
        if (message.error) pending.reject(new Error(JSON.stringify(message.error)));
        else pending.resolve(message.result);
      }
    });
    process.on("exit", (code) => {
      for (const pending of this.pending.values()) pending.reject(new Error(`MCP exited with ${code}`));
      this.pending.clear();
    });
  }

  static async start(workspaceDir: string) {
    const process = spawn(MESHFOX_BIN, ["mcp"], { cwd: workspaceDir, stdio: "pipe" });
    const client = new McpClient(process);
    await client.request("initialize", {
      protocolVersion: "2025-03-26",
      capabilities: {},
      clientInfo: { name: "meshfox-vscode-e2e", version: "1.0.0" },
    });
    process.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
    return client;
  }

  request(method: string, params: object): Promise<any> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.process.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    });
  }

  async tool(name: string, args: object): Promise<any> {
    const result = await this.request("tools/call", { name, arguments: args });
    if (result.isError) throw new Error(`${name}: ${JSON.stringify(result.content)}`);
    return result.structuredContent;
  }

  close() { this.process.kill(); }
}

test("MCP edits appear in an already-open VS Code canvas without reloading", async () => {
  // This spec tests the extension's own worker, independent of a user's
  // configured daemon. The MCP process inherits the same override.
  const previousSocket = process.env.MESHFOX_SERVER_SOCKET;
  process.env.MESHFOX_SERVER_SOCKET = "";
  let session: Awaited<ReturnType<typeof launchVSCode>> | undefined;
  let mcp: McpClient | undefined;
  try {
    session = await launchVSCode("mcp-live.canvas.md", { MESHFOX_SERVER_SOCKET: "" });
    mkdirSync(join(session.workspaceDir, ".meshfox"), { recursive: true });
    writeFileSync(join(session.workspaceDir, ".meshfox", "config.toml"), 'server_socket = ""\n');
    const consoleLines: string[] = [];
    session.page.on("console", (message) => {
      if (message.type() === "error" || message.type() === "warning") consoleLines.push(message.text());
    });
    const frame = await openMeshfoxCanvas(session.page);
    const root = frame.locator('.react-flow__node[data-id="root"]');
    const target = frame.locator('.react-flow__node[data-id="target-node"]');
    await expect(root).toBeVisible();
    await expect(target).toBeVisible();

    mcp = await McpClient.start(session.workspaceDir);
    const { canvas_id } = await mcp.tool("canvas_open", { path: "mcp-live.canvas.md" });
    const args = (extra: object) => ({ canvas_id, ...extra });

    await mcp.tool("node_meta", args({ node_id: "root", add_tags: ["live-tag"] }));
    await expect(root.locator(".mesh-tag-chip")).toContainText("live-tag");

    // `node_body` is written against the revision `node_show` returned.
    const shown = await mcp.tool("node_show", args({ node_id: "root" }));
    await mcp.tool(
      "node_body",
      args({ node_id: "root", body: "After MCP body edit.", base_rev: shown.body_rev }),
    );
    await expect(root.locator(".mesh-node-body")).toContainText("After MCP body edit.");

    await mcp.tool("node_rename", args({ node_id: "root", title: "After MCP title edit" }));
    await expect(root.locator(".mesh-node-title-text, .mesh-node-title-centered-text")).toHaveText("After MCP title edit");

    const { node_id } = await mcp.tool("node_add", args({ parent_id: "root", title: "Added by MCP", body: "New node body.", x: 700, y: 300 }));
    const added = frame.locator(`.react-flow__node[data-id="${node_id}"]`);
    await expect(added).toBeVisible();
    await expect(added).toContainText("Added by MCP");

    await mcp.tool("node_edges", args({ node_id, add: ["target-node"] }));
    const edge = frame.locator(`.react-flow__edge[data-id="target-node->${node_id}:extra"]`);
    // This step has failed now and then in a full check and never on demand,
    // so a failure says what the server holds and what the page drew.
    await expect(edge)
      .toHaveCount(1)
      .catch(async (error) => {
        const ids = (selector: string) =>
          frame.locator(selector).evaluateAll((els) => els.map((el) => el.getAttribute("data-id")));
        const server = await frame.locator("body").evaluate(async (_, id) => {
          const doc = await (await fetch("api/canvas")).json();
          const node = doc.nodes.find((n: { id: string }) => n.id === id);
          return { version: doc.canvasVersion, extraParents: node?.extraParents };
        }, node_id);
        const state = {
          server,
          edges: await ids(".react-flow__edge"),
          nodes: await ids(".react-flow__node"),
          handles: await added.locator(".react-flow__handle").count(),
          console: consoleLines,
        };
        throw new Error(`${error.message}\n\nPage state: ${JSON.stringify(state, null, 2)}`);
      });
    await expect(edge.locator("path.react-flow__edge-path")).toHaveAttribute("d", /\S/);

    await mcp.tool("node_edges", args({ node_id, remove: ["target-node"] }));
    await expect(edge).toHaveCount(0);

    await mcp.tool("node_rm", args({ node_id }));
    await expect(added).toHaveCount(0);
  } finally {
    mcp?.close();
    if (session) {
      await session.app.close();
      session.cleanup();
    }
    if (previousSocket === undefined) delete process.env.MESHFOX_SERVER_SOCKET;
    else process.env.MESHFOX_SERVER_SOCKET = previousSocket;
  }
});
