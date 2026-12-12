// Renderer-local clipboard helper.
//
// Copy stays entirely inside the renderer: the async clipboard API when the
// environment provides it, with a temporary off-screen textarea +
// `document.execCommand("copy")` fallback for older webviews. The copied
// value is never logged and never crosses the IPC boundary.

export async function copyText(text: string): Promise<boolean> {
  const clipboard: unknown = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (
    clipboard !== null &&
    typeof clipboard === "object" &&
    typeof (clipboard as Clipboard).writeText === "function"
  ) {
    try {
      await (clipboard as Clipboard).writeText(text);
      return true;
    } catch {
      // fall through to the legacy path
    }
  }
  const textarea = document.createElement("textarea");
  try {
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.top = "0";
    textarea.style.left = "-9999px";
    document.body.appendChild(textarea);
    textarea.select();
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    // Guarantee cleanup: the temporary textarea never survives a failed
    // execCommand/select either.
    textarea.remove();
  }
}
