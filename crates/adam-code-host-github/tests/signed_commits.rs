//! A commit made through the git data API with no author of its own (so GitHub signs it as the App),
//! and a branch moved to it, against a mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_code_host_github::GitHub;
use adam_error::{Classify, ErrorClass};
use adam_workspace::{
    CodeHost, NewSignedCommit, RepoRef, StaticToken, TreeChange, TreeChangeKind, WorkspaceError,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "ghs_FAKEinstallation0123456789";
const PARENT: &str = "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111";

fn repo() -> RepoRef {
    RepoRef::new("https://github.com/octo/widgets.git", "main")
}

fn client(server: &MockServer) -> GitHub {
    GitHub::new(Arc::new(StaticToken::new(TOKEN)))
        .unwrap()
        .with_api_base(server.uri())
}

fn write(path: &str, mode: &str, content: &[u8]) -> TreeChange {
    TreeChange {
        path: path.to_owned(),
        kind: TreeChangeKind::Write {
            mode: mode.to_owned(),
            content: content.to_vec(),
        },
    }
}

fn change_set() -> NewSignedCommit {
    NewSignedCommit {
        repo: repo(),
        parent: PARENT.to_owned(),
        message: "fix(widget): handle the empty case".to_owned(),
        changes: vec![
            write("src/lib.rs", "100644", b"fn main() {}\n"),
            write("run.sh", "100755", b"#!/bin/sh\n"),
            TreeChange {
                path: "old.txt".to_owned(),
                kind: TreeChangeKind::Delete,
            },
        ],
    }
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

#[tokio::test]
async fn a_commit_is_made_from_blobs_a_tree_and_a_commit_with_no_author_or_committer() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/widgets/git/commits/{PARENT}")))
        .and(header("authorization", bearer().as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sha": PARENT, "tree": {"sha": "tree0000"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    // Text is carried inside the tree: no blob request for it.
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/blobs"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/trees"))
        .and(body_json(json!({
            "base_tree": "tree0000",
            "tree": [
                {"path": "src/lib.rs", "mode": "100644", "type": "blob", "content": "fn main() {}\n"},
                {"path": "run.sh", "mode": "100755", "type": "blob", "content": "#!/bin/sh\n"},
                {"path": "old.txt", "mode": "100644", "type": "blob", "sha": null},
            ]
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "tree1111"})))
        .expect(1)
        .mount(&server)
        .await;
    // Exactly these keys: an `author` or a `committer` would stop GitHub from signing.
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/commits"))
        .and(body_json(json!({
            "message": "fix(widget): handle the empty case",
            "tree": "tree1111",
            "parents": [PARENT],
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "commit-signed"})))
        .expect(1)
        .mount(&server)
        .await;

    let sha = client(&server)
        .create_signed_commit(change_set())
        .await
        .unwrap();
    assert_eq!(sha, "commit-signed");
}

#[tokio::test]
async fn a_parent_the_host_does_not_have_is_not_found_and_nothing_is_written() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/widgets/git/commits/{PARENT}")))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&server)
        .await;
    let err = client(&server)
        .create_signed_commit(change_set())
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::NotFound);
    let writes = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .count();
    assert_eq!(writes, 0);
}

#[tokio::test]
async fn a_submodule_or_an_odd_mode_is_refused_before_anything_is_sent() {
    let server = MockServer::start().await;
    let mut new = change_set();
    new.changes = vec![write("vendor/lib", "160000", b"")];
    let err = client(&server).create_signed_commit(new).await.unwrap_err();
    assert!(matches!(err, WorkspaceError::Unsupported(_)), "{err}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_that_exists_is_moved_without_force() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/repos/octo/widgets/git/refs/heads/agent/018f3a2b"))
        .and(body_json(json!({"sha": "commit-signed", "force": false})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"ref": "refs/heads/agent/018f3a2b"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .move_branch(&repo(), "agent/018f3a2b", "commit-signed")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_branch_that_does_not_exist_is_created() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/repos/octo/widgets/git/refs/heads/agent/018f3a2b"))
        .respond_with(
            ResponseTemplate::new(422)
                .set_body_json(json!({"message": "Reference does not exist"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/refs"))
        .and(body_json(
            json!({"ref": "refs/heads/agent/018f3a2b", "sha": "commit-signed"}),
        ))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(json!({"ref": "refs/heads/agent/018f3a2b"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .move_branch(&repo(), "agent/018f3a2b", "commit-signed")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_branch_that_would_not_fast_forward_is_a_conflict_and_is_not_forced() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/repos/octo/widgets/git/refs/heads/agent/018f3a2b"))
        .respond_with(
            ResponseTemplate::new(422)
                .set_body_json(json!({"message": "Update is not a fast forward"})),
        )
        .mount(&server)
        .await;
    let err = client(&server)
        .move_branch(&repo(), "agent/018f3a2b", "commit-signed")
        .await
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::Conflict(_)), "{err}");
    let bodies: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.body_json().unwrap())
        .collect();
    assert!(bodies.iter().all(|b| b["force"] == json!(false)));
}

#[tokio::test]
async fn binary_content_is_a_blob_and_text_is_not() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/widgets/git/commits/{PARENT}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"tree": {"sha": "tree0000"}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/blobs"))
        .and(body_json(json!({"content": "/wD+", "encoding": "base64"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "blob-bin"})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/trees"))
        .and(body_json(json!({
            "base_tree": "tree0000",
            "tree": [{"path": "logo.bin", "mode": "100644", "type": "blob", "sha": "blob-bin"}]
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "tree1111"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/commits"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "c1"})))
        .mount(&server)
        .await;
    let mut new = change_set();
    new.changes = vec![write("logo.bin", "100644", &[0xff, 0x00, 0xfe])];
    assert_eq!(
        client(&server).create_signed_commit(new).await.unwrap(),
        "c1"
    );
}

#[tokio::test]
async fn a_large_change_is_one_commit_built_from_trees_of_a_hundred_entries_each_on_the_last() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/widgets/git/commits/{PARENT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tree": {"sha": "tree0"}})))
        .mount(&server)
        .await;
    // Each tree request answers with the next tree id: tree1, tree2, tree3.
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = n.clone();
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/trees"))
        .respond_with(move |_: &wiremock::Request| {
            let i = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            ResponseTemplate::new(201).set_body_json(json!({"sha": format!("tree{i}")}))
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/widgets/git/commits"))
        .and(body_json(
            json!({"message": "m", "tree": "tree3", "parents": [PARENT]}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"sha": "one-commit"})))
        .expect(1)
        .mount(&server)
        .await;
    let mut new = change_set();
    new.message = "m".to_owned();
    new.changes = (0..250)
        .map(|i| {
            write(
                &format!("gen/f{i}.txt"),
                "100644",
                format!("{i}\n").as_bytes(),
            )
        })
        .collect();
    assert_eq!(
        client(&server).create_signed_commit(new).await.unwrap(),
        "one-commit"
    );

    let trees: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("/git/trees"))
        .map(|r| r.body_json().unwrap())
        .collect();
    assert_eq!(trees.len(), 3);
    let sizes: Vec<usize> = trees
        .iter()
        .map(|t| t["tree"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, [100, 100, 50]);
    let bases: Vec<&str> = trees
        .iter()
        .map(|t| t["base_tree"].as_str().unwrap())
        .collect();
    assert_eq!(bases, ["tree0", "tree1", "tree2"]);
}
