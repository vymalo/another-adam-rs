//! The network policy of run pods is deny by default and the egress proxy is the one way out (ADR 0042), asked of a run
//! pod made from the chart's template and admitted by the admission policy, with the proxy of the chart:
//!
//! * a control: the proxy's own pod reaches a public address on 443, and a pod no policy selects reaches another pod;
//! * a direct connection from the run pod (curl --noproxy '*') to that public address, to the API server (by its Service
//!   name, which DNS resolves, and by its address) and to another pod's IP is refused;
//! * the proxy's pod itself reaches a public address on 443 and not on 80, and no pod of the cluster, and a pod that is
//!   not a run pod cannot use the proxy;
//! * through the proxy (the HTTPS_PROXY of the template), curl reaches registry.npmjs.org, and https://example.com/ is
//!   answered 403 by the proxy, which logs the refusal (decision, host) and nothing of the request: a Proxy-Authorization
//!   header and a query sent to it are in no log line;
//! * no rule of any policy names an IPv6 range (kind is IPv4 only: IPv6 egress cannot be tried here, only the absence of a
//!   rule that would allow it).
//!
//! The refusals are retried for up to 60 s, because kindnet programs a policy a moment after it sees a pod.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::kube::{Kube, ok, plain_pod, say, tail, until};
use super::run_pods::Setup;
use crate::util::env_or;

/// The release is `coder`: the proxy is `<release>-egress` (the chart's coder.egressProxyName).
pub const PROXY: &str = "coder-egress";
const PROXY_LABEL: &str = "app.kubernetes.io/component=egress-proxy";
/// The run pod these checks ask.
pub const RUN_POD: &str = "egress-check";
const TARGET: &str = "egress-target";
const PEER: &str = "egress-peer";
pub const PODS: [&str; 3] = [RUN_POD, TARGET, PEER];
const PUBLIC: &str = "https://registry.npmjs.org/";

/// How a curl in a pod ended.
#[derive(Debug)]
struct Curl {
    exit: i32,
    /// The status of the answer, and of the proxy's answer to the CONNECT. 0 when there was none.
    http: u16,
    connect: u16,
    said: String,
}

impl Curl {
    fn parse(said: &str) -> Self {
        let last = |name: &str| {
            said.split_whitespace()
                .rev()
                .find_map(|word| word.strip_prefix(name)?.parse::<u16>().ok())
        };
        Self {
            exit: last("exit=").map_or(-1, i32::from),
            http: last("http=").unwrap_or(0),
            connect: last("connect=").unwrap_or(0),
            said: tail(said, 300),
        }
    }

    fn is_200(&self) -> Result<()> {
        if (self.exit, self.http) != (0, 200) {
            bail!("no 200: {}", self.said);
        }
        Ok(())
    }

    /// The connection was dropped (28, the timeout) or refused (7). A name that did not resolve (6) proves nothing about
    /// the network. Where nothing listens, a pod with no policy answers a reset (7) too, so there only a drop counts.
    fn is_refused(&self, only_a_drop: bool) -> Result<()> {
        match self.exit {
            28 => Ok(()),
            7 if !only_a_drop => Ok(()),
            7 => bail!(
                "the connection was reset where nothing listens, which a policy that drops packets would not do: {}",
                self.said
            ),
            6 => bail!(
                "the name did not resolve, which says nothing about the network: {}",
                self.said
            ),
            _ => bail!("the connection was not refused: {}", self.said),
        }
    }
}

/// A container curl runs in.
type At<'a> = (&'a str, &'a str);

fn curl(kube: &Kube, (pod, container): At, secs: u32, args: &[&str]) -> Result<Curl> {
    let secs = secs.to_string();
    let script = r#"curl "$@" 2>&1; echo "exit=$?""#;
    let format = "http=%{http_code} connect=%{http_connect}\n";
    let mut all = vec!["sh", "-c", script, "curl", "-sS", "-m", &secs];
    all.extend(["-o", "/dev/null", "-w", format]);
    all.extend(args);
    let out = kube.exec(pod, container, &all)?;
    if !out.success() {
        bail!("kubectl exec failed: {}", tail(&out.combined(), 300));
    }
    Ok(Curl::parse(&out.stdout))
}

