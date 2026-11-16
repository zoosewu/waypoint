import { describe, it, expect } from "vitest";
import { errorMessage } from "./errors";

describe("native error messages", () => {
  it("extracts serialized Rust errors", () => {
    expect(errorMessage({ Io: "Access denied" })).toBe("Access denied");
    expect(errorMessage({ Json: "Invalid JSON" })).toBe("Invalid JSON");
  });
  it("preserves JavaScript errors and backend strings", () => {
    expect(errorMessage(new Error("disk full"))).toBe("disk full");
    expect(errorMessage("timeout")).toBe("timeout");
  });
  it("provides readable fallback for missing details", () => {
    expect(errorMessage(null)).toBe("未知錯誤");
    expect(errorMessage({})).toBe("未知錯誤");
  });
});
