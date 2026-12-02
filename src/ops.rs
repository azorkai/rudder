//! Cluster operations: actions (scale, restart, delete, cordon, trigger, apply) and one-shot
//! queries. Each is an `async fn` over a `kube::Client`, so tests run them against the fake API.

use kube::Client;
use kube::api::{Api, DeleteParams, DynamicObject, ListParams, Patch, PatchParams, PostParams};
use serde_json::{Value, json};

use crate::columns::{arr, at, obj_name, obj_ns, s};
use crate::errors::explain_kube;
use crate::kinds::{KindRef, builtin};
use crate::timefmt::{fmt_rfc3339, now_secs};

pub const FIELD_MANAGER: &str = "rudder";

#[derive(Clone, Debug)]
pub enum Action {
    Scale {
        kind: KindRef,
        ns: String,
        name: String,
        replicas: i32,
    },
    Restart {
        kind: KindRef,
        ns: String,
        name: String,
    },
    Delete {
        kind: KindRef,
        ns: String,
        name: String,
    },
    Cordon {
        name: String,
        unschedulable: bool,
    },
    TriggerCronJob {
        ns: String,
        name: String,
    },
    /// Server-side apply of an edited object (forced: the user confirmed the diff).
    Apply {
        kind: KindRef,
        ns: String,
        name: String,
        body: Value,
    },
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::Scale {
                kind,
                name,
                replicas,
                ..
            } => {
                format!("Scale {} {name} to {replicas}", kind.kind.to_lowercase())
            }
            Action::Restart { kind, name, .. } => {
                format!("Restart {} {name}", kind.kind.to_lowercase())
            }
            Action::Delete { kind, name, .. } => {
                format!("Delete {} {name}", kind.kind.to_lowercase())
            }
            Action::Cordon {
                name,
                unschedulable,
            } => {
                format!(
                    "{} node {name}",
                    if *unschedulable { "Cordon" } else { "Uncordon" }
                )
            }
            Action::TriggerCronJob { name, .. } => format!("Trigger cronjob {name}"),
            Action::Apply { kind, name, .. } => {
                format!("Apply {} {name}", kind.kind.to_lowercase())
            }
        }
    }
}

pub fn api_for(client: &Client, kind: &KindRef, ns: &str) -> Api<DynamicObject> {
    let ar = kind.api_resource();
    if kind.namespaced && !ns.is_empty() {
        Api::namespaced_with(client.clone(), ns, &ar)
    } else {
        Api::all_with(client.clone(), &ar)
    }
}

