//! The database's pool and direct URL (ADR 0092), and the backups of the chart's own Cluster.

use super::*;

const DB_POOL: [&str; 7] = goldens::DATABASE_POOL;

/// The backups on, with the four values they need.
fn backup() -> Values {
    tagged()
        .set("database.backup.enabled=true")
        .set("database.backup.s3.bucket=coder-backups")
        .set("database.backup.s3.region=us-east-1")
        .set("database.backup.credentialsSecret.name=coder-s3")
}

pub fn run(t: &mut Sheet) {
    // The database's pool and direct URL (adam ADR 0092): nothing by default (the golden above does not move), and
    // an environment variable only for a value that is set. `0` is a value.
    let r = t.render(tagged());
    t.check(
        "database pool: unset renders no ADAM_DATABASE_ variable",
        r.lacks("ADAM_DATABASE_"),
    );
    let r = t.render(tagged().sets(&DB_POOL));
    t.check(
        "database pool set: the render equals tests/golden/database-pool.yaml",
        r.is_golden("database-pool"),
    );
    t.check(
        "database pool set: the pod reads the direct URL from its Secret",
        r.has("name: ADAM_DATABASE_DIRECT_URL"),
    );
    t.check(
        "database pool set: 0 is a value, not an absent one",
        r.has("name: ADAM_DATABASE_STATEMENT_TIMEOUT_MS"),
    );
    t.check(
        "database pool set: every pod that connects has them (front and StatefulSet in split)",
        r.sts().count("name: ADAM_DATABASE_POOL_MAX_CONNECTIONS") == 1,
    );
    for bad in [
        "pool.maxConnections=1",
        "pool.maxConnections=65536",
        "pool.maxConnections=2.5",
        "pool.minConnections=-1",
        "pool.minConnections=17",
        "pool.acquireTimeoutMs=0",
        "pool.idleTimeoutMs=-1",
        "pool.maxLifetimeMs=2592000001",
        "statementTimeoutMs=86400001",
        "statementTimeoutMs=ten",
        "directUrlSecret.key=other",
    ] {
        t.refused(
            &format!("database.{bad} is refused"),
            bare().set(&format!("database.{bad}")),
        );
    }
    t.refused(
        "database.directUrlSecret as the DATABASE_URL Secret is refused",
        bare()
            .set("database.enabled=false")
            .set("database.existingSecret.name=s")
            .set("database.directUrlSecret.name=s"),
    );

    // --- Opt-in backups of the chart's own Cluster (database.backup) ------------------------------------------------------
    // Off (the default): nothing is rendered, and the Cluster has no plugins (the default render equals the golden above).
    // On: an ObjectStore and a ScheduledBackup, and the Cluster names the store as its WAL archiver. The credentials are a
    // reference to a Secret of the deployer's, never a value.
    let r = t.render(tagged());
    t.check("backup off: no ObjectStore", r.lacks("^kind: ObjectStore$"));
    t.check(
        "backup off: no ScheduledBackup",
        r.lacks("^kind: ScheduledBackup$"),
    );
    t.check(
        "backup off: the Cluster has no plugins",
        r.lacks("barman-cloud"),
    );
    let r = t.render(backup());
    t.check(
        "backup on: an ObjectStore is rendered",
        r.has("^kind: ObjectStore$"),
    );
    t.check(
        "backup on: a ScheduledBackup is rendered",
        r.has("^kind: ScheduledBackup$"),
    );
    t.check(
        "backup on: the Cluster archives WAL through the plugin, into that store",
        r.doc("Cluster")
            .has("^        barmanObjectName: coder-db-backup$"),
    );
    t.check(
        "backup on: the Cluster is the plugin's WAL archiver",
        r.doc("Cluster").has("^      isWALArchiver: true$"),
    );
    t.check(
        "backup on: the destination is the bucket",
        r.doc("ObjectStore")
            .has(r#"^    destinationPath: "s3://coder-backups"$"#),
    );
    t.check(
        "backup on: the credentials are the named Secret",
        r.doc("ObjectStore").has("^        name: coder-s3$"),
    );
    t.check(
        "backup on: the default retention is 30d",
        r.doc("ObjectStore").has(r#"^  retentionPolicy: "30d"$"#),
    );
    t.check(
        "backup on: the default schedule is the six-field cron",
        r.doc("ScheduledBackup")
            .has(r#"^  schedule: "0 17 3 \* \* \*"$"#),
    );
    t.check(
        "backup on: the ScheduledBackup uses the plugin on the coder's Cluster",
        r.doc("ScheduledBackup").has("^    name: coder-db$"),
    );
    t.check(
        "backup on: no server name is set by default",
        r.lacks("serverName"),
    );
    t.check("backup on: no endpoint by default", r.lacks("endpointURL"));
    let r = t.render(
        backup()
            .set("database.backup.s3.prefix=team/coder/")
            .set("database.backup.s3.endpoint=https://s3.example.com")
            .set("database.backup.retention=4w")
            .string("database.backup.schedule.cron=0 0 1 * * 0")
            .set("database.backup.serverName=coder-2"),
    );
    t.check(
        "backup on: the prefix is in the destination",
        r.doc("ObjectStore")
            .has(r#"^    destinationPath: "s3://coder-backups/team/coder"$"#),
    );
    t.check(
        "backup on: the endpoint is rendered",
        r.doc("ObjectStore")
            .has(r#"^    endpointURL: "https://s3\.example\.com"$"#),
    );
    t.check(
        "backup on: the retention is configurable",
        r.doc("ObjectStore").has(r#"^  retentionPolicy: "4w"$"#),
    );
    t.check(
        "backup on: the schedule is configurable",
        r.doc("ScheduledBackup")
            .has(r#"^  schedule: "0 0 1 \* \* 0"$"#),
    );
    t.check(
        "backup on: the server name goes to the plugin",
        r.doc("Cluster").has(r#"^        serverName: "coder-2"$"#),
    );
    t.check("backup on: the render holds no access key", r.lacks("AKIA"));
    for bad in [
        "database.backup.s3.bucket=",
        "database.backup.s3.bucket=a.b",
        "database.backup.s3.region=",
        "database.backup.credentialsSecret.name=",
        "database.backup.retention=0d",
        "database.backup.retention=soon",
        "database.backup.schedule.cron=0 3 * * *",
        "database.backup.s3.prefix=../x",
        "database.backup.s3.endpoint=ftp://x",
        "database.backup.wal.compression=rar",
        "database.backup.serverName=Bad_Name",
        "database.backup.schedule.immediate=maybe",
    ] {
        t.refused(
            &format!("backup on: {bad} is refused"),
            backup().string(bad),
        );
    }
    t.refused(
        "backup on without a destination is refused",
        tagged().set("database.backup.enabled=true"),
    );
    t.refused(
        "backup on without credentials is refused",
        tagged()
            .set("database.backup.enabled=true")
            .set("database.backup.s3.bucket=coder-backups")
            .set("database.backup.s3.region=us-east-1"),
    );
    let e = t.error(tagged().set("database.backup.enabled=true"));
    t.check(
        "... the error names the bucket",
        e.has("database.backup.s3.bucket"),
    );
    t.refused(
        "backup on with an existing database is refused",
        backup().sets(&EXT_DB),
    );
    t.refused(
        "backup enabled as a word is refused",
        tagged().string("database.backup.enabled=yes"),
    );
}
