//! Background engine: a small tokio runtime that runs watchers, log streams, exec sessions,
//! port-forwards and actions, and reports to the UI thread through a channel of [`Event`]s.
//!
//! The UI never blocks on the network. Every long-lived task is owned by a [`Guard`]; dropping
//! the guard aborts the task, so closing a tab or switching context cleans up after itself.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use futures::{AsyncBufReadExt, SinkExt, StreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::Client;
use kube::api::{Api, AttachParams, DynamicObject, ListParams, LogParams, TerminalSize};
use kube::config::{KubeConfigOptions, Kubeconfig};
use kube::runtime::{WatchStreamExt, watcher};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;

use crate::columns::{self, arr, obj_name, obj_ns, s};
use crate::errors::{explain, explain_kube};
use crate::kinds::{KindRef, builtin, crd_to_kind};
use crate::ops::{self, Action};
use crate::quantity::{parse_bytes, parse_cpu_milli};
use crate::store::{Metrics, TableMsg, Usage, make_row};
use crate::timefmt::now_secs;

#[derive(Clone, Debug, Default)]
pub struct ClusterInfo {
    pub context: String,
    pub server: String,
    pub version: String,
    pub platform: String,
    pub default_namespace: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardState {
    Starting,
    Listening { local_port: u16 },
    Error(String),
}

/// What a one-shot query is for, so the UI can route the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    ObjectEvents,
    RelatedPods,
}

pub enum Event {
    Connected {
        session: u64,
        client: Client,
        info: ClusterInfo,
    },
    ConnectFailed {
        session: u64,
        error: String,
    },
    Table {
        session: u64,
        key: String,
        msgs: Vec<TableMsg>,
    },
    Metrics {
        session: u64,
        metrics: Metrics,
    },
    Crds {
        session: u64,
        kinds: Vec<KindRef>,
    },
    Log {
        id: u64,
        lines: Vec<String>,
    },
    LogEnded {
        id: u64,
        error: Option<String>,
    },
    ExecData {
        id: u64,
        data: Vec<u8>,
    },
    ExecEnded {
        id: u64,
        error: Option<String>,
    },
    Forward {
        id: u64,
        state: ForwardState,
        connections: u32,
    },
    Action {
        label: String,
        result: Result<String, String>,
    },
    Query {
        token: u64,
        purpose: Purpose,
        result: Result<Vec<Value>, String>,
    },
}

#[derive(Clone)]
pub struct Notifier {
    tx: mpsc::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Notifier {
    pub fn new(tx: mpsc::Sender<Event>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Notifier {
            tx,
            wake: Arc::new(wake),
        }
    }

    /// `false` when the UI side is gone.
    pub fn send(&self, ev: Event) -> bool {
        let ok = self.tx.send(ev).is_ok();
        (self.wake)();
        ok
    }
}

/// Aborts its task when dropped.
pub struct Guard(AbortHandle);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WatchSpec {
    pub kind: KindRef,
    pub namespace: Option<String>,
}

impl WatchSpec {
    pub fn key(&self) -> String {
        watch_key(&self.kind, self.namespace.as_deref())
    }
}

pub fn watch_key(kind: &KindRef, ns: Option<&str>) -> String {
    match (ns, kind.namespaced) {
        (Some(n), true) => format!("{}@{n}", kind.id()),
        _ => format!("{}@*", kind.id()),
    }
}

#[derive(Clone, Debug)]
pub struct LogSpec {
    pub ns: String,
    pub pod: String,
    pub container: String,
    pub follow: bool,
    pub previous: bool,
    pub timestamps: bool,
    pub tail: i64,
}

#[derive(Clone, Debug)]
pub enum ForwardTarget {
    Pod {
        name: String,
    },
    /// Resolved to a ready pod behind the service when the first connection is made.
    Service {
        name: String,
    },
}

#[derive(Clone, Debug)]
pub struct ForwardSpec {
    pub ns: String,
    pub target: ForwardTarget,
    /// Pod container port, or the service port for a service target.
    pub remote_port: u16,
    /// `0` picks a free port.
    pub local_port: u16,
}

pub enum ExecInput {
    Data(Vec<u8>),
    Resize { rows: u16, cols: u16 },
}

pub struct ExecHandle {
    pub id: u64,
    pub input: UnboundedSender<ExecInput>,
    _guard: Guard,
}

pub struct Engine {
    rt: tokio::runtime::Runtime,
    pub notify: Notifier,
    client: Option<Client>,
    pub session: u64,
    watches: HashMap<WatchSpec, Guard>,
    aux: Vec<Guard>,
    next_id: Arc<AtomicU64>,
}

impl Engine {
    pub fn new(notify: Notifier) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rudder-net")
            .enable_all()
            .build()
            .expect("tokio runtime");
        Engine {
            rt,
            notify,
            client: None,
            session: 0,
            watches: HashMap::new(),
            aux: Vec::new(),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn client(&self) -> Option<Client> {
        self.client.clone()
    }

    pub fn handle(&self) -> tokio::runtime::Handle {
        self.rt.handle().clone()
    }

    fn spawn<F>(&self, fut: F) -> Guard
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        Guard(self.rt.spawn(fut).abort_handle())
    }

