/** Forgot password (public, no sign-in). Always gives the same answer, so it reveals nothing about accounts. Built by WP-216. */
import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { api } from "../lib/api";
import { ErrorBanner, Field } from "../components/ui";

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
    <main className="public-page card">
      <h1>Forgot password</h1>
      {sent ? (
        <>
          <p>If that email has an account, a link is on its way.</p>
          <p>
            <a href="/">Back to sign in</a>
          </p>
        </>
      ) : (
        <form className="form" onSubmit={submit}>
          <ErrorBanner error={forgot.error} />
          <Field label="Email">
            <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" required />
          </Field>
          <div className="row actions">
            <button type="submit" disabled={forgot.isPending}>
              {forgot.isPending ? "Sending…" : "Send reset link"}
            </button>
          </div>
          <p>
            <a href="/">Back to sign in</a>
          </p>
        </form>
      )}
    </main>
  );
}
