//! Reading kubeconfig files (`KUBECONFIG` with several files, or `~/.kube/config`). Read only:
//! rudder never writes to a kubeconfig.

use std::path::{Path, PathBuf};

use kube::config::Kubeconfig;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextInfo {
    pub name: String,
    pub cluster: String,
    pub user: String,
    pub namespace: Option<String>,
    pub server: String,
}

#[derive(Default)]
pub struct Loaded {
    pub config: Kubeconfig,
    pub contexts: Vec<ContextInfo>,
    pub current: Option<String>,
    pub sources: Vec<PathBuf>,
    /// Problems that did not stop loading (unreadable file, ...).
    pub warnings: Vec<String>,
}

/// The files kubectl would read: `KUBECONFIG` split on the platform separator, else `~/.kube/config`.
pub fn default_paths() -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("KUBECONFIG") {
        let paths: Vec<PathBuf> = std::env::split_paths(&v)
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    directories::BaseDirs::new()
        .map(|d| vec![d.home_dir().join(".kube").join("config")])
        .unwrap_or_default()
}

pub fn load() -> Loaded {
    load_from_paths(&default_paths())
}

pub fn load_from_paths(paths: &[PathBuf]) -> Loaded {
    let mut out = Loaded::default();
    let mut merged = Kubeconfig::default();
    for p in paths {
        if !Path::new(p).exists() {
            out.warnings.push(format!("{} does not exist", p.display()));
            continue;
        }
        match Kubeconfig::read_from(p) {
            Ok(cfg) => match merged.clone().merge(cfg) {
                Ok(m) => {
                    merged = m;
                    out.sources.push(p.clone());
                }
                Err(e) => out
                    .warnings
                    .push(format!("{} could not be merged: {e}", p.display())),
            },
            Err(e) => out
                .warnings
                .push(format!("{} could not be read: {e}", p.display())),
        }
    }
    out.contexts = merged
        .contexts
        .iter()
        .map(|c| {
            let ctx = c.context.clone().unwrap_or_default();
            let server = merged
                .clusters
                .iter()
                .find(|cl| cl.name == ctx.cluster)
                .and_then(|cl| cl.cluster.as_ref())
                .and_then(|cl| cl.server.clone())
                .unwrap_or_default();
            ContextInfo {
                name: c.name.clone(),
                cluster: ctx.cluster,
                user: ctx.user.unwrap_or_default(),
                namespace: ctx.namespace.filter(|n| !n.is_empty()),
                server,
            }
        })
        .collect();
    out.current = merged
        .current_context
        .clone()
        .filter(|c| out.contexts.iter().any(|x| &x.name == c));
    out.config = merged;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = r#"
apiVersion: v1
kind: Config
current-context: dev
clusters:
- name: dev-cluster
  cluster: {server: "https://10.0.0.1:6443"}
users:
- name: dev-user
  user: {token: abc}
contexts:
- name: dev
  context: {cluster: dev-cluster, user: dev-user, namespace: web}
"#;
    const B: &str = r#"
apiVersion: v1
kind: Config
current-context: prod
clusters:
- name: prod-cluster
  cluster: {server: "https://prod.example.com"}
users:
- name: prod-user
  user: {exec: {apiVersion: client.authentication.k8s.io/v1beta1, command: aws, args: [eks, get-token]}}
contexts:
- name: prod
  context: {cluster: prod-cluster, user: prod-user}
"#;

    fn tmp(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rudder-kc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn merges_several_files_first_current_context_wins() {
        let a = tmp("a.yaml", A);
        let b = tmp("b.yaml", B);
        let l = load_from_paths(&[a, b]);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let names: Vec<&str> = l.contexts.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["dev", "prod"]);
        assert_eq!(l.current.as_deref(), Some("dev"));
        assert_eq!(l.contexts[0].namespace.as_deref(), Some("web"));
        assert_eq!(l.contexts[0].server, "https://10.0.0.1:6443");
        assert_eq!(l.contexts[1].user, "prod-user");
        assert_eq!(l.sources.len(), 2);
    }

    #[test]
    fn bad_and_missing_files_become_warnings() {
        let good = tmp("good.yaml", A);
        let bad = tmp("bad.yaml", "contexts: [[[");
        let missing = std::env::temp_dir().join("rudder-no-such-kubeconfig");
        let l = load_from_paths(&[bad, missing, good]);
        assert_eq!(l.contexts.len(), 1);
        assert_eq!(l.warnings.len(), 2);
        assert!(l.warnings[1].contains("does not exist"));
    }

    #[test]
    fn nothing_found_is_empty_not_an_error() {
        let l = load_from_paths(&[]);
        assert!(l.contexts.is_empty());
        assert!(l.current.is_none());
    }
}
