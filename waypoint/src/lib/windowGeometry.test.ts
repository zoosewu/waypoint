import { expect, it, vi } from "vitest";
import { trackWindowGeometry } from "./windowGeometry";

it("shares the initial capture and serves a newer request after the in-flight capture", async () => {
  let release!: (ok: boolean) => void;
  const measure = vi.fn(() => Promise.resolve(true))
    .mockImplementationOnce(() => new Promise<boolean>(resolve => { release = resolve; }));
  const geometry = trackWindowGeometry(measure);
  const first = geometry.capture(), same = geometry.capture();
  geometry.invalidate();
  const moved = geometry.capture();
  expect(measure).toHaveBeenCalledTimes(1);
  release(true);
  await Promise.all([first, same, moved]);
  await geometry.capture();
  expect(measure).toHaveBeenCalledTimes(2);
});

it("retries an unavailable measurement without requiring another move", async () => {
  const measure = vi.fn(() => Promise.resolve(true)).mockResolvedValueOnce(false);
  const geometry = trackWindowGeometry(measure);
  await geometry.capture();
  await geometry.capture();
  await geometry.capture();
  expect(measure).toHaveBeenCalledTimes(2);
});
