import { useEffect, useRef, useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { ChevronDown, LockKeyhole, LogOut, KeyRound } from "lucide-react";
import { authRequest, read } from "./api";
import type { Auth, Volume } from "./api";

/** One group of related settings, shown as a compact list of rows. */
export function SettingsGroup({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <section className="settings-group" aria-label={title}>
      <h2>{title}</h2>
      <div className="settings-rows">{children}</div>
    </section>
  );
}

/** A row: what it is, its current state, and the one action that changes it. */
export function SettingRow({
  icon,
  title,
  detail,
  action,
  children,
}: {
  icon?: ReactNode;
  title: ReactNode;
  detail?: ReactNode;
  action?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="setting-row">
      <div className="setting-main">
        {icon && <span className="setting-icon">{icon}</span>}
        <div className="setting-text">
          <strong>{title}</strong>
          {detail && <small>{detail}</small>}
        </div>
        {action && <div className="setting-action">{action}</div>}
      </div>
      {children}
    </div>
  );
}

/** Explanations stay out of the way until someone asks for them. */
export function More({ label, children }: { label: string; children: ReactNode }) {
  return (
    <details className="more">
      <summary>
        {label} <ChevronDown size={15} />
      </summary>
      <div className="more-body">{children}</div>
    </details>
  );
}

export const passwordField = "player-password";

export function PasswordSettings({
  auth,
  onChange,
}: {
  auth: Auth | null;
  onChange: (value: Auth) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [changing, setChanging] = useState(false);
  const action = auth?.authenticated
    ? "password"
    : auth?.configured
      ? "login"
      : "setup";
  const label =
    action === "password"
      ? "Change password"
      : action === "login"
        ? "Sign in"
        : "Create password";

  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (busy || !auth) return;
    const form = e.currentTarget;
    const values = new FormData(form);
    const password = values.get("password");
    if (action !== "login" && password !== values.get("confirm")) {
      setMessage("Passwords did not match.");
      return;
    }
    setBusy(true);
    setMessage("");
    try {
      await authRequest(action, {
        password,
        ...(action === "password" ? { current: values.get("current") } : {}),
      });
      onChange({ ...auth, configured: true, authenticated: true });
      form.reset();
      setChanging(false);
      setMessage(
        action === "password"
          ? "Password changed; other browsers were signed out."
          : "Player controls unlocked.",
      );
    } catch (err) {
      setMessage(err instanceof Error ? err.message : "Cannot reach the player.");
      read<Auth>("/api/auth/status").then(onChange).catch(() => {});
    } finally {
      setBusy(false);
    }
  }

  async function logout() {
    if (!auth || busy) return;
    setBusy(true);
    try {
      await authRequest("logout", {});
      onChange({ ...auth, authenticated: false });
      setChanging(false);
      setMessage("Signed out.");
    } catch (err) {
      setMessage(err instanceof Error ? err.message : "Sign-out failed.");
    } finally {
      setBusy(false);
    }
  }

  const showForm =
    !!auth && (auth.configured || auth.setup_allowed) && (!auth.authenticated || changing);
  const state = !auth
    ? "Checking…"
    : auth.authenticated
      ? "Signed in on this device"
      : auth.configured
        ? "Signed out. Anyone can browse; sign in to play."
        : "No password yet";

  return (
    <SettingsGroup title="Playback access">
      <SettingRow
        icon={<LockKeyhole size={19} />}
        title={auth?.authenticated ? "Controls unlocked" : "Controls locked"}
        detail={state}
        action={
          !auth ? (
            <button
              className="secondary small"
              onClick={() =>
                read<Auth>("/api/auth/status")
                  .then(onChange)
                  .catch((err) => setMessage(err.message))
              }
            >
              Check again
            </button>
          ) : auth.authenticated ? (
            <>
              <button
                className="secondary small"
                disabled={busy}
                aria-expanded={changing}
                onClick={() => setChanging(!changing)}
              >
                <KeyRound size={15} />
                {changing ? "Cancel change" : "Change password"}
              </button>
              <button
                className="secondary small"
                disabled={busy}
                onClick={() => void logout()}
              >
                <LogOut size={15} /> Sign out
              </button>
            </>
          ) : null
        }
      >
        {auth && !auth.configured && !auth.setup_allowed && (
          <p className="setting-note">
            Set the first password from the Pi with{" "}
            <code>sudo disklavier-passwd</code>, then refresh this page.
          </p>
        )}
        {showForm && (
          <form className="auth-form" key={action} onSubmit={submit}>
            {action === "password" && (
              <label className="key-input">
                Current password
                <input
                  type="password"
                  name="current"
                  autoComplete="current-password"
                  required
                />
              </label>
            )}
            <label className="key-input">
              {action === "login" ? "Player password" : "New player password"}
              <input
                id={passwordField}
                type="password"
                name="password"
                autoComplete={action === "login" ? "current-password" : "new-password"}
                minLength={action === "login" ? undefined : 8}
                maxLength={256}
                required
              />
            </label>
            {action !== "login" && (
              <label className="key-input">
                Confirm password
                <input
                  type="password"
                  name="confirm"
                  autoComplete="new-password"
                  maxLength={256}
                  required
                />
              </label>
            )}
            <button className="primary" disabled={busy}>
              {label}
            </button>
            {action !== "login" && (
              <p className="setting-note">
                Use a password you don’t use elsewhere: this local site uses HTTP.
              </p>
            )}
          </form>
        )}
        {message && (
          <p className="setting-note" role="status">
            {message}
          </p>
        )}
      </SettingRow>
    </SettingsGroup>
  );
}

/** Saves shortly after the slider stops moving; no separate Apply step. */
export function VolumeSlider({
  kind,
  value,
  disabled,
  onApply,
}: {
  kind: keyof Volume;
  value: number;
  disabled: boolean;
  onApply: (value: number) => Promise<boolean | undefined>;
}) {
  const [draft, setDraft] = useState<number | null>(null);
  const [saving, setSaving] = useState(false);
  const apply = useRef(onApply);
  apply.current = onApply;
  const label = kind === "acoustic" ? "Acoustic piano" : "Generated sounds";
  const shown = draft ?? value;

  useEffect(() => {
    if (draft === null || draft === value) {
      if (draft === value) setDraft(null);
      return;
    }
    const timer = window.setTimeout(async () => {
      setSaving(true);
      try {
        await apply.current(draft);
      } finally {
        setSaving(false);
        setDraft(null);
      }
    }, 450);
    return () => window.clearTimeout(timer);
  }, [draft, value]);

  return (
    <div className="volume-setting">
      <label htmlFor={`volume-${kind}`}>
        {label}
        <span aria-live="polite">{saving ? "Saving…" : `${shown}%`}</span>
      </label>
      <input
        id={`volume-${kind}`}
        type="range"
        min={kind === "acoustic" ? 25 : 0}
        max={100}
        value={shown}
        aria-valuetext={`${shown}%`}
        disabled={disabled}
        onChange={(e) => setDraft(e.currentTarget.valueAsNumber)}
      />
    </div>
  );
}

export type Issue = { path: string; reason: string };

/** The files the index skipped, loaded only when someone opens the list. */
export function SkippedFiles({ count }: { count: number }) {
  const [issues, setIssues] = useState<Issue[] | null>(null);
  const [error, setError] = useState("");
  return (
    <details
      className="more skipped"
      onToggle={(e) => {
        if (!e.currentTarget.open || issues) return;
        read<Issue[]>("/api/library/issues")
          .then(setIssues)
          .catch((err) => setError(err.message));
      }}
    >
      <summary>
        {count === 1 ? "1 file skipped" : `${count} files skipped`}
        <ChevronDown size={15} />
      </summary>
      <div className="more-body">
        {error ? (
          <p role="alert">{error}</p>
        ) : !issues ? (
          <p>Loading…</p>
        ) : (
          <ul className="issue-list">
            {issues.map((issue) => (
              <li key={`${issue.path}:${issue.reason}`}>
                <strong>{issue.path}</strong>
                <small>{issue.reason}</small>
              </li>
            ))}
          </ul>
        )}
      </div>
    </details>
  );
}
