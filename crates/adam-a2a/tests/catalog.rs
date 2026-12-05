//! The public API catalogue (ADR 0103, RFC 9727), through a real listener: the media type with its profile, the `Link`
//! header, `GET`, `HEAD`, `304` and `405`, the rules that refuse an operator path, credentials or a fragment, and that
//! the route needs no credential while the A2A endpoint stays closed.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_a2a::{
    A2aServer, AgentCardConfig, ApiSection, AuthConfig, Catalog, CatalogDefaults, CatalogSection,
    InMemoryBackend, LinkSection, ServerOptions,
};
use adam_error::{Classify, ErrorClass};
use reqwest::Method;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::net::TcpListener;

const PATH: &str = "/.well-known/api-catalog";

fn link(href: &str, media_type: Option<&str>) -> LinkSection {
    LinkSection {
        href: href.to_owned(),
        media_type: media_type.map(str::to_owned),
        title: None,
    }
}

/// What the service derives from the card: the A2A endpoint, its card, its health and its docs.
fn defaults() -> CatalogDefaults {
    CatalogDefaults {
        base_url: "https://agent.example.test".to_owned(),
        apis: vec![ApiSection {
            anchor: "https://agent.example.test/a2a".to_owned(),
            title: "echo-agent (A2A)".to_owned(),
            service_desc: vec![link(
                "/.well-known/agent-card.json",
                Some("application/json"),
            )],
            service_doc: vec![link("/docs", Some("text/html"))],
            status: vec![link("/healthz", None)],
            service_meta: vec![link("/openapi.json", Some("application/json"))],
        }],
    }
}

fn section(value: Value) -> CatalogSection {
    serde_json::from_value(value).expect("the section has the catalogue's shape")
}

fn catalog() -> Catalog {
    Catalog::from_section(&section(json!({})), "a2a.catalog", &defaults()).unwrap()
}

fn refusals(value: Value) -> Vec<String> {
    Catalog::from_section(&section(value), "a2a.catalog", &defaults())
        .expect_err("a rule is broken")
        .iter()
        .map(ToString::to_string)
        .collect()
}

struct Served {
    base: String,
    client: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Served {
    async fn send(&self, method: Method, headers: &[(&str, &str)]) -> reqwest::Response {
        let mut request = self.client.request(method, format!("{}{PATH}", self.base));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap()
    }
}

async fn serve(with_catalog: bool) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "echo-agent",
        "Echoes messages",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let mut options = ServerOptions::default().with_standard(true);
    if with_catalog {
        options = options.with_catalog(catalog());
    }
    let app = A2aServer::router_with_options(
        card,
        Arc::new(InMemoryBackend::new()),
        AuthConfig::BearerTokens(vec![SecretString::from("test-token-alpha")]),
        options,
    );
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Served {
        base: format!("http://{addr}"),
        client: reqwest::Client::builder().no_proxy().build().unwrap(),
        task,
    }
}

#[tokio::test]
async fn the_catalogue_is_a_linkset_with_the_profile_and_the_headers_of_the_reference() {
    let server = serve(true).await;
    let response = server.send(Method::GET, &[]).await;
    assert_eq!(response.status(), 200);
    let h = response.headers().clone();
    assert_eq!(
        h["content-type"],
        "application/linkset+json; profile=\"https://www.rfc-editor.org/info/rfc9727\""
    );
    assert_eq!(
        h["link"],
        "<https://agent.example.test/.well-known/api-catalog>; rel=\"api-catalog\""
    );
    assert_eq!(h["cache-control"], "public, max-age=300");
    assert_eq!(h["x-content-type-options"], "nosniff");
    let body = response.text().await.unwrap();
    assert_eq!(
        h["content-length"].to_str().unwrap(),
        body.len().to_string()
    );
    let document: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        document,
        json!({"linkset": [
            {"anchor": "https://agent.example.test/.well-known/api-catalog",
             "item": [{"href": "https://agent.example.test/a2a", "title": "echo-agent (A2A)"}]},
            {"anchor": "https://agent.example.test/a2a",
             "service-desc": [{"href": "https://agent.example.test/.well-known/agent-card.json", "type": "application/json"}],
             "service-doc": [{"href": "https://agent.example.test/docs", "type": "text/html"}],
             "status": [{"href": "https://agent.example.test/healthz"}],
             "service-meta": [{"href": "https://agent.example.test/openapi.json", "type": "application/json"}]},
        ]})
    );
}

