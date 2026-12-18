use crate::base::enums::{DownloadResult, OperationType, ProgressEvent};
use crate::base::structs::DownloadProgress;
use crate::base::traits::{ProgressReporter, ResultReporter};
use crate::error::Result;
use async_trait::async_trait;

#[derive(Debug, Clone)]
pub struct ReporterBoardcastMpsc {
    inner_tx: tokio::sync::broadcast::Sender<ProgressEvent>,
    buffer_size: usize,
}
impl ReporterBoardcastMpsc {
    pub fn new(buffer_size: usize) -> Self {
        // tokio's channels panic on a zero capacity; treat 0 as the smallest
        // usable buffer instead of making an untrusted config crash the caller.
        let buffer_size = buffer_size.max(1);
        let (inner_tx, _) = tokio::sync::broadcast::channel(buffer_size);
        Self {
            inner_tx,
            buffer_size,
        }
    }

    pub fn subscribe_mpsc(&self) -> tokio::sync::mpsc::Receiver<ProgressEvent> {
        let (tx, rx) = tokio::sync::mpsc::channel(self.buffer_size);
        let mut inner_rx = self.inner_tx.subscribe();

        tokio::spawn(async move {
            loop {
                match inner_rx.recv().await {
                    Ok(event) => {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        rx
    }

    // 发送事件的方法
    pub async fn send(&self, event: ProgressEvent) -> Result<usize> {
        // `broadcast::Sender::send` reports an error when nobody is listening.
        // A reporter without subscribers is still valid, so treat that as a
        // successful no-op rather than failing the download.
        let _ = self.inner_tx.send(event);
        Ok(self.inner_tx.receiver_count())
    }

    // 创建新订阅者
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<ProgressEvent> {
        self.inner_tx.subscribe()
    }
}

#[async_trait]
impl ProgressReporter for ReporterBoardcastMpsc {
    async fn start_task(&self, task_id: u32, total: u64) -> Result<()> {
        self.send(ProgressEvent::Start { task_id, total }).await?;
        Ok(())
    }

    async fn update_progress(&self, task_id: u32, progress: &DownloadProgress) -> Result<()> {
        self.send(ProgressEvent::Update {
            task_id,
            progress: progress.clone(),
        })
        .await?;
        Ok(())
    }

    async fn finish_task(&self, task_id: u32, finish: DownloadResult) -> Result<()> {
        self.send(ProgressEvent::Finish { task_id, finish }).await?;
        Ok(())
    }
}

#[async_trait]
impl ResultReporter for ReporterBoardcastMpsc {
    async fn operation_result(
        &self,
        operation: OperationType,
        task_id: u32,
        code: u32,
        message: String,
    ) -> Result<()> {
        self.send(ProgressEvent::OperationResult {
            operation,
            task_id,
            code,
            message,
        })
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn zero_buffer_size_does_not_panic() {
        let reporter = ReporterBoardcastMpsc::new(0);
        reporter
            .start_task(1, 10)
            .await
            .expect("sending without subscribers is allowed");
    }

    #[tokio::test]
    async fn subscriber_receives_events_and_stream_ends_when_reporter_drops() {
        let reporter = ReporterBoardcastMpsc::new(8);
        let mut rx = reporter.subscribe_mpsc();

        reporter.start_task(1, 10).await.unwrap();
        match rx.recv().await {
            Some(ProgressEvent::Start { task_id, total }) => {
                assert_eq!(task_id, 1);
                assert_eq!(total, 10);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        drop(reporter);
        let closed = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
        assert!(
            matches!(closed, Ok(None)),
            "stream should close: {closed:?}"
        );
    }
}
