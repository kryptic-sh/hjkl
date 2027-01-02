//! LSP server actor — owns the child process and JSON-RPC I/O tasks.

use std::collections::HashMap;
use std::sync::atomic::{
    AtomicBool,
    Ordering,
};
use std::sync::{
    Arc,
    Mutex,
};

use anyhow::{
    Context,
    bail,
};
use crossbeam_channel::Sender;
use serde_json::{
    Value,
    json,
};
use tokio::io::{
    AsyncRead,
    AsyncWrite,
    AsyncWriteExt,
    BufReader,
};
use tokio::process::Child;
use tokio::sync::mpsc;

use crate::codec;
use crate::config::ServerConfig;
use crate::event::{
    LspEvent,
    RpcError,
    ServerKey,
};

/// Shared map from JSON-RPC id → app-allocated request id.
/// Inserted by `Server::send_request`; consumed by the stdout dispatch task
/// when the corresponding response arrives.
type PendingMap = Arc<Mutex<HashMap<i64, i64>>>;

/// How long to wait for the `initialize` response before giving up. A silent
/// server would otherwise block the single-threaded dispatch loop forever.
const INITIALIZE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long to wait after `shutdown`/`exit` for the child to exit on its own
/// before force-killing it.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Wraps an active language-server child process.
pub struct Server {
    pub key: ServerKey,
    pub capabilities: Value,
    /// Channel for sending serialized JSON frames to the stdin writer task.
    stdin_tx: mpsc::UnboundedSender<Vec<u8>>,
    next_request_id: i64,
    /// Maps JSON-RPC request id → app-allocated request id.
    /// Shared with the stdout dispatch task so responses can be correlated.
    pending: PendingMap,
    /// Signals the wait task to force-kill the child (graceful shutdown grace
    /// period expired). `None` for test servers with no real child.
    kill_tx: Option<tokio::sync::oneshot::Sender<()>>,
    /// Handle to the wait task; awaited during shutdown so the child is
    /// reaped before we return. `None` for test servers with no real child.
    wait_handle: Option<tokio::task::JoinHandle<()>>,
    /// Set by the wait task once the child has exited, before it reports so.
    exited: Arc<AtomicBool>,
}

