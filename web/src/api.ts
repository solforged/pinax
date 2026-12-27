import { invoke, isTauri } from "@tauri-apps/api/core";
import type { TextSelection } from "./reader";
import type {
  AboutWork,
  AddedBook,
  AddedPerson,
  Around,
  BookCheck,
  BookToAdd,
  CheckedText,
  DetailChanges,
  Differences,
  DocView,
  EntryChange,
  EntryList,
  EntryReview,
  EntryView,
  FindResults,
  FoundPerson,
  HorizonParam,
  KnownPerson,
  LibraryOverview,
  MarkMove,
  MnemeCardKind,
  NameAnswer,
  NoteChange,
  NoteView,
  PassageView,
  Person,
  Quotation,
  QuoteAnswer,
  RailView,
  ReadingPosition,
  RemovedBook,
  ReplacedText,
  ResolvedCard,
  SearchResults,
  Tie,
  VersionId,
  WikidataItem,
  Words,
  WordView,
  WorkLinks,
} from "./types";

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  if (isTauri()) return askApp(url, init);
  const resp = await fetch(url, init);
  const data = await resp.json().catch(() => ({}));
  if (!resp.ok) throw new Error(problemIn(data) ?? `HTTP ${resp.status}`);
  return data as T;
}

/** In the app there is no server, and the app itself answers. It is not asked by `fetch`, since
 * Android gives an app the address of a request but not its body. */
async function askApp<T>(target: string, init?: RequestInit): Promise<T> {
  const method = init?.method ?? "GET";
  const body = init?.body ? await toBase64(await new Response(init.body).blob()) : "";
  return invoke<T>("answer", { method, target, body }).catch((refusal: unknown) => {
    throw new Error(problemIn(refusal) ?? String(refusal));
  });
}

/** `Uint8Array.toBase64` is missing from the WebView of phones that are not up to date. */
function toBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).replace(/^[^,]*,?/, ""));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

function problemIn(data: unknown): string | null {
  return typeof data === "object" && data !== null && "error" in data ? String(data.error) : null;
}

function appendHorizon(params: URLSearchParams, docId: string | null, horizon: HorizonParam): void {
  if (horizon.mode === "reading" && docId) {
    params.set("doc", docId);
    params.set("horizon_ord", String(horizon.ord));
  } else if (horizon.mode === "historical_era") {
    params.set("horizon_era", horizon.era);
  } else if (horizon.mode === "marks") {
    params.set("horizon", "marks");
  }
}

/** The library as last fetched. It was asked for after its revision, so it is that or newer. */
let latest: { revision: string; library: LibraryOverview } | null = null;

