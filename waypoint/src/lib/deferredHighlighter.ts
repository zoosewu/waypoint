import type { createLowlight } from "lowlight";

type Highlighter = Pick<ReturnType<typeof createLowlight>, "listLanguages" | "registered" | "highlight" | "highlightAuto">;

/** The code-block plugin checks for these methods at startup and calls them only for code blocks. */
export function deferredHighlighter(create: () => Highlighter): Highlighter {
  let instance: Highlighter | undefined;
  const get = () => instance ??= create();
  return {
    listLanguages: () => get().listLanguages(),
    registered: language => get().registered(language),
    highlight: (...args) => get().highlight(...args),
    highlightAuto: (...args) => get().highlightAuto(...args),
  };
}
