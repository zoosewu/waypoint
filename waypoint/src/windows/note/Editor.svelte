<script lang="ts">
  import { onMount, onDestroy, createEventDispatcher } from "svelte";
  import { Editor } from "@tiptap/core";
  import StarterKit from "@tiptap/starter-kit";
  import { TaskList } from "@tiptap/extension-task-list";
  import { TaskItem } from "@tiptap/extension-task-item";
  import { Markdown } from "@tiptap/markdown";
  import CodeBlockLowlight from "@tiptap/extension-code-block-lowlight";
  import { common, createLowlight } from "lowlight";
  import { deferredHighlighter } from "../../lib/deferredHighlighter";
  import { Table, TableRow, TableHeader, TableCell } from "@tiptap/extension-table";
  import Placeholder from "@tiptap/extension-placeholder";

  export let content: string = "";
  export let fontSize: number = 14;
  export let editable = true;

  const dispatch = createEventDispatcher<{
    update: void;
    selection: { from: number; to: number };
  }>();

  let element: HTMLElement;
  let editor: Editor;
  let initializing = true;
  let cachedDocument: Editor["state"]["doc"];
  let cachedMarkdown: string;

  export function getEditor() { return editor; }

  export function getBodyMarkdown() {
    if (!editor) return content;
    if (editor.state.doc !== cachedDocument) {
      cachedMarkdown = editor.getMarkdown();
      cachedDocument = editor.state.doc;
    }
    return cachedMarkdown;
  }

  const lowlight = deferredHighlighter(() => createLowlight(common));

  onMount(() => {
    editor = new Editor({
      element,
      editable,
      content,
      contentType: "markdown",
      extensions: [
        StarterKit.configure({ codeBlock: false }),
        TaskList,
        TaskItem.configure({ nested: true }),
        CodeBlockLowlight.configure({ lowlight }),
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        Markdown.configure({ transformPastedText: true, transformCopiedText: true } as any),
        Placeholder.configure({ placeholder: "輸入文字…" }),
        Table.configure({ resizable: false }),
        TableRow,
        TableHeader,
        TableCell,
      ],
      editorProps: {
        attributes: {
          class: "tiptap-editor",
          style: `font-size: ${fontSize}px`,
        },
      },
      onUpdate() {
        if (initializing) return;
        dispatch("update");
      },
      onSelectionUpdate({ editor }) {
        if (initializing) return;
        const sel = editor.state.selection;
        dispatch("selection", { from: sel.from, to: sel.to });
      },
    });

    // 暴露 editor 給 e2e 測試使用（瀏覽器 WebDriver 對 contenteditable 的鍵盤模擬不可靠，
    // 改由測試直接呼叫 editor.commands.insertContent / setContent）。
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (window as any).__waypointTiptapEditor = editor;
    cachedDocument = editor.state.doc;
    cachedMarkdown = content;
    initializing = false;
  });

  onDestroy(() => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    if ((window as any).__waypointTiptapEditor === editor) {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      delete (window as any).__waypointTiptapEditor;
    }
    editor?.destroy();
  });

  $: if (editor && editor.view?.dom) {
    (editor.view.dom as HTMLElement).style.fontSize = `${fontSize}px`;
  }
  $: if (editor && editor.isEditable !== editable) editor.setEditable(editable, false);
</script>

<div class="editor-wrap" bind:this={element}></div>

<style>
  .editor-wrap {
    flex: 1;
    overflow-y: auto;
    padding: 12px 14px;
    cursor: text;
  }
  :global(.tiptap-editor) {
    outline: none;
    min-height: 100%;
    color: var(--text-primary);
    font-family: var(--font-mono);
    line-height: 1.7;
  }
  :global(.tiptap-editor h1) { font-size: 1.5em; margin-bottom: 0.5em; color: var(--text-primary); }
  :global(.tiptap-editor h2) { font-size: 1.25em; margin-bottom: 0.4em; }
  :global(.tiptap-editor h3) { font-size: 1.1em; margin-bottom: 0.3em; }
  :global(.tiptap-editor ul, .tiptap-editor ol) { padding-left: 1.5em; }
  :global(.tiptap-editor li) { margin: 2px 0; }
  :global(.tiptap-editor code) { background: var(--bg-tertiary); padding: 1px 4px; border-radius: 2px; font-size: 0.9em; }
  :global(.tiptap-editor pre) { background: var(--bg-tertiary); padding: 10px 12px; border-radius: 3px; margin: 8px 0; overflow-x: auto; }
  :global(.tiptap-editor input[type="checkbox"]) { margin-right: 6px; accent-color: var(--accent); }
  /* TaskItem 預設 <li><label><input/></label><div><p/></div></li>，p 為 block 會造成
     checkbox 與文字分兩行。強制 flex + inline p，使核取框與內容同一行。 */
  :global(.tiptap-editor ul[data-type="taskList"]) { list-style: none; padding-left: 0; }
  :global(.tiptap-editor ul[data-type="taskList"] li) {
    display: flex;
    align-items: flex-start;
    gap: 4px;
    margin: 2px 0;
  }
  :global(.tiptap-editor ul[data-type="taskList"] li > label) { flex-shrink: 0; margin-top: 2px; }
  :global(.tiptap-editor ul[data-type="taskList"] li > div) { flex: 1; min-width: 0; }
  :global(.tiptap-editor ul[data-type="taskList"] li > div > p) { margin: 0; display: inline; }
  :global(.tiptap-editor p) { margin: 4px 0; }
  :global(.tiptap-editor strong) { color: var(--text-primary); }
  :global(.tiptap-editor p.is-editor-empty:first-child::before) {
    content: attr(data-placeholder);
    float: left;
    color: var(--text-secondary);
    pointer-events: none;
    height: 0;
  }
</style>
