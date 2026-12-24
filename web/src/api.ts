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
};
export type Auth = {
  configured: boolean;
  authenticated: boolean;
  setup_allowed: boolean;
};
export type Volume = { acoustic: number; generated: number };
export type Player = {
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

async function post<T>(path: string, data: object): Promise<T> {
  const response = await fetch(path, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-disklavier-control": "1",
    },
    body: JSON.stringify(data),
  });
  if (response.status === 204) return undefined as T;
  const body = await response.json().catch(() => null);
  if (!response.ok || !body)
    throw new ApiError(
      response.status,
      body?.error ?? "The player did not accept that request.",
    );
  return body;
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

export function duration(seconds: number) {
  const t = Math.max(0, Math.floor(seconds));
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
}
