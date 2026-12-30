// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP v2 prompt lifecycle for authentication failures after insertion.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::Channel;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v2::ConnectionTo as V2ConnectionTo;
use agent_client_protocol::v2::schema::{
    ClientAuthCapabilities, ClientCapabilities, ContentBlock as V2ContentBlock, Implementation,
    InitializeRequest as V2InitializeRequest, NewSessionRequest as V2NewSessionRequest,
    PromptRequest as V2PromptRequest, TerminalAuthCapabilities, TextContent as V2TextContent,
    UpdateSessionNotification,
};
use agent_client_protocol::{Agent, Client};
use fcode_acp::{ExecutorError, PromptContext, PromptExecutor, PromptReply};
use serde_json::{Value, json};

/// A backend that reports ready for pre-insertion checks but fails as
/// unconfigured once the turn runs, exercising the after-insertion contract.
struct LateUnconfiguredExecutor;

impl PromptExecutor for LateUnconfiguredExecutor {
    fn execute(&self, _context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        Err(ExecutorError::Unconfigured)
    }
}

#[tokio::test]
async fn v2_after_insertion_unconfigured_failure_ends_in_error_idle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let updates = Arc::new(Mutex::new(Vec::<Value>::new()));
    let updates_handler = Arc::clone(&updates);
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v2::serve_with_transport(server_transport, Arc::new(LateUnconfiguredExecutor))
            .await
    });

    Client
        .v2()
        .name("v2-prompt-contract-test")
        .on_receive_notification(
            async move |notification: UpdateSessionNotification, _cx| {
                updates_handler
                    .lock()
                    .expect("updates")
                    .push(serde_json::to_value(&notification).expect("json"));
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(client_transport, async move |cx: V2ConnectionTo<Agent>| {
            let init =
                V2InitializeRequest::new(ProtocolVersion::V2, Implementation::new("test", "1"))
                    .capabilities(ClientCapabilities::new().auth(
                        ClientAuthCapabilities::new().terminal(TerminalAuthCapabilities::new()),
                    ));
            cx.send_request(init).block_task().await?;
            let new = cx
                .send_request(V2NewSessionRequest::new(dir.path()))
                .block_task()
                .await?;
            let response = cx
                .send_request(V2PromptRequest::new(
                    new.session_id.clone(),
                    vec![V2ContentBlock::Text(V2TextContent::new(
                        "inserted then failed",
                    ))],
                ))
                .block_task()
                .await?;
            let expected_message_id = response.message_id.0.to_string();

            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let snapshot = updates.lock().expect("updates").clone();
                let has_error_idle = snapshot.iter().any(|notification| {
                    let update = &notification["update"];
                    update["sessionUpdate"] == json!("state_update")
                        && update["state"] == json!("idle")
                        && update["stopReason"] == json!("error")
                        && update["error"]["code"] == json!(-32000)
                });
                if has_error_idle {
                    let user = snapshot
                        .iter()
                        .find(|notification| {
                            let update = &notification["update"];
                            update["sessionUpdate"] == json!("user_message")
                                && update["messageId"].as_str()
                                    == Some(expected_message_id.as_str())
                        })
                        .expect("the inserted user message must carry the response messageId");
                    assert_eq!(user["update"]["content"][0]["text"], "inserted then failed");
                    return Ok(());
                }
                if tokio::time::Instant::now() > deadline {
                    panic!("error idle state did not arrive: {snapshot:?}");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("client session");

    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server exits")
        .expect("server task");
    assert!(result.is_ok(), "server error: {result:?}");
}
