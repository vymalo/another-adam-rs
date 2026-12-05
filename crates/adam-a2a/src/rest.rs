//! The HTTP+JSON (REST) binding of A2A 1.0, mounted beside JSON-RPC.
//!
//! The binding is the SDK's own (`a2a_server::rest::rest_router`), over the **same**
//! [`BackendHandler`](crate::handler::BackendHandler) as the JSON-RPC endpoint, so caller identity,
//! extension activation, push configs, `ListTasks`, the extended card and the mapping of a
//! [`BackendError`](crate::BackendError) are one code path for both bindings. What this module adds
//! is what the SDK's router does not do, the same things the JSON-RPC endpoint gets from
//! `server.rs`:
//!
//! * [`rejections`]: the extractor's plain-text 400/413/415/422 (a body that is not JSON, a query
//!   string that does not parse, a body over the limit) become the binding's own error envelope
//!   (`google.rpc.Status` with an `ErrorInfo`, *verified* 2026-10-07,
//!   <https://a2a-protocol.org/latest/specification/> §11.6), and a send whose configuration names
//!   the push config the way earlier drafts did is refused, as on JSON-RPC.
//! * [`error_response`]: that envelope. The SDK builds the same one in `rest.rs`, but privately.
//!
//! [`REST_ROUTES`] lists what `rest_router` mounts in `a2a-server-lf` 0.4.4: the paths of the
//! specification and the aliases the SDK keeps from earlier drafts. The OpenAPI document is
//! generated from it, and the tests check it against the router in both directions.

use std::collections::HashMap;

use a2a::error_code::{
    CONTENT_TYPE_NOT_SUPPORTED, EXTENDED_CARD_NOT_CONFIGURED, EXTENSION_SUPPORT_REQUIRED,
    INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR,
    PUSH_NOTIFICATION_NOT_SUPPORTED, TASK_NOT_CANCELABLE, TASK_NOT_FOUND, UNSUPPORTED_OPERATION,
    VERSION_NOT_SUPPORTED,
};
use a2a::{A2AError, FieldViolation, TypedDetail, errordetails};
use a2a_server::jsonrpc::MAX_REQUEST_BODY_BYTES;
use axum::Json;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::server::{SendMessage, full_body};

/// One route of the HTTP+JSON binding: what `rest_router` serves, as the OpenAPI document names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RestRoute {
    /// The HTTP method.
    pub(crate) method: RestMethod,
    /// The path, in OpenAPI form (`{id}`, `{configId}`), relative to the interface URL.
    pub(crate) path: &'static str,
    /// The A2A operation it serves (the JSON-RPC method of the same name).
    pub(crate) operation: &'static str,
}

/// The HTTP methods the binding uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestMethod {
    Get,
    Post,
    Delete,
}

impl RestMethod {
    /// The method's name in an OpenAPI path item (`get`, `post`, `delete`).
    pub(crate) fn openapi_key(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Delete => "delete",
        }
    }

    /// The `http` method.
    pub(crate) fn http(self) -> Method {
        match self {
            Self::Get => Method::GET,
            Self::Post => Method::POST,
            Self::Delete => Method::DELETE,
        }
    }
}

const fn route(method: RestMethod, path: &'static str, operation: &'static str) -> RestRoute {
    RestRoute {
        method,
        path,
        operation,
    }
}

use RestMethod::{Delete, Get, Post};
use a2a::jsonrpc::methods::{
    CANCEL_TASK, CREATE_PUSH_CONFIG, DELETE_PUSH_CONFIG, GET_EXTENDED_AGENT_CARD, GET_PUSH_CONFIG,
    GET_TASK, LIST_PUSH_CONFIGS, LIST_TASKS, SEND_MESSAGE, SEND_STREAMING_MESSAGE,
    SUBSCRIBE_TO_TASK,
};

