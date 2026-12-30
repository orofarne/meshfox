# Continuous paper template

A reading layout with perforated margins, dot matrix headings, IBM Plex Sans body text, native section disclosure controls, automatic light/dark colors, and print support. Fonts currently load from Google Fonts and jsDelivr, with system fallbacks when offline.

Build the complete site from the repository root:

```sh
meshfox static README.md --template ./site-template-paper --out ./site-dist-paper --force --copy-files --recursive --sitemap --sitemap-git-dates
```

The deployment build script also accepts `MESHFOX_SITE_TEMPLATE=./site-template-paper`. Its default remains the archive template.

Node anchors and links use the regular static export contract. Following a node anchor opens its folded ancestors. Authored board coordinates are intentionally rendered in document order for reading.

Syntax highlighting uses a custom muted ink palette for both color schemes, including meshfox and Starlark blocks. Rebuild the bundled highlighter after changing `site-template-paper-src/themes.ts`:

```sh
cd web
npm run build:site-highlight
npm run typecheck:site-highlight
node --test scripts/site-highlight.test.mjs
```

Internal links open in the current tab; external HTTP(S) links open in a new tab with `noopener noreferrer`. The canonical origin is also treated as internal during local previews.

The paper entry and palette live in `site-template-paper-src/`, outside the exported asset directory. The shared language/DOM adapter lives in `web/scripts/site-highlight/` and takes themes as arguments; it has no template selection logic. The build uses the existing web package's dependencies and shares its meshfox/Starlark grammars. Only the bundled `highlight.js` and its license ship in `site-template-paper/`.
