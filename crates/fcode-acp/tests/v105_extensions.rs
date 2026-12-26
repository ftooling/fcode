// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.0.5 ACP tests: native mcpServers/systemPrompt, `_meta` headless hooks,
//! and structured tool/usage notifications over v1 and v2.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::Channel;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CloseSessionRequest, InitializeRequest, NewSessionRequest, PromptRequest,
};
use agent_client_protocol::{Agent, Client};
use fcode_acp::{ExecutorError, ExecutorEvent, PromptContext, PromptExecutor, PromptReply, Stop};
use fcode_protocol::TokenUsage;
use serde_json::json;

#[derive(Default)]
struct RecordingExecutor {
    contexts: Mutex<Vec<PromptContext>>,
    closed: Mutex<Vec<String>>,
}

impl PromptExecutor for RecordingExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        self.contexts
            .lock()
            .expect("contexts")
            .push(context.clone());
        if let Some(sink) = &context.events {
            sink(ExecutorEvent::AssistantDelta {
                turn_id: "t1".to_string(),
                text: "Hel".to_string(),
                reasoning: Some("think ".to_string()),
            });
            sink(ExecutorEvent::AssistantDelta {
                turn_id: "t1".to_string(),
                text: "lo".to_string(),
                reasoning: None,
            });
            sink(ExecutorEvent::ToolCallStarted {
                turn_id: "t1".to_string(),
                call_id: "call-1".to_string(),
                provider_call_id: Some("provider-1".to_string()),
                tool: "read_file".to_string(),
                arguments: json!({"path": "README.md"}),
            });
            sink(ExecutorEvent::ToolCallCompleted {
                turn_id: "t1".to_string(),
                call_id: "call-1".to_string(),
                tool: "read_file".to_string(),
                ok: true,
                output: "ok".to_string(),
                duration_ms: 5,
            });
            sink(ExecutorEvent::StepCompleted {
                turn_id: "t1".to_string(),
                step: 1,
                model: "mock/model".to_string(),
                usage: TokenUsage {
                    input_tokens: 10,
                    output_tokens: 4,
                    reasoning_tokens: Some(2),
                    cached_input_tokens: Some(3),
                },
                tool_calls: 1,
                duration_ms: 12,
            });
        }
        Ok(PromptReply {
            text: "answer text".to_string(),
            stop: Stop::EndTurn,
        })
    }

    fn close_session(&self, session_id: &str) {
        self.closed
            .lock()
            .expect("closed")
            .push(session_id.to_string());
    }
}

