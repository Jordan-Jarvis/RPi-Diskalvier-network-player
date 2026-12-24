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
  requires_key: boolean;
};
export type Player = {
  status: "idle" | "playing" | "paused";
  position: number;
  duration: number;
  track: Track | null;
  queue: { id: number; track: Track }[];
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
  | { action: "pause" | "resume" | "stop" | "next" | "clear" };

export async function read<T>(url: string, signal?: AbortSignal): Promise<T> {
  const result = await fetch(url, { signal, cache: "no-store" });
  if (!result.ok)
    throw new Error("Could not load from the player. Please try again.");
  return result.json();
}

export async function control(command: Command, key: string): Promise<Player> {
  const response = await fetch("/api/player", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-disklavier-control": "1",
      ...(key ? { "x-disklavier-key": key } : {}),
    },
    body: JSON.stringify(command),
  });
  const body = await response.json();
  if (!response.ok)
    throw new Error(body.error ?? "The player did not accept that command.");
  return body;
}

export function duration(seconds: number) {
  const t = Math.max(0, Math.floor(seconds));
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
}
