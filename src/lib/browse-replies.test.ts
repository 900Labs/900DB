// @vitest-environment happy-dom

import { mount, unmount } from "svelte";
import { fromStore, writable } from "svelte/store";
import { afterEach, describe, expect, it, vi } from "vitest";
import BrowsePanel from "../components/BrowsePanel.svelte";
import BrowseSidebar from "../components/BrowseSidebar.svelte";
import type { BrowsePage, DiscoverResult, ObjectInfo } from "./ipc";

const ipc = vi.hoisted(() => ({
  browsePage: vi.fn<typeof import("./ipc").browsePage>(),
  cancelOperation: vi.fn<typeof import("./ipc").cancelOperation>(),
  describeObject: vi.fn<typeof import("./ipc").describeObject>(),
  discover: vi.fn<typeof import("./ipc").discover>(),
}));

vi.mock("./ipc", () => ipc);

const sid = "synthetic-session";
const isCurrentSession = (id: string) => id === sid;

function table(name: string, ...columns: string[]): ObjectInfo {
  return { name, kind: "table", columns: columns.map((name) => ({ name, type_affinity: "TEXT" })) };
}

function page(object_name: string, text: string, index = 0, truncated = false): BrowsePage {
  return {
    object_name,
    columns: ["value"],
    rows: [[{ kind: "text", value: text }]],
    page: index,
    page_size: 100,
    truncated,
    paging: "unstable",
    total_known: false,
  };
}

function schema(...objects: ObjectInfo[]): DiscoverResult {
  return { objects, truncated: false };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((accept, fail) => {
    resolve = accept;
    reject = fail;
  });
  return { promise, resolve, reject };
}

// All IPC completions are controlled by the test. Give their promise
// continuations and Svelte's queued updates a full turn before reading the DOM.
function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

let cleanup = () => {};

function mountPanel(initial: ObjectInfo) {
  const target = document.body;
  const object = fromStore(writable(initial));
  const closing = fromStore(writable(false));
  const panelRef = fromStore(writable<BrowsePanel | null>(null));
  const panel = mount(BrowsePanel, {
    target,
    props: {
      sessionId: sid,
      isCurrentSession,
      get sessionClosing() {
        return closing.current;
      },
      get object() {
        return object.current;
      },
      get commandContext() {
        return {
          connected: true,
          hasActiveOperation: panelRef.current?.operationActive() ?? false,
          sessionClosing: closing.current,
          hasBrowseTab: true,
          browsePosition: panelRef.current?.pagePosition(),
          helpInstalled: false,
          hasSelectedObject: true,
          copyTargetAvailable: false,
          contextMenuTargetAvailable: false,
        };
      },
    },
  });
  panelRef.current = panel;
  cleanup = () => void unmount(panel);
  return { panel, closing, object };
}

function mountSidebar() {
  const closing = fromStore(writable(false));
  const publish = vi.fn<(objects: ObjectInfo[]) => void>();
  const select = vi.fn<(obj: ObjectInfo) => void>();
  const sidebar = mount(BrowseSidebar, {
    target: document.body,
    props: {
      sessionId: sid,
      isCurrentSession,
      get sessionClosing() {
        return closing.current;
      },
      onObjectsChange: publish,
      onSelect: select,
    },
  });
  cleanup = () => void unmount(sidebar);
  return { sidebar, closing, publish, select };
}

function unmountCurrent(): void {
  cleanup();
  cleanup = () => {};
}

function text(): string {
  return document.body.textContent ?? "";
}

function alertText(): string | null {
  return document.querySelector("[role='alert']")?.textContent?.trim() ?? null;
}

function button(name: string): HTMLButtonElement {
  return Array.from(document.querySelectorAll("button")).find(
    (el) => el.textContent?.trim() === name,
  )!;
}

function treeItem(name: string): HTMLElement {
  return Array.from(document.querySelectorAll<HTMLElement>("[role='treeitem']")).find(
    (el) => el.querySelector(".objname")?.textContent === name,
  )!;
}

function key(el: HTMLElement, key: string): void {
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
}

function expand(name: string): void {
  treeItem(name).querySelector<HTMLButtonElement>("button.expand")!.click();
}

afterEach(() => {
  unmountCurrent();
  document.body.replaceChildren();
  vi.resetAllMocks();
});

