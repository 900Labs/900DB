// A review can live deep inside the Query panel. Disable siblings along the
// whole path, keeping the backdrop available to absorb pointer events.
export function modalSurface(dialog: HTMLElement) {
  const hidden: Element[] = [];
  let active = true;
  queueMicrotask(() => {
    // Let the component save its invoker before making it inert.
    if (!active) return;
    let child: Element = dialog;
    while (child.parentElement && child !== document.body) {
      for (const sibling of child.parentElement.children) {
        // A native dialog in the top layer must stay usable above this
        // overlay. showModal() already makes the rest of the document inert.
        if (sibling instanceof HTMLDialogElement) continue;
        if (sibling !== child && !sibling.matches('[inert], [aria-hidden="true"]')) {
          sibling.setAttribute("inert", "");
          hidden.push(sibling);
        }
      }
      child = child.parentElement;
    }
  });

  function guard(event: KeyboardEvent) {
    if (["F1", "F6", "F10"].includes(event.key) ||
      ((event.ctrlKey || event.metaKey) &&
        ["enter", "o", ".", "e", "k", "t", "w"].includes(event.key.toLowerCase()))) {
      event.preventDefault();
      event.stopPropagation();
    }
  }

  function retainFocus() {
    // Clicking static text or removing an inline confirmation can leave
    // focus on body, where Escape cannot reach the dialog.
    queueMicrotask(() => {
      if (active && dialog.isConnected && !dialog.contains(document.activeElement)) {
        dialog.focus({ preventScroll: true });
      }
    });
  }

  window.addEventListener("keydown", guard, true);
  dialog.addEventListener("focusout", retainFocus);
  return {
    destroy() {
      active = false;
      window.removeEventListener("keydown", guard, true);
      dialog.removeEventListener("focusout", retainFocus);
      for (const sibling of hidden) sibling.removeAttribute("inert");
    },
  };
}

export function cycleDialog(event: KeyboardEvent, dialog: HTMLElement | null) {
  if (event.key !== "Tab" || !dialog) return;
  event.preventDefault();
  const items = Array.from(dialog.querySelectorAll<HTMLElement>(
    "button, input, textarea, select, a[href], [tabindex]",
  )).filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && !el.closest("[hidden], [inert]"));
  if (!items.length) return;
  const index = items.indexOf(document.activeElement as HTMLElement);
  if (index < 0) {
    items[event.shiftKey ? items.length - 1 : 0].focus();
  } else {
    items[(index + (event.shiftKey ? -1 : 1) + items.length) % items.length].focus();
  }
}
