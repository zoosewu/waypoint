/** Tauri serializes Rust errors as objects such as { Io: "Access denied" }. */
export function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  if (error && typeof error === "object") {
    const details = Object.values(error).filter((value): value is string => typeof value === "string");
    if (details.length) return details.join("；");
  }
  return "未知錯誤";
}
