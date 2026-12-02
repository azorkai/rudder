//! Application state and behaviour. The UI modules draw this state and call its methods; every
//! cluster interaction goes through the [`Engine`], so nothing here blocks.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use serde_json::Value;

use crate::columns::{self, Tone};
use crate::config::{self, Config, ThemeChoice};
use crate::engine::{
    ClusterInfo, Engine, Event, ExecHandle, ExecInput, ForwardSpec, ForwardState, ForwardTarget,
    Guard, LogSpec, Notifier, Purpose, WatchSpec, watch_key,
};
use crate::kinds::{self, KindRef, builtin};
use crate::kubeconfig::{self, Loaded};
use crate::logbuf::LogBuffer;
use crate::ops::Action;
use crate::store::{Metrics, Row, Sort, Table, view as table_view};
use crate::summary;
use crate::term::Terminal;
use crate::timefmt::now_secs;
use crate::yamlutil;

const DEMO_SERVER: &str = "https://demo.invalid:6443";

#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    Idle,
    Connecting(String),
    Connected,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Overview,
    Kind(KindRef),
    Forwards,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub kind: KindRef,
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailTab {
    Summary,
    Yaml,
    Logs,
    Shell,
    Events,
}

#[derive(Default)]
pub struct YamlState {
    pub editing: bool,
    pub buffer: String,
    /// The object as it was when editing started (the diff base and the identity check).
    pub base: Option<Value>,
    pub review: bool,
    pub error: Option<String>,
    /// Label of the apply action in flight.
    pub applying: Option<String>,
    pub reveal_secret: bool,
    /// Line diff shown on the review step.
    pub diff: Vec<yamlutil::DiffLine>,
    /// Rendered read-only YAML: (object key + resourceVersion, revealed, text).
    pub cache: Option<(String, bool, String)>,
}

pub struct LogView {
    pub id: u64,
    pub _guard: Guard,
    pub spec: LogSpec,
    pub buffer: LogBuffer,
    pub ended: Option<Option<String>>,
    pub follow: bool,
    pub search: String,
    pub only_matches: bool,
    pub containers: Vec<String>,
}

pub struct ShellView {
    pub handle: ExecHandle,
    pub term: Terminal,
    pub container: String,
    pub ended: Option<Option<String>>,
    pub size_sent: (u16, u16),
}

#[derive(Default)]
pub struct QueryState {
    pub token: u64,
    pub loading: bool,
    pub items: Vec<Value>,
    pub error: Option<String>,
    pub asked: Option<Instant>,
}

pub struct Detail {
    pub tab: DetailTab,
    pub yaml: YamlState,
    pub logs: Option<LogView>,
    pub shell: Option<ShellView>,
    pub events: QueryState,
    pub pods: QueryState,
    pub revealed: HashSet<String>,
    pub log_container: String,
}

impl Default for Detail {
    fn default() -> Self {
        Detail {
            tab: DetailTab::Summary,
            yaml: YamlState::default(),
            logs: None,
            shell: None,
            events: QueryState::default(),
            pods: QueryState::default(),
            revealed: HashSet::new(),
            log_container: String::new(),
        }
    }
}

pub struct Forward {
    pub id: u64,
    pub _guard: Guard,
    pub label: String,
    pub spec: ForwardSpec,
    pub state: ForwardState,
    pub connections: u32,
}

#[derive(Clone, Debug)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub button: String,
    pub danger: bool,
    pub action: Action,
}

#[derive(Clone, Debug, Default)]
pub struct ForwardForm {
    pub ns: String,
    pub target_is_service: bool,
    pub name: String,
    pub remote: String,
    pub local: String,
    pub suggestions: Vec<u16>,
    pub error: Option<String>,
}

pub enum Modal {
    Confirm(Confirm),
    Scale {
        kind: KindRef,
        ns: String,
        name: String,
        replicas: i32,
    },
    Forward(ForwardForm),
    Palette {
        input: String,
        selected: usize,
    },
    Help,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub born: Instant,
}

