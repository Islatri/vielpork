use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;

use crate::base::enums::TaskState;
use crate::base::structs::DownloadProgress;
use crate::error::Result;

/// Version written into `downloading.json`.
///
/// Missing `version` fields (legacy state files) deserialize as `0` and are
/// still accepted. Readers reject versions newer than this constant.
pub const CURRENT_STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistentState {
    /// Format version; `0` means a legacy file written before versioning.
    #[serde(default)]
    pub version: u32,
    pub tasks: Vec<TaskStateRecord>,
}

impl PersistentState {
    pub fn new(tasks: Vec<TaskStateRecord>) -> Self {
        Self {
            version: CURRENT_STATE_VERSION,
            tasks,
        }
    }

    /// Parse and validate a persisted state document.
    pub fn from_json(contents: &str) -> Result<Self> {
        let state: Self = serde_json::from_str(contents)?;
        if state.version > CURRENT_STATE_VERSION {
            return Err(format!(
                "Unsupported download state version {} (maximum supported: {})",
                state.version, CURRENT_STATE_VERSION
            )
            .into());
        }
        Ok(state)
    }

    /// Serialize the state document written to `downloading.json`.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStateRecord {
    pub id: u32,
    pub url: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub file_path: PathBuf,
    pub state: TaskState,
}

#[derive(Debug, Clone)]
pub struct DownloadTask {
    pub id: u32,
    pub url: String,
    handle: Arc<Mutex<Option<JoinHandle<()>>>>,
    cancel_token: tokio_util::sync::CancellationToken,
    pub state: Arc<RwLock<TaskState>>,
    pub progress: Arc<Mutex<DownloadProgress>>,
    pub file_path: PathBuf,
    pub total_size: u64,
}

impl DownloadTask {
    pub fn new(id: u32, url: String, file_path: PathBuf, total_size: u64) -> Self {
        Self {
            id,
            url,
            handle: Arc::new(Mutex::new(None)),
            cancel_token: tokio_util::sync::CancellationToken::new(),
            state: Arc::new(RwLock::new(TaskState::default())),
            progress: Arc::new(Mutex::new(DownloadProgress {
                bytes_downloaded: 0,
                total_bytes: total_size,
                progress_percentage: 0.0,
                rate: 0.0,
                remaining_time: std::time::Duration::from_secs(0),
            })),
            file_path,
            total_size,
        }
    }
    pub async fn transition_state(&self, new_state: TaskState) -> Result<()> {
        let mut current = self.state.write().await;

        if *current == TaskState::Canceled {
            return Ok(());
        }

        let valid = matches!(
            (*current, new_state),
            (TaskState::Paused, TaskState::Downloading)
                | (TaskState::Paused, TaskState::Paused)
                | (TaskState::Paused, TaskState::Pending)
                | (TaskState::Pending, TaskState::Paused)
                | (TaskState::Pending, TaskState::Downloading)
                | (TaskState::Downloading, TaskState::Paused)
                | (TaskState::Downloading, TaskState::Completed)
                | (TaskState::Failed, _)
                | (_, TaskState::Failed)
                | (_, TaskState::Canceled)
        );

        if valid {
            *current = new_state;
            Ok(())
        } else {
            Err(format!("Cannot transition from {:?} to {:?}", *current, new_state).into())
        }
    }

    pub async fn start(&self) -> Result<()> {
        self.transition_state(TaskState::Downloading).await
    }

    pub async fn pause(&self) -> Result<()> {
        self.transition_state(TaskState::Paused).await
    }

    pub async fn resume(&self) -> Result<()> {
        self.transition_state(TaskState::Pending).await
    }

    pub async fn cancel(&self) -> Result<()> {
        self.cancel_token.cancel();
        if let Some(handle) = self.handle.lock().await.take() {
            handle.abort();
        }
        self.transition_state(TaskState::Canceled).await
    }
    pub fn task_id(&self) -> u32 {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::enums::TaskState;

    fn sample() -> PersistentState {
        PersistentState::new(vec![TaskStateRecord {
            id: 42,
            url: "https://example.com/文件.bin".to_string(),
            downloaded_bytes: 7,
            total_bytes: 11,
            file_path: PathBuf::from("downloads/文件.bin"),
            state: TaskState::Paused,
        }])
    }

    #[test]
    fn state_round_trip_is_lossless() {
        let state = sample();
        let json = state.to_json().unwrap();
        let parsed = PersistentState::from_json(&json).unwrap();
        assert_eq!(state, parsed);
        assert_eq!(parsed.version, CURRENT_STATE_VERSION);
    }

    #[test]
    fn legacy_state_without_version_is_accepted() {
        let legacy = r#"{"tasks":[{"id":1,"url":"https://example.com/a","downloaded_bytes":1,"total_bytes":2,"file_path":"a","state":"Pending"}]}"#;
        let parsed = PersistentState::from_json(legacy).unwrap();
        assert_eq!(parsed.version, 0);
        assert_eq!(parsed.tasks.len(), 1);
        assert_eq!(parsed.tasks[0].state, TaskState::Pending);
    }

    #[test]
    fn newer_state_version_is_rejected() {
        let json = format!(r#"{{"version":{},"tasks":[]}}"#, CURRENT_STATE_VERSION + 1);
        let err = PersistentState::from_json(&json).unwrap_err();
        assert!(
            err.to_string()
                .contains("Unsupported download state version")
        );
    }

    #[test]
    fn malformed_state_is_rejected() {
        assert!(PersistentState::from_json("not json").is_err());
        assert!(PersistentState::from_json(r#"{"version":1}"#).is_err());
    }
}
