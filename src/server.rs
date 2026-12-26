use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::broadcast;
use tokio::time::{sleep, Duration};

use crate::bridge::BridgeHub;
use crate::config::AppConfig;
use crate::error::{CineCapError, Result};
use crate::recorder::RecorderManager;
use crate::types::{
    BridgeEventRequest, BridgeRegisterRequest, CameraShotRequest, CinematicRecordRequest,
    CinematicRecordResult, ConcatRequest, FrameRequest, RecordingRequest, ReplaySaveRequest,
    ReplayStartRequest, SpeedRequest, TrimRequest,
};

#[derive(Clone)]
pub struct AppState {
    pub recorder: Arc<RecorderManager>,
    pub bridge: Arc<BridgeHub>,
    pub events: broadcast::Sender<serde_json::Value>,
    pub auth_token: Option<String>,
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        let (events, _) = broadcast::channel(64);
        let auth_token = config.auth_token.clone().filter(|s| !s.trim().is_empty());
        Self {
            recorder: Arc::new(RecorderManager::new(config, events.clone())),
            bridge: Arc::new(BridgeHub::new(events.clone())),
            events,
            auth_token,
        }
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/doctor", get(doctor))
        .route("/api/v1/targets", get(targets))
        .route("/api/v1/audio", get(audio_devices))
        .route("/api/v1/encoders", get(encoders))
        .route("/api/v1/status", get(status))
        .route("/api/v1/record/start", post(start_recording))
        .route("/api/v1/record/stop", post(stop_recording))
        .route("/api/v1/frame", post(capture_frame))
        .route("/api/v1/replay/start", post(start_replay))
        .route("/api/v1/replay/save", post(save_replay))
        .route("/api/v1/replay/stop", post(stop_replay))
        .route("/api/v1/clips/trim", post(trim_clip))
        .route("/api/v1/clips/concat", post(concat_clips))
        .route("/api/v1/clips/speed", post(change_speed))
        .route("/api/v1/recordings", get(list_recordings))
        .route("/api/v1/bridge/register", post(bridge_register))
        .route("/api/v1/bridge/poll", get(bridge_poll))
        .route("/api/v1/bridge/event", post(bridge_event))
        .route("/api/v1/bridge/clients", get(bridge_clients))
        .route("/api/v1/camera/shot", post(camera_shot))
        .route("/api/v1/camera/cinematic-record", post(cinematic_record))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

pub async fn run_server(config: AppConfig) -> Result<()> {
    let addr: SocketAddr = format!("{}:{}", config.host, config.port)
        .parse()
        .map_err(|e| CineCapError::InvalidInput(format!("Invalid bind address: {e}")))?;
    let state = AppState::new(config);
    let app = build_router(state);
    tracing::info!("cinecap REST/WebSocket server listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("Shutting down cinecap server...");
}

fn check_auth(state: &AppState, headers: &HeaderMap) -> ResponseResult<()> {
    let Some(expected) = state.auth_token.as_deref() else {
        return Ok(());
    };
    let supplied = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if supplied == Some(expected) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Missing or invalid Bearer token." })),
        ))
    }
}

type ResponseResult<T> = std::result::Result<T, (StatusCode, Json<serde_json::Value>)>;

fn map_err(err: CineCapError) -> (StatusCode, Json<serde_json::Value>) {
    (
        err.status_code(),
        Json(serde_json::json!({ "error": err.to_string() })),
    )
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let clients = state.bridge.list_clients().await.len();
    Json(serde_json::json!({
        "ok": true,
        "name": "cinecap",
        "version": env!("CARGO_PKG_VERSION"),
        "bridge_clients": clients,
    }))
}

async fn doctor(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.recorder.doctor()))
}

async fn targets(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state.recorder.list_targets().map(Json).map_err(map_err)
}

async fn audio_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.recorder.list_audio()))
}

async fn encoders(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.recorder.list_encoders()))
}

async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.recorder.status().await))
}