impl Server {
    /// Spawn a language-server process, perform the `initialize` handshake,
    /// and return a ready `Server`.
    ///
    /// Three background tasks are spawned:
    /// - **stdin task** — drains `stdin_tx`, writes framed messages.
    /// - **stdout task** — reads framed messages, dispatches responses/notifications.
    /// - **stderr task** — reads log lines, emits `tracing::warn!`.
    /// - **wait task** — waits for child exit, emits `ServerExited`.
    pub async fn spawn(
        key: ServerKey,
        cmd: &ServerConfig,
        evt_tx: Sender<LspEvent>,
    ) -> anyhow::Result<Self> {
        cmd.validate(&key.language).map_err(anyhow::Error::msg)?;
        // Resolve through `PATH` first: `Command::new` with a bare name only
        // tries `.exe` on Windows, so npm-installed servers — `.cmd` shims
        // such as `typescript-language-server.cmd` — could never spawn.
        // `which` applies `PATHEXT`.
        let program = which::which(&cmd.command)
            .with_context(|| format!("failed to spawn LSP server {:?}", cmd.command))?;
        let mut child = tokio::process::Command::new(program)
            .args(&cmd.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("failed to spawn LSP server {:?}", cmd.command))?;

        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;

        let (stdin_tx, stdin_rx) = mpsc::unbounded_channel::<Vec<u8>>();

        // Spawn stdin writer task.
        tokio::spawn(stdin_task(stdin_rx, stdin));

        // Spawn stderr logger task.
        tokio::spawn(stderr_task(stderr, key.language.clone()));

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));

        // We need to perform the initialize handshake before spawning the
        // stdout dispatch loop. We do this by owning the stdout reader here,
        // completing initialize, then handing it off to the dispatch task.
        // Effective initializationOptions: explicit config wins, otherwise a
        // per-server default (rust-analyzer → run clippy on save).
        let init_options = cmd
            .initialization_options
            .clone()
            .or_else(|| default_init_options(&cmd.command));
        let capabilities = match initialize_handshake(
            &key,
            &stdin_tx,
            stdout,
            evt_tx.clone(),
            pending.clone(),
            init_options.as_ref(),
        )
        .await
        {
            Ok(caps) => caps,
            Err(e) => {
                // Handshake failed (garbage frames, closed stdout, …) — kill
                // and reap the child so it doesn't linger as an orphan.
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(e);
            }
        };

        // Spawn wait task so ServerExited is emitted when the child exits.
        let exited = Arc::new(AtomicBool::new(false));
        let (kill_tx, wait_handle) = spawn_wait_task(child, key.clone(), evt_tx, exited.clone());

        Ok(Self {
            key,
            capabilities,
            stdin_tx,
            next_request_id: 1,
            pending,
            kill_tx: Some(kill_tx),
            wait_handle: Some(wait_handle),
            exited,
        })
    }

    /// True once the child has exited, from before its `ServerExited` is sent.
    /// Always false for a server with no child.
    pub(crate) fn has_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// Send a JSON-RPC notification (no response expected).
    pub fn send_notification(&mut self, method: &str, params: Value) {
        self.enqueue(&rpc_envelope(None, method, params));
    }

    /// Send a JSON-RPC notification serializing `params` straight from a
    /// borrowed params struct (e.g. the `&str`-holding borrowed builders in
    /// [`crate::params`]) — no intermediate `serde_json::Value`, so a
    /// full-document `didChange` text is escaped directly into the output
    /// writer with no full-document `String` allocation. Wire bytes identical
    /// to [`Self::send_notification`] (the [`RpcMsg`] field order mirrors the
    /// `serde_json::Map` serialization order); the tests below pin that.
    pub fn send_notification_borrowed<P: serde::Serialize + ?Sized>(
        &mut self,
        method: &str,
        params: &P,
    ) {
        self.enqueue_serialize(&RpcMsg {
            jsonrpc: "2.0",
            id: None,
            method,
            params,
        });
    }

    /// Send a JSON-RPC request, mapping the server's internal id back to
    /// the app-allocated `app_id` when the response arrives.
    ///
    /// The `app_id` is the value that will appear in
    /// `LspEvent::Response { request_id, .. }` so the app can correlate
    /// the response with its `lsp_pending` table without knowing the
    /// server's internal numbering.
    pub fn send_request(&mut self, app_id: i64, method: &str, params: Value) {
        let id = self.next_request_id;
        self.next_request_id += 1;
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, app_id);
        }
        self.enqueue(&rpc_envelope(Some(id), method, params));
    }

    /// Gracefully shut down: send `shutdown` request, then `exit` notification,
    /// then close the child's stdin once both are written. If the child
    /// doesn't exit within [`SHUTDOWN_GRACE`], force-kill and reap it so a
    /// server that ignores `exit` cannot linger as an orphan.
    pub async fn shutdown(mut self) {
        // Use -1 as the app_id for the internal shutdown request — it won't
        // match anything in the app's pending table, which is intentional.
        self.send_request(-1, "shutdown", Value::Null);
        // We don't wait for the response here — just flush and exit.
        tracing::debug!(key = ?self.key, "sent shutdown request");
        self.send_notification("exit", Value::Null);
        // This is the only strong sender, so dropping it closes the channel:
        // the stdin task writes what is queued and then closes stdin.
        drop(self.stdin_tx);

        // Wait for the child to exit gracefully; force-kill after the grace
        // period. Both fields are `None` on the `spawn_from_io` (test) path.
        if let (Some(mut handle), Some(kill_tx)) = (self.wait_handle.take(), self.kill_tx.take()) {
            match tokio::time::timeout(SHUTDOWN_GRACE, &mut handle).await {
                Ok(_) => {} // wait task finished => child exited gracefully
                Err(_) => {
                    tracing::warn!(
                        key = ?self.key,
                        "LSP server did not exit within {SHUTDOWN_GRACE:?}; force-killing"
                    );
                    let _ = kill_tx.send(()); // signal force-kill
                    let _ = handle.await; // wait for the kill+reap to finish
                }
            }
        }
    }

    fn enqueue(&self, msg: &Value) {
        match serde_json::to_vec(msg) {
            Ok(bytes) => {
                let _ = self.stdin_tx.send(bytes);
            }
            Err(e) => {
                tracing::warn!("failed to serialize JSON-RPC message: {e}");
            }
        }
    }

    /// Like [`Self::enqueue`] but for any `Serialize` — the borrowed-frame path
    /// (see [`Self::send_notification_borrowed`]).
    fn enqueue_serialize(&self, msg: &impl serde::Serialize) {
        match serde_json::to_vec(msg) {
            Ok(bytes) => {
                let _ = self.stdin_tx.send(bytes);
            }
            Err(e) => {
                tracing::warn!("failed to serialize JSON-RPC message: {e}");
            }
        }
    }
}