export const api = {
  /** Gives the same object for as long as nothing has changed, since every page asks for it and it
   * is long. */
  async getLibrary(): Promise<LibraryOverview> {
    const { revision } = await fetchJson<{ revision: string }>("/api/v1/library/revision");
    if (latest?.revision !== revision) {
      latest = { revision, library: await fetchJson<LibraryOverview>("/api/v1/library") };
    }
    return latest.library;
  },

  /** Searches the book's whole text, so it is asked for one book at a time. */
  getLinks(workId: string): Promise<WorkLinks> {
    return fetchJson(`/api/v1/links?${new URLSearchParams({ doc_id: workId }).toString()}`);
  },

  /** Opens a section of the first version given, with the others beside it. */
  getDoc(workId: string, versions: string[], section?: string): Promise<DocView> {
    const [edition, ...beside] = versions;
    const params = new URLSearchParams();
    if (edition) params.set("edition", edition);
    if (beside.length > 0) params.set("beside", beside.join(","));
    if (section) params.set("section", section);
    return fetchJson(`/api/v1/docs/${encodeURIComponent(workId)}?${params.toString()}`);
  },

  getCodex(docId: string, horizon: HorizonParam): Promise<ResolvedCard[]> {
    const params = new URLSearchParams({ doc: docId });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/codex?${params.toString()}`);
  },

  searchWork(
    docId: string,
    edition: string,
    query: string,
    horizon: HorizonParam,
  ): Promise<SearchResults> {
    const params = new URLSearchParams({ doc: docId, edition, q: query, limit: "30" });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/search?${params.toString()}`);
  },

  /** Searches every book as far as it has been read, or to the end of those in `whole`. */
  find(
    query: string,
    options: { workId: string | null; prefer: string[]; whole: string[] },
  ): Promise<FindResults> {
    const params = new URLSearchParams({ q: query });
    if (options.workId) params.set("doc", options.workId);
    if (options.prefer.length > 0) params.set("prefer", options.prefer.join(","));
    if (options.whole.length > 0) params.set("whole", options.whole.join(","));
    return fetchJson(`/api/v1/find?${params.toString()}`);
  },

  getEntries(): Promise<EntryList> {
    return fetchJson("/api/v1/entries");
  },

  /** Books in `whole` that use its name in question are quoted to their end. */
  getEntry(nodeId: string, whole: string[] = []): Promise<EntryView> {
    const params = new URLSearchParams(whole.length > 0 ? { whole: whole.join(",") } : {});
    return fetchJson(`/api/v1/entries/${encodeURIComponent(nodeId)}?${params.toString()}`);
  },

  /** What everyone writes about an entry. Quotes the versions in `prefer`, given as `work/version`,
   * before others, and the works in `whole` to their end. */
  getWords(nodeId: string, options: { prefer: string[]; whole: string[] }): Promise<Words> {
    const params = new URLSearchParams();
    if (options.prefer.length > 0) params.set("prefer", options.prefer.join(","));
    if (options.whole.length > 0) params.set("whole", options.whole.join(","));
    return fetchJson(`/api/v1/words/${encodeURIComponent(nodeId)}?${params.toString()}`);
  },

  /** Everyone in the codex and every author, by when they were born. */
  getPeople(): Promise<KnownPerson[]> {
    return fetchJson("/api/v1/people");
  },

  /** Who writes about whom, in the whole library. */
  getTies(): Promise<Tie[]> {
    return fetchJson("/api/v1/ties");
  },

  /** Whom an author without a codex entry writes about, and who quotes them. */
  getAround(name: string): Promise<Around> {
    return fetchJson(`/api/v1/authors/${encodeURIComponent(name)}`);
  },

  /** What an entry says as far as the reader has read, and what each text rests on. Passages of the
   * works in `whole` are quoted to their end. */
  getReview(nodeId: string, whole: string[]): Promise<EntryReview> {
    const params = new URLSearchParams(whole.length > 0 ? { whole: whole.join(",") } : {});
    return fetchJson(`/api/v1/review/${encodeURIComponent(nodeId)}?${params.toString()}`);
  },

  /** Answers for texts of an entry, and gives it as it is then. */
  checkEntry(nodeId: string, answers: CheckedText[]): Promise<EntryReview> {
    return fetchJson("/api/v1/events/entry-check", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ node_id: nodeId, answers }),
    });
  },

  /** Renames an entry, says when a person lived, or removes the entry or puts it back. */
  editEntry(nodeId: string, change: EntryChange): Promise<unknown> {
    return fetchJson("/api/v1/events/edit-entry", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ node_id: nodeId, change }),
    });
  },

  /** Gives an author without a codex entry one. */
  addPerson(person: { name: string; item: string | null; lived: string }): Promise<AddedPerson> {
    return fetchJson("/api/v1/events/add-person", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(person),
    });
  },

  /** Finds who a person may be on Wikidata, the likeliest first. Blank `search` goes by their entry
   * or name. */
  lookUpPerson(asked: Person & { search: string }): Promise<FoundPerson[]> {
    return fetchJson("/api/v1/wikidata/person", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(asked),
    });
  },

  getNode(nodeId: string, docId: string | null, horizon: HorizonParam): Promise<ResolvedCard> {
    const params = new URLSearchParams();
    appendHorizon(params, docId, horizon);
    const qs = params.toString();
    return fetchJson(`/api/v1/nodes/${encodeURIComponent(nodeId)}${qs ? `?${qs}` : ""}`);
  },

  getRail(
    docId: string,
    edition: string,
    startOrd: number,
    endOrd: number,
    horizon: HorizonParam,
  ): Promise<RailView> {
    const params = new URLSearchParams({
      doc: docId,
      edition,
      start: String(startOrd),
      end: String(endOrd),
    });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/rail?${params.toString()}`);
  },

  /** Finds a passage by address, or by a block of the base version, in any version. */
  getPassage(workId: string, locator: string, edition?: string): Promise<PassageView> {
    const params = new URLSearchParams({ work: workId, locator, window: "0" });
    if (edition) params.set("edition", edition);
    return fetchJson(`/api/v1/passage?${params.toString()}`);
  },

  /** What is known of the word at a byte of a block; null where there is none. */
  lookUpWord(
    work: string,
    edition: string,
    block: string,
    offset: number,
  ): Promise<WordView | null> {
    const params = new URLSearchParams({ work, edition, block, offset: String(offset) });
    return fetchJson(`/api/v1/word?${params.toString()}`);
  },

  /** Selected words as Markdown for a sheet. Fails, saying why, if a sheet could not find them. */
  getSheetQuote(sel: TextSelection): Promise<{ markdown: string }> {
    const params = new URLSearchParams({
      work: sel.docId,
      edition: sel.editionId,
      block: sel.blockId,
      start: String(sel.startByte),
      end: String(sel.endByte),
    });
    return fetchJson(`/api/v1/sheet-quote?${params.toString()}`);
  },

  promoteWiki(nodeId: string): Promise<{ ok: boolean; path: string }> {
    return fetchJson("/api/v1/promote-wiki", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ node_id: nodeId }),
    });
  },

  captureCard(payload: {
    deck_id: string;
    deck_title: string;
    card_id: string;
    kind: MnemeCardKind;
    source: string;
    prompt: string;
    answer: string;
    tags: string[];
  }): Promise<{ ok: boolean; path: string }> {
    return fetchJson("/api/v1/capture-card", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  moveMark(payload: {
    doc_id: string;
    edition_id: string;
    section_id: string | null;
    mark: MarkMove;
    open_section: string | null;
  }): Promise<ReadingPosition> {
    return fetchJson("/api/v1/events/progress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  answerName(payload: {
    doc_ids: string[];
    node_id: string;
    answer: NameAnswer;
  }): Promise<unknown> {
    return fetchJson("/api/v1/events/name-match", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  checkQuote(quotation: Quotation, answer: QuoteAnswer): Promise<unknown> {
    return fetchJson("/api/v1/events/quote-check", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ quotation, answer }),
    });
  },

  addHighlight(payload: {
    doc_id: string;
    edition_id: string;
    block_id: string;
    start_byte: number;
    end_byte: number;
    note?: string;
    tags: string[];
  }): Promise<{ ok: boolean; id: string }> {
    return fetchJson("/api/v1/events/highlight", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  getWork(workId: string): Promise<AboutWork> {
    return fetchJson(`/api/v1/works/${encodeURIComponent(workId)}`);
  },

  /** Finds the Wikidata items each work may be, the likeliest first. Blank `search` goes by its
   * link or title. */
  lookUp(works: { work_id: string; search: string }[]): Promise<WikidataItem[][]> {
    return fetchJson("/api/v1/wikidata", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(works),
    });
  },

  /** Corrects a work, or the version given, or who wrote a section of it. */
  setDetails(payload: {
    doc_id: string;
    edition_id: string | null;
    section_id: string | null;
    /** The Wikidata item the values are from, as `wd:Q8275`. */
    from: string | null;
    changes: DetailChanges;
    /** What Wikidata says otherwise, when the work was just looked up. */
    differs: Differences | null;
  }): Promise<unknown> {
    return fetchJson("/api/v1/events/details", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  /** Removes a version, or the whole work, and gives what `putBack` needs. */
  removeBook(work_id: string, edition_id: string | null): Promise<{ removed: string }> {
    return fetchJson("/api/v1/books/remove", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ work_id, edition_id }),
    });
  },

  /** What was removed, the latest first. */
  getRemoved(): Promise<RemovedBook[]> {
    return fetchJson("/api/v1/books/removed");
  },

  putBack(removed: string): Promise<unknown> {
    return fetchJson("/api/v1/books/put-back", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ removed }),
    });
  },

  /** Reads an EPUB without adding it, and compares it with the version it is to replace, if any. */
  checkBook(file: File, replaces: VersionId | null): Promise<BookCheck> {
    const params = new URLSearchParams(
      replaces ? { replaces: `${replaces.work_id}/${replaces.edition_id}` } : {},
    );
    return fetchJson(`/api/v1/books/check?${params.toString()}`, { method: "POST", body: file });
  },

  /** Gives a version the text of another file. */
  replaceText(
    file: File,
    book: VersionId & { leave_out: string[]; accept_lost: boolean },
  ): Promise<ReplacedText> {
    const params = new URLSearchParams({ book: JSON.stringify(book) });
    return fetchJson(`/api/v1/books/replace?${params.toString()}`, { method: "POST", body: file });
  },

  addBook(file: File, book: BookToAdd): Promise<AddedBook> {
    const params = new URLSearchParams({ book: JSON.stringify(book) });
    return fetchJson(`/api/v1/books?${params.toString()}`, { method: "POST", body: file });
  },

  getNotes(): Promise<NoteView[]> {
    return fetchJson("/api/v1/notes");
  },

  /** Changes a note, and gives all of them as they are then. */
  editNote(id: string, change: NoteChange): Promise<NoteView[]> {
    return fetchJson("/api/v1/events/edit-note", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ id, change }),
    });
  },

  addCrystallize(payload: {
    doc_id: string;
    edition_id: string;
    block_id: string;
    start_byte: number;
    end_byte: number;
    question: string;
    answer: string;
    model?: string;
    target_node?: string;
  }): Promise<{ ok: boolean; id: string }> {
    return fetchJson("/api/v1/events/crystallize", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },
};
