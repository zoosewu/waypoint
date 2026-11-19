import { expect, it, vi } from "vitest";
import { common, createLowlight } from "lowlight";
import { deferredHighlighter } from "./deferredHighlighter";

it("registers grammars once on first use and preserves alias and automatic highlighting", () => {
  const create = vi.fn(() => createLowlight(common));
  const highlighter = deferredHighlighter(create);
  expect(typeof highlighter.highlight).toBe("function");
  expect(create).not.toHaveBeenCalled();
  expect(highlighter.listLanguages()).toContain("javascript");
  expect(highlighter.registered("js")).toBe(true);
  expect(highlighter.highlight("js", "const value = 42").children.length).toBeGreaterThan(1);
  expect(highlighter.highlightAuto("const value = 42", { subset: ["javascript"] }).data?.language).toBe("javascript");
  expect(create).toHaveBeenCalledTimes(1);
});