/// The JSON-RPC notification frame for [`Server::send_notification_borrowed`]:
/// serialized directly from this struct instead of via a `serde_json::Value`
/// (which has no borrowed string variant, forcing a full-document copy).
///
/// Field order is deliberate: `serde_json::Map` (the Value path's backend,
/// a sorted `BTreeMap` by default) serializes a notification's keys as
/// `jsonrpc`, `method`, `params`, which is exactly this declaration order —
/// so the wire bytes match [`rpc_envelope`]'s output.
#[derive(serde::Serialize)]
struct RpcMsg<'a, P: serde::Serialize + ?Sized> {
    jsonrpc: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    method: &'a str,
    params: &'a P,
}

/// Build a JSON-RPC envelope (`Some(id)` → request, `None` → notification),
/// **moving** `params` into the object.
///
/// Deliberately not `json!({ .., "params": params })`: the macro expands a
/// non-literal interpolation to `to_value(&params)`, which re-serializes the
/// `Value` we already own — a full deep clone of the tree. That copy is paid on
/// every send, including per-save full-document `didChange` (and per keystroke
/// for servers without incremental sync): measured ~43 µs for a 3.5 MB single
/// string and ~24 ms for a 2 MB many-node payload, versus ~0 when the tree is
/// moved in.
///
/// Wire bytes are unchanged: `serde_json::Map` is the same type `json!` builds,
/// so key ordering is identical.
fn rpc_envelope(id: Option<i64>, method: &str, params: Value) -> Value {
    let mut msg = serde_json::Map::new();
    msg.insert("jsonrpc".to_string(), Value::from("2.0"));
    if let Some(id) = id {
        msg.insert("id".to_string(), Value::from(id));
    }
    msg.insert("method".to_string(), Value::from(method));
    msg.insert("params".to_string(), params);
    Value::Object(msg)
}

/// Per-server default `initializationOptions` when the user hasn't set any.
///
/// For rust-analyzer this turns the on-save flycheck into `cargo clippy` (both
/// the modern `check.command` and the legacy `checkOnSave.command` keys, for
/// version compatibility) so clippy lints surface as diagnostics while editing.
fn default_init_options(command: &str) -> Option<Value> {
    // Match on the executable's file stem so `/path/to/rust-analyzer` works too.
    let stem = std::path::Path::new(command)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(command);
    if stem == "rust-analyzer" {
        Some(json!({
            "check": { "command": "clippy" },
            "checkOnSave": { "command": "clippy" },
        }))
    } else {
        None
    }
}

