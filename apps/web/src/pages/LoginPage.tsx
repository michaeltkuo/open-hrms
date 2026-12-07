import { useState } from "react";
import { post, setToken } from "../lib/api";
import { ErrorBanner, Field } from "../components/ui";

export function LoginPage() {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<unknown>(null);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    try {
      const { token } = await post<{ token: string }>("/auth/login", { email, password });
      setToken(token);
      location.href = "/";
    } catch (err) {
      setError(err);
    }
  }

  return (
    <form className="login card" onSubmit={submit}>
      <h1>Open HRMS</h1>
      <ErrorBanner error={error} />
      <Field label="Email">
        <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} required />
      </Field>
      <Field label="Password">
        <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} required />
      </Field>
      <button type="submit">Sign in</button>
      <p>
        <a href="/forgot">Forgot password?</a>
      </p>
    </form>
  );
}
