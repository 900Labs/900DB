// Pure helpers for the value inspector dialog (SPRINT-030).
//
// Binary honesty only: decode the inline base64 payload to REAL bytes (never
// measure the base64 string) and render a bounded hex preview of the first
// `HEX_PREVIEW_BYTES` bytes, 16 per line, labelled with the exact cap. The
// display/raw/typed text forms live in `copy-forms.ts` and are reused
// verbatim — nothing here re-derives them.

import type { BinaryValue, DbValue } from "./dbvalue";

export const HEX_PREVIEW_BYTES = 4096;
export const HEX_PER_LINE = 16;

export interface BinaryFacts {
  /** Decoded byte length — from the decoded bytes, not the base64 text. */
  decodedBytes: number;
  /** Hex preview of the first `HEX_PREVIEW_BYTES` bytes, 16 per line. */
  hex: string | null;
  /** Exact cap label for the preview (e.g. "First 4096 of 5000 bytes."). */
  hexLabel: string;
}

// Match the native inline byte ceiling before decoding any untrusted string.
const MAX_INLINE_BYTES = 64 * 1024;

/** Validate the wire shape and padded base64 length without decoding every
 *  mounted grid cell. Only the inspector needs the decoded bytes. */
export function validBinary(value: BinaryValue): boolean {
  if (!Number.isSafeInteger(value?.byte_length) || value.byte_length < 0) return false;
  const { content, byte_length: length } = value;
  if (content?.kind === "streamed") {
    return (
      typeof content.value?.handle === "string" &&
      (content.value.mime === null || typeof content.value.mime === "string")
    );
  }
  if (content?.kind !== "inline_base64" || length > MAX_INLINE_BYTES) return false;
  const text = content.value;
  if (typeof text !== "string" || text.length !== Math.ceil(length / 3) * 4) return false;
  const padding = text.endsWith("==") ? 2 : text.endsWith("=") ? 1 : 0;
  return (text.length / 4) * 3 - padding === length && /^[A-Za-z0-9+/]*={0,2}$/.test(text);
}

export function hexPreview(bytes: Uint8Array): string {
  const capped = bytes.subarray(0, HEX_PREVIEW_BYTES);
  const lines: string[] = [];
  for (let i = 0; i < capped.length; i += HEX_PER_LINE) {
    const line: string[] = [];
    for (let j = i; j < Math.min(i + HEX_PER_LINE, capped.length); j++) {
      line.push(capped[j]!.toString(16).padStart(2, "0"));
    }
    lines.push(line.join(" "));
  }
  return lines.join("\n");
}

export function hexPreviewLabel(totalBytes: number): string {
  if (totalBytes > HEX_PREVIEW_BYTES) {
    return `First ${HEX_PREVIEW_BYTES} of ${totalBytes} bytes.`;
  }
  return `All ${totalBytes} bytes.`;
}

/**
 * Binary facts for a `DbValue`. `null` for non-binary or invalid values. Streamed
 * content (no inline bytes in this slice) reports the wire byte length and
 * no hex preview — honest absence, never a guessed preview.
 */
export function binaryFacts(v: DbValue): BinaryFacts | null {
  if (v?.kind !== "binary" || !validBinary(v.value)) return null;
  const content = v.value.content;
  if (content.kind === "inline_base64") {
    let decoded: string;
    try {
      decoded = atob(content.value);
    } catch {
      return null;
    }
    if (decoded.length !== v.value.byte_length) return null;
    const bytes = new Uint8Array(Math.min(decoded.length, HEX_PREVIEW_BYTES));
    for (let i = 0; i < bytes.length; i++) bytes[i] = decoded.charCodeAt(i);
    return {
      decodedBytes: decoded.length,
      hex: hexPreview(bytes),
      hexLabel: hexPreviewLabel(decoded.length),
    };
  }
  return { decodedBytes: v.value.byte_length, hex: null, hexLabel: "" };
}
