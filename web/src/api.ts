import type {
  DocView,
  HorizonParam,
  LibraryOverview,
  MarkMove,
  MnemeCardKind,
  NameAnswer,
  PassageView,
  RailView,
  ReadingPosition,
  ResolvedCard,
  SearchResults,
  WorkLinks,
} from "./types";

async function fetchJson<T>(url: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(url, init);
  const data = await resp.json().catch(() => ({}));
  if (!resp.ok) {
    const msg =
      typeof data === "object" && data !== null && "error" in data
        ? String((data as { error: unknown }).error)
        : `HTTP ${resp.status}`;
    throw new Error(msg);
  }
  return data as T;
}

function appendHorizon(params: URLSearchParams, docId: string | null, horizon: HorizonParam): void {
  if (horizon.mode === "reading" && docId) {
    params.set("doc", docId);
    params.set("horizon_ord", String(horizon.ord));
  } else if (horizon.mode === "historical_era") {
    params.set("horizon_era", horizon.era);
  }
}

export const api = {
  getLibrary(): Promise<LibraryOverview> {
    return fetchJson("/api/v1/library");
  },

  /** Searches the book's whole text, so it is asked for one book at a time. */
  getLinks(workId: string): Promise<WorkLinks> {
    return fetchJson(`/api/v1/links?${new URLSearchParams({ doc_id: workId }).toString()}`);
  },

  getDoc(workId: string, section?: string): Promise<DocView> {
    const qs = section ? `?section=${encodeURIComponent(section)}` : "";
    return fetchJson(`/api/v1/docs/${encodeURIComponent(workId)}${qs}`);
  },

  getCodex(docId: string, horizon: HorizonParam): Promise<ResolvedCard[]> {
    const params = new URLSearchParams({ doc: docId });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/codex?${params.toString()}`);
  },

  searchWork(docId: string, query: string, horizon: HorizonParam): Promise<SearchResults> {
    const params = new URLSearchParams({ doc: docId, q: query, limit: "30" });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/search?${params.toString()}`);
  },

  getHover(
    docId: string,
    blockId: string,
    offsetByte: number,
    horizon: HorizonParam,
  ): Promise<ResolvedCard[]> {
    const params = new URLSearchParams({
      doc: docId,
      block: blockId,
      offset: String(offsetByte),
    });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/hover?${params.toString()}`);
  },

  getNode(nodeId: string, docId: string | null, horizon: HorizonParam): Promise<ResolvedCard> {
    const params = new URLSearchParams();
    appendHorizon(params, docId, horizon);
    const qs = params.toString();
    return fetchJson(`/api/v1/nodes/${encodeURIComponent(nodeId)}${qs ? `?${qs}` : ""}`);
  },

  getRail(
    docId: string,
    startOrd: number,
    endOrd: number,
    horizon: HorizonParam,
  ): Promise<RailView> {
    const params = new URLSearchParams({
      doc: docId,
      start: String(startOrd),
      end: String(endOrd),
    });
    appendHorizon(params, docId, horizon);
    return fetchJson(`/api/v1/rail?${params.toString()}`);
  },

  getPassage(workId: string, locator: string, window = 1): Promise<PassageView> {
    const params = new URLSearchParams({
      work: workId,
      locator,
      window: String(window),
    });
    return fetchJson(`/api/v1/passage?${params.toString()}`);
  },

  reload(): Promise<LibraryOverview> {
    return fetchJson("/api/v1/reload", { method: "POST" });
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
    doc_id: string;
    node_id: string;
    answer: NameAnswer;
  }): Promise<WorkLinks> {
    return fetchJson("/api/v1/events/name-match", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  },

  addHighlight(payload: {
    doc_id: string;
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

  addCrystallize(payload: {
    doc_id: string;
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
