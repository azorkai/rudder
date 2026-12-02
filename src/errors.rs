//! Turn kube / network errors into messages a person can act on.

use std::error::Error as StdError;

/// Walk an error and its sources looking for a `kube::Error`.
fn find_kube<'a>(err: &'a (dyn StdError + 'static)) -> Option<&'a kube::Error> {
    let mut cur: Option<&'a (dyn StdError + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(k) = e.downcast_ref::<kube::Error>() {
            return Some(k);
        }
        cur = e.source();
    }
    None
}

/// Full text of the chain (`a: b: c`), de-duplicated.
fn chain_text(err: &(dyn StdError + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(e) = cur {
        let t = e.to_string();
        if !parts
            .iter()
            .any(|p| p.contains(&t) || t.contains(p.as_str()))
        {
            parts.push(t);
        }
        cur = e.source();
    }
    parts.join(": ")
}

fn looks_unreachable(t: &str) -> bool {
    let t = t.to_lowercase();
    [
        "connection refused",
        "timed out",
        "timeout",
        "dns error",
        "failed to lookup",
        "no such host",
        "network is unreachable",
        "connection reset",
        "tcp connect error",
        "error trying to connect",
        "host is down",
        "actively refused",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Explain an API status. `action` reads like "list pods" or "delete deployment web".
pub fn explain_status(code: u16, reason: &str, message: &str, action: &str) -> String {
    let msg = message.trim();
    match code {
        401 => format!(
            "Not authenticated (401) while trying to {action}. The credentials in your kubeconfig were \
             rejected or have expired. Log in again (for example `aws sso login`, \
             `gcloud auth login` or your OIDC login) and retry."
        ),
        403 => format!(
            "Access denied (403): your user is not allowed to {action}.\n{msg}\n\
             This is an RBAC limit, not an outage. Ask a cluster admin for the missing permission, \
             or switch to a namespace you can access."
        ),
        404 => format!("Not found (404) while trying to {action}: {msg}"),
        409 => format!(
            "Conflict (409): {msg}\nThe object changed on the server since you opened it. \
             Reload it and apply your edit again."
        ),
        410 => format!("The server no longer has that resource version (410); reloading: {msg}"),
        422 => format!("The server rejected the change as invalid (422): {msg}"),
        429 => format!("The API server is throttling requests (429): {msg}"),
        500..=599 => {
            format!("The API server failed ({code} {reason}) while trying to {action}: {msg}")
        }
        _ => format!("API error {code} {reason} while trying to {action}: {msg}"),
    }
}

/// Describe any error raised while talking to the cluster.
pub fn explain(err: &(dyn StdError + 'static), action: &str) -> String {
    if let Some(k) = find_kube(err) {
        match k {
            kube::Error::Api(status) => {
                return explain_status(status.code, &status.reason, &status.message, action);
            }
            kube::Error::Auth(e) => {
                return format!(
                    "Authentication failed while trying to {action}: {e}\n\
                     If your kubeconfig uses an exec plugin (aws, gcloud, kubelogin ...), run it in a \
                     terminal once to make sure it works and is on PATH."
                );
            }
            kube::Error::InferKubeconfig(e) => {
                return format!("The kubeconfig could not be used: {e}");
            }
            kube::Error::InferConfig(e) => {
                return format!("Could not work out how to connect: {e}");
            }
            kube::Error::RustlsTls(e) => {
                return format!(
                    "TLS problem while connecting ({e}). Check the cluster's certificate-authority \
                     data and the server address in your kubeconfig."
                );
            }
            _ => {}
        }
    }
    let text = chain_text(err);
    if looks_unreachable(&text) {
        return format!(
            "Cannot reach the cluster API server while trying to {action}.\n{text}\n\
             Check your VPN / network, that the cluster is running, and the `server:` address of this \
             context."
        );
    }
    if text.contains("auth") && text.to_lowercase().contains("exec") {
        return format!("The kubeconfig credential plugin failed while trying to {action}: {text}");
    }
    format!("Could not {action}: {text}")
}

pub fn explain_kube(err: &kube::Error, action: &str) -> String {
    explain(err, action)
}

/// Short one-liner for the status bar / table placeholder.
pub fn headline(msg: &str) -> &str {
    msg.lines().next().unwrap_or(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::core::Status;

    fn api(code: u16, reason: &str, message: &str) -> kube::Error {
        kube::Error::Api(Box::new(Status::failure(message, reason).with_code(code)))
    }

    #[test]
    fn forbidden_explains_rbac() {
        let e = api(
            403,
            "Forbidden",
            "pods is forbidden: User \"dev\" cannot list resource \"pods\" in API group \"\" in the namespace \"kube-system\"",
        );
        let m = explain_kube(&e, "list pods in namespace kube-system");
        assert!(m.starts_with("Access denied (403)"), "{m}");
        assert!(m.contains("RBAC"));
        assert!(m.contains("cannot list resource"));
        assert_eq!(
            headline(&m),
            "Access denied (403): your user is not allowed to list pods in namespace kube-system."
        );
    }

    #[test]
    fn other_statuses() {
        assert!(
            explain_kube(&api(401, "Unauthorized", "x"), "list pods").contains("Not authenticated")
        );
        assert!(
            explain_kube(
                &api(409, "Conflict", "the object has been modified"),
                "apply"
            )
            .contains("Reload")
        );
        assert!(
            explain_kube(&api(404, "NotFound", "pods \"x\" not found"), "get pod")
                .contains("Not found")
        );
        assert!(
            explain_kube(&api(503, "ServiceUnavailable", "down"), "list")
                .contains("API server failed")
        );
    }

    #[test]
    fn connection_failures_are_called_out() {
        let e = kube::Error::Service("tcp connect error: Connection refused (os error 111)".into());
        let m = explain_kube(&e, "list namespaces");
        assert!(m.starts_with("Cannot reach the cluster API server"), "{m}");
        let io = std::io::Error::new(std::io::ErrorKind::TimedOut, "operation timed out");
        assert!(explain(&io, "connect").starts_with("Cannot reach"));
        let other = std::io::Error::other("weird");
        assert_eq!(explain(&other, "do it"), "Could not do it: weird");
    }
}
