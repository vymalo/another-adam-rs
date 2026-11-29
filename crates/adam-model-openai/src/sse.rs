//! Server-sent events for chat completions: the framing, the caps and the driver live in
//! `adam-model-http`; this is the chat wire's decoder.

use std::time::Duration;

use adam_model::{ModelDelta, ModelError, ModelResponse};
use adam_model_http::SseDecoder;
use futures::Stream;

use crate::wire::Assembler;

impl SseDecoder for Assembler {
    /// Chat completions end a stream with `data: [DONE]`.
    const DONE: Option<&'static str> = Some("[DONE]");

    fn push(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        Assembler::push(self, data)
    }

    fn push_last(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        Assembler::push_last(self, data)
    }

    fn remaining(&mut self) -> Vec<ModelDelta> {
        Assembler::remaining(self)
    }

    fn finish(self) -> Result<ModelResponse, ModelError> {
        Assembler::finish(self)
    }
}

/// Turn an SSE byte stream (a chat-completions response body) into deltas.
///
/// The stream ends with exactly one of: a [`ModelDelta::Finished`], or one `Err` item. `idle`
/// bounds the wait for each chunk of bytes.
pub(crate) fn deltas<S, B, E>(
    bytes: S,
    idle: Duration,
) -> impl Stream<Item = Result<ModelDelta, ModelError>> + Send + 'static
where
    S: Stream<Item = Result<B, E>> + Send + 'static,
    B: AsRef<[u8]> + Send,
    E: std::error::Error + Send + Sync + 'static,
{
    adam_model_http::sse::deltas(bytes, idle, Assembler::default())
}

#[cfg(test)]
mod tests {
    use adam_model::FinishReason;
    use adam_model_http::sse::{Limits, deltas_with_limits};
    use futures::stream::{self, StreamExt};
    use futures::{Stream, TryStreamExt};

    use super::*;

    fn limits(line: usize, event: usize, stream: usize) -> Limits {
        Limits {
            line,
            event,
            stream,
        }
    }

    #[tokio::test]
    async fn a_stream_over_the_cap_is_refused() {
        let comments = |n: usize| Ok::<_, std::io::Error>(vec![b':'; n]);
        let out: Vec<_> = deltas_with_limits(
            stream::iter(vec![comments(40), comments(40)]),
            Duration::from_secs(5),
            limits(1 << 10, 1 << 10, 64),
            Assembler::default(),
        )
        .collect()
        .await;
        assert_eq!(out.len(), 1, "{out:?}");
        let err = out[0].as_ref().expect_err("over the stream cap");
        assert!(matches!(err, ModelError::Protocol { .. }), "{err:?}");
        assert!(err.to_string().contains("over 64 bytes"), "{err}");
    }

