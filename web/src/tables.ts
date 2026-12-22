/** Whether a text is laid out as a table: a line for each row and a tab between its cells. */
export function isTabbed(text: string): boolean {
  return text.includes("\t");
}

/** Mostly digits, whatever sign or unit they have, as "£1 9s. 0d.", or dashes for none. */
function isFigure(cell: string): boolean {
  const letters = cell.match(/\p{L}/gu)?.length ?? 0;
  return /\d|^[—–\s-]+$/.test(cell) && letters <= cell.length * 0.4;
}

/**
 * Draws a tabbed text, or the part of it from `start` to `end`. A line without a tab goes across
 * the table: a title, or a note when no row follows. Each tab and line break stays in the cell it
 * ends, so a selection counts the characters the text has.
 */
export function renderTable(
  text: string,
  renderCell: (start: number, end: number) => string,
  start = 0,
  end = text.length,
): string {
  const lines = text.split("\n").map((line) => line.split("\t"));
  const rows = lines.filter((cells) => cells.length > 1);
  const lastRow = lines.lastIndexOf(rows.at(-1)!);
  const columns = Math.max(...rows.map((cells) => cells.length));
  // What stands above a column's first figure is its heading.
  const isOfFigures = Array.from({ length: columns }, (_, column) => {
    const filled = rows.map((cells) => cells[column] ?? "").filter((cell) => cell !== "");
    const body = filled.slice(filled.findIndex(isFigure));
    return column > 0 && body.filter(isFigure).length * 2 > body.length;
  });

  const clip = (at: number): number => Math.min(Math.max(at, start), end);
  let at = 0;
  let out = "";
  lines.forEach((cells, line) => {
    const lineStart = at;
    let row = "";
    cells.forEach((cell, column) => {
      const cellEnd = at + cell.length;
      const inner = renderCell(clip(at), clip(cellEnd)) + text.slice(clip(cellEnd), clip(cellEnd + 1));
      if (cells.length === 1) {
        const kind = line > lastRow ? "table-note" : "table-title";
        row += `<td class="${kind}" colspan="${columns}">${inner}</td>`;
      } else {
        const align = isOfFigures[column] ? " to-right" : "";
        row += `<td class="${isFigure(cell) ? "figure" : "words"}${align}">${inner}</td>`;
      }
      at = cellEnd + 1;
    });
    if (clip(lineStart) < clip(at)) out += `<tr>${row}</tr>`;
  });
  return `<table class="text-table">${out}</table>`;
}
