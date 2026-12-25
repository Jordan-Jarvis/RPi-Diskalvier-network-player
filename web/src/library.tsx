import { useEffect, useRef, useState } from "react";
import type { DragEvent, FormEvent } from "react";
import {
  Check,
  CircleAlert,
  FileMusic,
  LoaderCircle,
  Trash2,
} from "lucide-react";
import {
  ApiError,
  createCollection,
  deleteCollection,
  maxUploadBytes,
  moveTrack,
  renameCollection,
  uploadMidi,
} from "./api";
import type { Collection, Track } from "./api";

const NEW = "__new__";

function errorText(error: unknown) {
  return error instanceof Error ? error.message : "Something went wrong.";
}

/** Focus a field once the panel is open (the dialog opens after the first render). */
function useFocus<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  useEffect(() => {
    const frame = requestAnimationFrame(() => ref.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, []);
  return ref;
}

type Item = {
  id: number;
  file: File;
  state: "waiting" | "uploading" | "added" | "duplicate" | "failed";
  message?: string;
};
let nextItem = 1;

function problemWith(file: File): string | null {
  if (!/\.midi?$/i.test(file.name))
    return "Only .mid and .midi files can be added.";
  if (file.size === 0) return "That file is empty.";
  if (file.size > maxUploadBytes) return "That file is larger than 8 MB.";
  return null;
}

const stateLabel: Record<Item["state"], string> = {
  waiting: "Waiting",
  uploading: "Adding…",
  added: "Added",
  duplicate: "Already in the library",
  failed: "Not added",
};

export function UploadPanel({
  folders,
  initial,
  onChanged,
  onOpen,
  onSignedOut,
}: {
  folders: Collection[];
  initial?: string;
  onChanged: () => void;
  onOpen: (id: string) => void;
  onSignedOut: () => void;
}) {
  // Opened from the library page, nothing is chosen yet: no song should land somewhere by accident.
  const [target, setTarget] = useState(
    initial && folders.some((f) => f.id === initial) ? initial : "",
  );
  const [made, setMade] = useState<Collection[]>([]);
  const [newName, setNewName] = useState("");
  const [items, setItems] = useState<Item[]>([]);
  const [running, setRunning] = useState(false);
  const [problem, setProblem] = useState("");
  const [dragging, setDragging] = useState(false);
  const [finished, setFinished] = useState<string | null>(null);
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);

  const options = [
    ...folders,
    ...made.filter((m) => !folders.some((f) => f.id === m.id)),
  ];
  const waiting = items.filter((i) => i.state === "waiting");
  const nameMissing = !target || (target === NEW && !newName.trim());
  const patch = (id: number, change: Partial<Item>) =>
    setItems((current) =>
      current.map((item) => (item.id === id ? { ...item, ...change } : item)),
    );

  function add(list: FileList | File[]) {
    const key = (f: File) => `${f.name}:${f.size}:${f.lastModified}`;
    const known = new Set(items.map((i) => key(i.file)));
    const added: Item[] = [];
    for (const file of Array.from(list)) {
      if (known.has(key(file))) continue;
      known.add(key(file));
      const bad = problemWith(file);
      added.push({
        id: nextItem++,
        file,
        state: bad ? "failed" : "waiting",
        message: bad ?? undefined,
      });
    }
    if (added.length) {
      setItems((current) => [...current, ...added]);
      setFinished(null);
      setProblem("");
    }
  }

  async function start() {
    if (running || !waiting.length || nameMissing) return;
    setRunning(true);
    setProblem("");
    const abort = new AbortController();
    controller.current = abort;
    let destination = target;
    if (destination === NEW) {
      try {
        const created = await createCollection(newName);
        destination = created.id;
        setMade((current) => [...current, created]);
        setTarget(created.id);
        setNewName("");
        onChanged();
      } catch (error) {
        if (error instanceof ApiError && error.status === 401) onSignedOut();
        setProblem(errorText(error));
        setRunning(false);
        return;
      }
    }
    for (const item of waiting) {
      if (abort.signal.aborted) return;
      patch(item.id, { state: "uploading" });
      try {
        const result = await uploadMidi(destination, item.file, abort.signal);
        patch(item.id, {
          state: result.status === "duplicate" ? "duplicate" : "added",
        });
      } catch (error) {
        if (abort.signal.aborted) return;
        if (error instanceof ApiError && error.status === 401) {
          patch(item.id, { state: "waiting" });
          onSignedOut();
          break;
        }
        patch(item.id, { state: "failed", message: errorText(error) });
      }
    }
    setRunning(false);
    setFinished(destination);
    onChanged();
  }

  const count = (state: Item["state"]) =>
    items.filter((i) => i.state === state).length;
  const summary = [
    count("added") && `${count("added")} added`,
    count("duplicate") && `${count("duplicate")} already in the library`,
    count("failed") && `${count("failed")} not added`,
  ]
    .filter(Boolean)
    .join(" · ");

  function drop(event: DragEvent<HTMLLabelElement>) {
    event.preventDefault();
    setDragging(false);
    if (!running) add(event.dataTransfer.files);
  }

  return (
    <div className="panel-form">
      <p className="muted">
        Add songs from this device. They are saved on the player and appear in
        the library right away.
      </p>
      <label className="field">
        Add to
        <select
          value={target}
          disabled={running}
          onChange={(e) => setTarget(e.target.value)}
        >
          <option value="" disabled>
            Choose a collection…
          </option>
          {options.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name} ({c.track_count})
            </option>
          ))}
          <option value={NEW}>New collection…</option>
        </select>
      </label>
      {target === NEW && (
        <label className="field">
          New collection name
          <input
            type="text"
            value={newName}
            maxLength={60}
            disabled={running}
            placeholder="For example, Dinner party"
            onChange={(e) => setNewName(e.target.value)}
          />
        </label>
      )}
      <label
        className={`file-pick${dragging ? " dragging" : ""}`}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={drop}
      >
        <FileMusic size={24} />
        <span>
          Choose MIDI files <small>or drop them here</small>
        </span>
        <input
          type="file"
          multiple
          accept=".mid,.midi,audio/midi,audio/x-midi,audio/mid"
          disabled={running}
          onChange={(e) => {
            if (e.currentTarget.files) add(e.currentTarget.files);
            e.currentTarget.value = "";
          }}
        />
      </label>
      {items.length > 0 && (
        <ul className="upload-list" aria-label="Selected files">
          {items.map((item) => (
            <li key={item.id}>
              <span className="name">{item.file.name}</span>
              <span
                className={`upload-state ${
                  item.state === "added" || item.state === "duplicate"
                    ? "ok"
                    : item.state === "failed"
                      ? "bad"
                      : ""
                }`}
                title={item.message}
              >
                {item.state === "uploading" && (
                  <LoaderCircle className="spin" size={15} />
                )}
                {(item.state === "added" || item.state === "duplicate") && (
                  <Check size={15} />
                )}
                {item.state === "failed" && <CircleAlert size={15} />}
                {stateLabel[item.state]}
              </span>
              {item.message && <small className="why">{item.message}</small>}
            </li>
          ))}
        </ul>
      )}
      <div className="panel-actions">
        <button
          className="primary"
          disabled={running || !waiting.length || nameMissing}
          onClick={() => void start()}
        >
          {running
            ? "Adding…"
            : waiting.length
              ? `Add ${waiting.length} ${waiting.length === 1 ? "file" : "files"}`
              : "Add files"}
        </button>
        {finished && !running && (
          <button className="secondary" onClick={() => onOpen(finished)}>
            View collection
          </button>
        )}
        {items.length > 0 && !running && (
          <button
            className="text-button"
            onClick={() => {
              setItems([]);
              setFinished(null);
            }}
          >
            Clear list
          </button>
        )}
      </div>
      {problem && (
        <p className="form-error" role="alert">
          {problem}
        </p>
      )}
      {summary && (
        <p className="upload-summary" role="status">
          {summary}
        </p>
      )}
    </div>
  );
}