/// Perform the `initialize` / `initialized` handshake over `stdin_tx` / `stdout`.
///
/// Returns (capabilities, stdout_reader) on success. The caller must hand the
/// stdout reader to the dispatch loop task.
async fn initialize_handshake(
    key: &ServerKey,
    stdin_tx: &mpsc::UnboundedSender<Vec<u8>>,
    stdout: impl AsyncRead + Unpin + Send + 'static,
    evt_tx: Sender<LspEvent>,
    pending: PendingMap,
    init_options: Option<&Value>,
) -> anyhow::Result<Value> {
    let root_uri = crate::uri::from_path(&key.root).map_err(|_| {
        anyhow::anyhow!(
            "cannot convert workspace root {:?} to file:// URI",
            key.root
        )
    })?;

    let mut params = json!({
        "processId": std::process::id(),
        "clientInfo": { "name": "hjkl", "version": env!("CARGO_PKG_VERSION") },
        "rootUri": root_uri.as_str(),
        "capabilities": {
            // Request UTF-8 byte positions; fall back to UTF-16 if the
            // server doesn't support it. Asking lets servers (like
            // rust-analyzer) skip per-line UTF-16 column conversion.
            "general": {
                "positionEncodings": ["utf-8", "utf-16"],
            },
            "textDocument": {
                "synchronization": {
                    "dynamicRegistration": false,
                    "willSave": false,
                    "willSaveWaitUntil": false,
                    // Announce didSave so the server runs its on-save flycheck
                    // (e.g. rust-analyzer's `cargo clippy`) — without this the
                    // client never sends didSave and clippy never re-runs.
                    "didSave": true,
                }
            },
            "workspace": {}
        },
    });
    // Server-specific initializationOptions (e.g. rust-analyzer clippy config).
    if let (Some(opts), Some(obj)) = (init_options, params.as_object_mut()) {
        obj.insert("initializationOptions".to_string(), opts.clone());
    }
    let init_msg = rpc_envelope(Some(0), "initialize", params);
    let bytes = serde_json::to_vec(&init_msg)?;
    stdin_tx.send(bytes).ok();

    // Read the initialize response synchronously, bounded by a timeout so a
    // silent server cannot block the dispatch loop forever.
    let mut reader = BufReader::with_capacity(256 * 1024, stdout);
    let capabilities = tokio::time::timeout(INITIALIZE_TIMEOUT, async {
        loop {
            let raw = codec::read_message(&mut reader).await?.ok_or_else(|| {
                anyhow::anyhow!("server closed stdout before initialize response")
            })?;

            let val: Value = serde_json::from_slice(&raw)?;

            // Skip server-initiated requests/notifications before the response.
            // A response has an `id` and no `method`; the `method` check matters
            // because a server-initiated *request* may legally also use id 0.
            if val.get("id").and_then(Value::as_i64) == Some(0) && val.get("method").is_none() {
                // This is our initialize response.
                if let Some(err) = val.get("error") {
                    bail!("initialize error: {err}");
                }
                let caps = val
                    .get("result")
                    .and_then(|r| r.get("capabilities"))
                    .cloned()
                    .unwrap_or(Value::Null);
                break Ok::<Value, anyhow::Error>(caps);
            }
            // Server-initiated message before our response — log and skip.
            tracing::debug!(
                key = ?key,
                "received server message before initialize response; ignoring"
            );
        }
    })
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "initialize handshake timed out after {}s",
            INITIALIZE_TIMEOUT.as_secs()
        )
    })??;

    // Send `initialized` notification.
    let init_notif = json!({
        "jsonrpc": "2.0",
        "method": "initialized",
        "params": {},
    });
    let bytes = serde_json::to_vec(&init_notif)?;
    stdin_tx.send(bytes).ok();

    tracing::info!(key = ?key, "LSP server initialized");
    let _ = evt_tx.send(LspEvent::ServerInitialized {
        key: key.clone(),
        capabilities: capabilities.clone(),
    });

    // Spawn the stdout dispatch loop with the remaining reader. It gets a
    // weak stdin sender, so server-initiated requests can be answered without
    // holding stdin open past `Server::shutdown`.
    let key_clone = key.clone();
    tokio::spawn(stdout_task(
        reader,
        key_clone,
        evt_tx,
        pending,
        stdin_tx.downgrade(),
    ));

    Ok(capabilities)
}

/// Spawn a `Server` whose I/O comes from arbitrary `AsyncRead`/`AsyncWrite`
/// streams rather than a real child process. Used in integration tests.
pub async fn spawn_from_io<R, W>(
    key: ServerKey,
    stdin_writer: W,
    stdout_reader: R,
    evt_tx: Sender<LspEvent>,
) -> anyhow::Result<Server>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (stdin_tx, stdin_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(stdin_task(stdin_rx, stdin_writer));

    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    let capabilities = initialize_handshake(
        &key,
        &stdin_tx,
        stdout_reader,
        evt_tx,
        pending.clone(),
        None,
    )
    .await?;

    Ok(Server {
        key,
        capabilities,
        stdin_tx,
        next_request_id: 1,
        pending,
        kill_tx: None,
        wait_handle: None,
        exited: Arc::new(AtomicBool::new(false)),
    })
}

