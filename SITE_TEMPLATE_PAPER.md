# Continuous paper template

A reading layout with perforated margins, dot matrix headings, IBM Plex Sans body text, native section disclosure controls, automatic light/dark colors, and print support. Fonts are bundled locally in `site-template-paper/fonts/`; the site makes no requests to Google Fonts or jsDelivr for typography. System fallbacks remain available.

Build the complete site from the repository root:

```sh
meshfox static README.md --template ./site-template-paper --out ./site-dist-paper --force --copy-files --recursive --sitemap --sitemap-git-dates
```

The deployment build script uses `site-template-paper` by default. Set `MESHFOX_SITE_TEMPLATE` to select a different template explicitly.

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

On small screens section numbers stay beside wrapping titles, perforated margins are narrower, and code/table overflow stays within those blocks. Home/back-to-top links have a 44px touch target; safe-area insets are respected in landscape.

Code blocks include a 44px icon button in a toolbar outside the scrollable source. Copy preserves the original code text, reports success/failure, and falls back to selection-based copying for local HTTP previews. Copy controls are hidden when printing.

Collapsed sibling sections form a compact list on phones, with at least a 48px summary touch target. Open sections retain their reading spacing.

## Contents navigation

The floating Contents button is part of the template on pages with multiple sections. It opens a modeless desktop panel or a full-width modal bottom sheet on phones, preserving the hierarchy, current-section highlight, and heading focus behavior of `CanvasDocumentView`. Canvas pages use node sections; ordinary Markdown pages use their body headings, with stable unique anchors generated when missing.

The panel, button, close control and return link use the matrix font. Choosing a section reveals folded parents and moves keyboard focus to its heading; Escape closes the panel and returns focus to the button. Contents scroll independently. A bottom clearance keeps the footer's back-to-top link accessible. Controls are hidden for printing.

## Bundled fonts

`fonts/` contains unmodified DotMatrix Code Regular (matrix headings/navigation) and the complete IBM Plex Sans Regular, Medium and SemiBold WOFF2 files (body text, weights 400/500/600). Both families are licensed under SIL OFL 1.1. Original copyright notices and license texts are preserved in `LICENSE-dotmatrix.txt` and `LICENSE-ibm-plex-sans.txt`; `SOURCES.txt` records download origins, retrieval date and SHA-256 checksums. No font package installation or external font request is needed for building or reading the site. Keep these notices with the fonts when updating or redistributing the template.

Every exported page links to the root `fonts/fonts.css` via `root_href`, so nested pages reuse the same font URLs and browser cache.
