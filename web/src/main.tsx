import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowLeft,
  ArrowRight,
  ChevronRight,
  FolderInput,
  FolderPlus,
  House,
  LibraryBig,
  ListMusic,
  ListPlus,
  Music2,
  Pause,
  Pencil,
  Play,
  Radio,
  Search,
  Settings2,
  Shuffle,
  SkipForward,
  Square,
  Upload,
  Volume2,
  X,
} from "lucide-react";
import "@fontsource-variable/dm-sans";
import "@fontsource-variable/playfair-display";
import { Emblem, HeroArt, Sleeve } from "./art";
import { ApiError, control, duration, read } from "./api";
import type {
  Auth,
  Collection,
  Command,
  Library,
  Page,
  Player,
  Track,
  Volume,
} from "./api";
import { CollectionPanel, MovePanel, UploadPanel } from "./library";
import {
  More,
  PasswordSettings,
  SettingRow,
  SettingsGroup,
  SkippedFiles,
  VolumeSlider,
  passwordField,
} from "./settings";
import { Menu } from "./ui";
import "./style.css";

type PlayScope = {
  collection?: Collection;
  q?: string;
  count: number;
  name: string;
  playLabel: string;
  shuffleLabel: string;
};
type View = "home" | "search" | "library" | "settings";
type Panel = "now" | "queue" | "upload" | "new" | "rename" | "move";
const nav = [
  { id: "home", label: "Home", Icon: House },
  { id: "search", label: "Search", Icon: Search },
  { id: "library", label: "Library", Icon: LibraryBig },
  { id: "settings", label: "Settings", Icon: Settings2 },
] as const;
const accentNames = ["Chopin", "Bach", "Disklavier Jazz I", "Classical I"];
const descriptions = [
  "Romantic piano works",
  "Baroque keyboard works",
  "Jazz performances",
  "Classical piano favorites",
];
const number = new Intl.NumberFormat();
const trackCount = (n: number) =>
  `${number.format(n)} ${n === 1 ? "track" : "tracks"}`;
const pageSize = 50;