/// Task: drain `rx`, write each chunk as a framed message to `stdin`, and
/// close `stdin` once every sender is gone.
async fn stdin_task<W: AsyncWrite + Unpin>(mut rx: mpsc::UnboundedReceiver<Vec<u8>>, mut w: W) {
    while let Some(bytes) = rx.recv().await {
        if let Err(e) = codec::write_message(&mut w, &bytes).await {
            tracing::debug!("LSP stdin write error: {e}");
            break;
        }
    }
    // A server that reads to the end of its input waits for this. A child's
    // pipe closes on drop, but half of a split stream only on shutdown. A
    // failure leaves nothing to do: the writer is dropped next.
    let _ = w.shutdown().await;
}

/// Task: read framed messages from `stdout`, dispatch to `evt_tx`.
///
/// `stdin_tx` is used to answer server-initiated requests so servers that
/// block on them (e.g. rust-analyzer) don't deadlock. Once the server is shut
/// down nothing is answered.
async fn stdout_task<R: AsyncRead + Unpin>(
    mut reader: BufReader<R>,
    key: ServerKey,
    evt_tx: Sender<LspEvent>,
    pending: PendingMap,
    stdin_tx: mpsc::WeakUnboundedSender<Vec<u8>>,
) {
    loop {
        let raw = match codec::read_message(&mut reader).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                tracing::debug!(key = ?key, "LSP stdout closed (clean EOF)");
                break;
            }
            Err(e) => {
                tracing::warn!(key = ?key, "LSP stdout read error: {e}");
                break;
            }
        };

        let val: Value = match serde_json::from_slice(&raw) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(key = ?key, "LSP: failed to parse JSON frame: {e}");
                continue;
            }
        };

        dispatch_message(&key, &val, &evt_tx, &pending, &stdin_tx);
    }
}

/// Dispatch a decoded JSON-RPC value as a response, a server-initiated
/// request (auto-answered via `stdin_tx`), or a notification.
fn dispatch_message(
    key: &ServerKey,
    val: &Value,
    evt_tx: &Sender<LspEvent>,
    pending: &PendingMap,
    stdin_tx: &mpsc::WeakUnboundedSender<Vec<u8>>,
) {
    let has_id = val.get("id").is_some();
    let has_method = val.get("method").is_some();

    if has_id && !has_method {
        // Response to one of our requests.
        let Some(jsonrpc_id) = val.get("id").and_then(Value::as_i64) else {
            tracing::warn!(key = ?key, "LSP response with non-integer id; ignoring");
            return;
        };
        // Map the JSON-RPC id back to the app-allocated request id.
        // If the id is not found (e.g. the internal shutdown request uses -1),
        // drop the response silently.
        let Some(app_id) = pending.lock().ok().and_then(|mut m| m.remove(&jsonrpc_id)) else {
            tracing::debug!(key = ?key, jsonrpc_id, "LSP response for unknown id; ignoring");
            return;
        };
        let result = if let Some(err) = val.get("error") {
            let code = err.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
                .to_string();
            Err(RpcError { code, message })
        } else {
            Ok(val.get("result").cloned().unwrap_or(Value::Null))
        };
        let _ = evt_tx.send(LspEvent::Response {
            request_id: app_id,
            result,
        });
    } else if has_method {
        if has_id {
            // Server-initiated request (e.g. workspace/configuration). Every
            // request MUST get a response echoing the same id — servers like
            // rust-analyzer block waiting for one.
            let id = val.get("id").cloned().unwrap_or(Value::Null);
            let method = val
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("<unknown>");
            match method {
                "workspace/configuration" => {
                    // One `null` per requested item — "no configuration".
                    let count = val
                        .get("params")
                        .and_then(|p| p.get("items"))
                        .and_then(Value::as_array)
                        .map_or(0, |a| a.len());
                    send_response(stdin_tx, id, Value::Array(vec![Value::Null; count]));
                }
                "client/registerCapability"
                | "client/unregisterCapability"
                | "window/workDoneProgress/create" => {
                    send_response(stdin_tx, id, Value::Null);
                }
                "workspace/applyEdit" => {
                    // We deliberately do NOT apply edits from the I/O task.
                    send_response(stdin_tx, id, json!({ "applied": false }));
                }
                _ => {
                    send_error_response(stdin_tx, id, -32601, "method not supported");
                }
            }
            tracing::debug!(key = ?key, method, "LSP server-initiated request auto-answered");
        } else {
            // Push notification (e.g. textDocument/publishDiagnostics).
            let method = val
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("<unknown>")
                .to_string();
            let params = val.get("params").cloned().unwrap_or(Value::Null);
            tracing::debug!(key = ?key, method, "LSP notification received");
            let _ = evt_tx.send(LspEvent::Notification {
                key: key.clone(),
                method,
                params,
            });
        }
    } else {
        tracing::warn!(key = ?key, "LSP: unrecognized message shape; ignoring");
    }
}

