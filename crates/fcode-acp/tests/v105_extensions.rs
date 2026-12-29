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
            // Mirror the real engine ordering: an intermediate step's tool
            // activity completes before the final step streams its text, and
            // the reply equals exactly that streamed final text.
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
        }
        Ok(PromptReply {
            text: "Hello".to_string(),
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
    // The complete stream delivered exactly the authoritative reply once: no
    // extra chunk and no repeated full message may follow the deltas.
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk["update"]["content"]["text"]
                .as_str()
                .expect("chunk text"))
            .collect::<String>(),
        "Hello",
        "streamed chunks reconstruct the authoritative reply exactly"
    );
    assert!(
        !updates.iter().any(|update| {
            let session_update = update["update"]["sessionUpdate"].as_str().unwrap_or("");
            session_update != "agent_message_chunk"
                && update["update"]["content"]["text"] == json!("Hello")
        }),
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
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk["update"]["content"]["text"]
                .as_str()
                .expect("chunk text"))
            .collect::<String>(),
        "Hello",
        "v2 streamed chunks reconstruct the authoritative reply exactly"
    );
    assert!(
        !json_updates.iter().any(|value| {
            value["update"]["sessionUpdate"] == json!("agent_message")
                && value["update"]["content"][0]["text"] == json!("Hello")
        }),
        "v2 streamed turns must not send a duplicate full agent_message"
    );
}

/// One scripted executor action for stream reconciliation tests.
enum Script {
    /// Stream one assistant delta for a turn.
    Delta(&'static str, &'static str),
    /// A tool call boundary: the engine starts a fresh assistant message
    /// after this, so earlier streamed text is no longer part of the reply.
    ToolCall,
    /// A model step finished. Without a tool call (the wrap-up step at the
    /// step limit) this is the only boundary signal the executor receives.
    Step(u32),
}

/// Executor that streams a fixed script and returns a fixed reply, modelling
/// complete, truncated, diverged and multi-step streams against the journal.
struct ScriptedExecutor {
    script: Vec<Script>,
    reply: &'static str,
}

impl PromptExecutor for ScriptedExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        if let Some(sink) = &context.events {
            for entry in &self.script {
                match entry {
                    Script::Delta(turn_id, text) => sink(ExecutorEvent::AssistantDelta {
                        turn_id: (*turn_id).to_string(),
                        text: (*text).to_string(),
                        reasoning: None,
                    }),
                    Script::ToolCall => {
                        sink(ExecutorEvent::ToolCallStarted {
                            turn_id: "t1".to_string(),
                            call_id: "call-1".to_string(),
                            provider_call_id: None,
                            tool: "read_file".to_string(),
                            arguments: json!({"path": "README.md"}),
                        });
                        sink(ExecutorEvent::ToolCallCompleted {
                            turn_id: "t1".to_string(),
                            call_id: "call-1".to_string(),
                            tool: "read_file".to_string(),
                            ok: true,
                            output: "ok".to_string(),
                            duration_ms: 1,
                        });
                    }
                    Script::Step(step) => {
                        sink(ExecutorEvent::StepCompleted {
                            turn_id: "t1".to_string(),
                            step: *step,
                            model: "test-model".to_string(),
                            usage: TokenUsage::default(),
                            tool_calls: 0,
                            duration_ms: 1,
                        });
                    }
                }
            }
        }
        Ok(PromptReply {
            text: self.reply.to_string(),
            stop: Stop::EndTurn,
        })
    }
}

fn chunk_texts(updates: &[serde_json::Value]) -> Vec<(String, String)> {
    updates
        .iter()
        .filter(|update| update["update"]["sessionUpdate"] == json!("agent_message_chunk"))
        .map(|update| {
            (
                update["update"]["messageId"]
                    .as_str()
                    .expect("chunk message id")
                    .to_string(),
                update["update"]["content"]["text"]
                    .as_str()
                    .expect("chunk text")
                    .to_string(),
            )
        })
        .collect()
}

