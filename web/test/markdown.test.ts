import { expect, test } from "bun:test";
import { plainText, renderProtocolMarkdown } from "../src/markdown";

/** The text with its emphasis, and without what makes a link one. */
function emphasis(md: string): string {
  return renderProtocolMarkdown(md).replace(/<\/?(button|a|span)\b[^>]*>/g, "");
}

test("signs with a backslash are part of the text", () => {
  expect(emphasis("\\*katils, *a \\* b*, \\[sic\\](x) \\<b>")).toBe(
    "*katils, <em>a * b</em>, [sic](x) &lt;b&gt;",
  );
  expect(emphasis("one\\\ntwo\nthree")).toBe("one<br/>two\nthree");
  expect(plainText("\\[sic\\] *a \\* b*\\\n[c](node:x)")).toBe("[sic] a * b\nc");
});

test("emphasis can be in the words of a link, or go around one", () => {
  expect(emphasis("his play [*Masquerade*](node:wd:Q3297216).")).toBe("his play <em>Masquerade</em>.");
  expect(emphasis("**1859 ([Preface](passage:p#4) & *Capital*):** *what* is")).toBe(
    "<strong>1859 (Preface &amp; <em>Capital</em>):</strong> <em>what</em> is",
  );
  expect(emphasis("***both***, 2 * 3, **a** and **b**")).toBe(
    "<em><strong>both</strong></em>, 2 * 3, <strong>a</strong> and <strong>b</strong>",
  );
});
