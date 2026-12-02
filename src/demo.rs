//! A realistic fake cluster: the same data feeds `rudder --demo`, the screenshots and the
//! engine tests. Everything is relative to "now", so ages look natural.

use serde_json::{Value, json};

use crate::fake::FakeCluster;
use crate::kinds::builtin;
use crate::timefmt::{fmt_rfc3339, now_secs};

fn ts(ago: i64) -> String {
    fmt_rfc3339(now_secs() - ago)
}

const MIN: i64 = 60;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

#[derive(Clone, Copy, PartialEq)]
pub enum St {
    Running,
    CrashLoop,
    Pending,
    Completed,
    ImagePull,
    OomKilled,
}

#[allow(clippy::too_many_arguments)]
fn pod(
    ns: &str,
    name: &str,
    node: &str,
    owner: (&str, &str, &str),
    app: &str,
    st: St,
    age: i64,
    containers: &[&str],
) -> Value {
    let ip = format!(
        "10.244.{}.{}",
        node.len() % 4 + 1,
        10 + name.len() * 7 % 200
    );
    let statuses: Vec<Value> = containers
        .iter()
        .map(|c| match st {
            St::Running => json!({"name": c, "ready": true, "restartCount": 0, "image": format!("registry.example.com/{app}:1.14.2"),
                "started": true, "state": {"running": {"startedAt": ts(age)}}}),
            St::CrashLoop => json!({"name": c, "ready": false, "restartCount": 14, "image": format!("registry.example.com/{app}:1.14.2"),
                "state": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off 5m0s restarting failed container"}},
                "lastState": {"terminated": {"exitCode": 1, "reason": "Error", "startedAt": ts(10 * MIN), "finishedAt": ts(10 * MIN - 3)}}}),
            St::OomKilled => json!({"name": c, "ready": true, "restartCount": 6, "image": format!("registry.example.com/{app}:1.14.2"),
                "state": {"running": {"startedAt": ts(3 * MIN)}},
                "lastState": {"terminated": {"exitCode": 137, "reason": "OOMKilled", "startedAt": ts(40 * MIN), "finishedAt": ts(3 * MIN)}}}),
            St::ImagePull => json!({"name": c, "ready": false, "restartCount": 0, "image": format!("registry.example.com/{app}:9.9.9"),
                "state": {"waiting": {"reason": "ImagePullBackOff", "message": "Back-off pulling image"}}}),
            St::Completed => json!({"name": c, "ready": false, "restartCount": 0, "image": format!("registry.example.com/{app}:1.14.2"),
                "state": {"terminated": {"exitCode": 0, "reason": "Completed", "startedAt": ts(age), "finishedAt": ts(age - 40)}}}),
            St::Pending => Value::Null,
        })
        .filter(|v| !v.is_null())
        .collect();
    let phase = match st {
        St::Pending | St::ImagePull => "Pending",
        St::Completed => "Succeeded",
        _ => "Running",
    };
    let ready = st == St::Running || st == St::OomKilled;
    let mut conditions = vec![
        json!({"type": "PodScheduled", "status": if st == St::Pending {"False"} else {"True"}, "lastTransitionTime": ts(age),
        "reason": if st == St::Pending {"Unschedulable"} else {""},
        "message": if st == St::Pending {"0/4 nodes are available: 4 Insufficient cpu. preemption: 0/4 nodes are available: 4 No preemption victims found for incoming pod."} else {""}}),
    ];
    if st != St::Pending {
        conditions
            .push(json!({"type": "Initialized", "status": "True", "lastTransitionTime": ts(age)}));
        conditions.push(json!({"type": "Ready", "status": if ready {"True"} else {"False"}, "lastTransitionTime": ts(age / 2 + 1),
            "reason": if ready {""} else {"ContainersNotReady"}}));
        conditions.push(json!({"type": "ContainersReady", "status": if ready {"True"} else {"False"}, "lastTransitionTime": ts(age / 2 + 1)}));
    }
    let specs: Vec<Value> = containers
        .iter()
        .map(|c| {
            json!({"name": c, "image": format!("registry.example.com/{app}:{}", if st == St::ImagePull {"9.9.9"} else {"1.14.2"}),
                "ports": [{"containerPort": 8080, "protocol": "TCP", "name": "http"}],
                "resources": {"requests": {"cpu": "100m", "memory": "128Mi"}, "limits": {"memory": "512Mi"}},
                "env": [{"name": "LOG_LEVEL", "value": "info"}, {"name": "DATABASE_URL", "valueFrom": {"secretKeyRef": {"name": "db-credentials", "key": "url"}}}]})
        })
        .collect();
    let mut status = json!({"phase": phase, "qosClass": "Burstable", "conditions": conditions, "containerStatuses": statuses});
    if st != St::Pending {
        status["podIP"] = json!(ip);
        status["hostIP"] = json!("192.168.10.20");
        status["startTime"] = json!(ts(age));
    }
    let mut spec = json!({"containers": specs, "restartPolicy": if st == St::Completed {"OnFailure"} else {"Always"},
        "serviceAccountName": "default", "terminationGracePeriodSeconds": 30});
    if st != St::Pending {
        spec["nodeName"] = json!(node);
    }
    json!({"apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": name, "namespace": ns, "uid": format!("uid-{name}"), "creationTimestamp": ts(age),
            "labels": {"app": app, "app.kubernetes.io/name": app},
            "ownerReferences": [{"apiVersion": owner.2, "kind": owner.0, "name": owner.1, "controller": true, "uid": format!("uid-{}", owner.1)}]},
        "spec": spec, "status": status})
}

