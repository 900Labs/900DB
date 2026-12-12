// Renderer boundary marker.
//
// The renderer is untrusted presentation only. It MUST NOT import database
// drivers, Node native modules, native core/adapter crates, or reach across the
// desktop boundary. The structural rules are asserted in ./boundary.test.ts and
// re-checked at every change. No Tauri command/IPC surface is wired at M0-02.

export const RENDERER_BOUNDARY_VERSION = 1;
