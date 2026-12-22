/** Draws the rows of a long table only near the screen, so that it takes no longer than a short one.
 * The rest are left out in groups, each as tall as its rows were, or else as most rows are. A place
 * in it is therefore a row, as how far down the page that is can change. */

/** Rows that are drawn, and left out, together. They fill more than a screen. */
const GROUP_ROWS = 50;

export interface LongTableOptions {
  /** What rows look like, since it decides how tall they are. */
  look: string;
  rowCount: number;
  renderRow: (index: number) => string;
  /** Rows were drawn, here or for the first time. */
  onDrawn: (rows: HTMLElement) => void;
}

/** The first row on screen, and how far below the top of the screen it starts. */
export interface PlaceInTable {
  index: number;
  top: number;
}

export interface LongTable {
  /** Draws what is near the screen by now, before the browser gets to show it empty. */
  drawNear: () => void;
  /** Where the page is scrolled to; null unless that is past the start of the table. */
  place: () => PlaceInTable | null;
  /** Scrolls to a place, or as near as there are rows, and draws what is there. */
  returnTo: (place: PlaceInTable) => void;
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

/** How tall most rows are, kept while the table looks the same so as not to draw rows to find out. */
let usual = { look: "", height: 0 };

export function fillLongTable(
  table: HTMLTableElement,
  { look, rowCount, renderRow, onDrawn }: LongTableOptions,
): LongTable {
  for (const body of [...table.tBodies]) body.remove();
  table.ariaRowCount = String(rowCount + 1);
  const groups: Group[] = [];
  for (let from = 0; from < rowCount; from += GROUP_ROWS) {
    const body = table.createTBody();
    body.setAttribute("role", "rowgroup");
    groups.push({ body, from, to: Math.min(from + GROUP_ROWS, rowCount), isDrawn: false });
  }

  const leaveOut = (group: Group, height: number): void => {
    group.isDrawn = false;
    group.body.replaceChildren();
    // Without rows it is a plain box, which the table puts in a cell of its own.
    group.body.style.cssText = `display: block; height: ${height}px`;
  };

  const drawGroup = (group: Group): void => {
    if (group.isDrawn) return;
    const { body, from, to } = group;
    const before = body.getBoundingClientRect();
    group.isDrawn = true;
    body.style.cssText = "";
    body.innerHTML = Array.from({ length: to - from }, (_, i) => renderRow(from + i)).join("");
    onDrawn(body);
    [...body.rows].forEach((row, i) => {
      row.ariaRowIndex = String(from + i + 2); // After the headings.
    });
    // What is on screen stays where it is when rows above it turn out taller or shorter.
    const grown = body.getBoundingClientRect().height - before.height;
    if (before.bottom <= 0 && grown !== 0) window.scrollBy({ top: grown, behavior: "instant" });
  };

  const drawNear = (): void => {
    const screen = window.innerHeight;
    for (const group of groups) {
      const { top, bottom } = group.body.getBoundingClientRect();
      if (bottom > -screen && top < 2 * screen) drawGroup(group);
    }
  };

  const draw = (index: number): HTMLElement => {
    const at = Math.floor(index / GROUP_ROWS);
    for (const group of groups.slice(Math.max(at - 1, 0), at + 2)) drawGroup(group);
    return groups[at]!.body.rows[index % GROUP_ROWS]!;
  };

  const groupOf = new Map<Element, Group>(groups.map((group) => [group.body, group]));
  const near = new IntersectionObserver(
    (entries) => {
      for (const { target, isIntersecting } of entries) {
        const group = groupOf.get(target)!;
        const { height } = target.getBoundingClientRect();
        if (isIntersecting) drawGroup(group);
        // Not while another page is shown, nor from under the reader's cursor.
        else if (group.isDrawn && height > 0 && !target.contains(document.activeElement)) {
          leaveOut(group, height);
        }
      }
    },
    { rootMargin: "100% 0px" },
  );

  const lookNow = `${look} ${table.clientWidth}`;
  if (usual.look !== lookNow) {
    const first = groups[0]!;
    drawGroup(first);
    usual = { look: lookNow, height: first.body.getBoundingClientRect().height / first.to };
  }
  for (const group of groups) {
    if (!group.isDrawn) leaveOut(group, (group.to - group.from) * usual.height);
  }
  drawNear();
  for (const { body } of groups) near.observe(body);

  return {
    drawNear,
    place: () => {
      if (table.getBoundingClientRect().top >= 0) return null;
      for (const { body, from } of groups) {
        for (const [i, row] of [...body.rows].entries()) {
          const { top, bottom } = row.getBoundingClientRect();
          if (bottom > 0) return { index: from + i, top };
        }
      }
      return null;
    },
    returnTo: ({ index, top }) => {
      const row = draw(Math.min(index, rowCount - 1));
      window.scrollBy({ top: row.getBoundingClientRect().top - top, behavior: "instant" });
      drawNear();
    },
    draw,
    stop: () => near.disconnect(),
  };
}
