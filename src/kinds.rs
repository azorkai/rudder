//! The resource kinds rudder knows about: the built-in list plus CRDs discovered at runtime.

use kube::api::{ApiResource, GroupVersionKind};

/// A printer column of a CRD (`additionalPrinterColumns`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrinterCol {
    pub name: String,
    pub json_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KindRef {
    pub group: String,
    pub version: String,
    pub kind: String,
    pub plural: String,
    pub namespaced: bool,
    /// `true` for kinds discovered from a CustomResourceDefinition.
    pub custom: bool,
    pub printer: Vec<PrinterCol>,
}

impl KindRef {
    pub fn api_resource(&self) -> ApiResource {
        ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk(&self.group, &self.version, &self.kind),
            &self.plural,
        )
    }

    /// `apps/v1` or `v1`.
    pub fn api_version(&self) -> String {
        if self.group.is_empty() {
            self.version.clone()
        } else {
            format!("{}/{}", self.group, self.version)
        }
    }

    /// Stable id: `pods`, `deployments.apps`, `widgets.example.com`.
    pub fn id(&self) -> String {
        if self.group.is_empty() {
            self.plural.clone()
        } else {
            format!("{}.{}", self.plural, self.group)
        }
    }

    pub fn title(&self) -> String {
        builtin_title(&self.plural, self.custom).unwrap_or_else(|| self.kind.clone())
    }
}

struct B {
    group: &'static str,
    version: &'static str,
    kind: &'static str,
    plural: &'static str,
    title: &'static str,
    namespaced: bool,
    aliases: &'static [&'static str],
}

const fn b(
    group: &'static str,
    version: &'static str,
    kind: &'static str,
    plural: &'static str,
    title: &'static str,
    namespaced: bool,
    aliases: &'static [&'static str],
) -> B {
    B {
        group,
        version,
        kind,
        plural,
        title,
        namespaced,
        aliases,
    }
}

/// Sidebar order.
const BUILTIN: &[B] = &[
    b("", "v1", "Pod", "pods", "Pods", true, &["po", "pod"]),
    b(
        "apps",
        "v1",
        "Deployment",
        "deployments",
        "Deployments",
        true,
        &["deploy", "dep"],
    ),
    b(
        "apps",
        "v1",
        "StatefulSet",
        "statefulsets",
        "StatefulSets",
        true,
        &["sts"],
    ),
    b(
        "apps",
        "v1",
        "DaemonSet",
        "daemonsets",
        "DaemonSets",
        true,
        &["ds"],
    ),
    b(
        "apps",
        "v1",
        "ReplicaSet",
        "replicasets",
        "ReplicaSets",
        true,
        &["rs"],
    ),
    b("batch", "v1", "Job", "jobs", "Jobs", true, &["job"]),
    b(
        "batch",
        "v1",
        "CronJob",
        "cronjobs",
        "CronJobs",
        true,
        &["cj"],
    ),
    b("", "v1", "Service", "services", "Services", true, &["svc"]),
    b(
        "networking.k8s.io",
        "v1",
        "Ingress",
        "ingresses",
        "Ingresses",
        true,
        &["ing"],
    ),
    b(
        "",
        "v1",
        "ConfigMap",
        "configmaps",
        "ConfigMaps",
        true,
        &["cm"],
    ),
    b("", "v1", "Secret", "secrets", "Secrets", true, &["secret"]),
    b(
        "",
        "v1",
        "PersistentVolumeClaim",
        "persistentvolumeclaims",
        "PVCs",
        true,
        &["pvc"],
    ),
    b(
        "",
        "v1",
        "PersistentVolume",
        "persistentvolumes",
        "PVs",
        false,
        &["pv"],
    ),
    b("", "v1", "Node", "nodes", "Nodes", false, &["no", "node"]),
    b(
        "",
        "v1",
        "Namespace",
        "namespaces",
        "Namespaces",
        false,
        &["ns"],
    ),
    b(
        "",
        "v1",
        "Event",
        "events",
        "Events",
        true,
        &["ev", "event"],
    ),
];

fn builtin_title(plural: &str, custom: bool) -> Option<String> {
    if custom {
        return None;
    }
    BUILTIN
        .iter()
        .find(|x| x.plural == plural)
        .map(|x| x.title.to_string())
}

fn to_ref(x: &B) -> KindRef {
    KindRef {
        group: x.group.into(),
        version: x.version.into(),
        kind: x.kind.into(),
        plural: x.plural.into(),
        namespaced: x.namespaced,
        custom: false,
        printer: Vec::new(),
    }
}

pub fn builtin_kinds() -> Vec<KindRef> {
    BUILTIN.iter().map(to_ref).collect()
}

pub fn builtin(plural: &str) -> Option<KindRef> {
    BUILTIN.iter().find(|x| x.plural == plural).map(to_ref)
}