fn workload(
    kind: &str,
    api: &str,
    ns: &str,
    name: &str,
    replicas: i64,
    ready: i64,
    age: i64,
) -> Value {
    let mut v = json!({"apiVersion": api, "kind": kind,
        "metadata": {"name": name, "namespace": ns, "uid": format!("uid-{name}"), "creationTimestamp": ts(age),
            "labels": {"app": name}, "annotations": {"deployment.kubernetes.io/revision": "3"}},
        "spec": {"replicas": replicas, "selector": {"matchLabels": {"app": name}},
            "template": {"metadata": {"labels": {"app": name}}, "spec": {"containers": [{"name": name, "image": format!("registry.example.com/{name}:1.14.2")}]}}},
        "status": {"replicas": replicas, "readyReplicas": ready, "updatedReplicas": replicas, "availableReplicas": ready,
            "conditions": [{"type": "Available", "status": if ready > 0 {"True"} else {"False"}, "reason": "MinimumReplicasAvailable",
                "lastUpdateTime": ts(age / 2), "lastTransitionTime": ts(age / 2), "message": "Deployment has minimum availability."}]}});
    if kind == "Deployment" {
        v["spec"]["strategy"] = json!({"type": "RollingUpdate", "rollingUpdate": {"maxSurge": "25%", "maxUnavailable": "25%"}});
    }
    v
}

fn service(ns: &str, name: &str, ty: &str, port: i64, age: i64) -> Value {
    let mut spec = json!({"type": ty, "clusterIP": format!("10.96.{}.{}", name.len() % 8, 10 + name.len() * 11 % 200),
        "selector": {"app": name}, "ports": [{"name": "http", "port": port, "targetPort": "http", "protocol": "TCP"}]});
    if ty == "ClusterIP" && name == "kube-dns" {
        spec["clusterIP"] = json!("10.96.0.10");
    }
    let mut v = json!({"apiVersion": "v1", "kind": "Service", "metadata": {"name": name, "namespace": ns, "uid": format!("uid-svc-{name}"), "creationTimestamp": ts(age)}, "spec": spec});
    if ty == "LoadBalancer" {
        v["status"] = json!({"loadBalancer": {"ingress": [{"ip": "203.0.113.40"}]}});
    }
    v
}

