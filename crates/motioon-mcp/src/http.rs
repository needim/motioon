//! MCP server running inside the editor: Streamable HTTP, localhost only,
//! protected by a Bearer token (ARCHITECTURE.md §8.5).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header::AUTHORIZATION};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use motioon_model::Session;
use motioon_model::bundle::{APP_SUPPORT_IN_HOME, app_support_dir};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio_util::sync::CancellationToken;

use crate::MotioonServer;

/// The running HTTP server. The server stops when it is dropped.
pub struct HttpHandle {
    pub addr: SocketAddr,
    pub token: String,
    /// Questions the agents ask (`ask_user`), for the editor to show and answer.
    pub questions: crate::Questions,
    /// The server the agents talk to, for the editor to run the same tools without MCP.
    server: MotioonServer,
    cancel: CancellationToken,
}

impl HttpHandle {
    /// The server the agents talk to (one session and one renderer shared with them), for
    /// the editor's own calls of the same tools.
    pub fn server(&self) -> &MotioonServer {
        &self.server
    }

    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    /// The command to run to add this server to Claude Code.
    pub fn claude_add_command(&self) -> String {
        format!(
            "claude mcp add --transport http motioon {} --header \"Authorization: Bearer {}\"",
            self.url(),
            self.token
        )
    }

    /// Commands to add it to Codex: for HTTP servers Codex reads the token from an environment
    /// variable. The shell profile gets a line that reads the token file (once), so the token
    /// itself is neither in the profile nor on the clipboard.
    pub fn codex_add_command(&self) -> String {
        let read = format!(
            r#"export {TOKEN_ENV}="$(cat "$HOME/{APP_SUPPORT_IN_HOME}/{TOKEN_FILE}" 2>/dev/null)""#
        );
        format!(
            "grep -q {TOKEN_ENV} ~/.zshrc 2>/dev/null || echo '{read}' >> ~/.zshrc; {read} && codex mcp add motioon --url {} --bearer-token-env-var {TOKEN_ENV}",
            self.url()
        )
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The environment variable an outside Codex reads the server's token from (see
/// [`HttpHandle::codex_add_command`]). An agent the app starts itself is given its own endpoint
/// and gets this variable empty.
pub const TOKEN_ENV: &str = "MOTIOON_MCP_TOKEN";

/// The token's file in the app's support folder.
const TOKEN_FILE: &str = "mcp-token";

fn token_path() -> Option<PathBuf> {
    app_support_dir().map(|dir| dir.join(TOKEN_FILE))
}

/// A fresh access token for a server of one run (a production, a conversation): two ULIDs,
/// more than 160 bits of randomness.
pub fn new_token() -> String {
    format!("{}{}", ulid::Ulid::generate(), ulid::Ulid::generate()).to_lowercase()
}

/// Reads the persistent access token; if missing, generates one and saves it so that only
/// the owner can read it (0600).
pub fn load_or_create_token() -> Result<String> {
    let path = token_path().context("HOME is not set")?;
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let t = existing.trim();
        if t.len() >= 32 {
            return Ok(t.to_string());
        }
    }
    let token = new_token();
    std::fs::create_dir_all(path.parent().expect("parent directory exists"))?;
    std::fs::write(&path, &token)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(token)
}

async fn require_token(State(expected): State<Arc<String>>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|got| constant_time_eq(got.as_bytes(), expected.as_bytes()));
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            "motioon: invalid or missing token",
        )
            .into_response()
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Serves the session as MCP on `addr`. If the `addr` port is taken, falls back to a random
/// free port. Must be called inside a Tokio runtime.
pub async fn serve_http(
    session: Arc<Mutex<Session>>,
    addr: SocketAddr,
    token: String,
) -> Result<HttpHandle> {
    let questions = crate::Questions::default();
    let server = MotioonServer::shared(session).with_questions(questions.clone());
    let config = StreamableHttpServerConfig::default();
    let cancel = config.cancellation_token.clone();
    let shared = server.clone();
    let service = StreamableHttpService::new(
        move || Ok(shared.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let app =
        axum::Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn_with_state(
                Arc::new(token.clone()),
                require_token,
            ));

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(_) => tokio::net::TcpListener::bind(SocketAddr::new(addr.ip(), 0)).await?,
    };
    let addr = listener.local_addr()?;
    let shutdown = cancel.clone();
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await
        {
            eprintln!("motioon: MCP server stopped: {e}");
        }
    });
    Ok(HttpHandle {
        addr,
        token,
        questions,
        server,
        cancel,
    })
}
