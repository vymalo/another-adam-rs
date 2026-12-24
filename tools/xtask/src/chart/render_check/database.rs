//! The chart's own database, or an existing one.

use super::*;

pub fn run(t: &mut Sheet) {
    // An existing database: database.enabled=false and database.existingSecret. No Cluster is
    // rendered, and every pod that sets DATABASE_URL reads it from that Secret and key.
    // dburl prints "<secret> <key>" for each DATABASE_URL of the render.

    let database_image = t.database_image();
    let r = t.render(tagged());
    t.check(
        "database default: the CNPG Cluster and its app Secret, key uri",
        r.database_url_is(1, "coder-db-app", "uri"),
    );
    t.check(
        "database default: no existing Secret is named",
        r.lacks("coder-db-uri"),
    );
    t.check(
        "database default: no instances override and no resources in the Cluster",
        r.lacks("^  resources:"),
    );
    // The Cluster's PostgreSQL (adam ADR 0082, decision 11): pinned at 18 by tag and digest, so the operator's default,
    // which is its release's (17 up to CloudNativePG 1.27), never decides it. The render is read by another repository.
    t.check("database default: the Cluster's image is PostgreSQL 18, by tag and digest", r.doc("Cluster").has(r#"^  imageName: "ghcr\.io/cloudnative-pg/postgresql:18\.[0-9]+-[a-z]+-[a-z]+@sha256:[0-9a-f]{64}"$"#));
    t.check(
        "... and it is the image of values.yaml",
        r.raw().line(&format!(r#"  imageName: "{database_image}""#)),
    );
    let r = t.render(
        tagged().set("database.imageName=registry.example:5000/pg/postgresql:18.7-standard-trixie"),
    );
    t.check(
        "database.imageName is the Cluster's image (a mirror's port is not a version)",
        r.doc("Cluster")
            .has(r#"^  imageName: "registry\.example:5000/pg/postgresql:18\.7-standard-trixie"$"#),
    );
    for old in [
        "postgresql:17.6-system-trixie",
        "postgresql:17",
        "postgresql:9.6",
        "postgresql:16@sha256:0000000000000000000000000000000000000000000000000000000000000000",
    ] {
        t.refused(
            &format!("database.imageName {old} (below 18) is refused"),
            tagged().set(&format!("database.imageName=ghcr.io/cloudnative-pg/{old}")),
        );
    }
    let e = t.error(tagged().set("database.imageName=ghcr.io/cloudnative-pg/postgresql:17.6"));
    t.check(
        "... the error names the floor",
        e.has("older than PostgreSQL 18"),
    );
    t.refused(
        "an empty database.imageName is refused",
        tagged().set("database.imageName="),
    );
    t.renders(
        "an empty database.imageName with an existing database is fine (no Cluster)",
        tagged().sets(&EXT_DB).set("database.imageName="),
    );
    let r = t.render(
        tagged()
            .set("database.instances=3")
            .set("database.resources.requests.cpu=500m")
            .set("database.resources.requests.memory=1Gi")
            .set("database.resources.limits.memory=2Gi"),
    );
    t.check(
        "database.instances 3 renders on the Cluster",
        r.has("^  instances: 3$"),
    );
    t.check(
        "database.resources renders on the Cluster",
        r.has("^    limits:"),
    );
    t.check(
        "database.resources renders the requests",
        r.has("^      cpu: 500m$"),
    );
    t.check(
        "database.resources renders the memory limit",
        r.has("^      memory: 2Gi$"),
    );
    let r = t.render(tagged().sets(&EXT_DB));
    t.check(
        "existing database: no CNPG Cluster is rendered",
        r.lacks("^kind: Cluster$"),
    );
    t.check(
        "existing database: DATABASE_URL is the named Secret, key uri by default",
        r.database_url_is(1, "coder-db-uri", "uri"),
    );
    t.check(
        "existing database: the CNPG app Secret is not referenced",
        r.lacks("coder-db-app"),
    );
    let r = t.render(
        tagged()
            .sets(&EXT_DB)
            .set("database.existingSecret.key=DB_URI"),
    );
    t.check(
        "existing database: the key is configurable",
        r.database_url_is(1, "coder-db-uri", "DB_URI"),
    );
    let r = t.render(tagged().sets(&EXT_DB).set("database.existingSecret.key="));
    t.check(
        "existing database: an empty key falls back to uri",
        r.database_url_is(1, "coder-db-uri", "uri"),
    );
    let r = t.render(tagged().sets(&EXT_DB).set("topology=split"));
    t.check(
        "existing database, split: no Cluster",
        r.lacks("^kind: Cluster$"),
    );
    t.check(
        "existing database, split: the front and the worker both read it",
        r.database_url_is(2, "coder-db-uri", "uri"),
    );
    t.check(
        "existing database, split: the Deployment reads it",
        r.doc("Deployment")
            .after("name: DATABASE_URL$", 4)
            .has("name: coder-db-uri$"),
    );
    t.check(
        "existing database, split: the StatefulSet reads it",
        r.sts()
            .after("name: DATABASE_URL$", 4)
            .has("name: coder-db-uri$"),
    );
    let r = t.render(
        tagged()
            .sets(&EXT_DB)
            .set("topology=split")
            .set("front.replicas=2")
            .set("database.existingSecret.key=DB_URI"),
    );
    t.check(
        "existing database, split with two fronts: both workloads read the configured key",
        r.database_url_is(2, "coder-db-uri", "DB_URI"),
    );
    let r = t.render(tagged().sets(&EXT_DB).set("config.role=control-plane"));
    t.check(
        "existing database, control-plane role: DATABASE_URL is the Secret",
        r.database_url_is(1, "coder-db-uri", "uri"),
    );
    let r = t.render(tagged().sets(&EXT_DB).set("config.role=worker"));
    t.check(
        "existing database, worker role: DATABASE_URL is the Secret",
        r.database_url_is(1, "coder-db-uri", "uri"),
    );
    let r = t.render(
        tagged()
            .sets(&EXT_DB)
            .set("workspace.placement=shared")
            .set("workspace.sharedVolume.storageClass=rwx")
            .set("replicaCount=2"),
    );
    t.check(
        "existing database, shared placement with two workers: DATABASE_URL is the Secret",
        r.database_url_is(1, "coder-db-uri", "uri"),
    );
    let r = t.render(
        tagged()
            .sets(&EXT_DB)
            .set("networkPolicy.enabled=true")
            .set("topology=split"),
    );
    t.check(
        "existing database, with a NetworkPolicy: no Cluster, still one DATABASE_URL per workload",
        r.database_url_is(2, "coder-db-uri", "uri"),
    );
    t.check("existing database, with a NetworkPolicy: egress stays unrestricted (the database needs none)", r.lacks("^    - Egress$"));

    let e = t.error(tagged().set("database.enabled=false"));
    t.refused(
        "database off with no Secret fails",
        tagged().set("database.enabled=false"),
    );
    t.check(
        "... the error names database.existingSecret.name",
        e.has("database.existingSecret.name"),
    );
    t.refused(
        "database off with a blank Secret name fails",
        tagged()
            .set("database.enabled=false")
            .string("database.existingSecret.name= "),
    );
    t.refused(
        "database off with no Secret fails in split too",
        tagged().set("database.enabled=false").set("topology=split"),
    );
    let e = t.error(tagged().set("database.existingSecret.name=coder-db-uri"));
    t.refused(
        "database on with an existing Secret named fails (one or the other)",
        tagged().set("database.existingSecret.name=coder-db-uri"),
    );
    t.check(
        "... the error names both values",
        e.has("database.enabled=true and database.existingSecret.name"),
    );
}
