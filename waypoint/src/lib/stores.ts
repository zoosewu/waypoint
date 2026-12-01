import { writable } from "svelte/store";
import type { NoteSummary } from "./types";

export const activeContextId = writable<string | null>(null);
export const globalNotes = writable<NoteSummary[]>([]);
export const contextNotes = writable<NoteSummary[]>([]);
export const settingsPanelOpen = writable<boolean>(false);