describe("Browse page reply ownership", () => {
  it("keeps usable filter and sort choices on a partial lazy description", async () => {
    ipc.describeObject.mockResolvedValueOnce({
      ...table("events", "value"),
      column_metadata_truncated: true,
    });
    ipc.browsePage
      .mockResolvedValueOnce(page("events", "first event"))
      .mockResolvedValueOnce(page("labels", "fresh label"));
    const { object } = mountPanel(table("events"));
    await settle();
    expect(text()).toContain("Filter and sort may omit columns.");
    for (const name of ["Filter column", "Sort column"]) {
      const options = document.querySelectorAll(`select[aria-label="${name}"] option`);
      expect(Array.from(options, (el) => el.textContent)).toEqual(["(none)", "value"]);
    }

    object.current = table("labels", "value");
    await settle();
    expect(text()).not.toContain("Filter and sort may omit columns.");
    expect(text()).toContain("fresh label");
  });

  it.each(["success", "error"])(
    "drops a stale describe %s before it can start a page",
    async (outcome) => {
      const old = deferred<ObjectInfo>();
      const current = deferred<BrowsePage>();
      ipc.describeObject.mockReturnValueOnce(old.promise);
      ipc.browsePage.mockReturnValueOnce(current.promise);
      const { object, panel } = mountPanel(table("events"));
      await settle();
      expect(ipc.describeObject).toHaveBeenCalledWith(sid, "events");

      object.current = table("labels", "active_column");
      await settle();
      expect(ipc.browsePage).toHaveBeenCalledWith(sid, "labels", null, null, null, null, 0, expect.any(Number));
      if (outcome === "success") {
        old.resolve({ ...table("events", "stale_column"), column_metadata_truncated: true });
      } else old.reject(new Error("stale describe failure"));
      await settle();
      expect(ipc.browsePage).toHaveBeenCalledTimes(1);
      expect(text()).not.toContain("stale_column");
      expect(text()).not.toContain("Filter and sort may omit columns.");
      expect(alertText()).toBeNull();
      expect(panel.operationActive()).toBe(true);

      current.resolve(page("labels", "active label"));
      await settle();
      expect(text()).toContain("active label");
      expect(panel.operationActive()).toBe(false);
    },
  );

  it("clears old rows on an object change and ignores the old page after new rows arrive", async () => {
    const old = deferred<BrowsePage>();
    const current = deferred<BrowsePage>();
    ipc.browsePage
      .mockResolvedValueOnce(page("events", "original event", 0, true))
      .mockReturnValueOnce(old.promise)
      .mockReturnValueOnce(current.promise);
    const { object, panel } = mountPanel(table("events", "value"));
    await settle();
    expect(text()).toContain("original event");
    panel.nextPage();
    object.current = table("labels", "value");
    await settle();
    expect(text()).not.toContain("original event");
    expect(text()).toContain("Loading page…");

    current.resolve(page("labels", "active label"));
    await settle();
    old.resolve(page("events", "stale event", 1, true));
    await settle();
    expect(text()).toContain("active label");
    expect(text()).not.toContain("stale event");
    expect(button("Next").disabled).toBe(true);
  });

  it("blocks additional page loads until the current request settles", async () => {
    const next = deferred<BrowsePage>();
    ipc.browsePage
      .mockResolvedValueOnce(page("events", "first event", 0, true))
      .mockReturnValueOnce(next.promise)
      .mockResolvedValueOnce(page("events", "reset event"));
    const { panel } = mountPanel(table("events", "value"));
    await settle();
    button("Next").click();
    expect(ipc.browsePage).toHaveBeenLastCalledWith(sid, "events", null, null, null, null, 1, expect.any(Number));
    panel.resetView();
    panel.refreshPage();
    panel.previousPage();
    panel.nextPage();
    await settle();
    expect(ipc.browsePage).toHaveBeenCalledTimes(2);
    expect(panel.operationActive()).toBe(true);
    expect(button("Apply").disabled).toBe(true);
    expect(button("Reset").disabled).toBe(true);
    expect(button("Next").disabled).toBe(true);

    next.resolve(page("events", "last event", 1));
    await settle();
    expect(text()).toContain("last event");
    expect(panel.operationActive()).toBe(false);
    expect(button("Previous").disabled).toBe(false);
    expect(button("Next").disabled).toBe(true);
    panel.resetView();
    await settle();
    expect(ipc.browsePage).toHaveBeenLastCalledWith(sid, "events", null, null, null, null, 0, expect.any(Number));
    expect(text()).toContain("reset event");
  });

  it("keeps Cancel errors with the latest attempt for the current page request", async () => {
    const first = deferred<BrowsePage>();
    const replacement = deferred<BrowsePage>();
    ipc.browsePage.mockReturnValueOnce(first.promise).mockReturnValueOnce(replacement.promise);
    const oldCancel = deferred<void>();
    const replacedPageCancel = deferred<void>();
    ipc.cancelOperation
      .mockReturnValueOnce(oldCancel.promise)
      .mockRejectedValueOnce(new Error("current cancellation failed"))
      .mockReturnValueOnce(replacedPageCancel.promise);
    const { object, panel } = mountPanel(table("events", "value"));
    await settle();
    const firstId = ipc.browsePage.mock.calls[0][7];

    const obsolete = panel.cancel();
    await panel.cancel();
    expect(ipc.cancelOperation.mock.calls).toEqual([
      [sid, { requestId: firstId }],
      [sid, { requestId: firstId }],
    ]);
    oldCancel.reject(new Error("obsolete attempt failed"));
    await obsolete;
    await settle();
    expect(alertText()).toBe("current cancellation failed");
    expect(panel.cancellationPending()).toBe(false);

    const late = panel.cancel();
    expect(panel.cancellationPending()).toBe(true);
    object.current = table("labels", "value");
    await settle();
    expect(panel.cancellationPending()).toBe(false);
    const replacementId = ipc.browsePage.mock.calls[1][7];
    expect(replacementId).toBe(firstId + 1);
    replacedPageCancel.reject(new Error("old page cancellation failed"));
    await late;
    await settle();
    expect(alertText()).toBeNull();
    expect(panel.operationActive()).toBe(true);

    first.resolve(page("events", "old page"));
    replacement.resolve(page("labels", "replacement page"));
    await settle();
    expect(text()).toContain("replacement page");
    expect(text()).not.toContain("old page");
  });

  it("shows current describe and page failures and clears them after a successful refresh", async () => {
    ipc.describeObject
      .mockRejectedValueOnce(new Error("column details unavailable"))
      .mockResolvedValueOnce(table("events", "value"));
    ipc.browsePage
      .mockResolvedValueOnce(page("events", "usable first page"))
      .mockRejectedValueOnce(new Error("page unavailable"))
      .mockResolvedValueOnce(page("events", "recovered page"));
    const { panel } = mountPanel(table("events"));
    await settle();
    expect(text()).toContain("usable first page");
    expect(alertText()).toContain("column details unavailable");

    panel.refreshPage();
    await settle();
    expect(alertText()).toBe("page unavailable");

    panel.refreshPage();
    await settle();
    expect(alertText()).toBeNull();
    expect(text()).toContain("recovered page");
    expect(ipc.describeObject).toHaveBeenCalledTimes(2);
  });

  it("invalidates a pending describe on disconnect start and can refresh after close fails", async () => {
    const old = deferred<ObjectInfo>();
    ipc.describeObject
      .mockReturnValueOnce(old.promise)
      .mockResolvedValueOnce(table("events", "value"));
    ipc.browsePage.mockResolvedValueOnce(page("events", "available after close failed"));
    const { panel, closing } = mountPanel(table("events"));
    await settle();
    closing.current = true;
    await settle();
    expect(panel.operationActive()).toBe(false);
    panel.refreshPage();
    expect(ipc.describeObject).toHaveBeenCalledTimes(1);
    closing.current = false;
    await settle();
    old.resolve(table("events", "obsolete_column"));
    await settle();
    expect(ipc.browsePage).not.toHaveBeenCalled();

    panel.refreshPage();
    await settle();
    expect(text()).toContain("available after close failed");
    expect(text()).not.toContain("obsolete_column");
  });

  it("does not start a page when a describe resolves after unmount", async () => {
    const pending = deferred<ObjectInfo>();
    ipc.describeObject.mockReturnValueOnce(pending.promise);
    mountPanel(table("events"));
    await settle();
    unmountCurrent();
    pending.resolve(table("events", "value"));
    await settle();
    expect(ipc.browsePage).not.toHaveBeenCalled();
  });
});