#[allow(clippy::too_many_arguments)]
fn event(
    ns: &str,
    name: &str,
    ty: &str,
    reason: &str,
    msg: &str,
    kind: &str,
    obj: &str,
    count: i64,
    ago: i64,
) -> Value {
    json!({"apiVersion": "v1", "kind": "Event", "metadata": {"name": name, "namespace": ns, "uid": format!("uid-ev-{name}"), "creationTimestamp": ts(ago)},
        "type": ty, "reason": reason, "message": msg, "count": count,
        "involvedObject": {"kind": kind, "name": obj, "namespace": ns, "uid": match (kind, obj) {
            ("Job", "migrate-schema-v42") => "uid-job-migrate".to_string(),
            ("PersistentVolumeClaim", o) => format!("uid-pvc-{o}"),
            (_, o) => format!("uid-{o}"),
        }},
        "firstTimestamp": ts(ago + 5 * MIN), "lastTimestamp": ts(ago),
        "source": {"component": if kind == "Pod" && reason == "FailedScheduling" {"default-scheduler"} else {"kubelet"}}})
}

fn log_text(app: &str, crash: bool) -> String {
    let mut out = String::new();
    let lines = [
        ("INFO", "server listening on :8080"),
        ("INFO", "connected to postgres at db.shop.svc:5432"),
        ("INFO", "GET /healthz 200 0.4ms"),
        ("INFO", "GET /api/v1/products?limit=24 200 12.8ms"),
        ("INFO", "POST /api/v1/cart 201 31.2ms"),
        (
            "WARN",
            "slow query: SELECT * FROM orders WHERE user_id = $1 took 412ms",
        ),
        ("INFO", "GET /api/v1/orders/8812 200 9.1ms"),
        ("INFO", "cache hit ratio 0.93 (window 60s)"),
        (
            "ERROR",
            "upstream payments.shop.svc timeout after 2000ms, retrying (1/3)",
        ),
        ("INFO", "retry succeeded"),
        ("INFO", "GET /healthz 200 0.3ms"),
        ("DEBUG", "gc cycle finished: 3.1 MiB reclaimed"),
    ];
    for i in 0..60 {
        let (lvl, msg) = lines[i % lines.len()];
        out.push_str(&format!(
            "2026-12-01T10:{:02}:{:02}Z {lvl:<5} {app}: {msg}\n",
            (i / 6) % 60,
            (i * 10) % 60
        ));
    }
    if crash {
        out.push_str("2026-12-01T10:12:01Z ERROR worker: failed to reach queue amqp://rabbitmq.shop.svc:5672: connection refused\n");
        out.push_str(
            "2026-12-01T10:12:01Z FATAL worker: giving up after 5 attempts, exiting with code 1\n",
        );
    }
    out
}

fn node(name: &str, role: &str, age: i64, ready: bool, cordoned: bool, ip: &str) -> Value {
    let mut labels = json!({"kubernetes.io/hostname": name, "kubernetes.io/os": "linux", "kubernetes.io/arch": "amd64"});
    if role == "control-plane" {
        labels["node-role.kubernetes.io/control-plane"] = json!("");
    }
    let mut v = json!({"apiVersion": "v1", "kind": "Node",
        "metadata": {"name": name, "uid": format!("uid-{name}"), "creationTimestamp": ts(age), "labels": labels},
        "spec": {"podCIDR": "10.244.0.0/24"},
        "status": {"capacity": {"cpu": "8", "memory": "32768Mi", "pods": "110"}, "allocatable": {"cpu": "7910m", "memory": "31500Mi", "pods": "110"},
            "conditions": [
                {"type": "MemoryPressure", "status": "False", "reason": "KubeletHasSufficientMemory", "lastTransitionTime": ts(age)},
                {"type": "DiskPressure", "status": "False", "reason": "KubeletHasNoDiskPressure", "lastTransitionTime": ts(age)},
                {"type": "PIDPressure", "status": "False", "reason": "KubeletHasSufficientPID", "lastTransitionTime": ts(age)},
                {"type": "Ready", "status": if ready {"True"} else {"False"}, "reason": if ready {"KubeletReady"} else {"KubeletNotReady"},
                    "message": if ready {"kubelet is posting ready status"} else {"container runtime network not ready"}, "lastTransitionTime": ts(if ready {age} else {7 * MIN})}],
            "addresses": [{"type": "InternalIP", "address": ip}, {"type": "Hostname", "address": name}],
            "nodeInfo": {"kubeletVersion": "v1.34.1", "osImage": "Ubuntu 24.04.2 LTS", "kernelVersion": "6.8.0-60-generic",
                "containerRuntimeVersion": "containerd://2.0.4", "architecture": "amd64", "operatingSystem": "linux"}}});
    if cordoned {
        v["spec"]["unschedulable"] = json!(true);
    }
    v
}

