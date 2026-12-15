import assert from "node:assert/strict";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import { chromium, expect } from "@playwright/test";

// Exercise the real TtyPanel, including its binary WebSocket -> term.write
// path. Only the PTY peer is mocked; no Rust build or canvas mutation needed.
// A 24 x 12 solid-green PNG, for the iTerm2 inline-image (IIP) case.
const GREEN_PNG =
  "iVBORw0KGgoAAAANSUhEUgAAABgAAAAMCAIAAAD3UuoiAAAAFklEQVR4nGNg+M9AHTRq0KhBowbhQwDzYh7waxJ8fwAAAABJRU5ErkJggg==";

const cases = [
  {
    name: "SIXEL",
    // A 24 x 12 red rectangle, two six-pixel bands, with raster attributes.
    payload: '\x1bPq"1;1;24;12#1;2;100;0;0#1!24~-!24~\x1b\\',
    color: "red",
  },
  {
    name: "iTerm2 inline image (IIP)",
    payload: `\x1b]1337;File=inline=1;size=${Buffer.from(GREEN_PNG, "base64").length};width=24px;height=12px;preserveAspectRatio=0:${GREEN_PNG}\x07`,
    color: "green",
  },
];

for (const { name, payload, color } of cases) {
  test(`TTY panels render ${name} pixels and still send keyboard input`, () => ttyImageCase(payload, color));
}

async function ttyImageCase(payload, color) {
  const route = "/__tty_images_test__";
  const server = await createServer({
    root: fileURLToPath(new URL("../", import.meta.url)),
    server: { port: 0 },
    plugins: [{
      name: "tty-image-test-harness",
      resolveId(id) { if (id === `${route}.tsx`) return id; },
      load(id) {
        if (id !== `${route}.tsx`) return;
        return `
          import React from 'react';
          import { createRoot } from 'react-dom/client';
          import { TtyPanel } from '/src/TtyPanel.tsx';
          import '/src/index.css';
          createRoot(document.getElementById('root')).render(
            <TtyPanel path={[]} blockName="image" withDeps={false}
              persist={false} autoclose={false} onClose={() => {}} />
          );`;
      },
      configureServer(vite) {
        vite.middlewares.use(async (req, res, next) => {
          if (req.url !== route) return next();
          res.setHeader("Content-Type", "text/html");
          res.end(await vite.transformIndexHtml(route,
            `<div id="root"></div><script type="module" src="${route}.tsx"></script>`));
        });
      },
    }],
  });
  let browser;
  try {
    await server.listen();
    browser = await chromium.launch();
    const page = await browser.newPage({ viewport: { width: 1200, height: 800 } });
    const errors = [];
    const input = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.routeWebSocket(/\/api\/run\/tty\?/, socket => {
      socket.onMessage(data => input.push(data.toString()));
      socket.send(JSON.stringify({ type: "tty-start", nodeId: "root", block: "image" }));
      socket.send(Buffer.from(payload));
    });
    await page.goto(`${server.resolvedUrls.local[0].replace(/\/$/, "")}${route}`);
    await page.waitForFunction(color => {
      const canvas = document.querySelector("canvas.xterm-image-layer");
      if (!canvas) return false;
      const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
      let hits = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        const [r, g, b, a] = [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]];
        const match = color === "red" ? r > 240 && g < 10 && b < 10 : g > 240 && r < 10 && b < 10;
        if (match && a > 240) hits++;
      }
      return hits >= 24 * 12;
    }, color);
    await page.locator(".xterm-helper-textarea").focus();
    await page.keyboard.type("hello");
    await expect.poll(() => input.join("")).toContain("hello");
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await server.close();
  }
}
