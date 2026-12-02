//! An in-process fake Kubernetes API server, wired into a real `kube::Client` through a tower
//! service. It speaks enough of the API (list, watch, get, patch, create, delete, logs, scale)
//! to run rudder's real engine end to end without a cluster. Used by the tests, by the
//! screenshots, and by `rudder --demo`.

use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures::StreamExt;
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, StreamBody};
use kube::Client;
use kube::client::Body;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::columns::{at, obj_name, obj_ns};
use crate::kinds::KindRef;

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub query: String,
    pub content_type: String,
    pub body: Value,
}

#[derive(Default)]
struct State {
    /// `group/plural` -> `ns/name` -> object
    objects: BTreeMap<String, BTreeMap<String, Value>>,
    logs: BTreeMap<String, String>,
    requests: Vec<Req>,
    forbidden: HashSet<String>,
    unauthorized: bool,
    version: u64,
    /// Logs stay open after the text (like `follow=true` on a quiet pod).
    keep_logs_open: bool,
    /// Every watch event so far: (resourceVersion, `group/plural`, JSON line). A watch that
    /// starts from an older resourceVersion replays what it missed, like the real API server.
    log: Vec<(u64, String, String)>,
}

#[derive(Clone)]
pub struct FakeCluster {
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<(u64, String, String)>,
}

