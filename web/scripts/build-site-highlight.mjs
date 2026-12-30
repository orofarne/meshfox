import { copyFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { resolve } from 'node:path';
import { build } from 'vite';

// Reuse the web package's installed toolchain and language grammars, but
// compile standalone static assets with explicit template-owned entries.
const webRoot = fileURLToPath(new URL('../', import.meta.url));
const repoRoot = resolve(webRoot, '..');
const license = resolve(webRoot, 'scripts/site-highlight/highlight.LICENSE.txt');
const targets = [
  { entry: 'web/scripts/site-highlight/default.ts', outputs: ['site-template-archive', 'site-template'] },
  { entry: 'site-template-paper-src/highlight.ts', outputs: ['site-template-paper'] },
];

for (const { entry, outputs } of targets) {
  const primary = resolve(repoRoot, outputs[0]);
  await build({
    configFile: false,
    root: webRoot,
    publicDir: false,
    build: {
      outDir: primary,
      emptyOutDir: false,
      lib: {
        entry: resolve(repoRoot, entry),
        formats: ['iife'],
        name: 'meshfoxSiteHighlight',
        fileName: () => 'highlight.js',
      },
      minify: true,
      reportCompressedSize: true,
    },
  });
  for (const output of outputs) {
    const destination = resolve(repoRoot, output);
    if (destination !== primary) {
      await copyFile(resolve(primary, 'highlight.js'), resolve(destination, 'highlight.js'));
    }
    await copyFile(license, resolve(destination, 'highlight.LICENSE.txt'));
  }
}
