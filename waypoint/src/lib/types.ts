export interface WindowBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface NoteSettings {
  fontSize: number;
  opacity: number;
  /** @deprecated R4：已不再使用筆記專屬快捷鍵；保留欄位以相容舊 JSON 設定。 */
  hotkey: string | null;
  windowBounds: WindowBounds | null;
  passthrough: boolean;
}

export interface NoteSummary {
  id: string;
  contextId: string | null;
  title: string;
}

export interface Note extends NoteSummary {
  content: string;
  settings: NoteSettings;
}

export type NoteSettingsPatch = Partial<Pick<NoteSettings, "fontSize" | "opacity" | "passthrough">> & {
  windowBounds?: WindowBounds;
};

export interface Session {
  openContextNotes: string[];
  openGlobalNotes: string[];
}

export interface AppConfig {
  hotkey: string;
  contextAliases: Record<string, string>;
  contexts: Record<string, { matchBy: "process" | "title" }>;
  passthroughHotkey: string;
  showInTaskbar: boolean;
  transparentIncludesText: boolean;
  passthroughHotkeyRegistered?: boolean;
}

export type ViewType = "list" | "note" | "help" | "settings";
