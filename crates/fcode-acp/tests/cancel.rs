// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Cooperative cancellation through the real v1/v2 server loops.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_client_protocol::Channel;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    CancelNotification, ContentBlock, InitializeRequest, NewSessionRequest, PromptRequest,
    StopReason, TextContent,
};
use agent_client_protocol::v1::{ConnectionTo, schema};
use agent_client_protocol::{Agent, Client, Error};
use fcode_acp::{PromptContext, PromptExecutor, PromptReply, Stop};

struct BlockingExecutor {
    started: Arc<AtomicBool>,
    cleanup: Duration,
}

impl PromptExecutor for BlockingExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, fcode_acp::ExecutorError> {
        self.started.store(true, Ordering::SeqCst);
        for _ in 0..600 {
            if context.cancel.is_cancelled() {
                std::thread::sleep(self.cleanup);
                return Ok(PromptReply {
                    text: String::new(),
                    stop: Stop::Cancelled,
                });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(PromptReply {
            text: "late answer".to_string(),
            stop: Stop::EndTurn,
        })
    }
}

#[tokio::test]
async fn v1_session_cancel_stops_a_running_executor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started = Arc::new(AtomicBool::new(false));
    let (client_transport, server_transport) = Channel::duplex();
    let started_server = Arc::clone(&started);
    let server = tokio::spawn(async move {
        fcode_acp::v1::serve_with_transport(
            server_transport,
            Arc::new(BlockingExecutor {
                started: started_server,
                cleanup: Duration::from_millis(200),
            }),
        )
        .await
    });

    let started_client = Arc::clone(&started);
    Client
        .v1()
        .name("cancel-test")
        .connect_with(client_transport, async move |cx: ConnectionTo<Agent>| {
            cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let new = cx
                .send_request(NewSessionRequest::new(dir.path()))
                .block_task()
                .await?;
            let prompt = cx
                .send_request(PromptRequest::new(
                    new.session_id.clone(),
                    vec![ContentBlock::Text(TextContent::new("slow prompt"))],
                ))
                .block_task();
            let cancel = async {
                while !started_client.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                // A second foreground prompt is rejected while the first runs.
                let second = cx
                    .send_request(PromptRequest::new(
                        new.session_id.clone(),
                        vec![ContentBlock::Text(TextContent::new("overlap"))],
                    ))
                    .block_task()
                    .await;
                assert!(second.is_err(), "overlapping prompt must fail closed");
                cx.send_notification(CancelNotification::new(new.session_id.clone()))?;
                Ok::<(), Error>(())
            };
            let (response, ()) = tokio::try_join!(prompt, cancel)?;
            assert_eq!(response.stop_reason, StopReason::Cancelled);
            // The slot stays owned until the cooperative executor returns.
            let busy = cx
                .send_request(PromptRequest::new(
                    new.session_id.clone(),
                    vec![ContentBlock::Text(TextContent::new("during cleanup"))],
                ))
                .block_task()
                .await;
            assert!(busy.is_err(), "turn slot must survive cancellation cleanup");
            Ok(())
        })
        .await
        .expect("client session");

    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server exits")
        .expect("server task");
    assert!(result.is_ok(), "server error: {result:?}");
    let _ = schema::SessionId::new("unused");
}

#[tokio::test]
async fn v2_session_cancel_returns_the_user_message_id_and_cancelled_idle_state() {
    use std::sync::Mutex;

    use agent_client_protocol::v2::ConnectionTo as V2ConnectionTo;
    use agent_client_protocol::v2::schema::{
        AgentMessage, CancelSessionNotification, ContentBlock as V2ContentBlock,
        InitializeRequest as V2InitializeRequest, NewSessionRequest as V2NewSessionRequest,
        PromptRequest as V2PromptRequest, SessionUpdate, StateUpdate, StopReason as V2StopReason,
        TextContent as V2TextContent, UpdateSessionNotification,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let started = Arc::new(AtomicBool::new(false));
    let started_server = Arc::clone(&started);
    let updates = Arc::new(Mutex::new(Vec::<UpdateSessionNotification>::new()));
    let updates_handler = Arc::clone(&updates);
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v2::serve_with_transport(
            server_transport,
            Arc::new(BlockingExecutor {
                started: started_server,
                cleanup: Duration::from_millis(200),
            }),
        )
        .await
    });

    let updates_client = Arc::clone(&updates_handler);
    Client
        .v2()
        .name("cancel-test-v2")
        .on_receive_notification(
            async move |notification: UpdateSessionNotification, _cx| {
                updates_client.lock().expect("updates").push(notification);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(client_transport, async move |cx: V2ConnectionTo<Agent>| {
            cx.send_request(V2InitializeRequest::new(
                ProtocolVersion::V2,
                agent_client_protocol::v2::schema::Implementation::new("test", "1"),
            ))
            .block_task()
            .await?;
            let new = cx
                .send_request(V2NewSessionRequest::new(dir.path()))
                .block_task()
                .await?;
            let prompt = cx
                .send_request(V2PromptRequest::new(
                    new.session_id.clone(),
                    vec![V2ContentBlock::Text(V2TextContent::new("slow v2 prompt"))],
                ))
                .block_task();
            let cancel = async {
                while !started.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                cx.send_notification(CancelSessionNotification::new(new.session_id.clone()))?;
                Ok::<(), Error>(())
            };
            let (response, ()) = tokio::try_join!(prompt, cancel)?;

            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let snapshot = updates.lock().expect("updates").clone();
                let cancelled_idle = snapshot.iter().any(|notification| {
                    matches!(
                        &notification.update,
                        SessionUpdate::StateUpdate(StateUpdate::Idle(
                            agent_client_protocol::v2::schema::IdleStateUpdate {
                                stop_reason: Some(V2StopReason::Cancelled),
                                ..
                            }
                        ))
                    )
                });
                if cancelled_idle {
                    break;
                }
                if tokio::time::Instant::now() > deadline {
                    panic!("cancelled idle state did not arrive: {snapshot:?}");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }

            let snapshot = updates.lock().expect("updates").clone();
            let user_id = snapshot
                .iter()
                .find_map(|notification| match &notification.update {
                    SessionUpdate::UserMessage(user) => Some(user.message_id.clone()),
                    _ => None,
                })
                .expect("user message update");
            assert_eq!(user_id, response.message_id);
            assert!(
                !snapshot.iter().any(|notification| matches!(
                    notification.update,
                    SessionUpdate::AgentMessage(AgentMessage { .. })
                )),
                "a cancelled turn must not stream an assistant answer"
            );
            Ok(())
        })
        .await
        .expect("client session");

    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server exits")
        .expect("server task");
    assert!(result.is_ok(), "server error: {result:?}");
}
