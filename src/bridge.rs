use std::collections::{HashMap, VecDeque};

use chrono::Utc;
use tokio::sync::{broadcast, oneshot, Mutex};
use tokio::time::{timeout, Duration};
use uuid::Uuid;

use crate::error::{CineCapError, Result};
use crate::types::{
    BridgeClientInfo, BridgeEventRequest, BridgeRegisterRequest, CameraShotCommand,
    CameraShotRequest,
};

struct BridgeState {
    clients: HashMap<String, BridgeClientInfo>,
    queues: HashMap<String, VecDeque<CameraShotCommand>>,
    pending_completions: HashMap<String, oneshot::Sender<serde_json::Value>>,
}

/// Hub connecting external camera plugins (e.g., Roblox Studio Luau plugin) to cinecap.
pub struct BridgeHub {
    state: Mutex<BridgeState>,
    events: broadcast::Sender<serde_json::Value>,
}

impl BridgeHub {
    pub fn new(events: broadcast::Sender<serde_json::Value>) -> Self {
        Self {
            state: Mutex::new(BridgeState {
                clients: HashMap::new(),
                queues: HashMap::new(),
                pending_completions: HashMap::new(),
            }),
            events,
        }
    }

    pub async fn register(&self, req: BridgeRegisterRequest) -> BridgeClientInfo {
        let client_id = req
            .client_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..12].to_string());
        let info = BridgeClientInfo {
            client_id: client_id.clone(),
            app: req.app,
            name: req.name.unwrap_or_else(|| "Studio Client".to_string()),
            version: req.version.unwrap_or_else(|| "0.1.0".to_string()),
            capabilities: req.capabilities,
            last_seen_at: Utc::now(),
            last_camera: None,
        };
        let mut st = self.state.lock().await;
        st.clients.insert(client_id.clone(), info.clone());
        st.queues.entry(client_id).or_default();
        let _ = self.events.send(serde_json::json!({
            "type": "bridge_connected",
            "client": info,
        }));
        info
    }

    pub async fn list_clients(&self) -> Vec<BridgeClientInfo> {
        let st = self.state.lock().await;
        let mut clients: Vec<_> = st.clients.values().cloned().collect();
        clients.sort_by_key(|a| std::cmp::Reverse(a.last_seen_at));
        clients
    }

    pub async fn poll_commands(&self, client_id: &str) -> Vec<CameraShotCommand> {
        let mut st = self.state.lock().await;
        if let Some(client) = st.clients.get_mut(client_id) {
            client.last_seen_at = Utc::now();
        }
        let queue = st.queues.entry(client_id.to_string()).or_default();
        queue.drain(..).collect()
    }

    pub async fn enqueue_shot(
        &self,
        req: CameraShotRequest,
    ) -> Result<(
        String,
        CameraShotCommand,
        oneshot::Receiver<serde_json::Value>,
    )> {
        let mut st = self.state.lock().await;
        let client_id = if let Some(cid) = req.client_id.filter(|s| !s.trim().is_empty()) {
            if !st.clients.contains_key(&cid) {
                return Err(CineCapError::BridgeDisconnected(format!(
                    " (client '{cid}' is not registered)."
                )));
            }
            cid
        } else {
            st.clients
                .values()
                .max_by_key(|c| c.last_seen_at)
                .map(|c| c.client_id.clone())
                .ok_or_else(|| {
                    CineCapError::BridgeDisconnected(
                        ". Enable the CineCap Bridge plugin inside Roblox Studio (or connect another camera plugin).".to_string(),
                    )
                })?
        };

        let command_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let cmd = CameraShotCommand {
            command_id: command_id.clone(),
            action: req.action,
            params: req.params,
            created_at: Utc::now(),
        };
        let (tx, rx) = oneshot::channel();
        st.queues
            .entry(client_id.clone())
            .or_default()
            .push_back(cmd.clone());
        st.pending_completions.insert(command_id, tx);

        let _ = self.events.send(serde_json::json!({
            "type": "camera_command_queued",
            "client_id": client_id,
            "command": cmd,
        }));

        Ok((client_id, cmd, rx))
    }

    pub async fn handle_event(&self, req: BridgeEventRequest) {
        let mut st = self.state.lock().await;
        if let Some(client) = st.clients.get_mut(&req.client_id) {
            client.last_seen_at = Utc::now();
            if req.event == "camera_state" {
                client.last_camera = Some(req.data.clone());
            }
        }
        if matches!(
            req.event.as_str(),
            "shot_completed" | "shot_failed" | "command_ack"
        ) {
            if let Some(ref cid) = req.command_id {
                if let Some(tx) = st.pending_completions.remove(cid) {
                    let _ = tx.send(req.data.clone());
                }
            }
        }
        let _ = self.events.send(serde_json::json!({
            "type": "bridge_event",
            "client_id": req.client_id,
            "event": req.event,
            "command_id": req.command_id,
            "data": req.data,
        }));
    }

    pub async fn wait_for_completion(
        &self,
        command_id: &str,
        rx: oneshot::Receiver<serde_json::Value>,
        max_wait_secs: f64,
    ) -> bool {
        let dur = Duration::from_secs_f64(max_wait_secs.clamp(0.5, 300.0));
        match timeout(dur, rx).await {
            Ok(Ok(_)) => true,
            _ => {
                self.state
                    .lock()
                    .await
                    .pending_completions
                    .remove(command_id);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn registers_queues_polls_and_completes_shot() {
        let (tx, _rx) = broadcast::channel(16);
        let hub = BridgeHub::new(tx);
        let client = hub
            .register(BridgeRegisterRequest {
                client_id: Some("studio-1".into()),
                app: "roblox-studio".into(),
                name: Some("Edit Mode".into()),
                version: Some("0.1.0".into()),
                capabilities: vec!["orbit".into(), "dolly".into()],
            })
            .await;
        assert_eq!(client.client_id, "studio-1");

        let (target_id, cmd, done_rx) = hub
            .enqueue_shot(CameraShotRequest {
                client_id: None,
                action: "orbit".into(),
                params: serde_json::json!({"duration": 2.0}),
            })
            .await
            .unwrap();
        assert_eq!(target_id, "studio-1");

        let polled = hub.poll_commands("studio-1").await;
        assert_eq!(polled.len(), 1);
        assert_eq!(polled[0].command_id, cmd.command_id);

        hub.handle_event(BridgeEventRequest {
            client_id: "studio-1".into(),
            event: "shot_completed".into(),
            command_id: Some(cmd.command_id.clone()),
            data: serde_json::json!({"ok": true}),
        })
        .await;

        assert!(hub.wait_for_completion(&cmd.command_id, done_rx, 1.0).await);
    }
}
