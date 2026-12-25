export type Track = {
  id: string;
  title: string;
  collection_id: string;
  collection: string;
  duration: number;
  bpm: number;
  rating: number | null;
  play_count: number | null;
};
export type Collection = {
  id: string;
  name: string;
  kind: "folder" | "playlist";
  track_count: number;
};
export type Library = {
  source: "files" | "postgres";
  track_count: number;
  file_count: number;
  collection_count: number;
  issue_count: number;
  /** Songs and collections can be added and changed from this site. */
  editable: boolean;
};
export type Auth = {
  configured: boolean;
  authenticated: boolean;
  setup_allowed: boolean;
};
export type Volume = { acoustic: number; generated: number };
export type Player = {
  library_version: number;
  volume: Volume;
  status: "idle" | "playing" | "paused";
  position: number;
  duration: number;
  track: Track | null;
  queue: { id: number; track: Track }[];
  queue_total: number;
  recent: Track[];
  output: {
    mode: "simulation" | "midi";
    label: string;
    available: boolean;
    error: string | null;
  };
};
export type Page = { tracks: Track[]; total: number };
export type Command =
  | { action: "play" | "enqueue"; track_id: string }
  | { action: "remove"; entry_id: number }
  | { action: "play_all"; collection?: string; q?: string; shuffle?: boolean }
  | ({ action: "set_volume" } & Partial<Volume>)
  | { action: "pause" | "resume" | "stop" | "next" | "clear" };

export async function read<T>(url: string, signal?: AbortSignal): Promise<T> {
  const result = await fetch(url, { signal, cache: "no-store" });
  if (!result.ok)
    throw new Error("Could not load from the player. Please try again.");
  return result.json();
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

async function request<T>(
  method: string,
  path: string,
  init: {
    json?: object;
    body?: BodyInit;
    headers?: Record<string, string>;
    signal?: AbortSignal;
  } = {},
): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, {
      method,
      headers: {
        "x-disklavier-control": "1",
        ...(init.json ? { "content-type": "application/json" } : {}),
        ...init.headers,
      },
      body: init.json ? JSON.stringify(init.json) : init.body,
      signal: init.signal,
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError")
      throw error;
    throw new ApiError(
      0,
      "Cannot reach the player. Check the connection and try again.",
    );
  }
  if (response.status === 204) return undefined as T;
  const body = await response.json().catch(() => null);
  if (!response.ok || !body)
    throw new ApiError(
      response.status,
      body?.error ??
        (response.status === 413
          ? "That file is too large."
          : "The player did not accept that request."),
    );
  return body;
}

function post<T>(path: string, data: object): Promise<T> {
  return request<T>("POST", path, { json: data });
}

export function control(command: Command) {
  return post<Player>("/api/player", command);
}
export function authRequest(
  action: "setup" | "login" | "logout" | "password",
  data: object,
) {
  return post(`/api/auth/${action}`, data);
}

export type Upload = { status: "added" | "duplicate"; track: Track };

export function createCollection(name: string) {
  return request<Collection>("POST", "/api/library/collections", {
    json: { name },
  });
}
export function renameCollection(id: string, name: string) {
  return request<Collection>(
    "POST",
    `/api/library/collections/${encodeURIComponent(id)}/rename`,
    { json: { name } },
  );
}
export function deleteCollection(id: string) {
  return request<void>(
    "DELETE",
    `/api/library/collections/${encodeURIComponent(id)}`,
  );
}
export function moveTrack(trackId: string, collectionId: string) {
  return request<Track>(
    "POST",
    `/api/library/tracks/${encodeURIComponent(trackId)}/move`,
    { json: { collection: collectionId } },
  );
}
export function uploadMidi(
  collectionId: string,
  file: File,
  signal?: AbortSignal,
) {
  const query = new URLSearchParams({ collection: collectionId, name: file.name });
  return request<Upload>("POST", `/api/library/upload?${query}`, {
    body: file,
    headers: { "content-type": "application/octet-stream" },
    signal,
  });
}

export const maxUploadBytes = 8 * 1024 * 1024;

export function duration(seconds: number) {
  const t = Math.max(0, Math.floor(seconds));
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
}
