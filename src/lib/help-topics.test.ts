import { describe, expect, it } from "vitest";
import { decodeHelpIndex, encodeHelpIndex, mapHelpTopics } from "./help-topics";

describe("offline palette topics", () => {
  it("keeps Unicode and quotes as data and omits body text and non-page entries", () => {
    const title = `"Å" & '雪' </meta><b>`;
    const docs = [
      null,
      "bogus",
      { location: "", title: "Home" },
      { location: "guide/#section", title: "Section" },
      { location: "index.js", title: "Script" },
      { location: "missing/" },
      { location: {}, title: "Object" },
      { location: "guide/", title, text: "unneeded" },
      { location: "guide/page.html", title: "Page" },
    ];
    const content = encodeHelpIndex(JSON.stringify({ docs }));
    expect(content).not.toMatch(/[<>"'&]|unneeded/);
    const topics = decodeHelpIndex(content);
    expect(topics).toEqual([
      { title, location: "help/guide/index.html" },
      { title: "Page", location: "help/guide/page.html" },
    ]);
    expect(topics).toEqual(mapHelpTopics(docs));
  });

  it("caps both paths at the first 500 usable titles", () => {
    const docs = Array.from({ length: 510 }, (_, i) => ({ title: String(i), location: i + "/" }));
    docs.unshift({ title: "Anchor", location: "page/#skip" });
    const topics = decodeHelpIndex(encodeHelpIndex(JSON.stringify({ docs })));
    expect(topics).toEqual(mapHelpTopics(docs));
    expect(topics).toHaveLength(500);
    expect(topics[499]?.title).toBe("499");
  });

  it("handles absent or malformed search data without disabling installed help", () => {
    for (const index of ["", "{", "null", "{}", '{"docs":42}']) {
      const content = encodeHelpIndex(index);
      expect(content).not.toBe("");
      expect(decodeHelpIndex(content)).toEqual([]);
    }
    expect(decodeHelpIndex("%")).toEqual([]);
    expect(decodeHelpIndex("null")).toEqual([]);
  });
});