    fn byte_stream(
        chunks: Vec<&'static str>,
    ) -> impl Stream<Item = Result<Vec<u8>, std::io::Error>> + Send + 'static {
        stream::iter(chunks.into_iter().map(|c| Ok(c.as_bytes().to_vec())))
    }

    const TEXT_STREAM: [&str; 4] = [
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
    ];

    #[tokio::test]
    async fn text_stream_ends_with_finished() {
        let out: Vec<_> = deltas(byte_stream(TEXT_STREAM.to_vec()), Duration::from_secs(5))
            .try_collect()
            .await
            .unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], ModelDelta::Text("Hel".into()));
        assert_eq!(out[1], ModelDelta::Text("lo".into()));
        let ModelDelta::Finished(r) = &out[2] else {
            panic!("{out:?}")
        };
        assert_eq!(r.message.text(), "Hello");
        assert_eq!(r.finish, FinishReason::Stop);
        assert_eq!(r.usage.output_tokens, 2);
    }

    /// A call whose arguments never came is announced just before `Finished`, as the call the turn
    /// holds (`{}`), never while the stream goes on.
    #[tokio::test]
    async fn a_call_with_no_arguments_is_announced_just_before_finished() {
        let out: Vec<_> = deltas(
            byte_stream(vec![
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"w\"}}]}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n",
            ]),
            Duration::from_secs(5),
        )
        .try_collect()
        .await
        .unwrap();
        assert_eq!(out.len(), 3, "started, complete, finished: {out:?}");
        assert!(matches!(out[0], ModelDelta::ToolCallStarted { .. }));
        assert_eq!(
            out[1],
            ModelDelta::ToolCallComplete(adam_model::ToolCall::new(
                "c1",
                "w",
                serde_json::json!({})
            ))
        );
        assert!(matches!(out[2], ModelDelta::Finished(_)));
    }

    #[tokio::test]
    async fn eof_without_done_is_ok_when_a_finish_reason_was_seen() {
        let out: Vec<_> = deltas(
            byte_stream(TEXT_STREAM[..3].to_vec()),
            Duration::from_secs(5),
        )
        .try_collect()
        .await
        .unwrap();
        assert!(matches!(out.last(), Some(ModelDelta::Finished(_))));
    }

    #[tokio::test]
    async fn eof_without_finish_reason_is_transient() {
        let items: Vec<_> = deltas(
            byte_stream(TEXT_STREAM[..1].to_vec()),
            Duration::from_secs(5),
        )
        .collect()
        .await;
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0], Ok(ModelDelta::Text(_))));
        assert!(matches!(items[1], Err(ModelError::Transient { .. })));
        // [DONE] with no finish_reason is just as truncated.
        let items: Vec<_> = deltas(
            byte_stream(vec!["data: [DONE]\n\n"]),
            Duration::from_secs(5),
        )
        .collect()
        .await;
        assert!(matches!(
            items.as_slice(),
            [Err(ModelError::Transient { .. })]
        ));
    }

    #[tokio::test]
    async fn a_chunk_cut_by_eof_is_transient() {
        let items: Vec<_> = deltas(
            byte_stream(vec!["data: {\"choices\":[{\"delta\":{\"content\":\"Hel"]),
            Duration::from_secs(5),
        )
        .collect()
        .await;
        assert!(
            matches!(items.as_slice(), [Err(ModelError::Transient { .. })]),
            "{items:?}"
        );
    }

    #[tokio::test]
    async fn a_complete_chunk_that_is_not_json_stays_protocol() {
        let items: Vec<_> = deltas(byte_stream(vec!["data: {oops}"]), Duration::from_secs(5))
            .collect()
            .await;
        assert!(
            matches!(items.as_slice(), [Err(ModelError::Protocol { .. })]),
            "{items:?}"
        );
    }

    #[tokio::test]
    async fn events_after_done_are_ignored() {
        let mut chunks = TEXT_STREAM.to_vec();
        chunks.push("data: {\"choices\":[{\"delta\":{\"content\":\"late\"}}]}\n\n");
        let out: Vec<_> = deltas(byte_stream(chunks), Duration::from_secs(5))
            .try_collect()
            .await
            .unwrap();
        assert_eq!(out.len(), 3);
    }

    #[tokio::test]
    async fn transport_error_mid_stream_is_transient_and_final() {
        let bytes = stream::iter(vec![
            Ok(TEXT_STREAM[0].as_bytes().to_vec()),
            Err(std::io::Error::other("connection reset")),
            Ok(TEXT_STREAM[1].as_bytes().to_vec()),
        ]);
        let items: Vec<_> = deltas(bytes, Duration::from_secs(5)).collect().await;
        assert_eq!(items.len(), 2);
        assert!(matches!(items[1], Err(ModelError::Transient { .. })));
    }

    #[tokio::test]
    async fn malformed_chunk_is_a_protocol_error() {
        let items: Vec<_> = deltas(byte_stream(vec!["data: {oops\n\n"]), Duration::from_secs(5))
            .collect()
            .await;
        assert!(matches!(
            items.as_slice(),
            [Err(ModelError::Protocol { .. })]
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn idle_timeout_is_transient() {
        let bytes = stream::iter(vec![Ok::<_, std::io::Error>(
            TEXT_STREAM[0].as_bytes().to_vec(),
        )])
        .chain(stream::pending());
        let items: Vec<_> = deltas(bytes, Duration::from_secs(30)).collect().await;
        assert_eq!(items.len(), 2);
        assert!(matches!(items[1], Err(ModelError::Transient { .. })));
    }
}