struct Refusals<'a> {
    kube: &'a Kube,
    /// The cluster is known not to enforce NetworkPolicies.
    may_be_ignored: bool,
}

impl Refusals<'_> {
    fn must(&self, what: &str, at: At, only_a_drop: bool, args: &[&str]) -> Result<()> {
        let ask = || curl(self.kube, at, 6, args)?.is_refused(only_a_drop);
        if self.may_be_ignored {
            match ask() {
                Ok(()) => ok(what),
                Err(e) => println!(
                    "::warning::{what}: NOT refused ({e:#}). ADAM_TEST_CNI_MAY_IGNORE_POLICIES=1 says this cluster does not enforce NetworkPolicies, so the policies are installed and valid and their enforcement is not proven here"
                ),
            }
            return Ok(());
        }
        until(
            60,
            &format!("{what} (the network policy to be enforced)"),
            ask,
        )?;
        ok(what);
        Ok(())
    }
}

/// A listener and a client that no policy selects: the control that the pod network works. The listener is adam-egress
/// itself on 8080 (GET /healthz answers 200), a real server on a port nothing allows.
fn make_plain_pods(kube: &Kube, image: &str) -> Result<()> {
    let labelled = |mut pod: Value, name: &str| {
        pod["metadata"]["labels"] = json!({"app": name});
        pod
    };
    let mut target = plain_pod(TARGET, "target", image, &["tini", "--", "adam-egress"]);
    let container = &mut target["spec"]["containers"][0];
    container["env"] = json!([
        {"name": "EGRESS_LISTEN", "value": "0.0.0.0:8080"},
        {"name": "EGRESS_ALLOW", "value": "registry.npmjs.org"},
    ]);
    container["readinessProbe"] = json!({"httpGet": {"path": "/healthz", "port": 8080}});
    kube.apply_object(&labelled(target, TARGET))?;
    let sleeps = ["tini", "--", "sleep", "infinity"];
    kube.apply_object(&labelled(plain_pod(PEER, "peer", image, &sleeps), PEER))?;
    PODS.iter().try_for_each(|pod| kube.wait_ready(pod, 240))
}

