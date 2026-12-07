/** Choose a new password (public, no sign-in): sets the password and signs you in. Built by WP-216. */
import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { useParams } from "react-router-dom";
import { ApiError, api, setToken } from "../lib/api";
import { ErrorBanner, Field } from "../components/ui";

const MIN_PASSWORD = 10;

export function ResetPage() {
  const { token = "" } = useParams();
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const reset = useMutation({
    mutationFn: () => api<{ token: string }>("POST", `/public/password-resets/${encodeURIComponent(token)}`, { password }),
    onSuccess: (out) => {
      setToken(out.token);
      location.href = "/me";
    },
  });

  function submit(e: React.FormEvent) {
    e.preventDefault();
    if (password.length < MIN_PASSWORD) {
      setLocalError(`Use at least ${MIN_PASSWORD} characters.`);
      return;
    }
    if (password !== confirm) {
      setLocalError("The two passwords do not match.");
      return;
    }
    setLocalError(null);
    reset.mutate();
  }

  if (reset.error instanceof ApiError && reset.error.status === 404) {
    return (
      <main className="public-page card">
        <h1>Link not valid</h1>
        <p>
          This reset link is invalid, has expired, or was already used. <a href="/forgot">Request a new one</a>.
        </p>
      </main>
    );
  }

  const serverError = reset.error instanceof ApiError ? reset.error.field("password") : undefined;

  return (
    <main className="public-page card">
      <h1>Choose a new password</h1>
      <form className="form" onSubmit={submit}>
        <ErrorBanner error={localError ?? reset.error} />
        <Field label={`New password (at least ${MIN_PASSWORD} characters)`} error={serverError}>
          <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" required />
        </Field>
        <Field label="Confirm new password">
          <input type="password" value={confirm} onChange={(e) => setConfirm(e.target.value)} autoComplete="new-password" required />
        </Field>
        <div className="row actions">
          <button type="submit" disabled={reset.isPending}>
            {reset.isPending ? "Saving…" : "Save password and sign in"}
          </button>
        </div>
      </form>
    </main>
  );
}
