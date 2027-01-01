#![allow(clippy::unwrap_used)] // Test support: a failure here should fail the test.

use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use crafter_core::ids::SessionId;
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_runtime::{
    BoxStream, ExecutionRuntime, RuntimeCapabilities, RuntimeEvent, RuntimeHandle, RuntimeStatus,
    SessionSpec, StopOutcome,
};
use futures_core::Stream;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub enum Step {
    Emit(RuntimeEvent),
    Wait(Duration),
    /// Never finishes; the session must be stopped.
    Hang,
}

/// What one session does, in order.
#[derive(Debug, Clone)]
pub struct Script(pub Vec<Step>);

impl Script {
    pub fn success(result: &str) -> Self {
        Self(vec![
            Step::Emit(RuntimeEvent::SessionId("fake-session".into())),
            Step::Emit(RuntimeEvent::TextDelta(result.into())),
            Step::Emit(RuntimeEvent::Usage {
                input_tokens: 100,
                output_tokens: 20,
            }),
            finished(result),
        ])
    }

    pub fn failure(class: ErrorClass) -> Self {
        Self(vec![Step::Emit(RuntimeEvent::Failed {
            class,
            message: "fake failure".into(),
        })])
    }

    /// Ends normally, but not with a valid `AgentResult`.
    pub fn invalid_output() -> Self {
        Self(vec![finished("this is not an AgentResult")])
    }

    pub fn slow(delay: Duration, result: &str) -> Self {
        Self(vec![Step::Wait(delay), finished(result)])
    }

    pub fn hung() -> Self {
        Self(vec![Step::Hang])
    }

    pub fn huge_output(chunks: usize, chunk_bytes: usize) -> Self {
        let chunk = "x".repeat(chunk_bytes);
        let mut steps = vec![Step::Emit(RuntimeEvent::TextDelta(chunk)); chunks];
        steps.push(finished("done"));
        Self(steps)
    }

    /// The same tool call with the same input, over and over.
    pub fn looping(calls: usize) -> Self {
        let call = |i: usize| {
            Step::Emit(RuntimeEvent::ToolCall {
                id: format!("call-{i}"),
                tool: "Read".into(),
                input: json!({"file_path": "same.txt"}),
            })
        };
        Self((0..calls).map(call).collect())
    }
}

fn finished(result: &str) -> Step {
    Step::Emit(RuntimeEvent::Finished {
        result: result.into(),
    })
}

struct Session {
    task: JoinHandle<()>,
    events: Option<mpsc::Receiver<RuntimeEvent>>,
}

/// Plays one [`Script`] per started session, in the order given.
pub struct FakeRuntime {
    scripts: Mutex<VecDeque<Script>>,
    sessions: Mutex<HashMap<SessionId, Session>>,
    started: Mutex<Vec<SessionSpec>>,
}

impl FakeRuntime {
    pub fn new(scripts: impl IntoIterator<Item = Script>) -> Self {
        Self {
            scripts: Mutex::new(scripts.into_iter().collect()),
            sessions: Mutex::default(),
            started: Mutex::default(),
        }
    }

    /// Every session asked for so far.
    pub fn started(&self) -> Vec<SessionSpec> {
        self.started.lock().unwrap().clone()
    }
}

#[async_trait]
impl ExecutionRuntime for FakeRuntime {
    fn id(&self) -> &str {
        "fake"
    }

    async fn probe(&self) -> RuntimeStatus {
        RuntimeStatus {
            installed: true,
            version: Some("fake".into()),
            signed_in: true,
        }
    }

    async fn start(&self, spec: SessionSpec) -> Result<RuntimeHandle> {
        let script = self.scripts.lock().unwrap().pop_front().ok_or_else(|| {
            CrafterError::new(
                ErrorClass::AgentFailure,
                "The fake runtime has no script left.",
            )
        })?;
        self.started.lock().unwrap().push(spec);
        let (sender, receiver) = mpsc::channel(16);
        let task = tokio::spawn(async move {
            for step in script.0 {
                match step {
                    Step::Emit(event) => {
                        if sender.send(event).await.is_err() {
                            return;
                        }
                    }
                    Step::Wait(delay) => tokio::time::sleep(delay).await,
                    Step::Hang => std::future::pending().await,
                }
            }
        });
        let session = SessionId::generate();
        self.sessions.lock().unwrap().insert(
            session.clone(),
            Session {
                task,
                events: Some(receiver),
            },
        );
        Ok(RuntimeHandle { session })
    }

    fn events(&self, handle: &RuntimeHandle) -> BoxStream<'static, RuntimeEvent> {
        let receiver = self
            .sessions
            .lock()
            .unwrap()
            .get_mut(&handle.session)
            .and_then(|session| session.events.take());
        Box::pin(Events(receiver))
    }

    async fn send(&self, _handle: &RuntimeHandle, _message: String) -> Result<()> {
        Err(CrafterError::new(
            ErrorClass::AgentFailure,
            "The fake runtime takes no follow-up turns.",
        ))
    }

    async fn stop(&self, handle: &RuntimeHandle, _grace: Duration) -> StopOutcome {
        match self.sessions.lock().unwrap().remove(&handle.session) {
            Some(session) if !session.task.is_finished() => {
                session.task.abort();
                StopOutcome::Terminated
            }
            _ => StopOutcome::AlreadyExited,
        }
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities {
            usage: true,
            ..Default::default()
        }
    }
}

/// Empty when the stream was already taken.
struct Events(Option<mpsc::Receiver<RuntimeEvent>>);

impl Stream for Events {
    type Item = RuntimeEvent;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<RuntimeEvent>> {
        match &mut self.0 {
            Some(receiver) => receiver.poll_recv(cx),
            None => Poll::Ready(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> SessionSpec {
        SessionSpec {
            role: "builder".into(),
            cwd: "scratch".into(),
            prompt: "do it".into(),
            ..SessionSpec::default()
        }
    }

    async fn collect(mut stream: BoxStream<'static, RuntimeEvent>) -> Vec<RuntimeEvent> {
        let mut events = Vec::new();
        while let Some(event) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
            events.push(event);
        }
        events
    }

    #[tokio::test]
    async fn plays_scripts_in_order_and_ends_the_stream() {
        let runtime = FakeRuntime::new([
            Script::success("hi"),
            Script::failure(ErrorClass::ProviderFailure),
            Script::huge_output(100, 10),
        ]);
        let first = runtime.start(spec()).await.unwrap();
        let events = collect(runtime.events(&first)).await;
        assert_eq!(
            events.last(),
            Some(&RuntimeEvent::Finished {
                result: "hi".into()
            })
        );

        let second = runtime.start(spec()).await.unwrap();
        assert!(matches!(
            collect(runtime.events(&second)).await[..],
            [RuntimeEvent::Failed {
                class: ErrorClass::ProviderFailure,
                ..
            }]
        ));

        let third = runtime.start(spec()).await.unwrap();
        assert_eq!(collect(runtime.events(&third)).await.len(), 101);

        assert!(runtime.start(spec()).await.is_err());
        assert_eq!(runtime.started().len(), 3);
    }

    #[tokio::test]
    async fn stopping_a_hung_session_ends_its_stream() {
        let runtime = FakeRuntime::new([Script::hung()]);
        let handle = runtime.start(spec()).await.unwrap();
        let stream = runtime.events(&handle);
        assert_eq!(
            runtime.stop(&handle, Duration::ZERO).await,
            StopOutcome::Terminated
        );
        assert!(collect(stream).await.is_empty());
        assert_eq!(
            runtime.stop(&handle, Duration::ZERO).await,
            StopOutcome::AlreadyExited
        );
    }
}