/// Resolve what a user typed in the command palette (`po`, `deploy`, `widgets`) against the
/// built-in kinds and the discovered CRDs.
pub fn resolve(input: &str, crds: &[KindRef]) -> Option<KindRef> {
    let q = input.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    for x in BUILTIN {
        if x.plural == q || x.kind.to_lowercase() == q || x.aliases.contains(&q.as_str()) {
            return Some(to_ref(x));
        }
    }
    crds.iter()
        .find(|k| k.plural == q || k.kind.to_lowercase() == q || k.id() == q)
        .cloned()
}

/// Kinds whose names start with (or contain) `q`, for palette suggestions.
pub fn suggest(q: &str, crds: &[KindRef]) -> Vec<KindRef> {
    let q = q.trim().to_lowercase();
    let all = builtin_kinds().into_iter().chain(crds.iter().cloned());
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for k in all {
        let hay = format!("{} {}", k.plural, k.kind.to_lowercase());
        let alias_hit = BUILTIN.iter().any(|x| {
            x.plural == k.plural && !k.custom && x.aliases.iter().any(|a| a.starts_with(&q))
        });
        if q.is_empty() || k.plural.starts_with(&q) || alias_hit {
            starts.push(k);
        } else if hay.contains(&q) {
            contains.push(k);
        }
    }
    starts.extend(contains);
    starts
}

/// Build a kind from a CustomResourceDefinition object (served + storage version preferred).
pub fn crd_to_kind(crd: &serde_json::Value) -> Option<KindRef> {
    let spec = crd.get("spec")?;
    let group = spec.get("group")?.as_str()?.to_string();
    let names = spec.get("names")?;
    let kind = names.get("kind")?.as_str()?.to_string();
    let plural = names.get("plural")?.as_str()?.to_string();
    let namespaced = spec.get("scope").and_then(|s| s.as_str()) == Some("Namespaced");
    let versions = spec.get("versions")?.as_array()?;
    let flag = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()) == Some(true);
    let ver = versions
        .iter()
        .find(|v| flag(v, "served") && flag(v, "storage"))
        .or_else(|| versions.iter().find(|v| flag(v, "served")))?;
    let printer = ver
        .get("additionalPrinterColumns")
        .and_then(|c| c.as_array())
        .map(|cols| {
            cols.iter()
                .filter(|c| c.get("priority").and_then(|p| p.as_i64()).unwrap_or(0) == 0)
                .filter(|c| c.get("type").and_then(|t| t.as_str()) != Some("date"))
                .filter_map(|c| {
                    Some(PrinterCol {
                        name: c.get("name")?.as_str()?.to_string(),
                        json_path: c.get("jsonPath")?.as_str()?.to_string(),
                    })
                })
                .take(6)
                .collect()
        })
        .unwrap_or_default();
    Some(KindRef {
        group,
        version: ver.get("name")?.as_str()?.to_string(),
        kind,
        plural,
        namespaced,
        custom: true,
        printer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_resources_have_expected_endpoints() {
        let pod = builtin("pods").unwrap();
        assert_eq!(pod.api_version(), "v1");
        assert_eq!(pod.api_resource().api_version, "v1");
        let dep = builtin("deployments").unwrap();
        assert_eq!(dep.api_resource().api_version, "apps/v1");
        assert_eq!(dep.id(), "deployments.apps");
        assert!(!builtin("nodes").unwrap().namespaced);
    }

    #[test]
    fn palette_resolves_aliases_and_crds() {
        let crd = KindRef {
            group: "example.com".into(),
            version: "v1".into(),
            kind: "Widget".into(),
            plural: "widgets".into(),
            namespaced: true,
            custom: true,
            printer: vec![],
        };
        assert_eq!(resolve("po", &[]).unwrap().plural, "pods");
        assert_eq!(resolve("DEPLOY", &[]).unwrap().plural, "deployments");
        assert_eq!(resolve("widget", std::slice::from_ref(&crd)).unwrap(), crd);
        assert!(resolve("nope", &[]).is_none());
        let s = suggest("s", &[]);
        assert!(s.iter().any(|k| k.plural == "secrets"));
        assert!(s.iter().any(|k| k.plural == "services"));
    }

    #[test]
    fn crd_becomes_a_kind() {
        let crd = serde_json::json!({"spec": {"group": "example.com", "scope": "Namespaced",
            "names": {"kind": "Widget", "plural": "widgets"},
            "versions": [
                {"name": "v1alpha1", "served": true, "storage": false},
                {"name": "v1", "served": true, "storage": true, "additionalPrinterColumns": [
                    {"name": "Phase", "type": "string", "jsonPath": ".status.phase"},
                    {"name": "Age", "type": "date", "jsonPath": ".metadata.creationTimestamp"},
                    {"name": "Hidden", "type": "string", "priority": 1, "jsonPath": ".spec.x"}]}]}});
        let k = crd_to_kind(&crd).unwrap();
        assert_eq!(k.version, "v1");
        assert!(k.namespaced && k.custom);
        assert_eq!(k.printer.len(), 1);
        assert_eq!(k.printer[0].json_path, ".status.phase");
        assert_eq!(k.id(), "widgets.example.com");
        assert!(crd_to_kind(&serde_json::json!({"spec": {}})).is_none());
    }
}
