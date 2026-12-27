export interface HelpTopic {
  title: string;
  location: string;
}

const HELP_TOPIC_CAP = 500;

// The palette needs page titles and paths only. Keep the same order and
// limit for the packaged app and dev server. Native help_open checks paths.
function pages(docs: unknown): HelpTopic[] {
  const out: HelpTopic[] = [];
  if (!Array.isArray(docs)) return out;
  for (const doc of docs) {
    if (out.length >= HELP_TOPIC_CAP) break;
    if (typeof doc !== "object" || doc === null) continue;
    const { location, title } = doc;
    if (typeof location !== "string" || typeof title !== "string") continue;
    if (location === "" || location.includes("#")) continue;
    if (!location.endsWith("/") && !location.endsWith(".html")) continue;
    out.push({ title, location });
  }
  return out;
}

export function mapHelpTopics(docs: unknown): HelpTopic[] {
  return pages(docs).map(({ title, location }) => ({
    title,
    location: "help/" + location + (location.endsWith("/") ? "index.html" : ""),
  }));
}

// Vite places this data in an inert HTML meta attribute. Empty content means
// no help package. A present package with no usable index still supports F1.
export function encodeHelpIndex(index: string): string {
  let docs: unknown;
  try {
    docs = JSON.parse(index)?.docs;
  } catch {
    return "[]";
  }
  return encodeURIComponent(JSON.stringify(pages(docs))).replaceAll("'", "%27");
}

export function decodeHelpIndex(content: string): HelpTopic[] {
  try {
    return mapHelpTopics(JSON.parse(decodeURIComponent(content)));
  } catch {
    return [];
  }
}
