import githubDark from "@shikijs/themes/github-dark";
import githubLight from "@shikijs/themes/github-light";
import { withMeshfoxTokenColors } from "../../src/meshfoxGrammar";
import { highlightCodeBlocks, type HighlightTheme } from "./highlight";

// The original templates retain their existing GitHub colors.
highlightCodeBlocks(
  withMeshfoxTokenColors(githubLight, false) as HighlightTheme,
  withMeshfoxTokenColors(githubDark, true) as HighlightTheme,
);