/// Enqueue a JSON-RPC success response (used to answer server-initiated
/// requests from the stdout dispatch task).
fn send_response(stdin_tx: &mpsc::WeakUnboundedSender<Vec<u8>>, id: Value, result: Value) {
    // Map inserts rather than `json!` so `id`/`result` move in — see `rpc_envelope`.
    let mut msg = serde_json::Map::new();
    msg.insert("jsonrpc".to_string(), Value::from("2.0"));
    msg.insert("id".to_string(), id);
    msg.insert("result".to_string(), result);
    send_reply(stdin_tx, msg);
}

/// Enqueue a JSON-RPC error response (used to answer server-initiated
/// requests for methods we don't support).
fn send_error_response(
    stdin_tx: &mpsc::WeakUnboundedSender<Vec<u8>>,
    id: Value,
    code: i64,
    message: &str,
) {
    let mut msg = serde_json::Map::new();
    msg.insert("jsonrpc".to_string(), Value::from("2.0"));
    msg.insert("id".to_string(), id);
    msg.insert(
        "error".to_string(),
        json!({ "code": code, "message": message }),
    );
    send_reply(stdin_tx, msg);
}

/// Enqueue a reply to the server, unless its stdin is closing.
fn send_reply(stdin_tx: &mpsc::WeakUnboundedSender<Vec<u8>>, msg: serde_json::Map<String, Value>) {
    if let Some(stdin_tx) = stdin_tx.upgrade()
        && let Ok(bytes) = serde_json::to_vec(&Value::Object(msg))
    {
        let _ = stdin_tx.send(bytes);
    }
}

/// Task: read stderr lines and log them as warnings.
///
/// Each read is capped so a server spewing an endless line with no newline
/// cannot grow the buffer without bound (overlong lines are logged in
/// chunks), and non-UTF-8 output is logged lossily instead of killing the
/// logger task.
async fn stderr_task<R: tokio::io::AsyncRead + Unpin>(stderr: R, lang: String) {
    use tokio::io::{
        AsyncBufReadExt,
        AsyncReadExt,
        BufReader,
    };
    const MAX_LINE_BYTES: u64 = 8 * 1024;
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = {
            let mut limited = (&mut reader).take(MAX_LINE_BYTES);
            match limited.read_until(b'\n', &mut buf).await {
                Ok(n) => n,
                Err(e) => {
                    tracing::debug!(lang, "LSP stderr read error: {e}");
                    break;
                }
            }
        };
        if n == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buf);
        let trimmed = text.trim_end();
        if !trimmed.is_empty() {
            tracing::warn!(lang, "LSP stderr: {trimmed}");
        }
    }
}