pub fn check(setup: &Setup) -> Result<()> {
    let kube = setup.kube;
    make_plain_pods(kube, &setup.image())?;
    let first = |args: &[&str], what: &str| -> Result<String> {
        let found = kube.run(args)?;
        if found.is_empty() {
            bail!("the cluster names no {what}");
        }
        Ok(found)
    };
    let ip = "jsonpath={.status.podIP}";
    let target_ip = first(&["get", "pod", TARGET, "-o", ip], "IP of the target pod")?;
    let name = "jsonpath={.items[0].metadata.name}";
    let proxy_pod = first(&["get", "pod", "-l", PROXY_LABEL, "-o", name], "proxy pod")?;
    let proxy_ip = first(&["get", "pod", &proxy_pod, "-o", ip], "IP of the proxy pod")?;
    let target = format!("http://{target_ip}:8080/healthz");
    let host = format!("{PROXY}.{}.svc", kube.namespace);
    let proxy_url = format!("http://{host}:3128");
    let (run, peer, proxy): (At, At, At) =
        ((RUN_POD, "run"), (PEER, "peer"), (&proxy_pod, "egress"));

    check_environment(kube, &proxy_url)?;
    check_dns(kube, &host)?;

    say("the controls: the network works, so a refusal below is the policy and nothing else");
    curl(kube, peer, 10, &[&target])?
        .is_200()
        .context("a pod no policy selects does not reach the target pod")?;
    ok(format!(
        "a pod no policy selects reaches another pod ({target_ip}:8080): the pod network works"
    ));
    // Retried: the pod's policy is programmed a moment after it starts.
    until(
        60,
        "the proxy's own pod to reach a public address on 443 (the control: this cluster reaches the internet, and the proxy's policy allows it)",
        || curl(kube, proxy, 15, &[PUBLIC])?.is_200(),
    )?;
    ok(format!(
        "the proxy's own pod reaches {PUBLIC} on 443: the cluster has a way to the internet"
    ));

    say("refused: a run pod that goes around the proxy");
    let refusals = Refusals {
        kube,
        may_be_ignored: env_or("ADAM_TEST_CNI_MAY_IGNORE_POLICIES", "") == "1",
    };
    refusals.must(
        &format!("a direct connection from the run pod to a public address it resolves ({PUBLIC}) is refused"),
        run,
        false,
        &["--noproxy", "*", PUBLIC],
    )?;
    refusals.must(
        "a direct connection from the run pod to the API server by its Service name, which DNS resolves, is refused",
        run,
        false,
        &["--noproxy", "*", "-k", "https://kubernetes.default.svc/version"],
    )?;
    let default = Kube::in_default();
    let endpoint = default.run(&[
        "get",
        "endpoints",
        "kubernetes",
        "-o",
        "jsonpath={.subsets[0].addresses[0].ip}:{.subsets[0].ports[0].port}",
    ])?;
    if endpoint.len() < 2 {
        bail!("no address of the API server in the endpoints of the kubernetes Service");
    }
    refusals.must(
        &format!("... and by its address ({endpoint}) is refused"),
        run,
        false,
        &[
            "--noproxy",
            "*",
            "-k",
            &format!("https://{endpoint}/version"),
        ],
    )?;
    refusals.must(
        &format!("a direct connection from the run pod to another pod's IP ({target_ip}:8080, which the control reached) is refused"),
        run,
        false,
        &["--noproxy", "*", &target],
    )?;
    refusals.must(
        &format!("a run pod reaches the proxy's pod on its port only: a packet to another port ({proxy_ip}:8080) is dropped"),
        run,
        true,
        &["--noproxy", "*", &format!("http://{proxy_ip}:8080/healthz")],
    )?;
    refusals.must(
        "a pod that is not a run pod cannot use the proxy (its policy admits the run pods alone)",
        peer,
        false,
        &["-x", &proxy_url, PUBLIC],
    )?;
    refusals.must(
        "the proxy's own pod reaches no public address on 80 (its policy allows 443 only)",
        proxy,
        false,
        &["http://registry.npmjs.org/"],
    )?;
    refusals.must(
        &format!("... and no pod of the cluster ({target_ip}:8080)"),
        proxy,
        false,
        &[&target],
    )?;

    check_through_the_proxy(kube, run)?;
    check_the_proxy_refuses(kube, run, &proxy_url)?;
    check_no_ipv6(kube)?;

    say("clean up what the network checks made");
    let mut delete = vec!["delete", "pod", "--wait=false"];
    delete.extend(PODS);
    kube.run(&delete).map(drop)
}

fn in_run_pod(kube: &Kube, args: &[&str]) -> Result<String> {
    let out = kube.exec(RUN_POD, "run", args)?;
    if !out.success() {
        bail!(
            "{} failed in the run pod: {}",
            args.join(" "),
            tail(&out.combined(), 300)
        );
    }
    Ok(out.stdout.trim().into())
}

fn check_environment(kube: &Kube, proxy_url: &str) -> Result<()> {
    say(
        "the run pod's environment is the template's: every command it runs reaches the internet through the proxy, or not at all",
    );
    let local = "localhost,127.0.0.1";
    for (name, want) in [
        ("HTTPS_PROXY", proxy_url),
        ("https_proxy", proxy_url),
        ("HTTP_PROXY", proxy_url),
        ("http_proxy", proxy_url),
        ("NO_PROXY", local),
        ("no_proxy", local),
    ] {
        let got = in_run_pod(kube, &["printenv", name])?;
        if got != want {
            bail!("{name} in the run pod is '{got}', not '{want}'");
        }
    }
    ok(format!(
        "HTTPS_PROXY, https_proxy, HTTP_PROXY and http_proxy are {proxy_url}, NO_PROXY and no_proxy are {local}"
    ));
    Ok(())
}