function App() {
  const [view, setView] = useState<View>("home");
  const [collection, setCollection] = useState<Collection | null>(null);
  const [panel, setPanel] = useState<Panel | null>(null);
  const [moving, setMoving] = useState<Track | null>(null);
  const [uploadTo, setUploadTo] = useState<string | undefined>();
  const [collections, setCollections] = useState<Collection[]>([]);
  const [library, setLibrary] = useState<Library | null>(null);
  const [player, setPlayer] = useState<Player | null>(null);
  const [link, setLink] = useState<"connecting" | "live" | "offline">(
    "connecting",
  );
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [result, setResult] = useState<Page | null>(null);
  const [nocturnes, setNocturnes] = useState<Track[]>([]);
  const [loadError, setLoadError] = useState("");
  const [trackError, setTrackError] = useState("");
  const [retry, setRetry] = useState(0);
  const [notice, setNotice] = useState<{ text: string; error: boolean } | null>(
    null,
  );
  const [busy, setBusy] = useState(false);
  const [auth, setAuth] = useState<Auth | null>(null);
  useEffect(() => {
    // Never reuse a credential from the legacy client.
    try {
      sessionStorage.removeItem("disklavier-key");
    } catch {
      /* storage disabled */
    }
  }, []);
  useEffect(() => {
    const abort = new AbortController();
    read<Auth>("/api/auth/status", abort.signal)
      .then(setAuth)
      .catch(() => {});
    return () => abort.abort();
  }, [retry, view, link]);
  const modal = useRef<HTMLDialogElement>(null);
  const commandLock = useRef(false);
  const mainRef = useRef<HTMLElement>(null);

  useEffect(() => {
    const abort = new AbortController();
    Promise.all([
      read<Library>("/api/library", abort.signal),
      read<Collection[]>("/api/collections", abort.signal),
    ])
      .then(([lib, items]) => {
        setLibrary(lib);
        setCollections(items);
        setLoadError("");
      })
      .catch((error) => {
        if (!abort.signal.aborted) setLoadError(error.message);
      });
    return () => abort.abort();
  }, [retry]);

  useEffect(() => {
    const events = new EventSource("/api/player/events");
    // The first event on each connection is a fresh server snapshot.
    events.onmessage = (event) => {
      setPlayer(JSON.parse(event.data) as Player);
      setLink("live");
    };
    events.onerror = () => setLink("offline");
    return () => events.close();
  }, []);

  const featured =
    collections.find((c) => c.name === "Chopin" && c.kind === "folder") ??
    collections.find((c) => c.track_count > 0);
  useEffect(() => {
    if (!featured) return;
    const abort = new AbortController();
    const params = new URLSearchParams({
      collection: featured.id,
      limit: "60",
      q: featured.name === "Chopin" ? "nocturne" : "",
    });
    read<Page>(`/api/tracks?${params}`, abort.signal)
      .then((value) => setNocturnes(value.tracks))
      .catch(() => {});
    return () => abort.abort();
  }, [featured]);

  useEffect(() => {
    if (view !== "search" && !(view === "library" && collection)) return;
    const abort = new AbortController();
    const params = new URLSearchParams({
      limit: String(pageSize),
      offset: String(page * pageSize),
    });
    if (view === "search") params.set("q", query.trim());
    if (view === "library" && collection)
      params.set("collection", collection.id);
    const timeout = window.setTimeout(
      () => {
        read<Page>(`/api/tracks?${params}`, abort.signal)
          .then((value) => {
            // "Show more" keeps the earlier pages and adds this one after them.
            setResult((prev) =>
              page > 0 && prev
                ? {
                    total: value.total,
                    tracks: [
                      ...prev.tracks.slice(0, page * pageSize),
                      ...value.tracks,
                    ],
                  }
                : value,
            );
            setTrackError("");
          })
          .catch((error) => {
            if (!abort.signal.aborted) setTrackError(error.message);
          });
      },
      view === "search" ? 150 : 0,
    );
    return () => {
      window.clearTimeout(timeout);
      abort.abort();
    };
  }, [view, collection, query, page, retry]);

  useEffect(() => {
    const el = modal.current;
    if (panel && el && !el.open) el.showModal();
    else if (!panel && el?.open) el.close();
  }, [panel]);
  // Another device changed the library: reload what is on screen shortly after the last change.
  const libraryVersion = player?.library_version;
  const seenVersion = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (libraryVersion === undefined) return;
    const before = seenVersion.current;
    seenVersion.current = libraryVersion;
    if (before === undefined || before === libraryVersion) return;
    const timer = window.setTimeout(() => setRetry((n) => n + 1), 500);
    return () => window.clearTimeout(timer);
  }, [libraryVersion]);
  // After a reload, show the current name and count of the open collection.
  useEffect(() => {
    if (!collection || !collections.length) return;
    const current = collections.find((c) => c.id === collection.id);
    if (!current) {
      setCollection(null);
      setResult(null);
      setNotice({ text: "That collection was removed.", error: true });
    } else if (
      current.name !== collection.name ||
      current.track_count !== collection.track_count
    )
      setCollection(current);
  }, [collections]);
  useEffect(() => {
    if (!notice) return;
    const timeout = window.setTimeout(
      () => setNotice(null),
      notice.error ? 7500 : 3000,
    );
    return () => window.clearTimeout(timeout);
  }, [notice]);

  function navigate(next: View) {
    if (next !== view || collection || page !== 0) setResult(null);
    setView(next);
    setCollection(null);
    setTrackError("");
    setPage(0);
    setPanel(null);
    window.scrollTo(0, 0);
    if (next !== view && next !== "search")
      requestAnimationFrame(() =>
        mainRef.current?.focus({ preventScroll: true }),
      );
  }
  function openCollection(next: Collection) {
    setCollection(next);
    setView("library");
    setPage(0);
    setResult(null);
    setTrackError("");
    window.scrollTo(0, 0);
    requestAnimationFrame(() =>
      mainRef.current?.focus({ preventScroll: true }),
    );
  }
  async function send(cmd: Command, message?: string) {
    if (commandLock.current) return;
    if (link !== "live") {
      setNotice({
        text: "The player is reconnecting. Try again once it is online.",
        error: true,
      });
      return;
    }
    if (!auth?.authenticated) {
      navigate("settings");
      setNotice({ text: "Sign in to use the player controls.", error: true });
      return false;
    }
    commandLock.current = true;
    setBusy(true);
    try {
      await control(cmd);
      if (message) setNotice({ text: message, error: false });
      return true;
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        setAuth((prev) => prev && { ...prev, authenticated: false });
        navigate("settings");
      }
      setNotice({
        text:
          error instanceof Error ? error.message : "Cannot reach the player.",
        error: true,
      });
      return false;
    } finally {
      commandLock.current = false;
      setBusy(false);
    }
  }
  const active = player?.track ?? null;
  const status = player?.status ?? "idle";
  const playing = status === "playing";
  const queued = player?.queue ?? [];
  // The player sends only the next tracks plus the real total.
  const queueCount = player?.queue_total ?? queued.length;
  const outputBlocked = player?.output.available === false;
  const cannotSend = busy || link !== "live";
  const preview = player?.output.mode !== "midi";
  const editable = !!library?.editable;
  const folders = collections.filter((c) => c.kind === "folder");
  const preferred = accentNames
    .map((name) =>
      collections.find((c) => c.name === name && c.kind === "folder"),
    )
    .filter((item): item is Collection => !!item);
  const featuredCards = [
    ...preferred,
    ...collections.filter((c) => !preferred.includes(c)),
  ].slice(0, 4);
  const picks = nocturnes.length
    ? [...nocturnes]
        .sort(
          (a, b) =>
            Number(/e[- ]flat.*op-0?9/i.test(b.title)) -
            Number(/e[- ]flat.*op-0?9/i.test(a.title)),
        )
        .slice(0, 5)
    : [];

  function toggle() {
    if (playing) void send({ action: "pause" });
    else if (active || queueCount) void send({ action: "resume" });
    else if (picks[0]) void send({ action: "play", track_id: picks[0].id });
    else navigate("library");
  }
  function add(t: Track) {
    void send({ action: "enqueue", track_id: t.id }, "Added to Up Next");
  }
  function signInToEdit() {
    focusSignIn();
    setNotice({ text: "Sign in to change the library.", error: true });
  }
  function focusSignIn() {
    navigate("settings");
    // The form renders with the settings page; focus it once it is there.
    window.setTimeout(() => {
      const field = document.getElementById(passwordField);
      field?.scrollIntoView({ block: "center" });
      field?.focus({ preventScroll: true });
    }, 60);
  }
  function openPanel(next: "upload" | "new" | "rename" | "move") {
    if (!auth?.authenticated) return signInToEdit();
    setPanel(next);
  }
  function signedOut() {
    setAuth((prev) => prev && { ...prev, authenticated: false });
    signInToEdit();
  }
  const playDisabled = cannotSend || outputBlocked;
  function scopeOf(item: Collection): PlayScope {
    return {
      collection: item,
      count: item.track_count,
      name: item.name,
      playLabel: `Play all ${item.name}`,
      shuffleLabel: `Shuffle ${item.name}`,
    };
  }
  function playAll(scope: PlayScope, shuffle: boolean) {
    void send(
      {
        action: "play_all",
        ...(scope.collection ? { collection: scope.collection.id } : {}),
        ...(scope.q ? { q: scope.q } : {}),
        shuffle,
      },
      `${shuffle ? "Shuffling" : "Playing"} ${scope.name} · ${number.format(scope.count)} ${scope.count === 1 ? "track" : "tracks"}`,
    );
  }
  function playAllButtons(scope: PlayScope) {
    return (
      <div className="play-all-actions">
        <button
          className="primary"
          aria-label={scope.playLabel}
          disabled={playDisabled || !scope.count}
          onClick={() => playAll(scope, false)}
        >
          <Play size={16} fill="currentColor" /> Play all
        </button>
        <button
          className="secondary"
          aria-label={scope.shuffleLabel}
          disabled={playDisabled || !scope.count}
          onClick={() => playAll(scope, true)}
        >
          <Shuffle size={16} /> Shuffle
        </button>
      </div>
    );
  }
  function tracks(items: Track[], showCollection = true) {
    return (
      <ul className="tracks">
        {items.map((track, i) => (
          <li
            className={`track-row${active?.id === track.id && status !== "idle" ? " is-active" : ""}${editable ? " has-menu" : ""}`}
            key={track.id}
          >
            <button
              className="row-play icon"
              aria-label={`Play ${track.title}`}
              title="Play now"
              disabled={cannotSend || outputBlocked}
              onClick={() => void send({ action: "play", track_id: track.id })}
            >
              {active?.id === track.id && playing ? (
                <Radio size={18} />
              ) : (
                <>
                  <span>{String(i + 1).padStart(2, "0")}</span>
                  <Play
                    className="row-play-icon"
                    size={16}
                    fill="currentColor"
                  />
                </>
              )}
            </button>
            <div className="track-title">
              <strong>{track.title}</strong>
              {showCollection && <small>{track.collection}</small>}
            </div>
            <span className="track-time">{duration(track.duration)}</span>
            <button
              className="icon queue-add"
              aria-label={`Add ${track.title} to queue`}
              title="Add to Up Next"
              disabled={cannotSend}
              onClick={() => add(track)}
            >
              <ListPlus size={19} />
            </button>
            {editable && (
              <Menu
                label={`More actions for ${track.title}`}
                items={[
                  {
                    label: "Move to another collection",
                    icon: <FolderInput size={17} />,
                    onSelect: () => {
                      setMoving(track);
                      openPanel("move");
                    },
                  },
                ]}
              />
            )}
          </li>
        ))}
      </ul>
    );
  }
  function cards(items: Collection[]) {
    return (
      <div className="card-grid">
        {items.map((item) => {
          const scope = scopeOf(item);
          return (
            <div className="card-wrap" key={item.id}>
              <button className="card" onClick={() => openCollection(item)}>
                <Sleeve name={item.name} />
                <span className="card-label">
                  <span>
                    <strong>{item.name}</strong>
                    <small>
                      {item.kind === "playlist"
                        ? "Saved playlist"
                        : (descriptions[accentNames.indexOf(item.name)] ??
                          "MIDI collection")}{" "}
                      · {trackCount(item.track_count)}
                    </small>
                  </span>
                  <ChevronRight size={17} />
                </span>
              </button>
              <div className="card-actions">
                <button
                  className="card-action"
                  aria-label={scope.shuffleLabel}
                  title="Shuffle"
                  disabled={playDisabled || !item.track_count}
                  onClick={() => playAll(scope, true)}
                >
                  <Shuffle size={18} />
                </button>
                <button
                  className="card-action card-play"
                  aria-label={scope.playLabel}
                  title="Play all"
                  disabled={playDisabled || !item.track_count}
                  onClick={() => playAll(scope, false)}
                >
                  <Play size={18} fill="currentColor" />
                </button>
              </div>
            </div>
          );
        })}
      </div>
    );
  }
  function progress() {
    return (
      <div className="progress">
        <time>{duration(player?.position ?? 0)}</time>
        <progress
          aria-label="Playback progress"
          value={player?.position ?? 0}
          max={player?.duration || 1}
        />
        <time>{duration(player?.duration ?? 0)}</time>
      </div>
    );
  }
  function transport() {
    return (
      <div className="transport">
        <button
          className="icon stop"
          aria-label="Stop piano"
          title="Stop piano"
          onClick={() => void send({ action: "stop" })}
          disabled={cannotSend || status === "idle"}
        >
          <Square size={17} />
        </button>
        <button
          className="icon toggle"
          aria-label={
            playing ? "Pause" : status === "paused" ? "Resume" : "Play"
          }
          title={playing ? "Pause" : status === "paused" ? "Resume" : "Play"}
          onClick={toggle}
          disabled={cannotSend || outputBlocked}
        >
          {playing ? (
            <Pause size={21} fill="currentColor" />
          ) : (
            <Play size={19} fill="currentColor" />
          )}
        </button>
        <button
          className="icon next"
          aria-label="Play next queued track"
          title="Next in queue"
          disabled={cannotSend || outputBlocked || !queueCount}
          onClick={() => void send({ action: "next" })}
        >
          <SkipForward size={19} />
        </button>
      </div>
    );
  }
  const connectionText =
    link === "live"
      ? preview
        ? "Preview mode"
        : outputBlocked
          ? "MIDI unavailable"
          : "MIDI ready"
      : link === "connecting"
        ? "Connecting"
        : "Reconnecting";

  return (
    <>
      <a className="skip-link" href="#content">
        Skip to content
      </a>
      <aside className="sidebar" aria-label="Sidebar">
        <button className="brand" onClick={() => navigate("home")}>
          <span className="brand-mark">
            <Emblem size={27} />
          </span>
          <span>
            <strong>Disklavier</strong>
            <small>PIANO ROOM</small>
          </span>
        </button>
        <div className="side-caption">DISCOVER</div>
        <nav aria-label="Main navigation">
          {nav.slice(0, 3).map(({ id, label, Icon }) => (
            <button
              key={id}
              className={view === id ? "nav-active" : ""}
              aria-current={view === id ? "page" : undefined}
              onClick={() => navigate(id)}
            >
              <Icon size={19} />
              {label}
            </button>
          ))}
        </nav>
        <div className="side-caption session-label">YOUR SESSION</div>
        <nav aria-label="Session">
          <button onClick={() => setPanel("queue")}>
            <ListMusic size={19} />
            Up Next{" "}
            {queueCount > 0 && (
              <span className="side-count">
                {queueCount > 99 ? "99+" : queueCount}
              </span>
            )}
          </button>
          <button
            className={view === "settings" ? "nav-active" : ""}
            aria-current={view === "settings" ? "page" : undefined}
            onClick={() => navigate("settings")}
          >
            <Settings2 size={19} />
            Settings
          </button>
        </nav>
      </aside>
      <div className="page-wrap">
        <header className="topbar">
          <button
            className="mobile-brand brand"
            onClick={() => navigate("home")}
          >
            <span className="brand-mark">
              <Emblem size={23} />
            </span>
            <strong>Disklavier</strong>
          </button>
          <span className="breadcrumb">
            <span>Piano Room</span>
            <ChevronRight size={13} />
            {collection?.name ?? nav.find((n) => n.id === view)?.label}
          </span>
          <div className="top-actions">
            {auth?.configured && !auth.authenticated && view !== "settings" && (
              <button className="primary small" onClick={focusSignIn}>
                Sign in
              </button>
            )}
            <button
              className="status-chip"
              title="Player status and settings"
              onClick={() => navigate("settings")}
            >
              <i
                className={`dot ${link === "live" && !outputBlocked ? "ready" : outputBlocked ? "bad" : ""}`}
              />
              {connectionText}
            </button>
          </div>
        </header>
        <main id="content" tabIndex={-1} ref={mainRef}>
          {loadError && (
            <div className="inline-alert" role="alert">
              {loadError}{" "}
              <button
                className="text-button"
                onClick={() => setRetry((n) => n + 1)}
              >
                Retry
              </button>
            </div>
          )}
          {view === "home" && (
            <>
              <section className="page-heading home-heading compact">
                <div>
                  <h1>Piano Room</h1>
                </div>
                {library && (
                  <span className="library-count">
                    <Music2 size={16} />
                    {number.format(library.track_count)} tracks <span>·</span>{" "}
                    {library.collection_count} collections
                  </span>
                )}
              </section>
              <section className="hero" aria-label="Featured collection">
                <HeroArt />
                <div className="hero-content">
                  <p className="eyebrow">Featured collection</p>
                  <h2>
                    {featured?.name === "Chopin" || !featured ? (
                      <>
                        Chopin
                        <br className="small-break" /> After Dark
                      </>
                    ) : (
                      featured.name
                    )}
                  </h2>
                  <p>
                    {featured?.name === "Chopin" || !featured
                      ? "Explore Chopin’s nocturnes and other solo piano works."
                      : "Browse the pieces in your featured collection."}
                  </p>
                  <div className="hero-actions">
                    <button
                      className="primary"
                      disabled={playDisabled || !featured || !picks.length}
                      onClick={() =>
                        featured &&
                        playAll(
                          featured.name === "Chopin"
                            ? {
                                collection: featured,
                                q: "nocturne",
                                count: nocturnes.length,
                                name: "Chopin nocturnes",
                                playLabel: "",
                                shuffleLabel: "",
                              }
                            : scopeOf(featured),
                          false,
                        )
                      }
                    >
                      <Play size={15} fill="currentColor" />
                      {featured?.name === "Chopin" ? "Play nocturnes" : `Play ${featured?.name ?? "collection"}`}
                    </button>
                    <button
                      className="hero-link"
                      disabled={!featured}
                      onClick={() => featured && openCollection(featured)}
                    >
                      View collection <ArrowRight size={15} />
                    </button>
                  </div>
                </div>
              </section>
              <section className="home-section">
                <div className="section-heading">
                  <div>
                    <h2>Featured collections</h2>
                    <p>Explore folders from your MIDI library.</p>
                  </div>
                  <button
                    className="text-button"
                    onClick={() => navigate("library")}
                  >
                    View library <ArrowRight size={16} />
                  </button>
                </div>
                {featuredCards.length ? (
                  cards(featuredCards)
                ) : (
                  <p className="muted">
                    {library
                      ? "No collections were found."
                      : "Loading collections…"}
                  </p>
                )}
              </section>
              {picks.length > 0 && (
                <section className="home-section">
                  <div className="section-heading">
                    <div>
                      <h2>
                        {featured?.name === "Chopin"
                          ? "Start with the nocturnes"
                          : "From the featured collection"}
                      </h2>
                      <p>Play a piece now or save it for Up Next.</p>
                    </div>
                  </div>
                  {tracks(picks)}
                </section>
              )}
              {!!player?.recent.length && (
                <section className="home-section">
                  <div className="section-heading">
                    <div>
                      <h2>Recently played</h2>
                      <p>This session on the player.</p>
                    </div>
                  </div>
                  {tracks(player.recent)}
                </section>
              )}
            </>
          )}
          {view === "library" && (
            <>
              {collection ? (
                <section className="collection-header">
                  <button
                    className="text-button back"
                    onClick={() => navigate("library")}
                  >
                    <ArrowLeft size={16} /> Your library
                  </button>
                  <div className="collection-hero">
                    <Sleeve name={collection.name} small />
                    <div>
                      <h1>{collection.name}</h1>
                      <p>
                        {`${trackCount(collection.track_count)} · ${collection.kind === "playlist" ? "Saved playlist" : "MIDI collection"}`}
                      </p>
                    </div>
                  </div>
                  <div className="collection-actions">
                    {playAllButtons(scopeOf(collection))}
                    {editable && collection.kind === "folder" && (
                      <>
                        <button
                          className="secondary"
                          onClick={() => {
                            setUploadTo(collection.id);
                            openPanel("upload");
                          }}
                        >
                          <Upload size={16} /> Add MIDI files
                        </button>
                        <Menu
                          label="Collection options"
                          items={[
                            {
                              label: "Rename or delete",
                              icon: <Pencil size={17} />,
                              onSelect: () => openPanel("rename"),
                            },
                          ]}
                        />
                      </>
                    )}
                  </div>
                </section>
              ) : (
                <section className="page-heading compact">
                  <div>
                    <h1>Your library</h1>
                    <p>
                      {library
                        ? `${number.format(library.track_count)} tracks in ${collections.length} collections`
                        : "Loading…"}
                    </p>
                  </div>
                  {editable && (
                    <div className="action-row">
                      <button
                        className="primary"
                        onClick={() => {
                          setUploadTo(undefined);
                          openPanel("upload");
                        }}
                      >
                        <Upload size={16} /> Upload MIDI
                      </button>
                      <button
                        className="secondary"
                        onClick={() => openPanel("new")}
                      >
                        <FolderPlus size={16} /> New collection
                      </button>
                    </div>
                  )}
                </section>
              )}
              {!collection &&
                (collections.length ? (
                  cards(collections)
                ) : (
                  <p className="muted">
                    {library
                      ? "No music found. Add MIDI files to the library and restart the player."
                      : "Loading collections…"}
                  </p>
                ))}
            </>
          )}
          {view === "search" && (
            <section className="page-heading search-heading compact">
              <div>
                <h1>Search</h1>
              </div>
              <label className="search-box">
                <Search size={21} />
                <input
                  type="search"
                  autoFocus
                  placeholder="Try Nocturne, Bach, or Jazz"
                  aria-label="Search the MIDI library"
                  maxLength={120}
                  value={query}
                  onChange={(e) => {
                    setQuery(e.target.value);
                    setResult(null);
                    setTrackError("");
                    setPage(0);
                  }}
                />
              </label>
            </section>
          )}
          {(view === "search" || (view === "library" && collection)) && (
            <section aria-label="Track results">
              {trackError ? (
                <div className="inline-alert" role="alert">
                  {trackError}{" "}
                  <button
                    className="text-button"
                    onClick={() => setRetry((n) => n + 1)}
                  >
                    Retry
                  </button>
                </div>
              ) : !result ? (
                <p className="muted">Loading tracks…</p>
              ) : !result.total ? (
                <div className="empty">
                  <Music2 size={28} />
                  <h2>
                    {query && view === "search"
                      ? "No matching tracks"
                      : "No playable tracks"}
                  </h2>
                  <p>
                    {view === "search"
                      ? "Try a different title or search by collection."
                      : editable && collection?.kind === "folder"
                        ? "This collection is empty. Add MIDI files from this device to fill it."
                        : "This collection doesn’t have any playable files."}
                  </p>
                  {view === "library" &&
                    editable &&
                    collection?.kind === "folder" && (
                      <button
                        className="primary"
                        onClick={() => {
                          setUploadTo(collection.id);
                          openPanel("upload");
                        }}
                      >
                        <Upload size={16} /> Add MIDI files
                      </button>
                    )}
                </div>
              ) : (
                <>
                  {view === "search" && (
                  <div className="result-bar">
                    <p className="result-count">
                      {number.format(result.total)}{" "}
                      {result.total === 1 ? "track" : "tracks"}
                    </p>
                    {
                      playAllButtons(
                        query.trim()
                          ? {
                              q: query.trim(),
                              count: result.total,
                              name: `“${query.trim()}” results`,
                              playLabel: `Play all results for “${query.trim()}”`,
                              shuffleLabel: `Shuffle results for “${query.trim()}”`,
                            }
                          : {
                              count: result.total,
                              name: "the whole library",
                              playLabel: "Play all tracks in the library",
                              shuffleLabel: "Shuffle all tracks in the library",
                            },
                      )}
                  </div>
                  )}
                  {tracks(result.tracks, view === "search")}
                  {result.tracks.length < result.total && (
                    <div className="pager">
                      <span>
                        Showing {number.format(result.tracks.length)} of{" "}
                        {number.format(result.total)}
                      </span>
                      <button
                        className="secondary"
                        disabled={result.tracks.length < (page + 1) * pageSize}
                        onClick={() => setPage((n) => n + 1)}
                      >
                        Show more
                      </button>
                    </div>
                  )}
                </>
              )}
            </section>
          )}
          {view === "settings" && (
            <>
              <section className="page-heading compact">
                <div>
                  <h1>Settings</h1>
                  <p>Connection, access and volume for this player.</p>
                </div>
              </section>
              <div className="settings-stack">
                <SettingsGroup title="Piano">
                  <SettingRow
                    icon={
                      <i
                        className={`dot big ${link === "live" && !outputBlocked ? "ready" : outputBlocked ? "bad" : ""}`}
                      />
                    }
                    title={
                      link !== "live"
                        ? "Reconnecting to the player"
                        : preview
                          ? "Preview mode"
                          : outputBlocked
                            ? "MIDI output unavailable"
                            : "Ready to play"
                    }
                    detail={
                      preview
                        ? "Simulated: no MIDI is sent and there is no browser audio."
                        : player?.output.label
                    }
                  >
                    {!preview && player?.output.error && (
                      <p className="setting-note warn" role="alert">
                        {player.output.error}
                      </p>
                    )}
                    <More label="Troubleshooting">
                      <p>
                        If the website works but the piano is silent, check that
                        playback isn’t paused, then the USB MIDI adapter and the
                        piano’s power, MIDI IN cable and receive channel. The
                        player reconnects to the adapter on its own. If notes stay
                        held, use the piano’s local controls.
                      </p>
                      <p>
                        Up Next is shared by everyone using this player. Change
                        the MIDI port in the player’s host configuration.
                      </p>
                    </More>
                  </SettingRow>
                </SettingsGroup>
                <PasswordSettings auth={auth} onChange={setAuth} />
                <SettingsGroup title="Volume">
                  <SettingRow
                    title="Levels"
                    detail={
                      auth?.authenticated
                        ? "Changes save automatically."
                        : "Sign in under Playback access to change volume."
                    }
                  >
                    {player &&
                      (["acoustic", "generated"] as const).map(
                        (kind: keyof Volume) => (
                          <VolumeSlider
                            key={kind}
                            kind={kind}
                            value={player.volume[kind]}
                            disabled={cannotSend || !auth?.authenticated}
                            onApply={(value) =>
                              send(
                                { action: "set_volume", [kind]: value },
                                "Volume saved.",
                              )
                            }
                          />
                        ),
                      )}
                    <More label="How volume works">
                      <p>
                        Acoustic piano scales how hard new notes strike (25–100%);
                        it isn’t a mute. Generated sounds scales MIDI
                        accompaniment on the other channels. The exact response
                        depends on the piano’s routing.
                      </p>
                    </More>
                  </SettingRow>
                </SettingsGroup>
                <SettingsGroup title="Library">
                  <SettingRow
                    icon={<LibraryBig size={19} />}
                    title={
                      library
                        ? `${number.format(library.track_count)} tracks in ${library.collection_count} collections`
                        : "Loading library…"
                    }
                    detail={
                      library?.source === "postgres"
                        ? "From PostgreSQL and files · read-only"
                        : editable
                          ? "From local files · editing on"
                          : "From local files · editing off"
                    }
                    action={
                      editable ? (
                        <button
                          className="secondary small"
                          onClick={() => navigate("library")}
                        >
                          Manage
                        </button>
                      ) : null
                    }
                  >
                    {!!library?.issue_count && (
                      <SkippedFiles count={library.issue_count} />
                    )}
                    {library && !editable && (
                      <More label="Why can’t I edit?">
                        <p>
                          {library.source === "postgres"
                            ? "The library is read from PostgreSQL, so moving or renaming files here would break its records."
                            : "The player can’t write to its music folder. Follow “Add songs and collections from the website” in the SSH update guide to turn editing on."}
                        </p>
                      </More>
                    )}
                  </SettingRow>
                </SettingsGroup>
              </div>
            </>
          )}
        </main>
      </div>
      <footer className="player" aria-label="Playback controls">
        <button
          className="player-info"
          onClick={() => setPanel("now")}
          aria-label="Open Now Playing"
        >
          <span className="player-cover">
            {active ? (
              <Sleeve name={active.collection} small />
            ) : (
              <Emblem size={25} />
            )}
          </span>
          <span>
            <strong>{active?.title ?? "Nothing playing"}</strong>
            <small>
              {active
                ? `${status === "paused" ? "Paused · " : status === "idle" ? "Stopped · " : ""}${active.collection}`
                : "Choose a track to begin"}
            </small>
          </span>
        </button>
        <div className="player-center">
          {transport()}
          {progress()}
        </div>
        <button
          className="icon open-queue"
          aria-label="Open Up Next"
          title="Up Next"
          onClick={() => setPanel("queue")}
        >
          <ListMusic size={22} />
          {queueCount > 0 && (
            <span>{queueCount > 99 ? "99+" : queueCount}</span>
          )}
        </button>
      </footer>
      <nav className="mobile-nav" aria-label="Mobile navigation">
        {nav.map(({ id, label, Icon }) => (
          <button
            key={id}
            className={view === id ? "nav-active" : ""}
            aria-current={view === id ? "page" : undefined}
            onClick={() => navigate(id)}
          >
            <Icon size={19} />
            <span>{label}</span>
          </button>
        ))}
      </nav>
      <dialog
        ref={modal}
        className="drawer"
        onClose={() => setPanel(null)}
        onClick={(e) => {
          if (e.target === modal.current) setPanel(null);
        }}
        aria-labelledby="drawer-title"
      >
        <div className="drawer-inner">
          <header>
            <div>
              <p className="eyebrow">
                <span />{" "}
                {panel === "now" || panel === "queue"
                  ? "SHARED PLAYER"
                  : "YOUR LIBRARY"}
              </p>
              <h2 id="drawer-title">
                {
                  {
                    now: "Now Playing",
                    queue: "Up Next",
                    upload: "Add MIDI files",
                    new: "New collection",
                    rename: "Rename collection",
                    move: "Move song",
                  }[panel ?? "now"]
                }
              </h2>
            </div>
            <button
              className="icon"
              aria-label={
                panel === "now" || panel === "queue"
                  ? "Close player panel"
                  : "Close panel"
              }
              onClick={() => setPanel(null)}
            >
              <X size={21} />
            </button>
          </header>
          {panel === "upload" ? (
            <UploadPanel
              folders={folders}
              initial={uploadTo}
              onChanged={() => setRetry((n) => n + 1)}
              onOpen={(id) => {
                const found = collections.find((c) => c.id === id);
                if (!found) return;
                setPanel(null);
                openCollection(found);
              }}
              onSignedOut={signedOut}
            />
          ) : panel === "new" || panel === "rename" ? (
            <CollectionPanel
              key={panel}
              collection={
                panel === "rename" ? (collection ?? undefined) : undefined
              }
              onSaved={(saved, created) => {
                setPanel(null);
                setRetry((n) => n + 1);
                if (created) {
                  openCollection(saved);
                  setNotice({
                    text: `Created ${saved.name}. Add songs with Add MIDI files.`,
                    error: false,
                  });
                } else {
                  setCollection(saved);
                  setNotice({
                    text: `Renamed to ${saved.name}.`,
                    error: false,
                  });
                }
              }}
              onDeleted={() => {
                navigate("library");
                setRetry((n) => n + 1);
                setNotice({ text: "Collection deleted.", error: false });
              }}
              onSignedOut={signedOut}
            />
          ) : panel === "move" && moving ? (
            <MovePanel
              key={moving.id}
              track={moving}
              folders={folders}
              onMoved={(track, to) => {
                setPanel(null);
                setRetry((n) => n + 1);
                setNotice({
                  text: `Moved ${track.title} to ${to.name}.`,
                  error: false,
                });
              }}
              onSignedOut={signedOut}
            />
          ) : panel === "now" ? (
            <>
              <div className="now-cover">
                {active ? (
                  <Sleeve name={active.collection} />
                ) : (
                  <Emblem size={76} />
                )}
              </div>
              <h3>{active?.title ?? "Nothing playing"}</h3>
              <p className="muted">
                {active?.collection ?? "Find a piece in your library."}
                {preview ? " · Preview output" : ""}
              </p>
              {progress()}
              {transport()}
              <button
                className="secondary drawer-queue"
                onClick={() => navigate("settings")}
              >
                <Volume2 size={19} /> Volume settings
              </button>
              <button
                className="secondary drawer-queue"
                onClick={() => setPanel("queue")}
              >
                <ListMusic size={19} /> Up Next ({number.format(queueCount)})
              </button>
            </>
          ) : (
            <>
              <div className="queue-current">
                <small>NOW PLAYING</small>
                <strong>{active?.title ?? "Nothing playing"}</strong>
              </div>
              {queueCount > 0 ? (
                <>
                  <div className="queue-heading">
                    <span>
                      {number.format(queueCount)}{" "}
                      {queueCount === 1 ? "track" : "tracks"} in queue
                    </span>
                    <button
                      className="text-button"
                      disabled={cannotSend}
                      onClick={() =>
                        void send({ action: "clear" }, "Queue cleared")
                      }
                    >
                      Clear queue
                    </button>
                  </div>
                  <ul className="queue-list">
                    {queued.map(({ track: t, id }) => (
                      <li key={id}>
                        <Sleeve name={t.collection} small />
                        <div>
                          <strong>{t.title}</strong>
                          <small>{t.collection}</small>
                        </div>
                        <button
                          className="icon"
                          aria-label={`Remove ${t.title} from queue`}
                          disabled={cannotSend}
                          onClick={() =>
                            void send({ action: "remove", entry_id: id })
                          }
                        >
                          <X size={18} />
                        </button>
                      </li>
                    ))}
                  </ul>
                  {queueCount > queued.length && (
                    <p className="queue-more muted">
                      and {number.format(queueCount - queued.length)} more after
                      these
                    </p>
                  )}
                </>
              ) : (
                <div className="empty">
                  <ListMusic size={28} />
                  <h3>Your queue is empty</h3>
                  <p>Use Add to queue on any track.</p>
                  <button
                    className="secondary"
                    onClick={() => navigate("library")}
                  >
                    Browse library <ArrowRight size={17} />
                  </button>
                </div>
              )}
            </>
          )}
          {notice && (panel === "now" || panel === "queue") && (
            <div
              className={`drawer-notice ${notice.error ? "error" : ""}`}
              role={notice.error ? "alert" : "status"}
            >
              {notice.text}
            </div>
          )}
        </div>
      </dialog>
      {notice && !panel && (
        <div
          className={`toast ${notice.error ? "error" : ""}`}
          role={notice.error ? "alert" : "status"}
        >
          {notice.text}
          <button
            className="icon"
            aria-label="Dismiss message"
            onClick={() => setNotice(null)}
          >
            <X size={16} />
          </button>
        </div>
      )}
    </>
  );
}

createRoot(document.getElementById("root")!).render(<App />);
