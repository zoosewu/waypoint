import { invoke } from "@tauri-apps/api/core";
import type { Note, NoteSummary, NoteSettings, NoteSettingsPatch, Session, AppConfig, WindowBounds } from "./types";

export const notes = {
  list: (contextId: string | null) =>
    invoke<NoteSummary[]>("list_note_summaries", { contextId }),
  create: (contextId: string | null, title: string) =>
    invoke<Note>("create_note", { contextId, title }),
  read: (contextId: string | null, noteId: string) =>
    invoke<Note>("read_note", { contextId, noteId }),
  saveContent: (contextId: string | null, noteId: string, content: string) =>
    invoke<void>("save_content", { contextId, noteId, content }),
  saveSettings: (contextId: string | null, noteId: string, settings: NoteSettingsPatch) =>
    invoke<NoteSettings>("save_note_settings", { contextId, noteId, settings }),
  delete: (contextId: string | null, noteId: string) =>
    invoke<void>("delete_note", { contextId, noteId }),
  rename: (contextId: string | null, noteId: string, newTitle: string) =>
    invoke<void>("rename_note", { contextId, noteId, newTitle }),
  duplicate: (srcContextId: string | null, srcNoteId: string, dstContextId: string | null) =>
    invoke<Note>("duplicate_note", { srcContextId, srcNoteId, dstContextId }),
  move: (srcContextId: string | null, noteId: string, dstContextId: string | null) =>
    invoke<void>("move_note", { srcContextId, noteId, dstContextId }),
  getOrder: (contextId: string | null) =>
    invoke<string[]>("get_note_order", { contextId }),
  setOrder: (contextId: string | null, order: string[]) =>
    invoke<void>("set_note_order", { contextId, order }),
};

export const context = {
  getActive: () => invoke<string | null>("get_active_context"),
  listAll: () => invoke<string[]>("list_contexts"),
  setMatchBy: (contextId: string, matchBy: "process" | "title") =>
    invoke<void>("set_context_match_by", { contextId, matchBy }),
  setAlias: (fromContext: string, toContext: string) =>
    invoke<void>("set_context_alias", { fromContext, toContext }),
  rename: (oldId: string, newId: string) =>
    invoke<void>("rename_context", { oldId, newId }),
  delete: (contextId: string) =>
    invoke<void>("delete_context", { contextId }),
};

export const session = {
  load: (contextId: string, includeGlobals = true) => invoke<Session>("load_session", { contextId, includeGlobals }),
  save: (contextId: string, sess: Session) =>
    invoke<void>("save_session", { contextId, sess }),
};

export const config = {
  get: () => invoke<AppConfig>("get_app_config"),
  setHotkey: (hotkey: string) => invoke<void>("set_hotkey", { hotkey }),
  getAutostart: () => invoke<boolean>("get_autostart"),
  isAutostartSupported: () => invoke<boolean>("is_autostart_supported"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
  setPassthroughHotkey: (hotkey: string) => invoke<void>("cmd_set_passthrough_hotkey", { hotkey }),
  setShowInTaskbar: (show: boolean) => invoke<void>("cmd_set_show_in_taskbar", { show }),
  getTransparentIncludesText: () => invoke<boolean>("get_transparent_includes_text"),
  setTransparentIncludesText: (value: boolean) =>
    invoke<void>("set_transparent_includes_text", { value }),
};

export const passthrough = {
  toggleGlobal: () => invoke<void>("cmd_toggle_passthrough_global"),
  setPassthrough: (noteLabel: string, on: boolean) => invoke<void>("cmd_set_passthrough", { noteLabel, on }),
  markNoteEdited: (noteId: string) => invoke<void>("cmd_mark_note_edited", { noteId }),
};

export const windows = {
  noteReady: (instance: string) => invoke<boolean>("cmd_note_ready", { instance }),
  openNote: (noteId: string, contextId: string | null) =>
    invoke<void>("cmd_open_note_window", { noteId, contextId }),
  restoreNote: (noteId: string, contextId: string | null) =>
    invoke<boolean>("cmd_restore_note_window", { noteId, contextId }),
  collapseAll: () => invoke<void>("cmd_collapse_all"),
  closeNote: (noteId: string, instance?: string) =>
    invoke<void>("cmd_close_note_window", { noteId, instance }),
  suspendNotes: (noteIds: string[], sourceContext: string | null, preserveSession: boolean, expectedTarget: string, incomingNote?: string) =>
    invoke<boolean | string>("cmd_suspend_note_windows", { noteIds, sourceContext, preserveSession, expectedTarget, incomingNote }),
  acknowledgeFlush: (requestId: string, error: string | null) =>
    invoke<void>("cmd_ack_note_flush", { requestId, error }),
  openSettings: () => invoke<void>("cmd_open_settings"),
  /** 用 label 關閉視窗（不依賴 getCurrentWindow()）*/
  closeWindow: (label: string) => invoke<void>("cmd_close_window", { label }),
  /** 用 label 隱藏視窗（不依賴 getCurrentWindow()）*/
  hideWindow: (label: string) => invoke<void>("cmd_hide_window", { label }),
  currentWindowBounds: () => invoke<WindowBounds | null>("cmd_current_window_bounds"),
  /** 最小化指定 label 視窗 */
  minimizeWindow: (label: string) => invoke<void>("cmd_minimize_window", { label }),
  /** 切換最大化狀態 */
  toggleMaximize: (label: string) => invoke<void>("cmd_toggle_maximize", { label }),
  /** 取得視窗外部位置（x, y）physical px，主要給 E2E */
  getWindowPosition: (label: string) =>
    invoke<[number, number]>("cmd_get_window_position", { label }),
  /** 設定視窗外部位置 physical px，主要給 E2E */
  setWindowPosition: (label: string, x: number, y: number) =>
    invoke<void>("cmd_set_window_position", { label, x, y }),
  /** 啟動原生 drag（titlebar mousedown fallback 用） */
  startDragging: (label: string) => invoke<void>("cmd_start_dragging", { label }),
  /** 完全結束 Waypoint */
  exitApp: () => invoke<void>("cmd_exit_app"),
  /** 等所有筆記確認儲存完成才退出；失敗時保留程式。 */
  exitAppWithFlush: () => invoke<void>("cmd_exit_app_with_flush"),
  /** 快照目前開啟視窗 → 重新啟動 binary → 退出目前 process */
  restartApp: () => invoke<void>("cmd_restart_app"),
};

/** 前端寫 diag log（Rust 收到後寫進同一份 error.log），方便實機 debug */
export const diag = {
  log: (scope: string, msg: string) =>
    invoke<void>("cmd_log_diag", { scope, msg }).catch(() => {}),
};