/// Run an action; the `Ok` text is shown as a toast, the `Err` text is a friendly explanation.
pub async fn perform(client: &Client, action: &Action) -> Result<String, String> {
    let label = action.label();
    let run = async {
        match action {
            Action::Scale {
                kind,
                ns,
                name,
                replicas,
            } => {
                let api = api_for(client, kind, ns);
                api.patch_scale(
                    name,
                    &PatchParams::default(),
                    &Patch::Merge(json!({"spec": {"replicas": replicas}})),
                )
                .await?;
                Ok(format!("{name} scaled to {replicas} replicas"))
            }
            Action::Restart { kind, ns, name } => {
                let api = api_for(client, kind, ns);
                let patch = json!({"spec": {"template": {"metadata": {"annotations": {
                    "kubectl.kubernetes.io/restartedAt": fmt_rfc3339(now_secs())
                }}}}});
                api.patch(name, &PatchParams::default(), &Patch::Merge(patch))
                    .await?;
                Ok(format!("Rollout restart of {name} started"))
            }
            Action::Delete { kind, ns, name } => {
                let api = api_for(client, kind, ns);
                api.delete(name, &DeleteParams::default()).await?;
                Ok(format!("{name} deleted"))
            }
            Action::Cordon {
                name,
                unschedulable,
            } => {
                let kind = builtin("nodes").expect("builtin");
                let api = api_for(client, &kind, "");
                api.patch(
                    name,
                    &PatchParams::default(),
                    &Patch::Merge(json!({"spec": {"unschedulable": unschedulable}})),
                )
                .await?;
                Ok(if *unschedulable {
                    format!("{name} cordoned")
                } else {
                    format!("{name} uncordoned")
                })
            }
            Action::TriggerCronJob { ns, name } => {
                let cj_kind = builtin("cronjobs").expect("builtin");
                let cj = api_for(client, &cj_kind, ns).get(name).await?;
                let cj = serde_json::to_value(&cj).unwrap_or_default();
                let job = job_from_cronjob(&cj, now_secs())
                    .ok_or_else(|| kube::Error::Service("the cronjob has no jobTemplate".into()))?;
                let job_name = obj_name(&job).to_string();
                let obj: DynamicObject =
                    serde_json::from_value(job).map_err(kube::Error::SerdeError)?;
                let job_kind = builtin("jobs").expect("builtin");
                api_for(client, &job_kind, ns)
                    .create(&PostParams::default(), &obj)
                    .await?;
                Ok(format!("Job {job_name} created from cronjob {name}"))
            }
            Action::Apply {
                kind,
                ns,
                name,
                body,
            } => {
                let api = api_for(client, kind, ns);
                api.patch(
                    name,
                    &PatchParams::apply(FIELD_MANAGER).force(),
                    &Patch::Apply(body),
                )
                .await?;
                Ok(format!("{name} applied"))
            }
        }
    };
    let res: Result<String, kube::Error> = run.await;
    res.map_err(|e| explain_kube(&e, &label.to_lowercase()))
}

/// The Job a CronJob would create when triggered by hand (`kubectl create job --from=cronjob/x`).
pub fn job_from_cronjob(cj: &Value, now: i64) -> Option<Value> {
    let tpl = cj.pointer("/spec/jobTemplate")?;
    let spec = tpl.get("spec")?.clone();
    let cj_name = obj_name(cj);
    let suffix = format!("{:x}", (now as u64).wrapping_mul(2_654_435_761) & 0xff_ffff);
    let mut name = format!("{cj_name}-manual-{suffix}");
    if name.len() > 63 {
        let keep = 63 - "-manual-".len() - suffix.len();
        name = format!("{}-manual-{suffix}", &cj_name[..keep.min(cj_name.len())]);
    }
    let mut annotations = tpl
        .pointer("/metadata/annotations")
        .cloned()
        .unwrap_or_else(|| json!({}));
    annotations["cronjob.kubernetes.io/instantiate"] = json!("manual");
    let mut meta = json!({
        "name": name,
        "namespace": obj_ns(cj),
        "annotations": annotations,
        "ownerReferences": [{
            "apiVersion": "batch/v1", "kind": "CronJob", "name": cj_name,
            "uid": s(cj, "metadata.uid"), "controller": true, "blockOwnerDeletion": true
        }],
    });
    if let Some(l) = tpl.pointer("/metadata/labels") {
        meta["labels"] = l.clone();
    }
    Some(json!({"apiVersion": "batch/v1", "kind": "Job", "metadata": meta, "spec": spec}))
}

/// Pods an object controls, as `(namespace, list params)`; `None` for kinds without pods.
pub fn related_pods_query(kind: &KindRef, obj: &Value) -> Option<(Option<String>, ListParams)> {
    if kind.custom {
        return None;
    }
    let ns = Some(obj_ns(obj).to_string()).filter(|n| !n.is_empty());
    let selector = |path: &str| -> Option<String> {
        let m = at(obj, path).as_object()?;
        let parts: Vec<String> = m
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|v| format!("{k}={v}")))
            .collect();
        (!parts.is_empty()).then(|| parts.join(","))
    };
    match kind.plural.as_str() {
        "deployments" | "statefulsets" | "daemonsets" | "replicasets" | "jobs" => {
            let sel = selector("spec.selector.matchLabels")?;
            Some((ns, ListParams::default().labels(&sel)))
        }
        "services" => {
            let sel = selector("spec.selector")?;
            Some((ns, ListParams::default().labels(&sel)))
        }
        "nodes" => Some((
            None,
            ListParams::default().fields(&format!("spec.nodeName={}", obj_name(obj))),
        )),
        _ => None,
    }
}