#[tokio::test]
async fn v1_native_mcp_and_meta_options_reach_executor_and_events_stream() {
    let dir = tempfile::tempdir().expect("tempdir");
    let executor = Arc::new(RecordingExecutor::default());
    let server_executor = Arc::clone(&executor);
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v1::serve_with_transport(server_transport, server_executor).await
    });
    let updates: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let updates_handler = Arc::clone(&updates);
    let updates_check = Arc::clone(&updates);
    let executor_check = Arc::clone(&executor);
    Client
        .v1()
        .name("v105-test")
        .on_receive_notification(
            async move |notification: agent_client_protocol::v1::schema::SessionNotification,
                        _cx| {
                updates_handler
                    .lock()
                    .expect("updates")
                    .push(serde_json::to_value(&notification).expect("json"));
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(client_transport, async move |cx: ConnectionTo<Agent>| {
            let init = cx
                .send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let init_value = serde_json::to_value(&init).expect("init json");
            assert_eq!(
                init_value["agentCapabilities"]["mcpCapabilities"]["http"],
                json!(true)
            );
            assert_eq!(
                init_value["agentCapabilities"]["mcpCapabilities"]["sse"],
                json!(true)
            );
            assert!(
                init_value["agentCapabilities"]["sessionCapabilities"]["systemPrompt"].is_object()
            );

            let new_request: NewSessionRequest = serde_json::from_value(json!({
                "cwd": dir.path(),
                "mcpServers": [{
                    "type": "http",
                    "name": "local-http",
                    "url": "http://127.0.0.1:9/mcp",
                    "headers": [{"name": "Authorization", "value": "Bearer test"}]
                }],
                "systemPrompt": {
                    "mode": "append",
                    "content": [{"type": "text", "text": "native system rule"}]
                },
                "_meta": {
                    "runtime_mode": "auto",
                    "system_prompt_append": "meta system rule",
                    "max_steps": 20,
                    "max_tokens": 4096,
                    "model": "mock/model-a",
                    "variant": "high",
                    "trust_mcp": true,
                    "mcp_servers": [{
                        "name": "meta-sse",
                        "transport": "sse",
                        "url": "http://127.0.0.1:9/sse",
                        "timeout_ms": 500
                    }]
                }
            }))
            .expect("new session request");
            let new = cx.send_request(new_request).block_task().await?;

            let prompt_request: PromptRequest = serde_json::from_value(json!({
                "sessionId": new.session_id,
                "prompt": [{"type": "text", "text": "hello"}],
                "_meta": {
                    "max_steps": 12,
                    "max_tokens": 2048,
                    "model": "mock/model-b",
                    "variant": "low"
                }
            }))
            .expect("prompt request");
            let prompt = cx.send_request(prompt_request).block_task().await?;
            assert_eq!(
                prompt.stop_reason,
                agent_client_protocol::v1::schema::StopReason::EndTurn
            );

            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while updates.lock().expect("updates").len() < 5 {
                if tokio::time::Instant::now() > deadline {
                    panic!("missing ACP updates");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            cx.send_request(CloseSessionRequest::new(new.session_id))
                .block_task()
                .await?;
            Ok(())
        })
        .await
        .expect("client session");

    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server exits")
        .expect("server task");
    assert!(result.is_ok());

    let contexts = executor_check.contexts.lock().expect("contexts").clone();
    assert_eq!(contexts.len(), 1);
    let options = &contexts[0].options;
    assert_eq!(options.session.runtime_mode.as_deref(), Some("auto"));
    assert_eq!(
        options.session.system_prompt_append.as_deref(),
        Some("native system rule\n\nmeta system rule")
    );
    assert_eq!(options.session.max_steps, Some(20));
    assert_eq!(options.session.max_tokens, Some(4096));
    assert_eq!(options.session.model.as_deref(), Some("mock/model-a#high"));
    assert_eq!(options.session.trust_mcp, Some(true));
    assert_eq!(options.session.mcp_servers.len(), 2);
    assert_eq!(options.session.mcp_servers[0].name, "local-http");
    assert_eq!(options.session.mcp_servers[0].transport, "streamable_http");
    assert_eq!(options.session.mcp_servers[1].name, "meta-sse");
    assert_eq!(options.session.mcp_servers[1].transport, "sse");
    assert_eq!(options.prompt.max_steps, Some(12));
    assert_eq!(options.prompt.max_tokens, Some(2048));
    assert_eq!(options.prompt.model.as_deref(), Some("mock/model-b#low"));
    let closed = executor_check.closed.lock().expect("closed").clone();
    assert_eq!(closed.len(), 1);

    let updates = updates_check.lock().expect("updates").clone();
    let tool_start = updates
        .iter()
        .find(|update| update["update"]["sessionUpdate"] == json!("tool_call"))
        .expect("tool_call update");
    assert_eq!(tool_start["update"]["toolCallId"], json!("call-1"));
    assert_eq!(tool_start["update"]["name"], json!("read_file"));
    assert_eq!(tool_start["update"]["rawInput"]["path"], json!("README.md"));
    let tool_end = updates
        .iter()
        .find(|update| update["update"]["sessionUpdate"] == json!("tool_call_update"))
        .expect("tool_call_update");
    assert_eq!(tool_end["update"]["status"], json!("completed"));
    assert_eq!(tool_end["update"]["rawOutput"]["ok"], json!(true));
    assert_eq!(tool_end["update"]["rawOutput"]["duration_ms"], json!(5));
    assert_eq!(tool_end["update"]["_meta"]["tool"], json!("read_file"));
    let usage = updates
        .iter()
        .find(|update| update["update"]["sessionUpdate"] == json!("usage_update"))
        .expect("usage_update");
    assert_eq!(usage["update"]["used"], json!(10));
    assert_eq!(usage["update"]["_meta"]["input_tokens"], json!(10));
    assert_eq!(usage["update"]["_meta"]["output_tokens"], json!(4));
    assert_eq!(usage["update"]["_meta"]["reasoning_tokens"], json!(2));
    assert_eq!(usage["update"]["_meta"]["cached_input_tokens"], json!(3));
    assert_eq!(usage["update"]["_meta"]["step"], json!(1));
    let chunks: Vec<&serde_json::Value> = updates
        .iter()
        .filter(|update| update["update"]["sessionUpdate"] == json!("agent_message_chunk"))
        .collect();
    assert_eq!(chunks.len(), 2, "streamed deltas arrived as chunks");
    assert_eq!(chunks[0]["update"]["content"]["text"], json!("Hel"));
    assert_eq!(chunks[1]["update"]["content"]["text"], json!("lo"));
    let first_id = chunks[0]["update"]["messageId"]
        .as_str()
        .expect("chunk message id");
    assert_eq!(chunks[1]["update"]["messageId"], json!(first_id));
    assert!(
        !updates
            .iter()
            .any(|update| update["update"]["content"]["text"] == json!("answer text")),
        "streamed turns must not repeat the full reply after deltas"
    );
}

#[tokio::test]
async fn v2_meta_options_and_structured_updates_stream() {
    use agent_client_protocol::v2::ConnectionTo as V2ConnectionTo;
    use agent_client_protocol::v2::schema::{
        CloseSessionRequest as V2Close, InitializeRequest as V2Init, NewSessionRequest as V2New,
        PromptRequest as V2Prompt, SessionUpdate as V2Update, UpdateSessionNotification,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let executor = Arc::new(RecordingExecutor::default());
    let server_executor = Arc::clone(&executor);
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v2::serve_with_transport(server_transport, server_executor).await
    });
    let updates: Arc<Mutex<Vec<UpdateSessionNotification>>> = Arc::new(Mutex::new(Vec::new()));
    let updates_handler = Arc::clone(&updates);
    let updates_check = Arc::clone(&updates);
    let executor_check = Arc::clone(&executor);
    Client
        .v2()
        .name("v105-v2-test")
        .on_receive_notification(
            async move |notification: UpdateSessionNotification, _cx| {
                updates_handler.lock().expect("updates").push(notification);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(client_transport, async move |cx: V2ConnectionTo<Agent>| {
            let init = cx
                .send_request(V2Init::new(
                    ProtocolVersion::V2,
                    agent_client_protocol::v2::schema::Implementation::new("test", "1"),
                ))
                .block_task()
                .await?;
            let init_value = serde_json::to_value(&init).expect("init json");
            assert_eq!(
                init_value["capabilities"]["session"]["mcp"]["http"],
                json!({})
            );
            assert!(
                init_value["capabilities"]["session"]["systemPrompt"].is_object(),
                "systemPrompt capability missing: {init_value}"
            );

            #[cfg(windows)]
            let stdio_command = "C:\\Windows\\System32\\cmd.exe";
            #[cfg(not(windows))]
            let stdio_command = "/bin/sh";
            #[cfg(windows)]
            let stdio_args = json!(["/C", "exit", "0"]);
            #[cfg(not(windows))]
            let stdio_args = json!(["-c", "true"]);
            let new_request: V2New = serde_json::from_value(json!({
                "cwd": dir.path(),
                "mcpServers": [{
                    "type": "stdio",
                    "name": "local-stdio",
                    "command": stdio_command,
                    "args": stdio_args
                }],
                "systemPrompt": {
                    "mode": "append",
                    "content": [{"type": "text", "text": "v2 system rule"}]
                },
                "_meta": {
                    "runtime_mode": "auto-accept-edits",
                    "max_steps": 30,
                    "max_tokens": 8192,
                    "model": "mock/model-a"
                }
            }))
            .expect("v2 new request");
            let new = cx.send_request(new_request).block_task().await?;
            let prompt_request: V2Prompt = serde_json::from_value(json!({
                "sessionId": new.session_id,
                "prompt": [{"type": "text", "text": "hello v2"}],
                "_meta": {"model": "mock/model-b", "variant": "max"}
            }))
            .expect("v2 prompt request");
            cx.send_request(prompt_request).block_task().await?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let ready =
                    updates.lock().expect("updates").iter().any(|notification| {
                        matches!(notification.update, V2Update::UsageUpdate(_))
                    });
                if ready {
                    break;
                }
                if tokio::time::Instant::now() > deadline {
                    panic!("missing v2 usage update");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            cx.send_request(V2Close::new(new.session_id.clone()))
                .block_task()
                .await?;
            Ok(())
        })
        .await
        .expect("v2 client session");
    let result = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("server exits")
        .expect("server task");
    assert!(result.is_ok());
    let contexts = executor_check.contexts.lock().expect("contexts").clone();
    assert_eq!(contexts.len(), 1);
    assert_eq!(
        contexts[0].options.session.runtime_mode.as_deref(),
        Some("auto-accept-edits")
    );
    assert_eq!(contexts[0].options.session.max_steps, Some(30));
    assert_eq!(contexts[0].options.session.max_tokens, Some(8192));
    assert_eq!(contexts[0].options.session.mcp_servers.len(), 1);
    #[cfg(windows)]
    let expected_command = "C:\\Windows\\System32\\cmd.exe";
    #[cfg(not(windows))]
    let expected_command = "/bin/sh";
    assert_eq!(
        contexts[0].options.session.mcp_servers[0].command,
        expected_command
    );
    assert_eq!(
        contexts[0].options.prompt.model.as_deref(),
        Some("mock/model-b#max")
    );
    let updates = updates_check.lock().expect("updates").clone();
    let json_updates: Vec<serde_json::Value> = updates
        .iter()
        .filter_map(|update| serde_json::to_value(update).ok())
        .collect();
    let tool_start = json_updates
        .iter()
        .find(|value| {
            value["update"]["sessionUpdate"] == json!("tool_call_update")
                && value["update"]["status"] == json!("in_progress")
        })
        .expect("v2 tool in progress");
    assert_eq!(tool_start["update"]["name"], json!("read_file"));
    assert_eq!(
        tool_start["update"]["_meta"]["fcode_event"],
        json!("tool_call_started")
    );
    let tool_end = json_updates
        .iter()
        .find(|value| {
            value["update"]["sessionUpdate"] == json!("tool_call_update")
                && value["update"]["status"] == json!("completed")
        })
        .expect("v2 tool completed");
    assert_eq!(tool_end["update"]["_meta"]["ok"], json!(true));
    let usage = json_updates
        .iter()
        .find(|value| value["update"]["sessionUpdate"] == json!("usage_update"))
        .expect("v2 usage");
    assert_eq!(usage["update"]["_meta"]["input_tokens"], json!(10));
    assert_eq!(usage["update"]["_meta"]["cached_input_tokens"], json!(3));
    let chunks: Vec<&serde_json::Value> = json_updates
        .iter()
        .filter(|value| value["update"]["sessionUpdate"] == json!("agent_message_chunk"))
        .collect();
    assert_eq!(chunks.len(), 2, "v2 streamed deltas arrived as chunks");
    assert_eq!(chunks[0]["update"]["content"]["text"], json!("Hel"));
    assert_eq!(chunks[1]["update"]["content"]["text"], json!("lo"));
    assert_eq!(
        chunks[0]["update"]["messageId"],
        chunks[1]["update"]["messageId"]
    );
    assert!(
        !json_updates.iter().any(|value| {
            value["update"]["sessionUpdate"] == json!("agent_message")
                && value["update"]["content"][0]["text"] == json!("answer text")
        }),
        "v2 streamed turns must not send a duplicate full agent_message"
    );
}