    /// Drop everything tied to the current cluster and start a new session.
    /// Run `f` with this engine's tokio runtime entered (tower buffers spawn their worker on
    /// construction, so building a client needs a reactor).
    pub fn in_runtime<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.rt.enter();
        f()
    }

    pub fn reset(&mut self) -> u64 {
        self.watches.clear();
        self.aux.clear();
        self.client = None;
        self.session += 1;
        self.session
    }

    /// Build a client for `context` in the background; answers with `Connected` / `ConnectFailed`.
    pub fn connect(&mut self, kubeconfig: Kubeconfig, context: String) -> u64 {
        let session = self.reset();
        let notify = self.notify.clone();
        let g = self.spawn(async move {
            match build_client(kubeconfig, &context).await {
                Ok((client, info)) => {
                    notify.send(Event::Connected {
                        session,
                        client,
                        info,
                    });
                }
                Err(error) => {
                    notify.send(Event::ConnectFailed { session, error });
                }
            }
        });
        // The connect task is short-lived; keep the guard so a newer connect() cancels it.
        self.aux.push(g);
        session
    }

    /// Use an already-built client (the fake API in demo mode and tests).
    pub fn connect_with(&mut self, client: Client, info: ClusterInfo) -> u64 {
        let session = self.reset();
        self.notify.send(Event::Connected {
            session,
            client,
            info,
        });
        session
    }

    /// Called by the UI on `Connected`: remember the client and start metrics + CRD discovery.
    pub fn attach(&mut self, client: Client) {
        self.client = Some(client.clone());
        let (n, session) = (self.notify.clone(), self.session);
        let c = client.clone();
        let g = self.spawn(metrics_task(c, n, session));
        self.aux.push(g);
        let (n, session) = (self.notify.clone(), self.session);
        let g = self.spawn(crd_task(client, n, session));
        self.aux.push(g);
    }

    /// Make the running watchers match `wanted` exactly.
    pub fn set_watches(&mut self, wanted: &HashSet<WatchSpec>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.watches.retain(|k, _| wanted.contains(k));
        for spec in wanted {
            if !self.watches.contains_key(spec) {
                let g = self.spawn(watch_task(
                    client.clone(),
                    spec.clone(),
                    self.notify.clone(),
                    self.session,
                ));
                self.watches.insert(spec.clone(), g);
            }
        }
    }

    pub fn watching(&self) -> usize {
        self.watches.len()
    }

    pub fn run_action(&self, action: Action) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let notify = self.notify.clone();
        // Actions finish quickly and must complete even if the UI moves on: detach them.
        self.rt.spawn(async move {
            let label = action.label();
            let result = ops::perform(&client, &action).await;
            notify.send(Event::Action { label, result });
        });
    }

    /// One-shot list used by the detail panel (events, related pods).
    pub fn query(&self, token: u64, purpose: Purpose, kind: KindRef, obj: Value) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let notify = self.notify.clone();
        self.rt.spawn(async move {
            let result = match purpose {
                Purpose::ObjectEvents => ops::events_for(&client, &kind, &obj).await,
                Purpose::RelatedPods => match ops::related_pods_query(&kind, &obj) {
                    Some((ns, lp)) => {
                        let pods = builtin("pods").expect("builtin");
                        ops::list_values(&client, &pods, ns.as_deref(), &lp).await
                    }
                    None => Ok(Vec::new()),
                },
            };
            notify.send(Event::Query {
                token,
                purpose,
                result,
            });
        });
    }

    pub fn start_logs(&self, spec: LogSpec) -> Option<(u64, Guard)> {
        let client = self.client.clone()?;
        let id = self.next_id();
        let g = self.spawn(log_task(client, spec, self.notify.clone(), id));
        Some((id, g))
    }

    pub fn start_exec(
        &self,
        ns: String,
        pod: String,
        container: String,
        rows: u16,
        cols: u16,
    ) -> Option<ExecHandle> {
        let client = self.client.clone()?;
        let id = self.next_id();
        let (tx, rx) = unbounded_channel();
        let g = self.spawn(exec_task(
            client,
            ns,
            pod,
            container,
            (rows, cols),
            rx,
            self.notify.clone(),
            id,
        ));
        Some(ExecHandle {
            id,
            input: tx,
            _guard: g,
        })
    }

    /// An exec handle that is not connected to any pod (input is discarded). Used by screenshots
    /// and tests to show a terminal without a cluster.
    #[doc(hidden)]
    pub fn detached_exec(&self) -> ExecHandle {
        let id = self.next_id();
        let (tx, mut rx) = unbounded_channel::<ExecInput>();
        let g = self.spawn(async move { while rx.recv().await.is_some() {} });
        ExecHandle {
            id,
            input: tx,
            _guard: g,
        }
    }

    pub fn start_forward(&self, spec: ForwardSpec) -> Option<(u64, Guard)> {
        let client = self.client.clone()?;
        let id = self.next_id();
        let g = self.spawn(forward_task(client, spec, self.notify.clone(), id));
        Some((id, g))
    }
}