fn check_dns(kube: &Kube, proxy_host: &str) -> Result<()> {
    say(
        "DNS works from the run pod (the policy allows it), for the cluster's names and the internet's",
    );
    for name in ["kubernetes.default.svc", "registry.npmjs.org", proxy_host] {
        in_run_pod(kube, &["getent", "hosts", name]).with_context(|| {
            format!("the run pod cannot resolve {name}: DNS is cut off, so the refusals below would prove nothing")
        })?;
    }
    ok(format!(
        "the run pod resolves kubernetes.default.svc, registry.npmjs.org and {proxy_host}"
    ));
    Ok(())
}

fn check_through_the_proxy(kube: &Kube, run: At) -> Result<()> {
    say(
        "allowed: what the run pod does through the proxy, with the environment the template gives it",
    );
    until(
        90,
        "curl in the run pod to reach a public address through the proxy",
        || curl(kube, run, 30, &[PUBLIC])?.is_200(),
    )?;
    ok(format!(
        "curl {PUBLIC} in the run pod answers 200 through the proxy"
    ));
    // The workspace image has no npm (another-agentic-images#35), and the image of this job plays it. The shell exits 0
    // only when it finds neither, so a `kubectl exec` that fails is a failure here, not "no npm".
    in_run_pod(
        kube,
        &[
            "sh",
            "-c",
            "if command -v npm || command -v npx; then exit 1; fi",
        ],
    )
    .context(
        "the run pod has npm or npx, or the check could not run in it: the real run image has none",
    )?;
    ok("the run pod has no npm and no npx, as the workspace image has none");
    Ok(())
}

fn check_the_proxy_refuses(kube: &Kube, run: At, proxy_url: &str) -> Result<()> {
    say(
        "refused by the proxy: a host that is not allowed gets 403, and the log has the decision and nothing of the request",
    );
    let refused = |what: &str, answer: Curl| -> Result<()> {
        if (answer.exit, answer.connect) != (56, 403) {
            bail!(
                "{what} was not refused with 403 on the CONNECT (curl 56): {}",
                answer.said
            );
        }
        Ok(())
    };
    refused(
        "https://example.com/ through the proxy",
        curl(kube, run, 20, &["https://example.com/"])?,
    )?;
    ok("curl https://example.com/ through the proxy: the CONNECT is answered 403 (curl exit 56)");
    // Requests that carry what must never reach a log: a header and a query. Plain HTTP to the proxy, as an absolute URL
    // (only HTTPS goes through, with CONNECT), and a CONNECT with the header.
    let header = "Proxy-Authorization: Basic c2VjcmV0";
    let secret = "example.com/private/path?token=secret";
    let plain = format!("http://{secret}");
    let plain = curl(kube, run, 15, &["-x", proxy_url, "-H", header, &plain])?;
    if (plain.exit, plain.http) != (0, 403) {
        bail!(
            "plain HTTP to the proxy was not answered 403: {}",
            plain.said
        );
    }
    let connect = format!("https://{secret}");
    refused(
        "a CONNECT with a Proxy-Authorization header",
        curl(kube, run, 15, &["--proxy-header", header, &connect])?,
    )?;
    ok(
        "plain HTTP (an absolute URL, a header, a query) is answered 403, and so is a CONNECT that carries the header",
    );

    let args = [
        "logs",
        "-l",
        PROXY_LABEL,
        "--all-containers",
        "--prefix",
        "--tail=-1",
    ];
    let log = until(
        30,
        "the proxy's log to hold the refusals (decision=refuse, the host, the reason)",
        || {
            let log = kube.run(&args)?;
            for want in [
                r#""host":"example.com""#,
                r#""reason":"host not allowed""#,
                r#""reason":"plain http request""#,
            ] {
                if !has_decision(&log, "refuse", want) {
                    bail!("no refusal with {want} yet");
                }
            }
            Ok(log)
        },
    )?;
    ok(
        "the proxy's log has decision=refuse for example.com (host not allowed) and for the plain HTTP request",
    );
    if !has_decision(&log, "allow", r#""host":"registry.npmjs.org""#) {
        bail!("the proxy's log has no allow line for registry.npmjs.org");
    }
    ok("... and decision=allow for registry.npmjs.org");
    for leak in [
        "secret",
        "c2VjcmV0",
        "token",
        "private/path",
        "Proxy-Authorization",
    ] {
        if let Some(line) = log.lines().find(|line| line.contains(leak)) {
            bail!("the proxy's log holds '{leak}', which only the request carried: {line}");
        }
    }
    ok("no log line holds the credential, the query or the path that the refused requests carried");
    Ok(())
}