pub struct App {
    pub ctx: egui::Context,
    pub engine: Engine,
    rx: mpsc::Receiver<Event>,
    pub cfg: Config,
    cfg_path: Option<PathBuf>,
    pub kc: Loaded,
    pub conn: Conn,
    pub info: ClusterInfo,
    pub context: Option<String>,
    /// `None` = all namespaces.
    pub namespace: Option<String>,
    pub view: View,
    pub crds: Vec<KindRef>,
    pub tables: HashMap<String, Table>,
    pub metrics: Metrics,
    pub filter: String,
    pub sorts: HashMap<String, Sort>,
    pub selected: Option<Selection>,
    pub detail: Detail,
    pub modal: Option<Modal>,
    pub toasts: Vec<Toast>,
    pub forwards: Vec<Forward>,
    pub focus_filter: bool,
    pub ctx_filter: String,
    pub ns_filter: String,
    pub crd_filter: String,
    /// Row keys in display order, for keyboard navigation.
    pub visible_keys: Vec<String>,
    pub now: i64,
    pub demo: bool,
    fake: Option<crate::fake::FakeCluster>,
    pub show_memory: bool,
    last_save: Option<Instant>,
}

impl App {
    pub fn new(ctx: egui::Context, cfg: Config, cfg_path: Option<PathBuf>, kc: Loaded) -> Self {
        let (tx, rx) = mpsc::channel();
        let c2 = ctx.clone();
        let engine = Engine::new(Notifier::new(tx, move || c2.request_repaint()));
        crate::ui::theme::apply(&ctx, cfg.theme);
        App {
            ctx,
            engine,
            rx,
            cfg,
            cfg_path,
            kc,
            conn: Conn::Idle,
            info: ClusterInfo::default(),
            context: None,
            namespace: None,
            view: View::Overview,
            crds: Vec::new(),
            tables: HashMap::new(),
            metrics: Metrics::default(),
            filter: String::new(),
            sorts: HashMap::new(),
            selected: None,
            detail: Detail::default(),
            modal: None,
            toasts: Vec::new(),
            forwards: Vec::new(),
            focus_filter: false,
            ctx_filter: String::new(),
            ns_filter: String::new(),
            crd_filter: String::new(),
            visible_keys: Vec::new(),
            now: now_secs(),
            demo: false,
            fake: None,
            show_memory: true,
            last_save: None,
        }
    }

    /// Real app start: load config + kubeconfig and connect to the remembered context.
    pub fn start(ctx: egui::Context) -> Self {
        let path = config::config_path();
        let cfg = path.as_deref().map(config::load_from).unwrap_or_default();
        let kc = kubeconfig::load();
        let mut app = App::new(ctx, cfg, path, kc);
        let want = app
            .cfg
            .last_context
            .clone()
            .filter(|c| app.kc.contexts.iter().any(|x| &x.name == c))
            .or_else(|| app.kc.current.clone())
            .or_else(|| app.kc.contexts.first().map(|c| c.name.clone()));
        if let Some(c) = want {
            app.connect(&c);
        }
        app
    }

    /// Demo mode: the real engine and UI over the in-process fake API (no cluster, no kubeconfig).
    pub fn demo(ctx: egui::Context) -> Self {
        let mut app = App::new(ctx, Config::default(), None, Loaded::default());
        app.demo = true;
        app.connect_fake(&crate::demo::cluster());
        app
    }

    /// Point the app at a fake API server as context `demo`.
    pub fn connect_fake(&mut self, fake: &crate::fake::FakeCluster) {
        self.kc.contexts = vec![kubeconfig::ContextInfo {
            name: "demo".into(),
            cluster: "demo".into(),
            user: "demo".into(),
            namespace: None,
            server: DEMO_SERVER.into(),
        }];
        self.kc.current = Some("demo".into());
        self.fake = Some(fake.clone());
        self.connect("demo");
    }

    pub fn dark(&self) -> bool {
        self.cfg.theme == ThemeChoice::Dark
    }