/// The routes of the HTTP+JSON binding of A2A 1.0 §11.3 (*verified* 2026-10-07,
/// <https://a2a-protocol.org/latest/specification/>), which `a2a_server::rest::rest_router` (`a2a-server-lf` 0.4.4)
/// mounts with the aliases below. `a2a.standard` turns them on (ADR 0108 decision 3).
pub(crate) const REST_ROUTES: &[RestRoute] = &[
    route(Post, "/message:send", SEND_MESSAGE),
    route(Post, "/message:stream", SEND_STREAMING_MESSAGE),
    route(Get, "/tasks/{id}", GET_TASK),
    route(Get, "/tasks", LIST_TASKS),
    route(Post, "/tasks/{id}:cancel", CANCEL_TASK),
    route(Post, "/tasks/{id}:subscribe", SUBSCRIBE_TO_TASK),
    route(
        Post,
        "/tasks/{id}/pushNotificationConfigs",
        CREATE_PUSH_CONFIG,
    ),
    route(
        Get,
        "/tasks/{id}/pushNotificationConfigs",
        LIST_PUSH_CONFIGS,
    ),
    route(
        Get,
        "/tasks/{id}/pushNotificationConfigs/{configId}",
        GET_PUSH_CONFIG,
    ),
    route(
        Delete,
        "/tasks/{id}/pushNotificationConfigs/{configId}",
        DELETE_PUSH_CONFIG,
    ),
    route(Get, "/extendedAgentCard", GET_EXTENDED_AGENT_CARD),
];

/// The paths of earlier drafts that the SDK's `rest_router` still mounts. (`GET /tasks/{id}:subscribe` is not one: it is the SDK's own
/// spelling of `SubscribeToTask`, which its official client calls first.) They are removed, whatever `a2a.standard` says
/// (ADR 0108 decision 3): [`reject_aliases`] answers them `404`. `{x}` is one path segment, with the text around it.
const LEGACY_ALIASES: &[(RestMethod, &str)] = &[
    (Post, "/message/send"),
    (Post, "/message/stream"),
    (Post, "/tasks/{id}/cancel"),
    (Get, "/tasks/{id}/subscribe"),
    (Post, "/tasks/{id}/subscribe"),
    (Post, "/tasks/{id}/push-configs"),
    (Get, "/tasks/{id}/push-configs"),
    (Get, "/tasks/{id}/push-configs/{configId}"),
    (Delete, "/tasks/{id}/push-configs/{configId}"),
    (Get, "/agent-card/extended"),
];

