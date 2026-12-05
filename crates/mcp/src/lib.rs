//! MCP server (WP-106). Placeholder until that work package lands.

/// Runs the MCP server over stdio. It calls the HTTP API at `api_url` with `token`,
/// so every tool call carries that token's permissions and is audited.
pub async fn run_stdio(_api_url: String, _token: String) -> anyhow::Result<()> {
    anyhow::bail!("the MCP server is not implemented yet (WP-106)")
}
