import { describe, it, expect } from "vitest";
import { parseRouteParams } from "./routing";

describe("route URL param parsing", () => {
  it("accepts native hashes and encoded context names", () => {
    expect(parseRouteParams("#view=note&noteId=x&contextId=%E7%AD%86%E8%A8%98")).toEqual({
      view: "note", noteId: "x", contextId: "筆記",
    });
  });

  it("falls back to list for invalid or incomplete routes", () => {
    for (const hash of ["#view=unknown", "#view=note", "#view=note&noteId="]) {
      expect(parseRouteParams(hash).view).toBe("list");
    }
  });
  it("預設 view 為 list", () => {
    const { view, noteId, contextId } = parseRouteParams("");
    expect(view).toBe("list");
    expect(noteId).toBeNull();
    expect(contextId).toBeNull();
  });

  it("?view=help 解析為 help", () => {
    const { view } = parseRouteParams("?view=help");
    expect(view).toBe("help");
  });

  it("?view=settings 解析為 settings", () => {
    const { view } = parseRouteParams("?view=settings");
    expect(view).toBe("settings");
  });

  it("?view=note&noteId=abc 解析正確", () => {
    const { view, noteId, contextId } = parseRouteParams(
      "?view=note&noteId=abc"
    );
    expect(view).toBe("note");
    expect(noteId).toBe("abc");
    expect(contextId).toBeNull();
  });

  it("?view=note&noteId=abc&contextId=game 解析正確", () => {
    const { view, noteId, contextId } = parseRouteParams(
      "?view=note&noteId=abc&contextId=game"
    );
    expect(view).toBe("note");
    expect(noteId).toBe("abc");
    expect(contextId).toBe("game");
  });

  it("全域筆記 contextId 為 null", () => {
    const { contextId } = parseRouteParams("?view=note&noteId=xyz");
    expect(contextId).toBeNull();
  });
});