export function CollectionPanel({
  collection,
  onSaved,
  onDeleted,
  onSignedOut,
}: {
  /** Present when renaming; absent when creating. */
  collection?: Collection;
  onSaved: (saved: Collection, created: boolean) => void;
  onDeleted: () => void;
  onSignedOut: () => void;
}) {
  const renaming = !!collection;
  const [name, setName] = useState(collection?.name ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [confirm, setConfirm] = useState(false);
  const field = useFocus<HTMLInputElement>();

  function failed(error: unknown) {
    if (error instanceof ApiError && error.status === 401) onSignedOut();
    setProblem(errorText(error));
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy || !name.trim()) return;
    setBusy(true);
    setProblem("");
    try {
      const saved = collection
        ? await renameCollection(collection.id, name)
        : await createCollection(name);
      onSaved(saved, !collection);
    } catch (error) {
      failed(error);
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    if (!collection || busy) return;
    setBusy(true);
    setProblem("");
    try {
      await deleteCollection(collection.id);
      onDeleted();
    } catch (error) {
      failed(error);
      setConfirm(false);
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="panel-form" onSubmit={submit}>
      <p className="muted">
        {renaming
          ? "Renaming also renames the folder on the player. The songs stay in it."
          : "A collection is a folder on the player. Create it, then add songs from this device."}
      </p>
      <label className="field">
        Collection name
        <input
          ref={field}
          type="text"
          value={name}
          maxLength={60}
          autoComplete="off"
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <div className="panel-actions">
        <button className="primary" disabled={busy || !name.trim()}>
          {renaming ? "Save name" : "Create collection"}
        </button>
      </div>
      {problem && (
        <p className="form-error" role="alert">
          {problem}
        </p>
      )}
      {collection && collection.track_count === 0 && (
        <div className="danger-zone">
          <h3>Delete this collection</h3>
          <p className="muted">
            It has no songs. Deleting removes the empty folder from the player.
          </p>
          {confirm ? (
            <div className="panel-actions">
              <button
                type="button"
                className="primary danger"
                disabled={busy}
                onClick={() => void remove()}
              >
                Yes, delete {collection.name}
              </button>
              <button
                type="button"
                className="text-button"
                onClick={() => setConfirm(false)}
              >
                Keep it
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="secondary danger"
              onClick={() => setConfirm(true)}
            >
              <Trash2 size={16} /> Delete collection
            </button>
          )}
        </div>
      )}
    </form>
  );
}

export function MovePanel({
  track,
  folders,
  onMoved,
  onSignedOut,
}: {
  track: Track;
  folders: Collection[];
  onMoved: (track: Track, to: Collection) => void;
  onSignedOut: () => void;
}) {
  const choices = folders.filter((c) => c.id !== track.collection_id);
  const [target, setTarget] = useState(choices[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const field = useFocus<HTMLSelectElement>();

  async function submit(event: FormEvent) {
    event.preventDefault();
    const to = choices.find((c) => c.id === target);
    if (busy || !to) return;
    setBusy(true);
    setProblem("");
    try {
      onMoved(await moveTrack(track.id, to.id), to);
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) onSignedOut();
      setProblem(errorText(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="panel-form" onSubmit={submit}>
      <p>
        <strong>{track.title}</strong>
        <br />
        <span className="muted">Now in {track.collection}</span>
      </p>
      {choices.length ? (
        <>
          <label className="field">
            Move to
            <select
              ref={field}
              value={target}
              onChange={(e) => setTarget(e.target.value)}
            >
              {choices.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name} ({c.track_count})
                </option>
              ))}
            </select>
          </label>
          <div className="panel-actions">
            <button className="primary" disabled={busy || !target}>
              Move song
            </button>
          </div>
        </>
      ) : (
        <p className="muted">Create another collection first.</p>
      )}
      {problem && (
        <p className="form-error" role="alert">
          {problem}
        </p>
      )}
    </form>
  );
}
