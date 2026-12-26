export interface XmlNode {
  name: string;
  attributes: [string, string][];
  text: string;
  children: XmlNode[];
}
/** The browser's parser neither loads external entities nor runs anything. */
export function parseXml(text: string): XmlNode {
  const doc = new DOMParser().parseFromString(text, "application/xml");
  const error = doc.querySelector("parsererror");
  if (error || !doc.documentElement) throw new Error("This is not well-formed XML");
  const walk = (e: Element): XmlNode => ({
    name: e.nodeName,
    attributes: [...e.attributes].map((a) => [a.name, a.value]),
    text: [...e.childNodes].filter((n) => n.nodeType === 3 || n.nodeType === 4).map((n) => n.nodeValue ?? "").join("").trim(),
    children: [...e.children].map(walk),
  });
  return walk(doc.documentElement);
}

/** Puts elements on their own lines. Elements that contain text stay as they are. */
export function formatXml(text: string): string {
  const tokens = text.match(/<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<![^>[]*(?:\[[\s\S]*?\]\s*)?>|<(?:"[^"]*"|'[^']*'|[^'">])*>|[^<]+/g);
  if (!tokens || tokens.join("") !== text) return text;
  const out: string[] = [];
  const mixed: boolean[] = [];
  let depth = 0;
  let inline = false;
  const line = (s: string) => out.push(out.length ? "\n" : "", "  ".repeat(depth), s);
  tokens.forEach((t, i) => {
    const tag = t.startsWith("<") && !t.startsWith("<![CDATA[");
    if (!tag) {
      if (!t.trim()) {
        if (inline) out.push(t);
      } else {
        inline = true;
        out.push(t);
      }
      return;
    }
    if (t.startsWith("</")) {
      depth = Math.max(0, depth - 1);
      const empty = tokens[i - 1]?.startsWith("<") && !/^<[/!?]/.test(tokens[i - 1]!) && !tokens[i - 1]!.endsWith("/>");
      if (inline || empty) out.push(t);
      else line(t);
      inline = mixed.pop() ?? false;
      return;
    }
    if (inline) out.push(t);
    else line(t);
    if (!/^<[!?]/.test(t) && !t.endsWith("/>")) {
      mixed.push(inline);
      depth++;
    }
  });
  return out.join("");
}
