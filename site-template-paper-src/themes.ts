import type { HighlightTheme } from "../web/scripts/site-highlight/highlight";

// Muted printing inks on continuous stationery, paired with the template's
// paper/stripe colors. Scope rules retain language-aware tokenization.
function paperTheme(dark: boolean): HighlightTheme {
  const ink = dark ? "#e7eddc" : "#293b30";
  const comment = dark ? "#a8b49e" : "#68745e";
  const keyword = dark ? "#d4b6cd" : "#79526c";
  const string = dark ? "#b7cb98" : "#456338";
  const number = dark ? "#dbbd86" : "#805c26";
  const callable = dark ? "#9fc5bf" : "#346860";
  const accent = dark ? "#dda99a" : "#964f3d";
  return {
    name: dark ? "meshfox-paper-dark" : "meshfox-paper-light",
    type: dark ? "dark" : "light",
    colors: { "editor.foreground": ink, "editor.background": dark ? "#2e382b" : "#e8eddf" },
    tokenColors: [
      { scope: ["comment", "punctuation.definition.comment"], settings: { foreground: comment, fontStyle: "italic" } },
      { scope: ["keyword", "storage", "variable.language"], settings: { foreground: keyword } },
      { scope: ["string", "markup.inline.raw"], settings: { foreground: string } },
      { scope: ["constant", "entity.other.attribute-name"], settings: { foreground: number } },
      { scope: ["entity.name.function", "support.function", "entity.name.type", "support.type"], settings: { foreground: callable } },
      { scope: ["entity.name.tag", "keyword.other.meshfox", "markup.heading"], settings: { foreground: accent } },
      { scope: "markup.deleted", settings: { foreground: accent } },
      { scope: "markup.inserted", settings: { foreground: string } },
      { scope: "markup.bold", settings: { fontStyle: "bold" } },
      { scope: "markup.italic", settings: { fontStyle: "italic" } },
      { scope: "invalid", settings: { foreground: accent, fontStyle: "underline" } },
    ],
  };
}
export const paperLight = paperTheme(false);
export const paperDark = paperTheme(true);