async fn run_v1_script(script: Vec<Script>, reply: &'static str) -> Vec<serde_json::Value> {
    let dir = tempfile::tempdir().expect("tempdir");
    let executor = Arc::new(ScriptedExecutor { script, reply });
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v1::serve_with_transport(server_transport, executor).await
    });
    let updates: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let updates_handler = Arc::clone(&updates);
    Client
        .v1()
        .name("stream-reconcile-test")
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
            cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let new_request: NewSessionRequest = serde_json::from_value(json!({
                "cwd": dir.path(),
                "mcpServers": []
            }))
            .expect("new session request");
            let new = cx.send_request(new_request).block_task().await?;
            let prompt_request: PromptRequest = serde_json::from_value(json!({
                "sessionId": new.session_id,
                "prompt": [{"type": "text", "text": "hello"}]
            }))
            .expect("prompt request");
            let prompt = cx.send_request(prompt_request).block_task().await?;
            assert_eq!(
                prompt.stop_reason,
                agent_client_protocol::v1::schema::StopReason::EndTurn
            );
            // Notifications are queued before the prompt response, so a short
            // settle window is enough for the client to have received them.
            tokio::time::sleep(Duration::from_millis(150)).await;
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
    updates.lock().expect("updates").clone()
}

async fn run_v2_script(script: Vec<Script>, reply: &'static str) -> Vec<serde_json::Value> {
    use agent_client_protocol::v2::ConnectionTo as V2ConnectionTo;
    use agent_client_protocol::v2::schema::{
        CloseSessionRequest as V2Close, Implementation as V2Impl, InitializeRequest as V2Init,
        NewSessionRequest as V2New, PromptRequest as V2Prompt, UpdateSessionNotification,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let executor = Arc::new(ScriptedExecutor { script, reply });
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v2::serve_with_transport(server_transport, executor).await
    });
    let updates: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let updates_handler = Arc::clone(&updates);
    Client
        .v2()
        .name("stream-reconcile-test")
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
            cx.send_request(V2Init::new(ProtocolVersion::V2, V2Impl::new("test", "1")))
                .block_task()
                .await?;
            let new_request: V2New = serde_json::from_value(json!({
                "cwd": dir.path(),
                "mcpServers": []
            }))
            .expect("new session request");
            let new = cx.send_request(new_request).block_task().await?;
            let prompt_request: V2Prompt = serde_json::from_value(json!({
                "sessionId": new.session_id,
                "prompt": [{"type": "text", "text": "hello"}]
            }))
            .expect("prompt request");
            cx.send_request(prompt_request).block_task().await?;
            tokio::time::sleep(Duration::from_millis(150)).await;
            cx.send_request(V2Close::new(new.session_id))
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
    updates.lock().expect("updates").clone()
}

#[tokio::test]
async fn v1_truncated_stream_gets_the_missing_tail_under_the_same_message() {
    // The journal is authoritative: a stream cut before the end of the answer
    // must receive exactly the remainder, appended under the streamed message.
    let updates = run_v1_script(vec![Script::Delta("t2", "Hel")], "Hello").await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![
            ("fcode-turn-t2".to_string(), "Hel".to_string()),
            ("fcode-turn-t2".to_string(), "lo".to_string()),
        ],
        "the client must receive only the missing tail under the same message id"
    );
    assert_eq!(
        chunks
            .iter()
            .filter(|(id, _)| id == "fcode-turn-t2")
            .map(|(_, text)| text.as_str())
            .collect::<String>(),
        "Hello"
    );
}

#[tokio::test]
async fn v1_divergent_stream_gets_the_whole_authoritative_reply() {
    // Streamed text that is not a prefix of the reply cannot be completed by a
    // tail; the authoritative reply must be delivered whole instead.
    let updates = run_v1_script(vec![Script::Delta("t2", "Xyz")], "Hello").await;
    let chunks = chunk_texts(&updates);
    assert_eq!(chunks.len(), 2, "streamed chunk plus whole reply");
    assert_eq!(chunks[0], ("fcode-turn-t2".to_string(), "Xyz".to_string()));
    assert_eq!(chunks[1].1, "Hello");
    assert_ne!(chunks[1].0, chunks[0].0, "whole reply opens a new message");
}

