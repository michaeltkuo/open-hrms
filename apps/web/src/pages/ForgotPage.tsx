/** Forgot password (public, no sign-in). Always gives the same answer, so it reveals nothing about accounts. Built by WP-216. */
import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { api } from "../lib/api";
import { Alert, ErrorBanner, Field, PublicPage } from "../components/ui";

export function ForgotPage() {
  const [email, setEmail] = useState("");
  const [sent, setSent] = useState(false);

  const forgot = useMutation({
    mutationFn: () => api<null>("POST", "/auth/forgot", { email }),
    onSuccess: () => setSent(true),
  });

  function submit(e: React.FormEvent) {
    e.preventDefault();
    forgot.mutate();
  }

  return (
    <PublicPage narrow>
      <h1>Reset your password</h1>
      {sent ? (
        <>
          <Alert tone="success">If that email has an account, a reset link is on its way.</Alert>
          <p className="public-foot">
            <a href="/">Back to sign in</a>
          </p>
        </>
      ) : (
        <form className="form" onSubmit={submit}>
          <p className="lead">We'll email you a link to choose a new password.</p>
          <ErrorBanner error={forgot.error} />
          <Field label="Email">
            <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" required />
          </Field>
          <button type="submit" disabled={forgot.isPending}>
            {forgot.isPending ? "Sending…" : "Send reset link"}
          </button>
          <p className="public-foot">
            <a href="/">Back to sign in</a>
          </p>
        </form>
      )}
    </PublicPage>
  );
}