/// The demo cluster ("prod-eu"): 4 nodes, 6 namespaces, ~40 pods with a few things wrong.
pub fn cluster() -> FakeCluster {
    let f = FakeCluster::new();
    let k = |p: &str| builtin(p).expect("builtin kind");
    let (pods, deployments, replicasets) = (k("pods"), k("deployments"), k("replicasets"));
    let (statefulsets, daemonsets) = (k("statefulsets"), k("daemonsets"));

    for (name, age) in [
        ("default", 90),
        ("kube-system", 90),
        ("shop", 60),
        ("monitoring", 45),
        ("ingress-nginx", 60),
        ("cert-manager", 60),
    ] {
        f.add(&k("namespaces"), json!({"apiVersion": "v1", "kind": "Namespace", "metadata": {"name": name, "uid": format!("uid-ns-{name}"),
            "creationTimestamp": ts(age * DAY), "labels": {"kubernetes.io/metadata.name": name}}, "status": {"phase": "Active"}}));
    }

    let nodes = [
        ("cp-1", "control-plane", false, "192.168.10.10"),
        ("worker-1", "worker", false, "192.168.10.20"),
        ("worker-2", "worker", false, "192.168.10.21"),
        ("worker-3", "worker", true, "192.168.10.22"),
    ];
    for (n, role, cordoned, ip) in nodes {
        f.add(&k("nodes"), node(n, role, 90 * DAY, true, cordoned, ip));
    }

    // (ns, name, replicas, ready, container names, app)
    #[allow(clippy::type_complexity)]
    let apps: [(&str, &str, i64, &[(St, &str)]); 9] = [
        (
            "shop",
            "web",
            3,
            &[
                (St::Running, "w1"),
                (St::Running, "w2"),
                (St::Running, "w3"),
            ],
        ),
        (
            "shop",
            "api",
            3,
            &[
                (St::Running, "a1"),
                (St::OomKilled, "a2"),
                (St::Running, "a3"),
            ],
        ),
        (
            "shop",
            "worker",
            2,
            &[(St::CrashLoop, "k1"), (St::Running, "k2")],
        ),
        (
            "shop",
            "checkout",
            2,
            &[(St::Running, "c1"), (St::Pending, "c2")],
        ),
        ("shop", "recommender", 1, &[(St::ImagePull, "r1")]),
        ("monitoring", "grafana", 1, &[(St::Running, "g1")]),
        (
            "ingress-nginx",
            "ingress-nginx-controller",
            2,
            &[(St::Running, "n1"), (St::Running, "n2")],
        ),
        (
            "kube-system",
            "coredns",
            2,
            &[(St::Running, "d1"), (St::Running, "d2")],
        ),
        ("cert-manager", "cert-manager", 1, &[(St::Running, "m1")]),
    ];
    let nodes_rr = ["worker-1", "worker-2", "worker-3"];
    let mut rr = 0usize;
    for (ns, name, replicas, pod_states) in apps {
        let age = 14 * DAY;
        let ready = pod_states
            .iter()
            .filter(|(s, _)| matches!(s, St::Running | St::OomKilled))
            .count() as i64;
        f.add(
            &deployments,
            workload("Deployment", "apps/v1", ns, name, replicas, ready, age),
        );
        let rs = format!("{name}-6d5f7c9b8");
        let mut rsv = workload("ReplicaSet", "apps/v1", ns, &rs, replicas, ready, age);
        rsv["metadata"]["ownerReferences"] = json!([{"apiVersion": "apps/v1", "kind": "Deployment", "name": name, "controller": true, "uid": format!("uid-{name}")}]);
        f.add(&replicasets, rsv);
        for (st, suffix) in pod_states {
            let pname = format!("{rs}-{suffix}x{}", suffix.len());
            let n = nodes_rr[rr % 3];
            rr += 1;
            let containers: &[&str] = if name == "api" {
                &["api", "metrics"]
            } else {
                &[name]
            };
            let p = pod(
                ns,
                &pname,
                n,
                ("ReplicaSet", &rs, "apps/v1"),
                name,
                *st,
                2 * DAY + rr as i64 * 600,
                containers,
            );
            f.add(&pods, p);
            for c in containers {
                f.set_log(ns, &pname, c, &log_text(name, *st == St::CrashLoop));
            }
        }
    }

    // StatefulSets
    for (ns, name, replicas) in [
        ("shop", "redis", 3i64),
        ("shop", "postgres", 1),
        ("monitoring", "prometheus", 1),
    ] {
        f.add(
            &statefulsets,
            workload(
                "StatefulSet",
                "apps/v1",
                ns,
                name,
                replicas,
                replicas,
                30 * DAY,
            ),
        );
        for i in 0..replicas {
            let pname = format!("{name}-{i}");
            f.add(
                &pods,
                pod(
                    ns,
                    &pname,
                    nodes_rr[i as usize % 3],
                    ("StatefulSet", name, "apps/v1"),
                    name,
                    St::Running,
                    30 * DAY - i * HOUR,
                    &[name],
                ),
            );
            f.set_log(ns, &pname, name, &log_text(name, false));
        }
    }
    // DaemonSets
    for (ns, name) in [
        ("kube-system", "kube-proxy"),
        ("monitoring", "node-exporter"),
    ] {
        let mut ds = workload("DaemonSet", "apps/v1", ns, name, 0, 0, 90 * DAY);
        ds["status"] = json!({"desiredNumberScheduled": 4, "currentNumberScheduled": 4, "numberReady": 4, "updatedNumberScheduled": 4, "numberAvailable": 4, "numberMisscheduled": 0});
        f.add(&daemonsets, ds);
        for (i, n) in ["cp-1", "worker-1", "worker-2", "worker-3"]
            .iter()
            .enumerate()
        {
            let pname = format!("{name}-{}", ["x7k2p", "m9d4q", "t5c8w", "h2v6j"][i]);
            f.add(
                &pods,
                pod(
                    ns,
                    &pname,
                    n,
                    ("DaemonSet", name, "apps/v1"),
                    name,
                    St::Running,
                    30 * DAY,
                    &[name],
                ),
            );
            f.set_log(ns, &pname, name, &log_text(name, false));
        }
    }

    // CronJobs and Jobs
    for (name, sched) in [
        ("nightly-report", "0 2 * * *"),
        ("db-backup", "*/30 * * * *"),
    ] {
        let ago = if name == "db-backup" {
            12 * MIN
        } else {
            8 * HOUR
        };
        f.add(&k("cronjobs"), json!({"apiVersion": "batch/v1", "kind": "CronJob",
            "metadata": {"name": name, "namespace": "shop", "uid": format!("uid-cj-{name}"), "creationTimestamp": ts(40 * DAY)},
            "spec": {"schedule": sched, "concurrencyPolicy": "Forbid", "suspend": false,
                "jobTemplate": {"spec": {"template": {"spec": {"restartPolicy": "OnFailure",
                    "containers": [{"name": name, "image": format!("registry.example.com/{name}:2.3.0")}]}}}}},
            "status": {"lastScheduleTime": ts(ago), "lastSuccessfulTime": ts(ago)}}));
        let jname = format!(
            "{name}-2891{}",
            if name == "db-backup" { "44" } else { "12" }
        );
        f.add(&k("jobs"), json!({"apiVersion": "batch/v1", "kind": "Job",
            "metadata": {"name": jname, "namespace": "shop", "uid": format!("uid-job-{jname}"), "creationTimestamp": ts(ago),
                "ownerReferences": [{"apiVersion": "batch/v1", "kind": "CronJob", "name": name, "controller": true, "uid": format!("uid-cj-{name}")}]},
            "spec": {"completions": 1, "parallelism": 1},
            "status": {"succeeded": 1, "startTime": ts(ago), "completionTime": ts(ago - 94),
                "conditions": [{"type": "Complete", "status": "True", "lastTransitionTime": ts(ago - 94)}]}}));
        let pname = format!("{jname}-q8z4d");
        f.add(
            &pods,
            pod(
                "shop",
                &pname,
                "worker-2",
                ("Job", &jname, "batch/v1"),
                name,
                St::Completed,
                ago,
                &[name],
            ),
        );
        f.set_log("shop", &pname, name, &log_text(name, false));
    }
    f.add(&k("jobs"), json!({"apiVersion": "batch/v1", "kind": "Job",
        "metadata": {"name": "migrate-schema-v42", "namespace": "shop", "uid": "uid-job-migrate", "creationTimestamp": ts(3 * HOUR)},
        "spec": {"completions": 1, "backoffLimit": 3},
        "status": {"failed": 4, "startTime": ts(3 * HOUR),
            "conditions": [{"type": "Failed", "status": "True", "reason": "BackoffLimitExceeded", "message": "Job has reached the specified backoff limit", "lastTransitionTime": ts(2 * HOUR)}]}}));

    // Services and ingresses
    for (ns, name, ty, port) in [
        ("default", "kubernetes", "ClusterIP", 443),
        ("shop", "web", "ClusterIP", 80),
        ("shop", "api", "ClusterIP", 8080),
        ("shop", "redis", "ClusterIP", 6379),
        ("shop", "postgres", "ClusterIP", 5432),
        ("monitoring", "grafana", "ClusterIP", 3000),
        (
            "ingress-nginx",
            "ingress-nginx-controller",
            "LoadBalancer",
            80,
        ),
        ("kube-system", "kube-dns", "ClusterIP", 53),
    ] {
        f.add(&k("services"), service(ns, name, ty, port, 60 * DAY));
    }
    f.add(&k("ingresses"), json!({"apiVersion": "networking.k8s.io/v1", "kind": "Ingress",
        "metadata": {"name": "shop", "namespace": "shop", "uid": "uid-ing-shop", "creationTimestamp": ts(30 * DAY)},
        "spec": {"ingressClassName": "nginx", "tls": [{"hosts": ["shop.example.com"], "secretName": "shop-tls"}],
            "rules": [{"host": "shop.example.com", "http": {"paths": [
                {"path": "/", "pathType": "Prefix", "backend": {"service": {"name": "web", "port": {"number": 80}}}},
                {"path": "/api", "pathType": "Prefix", "backend": {"service": {"name": "api", "port": {"number": 8080}}}}]}}]},
        "status": {"loadBalancer": {"ingress": [{"ip": "203.0.113.40"}]}}}));

    // Config and storage
    f.add(&k("configmaps"), json!({"apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": "api-config", "namespace": "shop", "uid": "uid-cm-api", "creationTimestamp": ts(30 * DAY)},
        "data": {"LOG_LEVEL": "info", "FEATURE_FLAGS": "checkout-v2,recs", "app.yaml": "server:\n  port: 8080\n  timeoutSeconds: 30\n"}}));
    f.add(&k("configmaps"), json!({"apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": "kube-root-ca.crt", "namespace": "shop", "uid": "uid-cm-ca", "creationTimestamp": ts(60 * DAY)},
        "data": {"ca.crt": "-----BEGIN CERTIFICATE-----\nMIIC...\n-----END CERTIFICATE-----\n"}}));
    use base64::Engine as _;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    f.add(&k("secrets"), json!({"apiVersion": "v1", "kind": "Secret", "type": "Opaque",
        "metadata": {"name": "db-credentials", "namespace": "shop", "uid": "uid-sec-db", "creationTimestamp": ts(30 * DAY)},
        "data": {"username": b64("shop_app"), "password": b64("correct-horse-battery-staple"), "url": b64("postgres://shop_app@postgres.shop.svc:5432/shop")}}));
    f.add(&k("secrets"), json!({"apiVersion": "v1", "kind": "Secret", "type": "kubernetes.io/tls",
        "metadata": {"name": "shop-tls", "namespace": "shop", "uid": "uid-sec-tls", "creationTimestamp": ts(20 * DAY)},
        "data": {"tls.crt": b64("-----BEGIN CERTIFICATE-----\nMIIDdemo\n-----END CERTIFICATE-----\n"), "tls.key": b64("-----BEGIN PRIVATE KEY-----\nMIIEdemo\n-----END PRIVATE KEY-----\n")}}));
    for (i, (name, size)) in [
        ("data-redis-0", "8Gi"),
        ("data-redis-1", "8Gi"),
        ("data-postgres-0", "50Gi"),
    ]
    .iter()
    .enumerate()
    {
        let pv = format!("pvc-7f3a{i}c1e");
        f.add(&k("persistentvolumeclaims"), json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
            "metadata": {"name": name, "namespace": "shop", "uid": format!("uid-pvc-{name}"), "creationTimestamp": ts(30 * DAY)},
            "spec": {"accessModes": ["ReadWriteOnce"], "storageClassName": "fast-ssd", "volumeName": pv, "resources": {"requests": {"storage": size}}},
            "status": {"phase": "Bound", "capacity": {"storage": size}, "accessModes": ["ReadWriteOnce"]}}));
        f.add(&k("persistentvolumes"), json!({"apiVersion": "v1", "kind": "PersistentVolume",
            "metadata": {"name": pv, "uid": format!("uid-pv-{i}"), "creationTimestamp": ts(30 * DAY)},
            "spec": {"capacity": {"storage": size}, "accessModes": ["ReadWriteOnce"], "persistentVolumeReclaimPolicy": "Delete", "storageClassName": "fast-ssd",
                "claimRef": {"namespace": "shop", "name": name}},
            "status": {"phase": "Bound"}}));
    }
    f.add(&k("persistentvolumeclaims"), json!({"apiVersion": "v1", "kind": "PersistentVolumeClaim",
        "metadata": {"name": "uploads", "namespace": "shop", "uid": "uid-pvc-uploads", "creationTimestamp": ts(2 * HOUR)},
        "spec": {"accessModes": ["ReadWriteMany"], "storageClassName": "nfs", "resources": {"requests": {"storage": "100Gi"}}},
        "status": {"phase": "Pending"}}));

    // Events
    f.add(
        &k("events"),
        event(
            "shop",
            "worker.1",
            "Warning",
            "BackOff",
            "Back-off restarting failed container worker in pod worker-6d5f7c9b8-k1x2",
            "Pod",
            "worker-6d5f7c9b8-k1x2",
            142,
            20,
        ),
    );
    f.add(&k("events"), event("shop", "checkout.1", "Warning", "FailedScheduling", "0/4 nodes are available: 4 Insufficient cpu. preemption: 0/4 nodes are available: 4 No preemption victims found for incoming pod.", "Pod", "checkout-6d5f7c9b8-c2x2", 38, 90));
    f.add(&k("events"), event("shop", "recommender.1", "Warning", "Failed", "Failed to pull image \"registry.example.com/recommender:9.9.9\": rpc error: code = NotFound desc = manifest unknown", "Pod", "recommender-6d5f7c9b8-r1x2", 21, 240));
    f.add(
        &k("events"),
        event(
            "shop",
            "api.1",
            "Warning",
            "OOMKilling",
            "Memory cgroup out of memory: Killed process 4121 (api) total-vm:1204564kB",
            "Pod",
            "api-6d5f7c9b8-a2x2",
            6,
            3 * MIN,
        ),
    );
    f.add(
        &k("events"),
        event(
            "shop",
            "web.1",
            "Normal",
            "ScalingReplicaSet",
            "Scaled up replica set web-6d5f7c9b8 to 3",
            "Deployment",
            "web",
            1,
            2 * DAY,
        ),
    );
    f.add(
        &k("events"),
        event(
            "shop",
            "mig.1",
            "Warning",
            "BackoffLimitExceeded",
            "Job has reached the specified backoff limit",
            "Job",
            "migrate-schema-v42",
            1,
            2 * HOUR,
        ),
    );
    f.add(
        &k("events"),
        event(
            "shop",
            "pvc.1",
            "Warning",
            "ProvisioningFailed",
            "storageclass.storage.k8s.io \"nfs\" not found",
            "PersistentVolumeClaim",
            "uploads",
            12,
            30 * MIN,
        ),
    );
    f.add(
        &k("events"),
        event(
            "default",
            "node.1",
            "Normal",
            "NodeNotSchedulable",
            "Node worker-3 status is now: NodeNotSchedulable",
            "Node",
            "worker-3",
            1,
            HOUR,
        ),
    );

    // CRD + custom resources (cert-manager Certificates)
    f.add_raw("apiextensions.k8s.io", "customresourcedefinitions", json!({"apiVersion": "apiextensions.k8s.io/v1", "kind": "CustomResourceDefinition",
        "metadata": {"name": "certificates.cert-manager.io", "uid": "uid-crd-cert", "creationTimestamp": ts(60 * DAY)},
        "spec": {"group": "cert-manager.io", "scope": "Namespaced",
            "names": {"kind": "Certificate", "plural": "certificates", "singular": "certificate"},
            "versions": [{"name": "v1", "served": true, "storage": true, "additionalPrinterColumns": [
                {"name": "Ready", "type": "string", "jsonPath": ".status.conditions[?(@.type==\"Ready\")].status"},
                {"name": "Secret", "type": "string", "jsonPath": ".spec.secretName"},
                {"name": "Issuer", "type": "string", "jsonPath": ".spec.issuerRef.name"}]}]}}));
    for (name, ready) in [("shop-tls", "True"), ("grafana-tls", "False")] {
        f.add_raw("cert-manager.io", "certificates", json!({"apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": name, "namespace": if name == "shop-tls" {"shop"} else {"monitoring"}, "uid": format!("uid-cert-{name}"), "creationTimestamp": ts(20 * DAY)},
            "spec": {"secretName": name, "issuerRef": {"name": "letsencrypt-prod", "kind": "ClusterIssuer"}, "dnsNames": [format!("{name}.example.com")]},
            "status": {"conditions": [{"type": "Ready", "status": ready, "reason": if ready == "True" {"Ready"} else {"Pending"},
                "message": if ready == "True" {"Certificate is up to date and has not expired"} else {"Issuing certificate as Secret does not exist"}}]}}));
    }

    // metrics-server
    let all_pods: Vec<(String, String)> = f.list_names(&pods);
    for (i, (ns, name)) in all_pods.iter().enumerate() {
        let cpu = 12 + (i * 37 % 180);
        let mem = 40 + (i * 53 % 300);
        f.add_raw("metrics.k8s.io", "pods", json!({"apiVersion": "metrics.k8s.io/v1beta1", "kind": "PodMetrics",
            "metadata": {"name": name, "namespace": ns, "creationTimestamp": ts(30)},
            "timestamp": ts(30), "window": "15s",
            "containers": [{"name": "main", "usage": {"cpu": format!("{cpu}m"), "memory": format!("{mem}Mi")}}]}));
    }
    for (i, (n, ..)) in nodes.iter().enumerate() {
        f.add_raw("metrics.k8s.io", "nodes", json!({"apiVersion": "metrics.k8s.io/v1beta1", "kind": "NodeMetrics",
            "metadata": {"name": n, "creationTimestamp": ts(30)}, "timestamp": ts(30), "window": "15s",
            "usage": {"cpu": format!("{}m", 600 + i * 410), "memory": format!("{}Mi", 6200 + i * 2100)}}));
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::{pod_is_problem, pod_status};

    #[test]
    fn demo_cluster_is_populated_and_has_problems() {
        let f = cluster();
        let pods = builtin("pods").unwrap();
        assert!(f.count(&pods) >= 30);
        assert_eq!(f.count(&builtin("nodes").unwrap()), 4);
        let w = f.get(&pods, "shop", "worker-6d5f7c9b8-k1x2").unwrap();
        assert_eq!(pod_status(&w).text, "CrashLoopBackOff");
        assert!(pod_is_problem(&w));
        let c = f.get(&pods, "shop", "checkout-6d5f7c9b8-c2x2").unwrap();
        assert_eq!(pod_status(&c).text, "Pending");
    }
}