// ---------------------------------------------------------------- connection

pub async fn build_client(
    kubeconfig: Kubeconfig,
    context: &str,
) -> Result<(Client, ClusterInfo), String> {
    let opts = KubeConfigOptions {
        context: Some(context.to_string()),
        ..Default::default()
    };
    let mut cfg = kube::Config::from_custom_kubeconfig(kubeconfig, &opts)
        .await
        .map_err(|e| format!("The kubeconfig context `{context}` could not be used: {e}"))?;
    cfg.connect_timeout = Some(Duration::from_secs(10));
    let server = cfg.cluster_url.to_string();
    let default_namespace =
        Some(cfg.default_namespace.clone()).filter(|n| !n.is_empty() && n != "default");
    let client = Client::try_from(cfg).map_err(|e| explain_kube(&e, "set up the client"))?;
    let info = probe(&client, context, &server, default_namespace).await?;
    Ok((client, info))
}

/// First real request: also proves the credentials work.
pub async fn probe(
    client: &Client,
    context: &str,
    server: &str,
    default_namespace: Option<String>,
) -> Result<ClusterInfo, String> {
    let v = tokio::time::timeout(Duration::from_secs(25), client.apiserver_version())
        .await
        .map_err(|_| {
            format!(
                "Cannot reach the cluster API server at {server}: no answer within 25 seconds.\n\
                 Check your VPN / network and that the cluster is running."
            )
        })?
        .map_err(|e| explain_kube(&e, "ask the cluster for its version"))?;
    Ok(ClusterInfo {
        context: context.to_string(),
        server: server.to_string(),
        version: v.git_version,
        platform: v.platform,
        default_namespace,
    })
}

// ---------------------------------------------------------------- watchers

pub fn to_value(kind: &KindRef, obj: &DynamicObject) -> Value {
    let mut v = serde_json::to_value(obj).unwrap_or(Value::Null);
    ops::ensure_type_meta(&mut v, kind);
    v
}

/// Translate one batch of watcher output into table deltas.
pub fn translate(
    kind: &KindRef,
    batch: Vec<Result<watcher::Event<DynamicObject>, watcher::Error>>,
) -> Vec<TableMsg> {
    let now = now_secs();
    let mut out = Vec::with_capacity(batch.len());
    for item in batch {
        match item {
            Ok(watcher::Event::Init) => out.push(TableMsg::InitStart),
            Ok(watcher::Event::InitApply(o)) | Ok(watcher::Event::Apply(o)) => {
                out.push(TableMsg::Upsert(Box::new(make_row(
                    kind,
                    to_value(kind, &o),
                    now,
                ))));
            }
            Ok(watcher::Event::Delete(o)) => {
                out.push(TableMsg::Delete(crate::store::row_key(
                    columns::obj_ns(&to_value(kind, &o)),
                    obj_name(&to_value(kind, &o)),
                )));
            }
            Ok(watcher::Event::InitDone) => out.push(TableMsg::InitDone),
            Err(e) => out.push(TableMsg::Error(explain(
                &e,
                &format!("list {}", kind.title().to_lowercase()),
            ))),
        }
    }
    out
}