    pub fn toggle_theme(&mut self) {
        self.cfg.theme = if self.dark() {
            ThemeChoice::Light
        } else {
            ThemeChoice::Dark
        };
        crate::ui::theme::apply(&self.ctx, self.cfg.theme);
        self.save_config();
    }

    pub fn save_config(&mut self) {
        if let Some(p) = &self.cfg_path {
            if let Err(e) = config::save_to(p, &self.cfg) {
                log::warn!("could not save settings: {e}");
            }
            self.last_save = Some(Instant::now());
        }
    }

    // ------------------------------------------------------------ connection

    pub fn connect(&mut self, context: &str) {
        self.tables.clear();
        self.metrics = Metrics::default();
        self.crds.clear();
        self.selected = None;
        self.detail = Detail::default();
        self.forwards.clear();
        self.info = ClusterInfo::default();
        self.context = Some(context.to_string());
        self.conn = Conn::Connecting(context.to_string());
        self.namespace = self
            .cfg
            .namespaces
            .get(context)
            .cloned()
            .filter(|n| !n.is_empty());
        self.view = self
            .cfg
            .kinds
            .get(context)
            .and_then(|id| self.kind_by_id(id))
            .map(View::Kind)
            .unwrap_or(View::Overview);
        self.cfg.last_context = Some(context.to_string());
        self.save_config();
        match self.fake.clone() {
            Some(f) => {
                let info = ClusterInfo {
                    context: context.to_string(),
                    server: DEMO_SERVER.into(),
                    version: "v1.34.1".into(),
                    platform: "linux/amd64".into(),
                    default_namespace: None,
                };
                let client = self.engine.in_runtime(|| f.client());
                self.engine.connect_with(client, info);
            }
            None => {
                self.engine
                    .connect(self.kc.config.clone(), context.to_string());
            }
        }
    }

    pub fn reconnect(&mut self) {
        if let Some(c) = self.context.clone() {
            self.connect(&c);
        }
    }

    fn kind_by_id(&self, id: &str) -> Option<KindRef> {
        builtin_by_id(id).or_else(|| self.crds.iter().find(|k| k.id() == id).cloned())
    }

    pub fn set_namespace(&mut self, ns: Option<String>) {
        if self.namespace == ns {
            return;
        }
        self.namespace = ns.clone();
        if let Some(c) = &self.context {
            self.cfg
                .namespaces
                .insert(c.clone(), ns.unwrap_or_default());
        }
        self.save_config();
        self.deselect();
    }

    pub fn set_view(&mut self, view: View) {
        if self.view == view {
            return;
        }
        if let (View::Kind(k), Some(c)) = (&view, &self.context) {
            self.cfg.kinds.insert(c.clone(), k.id());
            self.save_config();
        }
        self.view = view;
        self.deselect();
        self.filter.clear();
    }

    // ------------------------------------------------------------ tables

    pub fn watch_specs(&self) -> HashSet<WatchSpec> {
        let mut w = HashSet::new();
        if self.conn != Conn::Connected {
            return w;
        }
        let ns = self.namespace.clone();
        let spec = |plural: &str, ns: Option<String>| WatchSpec {
            kind: builtin(plural).expect("builtin"),
            namespace: ns,
        };
        w.insert(spec("namespaces", None));
        match &self.view {
            View::Overview => {
                w.insert(spec("nodes", None));
                w.insert(spec("pods", ns.clone()));
                w.insert(spec("events", ns));
            }
            View::Kind(k) => {
                w.insert(WatchSpec {
                    kind: k.clone(),
                    namespace: ns,
                });
            }
            View::Forwards => {}
        }
        w
    }

    pub fn sync_watches(&mut self) {
        let wanted = self.watch_specs();
        self.engine.set_watches(&wanted);
        let keys: HashSet<String> = wanted.iter().map(WatchSpec::key).collect();
        self.tables.retain(|k, _| keys.contains(k));
    }

    pub fn table(&self, kind: &KindRef) -> Option<&Table> {
        self.tables.get(&watch_key(kind, self.namespace.as_deref()))
    }

