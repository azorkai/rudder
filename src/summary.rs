//! Detail panel content derived from a raw object: facts, containers, conditions, owners.
//! Secrets are masked here: values only leave this module through [`reveal_secret`].

use base64::Engine as _;
use serde_json::Value;

use crate::columns::{
    Tone, arr, at, n, node_roles, obj_name, pod_status, pretty_quantity, s, tone_for_status,
};
use crate::kinds::KindRef;
use crate::timefmt::{age_of, parse_rfc3339};

#[derive(Clone, Debug, Default)]
pub struct ContainerInfo {
    pub name: String,
    pub image: String,
    pub state: String,
    pub tone: Tone,
    pub ready: bool,
    pub restarts: i64,
    pub init: bool,
    pub ports: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Condition {
    pub kind: String,
    pub status: String,
    pub reason: String,
    pub message: String,
    pub since: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerRef {
    pub api_version: String,
    pub kind: String,
    pub name: String,
    pub controller: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub facts: Vec<(String, String)>,
    pub containers: Vec<ContainerInfo>,
    pub conditions: Vec<Condition>,
    pub labels: Vec<(String, String)>,
    pub annotations: Vec<(String, String)>,
    pub owners: Vec<OwnerRef>,
}

fn kv(v: &Value, path: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = at(v, path)
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, x)| {
                    (
                        k.clone(),
                        x.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| x.to_string()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn selector_text(v: &Value, path: &str) -> String {
    let mut parts: Vec<String> = kv(v, &format!("{path}.matchLabels"))
        .into_iter()
        .map(|(k, x)| format!("{k}={x}"))
        .collect();
    for e in arr(v, &format!("{path}.matchExpressions")) {
        let vals: Vec<&str> = arr(e, "values").iter().filter_map(Value::as_str).collect();
        parts.push(format!(
            "{} {} ({})",
            s(e, "key"),
            s(e, "operator"),
            vals.join(",")
        ));
    }
    if parts.is_empty() {
        // Services use a flat map.
        parts = kv(v, path)
            .into_iter()
            .map(|(k, x)| format!("{k}={x}"))
            .collect();
    }
    parts.join(", ")
}

fn container_state(cs: &Value) -> (String, Tone) {
    let st = at(cs, "state");
    if st.get("running").is_some() {
        return ("Running".into(), Tone::Ok);
    }
    if let Some(w) = st.get("waiting") {
        let r = s(w, "reason");
        let r = if r.is_empty() { "Waiting" } else { r };
        return (r.into(), tone_for_status(r));
    }
    if let Some(t) = st.get("terminated") {
        let r = s(t, "reason");
        let code = n(t, "exitCode");
        let text = if r.is_empty() {
            format!("Terminated (exit {code})")
        } else {
            format!("{r} (exit {code})")
        };
        let tone = if code == 0 { Tone::Muted } else { Tone::Bad };
        return (text, tone);
    }
    ("Unknown".into(), Tone::Muted)
}

pub fn containers(pod: &Value) -> Vec<ContainerInfo> {
    let mut out = Vec::new();
    for (group, init) in [("initContainers", true), ("containers", false)] {
        let statuses = if init {
            arr(pod, "status.initContainerStatuses")
        } else {
            arr(pod, "status.containerStatuses")
        };
        for c in arr(pod, &format!("spec.{group}")) {
            let cs = statuses.iter().find(|x| s(x, "name") == s(c, "name"));
            let (state, tone) = cs
                .map(container_state)
                .unwrap_or(("Waiting".into(), Tone::Warn));
            out.push(ContainerInfo {
                name: s(c, "name").into(),
                image: s(c, "image").into(),
                state,
                tone,
                ready: cs.is_some_and(|x| at(x, "ready").as_bool() == Some(true)),
                restarts: cs.map(|x| n(x, "restartCount")).unwrap_or(0),
                init,
                ports: arr(c, "ports")
                    .iter()
                    .map(|p| {
                        format!(
                            "{}/{}",
                            n(p, "containerPort"),
                            if s(p, "protocol").is_empty() {
                                "TCP"
                            } else {
                                s(p, "protocol")
                            }
                        )
                    })
                    .collect(),
            });
        }
    }
    out
}

/// Container ports declared by a pod as `(container, port, protocol)`.
pub fn pod_ports(pod: &Value) -> Vec<(String, u16, String)> {
    let mut out = Vec::new();
    for c in arr(pod, "spec.containers") {
        for p in arr(c, "ports") {
            let port = n(p, "containerPort");
            if (1..=65535).contains(&port) {
                out.push((
                    s(c, "name").to_string(),
                    port as u16,
                    if s(p, "protocol").is_empty() {
                        "TCP".into()
                    } else {
                        s(p, "protocol").to_string()
                    },
                ));
            }
        }
    }
    out
}

pub fn owners(v: &Value) -> Vec<OwnerRef> {
    arr(v, "metadata.ownerReferences")
        .iter()
        .map(|o| OwnerRef {
            api_version: s(o, "apiVersion").into(),
            kind: s(o, "kind").into(),
            name: s(o, "name").into(),
            controller: at(o, "controller").as_bool() == Some(true),
        })
        .collect()
}

pub fn conditions(v: &Value) -> Vec<Condition> {
    arr(v, "status.conditions")
        .iter()
        .map(|c| Condition {
            kind: s(c, "type").into(),
            status: s(c, "status").into(),
            reason: s(c, "reason").into(),
            message: s(c, "message").into(),
            since: {
                let t = if s(c, "lastTransitionTime").is_empty() {
                    s(c, "lastProbeTime")
                } else {
                    s(c, "lastTransitionTime")
                };
                t.into()
            },
        })
        .collect()
}

fn fact(out: &mut Vec<(String, String)>, k: &str, v: impl Into<String>) {
    let v = v.into();
    if !v.is_empty() {
        out.push((k.into(), v));
    }
}

fn resources_line(c: &Value) -> String {
    let mut parts = Vec::new();
    for (label, p) in [
        ("req cpu", "resources.requests.cpu"),
        ("req mem", "resources.requests.memory"),
        ("lim cpu", "resources.limits.cpu"),
        ("lim mem", "resources.limits.memory"),
    ] {
        let q = s(c, p);
        if !q.is_empty() {
            parts.push(format!("{label} {}", pretty_quantity(q)));
        }
    }
    parts.join("  ")
}

pub fn summarize(kind: &KindRef, v: &Value, now: i64) -> Summary {
    let mut f: Vec<(String, String)> = Vec::new();
    fact(&mut f, "Name", obj_name(v));
    fact(&mut f, "Namespace", s(v, "metadata.namespace"));
    fact(&mut f, "UID", s(v, "metadata.uid"));
    let created = s(v, "metadata.creationTimestamp");
    if parse_rfc3339(created).is_some() {
        fact(
            &mut f,
            "Created",
            format!("{created} ({} ago)", age_of(created, now)),
        );
    }
    fact(&mut f, "Resource version", s(v, "metadata.resourceVersion"));
    if !s(v, "metadata.deletionTimestamp").is_empty() {
        fact(&mut f, "Deleting since", s(v, "metadata.deletionTimestamp"));
    }
    let fin: Vec<&str> = arr(v, "metadata.finalizers")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    fact(&mut f, "Finalizers", fin.join(", "));

    if !kind.custom {
        match kind.plural.as_str() {
            "pods" => {
                let st = pod_status(v);
                fact(&mut f, "Status", st.text);
                fact(&mut f, "Ready", format!("{}/{}", st.ready, st.total));
                fact(&mut f, "Restarts", st.restarts.to_string());
                fact(&mut f, "Node", s(v, "spec.nodeName"));
                fact(&mut f, "Pod IP", s(v, "status.podIP"));
                fact(&mut f, "Host IP", s(v, "status.hostIP"));
                fact(&mut f, "Service account", s(v, "spec.serviceAccountName"));
                fact(&mut f, "QoS class", s(v, "status.qosClass"));
                fact(&mut f, "Priority class", s(v, "spec.priorityClassName"));
                fact(&mut f, "Restart policy", s(v, "spec.restartPolicy"));
                fact(&mut f, "Started", s(v, "status.startTime"));
            }
            "deployments" | "statefulsets" => {
                fact(
                    &mut f,
                    "Replicas",
                    format!(
                        "{} desired, {} updated, {} total, {} available",
                        if at(v, "spec.replicas").is_null() {
                            1
                        } else {
                            n(v, "spec.replicas")
                        },
                        n(v, "status.updatedReplicas"),
                        n(v, "status.replicas"),
                        n(v, "status.availableReplicas").max(n(v, "status.readyReplicas")),
                    ),
                );
                fact(&mut f, "Selector", selector_text(v, "spec.selector"));
                let strat = if kind.plural == "deployments" {
                    s(v, "spec.strategy.type")
                } else {
                    s(v, "spec.updateStrategy.type")
                };
                fact(&mut f, "Strategy", strat);
                fact(&mut f, "Service name", s(v, "spec.serviceName"));
                fact(&mut f, "Min ready seconds", s(v, "spec.minReadySeconds"));
            }
            "daemonsets" => {
                fact(
                    &mut f,
                    "Desired",
                    n(v, "status.desiredNumberScheduled").to_string(),
                );
                fact(&mut f, "Ready", n(v, "status.numberReady").to_string());
                fact(&mut f, "Selector", selector_text(v, "spec.selector"));
                fact(&mut f, "Update strategy", s(v, "spec.updateStrategy.type"));
            }
            "replicasets" => {
                fact(
                    &mut f,
                    "Replicas",
                    format!(
                        "{} desired, {} current, {} ready",
                        n(v, "spec.replicas"),
                        n(v, "status.replicas"),
                        n(v, "status.readyReplicas")
                    ),
                );
                fact(&mut f, "Selector", selector_text(v, "spec.selector"));
            }
            "jobs" => {
                fact(
                    &mut f,
                    "Completions",
                    format!(
                        "{}/{}",
                        n(v, "status.succeeded"),
                        n(v, "spec.completions").max(1)
                    ),
                );
                fact(&mut f, "Parallelism", s(v, "spec.parallelism"));
                fact(&mut f, "Backoff limit", s(v, "spec.backoffLimit"));
                fact(
                    &mut f,
                    "Active / failed",
                    format!("{} / {}", n(v, "status.active"), n(v, "status.failed")),
                );
                fact(&mut f, "Started", s(v, "status.startTime"));
                fact(&mut f, "Completed", s(v, "status.completionTime"));
            }
            "cronjobs" => {
                fact(&mut f, "Schedule", s(v, "spec.schedule"));
                fact(
                    &mut f,
                    "Suspended",
                    at(v, "spec.suspend").as_bool().unwrap_or(false).to_string(),
                );
                fact(&mut f, "Concurrency", s(v, "spec.concurrencyPolicy"));
                fact(&mut f, "Last schedule", s(v, "status.lastScheduleTime"));
                fact(
                    &mut f,
                    "Active jobs",
                    arr(v, "status.active").len().to_string(),
                );
            }
            "services" => {
                fact(&mut f, "Type", s(v, "spec.type"));
                fact(&mut f, "Cluster IP", s(v, "spec.clusterIP"));
                fact(&mut f, "Selector", selector_text(v, "spec.selector"));
                let ports: Vec<String> = arr(v, "spec.ports")
                    .iter()
                    .map(|p| {
                        let name = s(p, "name");
                        format!(
                            "{}{}{} -> {}",
                            if name.is_empty() {
                                String::new()
                            } else {
                                format!("{name}: ")
                            },
                            n(p, "port"),
                            if n(p, "nodePort") > 0 {
                                format!(" (node {})", n(p, "nodePort"))
                            } else {
                                String::new()
                            },
                            at(p, "targetPort")
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| at(p, "targetPort").to_string()),
                        )
                    })
                    .collect();
                fact(&mut f, "Ports", ports.join(", "));
                fact(&mut f, "Session affinity", s(v, "spec.sessionAffinity"));
            }
            "ingresses" => {
                fact(&mut f, "Class", s(v, "spec.ingressClassName"));
                let rules: Vec<String> = arr(v, "spec.rules")
                    .iter()
                    .flat_map(|r| {
                        let host = if s(r, "host").is_empty() {
                            "*"
                        } else {
                            s(r, "host")
                        };
                        arr(r, "http.paths").iter().map(move |p| {
                            format!(
                                "{host}{} -> {}:{}",
                                if s(p, "path").is_empty() {
                                    "/"
                                } else {
                                    s(p, "path")
                                },
                                s(p, "backend.service.name"),
                                at(p, "backend.service.port.number")
                                    .as_i64()
                                    .map(|x| x.to_string())
                                    .unwrap_or_else(
                                        || s(p, "backend.service.port.name").to_string()
                                    )
                            )
                        })
                    })
                    .collect();
                fact(&mut f, "Rules", rules.join("\n"));
                let tls: Vec<String> = arr(v, "spec.tls")
                    .iter()
                    .map(|t| {
                        format!(
                            "{} ({})",
                            arr(t, "hosts")
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(","),
                            s(t, "secretName")
                        )
                    })
                    .collect();
                fact(&mut f, "TLS", tls.join("\n"));
            }
            "persistentvolumeclaims" => {
                fact(&mut f, "Status", s(v, "status.phase"));
                fact(&mut f, "Volume", s(v, "spec.volumeName"));
                fact(&mut f, "Capacity", s(v, "status.capacity.storage"));
                fact(&mut f, "Requested", s(v, "spec.resources.requests.storage"));
                fact(&mut f, "StorageClass", s(v, "spec.storageClassName"));
            }
            "persistentvolumes" => {
                fact(&mut f, "Status", s(v, "status.phase"));
                fact(&mut f, "Capacity", s(v, "spec.capacity.storage"));
                fact(
                    &mut f,
                    "Reclaim policy",
                    s(v, "spec.persistentVolumeReclaimPolicy"),
                );
                fact(&mut f, "StorageClass", s(v, "spec.storageClassName"));
                if !s(v, "spec.claimRef.name").is_empty() {
                    fact(
                        &mut f,
                        "Claim",
                        format!(
                            "{}/{}",
                            s(v, "spec.claimRef.namespace"),
                            s(v, "spec.claimRef.name")
                        ),
                    );
                }
            }
            "nodes" => {
                fact(&mut f, "Roles", node_roles(v));
                fact(&mut f, "Kubelet", s(v, "status.nodeInfo.kubeletVersion"));
                fact(
                    &mut f,
                    "OS",
                    format!(
                        "{} ({})",
                        s(v, "status.nodeInfo.osImage"),
                        s(v, "status.nodeInfo.architecture")
                    ),
                );
                fact(&mut f, "Kernel", s(v, "status.nodeInfo.kernelVersion"));
                fact(
                    &mut f,
                    "Runtime",
                    s(v, "status.nodeInfo.containerRuntimeVersion"),
                );
                fact(
                    &mut f,
                    "Schedulable",
                    (at(v, "spec.unschedulable").as_bool() != Some(true)).to_string(),
                );
                for (label, p) in [("CPU", "cpu"), ("Memory", "memory"), ("Pods", "pods")] {
                    let cap = s(v, &format!("status.capacity.{p}"));
                    let alloc = s(v, &format!("status.allocatable.{p}"));
                    if !cap.is_empty() {
                        fact(
                            &mut f,
                            &format!("{label} capacity / allocatable"),
                            format!("{} / {}", pretty_quantity(cap), pretty_quantity(alloc)),
                        );
                    }
                }
                let taints: Vec<String> = arr(v, "spec.taints")
                    .iter()
                    .map(|t| format!("{}={}:{}", s(t, "key"), s(t, "value"), s(t, "effect")))
                    .collect();
                fact(&mut f, "Taints", taints.join(", "));
            }
            "namespaces" => fact(&mut f, "Status", s(v, "status.phase")),
            "events" => {
                fact(&mut f, "Type", s(v, "type"));
                fact(&mut f, "Reason", s(v, "reason"));
                fact(
                    &mut f,
                    "Object",
                    format!(
                        "{}/{}",
                        s(v, "involvedObject.kind"),
                        s(v, "involvedObject.name")
                    ),
                );
                fact(&mut f, "Message", s(v, "message"));
                fact(&mut f, "Count", s(v, "count"));
                fact(&mut f, "Reporter", s(v, "reportingComponent"));
            }
            "configmaps" | "secrets" => {
                if kind.plural == "secrets" {
                    fact(&mut f, "Type", s(v, "type"));
                }
                fact(&mut f, "Keys", {
                    let mut keys: Vec<&str> = at(v, "data")
                        .as_object()
                        .map(|m| m.keys().map(String::as_str).collect())
                        .unwrap_or_default();
                    keys.sort();
                    keys.join(", ")
                });
            }
            _ => {}
        }
    }

    // Workload pod templates: list their containers with images too.
    let mut ctrs = Vec::new();
    if !kind.custom {
        match kind.plural.as_str() {
            "pods" => ctrs = containers(v),
            "deployments" | "statefulsets" | "daemonsets" | "replicasets" | "jobs" => {
                ctrs = template_containers(v, "spec.template.spec");
            }
            "cronjobs" => ctrs = template_containers(v, "spec.jobTemplate.spec.template.spec"),
            _ => {}
        }
    }

    Summary {
        facts: f,
        containers: ctrs,
        conditions: conditions(v),
        labels: kv(v, "metadata.labels"),
        annotations: kv(v, "metadata.annotations"),
        owners: owners(v),
    }
}

fn template_containers(v: &Value, base: &str) -> Vec<ContainerInfo> {
    let mut out = Vec::new();
    for (g, init) in [("initContainers", true), ("containers", false)] {
        for c in arr(v, &format!("{base}.{g}")) {
            out.push(ContainerInfo {
                name: s(c, "name").into(),
                image: s(c, "image").into(),
                state: resources_line(c),
                tone: Tone::Muted,
                ready: false,
                restarts: 0,
                init,
                ports: arr(c, "ports")
                    .iter()
                    .map(|p| {
                        format!(
                            "{}/{}",
                            n(p, "containerPort"),
                            if s(p, "protocol").is_empty() {
                                "TCP"
                            } else {
                                s(p, "protocol")
                            }
                        )
                    })
                    .collect(),
            });
        }
    }
    out
}

// ------------------------------------------------------------------ secrets

pub const MASK: &str = "••••••••";

/// One secret entry: the key and its decoded value (`None` when it is not valid text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretEntry {
    pub key: String,
    pub bytes: usize,
    pub text: Option<String>,
}

pub fn secret_entries(v: &Value) -> Vec<SecretEntry> {
    let mut out: Vec<SecretEntry> = at(v, "data")
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, val)| {
                    let raw = base64::engine::general_purpose::STANDARD
                        .decode(val.as_str().unwrap_or(""))
                        .unwrap_or_default();
                    SecretEntry {
                        key: k.clone(),
                        bytes: raw.len(),
                        text: String::from_utf8(raw).ok(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The object with every `data` / `stringData` value masked (for the YAML view).
pub fn mask_secret(v: &Value) -> Value {
    let mut out = v.clone();
    for field in ["data", "stringData"] {
        if let Some(m) = out.get_mut(field).and_then(Value::as_object_mut) {
            for val in m.values_mut() {
                *val = Value::String(MASK.into());
            }
        }
    }
    // The last-applied annotation can hold the whole secret.
    if let Some(a) = out
        .pointer_mut("/metadata/annotations")
        .and_then(Value::as_object_mut)
        && a.contains_key("kubectl.kubernetes.io/last-applied-configuration")
    {
        a.insert(
            "kubectl.kubernetes.io/last-applied-configuration".into(),
            Value::String(MASK.into()),
        );
    }
    out
}

/// The only way to get a secret's real content out of this module.
pub fn reveal_secret(v: &Value) -> Value {
    v.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::builtin;
    use serde_json::json;

    #[test]
    fn secrets_are_masked_in_yaml_and_decoded_on_demand() {
        let sec = json!({"metadata": {"name": "db", "annotations": {
            "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"pw\":\"c2VjcmV0\"}}"}},
            "type": "Opaque", "data": {"pw": "c2VjcmV0", "bin": "/wA="}});
        let masked = mask_secret(&sec);
        let text = serde_json::to_string(&masked).unwrap();
        assert!(!text.contains("c2VjcmV0"), "masked: {text}");
        assert!(text.contains(MASK));
        let e = secret_entries(&sec);
        assert_eq!(e[0].key, "bin");
        assert_eq!(e[0].text, None); // 0xff 0x00 is not UTF-8
        assert_eq!(e[1].key, "pw");
        assert_eq!(e[1].text.as_deref(), Some("secret"));
        assert_eq!(e[1].bytes, 6);
    }

    #[test]
    fn pod_summary_lists_containers_and_owners() {
        let pod = json!({
            "metadata": {"name": "web-1", "namespace": "prod", "labels": {"app": "web"},
                "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web-5d", "controller": true}]},
            "spec": {"nodeName": "n1", "containers": [{"name": "app", "image": "nginx:1.27",
                "ports": [{"containerPort": 80}]}]},
            "status": {"phase": "Running", "podIP": "10.0.0.5",
                "containerStatuses": [{"name": "app", "ready": true, "restartCount": 2, "state": {"running": {}}}],
                "conditions": [{"type": "Ready", "status": "True", "lastTransitionTime": "2026-12-01T10:00:00Z"}]}
        });
        let sum = summarize(&builtin("pods").unwrap(), &pod, 1_796_120_430);
        assert!(sum.facts.iter().any(|(k, v)| k == "Node" && v == "n1"));
        assert_eq!(sum.containers.len(), 1);
        assert_eq!(sum.containers[0].state, "Running");
        assert_eq!(sum.containers[0].restarts, 2);
        assert_eq!(sum.containers[0].ports, vec!["80/TCP"]);
        assert_eq!(sum.owners[0].kind, "ReplicaSet");
        assert!(sum.owners[0].controller);
        assert_eq!(sum.conditions[0].kind, "Ready");
        assert_eq!(sum.labels, vec![("app".to_string(), "web".to_string())]);
        assert_eq!(
            pod_ports(&pod),
            vec![("app".to_string(), 80, "TCP".to_string())]
        );
    }

    #[test]
    fn deployment_summary_reads_template_images() {
        let d = json!({"metadata": {"name": "d"}, "spec": {"replicas": 2, "selector": {"matchLabels": {"app": "d"}},
            "strategy": {"type": "RollingUpdate"},
            "template": {"spec": {"containers": [{"name": "c", "image": "img:1",
                "resources": {"requests": {"cpu": "100m", "memory": "128Mi"}}}]}}},
            "status": {"readyReplicas": 2, "updatedReplicas": 2, "replicas": 2, "availableReplicas": 2}});
        let sum = summarize(&builtin("deployments").unwrap(), &d, 0);
        assert!(
            sum.facts
                .iter()
                .any(|(k, v)| k == "Selector" && v == "app=d")
        );
        assert_eq!(sum.containers[0].image, "img:1");
        assert!(sum.containers[0].state.contains("req mem 128Mi"));
    }
}