#[tokio::test]
async fn v1_tool_boundary_between_steps_does_not_duplicate_the_reply() {
    // Text streamed before a tool call belongs to an earlier model step. The
    // final step's text still matches the reply, so nothing may be resent.
    let updates = run_v1_script(
        vec![
            Script::Delta("t1", "Step one "),
            Script::ToolCall,
            Script::Delta("t1", "Hel"),
            Script::Delta("t1", "lo"),
        ],
        "Hello",
    )
    .await;
    let chunks = chunk_texts(&updates);
    assert_eq!(chunks.len(), 3, "no full reply may follow the steps");
    assert_eq!(chunks[0].1, "Step one ");
    assert_eq!(chunks[1].1, "Hel");
    assert_eq!(chunks[2].1, "lo");
    assert_eq!(chunks[0].0, "fcode-turn-t1");
    assert_eq!(
        chunks[1].0, "fcode-turn-t1-2",
        "a message after a tool boundary gets a fresh id so clients that concatenate by id never merge two engine messages"
    );
    assert_eq!(chunks[2].0, "fcode-turn-t1-2");
}

#[tokio::test]
async fn v2_truncated_stream_gets_the_missing_tail_under_the_same_message() {
    let updates = run_v2_script(vec![Script::Delta("t2", "Hel")], "Hello").await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![
            ("fcode-turn-t2".to_string(), "Hel".to_string()),
            ("fcode-turn-t2".to_string(), "lo".to_string()),
        ],
        "v2 must deliver only the missing tail under the same message id"
    );
    assert!(
        !updates.iter().any(|update| {
            update["update"]["sessionUpdate"] == json!("agent_message")
                && update["update"]["content"][0]["text"] == json!("Hello")
        }),
        "the tail must not be duplicated as a full agent_message"
    );
}

#[tokio::test]
async fn v2_divergent_stream_gets_the_whole_authoritative_reply() {
    let updates = run_v2_script(vec![Script::Delta("t2", "Xyz")], "Hello").await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![("fcode-turn-t2".to_string(), "Xyz".to_string())]
    );
    let full: Vec<&serde_json::Value> = updates
        .iter()
        .filter(|update| update["update"]["sessionUpdate"] == json!("agent_message"))
        .collect();
    assert_eq!(full.len(), 1, "the whole reply arrives exactly once");
    assert_eq!(full[0]["update"]["content"][0]["text"], json!("Hello"));
    assert_ne!(
        full[0]["update"]["messageId"].as_str().expect("id"),
        "fcode-turn-t2",
        "the whole reply must not extend the diverged stream message"
    );
}

#[tokio::test]
async fn v1_wrap_up_step_without_tool_boundary_is_not_resent() {
    // At the step limit the engine runs the wrap-up call without executing
    // tools, so no tool boundary separates it from the previous step. The
    // reply equals only the wrap-up text and must suppress against that
    // step's streamed message, not re-send the whole reply.
    let updates = run_v1_script(
        vec![
            Script::Delta("t1", "Working "),
            Script::Step(1),
            Script::Delta("t1", "Summary"),
            Script::Step(2),
        ],
        "Summary",
    )
    .await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![
            ("fcode-turn-t1".to_string(), "Working ".to_string()),
            ("fcode-turn-t1-2".to_string(), "Summary".to_string()),
        ],
        "the wrap-up reply must not follow the stream a second time"
    );
}

#[tokio::test]
async fn v2_wrap_up_step_without_tool_boundary_is_not_resent() {
    let updates = run_v2_script(
        vec![
            Script::Delta("t1", "Working "),
            Script::Step(1),
            Script::Delta("t1", "Summary"),
            Script::Step(2),
        ],
        "Summary",
    )
    .await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![
            ("fcode-turn-t1".to_string(), "Working ".to_string()),
            ("fcode-turn-t1-2".to_string(), "Summary".to_string()),
        ],
        "the wrap-up reply must not follow the stream a second time"
    );
}

