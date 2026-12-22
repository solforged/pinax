/** Draws the rows of a long table only near the screen, so that it takes no longer than a short one.
 * The rest are left out in groups, each as tall as its rows were, or else as most rows are. */

/** Rows that are drawn, and left out, together. They fill more than a screen. */
const GROUP_ROWS = 50;

export interface LongTableOptions {
  /** What rows look like, since it decides how tall they are. */
  look: string;
  /** What each row is of. */
  keys: string[];
  renderRow: (index: number) => string;
  /** Rows were drawn, here or for the first time. */
  onDrawn: (rows: HTMLElement) => void;
}

export interface LongTable {
  /** Draws what is near the screen by now, before the browser gets to show it empty. */
  drawNear: () => void;
  /** Draws a row and those around it, however far from the screen, and gives it. */
  draw: (index: number) => HTMLElement;
  stop: () => void;
}

interface Group {
  body: HTMLTableSectionElement;
  from: number;
  to: number;
  isDrawn: boolean;
}

/** How tall rows are, kept while the table looks the same: a page drawn again is then as long as
 * it was, so a place to scroll back to still has the same rows. */
let heights = { look: "", usual: 0, known: new Map<string, number>() };

export function fillLongTable(
  table: HTMLTableElement,
  { look, keys, renderRow, onDrawn }: LongTableOptions,
): LongTable {
  const lookNow = `${look} ${table.clientWidth}`;
  if (heights.look !== lookNow) heights = { look: lookNow, usual: 0, known: new Map() };
  const { known } = heights;

  for (const body of [...table.tBodies]) body.remove();
  table.ariaRowCount = String(keys.length + 1);
  const groups: Group[] = [];
  for (let from = 0; from < keys.length; from += GROUP_ROWS) {
    const body = table.createTBody();
    body.setAttribute("role", "rowgroup");
    groups.push({ body, from, to: Math.min(from + GROUP_ROWS, keys.length), isDrawn: false });
  }

  const leaveOut = (group: Group, height: number): void => {
    group.isDrawn = false;
    group.body.replaceChildren();
    // Without rows it is a plain box, which the table puts in a cell of its own.
    group.body.style.cssText = `display: block; height: ${height}px`;
  };

  const draw = (group: Group): void => {
    if (group.isDrawn) return;
    const { body, from, to } = group;
    const before = body.getBoundingClientRect();
    group.isDrawn = true;
    body.style.cssText = "";
    body.innerHTML = keys.slice(from, to).map((_, i) => renderRow(from + i)).join("");
    onDrawn(body);
    [...body.rows].forEach((row, i) => {
      row.ariaRowIndex = String(from + i + 2); // After the headings.
      known.set(keys[from + i]!, row.getBoundingClientRect().height);
    });
    // What is on screen stays where it is when rows above it turn out taller or shorter.
    const grown = body.getBoundingClientRect().height - before.height;
    if (before.bottom <= 0 && grown !== 0) window.scrollBy({ top: grown, behavior: "instant" });
  };

  const drawNear = (): void => {
    const screen = window.innerHeight;
    for (const group of groups) {
      const { top, bottom } = group.body.getBoundingClientRect();
      if (bottom > -screen && top < 2 * screen) draw(group);
    }
  };

  const groupOf = new Map<Element, Group>(groups.map((group) => [group.body, group]));
  const near = new IntersectionObserver(
    (entries) => {
      for (const { target, isIntersecting } of entries) {
        const group = groupOf.get(target)!;
        const { height } = target.getBoundingClientRect();
        if (isIntersecting) draw(group);
        // Not while another page is shown, nor from under the reader's cursor.
        else if (group.isDrawn && height > 0 && !target.contains(document.activeElement)) {
          leaveOut(group, height);
        }
      }
    },
    { rootMargin: "100% 0px" },
  );

  if (heights.usual === 0) {
    const first = groups[0]!;
    draw(first);
    heights.usual = first.body.getBoundingClientRect().height / (first.to - first.from);
  }
  const { usual } = heights;
  for (const group of groups) {
    if (group.isDrawn) continue;
    const rows = keys.slice(group.from, group.to);
    leaveOut(group, rows.reduce((sum, key) => sum + (known.get(key) ?? usual), 0));
  }
  drawNear();
  for (const { body } of groups) near.observe(body);

  return {
    drawNear,
    draw: (index) => {
      const at = Math.floor(index / GROUP_ROWS);
      for (const group of groups.slice(Math.max(at - 1, 0), at + 2)) draw(group);
      return groups[at]!.body.rows[index % GROUP_ROWS]!;
    },
    stop: () => near.disconnect(),
  };
}