async fn start_recording(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<RecordingRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .start_recording(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn stop_recording(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .stop_recording()
        .await
        .map(Json)
        .map_err(map_err)
}

#[derive(Deserialize)]
struct FrameQuery {
    #[serde(default)]
    raw: bool,
}

async fn capture_frame(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<FrameQuery>,
    Json(mut req): Json<FrameRequest>,
) -> ResponseResult<Response> {
    check_auth(&state, &headers)?;
    if query.raw {
        req.include_base64 = false;
    }
    let res = state.recorder.capture_frame(req).await.map_err(map_err)?;
    if query.raw {
        let bytes = tokio::fs::read(&res.output_path)
            .await
            .map_err(|e| map_err(CineCapError::Io(e)))?;
        return Ok((
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, res.mime_type)],
            bytes,
        )
            .into_response());
    }
    Ok(Json(res).into_response())
}

async fn start_replay(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ReplayStartRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .start_replay(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn save_replay(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ReplaySaveRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .save_replay(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn stop_replay(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    let clean = state.recorder.stop_replay().await.map_err(map_err)?;
    Ok(Json(
        serde_json::json!({ "stopped": true, "clean_exit": clean }),
    ))
}

async fn trim_clip(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<TrimRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .trim_clip(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn concat_clips(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ConcatRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .concat_clips(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn change_speed(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SpeedRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .change_speed(req)
        .await
        .map(Json)
        .map_err(map_err)
}

async fn list_recordings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state
        .recorder
        .list_recordings()
        .await
        .map(Json)
        .map_err(map_err)
}

async fn bridge_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<BridgeRegisterRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.bridge.register(req).await))
}

#[derive(Deserialize)]
struct PollQuery {
    client_id: String,
}

async fn bridge_poll(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PollQuery>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    let commands = state.bridge.poll_commands(&query.client_id).await;
    Ok(Json(serde_json::json!({ "commands": commands })))
}

async fn bridge_event(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<BridgeEventRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    state.bridge.handle_event(req).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn bridge_clients(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    Ok(Json(state.bridge.list_clients().await))
}

async fn camera_shot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CameraShotRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    let (client_id, command, _rx) = state.bridge.enqueue_shot(req).await.map_err(map_err)?;
    Ok(Json(serde_json::json!({
        "client_id": client_id,
        "command": command,
    })))
}

async fn cinematic_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CinematicRecordRequest>,
) -> ResponseResult<impl IntoResponse> {
    check_auth(&state, &headers)?;
    let result = execute_cinematic_record(&state, req)
        .await
        .map_err(map_err)?;
    Ok(Json(result))
}

pub async fn execute_cinematic_record(
    state: &AppState,
    req: CinematicRecordRequest,
) -> Result<CinematicRecordResult> {
    // Ensure a bridge client exists before starting recording.
    let clients = state.bridge.list_clients().await;
    if clients.is_empty() {
        return Err(CineCapError::BridgeDisconnected(
            ". Start the CineCap Bridge plugin in Roblox Studio before running cinematic record."
                .to_string(),
        ));
    }

    let _started = state.recorder.start_recording(req.recording).await?;
    if req.pre_roll_secs > 0.0 {
        sleep(Duration::from_secs_f64(req.pre_roll_secs.clamp(0.0, 10.0))).await;
    }

    let enqueue = state.bridge.enqueue_shot(req.shot).await;
    let (client_id, cmd, rx) = match enqueue {
        Ok(v) => v,
        Err(e) => {
            let _ = state.recorder.stop_recording().await;
            return Err(e);
        }
    };

    let shot_completed = state
        .bridge
        .wait_for_completion(&cmd.command_id, rx, req.max_wait_secs)
        .await;

    if req.post_roll_secs > 0.0 {
        sleep(Duration::from_secs_f64(req.post_roll_secs.clamp(0.0, 10.0))).await;
    }
    let recording = state.recorder.stop_recording().await?;

    Ok(CinematicRecordResult {
        command_id: cmd.command_id,
        client_id,
        shot_completed,
        recording,
    })
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: AppState) {
    let mut rx = state.events.subscribe();
    let (mut sender, mut receiver) = socket.split();

    let send_task = tokio::spawn(async move {
        while let Ok(event) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&event) {
                if sender.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }
    send_task.abort();
}
