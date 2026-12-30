import { createHighlighterCoreSync } from "@shikijs/core";
import { createJavaScriptRegexEngine } from "@shikijs/engine-javascript";
import bash from "@shikijs/langs/shellscript";
import diff from "@shikijs/langs/diff";
import ini from "@shikijs/langs/ini";
import javascript from "@shikijs/langs/javascript";
import json from "@shikijs/langs/json";
import jsonc from "@shikijs/langs/jsonc";
import markdown from "@shikijs/langs/markdown";
import python from "@shikijs/langs/python";
import rust from "@shikijs/langs/rust";
import toml from "@shikijs/langs/toml";
import typescript from "@shikijs/langs/typescript";
import yaml from "@shikijs/langs/yaml";
import { meshfoxGrammar } from "../../src/meshfoxGrammar";
import { starlarkGrammar } from "../../src/starlarkGrammar";
import type { ThemeRegistrationAny } from "shiki";

export type HighlightTheme = ThemeRegistrationAny & { name: string };

/** Static-site DOM adapter. Templates supply their own named light/dark
 * themes; this module only owns tokenization, languages and HTML updates.
 * Unsupported languages keep their original text. No WASM or network loads.
 */
export function highlightCodeBlocks(light: HighlightTheme, dark: HighlightTheme): void {
  const themes = { light: light.name, dark: dark.name };
  const highlighter = createHighlighterCoreSync({
    themes: [light, dark],
    langs: [
      ...bash, ...diff, ...ini, ...javascript, ...json, ...jsonc, ...markdown,
      ...python, ...rust, ...toml, ...typescript, ...yaml,
      meshfoxGrammar, starlarkGrammar,
    ] as never,
    engine: createJavaScriptRegexEngine({ forgiving: true }),
  });

  const loaded = new Set(highlighter.getLoadedLanguages());

  function highlightAll(): void {
    for (const code of document.querySelectorAll<HTMLElement>('pre > code[class*="language-"]')) {
      const lang = /(?:^|\s)language-([^\s]+)/.exec(code.className)?.[1]?.toLowerCase();
      if (!lang || !loaded.has(lang)) continue;
      try {
        const out = document.createElement("div");
        out.innerHTML = highlighter.codeToHtml((code.textContent ?? "").replace(/\n$/, ""), { lang, themes, defaultColor: false });
        const highlighted = out.querySelector("code");
        if (!highlighted) continue;
        code.innerHTML = highlighted.innerHTML;
        code.classList.add("highlighted");
      } catch {
        // A grammar the JS engine cannot run leaves that one block plain.
      }
    }
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", highlightAll);
  else highlightAll();
}