/// Events for one object, newest data last-seen first is the caller's job.
pub async fn events_for(
    client: &Client,
    kind: &KindRef,
    obj: &Value,
) -> Result<Vec<Value>, String> {
    let ev = builtin("events").expect("builtin");
    let ns = if kind.namespaced { obj_ns(obj) } else { "" };
    let api = api_for(client, &ev, ns);
    let uid = s(obj, "metadata.uid");
    let sel = if uid.is_empty() {
        format!(
            "involvedObject.name={},involvedObject.kind={}",
            obj_name(obj),
            kind.kind
        )
    } else {
        format!("involvedObject.uid={uid}")
    };
    let list = api
        .list(&ListParams::default().fields(&sel))
        .await
        .map_err(|e| explain_kube(&e, &format!("list events of {}", obj_name(obj))))?;
    Ok(list
        .items
        .iter()
        .filter_map(|o| serde_json::to_value(o).ok())
        .collect())
}

pub async fn list_values(
    client: &Client,
    kind: &KindRef,
    ns: Option<&str>,
    lp: &ListParams,
) -> Result<Vec<Value>, String> {
    let api = api_for(client, kind, ns.unwrap_or(""));
    let list = api
        .list(lp)
        .await
        .map_err(|e| explain_kube(&e, &format!("list {}", kind.title().to_lowercase())))?;
    Ok(list
        .items
        .iter()
        .filter_map(|o| serde_json::to_value(o).ok())
        .map(|mut v| {
            ensure_type_meta(&mut v, kind);
            v
        })
        .collect())
}

/// List responses leave `apiVersion` / `kind` off the items; YAML and apply need them.
pub fn ensure_type_meta(v: &mut Value, kind: &KindRef) {
    if let Some(o) = v.as_object_mut() {
        o.entry("apiVersion")
            .or_insert_with(|| Value::String(kind.api_version()));
        o.entry("kind")
            .or_insert_with(|| Value::String(kind.kind.clone()));
    }
}

