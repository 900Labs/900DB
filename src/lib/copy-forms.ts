// Result-cell copy forms (SPRINT-029).
//
// Three labelled, renderer-local forms of one `DbValue` — display, raw, and
// typed — shared by `edit.copy` (display), the `data.copy_*` commands, the
// grid context menu, the Data menu, the palette, and the value inspector
// (SPRINT-030, which displays the same forms read-only via `typedJson` and
// the `utf8ByteLength` counter). Pure functions: nothing here touches the
// clipboard, IPC, logs, or errors; the caller owns the clipboard write and
// the transient status. Denials carry a bounded, honest reason and never
// echo value content.

import { renderDbValue, type DbValue } from "./dbvalue";

// Mirrors the native cell text ceiling (`Limits::cell_string_max`, 64 KiB,
// enforced natively at validation time). A raw or typed form larger than
// this is denied rather than copied; the display form is intentionally
// uncapped (it is the exact `edit.copy` behavior this module factors out).
export const COPY_VALUE_MAX_BYTES = 64 * 1024;

// Denial reasons: fixed literals — no value content, sizes, or shapes.
export const RAW_BINARY_DENIED = "Binary values are not copied as raw text.";
export const TOO_LARGE_DENIED = "Value is too large to copy.";

export type CopyOutcome = { ok: true; text: string } | { ok: false; reason: string };

/**
 * Exact UTF-8 byte size of a form's text. Shared by the copy ceiling and the
 * value inspector's size-truth line so the two can never disagree.
 */
export function utf8ByteLength(text: string): number {
  return new TextEncoder().encode(text).length;
}

/**
 * The typed JSON source form: lossless tagged JSON of the exact `DbValue`
 * wire shape. `copyTypedText` copies it and the value inspector displays it
 * read-only — one helper, so the displayed and copied typed forms cannot
 * fork.
 */
export function typedJson(v: DbValue): string {
  return JSON.stringify(v);
}

function bounded(text: string): CopyOutcome {
  if (utf8ByteLength(text) > COPY_VALUE_MAX_BYTES) {
    return { ok: false, reason: TOO_LARGE_DENIED };
  }
  return { ok: true, text };
}

/**
 * Presentation form: the full `renderDbValue` text. The grid may shorten
 * that string for display; copy and Inspect keep the complete form. NULL
 * shows as "NULL", binary as "binary<N B>". Deliberately uncapped so
 * `edit.copy` stays the full presentation.
 */
export function copyDisplayText(v: DbValue): CopyOutcome {
  return { ok: true, text: renderDbValue(v) };
}

/**
 * Raw text form: the value's canonical engine text, never re-formatted.
 * TEXT copies as-is; INTEGER/REAL/other scalars copy as their canonical
 * decimal/text form; NULL copies as the empty string (documented). Binary
 * values are DENIED — there is no honest raw text form for bytes — and a
 * form above the cell text ceiling is denied.
 */
export function copyRawText(v: DbValue): CopyOutcome {
  if (v.kind === "binary") {
    return { ok: false, reason: RAW_BINARY_DENIED };
  }
  if (v.kind === "null") {
    return { ok: true, text: "" };
  }
  return bounded(renderDbValue(v));
}

/**
 * Typed form: lossless tagged JSON of the renderer's exact `DbValue` wire
 * shape (`{"kind":...,"value":...}`), so a copy round-trips through
 * `JSON.parse` without losing type information. Binary values ARE included
 * (as their typed form); the serialized text is capped by the cell text
 * ceiling.
 */
export function copyTypedText(v: DbValue): CopyOutcome {
  return bounded(typedJson(v));
}