describe("Schema reply ownership", () => {
  it.each(["success", "error"])(
    "ignores a stale discovery %s after refresh publishes the current cache",
    async (outcome) => {
      const old = deferred<DiscoverResult>();
      const fresh = schema(table("labels"));
      ipc.discover.mockReturnValueOnce(old.promise).mockResolvedValueOnce(fresh);
      const { sidebar, publish } = mountSidebar();
      await settle();
      await sidebar.refreshMetadata();
      if (outcome === "success") {
        old.resolve({ objects: [table("obsolete_events")], truncated: true });
      } else old.reject(new Error("obsolete discovery failure"));
      await settle();
      expect(publish.mock.calls).toEqual([[fresh.objects]]);
      expect(text()).toContain("labels");
      expect(text()).not.toContain("obsolete_events");
      expect(text()).not.toContain("Some tables or views are hidden.");
      expect(alertText()).toBeNull();
      expect(treeItem("labels").tabIndex).toBe(0);
    },
  );

  it.each(["success", "error"])(
    "drops a stale column %s without clearing the reopened branch's request",
    async (outcome) => {
      const initial = schema(table("events"));
      const fresh = schema(table("events"), table("labels"));
      const old = deferred<ObjectInfo>();
      const current = deferred<ObjectInfo>();
      ipc.discover.mockResolvedValueOnce(initial).mockResolvedValueOnce(fresh);
      ipc.describeObject.mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
      const { sidebar, publish } = mountSidebar();
      await settle();
      await settle();
      expand("events");
      await sidebar.refreshMetadata();
      await settle();
      expand("events");
      if (outcome === "success") {
        old.resolve({ ...table("events", "stale_column"), column_metadata_truncated: true });
      } else old.reject(new Error("stale column failure"));
      await settle();
      expect(text()).toContain("Loading columns…");
      expect(text()).not.toContain("stale_column");
      expect(text()).not.toContain("Some columns or types are hidden.");
      expect(alertText()).toBeNull();
      expect(publish.mock.calls).toEqual([[initial.objects], [fresh.objects]]);

      const detailed = table("events", "active_column");
      current.resolve(detailed);
      await settle();
      expect(text()).toContain("active_column");
      expect(publish).toHaveBeenLastCalledWith([detailed, table("labels")]);
    },
  );

  it("keeps sibling objects usable and lets the keyboard retry a failed branch", async () => {
    ipc.discover.mockResolvedValue(schema(table("events"), table("labels")));
    ipc.describeObject
      .mockRejectedValueOnce(new Error("events columns unavailable"))
      .mockResolvedValueOnce(table("events", "active_column"));
    const { sidebar, select } = mountSidebar();
    await settle();
    const events = treeItem("events");
    events.focus();
    key(events, "ArrowRight");
    await settle();
    expect(events.querySelector("[role='alert']")?.textContent).toContain(
      "events columns unavailable",
    );
    key(events, "ArrowDown");
    expect(document.activeElement).toBe(treeItem("labels"));
    key(treeItem("labels"), "Enter");
    expect(select).toHaveBeenLastCalledWith(table("labels"));

    key(treeItem("labels"), "ArrowUp");
    key(events, "ArrowRight");
    await settle();
    expect(alertText()).toBeNull();
    key(events, "ArrowRight");
    expect(document.activeElement?.textContent).toContain("active_column");

    await sidebar.refreshMetadata();
    await settle();
    expect(document.activeElement).toBe(events);
    expect(events.getAttribute("aria-expanded")).toBe("false");
  });

  it("keeps the current tree on a refresh error and clears the alert when a retry succeeds", async () => {
    ipc.discover
      .mockResolvedValueOnce(schema(table("events")))
      .mockRejectedValueOnce(new Error("schema unavailable"))
      .mockResolvedValueOnce(schema(table("labels")));
    const { sidebar, publish } = mountSidebar();
    await settle();
    await sidebar.refreshMetadata();
    await settle();
    expect(alertText()).toBe("schema unavailable");
    expect(text()).toContain("events");
    expect(publish).toHaveBeenCalledTimes(1);

    await sidebar.refreshMetadata();
    await settle();
    expect(alertText()).toBeNull();
    expect(text()).toContain("labels");
    expect(text()).not.toContain("events");
    expect(publish).toHaveBeenLastCalledWith([table("labels")]);
  });

  it("does not republish a discovery after disconnect start or unmount", async () => {
    const old = deferred<DiscoverResult>();
    const pending = deferred<DiscoverResult>();
    ipc.discover.mockReturnValueOnce(old.promise).mockReturnValueOnce(pending.promise);
    const { sidebar, closing, publish } = mountSidebar();
    await settle();
    closing.current = true;
    await settle();
    await sidebar.refreshMetadata();
    expect(ipc.discover).toHaveBeenCalledTimes(1);
    closing.current = false;
    await settle();
    old.resolve(schema(table("obsolete_events")));
    await settle();
    expect(publish).not.toHaveBeenCalled();
    expect(text()).toContain("Refresh metadata to load the schema.");

    const refresh = sidebar.refreshMetadata();
    expect(ipc.discover).toHaveBeenCalledTimes(2);
    unmountCurrent();
    pending.resolve(schema(table("unmounted_events")));
    await refresh;
    expect(publish).not.toHaveBeenCalled();
  });
});
