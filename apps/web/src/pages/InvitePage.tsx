/** Set up your account (public, no sign-in): choose a password, then sign in. Built by WP-216. */
import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useParams } from "react-router-dom";
import { ApiError, api, setToken } from "../lib/api";
import type { InviteView } from "../lib/types";
import { ErrorBanner, Field, PublicPage } from "../components/ui";

const MIN_PASSWORD = 10;

export function InvitePage() {
  const { token = "" } = useParams();
  const path = `/public/invites/${encodeURIComponent(token)}`;
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const invite = useQuery({ queryKey: ["public-invite", token], queryFn: () => api<InviteView>("GET", path) });

  const accept = useMutation({
    mutationFn: () => api<{ token: string }>("POST", `${path}/accept`, { password }),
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
    accept.mutate();
  }

  if (invite.error instanceof ApiError && invite.error.status === 404) {
    return (
      <PublicPage narrow>
        <h1>Invite not available</h1>
        <p>This invite link is invalid or has expired. Ask your administrator to send a new one.</p>
      </PublicPage>
    );
  }

  if (!invite.data) {
    return (
      <PublicPage narrow>
        <ErrorBanner error={invite.error} />
        {invite.isPending && <p className="muted">Loading your invite…</p>}
      </PublicPage>
    );
  }

  const v = invite.data;
  const serverError = accept.error instanceof ApiError ? accept.error.field("password") : undefined;

  return (
    <PublicPage narrow>
      <h1>Set up your account</h1>
      <p className="lead">
        Welcome to {v.organization_name}. Choose a password for <strong>{v.email}</strong>.
      </p>
      <form className="form" onSubmit={submit}>
        <ErrorBanner error={localError ?? accept.error} />
        <Field label="Password" hint={`At least ${MIN_PASSWORD} characters.`} error={serverError}>
          <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" required />
        </Field>
        <Field label="Confirm password">
          <input type="password" value={confirm} onChange={(e) => setConfirm(e.target.value)} autoComplete="new-password" required />
        </Field>
        <button type="submit" disabled={accept.isPending}>
          {accept.isPending ? "Saving…" : "Set password and continue"}
        </button>
      </form>
    </PublicPage>
  );
}