/// Pick the pod a service forwards to: the first ready pod behind its selector, and the container
/// port that the service port targets.
pub fn service_target(svc: &Value, pods: &[Value], service_port: u16) -> Option<(String, u16)> {
    let port_def = arr(svc, "spec.ports")
        .iter()
        .find(|p| p.get("port").and_then(Value::as_u64) == Some(service_port as u64))?;
    let ready = |p: &&Value| {
        arr(p, "status.conditions")
            .iter()
            .any(|c| s(c, "type") == "Ready" && s(c, "status") == "True")
    };
    let pod = pods.iter().find(ready).or_else(|| pods.first())?;
    let target = match port_def.get("targetPort") {
        Some(Value::Number(n)) => n.as_u64().map(|n| n as u16),
        Some(Value::String(name)) => arr(pod, "spec.containers")
            .iter()
            .flat_map(|c| arr(c, "ports"))
            .find(|p| s(p, "name") == name)
            .and_then(|p| p.get("containerPort").and_then(Value::as_u64))
            .map(|n| n as u16),
        _ => Some(service_port),
    }?;
    Some((obj_name(pod).to_string(), target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_job_from_cronjob() {
        let cj = json!({"metadata": {"name": "nightly", "namespace": "ops", "uid": "u-1"},
            "spec": {"schedule": "0 2 * * *", "jobTemplate": {
                "metadata": {"labels": {"app": "nightly"}},
                "spec": {"template": {"spec": {"containers": [{"name": "c", "image": "busybox"}],
                    "restartPolicy": "OnFailure"}}}}}});
        let job = job_from_cronjob(&cj, 1_796_120_430).unwrap();
        assert_eq!(job["kind"], "Job");
        assert!(obj_name(&job).starts_with("nightly-manual-"));
        assert!(obj_name(&job).len() <= 63);
        assert_eq!(
            job["metadata"]["annotations"]["cronjob.kubernetes.io/instantiate"],
            "manual"
        );
        assert_eq!(job["metadata"]["ownerReferences"][0]["uid"], "u-1");
        assert_eq!(job["metadata"]["labels"]["app"], "nightly");
        assert_eq!(
            job["spec"]["template"]["spec"]["restartPolicy"],
            "OnFailure"
        );
        // very long names are cut so the Job name stays valid
        let mut long = cj.clone();
        long["metadata"]["name"] = json!("x".repeat(60));
        assert!(obj_name(&job_from_cronjob(&long, 5).unwrap()).len() <= 63);
        assert!(job_from_cronjob(&json!({"metadata": {"name": "n"}}), 0).is_none());
    }

    #[test]
    fn related_pod_queries() {
        let dep = json!({"metadata": {"name": "web", "namespace": "prod"},
            "spec": {"selector": {"matchLabels": {"app": "web", "tier": "fe"}}}});
        let (ns, lp) = related_pods_query(&builtin("deployments").unwrap(), &dep).unwrap();
        assert_eq!(ns.as_deref(), Some("prod"));
        assert_eq!(lp.label_selector.as_deref(), Some("app=web,tier=fe"));
        let node = json!({"metadata": {"name": "n1"}});
        let (ns, lp) = related_pods_query(&builtin("nodes").unwrap(), &node).unwrap();
        assert!(ns.is_none());
        assert_eq!(lp.field_selector.as_deref(), Some("spec.nodeName=n1"));
        assert!(related_pods_query(&builtin("configmaps").unwrap(), &dep).is_none());
        let svc = json!({"metadata": {"name": "s", "namespace": "p"}, "spec": {"selector": {"app": "web"}}});
        assert_eq!(
            related_pods_query(&builtin("services").unwrap(), &svc)
                .unwrap()
                .1
                .label_selector
                .as_deref(),
            Some("app=web")
        );
    }

    #[test]
    fn service_port_resolves_to_ready_pod_and_target_port() {
        let svc = json!({"spec": {"ports": [{"port": 80, "targetPort": "http"}, {"port": 9000, "targetPort": 9090}, {"port": 7}]}});
        let pods = vec![
            json!({"metadata": {"name": "a"}, "spec": {"containers": [{"name": "c", "ports": [{"name": "http", "containerPort": 8080}]}]},
                "status": {"conditions": [{"type": "Ready", "status": "False"}]}}),
            json!({"metadata": {"name": "b"}, "spec": {"containers": [{"name": "c", "ports": [{"name": "http", "containerPort": 8081}]}]},
                "status": {"conditions": [{"type": "Ready", "status": "True"}]}}),
        ];
        assert_eq!(service_target(&svc, &pods, 80), Some(("b".into(), 8081)));
        assert_eq!(service_target(&svc, &pods, 9000), Some(("b".into(), 9090)));
        assert_eq!(service_target(&svc, &pods, 7), Some(("b".into(), 7)));
        assert_eq!(service_target(&svc, &pods, 1234), None);
        assert_eq!(service_target(&svc, &[], 80), None);
    }

    #[test]
    fn action_labels() {
        let k = builtin("deployments").unwrap();
        let a = Action::Scale {
            kind: k,
            ns: "p".into(),
            name: "web".into(),
            replicas: 3,
        };
        assert_eq!(a.label(), "Scale deployment web to 3");
        assert_eq!(
            Action::Cordon {
                name: "n".into(),
                unschedulable: false
            }
            .label(),
            "Uncordon node n"
        );
    }
}