#[tokio::test]
async fn v1_truncated_wrap_up_tail_lands_under_the_rotated_message() {
    let updates = run_v1_script(
        vec![
            Script::Delta("t1", "Working "),
            Script::Step(1),
            Script::Delta("t1", "Sum"),
        ],
        "Summary",
    )
    .await;
    let chunks = chunk_texts(&updates);
    assert_eq!(
        chunks,
        vec![
            ("fcode-turn-t1".to_string(), "Working ".to_string()),
            ("fcode-turn-t1-2".to_string(), "Sum".to_string()),
            ("fcode-turn-t1-2".to_string(), "mary".to_string()),
        ],
        "the tail must complete the wrap-up message, not the earlier step"
    );
}

/// Streams a fixed delta and then fails, modelling a backend that breaks
/// mid-stream after text already reached the event queue.
struct FailAfterStreamExecutor {
    text: &'static str,
}

impl PromptExecutor for FailAfterStreamExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        if let Some(sink) = &context.events {
            sink(ExecutorEvent::AssistantDelta {
                turn_id: "t1".to_string(),
                text: self.text.to_string(),
                reasoning: None,
            });
        }
        Err(ExecutorError::Failed("backend exploded".to_string()))
    }
}

#[tokio::test]
async fn v1_delivers_queued_chunks_before_the_failure_response() {
    // A fast executor can enqueue the delta and fail before the biased select
    // drains the queue. Returning the error first would leave the client with
    // nothing while the engine journals the partial: it must receive the
    // streamed text, then the failure. The order is recorded at the transport
    // boundary, so an error delivered before the chunk fails this test even
    // if the chunk eventually arrives.
    let dir = tempfile::tempdir().expect("tempdir");
    let executor = Arc::new(FailAfterStreamExecutor { text: "Par" });
    let (client_transport, server_transport) = Channel::duplex();
    let server = tokio::spawn(async move {
        fcode_acp::v1::serve_with_transport(server_transport, executor).await
    });
    let order: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let order_handler = Arc::clone(&order);
    let order_marker = Arc::clone(&order);
    Client
        .v1()
        .name("fail-drain-test")
        .on_receive_notification(
            async move |notification: agent_client_protocol::v1::schema::SessionNotification,
                        _cx| {
                let value = serde_json::to_value(&notification).expect("json");
                let text = value["update"]["content"]["text"]
                    .as_str()
                    .unwrap_or("other")
                    .to_string();
                order_handler.lock().expect("order").push(text);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_with(client_transport, async move |cx: ConnectionTo<Agent>| {
            cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let new_request: NewSessionRequest = serde_json::from_value(json!({
                "cwd": dir.path(),
                "mcpServers": []
            }))
            .expect("new session request");
            let new = cx.send_request(new_request).block_task().await?;
            let prompt_request: PromptRequest = serde_json::from_value(json!({
                "sessionId": new.session_id,
                "prompt": [{"type": "text", "text": "hello"}]
            }))
            .expect("prompt request");
            let prompt = cx.send_request(prompt_request).block_task().await;
            order_marker
                .lock()
                .expect("order")
                .push("prompt-error-response".to_string());
            assert!(prompt.is_err(), "the executor failure surfaces as an error");
            tokio::time::sleep(Duration::from_millis(150)).await;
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
    let order = order.lock().expect("order").clone();
    let chunk_at = order
        .iter()
        .position(|entry| entry == "Par")
        .unwrap_or(usize::MAX);
    let error_at = order
        .iter()
        .position(|entry| entry == "prompt-error-response")
        .expect("the failure response resolves");
    assert!(
        chunk_at < error_at,
        "the queued partial must reach the client before the failure response: {order:?}"
    );
}