/// Whether `path` matches `pattern`, segment by segment; a segment with `{x}` matches a non-empty segment with its
/// prefix and suffix (`{id}:cancel`).
fn matches_pattern(pattern: &str, path: &str) -> bool {
    let (mut want, mut got) = (pattern.split('/'), path.split('/'));
    loop {
        match (want.next(), got.next()) {
            (None, None) => return true,
            (Some(w), Some(g)) => {
                let ok = match (w.find('{'), w.find('}')) {
                    (Some(open), Some(close)) => {
                        let (prefix, suffix) = (&w[..open], &w[close + 1..]);
                        g.len() > prefix.len() + suffix.len()
                            && g.starts_with(prefix)
                            && g.ends_with(suffix)
                    }
                    _ => w == g,
                };
                if !ok {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Whether `method path` is a legacy alias.
pub(crate) fn is_legacy_alias(method: &Method, path: &str) -> bool {
    LEGACY_ALIASES
        .iter()
        .any(|(m, pattern)| m.http() == *method && matches_pattern(pattern, path))
}

/// Answer `404` to a legacy alias before the SDK's router sees it.
pub(crate) async fn reject_aliases(request: Request, next: Next) -> Response {
    if is_legacy_alias(request.method(), request.uri().path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// Whether `path` is one the binding sends a message on (`SendMessage`, `SendStreamingMessage`):
/// its body is a `SendMessageRequest`, with the message's own `extensions`.
pub(crate) fn is_send_path(path: &str) -> bool {
    REST_ROUTES
        .iter()
        .any(|r| r.path == path && matches!(r.operation, SEND_MESSAGE | SEND_STREAMING_MESSAGE))
}

/// `message.extensions` of a REST send body; nothing for any other request.
pub(crate) fn message_extensions(path: &str, body: &[u8]) -> Vec<String> {
    if !is_send_path(path) {
        return Vec::new();
    }
    /// The body of a send, read for the extensions its message names: the parts are skipped, never
    /// built into a `serde_json::Value` (a body is up to 10 MiB of base64 file bytes).
    #[derive(Deserialize)]
    struct SendBody {
        #[serde(default)]
        message: Option<SendMessage>,
    }
    serde_json::from_slice::<SendBody>(body)
        .ok()
        .and_then(|body| body.message)
        .map(|message| message.extensions)
        .unwrap_or_default()
}

/// The binding's error response: the HTTP status of the A2A error, and a `google.rpc.Status` body
/// whose `details` end with an `ErrorInfo` naming the A2A error (A2A 1.0 §11.6). The same envelope
/// the SDK's `rest.rs` builds for errors from the handler (its builder is private).
pub(crate) fn error_response(error: A2AError) -> Response {
    let status =
        StatusCode::from_u16(error.http_status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let metadata = HashMap::from([("timestamp".to_owned(), chrono::Utc::now().to_rfc3339())]);
    let mut details = error.details.unwrap_or_default();
    details.push(TypedDetail::error_info(
        a2a::error_reason(error.code),
        errordetails::PROTOCOL_DOMAIN,
        Some(metadata),
    ));
    let body = serde_json::json!({
        "error": {
            "code": status.as_u16(),
            "status": grpc_status(error.code),
            "message": error.message,
            "details": details,
        }
    });
    (status, Json(body)).into_response()
}

/// The `google.rpc.Code` name of an A2A error, as the SDK's `rest.rs` maps it.
fn grpc_status(code: i32) -> &'static str {
    match code {
        TASK_NOT_FOUND => "NOT_FOUND",
        METHOD_NOT_FOUND => "UNIMPLEMENTED",
        TASK_NOT_CANCELABLE
        | EXTENDED_CARD_NOT_CONFIGURED
        | EXTENSION_SUPPORT_REQUIRED
        | PUSH_NOTIFICATION_NOT_SUPPORTED
        | UNSUPPORTED_OPERATION
        | VERSION_NOT_SUPPORTED => "FAILED_PRECONDITION",
        CONTENT_TYPE_NOT_SUPPORTED | PARSE_ERROR | INVALID_REQUEST | INVALID_PARAMS => {
            "INVALID_ARGUMENT"
        }
        _ => "INTERNAL",
    }
}

/// The REST form of a 401: `google.rpc.Status` with `UNAUTHENTICATED`. A2A has no error type for it,
/// so there is no `ErrorInfo`.
pub(crate) fn unauthorized_body(message: &str) -> serde_json::Value {
    serde_json::json!({
        "error": {
            "code": 401,
            "status": "UNAUTHENTICATED",
            "message": message,
            "details": [],
        }
    })
}

/// The longest extractor text kept in an error detail.
const MAX_DETAIL_LEN: usize = 300;

/// Answer what the SDK's extractors refuse in the binding's own envelope, and refuse a send whose
/// configuration names the push config the way earlier drafts did.
///
/// The SDK reads bodies with axum's `Json` and query strings with `Query`, which refuse with plain
/// text before its handler runs: 400 (not JSON, or a query string that does not parse), 413 (over
/// the limit), 415 (not declared as JSON), 422. A REST client reads `google.rpc.Status`. This layer,
/// inside authentication (an anonymous caller still gets a 401), answers them as the SDK answers its
/// own errors: a body that is not JSON is `PARSE_ERROR`, a query string or path that does not parse
/// is `INVALID_PARAMS` with the extractor's text as a `BadRequest` violation (as the SDK does for a
/// body that does not convert), and the rest is `INVALID_REQUEST`.
pub(crate) async fn rejections(request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_REQUEST_BODY_BYTES).await else {
        return error_response(A2AError::invalid_request(
            "invalid request: the body is too large",
        ));
    };
    if is_send_path(parts.uri.path()) && names_legacy_push_config(&bytes) {
        // The SDK reads a request as proto3 JSON, which has no such member: it would be dropped, the
        // task would start, and the client would wait for notifications that were never registered.
        return error_response(A2AError::invalid_params(
            "configuration.pushNotificationConfig is the name of an earlier draft: send \
             configuration.taskPushNotificationConfig",
        ));
    }
    let has_body = !bytes.is_empty();
    let response = next
        .run(Request::from_parts(parts, Body::from(bytes.clone())))
        .await;
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    let status = response.status();
    if is_json || !matches!(status.as_u16(), 400 | 413 | 415 | 422) {
        return response;
    }
    let not_json = || has_body && serde_json::from_slice::<serde::de::IgnoredAny>(&bytes).is_err();
    let error = match status {
        StatusCode::PAYLOAD_TOO_LARGE => {
            A2AError::invalid_request("invalid request: the body is too large")
        }
        StatusCode::UNSUPPORTED_MEDIA_TYPE => A2AError::invalid_request(
            "invalid request: the content type must be application/json or application/a2a+json",
        ),
        _ if not_json() => A2AError::new(PARSE_ERROR, "parse error: the body is not valid JSON"),
        StatusCode::UNPROCESSABLE_ENTITY => {
            A2AError::invalid_request("invalid request: the body is not a JSON object")
        }
        _ => {
            let text = axum::body::to_bytes(response.into_body(), MAX_DETAIL_LEN * 4)
                .await
                .map(|b| {
                    String::from_utf8_lossy(&b)
                        .chars()
                        .take(MAX_DETAIL_LEN)
                        .collect()
                })
                .unwrap_or_default();
            A2AError::invalid_params("invalid request parameters").with_details(vec![
                TypedDetail::bad_request(vec![FieldViolation {
                    field: String::new(),
                    description: text,
                }]),
            ])
        }
    };
    tracing::debug!(%status, code = error.code, "malformed HTTP+JSON request");
    error_response(error)
}

/// Whether a send body's configuration names `pushNotificationConfig` and not
/// `taskPushNotificationConfig`.
fn names_legacy_push_config(body: &[u8]) -> bool {
    const LEGACY: &[u8] = b"\"pushNotificationConfig\"";
    if memchr::memmem::find(body, LEGACY).is_none() {
        return false;
    }
    // A body that names the member is still read whole, into a `Value` of up to the SDK's 10 MiB:
    // the check needs the configuration's shape, and the needle is rare (a normal send never
    // contains it, and the SDK reads the whole body anyway).
    let Some(request) = full_body(body) else {
        return false;
    };
    let configuration = &request["configuration"];
    configuration.get("pushNotificationConfig").is_some()
        && configuration.get("taskPushNotificationConfig").is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_legacy_aliases_are_matched_and_the_standard_paths_are_not() {
        for (method, path) in [
            (Method::POST, "/message/send"),
            (Method::POST, "/message/stream"),
            (Method::POST, "/tasks/abc/cancel"),
            (Method::GET, "/tasks/abc/subscribe"),
            (Method::POST, "/tasks/abc/subscribe"),
            (Method::POST, "/tasks/abc/push-configs"),
            (Method::GET, "/tasks/abc/push-configs"),
            (Method::GET, "/tasks/abc/push-configs/c1"),
            (Method::DELETE, "/tasks/abc/push-configs/c1"),
            (Method::GET, "/agent-card/extended"),
        ] {
            assert!(is_legacy_alias(&method, path), "{method} {path}");
        }
        for (method, path) in [
            (Method::POST, "/message:send"),
            (Method::POST, "/message:stream"),
            (Method::GET, "/tasks/abc"),
            (Method::GET, "/tasks"),
            (Method::POST, "/tasks/abc:cancel"),
            (Method::POST, "/tasks/abc:subscribe"),
            (Method::GET, "/tasks/abc:subscribe"),
            (Method::GET, "/tasks/abc/pushNotificationConfigs"),
            (Method::GET, "/extendedAgentCard"),
            (Method::GET, "/message/send"),
        ] {
            assert!(!is_legacy_alias(&method, path), "{method} {path}");
        }
    }

    #[test]
    fn the_send_paths_are_the_two_sends() {
        for path in ["/message:send", "/message:stream"] {
            assert!(is_send_path(path), "{path}");
        }
        for path in ["/tasks", "/tasks/{id}", "/", "/message", "/message:sendx"] {
            assert!(!is_send_path(path), "{path}");
        }
    }

    /// What the echo read before the typed parse: `message.extensions` of a send body indexed as a
    /// `serde_json::Value`.
    fn as_value(path: &str, body: &[u8]) -> Vec<String> {
        if !is_send_path(path) {
            return Vec::new();
        }
        let Ok(request) = serde_json::from_slice::<serde_json::Value>(body) else {
            return Vec::new();
        };
        request["message"]["extensions"]
            .as_array()
            .map(|uris| {
                uris.iter()
                    .filter_map(|u| u.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn the_extensions_read_are_the_ones_a_value_read_gave() {
        for body in [
            r#"{"message":{"extensions":["urn:a","urn:b"]}}"#,
            r#"{"message":{"extensions":[]}}"#,
            // An element that is not a string is skipped, as indexing the array did.
            r#"{"message":{"extensions":["urn:a",7,null,{"x":1},["y"]]}}"#,
            r#"{"message":{"extensions":"urn:a"}}"#,
            r#"{"message":{"extensions":null}}"#,
            r#"{"message":"x"}"#,
            r#"{"message":null}"#,
            r#"{}"#,
            r#"[]"#,
            r#"{"message":{}}"#,
            // A duplicate member: a `Value` takes the last, the typed read refuses the body, and
            // here both end in no extensions (the SDK refuses the duplicate too, see below).
            r#"{"message":{"extensions":["urn:a"]},"message":{}}"#,
            "not json",
        ] {
            assert_eq!(
                message_extensions("/message:send", body.as_bytes()),
                as_value("/message:send", body.as_bytes()),
                "{body}"
            );
        }
        // Not a send path: no message of a request is read.
        assert!(
            message_extensions("/tasks", br#"{"message":{"extensions":["urn:a"]}}"#).is_empty()
        );
        // The one shape where the two differ: a duplicate `message` whose last member has
        // extensions. The typed read refuses the body (empty), a `Value` read takes the last; the
        // SDK's own extractor refuses the duplicate field too, so the request is an error either
        // way.
        assert!(
            message_extensions(
                "/message:send",
                br#"{"message":{},"message":{"extensions":["urn:b"]}}"#
            )
            .is_empty()
        );
    }

    /// A send body is up to the SDK's 10 MiB of base64 file parts: reading the extensions must not
    /// build a `serde_json::Value` of them. The counter is the one full parse the binding has
    /// ([`names_legacy_push_config`]), and its second half proves the counter can move.
    #[test]
    fn a_large_send_body_is_read_without_building_a_value() {
        let raw = "QUJD".repeat(1024 * 1024);
        let body = serde_json::json!({
            "message": {
                "messageId": "m",
                "role": "ROLE_USER",
                "parts": [{"raw": raw}],
                "extensions": ["urn:a", "urn:b"],
            },
        })
        .to_string();
        assert!(body.len() > 4 * 1024 * 1024, "{}", body.len());
        let before = crate::server::work::parsed_fully();
        assert_eq!(
            message_extensions("/message:send", body.as_bytes()),
            ["urn:a", "urn:b"]
        );
        assert_eq!(
            crate::server::work::parsed_fully(),
            before,
            "the send body was not built into a Value"
        );

        assert!(names_legacy_push_config(
            br#"{"configuration":{"pushNotificationConfig":{"url":"x"}}}"#
        ));
        assert!(
            crate::server::work::parsed_fully() > before,
            "the full parse of the legacy check is counted"
        );
    }

    #[test]
    fn every_route_is_listed_once() {
        for (i, a) in REST_ROUTES.iter().enumerate() {
            for b in &REST_ROUTES[i + 1..] {
                assert!(!(a.path == b.path && a.method == b.method), "{a:?} twice");
            }
        }
    }

    #[test]
    fn the_legacy_push_config_is_spotted_only_without_the_new_name() {
        assert!(names_legacy_push_config(
            br#"{"configuration":{"pushNotificationConfig":{"url":"x"}}}"#
        ));
        assert!(!names_legacy_push_config(
            br#"{"configuration":{"pushNotificationConfig":{},"taskPushNotificationConfig":{}}}"#
        ));
        assert!(!names_legacy_push_config(
            br#"{"metadata":{"pushNotificationConfig":1}}"#
        ));
    }
}