/// Spawn a wait task that emits `ServerExited` when the child exits, setting
/// `exited` first.
///
/// Returns a oneshot sender that force-kills the child when fired (used by
/// `Server::shutdown` after the grace period) and the task's join handle so
/// shutdown can await the kill+reap.
fn spawn_wait_task(
    mut child: Child,
    key: ServerKey,
    evt_tx: Sender<LspEvent>,
    exited: Arc<AtomicBool>,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
) {
    let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        tokio::select! {
            res = child.wait() => {
                match res {
                    Ok(status) => {
                        tracing::info!(key = ?key, ?status, "LSP server exited");
                        exited.store(true, Ordering::Release);
                        let _ = evt_tx.send(LspEvent::ServerExited { key, status });
                    }
                    Err(e) => {
                        tracing::warn!(key = ?key, "error waiting for LSP server: {e}");
                    }
                }
            }
            _ = kill_rx => {
                let _ = child.start_kill();
                match child.wait().await {
                    Ok(status) => {
                        tracing::info!(key = ?key, ?status, "LSP server force-killed on shutdown");
                        exited.store(true, Ordering::Release);
                        let _ = evt_tx.send(LspEvent::ServerExited { key, status });
                    }
                    Err(e) => {
                        tracing::warn!(key = ?key, "error waiting for force-killed LSP server: {e}");
                    }
                }
            }
        }
    });
    (kill_tx, handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The move-in envelope must be indistinguishable from the old
    /// `json!({ .., "params": params })` shape — same `Value`, and (since
    /// `serde_json::Map` ordering is the same either way) the same wire bytes.
    #[test]
    fn rpc_envelope_matches_json_macro_shape() {
        let params = json!({
            "textDocument": { "uri": "file:///tmp/a.rs", "version": 3 },
            "contentChanges": [{ "text": "fn main() {}\n" }],
        });

        let notif = rpc_envelope(None, "textDocument/didChange", params.clone());
        let notif_old = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": params,
        });
        assert_eq!(notif, notif_old);
        assert_eq!(
            serde_json::to_vec(&notif).unwrap(),
            serde_json::to_vec(&notif_old).unwrap(),
            "wire bytes must be identical (key order included)"
        );
        assert_eq!(
            notif["params"]["contentChanges"][0]["text"],
            "fn main() {}\n"
        );
        assert!(notif.get("id").is_none(), "notifications carry no id");

        let req = rpc_envelope(Some(7), "textDocument/definition", params.clone());
        let req_old = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "textDocument/definition",
            "params": params,
        });
        assert_eq!(req, req_old);
        assert_eq!(
            serde_json::to_vec(&req).unwrap(),
            serde_json::to_vec(&req_old).unwrap()
        );

        // Null params (used by `shutdown`/`exit`) still serialize as `null`.
        let null_params = rpc_envelope(None, "exit", Value::Null);
        assert_eq!(
            null_params,
            json!({ "jsonrpc": "2.0", "method": "exit", "params": null })
        );
    }

    /// The borrowed notification frame ([`RpcMsg`], as
    /// [`Server::send_notification_borrowed`] builds it) must be
    /// byte-identical to the Value frame for the same params — including a
    /// full-document `didChange` with multi-byte chars, escapes and newlines.
    #[test]
    fn borrowed_frame_matches_value_frame_bytes() {
        use crate::params;

        let uri = "file:///tmp/a.rs";
        let text = "fn main() {\n    println!(\"héllo — \\u{1F600}\\t\");\n}\n";

        let notif = rpc_envelope(
            None,
            "textDocument/didChange",
            params::did_change_full(uri, 3, text.to_string()),
        );
        let value_bytes = serde_json::to_vec(&notif).unwrap();

        let borrowed_params = params::did_change_full_borrowed(uri, 3, text);
        let msg = RpcMsg {
            jsonrpc: "2.0",
            id: None,
            method: "textDocument/didChange",
            params: &borrowed_params,
        };
        let borrowed_bytes = serde_json::to_vec(&msg).unwrap();

        assert_eq!(
            borrowed_bytes, value_bytes,
            "borrowed frame must be byte-identical to the Value frame"
        );
        // And it decodes to the same JSON shape.
        let borrowed_val: Value = serde_json::from_slice(&borrowed_bytes).unwrap();
        assert_eq!(borrowed_val, notif);
        assert!(
            borrowed_val.get("id").is_none(),
            "notifications carry no id"
        );
    }
}