pub async fn watch_task(client: Client, spec: WatchSpec, notify: Notifier, session: u64) {
    let ar = spec.kind.api_resource();
    let api: Api<DynamicObject> = match (&spec.namespace, spec.kind.namespaced) {
        (Some(ns), true) => Api::namespaced_with(client, ns, &ar),
        _ => Api::all_with(client, &ar),
    };
    let key = spec.key();
    let kind = spec.kind.clone();
    let mut stream = watcher(api, watcher::Config::default())
        .default_backoff()
        .ready_chunks(256)
        .boxed();
    while let Some(batch) = stream.next().await {
        let msgs = translate(&kind, batch);
        if !notify.send(Event::Table {
            session,
            key: key.clone(),
            msgs,
        }) {
            return;
        }
    }
}

// ---------------------------------------------------------------- metrics + CRDs

fn metrics_resource(kind: &str, plural: &str) -> kube::api::ApiResource {
    kube::api::ApiResource::from_gvk_with_plural(
        &kube::api::GroupVersionKind::gvk("metrics.k8s.io", "v1beta1", kind),
        plural,
    )
}

/// Parse `PodMetrics` / `NodeMetrics` list items into usage maps.
pub fn parse_metrics(pods: &[Value], nodes: &[Value]) -> Metrics {
    let mut m = Metrics {
        available: Some(true),
        ..Default::default()
    };
    for p in pods {
        let (mut cpu, mut mem) = (0.0, 0.0);
        for c in arr(p, "containers") {
            cpu += parse_cpu_milli(s(c, "usage.cpu")).unwrap_or(0.0);
            mem += parse_bytes(s(c, "usage.memory")).unwrap_or(0.0);
        }
        m.pods.insert(
            crate::store::row_key(obj_ns(p), obj_name(p)),
            Usage {
                cpu_milli: cpu,
                mem_bytes: mem,
            },
        );
    }
    for n in nodes {
        m.nodes.insert(
            obj_name(n).to_string(),
            Usage {
                cpu_milli: parse_cpu_milli(s(n, "usage.cpu")).unwrap_or(0.0),
                mem_bytes: parse_bytes(s(n, "usage.memory")).unwrap_or(0.0),
            },
        );
    }
    m
}

async fn list_raw(api: &Api<DynamicObject>) -> Result<Vec<Value>, kube::Error> {
    let l = api.list(&ListParams::default()).await?;
    Ok(l.items
        .iter()
        .filter_map(|o| serde_json::to_value(o).ok())
        .collect())
}

