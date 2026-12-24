import { useState } from "react";
import type { FormEvent } from "react";
import { Settings2 } from "lucide-react";
import { authRequest, read } from "./api";
import type { Auth, Volume } from "./api";

export function PasswordSettings({ auth, onChange }: {
  auth: Auth | null;
  onChange: (value: Auth) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [changing, setChanging] = useState(false);
  const action = auth?.authenticated ? "password" : auth?.configured ? "login" : "setup";
  const label = action === "password" ? "Change password" : action === "login" ? "Sign in" : "Create password";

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
      await authRequest(action, { password, ...(action === "password" ? { current: values.get("current") } : {}) });
      onChange({ ...auth, configured: true, authenticated: true });
      form.reset();
      setChanging(false);
      setMessage(action === "password" ? "Password changed; other browsers were signed out." : "Player controls unlocked.");
    } catch (err) {
      setMessage(err instanceof Error ? err.message : "Cannot reach the player.");
      read<Auth>("/api/auth/status").then(onChange).catch(() => {});
    } finally { setBusy(false); }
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
    } finally { setBusy(false); }
  }

  return <section className="setting">
    <Settings2 size={22} />
    <h2>Playback access</h2>
    <p>Browsing is open. A password is required to control the piano. Use a password you don’t use elsewhere; this local site uses HTTP.</p>
    {!auth && <button className="secondary" onClick={() => read<Auth>("/api/auth/status").then(onChange).catch((err) => setMessage(err.message))}>Check sign-in status</button>}
    {auth && !auth.configured && !auth.setup_allowed && <p>No password yet. Set one from the Pi with <code>sudo disklavier-passwd</code>, then refresh this page.</p>}
    {auth?.authenticated && <div className="auth-actions">
      <button className="secondary" disabled={busy} onClick={() => void logout()}>Sign out</button>
      <button className="secondary" disabled={busy} aria-expanded={changing} onClick={() => setChanging(!changing)}>{changing ? "Cancel change" : "Change password"}</button>
    </div>}
    {auth && (auth.configured || auth.setup_allowed) && (!auth.authenticated || changing) &&
      <form className="auth-form" key={action} onSubmit={submit}>
        {action === "password" && <label className="key-input">Current password<input type="password" name="current" autoComplete="current-password" required /></label>}
        <label className="key-input">{action === "login" ? "Player password" : "New player password"}
          <input type="password" name="password" autoComplete={action === "login" ? "current-password" : "new-password"} minLength={action === "login" ? undefined : 8} maxLength={256} required />
        </label>
        {action !== "login" && <label className="key-input">Confirm password<input type="password" name="confirm" autoComplete="new-password" maxLength={256} required /></label>}
        <button className="primary" disabled={busy}>{label}</button>
      </form>}
    {message && <p role="status">{message}</p>}
  </section>;
}

export function VolumeSlider({ kind, value, disabled, onApply }: {
  kind: keyof Volume; value: number; disabled: boolean;
  onApply: (value: number) => Promise<boolean | undefined>;
}) {
  const [draft, setDraft] = useState<number | null>(null);
  const [saving, setSaving] = useState(false);
  const label = kind === "acoustic" ? "Acoustic piano" : "Generated sounds";
  const shown = draft ?? value;
  return <div className="volume-setting">
    <label htmlFor={`volume-${kind}`}>{label} <span>{shown}%</span></label>
    <input id={`volume-${kind}`} type="range" min={kind === "acoustic" ? 25 : 0} max={100}
      value={shown} aria-valuetext={`${shown}%`} disabled={disabled || saving}
      onChange={(e) => setDraft(e.currentTarget.valueAsNumber)} />
    {draft !== null && <button className="secondary" disabled={disabled || saving} aria-label={`Apply ${label.toLowerCase()} volume`}
      onClick={async () => { setSaving(true); try { if (await onApply(draft)) setDraft(null); } finally { setSaving(false); } }}>Apply</button>}
  </div>;
}