/// Whether a line of the proxy's log has this decision and this text.
fn has_decision(log: &str, decision: &str, text: &str) -> bool {
    let decision = format!(r#""decision":"{decision}""#);
    log.lines()
        .any(|line| line.contains(&decision) && line.contains(text))
}

/// Every range the policies name.
fn ranges(policies: &Value) -> Vec<&str> {
    fn all(value: &Value) -> impl Iterator<Item = &Value> {
        value.as_array().into_iter().flatten()
    }
    all(&policies["items"])
        .flat_map(|policy| all(&policy["spec"]["egress"]).chain(all(&policy["spec"]["ingress"])))
        .flat_map(|rule| all(&rule["to"]).chain(all(&rule["from"])))
        .flat_map(|peer| {
            let block = &peer["ipBlock"];
            block["cidr"]
                .as_str()
                .into_iter()
                .chain(all(&block["except"]).filter_map(Value::as_str))
        })
        .collect()
}

fn check_no_ipv6(kube: &Kube) -> Result<()> {
    say(
        "IPv6: no rule of any policy names an IPv6 range (kind is IPv4 only, so this is the proof available: IPv6 egress is denied by the absence of a rule)",
    );
    let policies: Value =
        serde_json::from_str(&kube.run(&["get", "networkpolicy", "-o", "json"])?)?;
    let ranges = ranges(&policies);
    if ranges.is_empty() {
        bail!("the policies name no range at all: the check would prove nothing");
    }
    if let Some(range) = ranges.iter().find(|range| range.contains(':')) {
        bail!("an IPv6 range in a policy: {range}");
    }
    ok(format!(
        "the applied policies' {} ranges are IPv4 only",
        ranges.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_drop_or_a_refusal_is_refused() {
        let ended = |exit: i32| {
            Curl::parse(&format!(
                "curl: ({exit}) x\nhttp=000 connect=000\nexit={exit}\n"
            ))
        };
        assert!(ended(28).is_refused(true).is_ok());
        assert!(ended(7).is_refused(false).is_ok() && ended(7).is_refused(true).is_err());
        for exit in [0, 6, 56, 77] {
            assert!(ended(exit).is_refused(false).is_err(), "{exit}");
        }
        assert!(Curl::parse("").is_refused(false).is_err());
    }

    #[test]
    fn the_statuses_are_read_from_the_last_words() {
        let answer = Curl::parse("http=200 connect=403\nexit=56\n");
        assert_eq!((answer.http, answer.connect, answer.exit), (200, 403, 56));
        assert!(Curl::parse("http=200 connect=000\nexit=0").is_200().is_ok());
        assert!(
            Curl::parse("http=200 connect=000\nexit=1")
                .is_200()
                .is_err()
        );
    }

    #[test]
    fn the_ranges_and_their_exceptions_are_found() {
        let policies = json!({"items": [
            {"spec": {"egress": [{"to": [{"ipBlock": {"cidr": "0.0.0.0/0", "except": ["10.0.0.0/8"]}}]}]}},
            {"spec": {"ingress": [{"from": [{"ipBlock": {"cidr": "::/0"}}, {"podSelector": {}}]}]}},
        ]});
        assert_eq!(ranges(&policies), ["0.0.0.0/0", "10.0.0.0/8", "::/0"]);
    }

    #[test]
    fn a_decision_and_its_host_are_on_one_line() {
        let log =
            "{\"decision\":\"allow\",\"host\":\"a\"}\n{\"decision\":\"refuse\",\"host\":\"b\"}";
        assert!(has_decision(log, "refuse", "\"host\":\"b\""));
        assert!(!has_decision(log, "refuse", "\"host\":\"a\""));
    }
}
