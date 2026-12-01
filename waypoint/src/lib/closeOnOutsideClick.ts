export function closeOnOutsideClick(menu: HTMLElement, close: () => void) {
  function onClick(event: MouseEvent) {
    if (!event.composedPath().includes(menu)) close();
  }
  window.addEventListener("click", onClick, true);
  window.addEventListener("contextmenu", onClick, true);
  return {
    destroy() {
      window.removeEventListener("click", onClick, true);
      window.removeEventListener("contextmenu", onClick, true);
    },
  };
}
