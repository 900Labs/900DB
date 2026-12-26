import { saveDraft } from "./ipc";

// The workspace has one draft across sessions. Keep at most one save in
// flight and one current edit. A rejected edit stays dirty even after its
// debounce timer has fired. An empty string is an edit, unlike null.
export function createDraftWriter(onOversize: () => void) {
  let pending: string | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let saving: Promise<boolean> | null = null;

  function stopTimer() {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  }

  async function drain(): Promise<boolean> {
    try {
      while (pending !== null && timer === null) {
        const text = pending;
        try {
          await saveDraft(text);
          if (text === pending) pending = null;
        } catch (error) {
          if (text !== pending) continue;
          if (String(error).includes("draft text exceeds")) onOversize();
          return false;
        }
      }
      return pending === null;
    } finally {
      saving = null;
    }
  }

  function flush(): Promise<boolean> {
    stopTimer();
    if (pending === null) return Promise.resolve(true);
    saving ??= drain();
    return saving;
  }

  function edit(text: string) {
    stopTimer();
    pending = text;
    timer = setTimeout(flush, 500);
  }

  return { edit, flush, stopTimer };
}