    /// Namespaces known from the namespace table, sorted.
    pub fn namespace_names(&self) -> Vec<String> {
        let kind = builtin("namespaces").expect("builtin");
        let mut v: Vec<String> = self
            .tables
            .get(&watch_key(&kind, None))
            .map(|t| t.rows.values().map(|r| r.name.clone()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    pub fn sort_for(&self, kind: &KindRef) -> Sort {
        self.sorts.get(&kind.id()).copied().unwrap_or_else(|| {
            // Events: newest first; everything else by name.
            if !kind.custom && kind.plural == "events" {
                Sort {
                    col: columns::columns(kind).len() - 1,
                    desc: false,
                }
            } else {
                let cols = columns::columns(kind);
                let name_col = cols
                    .iter()
                    .position(|c| c.kind == columns::ColKind::Name)
                    .unwrap_or(0);
                Sort {
                    col: name_col,
                    desc: false,
                }
            }
        })
    }

    /// Rows of `kind` as the table shows them (filter + sort applied).
    pub fn visible_rows(&self, kind: &KindRef) -> Vec<&Row> {
        match self.table(kind) {
            Some(t) => {
                let cols = columns::columns(kind);
                table_view(
                    kind,
                    t,
                    &cols,
                    &self.metrics,
                    self.namespace.as_deref(),
                    &self.filter,
                    self.sort_for(kind),
                )
            }
            None => Vec::new(),
        }
    }

    pub fn selected_row(&self) -> Option<&Row> {
        let sel = self.selected.as_ref()?;
        self.table(&sel.kind)?.rows.get(&sel.key)
    }

    // ------------------------------------------------------------ selection

    pub fn select(&mut self, kind: &KindRef, key: &str) {
        let same = self
            .selected
            .as_ref()
            .is_some_and(|s| &s.kind == kind && s.key == key);
        if same {
            return;
        }
        self.detail = Detail::default();
        self.selected = Some(Selection {
            kind: kind.clone(),
            key: key.to_string(),
        });
    }

    pub fn deselect(&mut self) {
        self.selected = None;
        self.detail = Detail::default();
    }

    /// Jump to an object (owner link, overview entry).
    pub fn open_object(&mut self, kind: &KindRef, ns: &str, name: &str) {
        let key = crate::store::row_key(if kind.namespaced { ns } else { "" }, name);
        if kind.namespaced && self.namespace.as_deref().is_some_and(|n| n != ns) {
            self.set_namespace(Some(ns.to_string()));
        }
        self.view = View::Kind(kind.clone());
        self.filter.clear();
        self.detail = Detail::default();
        self.selected = Some(Selection {
            kind: kind.clone(),
            key,
        });
    }

    /// Resolve an `ownerReference` to a known kind.
    pub fn kind_for_owner(&self, api_version: &str, kind: &str) -> Option<KindRef> {
        let group = api_version.split_once('/').map(|(g, _)| g).unwrap_or("");
        kinds::builtin_kinds()
            .into_iter()
            .chain(self.crds.iter().cloned())
            .find(|k| k.kind == kind && k.group == group)
    }

    pub fn move_selection(&mut self, delta: i32) {
        let View::Kind(kind) = self.view.clone() else {
            return;
        };
        if self.visible_keys.is_empty() {
            return;
        }
        let cur = self
            .selected
            .as_ref()
            .and_then(|s| self.visible_keys.iter().position(|k| *k == s.key));
        let next = match cur {
            Some(i) => (i as i32 + delta).clamp(0, self.visible_keys.len() as i32 - 1) as usize,
            None => 0,
        };
        let key = self.visible_keys[next].clone();
        self.select(&kind, &key);
    }

    // ------------------------------------------------------------ actions

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push(Toast {
            text: text.into(),
            error,
            born: Instant::now(),
        });
    }

    pub fn run(&mut self, action: Action) {
        if let Action::Apply { .. } = &action {
            self.detail.yaml.applying = Some(action.label());
            self.detail.yaml.error = None;
        }
        if self.demo
            && !matches!(
                action,
                Action::Scale { .. }
                    | Action::Restart { .. }
                    | Action::Delete { .. }
                    | Action::Cordon { .. }
                    | Action::TriggerCronJob { .. }
                    | Action::Apply { .. }
            )
        {
            return;
        }
        self.engine.run_action(action);
    }

    pub fn ask_delete(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(row) = self.selected_row() else {
            return;
        };
        let (ns, name) = (row.ns.clone(), row.name.clone());
        self.modal = Some(Modal::Confirm(Confirm {
            title: format!("Delete {} {name}?", sel.kind.kind.to_lowercase()),
            body: format!(
                "This asks the cluster to delete {} `{name}`{}. Controllers may recreate it.",
                sel.kind.kind.to_lowercase(),
                if ns.is_empty() {
                    String::new()
                } else {
                    format!(" in namespace `{ns}`")
                }
            ),
            button: "Delete".into(),
            danger: true,
            action: Action::Delete {
                kind: sel.kind,
                ns,
                name,
            },
        }));
    }

    pub fn ask_restart(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(row) = self.selected_row() else {
            return;
        };
        let (ns, name) = (row.ns.clone(), row.name.clone());
        self.modal = Some(Modal::Confirm(Confirm {
            title: format!("Restart {name}?"),
            body: "Starts a rolling restart: pods are replaced one after another (like `kubectl rollout restart`).".into(),
            button: "Restart".into(),
            danger: false,
            action: Action::Restart { kind: sel.kind, ns, name },
        }));
    }

    pub fn ask_scale(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(row) = self.selected_row() else {
            return;
        };
        let replicas = columns::n(&row.obj, "spec.replicas") as i32;
        self.modal = Some(Modal::Scale {
            kind: sel.kind,
            ns: row.ns.clone(),
            name: row.name.clone(),
            replicas,
        });
    }

    pub fn ask_cordon(&mut self, unschedulable: bool) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let name = row.name.clone();
        self.modal = Some(Modal::Confirm(Confirm {
            title: format!(
                "{} {name}?",
                if unschedulable { "Cordon" } else { "Uncordon" }
            ),
            body: if unschedulable {
                "New pods will not be scheduled on this node. Running pods are not touched.".into()
            } else {
                "The node accepts new pods again.".into()
            },
            button: if unschedulable {
                "Cordon".into()
            } else {
                "Uncordon".into()
            },
            danger: false,
            action: Action::Cordon {
                name,
                unschedulable,
            },
        }));
    }

    pub fn ask_trigger(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let (ns, name) = (row.ns.clone(), row.name.clone());
        self.modal = Some(Modal::Confirm(Confirm {
            title: format!("Run {name} now?"),
            body: "Creates a one-off Job from this CronJob's template (like `kubectl create job --from=cronjob/...`).".into(),
            button: "Create job".into(),
            danger: false,
            action: Action::TriggerCronJob { ns, name },
        }));
    }

    // ------------------------------------------------------------ YAML edit

    pub fn begin_edit(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let base = yamlutil::editable(&row.obj);
        self.detail.yaml = YamlState {
            editing: true,
            buffer: yamlutil::to_yaml(&base),
            base: Some(base),
            reveal_secret: self.detail.yaml.reveal_secret,
            ..Default::default()
        };
    }

    pub fn cancel_edit(&mut self) {
        let reveal = self.detail.yaml.reveal_secret;
        self.detail.yaml = YamlState {
            reveal_secret: reveal,
            ..Default::default()
        };
    }

    /// Check the buffer and show the diff against the object as it was opened.
    pub fn review_edit(&mut self) {
        let y = &mut self.detail.yaml;
        let Some(base) = y.base.clone() else { return };
        match yamlutil::from_yaml(&y.buffer)
            .and_then(|v| yamlutil::check_identity(&base, &v).map(|_| v))
        {
            Ok(v) => {
                y.diff = yamlutil::diff_lines(&yamlutil::to_yaml(&base), &yamlutil::to_yaml(&v));
                y.error = None;
                y.review = true;
            }
            Err(e) => {
                y.error = Some(e);
                y.review = false;
            }
        }
    }

    pub fn apply_edit(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let y = &self.detail.yaml;
        let Some(base) = y.base.clone() else { return };
        let (ns, name) = (
            crate::columns::obj_ns(&base).to_string(),
            crate::columns::obj_name(&base).to_string(),
        );
        let body = match yamlutil::from_yaml(&y.buffer)
            .and_then(|v| yamlutil::check_identity(&base, &v).map(|_| v))
        {
            Ok(v) => yamlutil::apply_body(&v),
            Err(e) => {
                self.detail.yaml.error = Some(e);
                return;
            }
        };
        self.run(Action::Apply {
            kind: sel.kind,
            ns,
            name,
            body,
        });
    }

    // ------------------------------------------------------------ logs / shell / forwards

    pub fn pod_containers(&self) -> Vec<String> {
        self.selected_row()
            .map(|r| {
                summary::containers(&r.obj)
                    .into_iter()
                    .map(|c| c.name)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn open_logs(&mut self, container: Option<String>, previous: bool, timestamps: bool) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let (ns, pod) = (row.ns.clone(), row.name.clone());
        let containers = self.pod_containers();
        let container = container
            .filter(|c| !c.is_empty())
            .or_else(|| {
                (!self.detail.log_container.is_empty()).then(|| self.detail.log_container.clone())
            })
            .or_else(|| containers.first().cloned())
            .unwrap_or_default();
        self.detail.log_container = container.clone();
        let spec = LogSpec {
            ns,
            pod,
            container,
            follow: !previous,
            previous,
            timestamps,
            tail: 1000,
        };
        let (follow, search, only) = self
            .detail
            .logs
            .as_ref()
            .map(|l| (l.follow, l.search.clone(), l.only_matches))
            .unwrap_or((true, String::new(), false));
        if let Some((id, guard)) = self.engine.start_logs(spec.clone()) {
            self.detail.logs = Some(LogView {
                id,
                _guard: guard,
                spec,
                buffer: LogBuffer::new(),
                ended: None,
                follow,
                search,
                only_matches: only,
                containers,
            });
        }
    }

    pub fn open_shell(&mut self, container: Option<String>, rows: u16, cols: u16) {
        let Some(row) = self.selected_row() else {
            return;
        };
        let (ns, pod) = (row.ns.clone(), row.name.clone());
        let containers = self.pod_containers();
        let container = container
            .or_else(|| containers.iter().find(|c| !c.is_empty()).cloned())
            .unwrap_or_default();
        if let Some(handle) = self
            .engine
            .start_exec(ns, pod, container.clone(), rows, cols)
        {
            self.detail.shell = Some(ShellView {
                handle,
                term: Terminal::new(rows, cols),
                container,
                ended: None,
                size_sent: (rows, cols),
            });
        }
    }

    pub fn shell_input(&mut self, bytes: Vec<u8>) {
        if let Some(sh) = &self.detail.shell
            && sh.ended.is_none()
        {
            let _ = sh.handle.input.send(ExecInput::Data(bytes));
        }
    }

    pub fn shell_resize(&mut self, rows: u16, cols: u16) {
        if let Some(sh) = &mut self.detail.shell {
            sh.term.resize(rows, cols);
            if sh.size_sent != (rows, cols) {
                sh.size_sent = (rows, cols);
                let _ = sh.handle.input.send(ExecInput::Resize { rows, cols });
            }
        }
    }

    pub fn start_forward(&mut self, spec: ForwardSpec) {
        let label = match &spec.target {
            ForwardTarget::Pod { name } => format!("pod/{name}"),
            ForwardTarget::Service { name } => format!("svc/{name}"),
        };
        if let Some((id, guard)) = self.engine.start_forward(spec.clone()) {
            self.forwards.push(Forward {
                id,
                _guard: guard,
                label: format!("{}/{}", spec.ns, label),
                spec,
                state: ForwardState::Starting,
                connections: 0,
            });
        }
    }

    pub fn stop_forward(&mut self, id: u64) {
        self.forwards.retain(|f| f.id != id);
    }

    pub fn ask_forward(&mut self) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(row) = self.selected_row() else {
            return;
        };
        let mut form = ForwardForm {
            ns: row.ns.clone(),
            name: row.name.clone(),
            ..Default::default()
        };
        match sel.kind.plural.as_str() {
            "pods" => {
                form.suggestions = summary::pod_ports(&row.obj)
                    .into_iter()
                    .map(|(_, p, _)| p)
                    .collect();
            }
            "services" => {
                form.target_is_service = true;
                form.suggestions = columns::arr(&row.obj, "spec.ports")
                    .iter()
                    .filter_map(|p| p.get("port").and_then(Value::as_u64))
                    .map(|p| p as u16)
                    .collect();
            }
            _ => return,
        }
        if let Some(p) = form.suggestions.first() {
            form.remote = p.to_string();
            form.local = p.to_string();
        }
        self.modal = Some(Modal::Forward(form));
    }

    // ------------------------------------------------------------ queries

    pub fn ask_query(&mut self, purpose: Purpose) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(row) = self.selected_row() else {
            return;
        };
        let obj = row.obj.clone();
        let token = self.engine.next_id();
        let q = match purpose {
            Purpose::ObjectEvents => &mut self.detail.events,
            Purpose::RelatedPods => &mut self.detail.pods,
        };
        q.token = token;
        q.loading = true;
        q.asked = Some(Instant::now());
        self.engine.query(token, purpose, sel.kind, obj);
    }

    /// Re-run detail queries when stale (called once per frame while the panel is open).
    pub fn refresh_queries(&mut self) {
        if self.selected.is_none() || self.selected_row().is_none() {
            return;
        }
        let stale = |q: &QueryState, every: u64| {
            q.asked
                .is_none_or(|t| t.elapsed() > Duration::from_secs(every))
                && !q.loading
        };
        let needs_events = matches!(self.detail.tab, DetailTab::Summary | DetailTab::Events);
        if needs_events && stale(&self.detail.events, 8) {
            self.ask_query(Purpose::ObjectEvents);
        }
        if self.detail.tab == DetailTab::Summary && stale(&self.detail.pods, 10) {
            self.ask_query(Purpose::RelatedPods);
        }
    }

    // ------------------------------------------------------------ events

    pub fn pump(&mut self) {
        self.now = now_secs();
        while let Ok(ev) = self.rx.try_recv() {
            self.handle(ev);
        }
        self.toasts
            .retain(|t| t.born.elapsed() < Duration::from_secs(if t.error { 12 } else { 5 }));
        self.sync_watches();
    }

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Connected {
                session,
                client,
                info,
            } => {
                if session != self.engine.session {
                    return;
                }
                self.engine.attach(client);
                self.info = info;
                self.conn = Conn::Connected;
            }
            Event::ConnectFailed { session, error } => {
                if session == self.engine.session {
                    self.conn = Conn::Failed(error);
                }
            }
            Event::Table { session, key, msgs } => {
                if session != self.engine.session {
                    return;
                }
                let t = self.tables.entry(key).or_default();
                for m in msgs {
                    t.apply(m);
                }
            }
            Event::Metrics { session, metrics } => {
                if session == self.engine.session {
                    self.metrics = metrics;
                }
            }
            Event::Crds { session, kinds } => {
                if session == self.engine.session {
                    self.crds = kinds;
                }
            }
            Event::Log { id, lines } => {
                if let Some(l) = self.detail.logs.as_mut().filter(|l| l.id == id) {
                    for line in lines {
                        l.buffer.push(line);
                    }
                }
            }
            Event::LogEnded { id, error } => {
                if let Some(l) = self.detail.logs.as_mut().filter(|l| l.id == id) {
                    l.ended = Some(error);
                }
            }
            Event::ExecData { id, data } => {
                if let Some(s) = self.detail.shell.as_mut().filter(|s| s.handle.id == id) {
                    s.term.feed(&data);
                }
            }
            Event::ExecEnded { id, error } => {
                if let Some(s) = self.detail.shell.as_mut().filter(|s| s.handle.id == id) {
                    s.ended = Some(error);
                }
            }
            Event::Forward {
                id,
                state,
                connections,
            } => {
                if let Some(f) = self.forwards.iter_mut().find(|f| f.id == id) {
                    // A failed connection must not hide a listening forward.
                    if let (ForwardState::Error(_), ForwardState::Listening { .. }) =
                        (&state, &f.state)
                    {
                        self.toasts.push(Toast {
                            text: match &state {
                                ForwardState::Error(e) => e.clone(),
                                _ => String::new(),
                            },
                            error: true,
                            born: Instant::now(),
                        });
                    } else {
                        f.state = state;
                    }
                    f.connections = connections;
                }
            }
            Event::Action { label, result } => {
                let applying = self.detail.yaml.applying.as_deref() == Some(label.as_str());
                match result {
                    Ok(msg) => {
                        self.toast(msg, false);
                        if applying {
                            self.cancel_edit();
                        }
                    }
                    Err(e) => {
                        if applying {
                            self.detail.yaml.applying = None;
                            self.detail.yaml.error = Some(e.clone());
                        }
                        self.toast(
                            format!("{label} failed: {}", crate::errors::headline(&e)),
                            true,
                        );
                    }
                }
            }
            Event::Query {
                token,
                purpose,
                result,
            } => {
                let q = match purpose {
                    Purpose::ObjectEvents => &mut self.detail.events,
                    Purpose::RelatedPods => &mut self.detail.pods,
                };
                if q.token != token {
                    return;
                }
                q.loading = false;
                match result {
                    Ok(items) => {
                        q.items = items;
                        q.error = None;
                    }
                    Err(e) => q.error = Some(e),
                }
            }
        }
    }

    /// Pods of the overview that need attention.
    pub fn problem_pods(&self) -> Vec<&Row> {
        let kind = builtin("pods").expect("builtin");
        let mut v: Vec<&Row> = self
            .table(&kind)
            .map(|t| {
                t.rows
                    .values()
                    .filter(|r| columns::pod_is_problem(&r.obj))
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| a.key.cmp(&b.key));
        v
    }

    pub fn tone_count(&self, kind: &KindRef, col: usize) -> HashMap<String, (usize, Tone)> {
        let mut m: HashMap<String, (usize, Tone)> = HashMap::new();
        if let Some(t) = self.table(kind) {
            for r in t.rows.values() {
                if let Some(c) = r.cells.get(col) {
                    let e = m.entry(c.text.clone()).or_insert((0, c.tone));
                    e.0 += 1;
                }
            }
        }
        m
    }

    pub fn ensure_connected(&self) -> anyhow::Result<()> {
        match self.conn {
            Conn::Connected => Ok(()),
            _ => Err(anyhow!("not connected")),
        }
    }
}

fn builtin_by_id(id: &str) -> Option<KindRef> {
    kinds::builtin_kinds().into_iter().find(|k| k.id() == id)
}

pub struct EframeApp(pub App);

impl eframe::App for EframeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.frame(ui);
    }
}

impl App {
    /// One full frame (used by eframe and by the headless tests).
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        self.pump();
        crate::ui::root(self, ui);
        if self.conn == Conn::Connected || matches!(self.conn, Conn::Connecting(_)) {
            // Ages tick once a second; everything else repaints on events.
            ui.ctx().request_repaint_after(Duration::from_millis(1000));
        }
    }
}

pub fn run(demo: bool) -> anyhow::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("rudder")
        .with_app_id("rudder")
        .with_icon(std::sync::Arc::new(crate::icon::egui_icon()))
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([760.0, 480.0]);
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "rudder",
        options,
        Box::new(move |cc| {
            let app = if demo {
                App::demo(cc.egui_ctx.clone())
            } else {
                App::start(cc.egui_ctx.clone())
            };
            Ok(Box::new(EframeApp(app)))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}