#[tokio::test]
async fn head_has_the_headers_of_get_and_no_body() {
    let server = serve(true).await;
    let get = server.send(Method::GET, &[]).await;
    let head = server.send(Method::HEAD, &[]).await;
    assert_eq!(head.status(), 200);
    for name in [
        "content-type",
        "link",
        "cache-control",
        "etag",
        "content-length",
    ] {
        assert_eq!(head.headers()[name], get.headers()[name], "{name}");
    }
    assert!(head.bytes().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_matching_etag_is_a_304_with_no_body_and_a_stale_one_is_a_200() {
    let server = serve(true).await;
    let etag = server.send(Method::GET, &[]).await.headers()["etag"]
        .to_str()
        .unwrap()
        .to_owned();
    for value in [
        etag.clone(),
        format!("W/{etag}"),
        format!("\"x\", {etag}"),
        "*".to_owned(),
    ] {
        let answer = server.send(Method::GET, &[("if-none-match", &value)]).await;
        assert_eq!(answer.status(), 304, "{value}");
        assert_eq!(answer.headers()["etag"], etag.as_str());
        assert!(
            answer.headers().contains_key("link") && answer.headers().contains_key("cache-control")
        );
        assert!(answer.bytes().await.unwrap().is_empty());
    }
    let stale = server
        .send(Method::GET, &[("if-none-match", "\"stale\"")])
        .await;
    assert_eq!(stale.status(), 200);
}

#[tokio::test]
async fn any_other_method_is_a_405_that_names_get_and_head_and_asks_for_no_credential() {
    let server = serve(true).await;
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        let answer = server.send(method.clone(), &[]).await;
        assert_eq!(answer.status(), 405, "{method}");
        assert_eq!(answer.headers()["allow"], "GET, HEAD", "{method}");
    }
}

#[tokio::test]
async fn the_catalogue_needs_no_credential_while_the_a2a_endpoint_stays_closed() {
    let server = serve(true).await;
    assert_eq!(server.send(Method::GET, &[]).await.status(), 200);
    let wrong = server
        .send(Method::GET, &[("authorization", "Bearer not-a-token")])
        .await;
    assert_eq!(wrong.status(), 200);
    let rpc = server
        .client
        .post(format!("{}/", server.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(rpc.status(), 401);
}

#[tokio::test]
async fn without_a_catalogue_the_path_asks_for_a_credential_like_any_unknown_one() {
    let server = serve(false).await;
    assert_eq!(server.send(Method::GET, &[]).await.status(), 401);
}

#[test]
fn an_operator_path_credentials_or_a_fragment_are_refused_naming_the_key_and_never_the_value() {
    for (href, reason) in [
        ("/admin/zzz", "names an internal path"),
        ("/v1/Internal/zzz", "names an internal path"),
        ("/metrics", "names an internal path"),
        ("/debug/zzz", "names an internal path"),
        ("/pprof/zzz", "names an internal path"),
        ("/actuator/zzz", "names an internal path"),
        (
            "https://user:zzz@host.example.test/healthz",
            "must not carry credentials",
        ),
        ("/healthz#zzz", "must not carry a fragment"),
        (
            "ftp://host.example.test/zzz",
            "expected an absolute http(s) URL or a /path",
        ),
        ("", "must not be empty"),
    ] {
        let messages = refusals(json!({"apis": [{
            "anchor": "/a2a", "title": "A2A",
            "service_doc": [{"href": "/docs"}],
            "status": [{"href": href}],
        }]}));
        assert_eq!(messages.len(), 1, "{href}: {messages:?}");
        assert!(
            messages[0].starts_with("a2a.catalog.apis[0].status[0].href: "),
            "{messages:?}"
        );
        assert!(messages[0].contains(reason), "{href}: {messages:?}");
        assert!(
            !messages[0].contains("zzz"),
            "the value leaked: {messages:?}"
        );
    }
}

#[test]
fn the_origin_the_anchor_and_the_required_relations_are_checked_and_each_refusal_is_invalid() {
    for base in [
        "https://host.example.test/path",
        "https://u:zzz@host.example.test",
        "nonsense",
    ] {
        let messages = refusals(json!({"base_url": base}));
        assert!(
            messages[0].starts_with("a2a.catalog.base_url: "),
            "{messages:?}"
        );
        assert!(!messages[0].contains("zzz") && !messages[0].contains("nonsense"));
    }
    let api = |extra: Value| {
        let mut api = json!({"anchor": "/a2a", "title": "A2A", "service_doc": [{"href": "/docs"}], "status": [{"href": "/healthz"}]});
        for (k, v) in extra.as_object().unwrap() {
            api[k] = v.clone();
        }
        json!({"apis": [api]})
    };
    assert_eq!(
        refusals(api(json!({"anchor": "/a2a?x=1"}))),
        ["a2a.catalog.apis[0].anchor: must not carry a query"]
    );
    assert_eq!(
        refusals(api(json!({"service_doc": []}))),
        ["a2a.catalog.apis[0]: needs a service_desc or a service_doc link"]
    );
    assert_eq!(
        refusals(api(json!({"status": []}))),
        ["a2a.catalog.apis[0].status: needs a status link"]
    );
    assert_eq!(
        refusals(json!({"apis": []})),
        ["a2a.catalog.apis: name at least one API"]
    );
    assert_eq!(
        refusals(json!({"max_age_secs": 0})),
        ["a2a.catalog.max_age_secs: expected a whole number of seconds between 1 and 86400"]
    );
    let errors = Catalog::from_section(
        &section(json!({"max_age_secs": 0})),
        "a2a.catalog",
        &defaults(),
    )
    .unwrap_err();
    assert!(errors.iter().all(|e| e.class() == ErrorClass::Invalid));
}

#[test]
fn a_section_overrides_the_derived_origin_and_apis_and_lists_other_catalogues() {
    let catalog = Catalog::from_section(
        &section(json!({
            "base_url": "https://public.example.test",
            "catalogs": ["https://other.example.test/.well-known/api-catalog"],
        })),
        "a2a.catalog",
        &defaults(),
    )
    .unwrap();
    let document: Value = serde_json::from_slice(catalog.body()).unwrap();
    assert_eq!(
        document["linkset"][0]["anchor"],
        "https://public.example.test/.well-known/api-catalog"
    );
    assert_eq!(
        document["linkset"][0]["api-catalog"],
        json!([{"href": "https://other.example.test/.well-known/api-catalog"}])
    );
    assert_eq!(
        document["linkset"][1]["status"],
        json!([{"href": "https://public.example.test/healthz"}])
    );
}