impl Default for FakeCluster {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Change {
    Added,
    Modified,
    Deleted,
}

/// Record and broadcast a watch event. Must be called with the state lock held.
fn emit(
    st: &mut State,
    tx: &broadcast::Sender<(u64, String, String)>,
    key: &str,
    ty: &str,
    obj: &Value,
) {
    let rv: u64 = obj
        .pointer("/metadata/resourceVersion")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .unwrap_or(st.version);
    let line = json!({"type": ty, "object": obj}).to_string();
    st.log.push((rv, key.to_string(), line.clone()));
    if st.log.len() > 5000 {
        st.log.drain(..1000);
    }
    let _ = tx.send((rv, key.to_string(), line));
}

fn lock(s: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

fn store_key(group: &str, plural: &str) -> String {
    format!("{group}/{plural}")
}

fn obj_key(ns: &str, name: &str) -> String {
    format!("{ns}/{name}")
}

impl FakeCluster {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(1024);
        FakeCluster {
            state: Arc::default(),
            events,
        }
    }

    /// Store an object of `kind` (initial data; no watch event).
    pub fn add(&self, kind: &KindRef, obj: Value) {
        self.add_raw(&kind.group, &kind.plural, obj);
    }

    pub fn add_raw(&self, group: &str, plural: &str, mut obj: Value) {
        let mut st = lock(&self.state);
        st.version += 1;
        let rv = st.version.to_string();
        obj["metadata"]["resourceVersion"] = json!(rv);
        let key = obj_key(obj_ns(&obj), obj_name(&obj));
        st.objects
            .entry(store_key(group, plural))
            .or_default()
            .insert(key, obj);
    }

    pub fn set_log(&self, ns: &str, pod: &str, container: &str, text: &str) {
        lock(&self.state)
            .logs
            .insert(format!("{ns}/{pod}/{container}"), text.to_string());
    }

    pub fn keep_logs_open(&self, on: bool) {
        lock(&self.state).keep_logs_open = on;
    }

    /// Make `list`/`watch` of this resource answer 403.
    pub fn forbid(&self, group: &str, plural: &str) {
        lock(&self.state).forbidden.insert(store_key(group, plural));
    }

    pub fn reject_credentials(&self, on: bool) {
        lock(&self.state).unauthorized = on;
    }

    pub fn requests(&self) -> Vec<Req> {
        lock(&self.state).requests.clone()
    }

    pub fn get(&self, kind: &KindRef, ns: &str, name: &str) -> Option<Value> {
        lock(&self.state)
            .objects
            .get(&store_key(&kind.group, &kind.plural))
            .and_then(|m| m.get(&obj_key(ns, name)))
            .cloned()
    }

    /// `(namespace, name)` of every stored object of `kind`.
    pub fn list_names(&self, kind: &KindRef) -> Vec<(String, String)> {
        lock(&self.state)
            .objects
            .get(&store_key(&kind.group, &kind.plural))
            .map(|m| {
                m.values()
                    .map(|o| (obj_ns(o).to_string(), obj_name(o).to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn count(&self, kind: &KindRef) -> usize {
        lock(&self.state)
            .objects
            .get(&store_key(&kind.group, &kind.plural))
            .map(BTreeMap::len)
            .unwrap_or(0)
    }

    /// Apply a change as if it happened on the server, notifying open watches.
    pub fn change(&self, kind: &KindRef, how: Change, mut obj: Value) {
        let key = store_key(&kind.group, &kind.plural);
        let mut st = lock(&self.state);
        st.version += 1;
        let rv = st.version.to_string();
        obj["metadata"]["resourceVersion"] = json!(rv);
        let okey = obj_key(obj_ns(&obj), obj_name(&obj));
        let map = st.objects.entry(key.clone()).or_default();
        let ty = match how {
            Change::Added => {
                map.insert(okey, obj.clone());
                "ADDED"
            }
            Change::Modified => {
                map.insert(okey, obj.clone());
                "MODIFIED"
            }
            Change::Deleted => {
                map.remove(&okey);
                "DELETED"
            }
        };
        emit(&mut st, &self.events, &key, ty, &obj);
    }

    pub fn client(&self) -> Client {
        let me = self.clone();
        let svc = tower::service_fn(move |req: Request<Body>| {
            let me = me.clone();
            async move { Ok::<_, Infallible>(me.handle(req).await) }
        });
        Client::new(svc, "default")
    }

    async fn handle(&self, req: Request<Body>) -> Response<BoxBody> {
        let (parts, body) = req.into_parts();
        let bytes = body
            .collect()
            .await
            .map(|c| c.to_bytes())
            .unwrap_or_default();
        let body_json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let path = parts.uri.path().to_string();
        let query = parts.uri.query().unwrap_or("").to_string();
        let content_type = parts
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        {
            lock(&self.state).requests.push(Req {
                method: parts.method.to_string(),
                path: path.clone(),
                query: query.clone(),
                content_type,
                body: body_json.clone(),
            });
        }
        if lock(&self.state).unauthorized {
            return status(401, "Unauthorized", "Unauthorized");
        }
        self.route(&parts.method, &path, &query, body_json)
    }

    fn route(&self, method: &Method, path: &str, query: &str, body: Value) -> Response<BoxBody> {
        if path == "/version" {
            return json_ok(json!({"major": "1", "minor": "34", "gitVersion": "v1.34.1",
                "platform": "linux/amd64", "goVersion": "go1.24", "buildDate": "2026-10-01T00:00:00Z",
                "gitCommit": "abc", "gitTreeState": "clean", "compiler": "gc"}));
        }
        let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
        let (group, rest): (&str, &[&str]) = match segs.as_slice() {
            ["api", _v, rest @ ..] => ("", rest),
            ["apis", g, _v, rest @ ..] => (g, rest),
            _ => return status(404, "NotFound", &format!("no such path {path}")),
        };
        // (namespace, plural, name, subresource)
        let (ns, plural, name, sub): (&str, &str, Option<&str>, Option<&str>) = match rest {
            ["namespaces", ns, plural] => (ns, plural, None, None),
            ["namespaces", ns, plural, name] => (ns, plural, Some(name), None),
            ["namespaces", ns, plural, name, sub] => (ns, plural, Some(name), Some(sub)),
            ["namespaces"] => ("", "namespaces", None, None),
            ["namespaces", name] => ("", "namespaces", Some(name), None),
            [plural] => ("", plural, None, None),
            [plural, name] => ("", plural, Some(name), None),
            [plural, name, sub] => ("", plural, Some(name), Some(sub)),
            _ => return status(404, "NotFound", &format!("no such path {path}")),
        };
        let key = store_key(group, plural);
        // No metrics-server: the aggregated API is not registered and answers 404, like a real
        // cluster. It "is installed" as soon as the cluster holds any metrics object.
        if group == "metrics.k8s.io"
            && !lock(&self.state)
                .objects
                .keys()
                .any(|k| k.starts_with("metrics.k8s.io/"))
        {
            return status(
                404,
                "NotFound",
                "the server could not find the requested resource",
            );
        }
        if lock(&self.state).forbidden.contains(&key) {
            return status(
                403,
                "Forbidden",
                &format!(
                    "{plural} is forbidden: User \"dev\" cannot list resource \"{plural}\" in API group \"{group}\" at the cluster scope"
                ),
            );
        }
        let params = parse_query(query);
        let watch = params
            .iter()
            .any(|(k, v)| k == "watch" && (v == "true" || v == "1"));

        match (method, name, sub) {
            (&Method::GET, None, None) if watch => {
                let from = params
                    .iter()
                    .find(|(k, _)| k == "resourceVersion")
                    .and_then(|(_, v)| v.parse::<u64>().ok());
                self.watch(&key, ns, from)
            }
            (&Method::GET, None, None) => self.list(&key, group, plural, ns, &params),
            (&Method::GET, Some(n), None) => {
                match lock(&self.state)
                    .objects
                    .get(&key)
                    .and_then(|m| m.get(&obj_key(ns, n)))
                {
                    Some(o) => json_ok(o.clone()),
                    None => status(404, "NotFound", &format!("{plural} \"{n}\" not found")),
                }
            }
            (&Method::GET, Some(n), Some("log")) => self.log(ns, n, &params),
            (&Method::PATCH, Some(n), sub) => self.patch(&key, ns, n, sub, body),
            (&Method::POST, None, None) => self.create(&key, ns, body),
            (&Method::DELETE, Some(n), None) => {
                let mut st = lock(&self.state);
                st.version += 1;
                let rv = st.version.to_string();
                match st
                    .objects
                    .get_mut(&key)
                    .and_then(|m| m.remove(&obj_key(ns, n)))
                {
                    Some(mut o) => {
                        o["metadata"]["resourceVersion"] = json!(rv);
                        emit(&mut st, &self.events, &key, "DELETED", &o);
                        json_ok(
                            json!({"apiVersion": "v1", "kind": "Status", "status": "Success", "code": 200}),
                        )
                    }
                    None => status(404, "NotFound", &format!("{plural} \"{n}\" not found")),
                }
            }
            _ => status(
                501,
                "NotImplemented",
                "the fake API server does not implement this request (exec and port-forward need a real cluster)",
            ),
        }
    }

    fn list(
        &self,
        key: &str,
        group: &str,
        plural: &str,
        ns: &str,
        params: &[(String, String)],
    ) -> Response<BoxBody> {
        let get = |k: &str| {
            params
                .iter()
                .find(|(a, _)| a == k)
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        let (labels, fields) = (get("labelSelector"), get("fieldSelector"));
        let st = lock(&self.state);
        let items: Vec<Value> = st
            .objects
            .get(key)
            .map(|m| {
                m.values()
                    .filter(|o| ns.is_empty() || obj_ns(o) == ns)
                    .filter(|o| selector_matches(o, labels, true))
                    .filter(|o| selector_matches(o, fields, false))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let kind = list_kind(group, plural);
        json_ok(json!({"apiVersion": "v1", "kind": kind,
            "metadata": {"resourceVersion": st.version.to_string()}, "items": items}))
    }

    fn watch(&self, key: &str, ns: &str, from: Option<u64>) -> Response<BoxBody> {
        let (key, ns) = (key.to_string(), ns.to_string());
        let (rx, replay) = {
            let st = lock(&self.state);
            let rx = self.events.subscribe();
            let replay: Vec<(u64, String)> = match from {
                Some(from) => st
                    .log
                    .iter()
                    .filter(|(rv, k, _)| *rv > from && *k == key)
                    .map(|(rv, _, l)| (*rv, l.clone()))
                    .collect(),
                None => Vec::new(),
            };
            (rx, replay)
        };
        let last = replay.last().map(|(rv, _)| *rv).or(from).unwrap_or(0);
        let in_ns = move |line: &str| -> bool {
            if ns.is_empty() {
                return true;
            }
            let v: Value = serde_json::from_str(line).unwrap_or_default();
            obj_ns(&v["object"]) == ns
        };
        let in_ns2 = in_ns.clone();
        let replayed = futures::stream::iter(
            replay
                .into_iter()
                .filter(move |(_, l)| in_ns(l))
                .map(|(_, l)| l),
        );
        let live = futures::stream::unfold(rx, move |mut rx| {
            let key = key.clone();
            let in_ns = in_ns2.clone();
            async move {
                loop {
                    match rx.recv().await {
                        Ok((rv, k, line)) if k == key && rv > last && in_ns(&line) => {
                            return Some((line, rx));
                        }
                        Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => return None,
                    }
                }
            }
        });
        let stream = replayed.chain(live).map(|mut l| {
            l.push('\n');
            Ok::<_, Infallible>(http_body::Frame::data(Bytes::from(l.into_bytes())))
        });
        Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(StreamBody::new(stream).boxed_unsync())
            .expect("response")
    }

    fn log(&self, ns: &str, pod: &str, params: &[(String, String)]) -> Response<BoxBody> {
        let get = |k: &str| params.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        let container = get("container").unwrap_or_default();
        let st = lock(&self.state);
        let prev = get("previous").is_some_and(|p| p == "true");
        let text = st
            .logs
            .get(&format!(
                "{ns}/{pod}/{container}{}",
                if prev { "/previous" } else { "" }
            ))
            .or_else(|| st.logs.get(&format!("{ns}/{pod}/")))
            .cloned();
        let keep_open = st.keep_logs_open && get("follow").is_some_and(|f| f == "true");
        drop(st);
        let Some(text) = text else {
            return status(404, "NotFound", &format!("pods \"{pod}\" not found"));
        };
        // `tailLines` is honoured so the UI's tail request is testable.
        let text = match get("tailLines").and_then(|t| t.parse::<usize>().ok()) {
            Some(n) => {
                let lines: Vec<&str> = text.lines().collect();
                let from = lines.len().saturating_sub(n);
                let mut t = lines[from..].join("\n");
                t.push('\n');
                t
            }
            None => text,
        };
        // `timestamps=true` prefixes each line like the real API does.
        let text = if get("timestamps").is_some_and(|t| t == "true") {
            text.lines()
                .enumerate()
                .map(|(i, l)| {
                    format!(
                        "2026-12-01T10:{:02}:{:02}.000000000Z {l}\n",
                        (i / 60) % 60,
                        i % 60
                    )
                })
                .collect()
        } else {
            text
        };
        let first = futures::stream::once(async move {
            Ok::<_, Infallible>(http_body::Frame::data(Bytes::from(text)))
        });
        let body = if keep_open {
            StreamBody::new(
                first
                    .chain(futures::stream::pending())
                    .map(|r| r.map_err(|e| match e {})),
            )
            .boxed_unsync()
        } else {
            StreamBody::new(first.map(|r| r.map_err(|e| match e {}))).boxed_unsync()
        };
        Response::builder()
            .status(200)
            .header("content-type", "text/plain")
            .body(body)
            .expect("response")
    }

    fn patch(
        &self,
        key: &str,
        ns: &str,
        name: &str,
        sub: Option<&str>,
        body: Value,
    ) -> Response<BoxBody> {
        let mut st = lock(&self.state);
        st.version += 1;
        let rv = st.version.to_string();
        let Some(obj) = st
            .objects
            .get_mut(key)
            .and_then(|m| m.get_mut(&obj_key(ns, name)))
        else {
            return status(404, "NotFound", &format!("\"{name}\" not found"));
        };
        // Optimistic concurrency like the real server: a stale resourceVersion is a conflict.
        if let Some(sent) = body
            .pointer("/metadata/resourceVersion")
            .and_then(Value::as_str)
            && sub.is_none()
            && obj
                .pointer("/metadata/resourceVersion")
                .and_then(Value::as_str)
                != Some(sent)
        {
            return status(
                409,
                "Conflict",
                &format!(
                    "Operation cannot be fulfilled on \"{name}\": the object has been modified; please apply your changes to the latest version and try again"
                ),
            );
        }
        merge(obj, &body);
        obj["metadata"]["resourceVersion"] = json!(rv);
        let out = obj.clone();
        emit(&mut st, &self.events, key, "MODIFIED", &out);
        if sub == Some("scale") {
            let replicas = at(&out, "spec.replicas").clone();
            return json_ok(json!({"apiVersion": "autoscaling/v1", "kind": "Scale",
                "metadata": {"name": name, "namespace": ns}, "spec": {"replicas": replicas},
                "status": {"replicas": replicas}}));
        }
        json_ok(out)
    }

    fn create(&self, key: &str, ns: &str, mut body: Value) -> Response<BoxBody> {
        let mut st = lock(&self.state);
        st.version += 1;
        let rv = st.version.to_string();
        body["metadata"]["resourceVersion"] = json!(rv);
        if !ns.is_empty() {
            body["metadata"]["namespace"] = json!(ns);
        }
        body["metadata"]["uid"] = json!(format!("uid-{rv}"));
        let k = obj_key(obj_ns(&body), obj_name(&body));
        if st.objects.get(key).is_some_and(|m| m.contains_key(&k)) {
            return status(
                409,
                "AlreadyExists",
                &format!("\"{}\" already exists", obj_name(&body)),
            );
        }
        st.objects
            .entry(key.to_string())
            .or_default()
            .insert(k, body.clone());
        emit(&mut st, &self.events, key, "ADDED", &body);
        let mut r = json_ok(body);
        *r.status_mut() = StatusCode::CREATED;
        r
    }
}

type BoxBody = http_body_util::combinators::UnsyncBoxBody<Bytes, Infallible>;

fn full(bytes: Vec<u8>) -> BoxBody {
    http_body_util::Full::new(Bytes::from(bytes))
        .map_err(|e| match e {})
        .boxed_unsync()
}

fn json_ok(v: Value) -> Response<BoxBody> {
    Response::builder()
        .status(200)
        .header("content-type", "application/json")
        .body(full(serde_json::to_vec(&v).unwrap_or_default()))
        .expect("response")
}

fn status(code: u16, reason: &str, message: &str) -> Response<BoxBody> {
    let v = json!({"kind": "Status", "apiVersion": "v1", "metadata": {}, "status": "Failure",
        "message": message, "reason": reason, "code": code});
    Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(full(serde_json::to_vec(&v).unwrap_or_default()))
        .expect("response")
}

fn list_kind(group: &str, plural: &str) -> String {
    let mut k: String = plural
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .chain(plural.chars().skip(1))
        .collect();
    if group == "metrics.k8s.io" {
        k = format!("{}Metrics", k.trim_end_matches('s'));
    }
    format!("{k}List")
}

fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (pct_decode(k), pct_decode(v))
        })
        .collect()
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=b,c=d` equality selectors. For labels the key is looked up in `metadata.labels`; for
/// fields it is a dotted path.
fn selector_matches(obj: &Value, selector: &str, labels: bool) -> bool {
    selector.split(',').filter(|t| !t.is_empty()).all(|term| {
        let Some((k, v)) = term.split_once('=') else {
            return true;
        };
        let k = k.trim_end_matches('!');
        let actual = if labels {
            obj.pointer("/metadata/labels")
                .and_then(|l| l.get(k))
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            let p = at(obj, k);
            p.as_str().map(str::to_string)
        };
        actual.as_deref() == Some(v.trim_start_matches('='))
    })
}

/// JSON merge patch (RFC 7386): objects merge recursively, `null` deletes, the rest replaces.
pub fn merge(target: &mut Value, patch: &Value) {
    match (target.as_object_mut(), patch.as_object()) {
        (Some(t), Some(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    t.remove(k);
                } else {
                    merge(t.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        _ => *target = patch.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::builtin;
    use kube::api::{Api, DynamicObject, ListParams};

    #[test]
    fn merge_patch_semantics() {
        let mut a = json!({"a": 1, "b": {"c": 2, "d": 3}, "e": [1]});
        merge(
            &mut a,
            &json!({"b": {"c": null, "x": 9}, "e": [2], "f": true}),
        );
        assert_eq!(
            a,
            json!({"a": 1, "b": {"d": 3, "x": 9}, "e": [2], "f": true})
        );
    }

    #[test]
    fn selectors() {
        let o = json!({"metadata": {"labels": {"app": "web"}}, "spec": {"nodeName": "n1"}});
        assert!(selector_matches(&o, "app=web", true));
        assert!(!selector_matches(&o, "app=db", true));
        assert!(selector_matches(&o, "spec.nodeName=n1", false));
        assert!(selector_matches(&o, "", true));
        assert_eq!(pct_decode("a%3Db%2Cc+d"), "a=b,c d");
    }

    #[tokio::test]
    async fn serves_list_and_get_through_a_real_client() {
        let fake = FakeCluster::new();
        let pods = builtin("pods").unwrap();
        fake.add(
            &pods,
            json!({"metadata": {"name": "a", "namespace": "x", "labels": {"app": "web"}}}),
        );
        fake.add(&pods, json!({"metadata": {"name": "b", "namespace": "y"}}));
        let c = fake.client();
        let api: Api<DynamicObject> = Api::all_with(c.clone(), &pods.api_resource());
        assert_eq!(
            api.list(&ListParams::default()).await.unwrap().items.len(),
            2
        );
        let ns_api: Api<DynamicObject> = Api::namespaced_with(c.clone(), "x", &pods.api_resource());
        assert_eq!(
            ns_api
                .list(&ListParams::default())
                .await
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(
            ns_api
                .list(&ListParams::default().labels("app=db"))
                .await
                .unwrap()
                .items
                .len(),
            0
        );
        assert_eq!(
            ns_api.get("a").await.unwrap().metadata.name.as_deref(),
            Some("a")
        );
        assert!(ns_api.get("zzz").await.is_err());
        assert_eq!(c.apiserver_version().await.unwrap().git_version, "v1.34.1");
    }
}