/// Polls metrics-server. When it is not installed (or not readable) the columns stay hidden:
/// no error is shown, the task just stops.
pub async fn metrics_task(client: Client, notify: Notifier, session: u64) {
    let pods: Api<DynamicObject> =
        Api::all_with(client.clone(), &metrics_resource("PodMetrics", "pods"));
    let nodes: Api<DynamicObject> =
        Api::all_with(client, &metrics_resource("NodeMetrics", "nodes"));
    let mut failures = 0u8;
    loop {
        match (list_raw(&pods).await, list_raw(&nodes).await) {
            (Ok(p), Ok(n)) => {
                failures = 0;
                if !notify.send(Event::Metrics {
                    session,
                    metrics: parse_metrics(&p, &n),
                }) {
                    return;
                }
            }
            (p, n) => {
                // 404 = no metrics-server, 403 = not allowed: hide silently. Anything else gets
                // a few retries (the API may just be slow).
                let permanent = [p.err(), n.err()].into_iter().flatten().all(|e| {
                    matches!(&e, kube::Error::Api(st) if st.code == 404 || st.code == 403 || st.code == 503)
                });
                failures += 1;
                if permanent || failures >= 3 {
                    notify.send(Event::Metrics {
                        session,
                        metrics: Metrics {
                            available: Some(false),
                            ..Default::default()
                        },
                    });
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

pub async fn crd_task(client: Client, notify: Notifier, session: u64) {
    let ar = kube::api::ApiResource::from_gvk_with_plural(
        &kube::api::GroupVersionKind::gvk("apiextensions.k8s.io", "v1", "CustomResourceDefinition"),
        "customresourcedefinitions",
    );
    let api: Api<DynamicObject> = Api::all_with(client, &ar);
    let mut kinds: Vec<KindRef> = match list_raw(&api).await {
        Ok(items) => items.iter().filter_map(crd_to_kind).collect(),
        // No access to CRDs: the generic view simply has nothing to offer.
        Err(e) => {
            log::info!("CRD discovery: {e}");
            Vec::new()
        }
    };
    kinds.sort_by(|a, b| {
        (a.kind.as_str(), a.group.as_str()).cmp(&(b.kind.as_str(), b.group.as_str()))
    });
    notify.send(Event::Crds { session, kinds });
}

// ---------------------------------------------------------------- logs

pub async fn log_task(client: Client, spec: LogSpec, notify: Notifier, id: u64) {
    let api: Api<Pod> = Api::namespaced(client, &spec.ns);
    let lp = LogParams {
        container: Some(spec.container.clone()).filter(|c| !c.is_empty()),
        follow: spec.follow,
        previous: spec.previous,
        timestamps: spec.timestamps,
        tail_lines: Some(spec.tail),
        ..Default::default()
    };
    let stream = match api.log_stream(&spec.pod, &lp).await {
        Ok(s) => s,
        Err(e) => {
            let what = format!(
                "read the {}logs of {}",
                if spec.previous { "previous " } else { "" },
                spec.pod
            );
            notify.send(Event::LogEnded {
                id,
                error: Some(explain_kube(&e, &what)),
            });
            return;
        }
    };
    let mut lines = stream.lines();
    let mut buf: Vec<String> = Vec::new();
    let mut error = None;
    loop {
        match tokio::time::timeout(Duration::from_millis(60), lines.next()).await {
            Ok(Some(Ok(l))) => {
                buf.push(l);
                if buf.len() >= 500
                    && !notify.send(Event::Log {
                        id,
                        lines: std::mem::take(&mut buf),
                    })
                {
                    return;
                }
            }
            Ok(Some(Err(e))) => {
                error = Some(format!("The log stream was interrupted: {e}"));
                break;
            }
            Ok(None) => break,
            Err(_) => {
                if !buf.is_empty()
                    && !notify.send(Event::Log {
                        id,
                        lines: std::mem::take(&mut buf),
                    })
                {
                    return;
                }
            }
        }
    }
    if !buf.is_empty() {
        notify.send(Event::Log { id, lines: buf });
    }
    notify.send(Event::LogEnded { id, error });
}

// ---------------------------------------------------------------- exec

#[allow(clippy::too_many_arguments)]
async fn exec_task(
    client: Client,
    ns: String,
    pod: String,
    container: String,
    size: (u16, u16),
    mut input: UnboundedReceiver<ExecInput>,
    notify: Notifier,
    id: u64,
) {
    let api: Api<Pod> = Api::namespaced(client, &ns);
    let mut ap = AttachParams::interactive_tty();
    if !container.is_empty() {
        ap = ap.container(container);
    }
    let mut proc = match api.exec(&pod, crate::term::SHELL_CMD, &ap).await {
        Ok(p) => p,
        Err(e) => {
            notify.send(Event::ExecEnded {
                id,
                error: Some(explain_kube(&e, &format!("open a shell in {pod}"))),
            });
            return;
        }
    };
    let (Some(mut stdin), Some(mut stdout), Some(mut sizes)) =
        (proc.stdin(), proc.stdout(), proc.terminal_size())
    else {
        notify.send(Event::ExecEnded {
            id,
            error: Some("The server did not give a terminal.".into()),
        });
        return;
    };
    let _ = sizes
        .send(TerminalSize {
            width: size.1,
            height: size.0,
        })
        .await;
    let mut buf = vec![0u8; 8192];
    loop {
        tokio::select! {
            n = stdout.read(&mut buf) => match n {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if !notify.send(Event::ExecData { id, data: buf[..n].to_vec() }) { return; }
                }
            },
            msg = input.recv() => match msg {
                Some(ExecInput::Data(d)) => { if stdin.write_all(&d).await.is_err() { break; } }
                Some(ExecInput::Resize { rows, cols }) => {
                    let _ = sizes.send(TerminalSize { width: cols, height: rows }).await;
                }
                None => break,
            },
        }
    }
    // The remote status says why the shell ended (exit code, container gone).
    let error = match proc.take_status() {
        Some(fut) => tokio::time::timeout(Duration::from_secs(2), fut)
            .await
            .ok()
            .flatten()
            .and_then(|st| {
                if st.status.as_deref() == Some("Failure") {
                    st.message
                } else {
                    None
                }
            }),
        None => None,
    }
    .filter(|m| !m.is_empty());
    notify.send(Event::ExecEnded { id, error });
}

// ---------------------------------------------------------------- port-forward

async fn forward_task(client: Client, spec: ForwardSpec, notify: Notifier, id: u64) {
    let send = |state: ForwardState, conns: u32| {
        notify.send(Event::Forward {
            id,
            state,
            connections: conns,
        });
    };
    send(ForwardState::Starting, 0);
    let listener = match TcpListener::bind(("127.0.0.1", spec.local_port)).await {
        Ok(l) => l,
        Err(e) => {
            send(
                ForwardState::Error(format!(
                    "Cannot listen on 127.0.0.1:{}: {e}. Pick another local port.",
                    spec.local_port
                )),
                0,
            );
            return;
        }
    };
    let local_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(spec.local_port);
    send(ForwardState::Listening { local_port }, 0);
    let live = Arc::new(std::sync::atomic::AtomicU32::new(0));
    loop {
        let Ok((mut tcp, _)) = listener.accept().await else {
            break;
        };
        let (client, spec, notify2, live2) =
            (client.clone(), spec.clone(), notify.clone(), live.clone());
        tokio::spawn(async move {
            let report = |n: u32| {
                notify2.send(Event::Forward {
                    id,
                    state: ForwardState::Listening { local_port },
                    connections: n,
                });
            };
            report(live2.fetch_add(1, Ordering::Relaxed) + 1);
            let result = forward_one(&client, &spec, &mut tcp).await;
            if let Err(e) = result {
                notify2.send(Event::Forward {
                    id,
                    state: ForwardState::Error(e),
                    connections: 0,
                });
            }
            report(live2.fetch_sub(1, Ordering::Relaxed).saturating_sub(1));
        });
    }
}

async fn forward_one(
    client: &Client,
    spec: &ForwardSpec,
    tcp: &mut tokio::net::TcpStream,
) -> Result<(), String> {
    let (pod, port) = match &spec.target {
        ForwardTarget::Pod { name } => (name.clone(), spec.remote_port),
        ForwardTarget::Service { name } => {
            let svc_kind = builtin("services").expect("builtin");
            let svc = ops::api_for(client, &svc_kind, &spec.ns)
                .get(name)
                .await
                .map_err(|e| explain_kube(&e, &format!("read service {name}")))?;
            let svc = serde_json::to_value(&svc).unwrap_or_default();
            let (_, lp) = ops::related_pods_query(&svc_kind, &svc).ok_or_else(|| {
                format!("Service {name} has no selector, so it has no pods to forward to.")
            })?;
            let pods = ops::list_values(
                client,
                &builtin("pods").expect("builtin"),
                Some(&spec.ns),
                &lp,
            )
            .await?;
            ops::service_target(&svc, &pods, spec.remote_port)
                .ok_or_else(|| format!("No pod is available behind service {name}."))?
        }
    };
    let api: Api<Pod> = Api::namespaced(client.clone(), &spec.ns);
    let mut pf = api
        .portforward(&pod, &[port])
        .await
        .map_err(|e| explain_kube(&e, &format!("forward to {pod}:{port}")))?;
    let mut upstream = pf
        .take_stream(port)
        .ok_or_else(|| "The port-forward stream was not available.".to_string())?;
    let _ = tokio::io::copy_bidirectional(tcp, &mut upstream).await;
    let _ = upstream.shutdown().await;
    drop(pf);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn watch_keys_distinguish_scope() {
        let pods = builtin("pods").unwrap();
        let nodes = builtin("nodes").unwrap();
        assert_eq!(watch_key(&pods, Some("a")), "pods@a");
        assert_eq!(watch_key(&pods, None), "pods@*");
        // A namespace does not apply to cluster-scoped kinds.
        assert_eq!(watch_key(&nodes, Some("a")), "nodes@*");
    }

    #[test]
    fn metrics_are_summed_per_pod() {
        let pods = vec![json!({"metadata": {"name": "p", "namespace": "n"},
            "containers": [{"usage": {"cpu": "100m", "memory": "64Mi"}}, {"usage": {"cpu": "50m", "memory": "32Mi"}}]})];
        let nodes =
            vec![json!({"metadata": {"name": "n1"}, "usage": {"cpu": "1500m", "memory": "2Gi"}})];
        let m = parse_metrics(&pods, &nodes);
        assert!(m.usable());
        assert_eq!(m.pods["n/p"].cpu_milli, 150.0);
        assert_eq!(m.pods["n/p"].mem_bytes, 96.0 * 1024.0 * 1024.0);
        assert_eq!(m.nodes["n1"].cpu_milli, 1500.0);
    }
}
