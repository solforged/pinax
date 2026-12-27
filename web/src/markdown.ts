import type { Snippet } from "./types";

export function escapeHtml(input: string): string {
  return input
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/**
 * Renders inline CommonMark protocol links (`node:`, `passage:`, `wiki:`) safely into
 * interactive HTML spans so nested PoE2 tooltips can spawn child cards recursively.
 */
export function renderProtocolMarkdown(md: string): string {
  // Signs with a backslash are part of the text, and wait outside it so that they mark nothing.
  const signs: string[] = [];
  const marked = md.replace(/\\([\\*_`[\]<>#\n])/g, (_, sign: string) => {
    // One at the end of a line keeps the break.
    signs.push(sign === "\n" ? "<br/>" : escapeHtml(sign));
    return `\x01${signs.length - 1}\x01`;
  });
  // Emphasis can be in the words of a link or go around one, so links wait there too.
  const links: string[] = [];
  const text = marked.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, surface: string, uri: string) => {
    links.push(renderLink(formatInlineEmphasis(escapeHtml(surface)), uri.trim()));
    return `\0${links.length - 1}\0`;
  });
  return formatInlineEmphasis(escapeHtml(text))
    .replace(/\0(\d+)\0/g, (_, i: string) => links[Number(i)]!)
    .replace(/\x01(\d+)\x01/g, (_, i: string) => signs[Number(i)]!);
}

function renderLink(surface: string, uri: string): string {
  const [, scheme, rest = ""] = /^(node|passage|wiki|https?):(.*)$/.exec(uri) ?? [];
  if (scheme === "node") {
    return `<button type="button" class="proto-link proto-node" data-scheme="node" data-node-id="${escapeHtml(rest)}">${surface}</button>`;
  }
  if (scheme === "passage" && rest.indexOf("#") > 0) {
    const workId = escapeHtml(rest.slice(0, rest.indexOf("#")));
    const locator = escapeHtml(rest.slice(rest.indexOf("#") + 1));
    return `<button type="button" class="proto-link proto-passage" data-scheme="passage" data-work-id="${workId}" data-locator="${locator}">${surface}</button>`;
  }
  if (scheme === "wiki") {
    return `<span class="proto-link proto-wiki" data-scheme="wiki" data-wiki-path="${escapeHtml(rest)}">${surface}</span>`;
  }
  if (scheme?.startsWith("http") && rest.startsWith("//")) {
    return `<a class="proto-link proto-ext" href="${escapeHtml(uri)}" target="_blank" rel="noreferrer">${surface}</a>`;
  }
  return surface;
}

interface MarkdownBlock {
  tag: "p" | "h3" | "h4" | "ul" | "ol" | "blockquote";
  /** More than one only in a list. */
  items: string[];
}

/** Renders a longer text: paragraphs, headings, lists and quotations, with the same links. */
export function renderMarkdownBlocks(md: string): string {
  const blocks: MarkdownBlock[] = [];
  let isOpen = false;
  for (const line of md.split("\n")) {
    // A line that starts with "1859. " is more likely a year than an item.
    const marked = /^\s*(#{1,6}(?=\s)|[-*+](?=\s)|\d{1,2}\.(?=\s)|>)\s*(.*)$/;
    const [, marks, text] = marked.exec(line) ?? [];
    if (!line.trim() || line.trim() === ">") {
      isOpen = false;
    } else if (marks?.startsWith("#")) {
      blocks.push({ tag: marks.length < 3 ? "h3" : "h4", items: [text!] });
      isOpen = false;
    } else {
      const tag = !marks ? "p" : marks === ">" ? "blockquote" : /\d/.test(marks) ? "ol" : "ul";
      const isItem = tag === "ul" || tag === "ol";
      const words = tag === "blockquote" ? text!.replace(/^\[![^\]]+\]\s*/, "") : (text ?? line);
      const last = isOpen ? blocks.at(-1) : undefined;
      if (last && last.tag === tag && isItem) {
        last.items.push(words);
      } else if (last && (last.tag === tag || tag === "p")) {
        // The line goes on with what the last one said.
        last.items.push(`${last.items.pop()} ${words.trim()}`);
      } else {
        blocks.push({ tag, items: [words] });
        isOpen = true;
      }
    }
  }
  return blocks
    .map(({ tag, items }) => {
      const texts = items.map((item) => renderProtocolMarkdown(item.trim()));
      const isList = tag === "ul" || tag === "ol";
      return `<${tag}>${isList ? texts.map((text) => `<li>${text}</li>`).join("") : texts.join("")}</${tag}>`;
    })
    .join("");
}

/** The words alone, for a line that has no room for links. */
export function plainText(md: string): string {
  return md
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/\\([\\*_`[\]<>#\n])|\*+/g, (_, sign?: string) => sign ?? "");
}

export function renderSnippet(parts: Snippet): string {
  return parts
    .map((part, i) => (i % 2 === 1 ? `<mark>${escapeHtml(part)}</mark>` : escapeHtml(part)))
    .join("");
}

function formatInlineEmphasis(escaped: string): string {
  return escaped
    .replace(/\*\*(?!\*)((?:[^*]|\*(?!\*))+)\*\*/g, "<strong>$1</strong>")
    .replace(/\*([^*]+)\*/g, "<em>$1</em>");
}
