import type { WorkSummary } from "./types";
import { fold } from "./versions";

const collator = new Intl.Collator("en");

/** Puts names of shelves in order, each once. */
export function sortShelves(names: string[]): string[] {
  return [...new Set(names)].sort(collator.compare);
}

/** Every shelf that something is on. */
export function shelvesOf(works: WorkSummary[]): string[] {
  return sortShelves(works.flatMap((work) => work.shelves));
}

/** The shelf a name stands for, since one there is already may be typed another way. */
export function matchShelf(typed: string, shelves: string[]): string {
  return shelves.find((shelf) => fold(shelf) === fold(typed)) ?? typed;
}

/** The shelves a work is on, before and after a change. */
export interface ShelfChange {
  workId: string;
  before: string[];
  after: string[];
}

function changeOf({ work_id, shelves }: WorkSummary, after: string[]): ShelfChange {
  return { workId: work_id, before: shelves, after: sortShelves(after) };
}

/** Leaves out the works that are on it already. */
export function addToShelf(works: WorkSummary[], shelf: string): ShelfChange[] {
  return works
    .filter((work) => !work.shelves.includes(shelf))
    .map((work) => changeOf(work, [...work.shelves, shelf]));
}

export function takeOffShelf(works: WorkSummary[], shelf: string): ShelfChange[] {
  return works
    .filter((work) => work.shelves.includes(shelf))
    .map((work) => changeOf(work, work.shelves.filter((name) => name !== shelf)));
}

/** Where there is a shelf called `to` already, the two become one. */
export function renameShelf(works: WorkSummary[], from: string, to: string): ShelfChange[] {
  return works
    .filter((work) => work.shelves.includes(from))
    .map((work) => changeOf(work, work.shelves.map((name) => (name === from ? to : name))));
}
