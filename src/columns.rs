//! Table columns and per-kind cell extraction from raw JSON objects.
//!
//! Everything here is a pure function of the object (and `now`), so it is unit-tested without a
//! cluster. Pod status follows `kubectl get pods` (printPod) rule by rule.

use serde_json::Value;

use crate::kinds::KindRef;
use crate::quantity::{fmt_bytes, fmt_cpu, parse_bytes};
use crate::timefmt::{human_duration, parse_rfc3339};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Normal,
    Ok,
    Warn,
    Bad,
    Muted,
    Info,
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
    /// Sort / age key. For age cells it is the creation time (epoch seconds).
    pub num: Option<f64>,
    /// The text is an age and is recomputed on every frame from `num`.
    pub age: bool,
}

impl Cell {
    pub fn text(t: impl Into<String>) -> Self {
        Cell {
            text: t.into(),
            ..Default::default()
        }
    }
    pub fn toned(t: impl Into<String>, tone: Tone) -> Self {
        Cell {
            text: t.into(),
            tone,
            ..Default::default()
        }
    }
    pub fn number(t: impl Into<String>, n: f64) -> Self {
        Cell {
            text: t.into(),
            num: Some(n),
            ..Default::default()
        }
    }
    pub fn age_at(created: Option<i64>, now: i64) -> Self {
        match created {
            Some(c) => Cell {
                text: human_duration(now - c),
                // Older = larger age, so sort by negative creation time.
                num: Some(-(c as f64)),
                age: true,
                tone: Tone::Muted,
            },
            None => Cell::text("-"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColKind {
    Text,
    Name,
    Namespace,
    Age,
    Cpu,
    Mem,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub title: String,
    pub kind: ColKind,
    pub width: f32,
}

fn col(title: &str, kind: ColKind, width: f32) -> Column {
    Column {
        title: title.into(),
        kind,
        width,
    }
}
fn txt(title: &str, w: f32) -> Column {
    col(title, ColKind::Text, w)
}
fn name() -> Column {
    col("Name", ColKind::Name, 280.0)
}
fn ns() -> Column {
    col("Namespace", ColKind::Namespace, 150.0)
}
fn age() -> Column {
    col("Age", ColKind::Age, 64.0)
}

// ------------------------------------------------------------------ JSON helpers

pub fn at<'a>(v: &'a Value, path: &str) -> &'a Value {
    let mut cur = v;
    for part in path.split('.') {
        cur = match cur {
            Value::Object(m) => m.get(part).unwrap_or(&Value::Null),
            Value::Array(a) => part
                .parse::<usize>()
                .ok()
                .and_then(|i| a.get(i))
                .unwrap_or(&Value::Null),
            _ => &Value::Null,
        };
    }
    cur
}

pub fn s<'a>(v: &'a Value, path: &str) -> &'a str {
    at(v, path).as_str().unwrap_or("")
}

pub fn n(v: &Value, path: &str) -> i64 {
    at(v, path).as_i64().unwrap_or(0)
}

pub fn arr<'a>(v: &'a Value, path: &str) -> &'a [Value] {
    at(v, path).as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub fn obj_name(v: &Value) -> &str {
    s(v, "metadata.name")
}
pub fn obj_ns(v: &Value) -> &str {
    s(v, "metadata.namespace")
}
pub fn created(v: &Value) -> Option<i64> {
    parse_rfc3339(s(v, "metadata.creationTimestamp"))
}

fn map_len(v: &Value, path: &str) -> usize {
    at(v, path).as_object().map(|m| m.len()).unwrap_or(0)
}

// ------------------------------------------------------------------ status tones

/// Color class of a status word as shown in the UI.
pub fn tone_for_status(status: &str) -> Tone {
    if let Some(rest) = status.strip_prefix("Init:") {
        // `Init:0/2` is progress; anything else carries the reason.
        let progress = rest
            .split_once('/')
            .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok());
        return if progress {
            Tone::Warn
        } else {
            match tone_for_status(rest) {
                Tone::Normal | Tone::Muted | Tone::Ok => Tone::Bad,
                t => t,
            }
        };
    }
    if status.starts_with("ExitCode:") || status.starts_with("Signal:") {
        return Tone::Bad;
    }
    match status {
        "Running" | "Completed" | "Succeeded" | "Active" | "Bound" | "Ready" | "Available"
        | "Complete" | "True" | "Normal" => Tone::Ok,
        "Pending"
        | "ContainerCreating"
        | "PodInitializing"
        | "Terminating"
        | "Released"
        | "Progressing"
        | "Suspended"
        | "Warning"
        | "Waiting"
        | "Ready,SchedulingDisabled" => Tone::Warn,
        "CrashLoopBackOff"
        | "Error"
        | "ErrImagePull"
        | "ImagePullBackOff"
        | "InvalidImageName"
        | "CreateContainerConfigError"
        | "CreateContainerError"
        | "RunContainerError"
        | "OOMKilled"
        | "Evicted"
        | "Failed"
        | "ContainerCannotRun"
        | "DeadlineExceeded"
        | "NotReady"
        | "Lost"
        | "ErrImageNeverPull"
        | "ImageInspectError"
        | "CreateContainerConfigError:"
        | "Degraded"
        | "False"
        | "NodeLost" => Tone::Bad,
        "Unknown" | "-" | "" => Tone::Muted,
        s if s.starts_with("NotReady") => Tone::Bad,
        s if s.starts_with("Ready") => Tone::Ok,
        _ => Tone::Normal,
    }
}

// ------------------------------------------------------------------ pods

#[derive(Clone, Debug, PartialEq)]
pub struct PodStatus {
    pub text: String,
    pub tone: Tone,
    pub ready: u32,
    pub total: u32,
    pub restarts: u32,
}

/// `kubectl get pods` STATUS / READY / RESTARTS.
pub fn pod_status(pod: &Value) -> PodStatus {
    let mut reason = s(pod, "status.phase").to_string();
    if !s(pod, "status.reason").is_empty() {
        reason = s(pod, "status.reason").to_string();
    }
    let total = arr(pod, "spec.containers").len() as u32;
    let init_total = arr(pod, "spec.initContainers").len();
    let mut restarts: u32 = 0;
    let mut ready: u32 = 0;
    let mut initializing = false;

    let init_statuses = arr(pod, "status.initContainerStatuses");
    for (i, cs) in init_statuses.iter().enumerate() {
        restarts += n(cs, "restartCount") as u32;
        let term = at(cs, "state.terminated");
        let wait = at(cs, "state.waiting");
        if term.is_object() && n(term, "exitCode") == 0 {
            continue;
        }
        if term.is_object() {
            reason = if !s(term, "reason").is_empty() {
                format!("Init:{}", s(term, "reason"))
            } else if n(term, "signal") != 0 {
                format!("Init:Signal:{}", n(term, "signal"))
            } else {
                format!("Init:ExitCode:{}", n(term, "exitCode"))
            };
        } else if wait.is_object()
            && !s(wait, "reason").is_empty()
            && s(wait, "reason") != "PodInitializing"
        {
            reason = format!("Init:{}", s(wait, "reason"));
        } else {
            reason = format!("Init:{}/{}", i, init_total);
        }
        initializing = true;
        break;
    }

    if !initializing {
        restarts = 0;
        let mut has_running = false;
        for cs in arr(pod, "status.containerStatuses").iter().rev() {
            restarts += n(cs, "restartCount") as u32;
            let wait = at(cs, "state.waiting");
            let term = at(cs, "state.terminated");
            if wait.is_object() && !s(wait, "reason").is_empty() {
                reason = s(wait, "reason").to_string();
            } else if term.is_object() && !s(term, "reason").is_empty() {
                reason = s(term, "reason").to_string();
            } else if term.is_object() {
                reason = if n(term, "signal") != 0 {
                    format!("Signal:{}", n(term, "signal"))
                } else {
                    format!("ExitCode:{}", n(term, "exitCode"))
                };
            } else if at(cs, "ready").as_bool() == Some(true) && at(cs, "state.running").is_object()
            {
                ready += 1;
                has_running = true;
            }
        }
        if reason == "Completed" && has_running {
            let pod_ready = arr(pod, "status.conditions")
                .iter()
                .any(|c| s(c, "type") == "Ready" && s(c, "status") == "True");
            reason = if pod_ready { "Running" } else { "NotReady" }.into();
        }
    } else {
        // Init containers pending: still count ready app containers (usually zero).
        for cs in arr(pod, "status.containerStatuses") {
            if at(cs, "ready").as_bool() == Some(true) {
                ready += 1;
            }
        }
    }

    if at(pod, "metadata.deletionTimestamp").is_string() {
        reason = if s(pod, "status.reason") == "NodeLost" {
            "Unknown".into()
        } else {
            "Terminating".into()
        };
    }

    let mut tone = tone_for_status(&reason);
    if tone == Tone::Ok && reason == "Running" && ready < total {
        tone = Tone::Warn;
    }
    PodStatus {
        text: reason,
        tone,
        ready,
        total,
        restarts,
    }
}

// ------------------------------------------------------------------ columns

pub fn columns(kind: &KindRef) -> Vec<Column> {
    if kind.custom {
        let mut c = vec![name()];
        if kind.namespaced {
            c.push(ns());
        }
        for p in &kind.printer {
            c.push(txt(&p.name, 130.0));
        }
        c.push(age());
        return c;
    }
    match kind.plural.as_str() {
        "pods" => vec![
            name(),
            ns(),
            txt("Ready", 56.0),
            txt("Status", 150.0),
            txt("Restarts", 70.0),
            col("CPU", ColKind::Cpu, 64.0),
            col("Memory", ColKind::Mem, 72.0),
            txt("IP", 110.0),
            txt("Node", 170.0),
            age(),
        ],
        "deployments" => vec![
            name(),
            ns(),
            txt("Ready", 64.0),
            txt("Up-to-date", 80.0),
            txt("Available", 74.0),
            age(),
        ],
        "statefulsets" => vec![name(), ns(), txt("Ready", 64.0), age()],
        "daemonsets" => vec![
            name(),
            ns(),
            txt("Desired", 64.0),
            txt("Current", 64.0),
            txt("Ready", 56.0),
            txt("Up-to-date", 80.0),
            txt("Available", 74.0),
            age(),
        ],
        "replicasets" => vec![
            name(),
            ns(),
            txt("Desired", 64.0),
            txt("Current", 64.0),
            txt("Ready", 56.0),
            age(),
        ],
        "jobs" => vec![
            name(),
            ns(),
            txt("Status", 90.0),
            txt("Completions", 90.0),
            txt("Duration", 80.0),
            age(),
        ],
        "cronjobs" => vec![
            name(),
            ns(),
            txt("Schedule", 120.0),
            txt("Suspend", 64.0),
            txt("Active", 56.0),
            txt("Last schedule", 100.0),
            age(),
        ],
        "services" => vec![
            name(),
            ns(),
            txt("Type", 100.0),
            txt("Cluster-IP", 110.0),
            txt("External-IP", 130.0),
            txt("Ports", 200.0),
            age(),
        ],
        "ingresses" => vec![
            name(),
            ns(),
            txt("Class", 90.0),
            txt("Hosts", 260.0),
            txt("Address", 130.0),
            txt("Ports", 70.0),
            age(),
        ],
        "configmaps" => vec![name(), ns(), txt("Keys", 56.0), age()],
        "secrets" => vec![name(), ns(), txt("Type", 260.0), txt("Keys", 56.0), age()],
        "persistentvolumeclaims" => vec![
            name(),
            ns(),
            txt("Status", 80.0),
            txt("Volume", 200.0),
            txt("Capacity", 74.0),
            txt("Access", 70.0),
            txt("StorageClass", 120.0),
            age(),
        ],
        "persistentvolumes" => vec![
            name(),
            txt("Capacity", 74.0),
            txt("Access", 70.0),
            txt("Reclaim", 70.0),
            txt("Status", 80.0),
            txt("Claim", 220.0),
            txt("StorageClass", 120.0),
            age(),
        ],
        "nodes" => vec![
            name(),
            txt("Status", 150.0),
            txt("Roles", 120.0),
            txt("Version", 100.0),
            txt("Internal IP", 110.0),
            col("CPU", ColKind::Cpu, 64.0),
            col("Memory", ColKind::Mem, 72.0),
            age(),
        ],
        "namespaces" => vec![name(), txt("Status", 90.0), age()],
        "events" => vec![
            ns(),
            txt("Type", 70.0),
            txt("Reason", 150.0),
            txt("Object", 260.0),
            txt("Message", 520.0),
            txt("Count", 56.0),
            col("Last seen", ColKind::Age, 76.0),
        ],
        _ => vec![name(), ns(), age()],
    }
}

fn ready_ratio(ready: i64, want: i64) -> Cell {
    let tone = if want == 0 || ready == want {
        Tone::Ok
    } else if ready == 0 {
        Tone::Bad
    } else {
        Tone::Warn
    };
    Cell {
        text: format!("{ready}/{want}"),
        tone,
        num: Some(ready as f64),
        age: false,
    }
}

fn count(n: i64) -> Cell {
    Cell::number(n.to_string(), n as f64)
}

fn abbreviate_access(modes: &[Value]) -> String {
    modes
        .iter()
        .filter_map(Value::as_str)
        .map(|m| match m {
            "ReadWriteOnce" => "RWO",
            "ReadOnlyMany" => "ROX",
            "ReadWriteMany" => "RWX",
            "ReadWriteOncePod" => "RWOP",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn lb_addresses(v: &Value, path: &str) -> Vec<String> {
    arr(v, path)
        .iter()
        .map(|i| {
            if s(i, "ip").is_empty() {
                s(i, "hostname").to_string()
            } else {
                s(i, "ip").to_string()
            }
        })
        .filter(|x| !x.is_empty())
        .collect()
}

fn service_ports(v: &Value) -> String {
    let ports: Vec<String> = arr(v, "spec.ports")
        .iter()
        .map(|p| {
            let proto = if s(p, "protocol").is_empty() {
                "TCP"
            } else {
                s(p, "protocol")
            };
            let port = n(p, "port");
            match n(p, "nodePort") {
                0 => format!("{port}/{proto}"),
                np => format!("{port}:{np}/{proto}"),
            }
        })
        .collect();
    if ports.is_empty() {
        "<none>".into()
    } else {
        ports.join(",")
    }
}

fn job_status(v: &Value) -> (&'static str, Tone) {
    let cond = |t: &str| {
        arr(v, "status.conditions")
            .iter()
            .any(|c| s(c, "type") == t && s(c, "status") == "True")
    };
    if cond("Complete") {
        ("Complete", Tone::Ok)
    } else if cond("Failed") {
        ("Failed", Tone::Bad)
    } else if at(v, "spec.suspend").as_bool() == Some(true) {
        ("Suspended", Tone::Warn)
    } else {
        ("Running", Tone::Info)
    }
}

fn node_status(v: &Value) -> (String, Tone) {
    let ready = arr(v, "status.conditions")
        .iter()
        .find(|c| s(c, "type") == "Ready")
        .map(|c| s(c, "status"))
        .unwrap_or("Unknown");
    let mut text = match ready {
        "True" => "Ready".to_string(),
        "False" => "NotReady".to_string(),
        _ => "Unknown".to_string(),
    };
    let mut tone = tone_for_status(&text);
    if at(v, "spec.unschedulable").as_bool() == Some(true) {
        text.push_str(",SchedulingDisabled");
        if tone == Tone::Ok {
            tone = Tone::Warn;
        }
    }
    (text, tone)
}

pub fn node_roles(v: &Value) -> String {
    let mut roles: Vec<String> = at(v, "metadata.labels")
        .as_object()
        .map(|m| {
            m.keys()
                .filter_map(|k| k.strip_prefix("node-role.kubernetes.io/"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if roles.is_empty()
        && let Some(r) = at(v, "metadata.labels")
            .get("kubernetes.io/role")
            .and_then(Value::as_str)
    {
        roles.push(r.to_string());
    }
    roles.sort();
    if roles.is_empty() {
        "<none>".into()
    } else {
        roles.join(",")
    }
}

fn event_last_seen(v: &Value) -> Option<i64> {
    for p in [
        "lastTimestamp",
        "series.lastObservedTime",
        "eventTime",
        "metadata.creationTimestamp",
    ] {
        if let Some(t) = parse_rfc3339(s(v, p)) {
            return Some(t);
        }
    }
    None
}

enum PathOp {
    Key(String),
    Index(usize),
    Wildcard,
    /// `[?(@.a.b=="v")]`: keep array items whose `a.b` renders as `v` (no value = exists).
    Filter(Vec<String>, Option<String>),
}

fn parse_filter(expr: &str) -> Option<PathOp> {
    let inner = expr.trim().strip_prefix("?(")?.strip_suffix(')')?.trim();
    let inner = inner.strip_prefix('@')?;
    let (lhs, rhs) = match inner.split_once("==") {
        Some((l, r)) => (
            l.trim(),
            Some(r.trim().trim_matches(['"', '\'']).to_string()),
        ),
        None => (inner.trim(), None),
    };
    let path = lhs
        .trim_start_matches('.')
        .split('.')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    Some(PathOp::Filter(path, rhs))
}

fn parse_path(path: &str) -> Vec<PathOp> {
    let chars: Vec<char> = path.trim().trim_start_matches('$').chars().collect();
    let mut ops = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '.' => i += 1,
            '[' => {
                // Find the closing bracket, skipping quoted text and nested parentheses.
                let mut j = i + 1;
                let (mut quote, mut depth) = (None, 0);
                while j < chars.len() {
                    let c = chars[j];
                    match quote {
                        Some(q) if c == q => quote = None,
                        Some(_) => {}
                        None if c == '"' || c == '\'' => quote = Some(c),
                        None if c == '(' => depth += 1,
                        None if c == ')' => depth -= 1,
                        None if c == ']' && depth <= 0 => break,
                        None => {}
                    }
                    j += 1;
                }
                let inner: String = chars[i + 1..j.min(chars.len())].iter().collect();
                let inner = inner.trim();
                if inner == "*" {
                    ops.push(PathOp::Wildcard);
                } else if let Ok(n) = inner.parse::<usize>() {
                    ops.push(PathOp::Index(n));
                } else if let Some(f) = parse_filter(inner) {
                    ops.push(f);
                } else {
                    ops.push(PathOp::Key(inner.trim_matches(['"', '\'']).to_string()));
                }
                i = j + 1;
            }
            _ => {
                let start = i;
                while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                    i += 1;
                }
                ops.push(PathOp::Key(chars[start..i].iter().collect()));
            }
        }
    }
    ops
}

fn render_value(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(x) => x.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(x) => x.to_string(),
        other => other.to_string(),
    }
}

/// Minimal JSONPath for CRD printer columns: `.status.phase`, `.spec.replicas`, `.items[0].x`,
/// `.status.conditions[?(@.type=="Ready")].status` (cert-manager and many operators use that)
/// and `[*]` (values are joined with commas). Anything else renders as an empty cell.
pub fn simple_json_path(v: &Value, path: &str) -> String {
    let mut cur: Vec<&Value> = vec![v];
    for op in parse_path(path) {
        let mut next: Vec<&Value> = Vec::new();
        for c in cur {
            match &op {
                PathOp::Key(k) => {
                    if let Some(x) = c.get(k.as_str()) {
                        next.push(x);
                    }
                }
                PathOp::Index(i) => {
                    if let Some(x) = c.get(*i) {
                        next.push(x);
                    }
                }
                PathOp::Wildcard => match c {
                    Value::Array(a) => next.extend(a.iter()),
                    Value::Object(o) => next.extend(o.values()),
                    _ => {}
                },
                PathOp::Filter(sub, want) => {
                    for item in c.as_array().into_iter().flatten() {
                        let mut at = item;
                        let mut found = true;
                        for k in sub {
                            match at.get(k.as_str()) {
                                Some(x) => at = x,
                                None => {
                                    found = false;
                                    break;
                                }
                            }
                        }
                        if found && want.as_ref().is_none_or(|w| &render_value(at) == w) {
                            next.push(item);
                        }
                    }
                }
            }
        }
        cur = next;
    }
    cur.into_iter()
        .map(render_value)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

/// Cells in the order of [`columns`]. CPU / memory cells are placeholders, filled from metrics.
pub fn cells(kind: &KindRef, v: &Value, now: i64) -> Vec<Cell> {
    let nm = Cell::text(obj_name(v));
    let nsp = Cell::text(obj_ns(v));
    let ag = Cell::age_at(created(v), now);
    if kind.custom {
        let mut c = vec![nm];
        if kind.namespaced {
            c.push(nsp);
        }
        for p in &kind.printer {
            c.push(Cell::text(simple_json_path(v, &p.json_path)));
        }
        c.push(ag);
        return c;
    }
    match kind.plural.as_str() {
        "pods" => {
            let st = pod_status(v);
            let ready_tone = if st.total == 0 || st.ready == st.total {
                Tone::Ok
            } else if st.ready == 0 {
                Tone::Bad
            } else {
                Tone::Warn
            };
            let ip = s(v, "status.podIP");
            vec![
                nm,
                nsp,
                Cell {
                    text: format!("{}/{}", st.ready, st.total),
                    tone: if st.text == "Completed" || st.text == "Succeeded" {
                        Tone::Muted
                    } else {
                        ready_tone
                    },
                    num: Some(st.ready as f64),
                    age: false,
                },
                Cell::toned(st.text, st.tone),
                Cell {
                    text: st.restarts.to_string(),
                    tone: if st.restarts > 5 {
                        Tone::Warn
                    } else {
                        Tone::Normal
                    },
                    num: Some(st.restarts as f64),
                    age: false,
                },
                Cell::default(),
                Cell::default(),
                Cell::text(if ip.is_empty() { "-" } else { ip }),
                Cell::text(if s(v, "spec.nodeName").is_empty() {
                    "-"
                } else {
                    s(v, "spec.nodeName")
                }),
                ag,
            ]
        }
        "deployments" => {
            let want = if at(v, "spec.replicas").is_null() {
                1
            } else {
                n(v, "spec.replicas")
            };
            vec![
                nm,
                nsp,
                ready_ratio(n(v, "status.readyReplicas"), want),
                count(n(v, "status.updatedReplicas")),
                count(n(v, "status.availableReplicas")),
                ag,
            ]
        }
        "statefulsets" => {
            let want = if at(v, "spec.replicas").is_null() {
                1
            } else {
                n(v, "spec.replicas")
            };
            vec![nm, nsp, ready_ratio(n(v, "status.readyReplicas"), want), ag]
        }
        "daemonsets" => vec![
            nm,
            nsp,
            count(n(v, "status.desiredNumberScheduled")),
            count(n(v, "status.currentNumberScheduled")),
            ready_ratio(
                n(v, "status.numberReady"),
                n(v, "status.desiredNumberScheduled"),
            ),
            count(n(v, "status.updatedNumberScheduled")),
            count(n(v, "status.numberAvailable")),
            ag,
        ],
        "replicasets" => vec![
            nm,
            nsp,
            count(n(v, "spec.replicas")),
            count(n(v, "status.replicas")),
            ready_ratio(n(v, "status.readyReplicas"), n(v, "spec.replicas")),
            ag,
        ],
        "jobs" => {
            let (st, tone) = job_status(v);
            let want = if at(v, "spec.completions").is_null() {
                1
            } else {
                n(v, "spec.completions")
            };
            let start = parse_rfc3339(s(v, "status.startTime"));
            let end = parse_rfc3339(s(v, "status.completionTime"));
            let dur = match (start, end) {
                (Some(a), Some(b)) => human_duration(b - a),
                (Some(a), None) => human_duration(now - a),
                _ => "-".into(),
            };
            vec![
                nm,
                nsp,
                Cell::toned(st, tone),
                Cell::number(
                    format!("{}/{}", n(v, "status.succeeded"), want),
                    n(v, "status.succeeded") as f64,
                ),
                Cell::text(dur),
                ag,
            ]
        }
        "cronjobs" => {
            let suspended = at(v, "spec.suspend").as_bool() == Some(true);
            vec![
                nm,
                nsp,
                Cell::text(s(v, "spec.schedule")),
                Cell::toned(
                    if suspended { "True" } else { "False" },
                    if suspended { Tone::Warn } else { Tone::Muted },
                ),
                count(arr(v, "status.active").len() as i64),
                match parse_rfc3339(s(v, "status.lastScheduleTime")) {
                    Some(t) => Cell {
                        text: human_duration(now - t),
                        num: Some(-(t as f64)),
                        age: true,
                        tone: Tone::Muted,
                    },
                    None => Cell::toned("<none>", Tone::Muted),
                },
                ag,
            ]
        }
        "services" => {
            let ty = s(v, "spec.type");
            let ext = {
                let mut a = lb_addresses(v, "status.loadBalancer.ingress");
                a.extend(
                    arr(v, "spec.externalIPs")
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string),
                );
                if ty == "ExternalName" {
                    s(v, "spec.externalName").to_string()
                } else if a.is_empty() {
                    if ty == "LoadBalancer" {
                        "<pending>".into()
                    } else {
                        "<none>".into()
                    }
                } else {
                    a.join(",")
                }
            };
            let ext_tone = if ext == "<pending>" {
                Tone::Warn
            } else if ext == "<none>" {
                Tone::Muted
            } else {
                Tone::Normal
            };
            vec![
                nm,
                nsp,
                Cell::text(if ty.is_empty() { "ClusterIP" } else { ty }),
                Cell::text(s(v, "spec.clusterIP")),
                Cell::toned(ext, ext_tone),
                Cell::text(service_ports(v)),
                ag,
            ]
        }
        "ingresses" => {
            let mut hosts: Vec<&str> = arr(v, "spec.rules")
                .iter()
                .map(|r| s(r, "host"))
                .map(|h| if h.is_empty() { "*" } else { h })
                .collect();
            hosts.dedup();
            let ports = if arr(v, "spec.tls").is_empty() {
                "80"
            } else {
                "80, 443"
            };
            vec![
                nm,
                nsp,
                Cell::text(if s(v, "spec.ingressClassName").is_empty() {
                    "<none>"
                } else {
                    s(v, "spec.ingressClassName")
                }),
                Cell::text(if hosts.is_empty() {
                    "*".to_string()
                } else {
                    hosts.join(",")
                }),
                Cell::text(lb_addresses(v, "status.loadBalancer.ingress").join(",")),
                Cell::text(ports),
                ag,
            ]
        }
        "configmaps" => vec![
            nm,
            nsp,
            count((map_len(v, "data") + map_len(v, "binaryData")) as i64),
            ag,
        ],
        "secrets" => vec![
            nm,
            nsp,
            Cell::text(s(v, "type")),
            count((map_len(v, "data") + map_len(v, "stringData")) as i64),
            ag,
        ],
        "persistentvolumeclaims" => {
            let phase = s(v, "status.phase");
            vec![
                nm,
                nsp,
                Cell::toned(
                    phase,
                    match phase {
                        "Bound" => Tone::Ok,
                        "Pending" => Tone::Warn,
                        "Lost" => Tone::Bad,
                        _ => Tone::Normal,
                    },
                ),
                Cell::text(s(v, "spec.volumeName")),
                Cell::text(s(v, "status.capacity.storage")),
                Cell::text(abbreviate_access(arr(v, "status.accessModes"))),
                Cell::text(s(v, "spec.storageClassName")),
                ag,
            ]
        }
        "persistentvolumes" => {
            let phase = s(v, "status.phase");
            let claim = if s(v, "spec.claimRef.name").is_empty() {
                String::new()
            } else {
                format!(
                    "{}/{}",
                    s(v, "spec.claimRef.namespace"),
                    s(v, "spec.claimRef.name")
                )
            };
            vec![
                nm,
                Cell::text(s(v, "spec.capacity.storage")),
                Cell::text(abbreviate_access(arr(v, "spec.accessModes"))),
                Cell::text(s(v, "spec.persistentVolumeReclaimPolicy")),
                Cell::toned(
                    phase,
                    match phase {
                        "Bound" => Tone::Ok,
                        "Available" => Tone::Info,
                        "Released" => Tone::Warn,
                        "Failed" => Tone::Bad,
                        _ => Tone::Normal,
                    },
                ),
                Cell::text(claim),
                Cell::text(s(v, "spec.storageClassName")),
                ag,
            ]
        }
        "nodes" => {
            let (st, tone) = node_status(v);
            let ip = arr(v, "status.addresses")
                .iter()
                .find(|a| s(a, "type") == "InternalIP")
                .map(|a| s(a, "address"))
                .unwrap_or("");
            vec![
                nm,
                Cell::toned(st, tone),
                Cell::text(node_roles(v)),
                Cell::text(s(v, "status.nodeInfo.kubeletVersion")),
                Cell::text(ip),
                Cell::default(),
                Cell::default(),
                ag,
            ]
        }
        "namespaces" => {
            let phase = s(v, "status.phase");
            vec![nm, Cell::toned(phase, tone_for_status(phase)), ag]
        }
        "events" => {
            let ty = s(v, "type");
            let obj = format!(
                "{}/{}",
                s(v, "involvedObject.kind").to_lowercase(),
                s(v, "involvedObject.name")
            );
            let cnt = if n(v, "count") > 0 {
                n(v, "count")
            } else {
                n(v, "series.count").max(1)
            };
            let msg = if s(v, "message").is_empty() {
                s(v, "note")
            } else {
                s(v, "message")
            };
            vec![
                nsp,
                Cell::toned(ty, tone_for_status(ty)),
                Cell::text(s(v, "reason")),
                Cell::text(obj),
                Cell::text(msg.replace('\n', " ")),
                count(cnt),
                Cell::age_at(event_last_seen(v), now),
            ]
        }
        _ => vec![nm, nsp, ag],
    }
}

/// Overall row tone from the row's status-like cell (used for the left color stripe).
pub fn row_tone(kind: &KindRef, cells: &[Cell]) -> Tone {
    let idx = match (kind.custom, kind.plural.as_str()) {
        (true, _) => return Tone::Normal,
        (_, "pods") => 3,
        (_, "nodes") | (_, "namespaces") | (_, "jobs") => 1,
        (_, "persistentvolumeclaims") => 2,
        (_, "persistentvolumes") => 4,
        (_, "deployments") | (_, "statefulsets") | (_, "daemonsets") | (_, "replicasets") => {
            return cells
                .iter()
                .find(|c| c.text.contains('/'))
                .map(|c| c.tone)
                .unwrap_or_default();
        }
        (_, "events") => 1,
        _ => return Tone::Normal,
    };
    cells.get(idx).map(|c| c.tone).unwrap_or_default()
}

/// Whether a pod belongs in "problem pods" on the overview.
pub fn pod_is_problem(pod: &Value) -> bool {
    let st = pod_status(pod);
    match st.tone {
        Tone::Bad => true,
        Tone::Warn => {
            // Pending for a while or Running but not ready; ignore Terminating / Init progress.
            st.text == "Pending" || (st.text == "Running" && st.ready < st.total)
        }
        _ => false,
    }
}

/// Format metric usage for the CPU / memory placeholder columns.
pub fn fmt_usage(cpu_milli: Option<f64>, mem_bytes: Option<f64>) -> (Cell, Cell) {
    (
        cpu_milli
            .map(|c| Cell::number(fmt_cpu(c), c))
            .unwrap_or_default(),
        mem_bytes
            .map(|m| Cell::number(fmt_bytes(m), m))
            .unwrap_or_default(),
    )
}

/// Memory request/limit style strings in the summary use this to show bytes.
pub fn pretty_quantity(q: &str) -> String {
    match parse_bytes(q) {
        Some(b) if q.ends_with(['i', 'K', 'M', 'G', 'T', 'P', 'k']) => fmt_bytes(b),
        _ => q.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::builtin;
    use serde_json::json;

    const NOW: i64 = 1_796_120_430;

    fn running_pod() -> Value {
        json!({
            "metadata": {"name": "web-1", "namespace": "prod", "creationTimestamp": "2026-12-01T10:00:30Z"},
            "spec": {"nodeName": "n1", "containers": [{"name": "app"}, {"name": "side"}]},
            "status": {
                "phase": "Running", "podIP": "10.0.0.5",
                "conditions": [{"type": "Ready", "status": "True"}],
                "containerStatuses": [
                    {"name": "app", "ready": true, "restartCount": 1, "state": {"running": {}}},
                    {"name": "side", "ready": true, "restartCount": 0, "state": {"running": {}}}
                ]
            }
        })
    }

    #[test]
    fn pod_running_ready() {
        let st = pod_status(&running_pod());
        assert_eq!(st.text, "Running");
        assert_eq!((st.ready, st.total, st.restarts), (2, 2, 1));
        assert_eq!(st.tone, Tone::Ok);
    }

    #[test]
    fn pod_crashloop_and_image_pull() {
        let mut p = running_pod();
        p["status"]["containerStatuses"][0] = json!({
            "name": "app", "ready": false, "restartCount": 14,
            "state": {"waiting": {"reason": "CrashLoopBackOff"}}
        });
        let st = pod_status(&p);
        assert_eq!(st.text, "CrashLoopBackOff");
        assert_eq!(st.tone, Tone::Bad);
        assert_eq!(st.restarts, 14);
        assert_eq!(st.ready, 1);
        assert!(pod_is_problem(&p));

        p["status"]["containerStatuses"][0]["state"] =
            json!({"waiting": {"reason": "ImagePullBackOff"}});
        assert_eq!(pod_status(&p).text, "ImagePullBackOff");
    }

    #[test]
    fn pod_init_progress_and_failure() {
        let p = json!({
            "metadata": {"name": "x"},
            "spec": {"initContainers": [{"name": "a"}, {"name": "b"}], "containers": [{"name": "c"}]},
            "status": {"phase": "Pending", "initContainerStatuses": [
                {"name": "a", "restartCount": 0, "state": {"terminated": {"exitCode": 0, "reason": "Completed"}}},
                {"name": "b", "restartCount": 0, "state": {"waiting": {"reason": "PodInitializing"}}}
            ]}
        });
        let st = pod_status(&p);
        assert_eq!(st.text, "Init:1/2");
        assert_eq!(st.tone, Tone::Warn);

        let mut bad = p.clone();
        bad["status"]["initContainerStatuses"][1]["state"] =
            json!({"terminated": {"exitCode": 1, "reason": "Error"}});
        assert_eq!(pod_status(&bad).text, "Init:Error");
        assert_eq!(pod_status(&bad).tone, Tone::Bad);
    }

    #[test]
    fn pod_terminating_completed_pending() {
        let mut p = running_pod();
        p["metadata"]["deletionTimestamp"] = json!("2026-12-01T10:20:00Z");
        assert_eq!(pod_status(&p).text, "Terminating");

        let done = json!({
            "metadata": {"name": "j"}, "spec": {"containers": [{"name": "c"}]},
            "status": {"phase": "Succeeded", "containerStatuses": [
                {"name": "c", "ready": false, "restartCount": 0,
                 "state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}]}
        });
        let st = pod_status(&done);
        assert_eq!(st.text, "Completed");
        assert_eq!(st.tone, Tone::Ok);

        let pending = json!({"metadata": {"name": "p"}, "spec": {"containers": [{"name": "c"}]},
            "status": {"phase": "Pending"}});
        let st = pod_status(&pending);
        assert_eq!(st.text, "Pending");
        assert!(pod_is_problem(&pending));

        let oom = json!({"metadata": {"name": "o"}, "spec": {"containers": [{"name": "c"}]},
            "status": {"phase": "Running", "containerStatuses": [
                {"name": "c", "ready": false, "restartCount": 2,
                 "state": {"terminated": {"exitCode": 137, "reason": "OOMKilled"}}}]}});
        assert_eq!(pod_status(&oom).text, "OOMKilled");
    }

    #[test]
    fn tones() {
        assert_eq!(tone_for_status("Running"), Tone::Ok);
        assert_eq!(tone_for_status("Pending"), Tone::Warn);
        assert_eq!(tone_for_status("CrashLoopBackOff"), Tone::Bad);
        assert_eq!(tone_for_status("Init:0/1"), Tone::Warn);
        assert_eq!(tone_for_status("Init:CrashLoopBackOff"), Tone::Bad);
        assert_eq!(tone_for_status("ExitCode:2"), Tone::Bad);
        assert_eq!(tone_for_status("NotReady,SchedulingDisabled"), Tone::Bad);
    }

    #[test]
    fn pod_cells_line_up_with_columns() {
        let k = builtin("pods").unwrap();
        let cols = columns(&k);
        let c = cells(&k, &running_pod(), NOW);
        assert_eq!(cols.len(), c.len());
        assert_eq!(c[0].text, "web-1");
        assert_eq!(c[2].text, "2/2");
        assert_eq!(c[3].text, "Running");
        assert_eq!(c[9].text, "20m");
        assert!(c[9].age);
    }

    #[test]
    fn every_builtin_kind_has_consistent_cells() {
        for k in crate::kinds::builtin_kinds() {
            let obj = json!({"metadata": {"name": "a", "namespace": "b",
                "creationTimestamp": "2026-12-01T10:00:30Z"}});
            assert_eq!(
                columns(&k).len(),
                cells(&k, &obj, NOW).len(),
                "{}",
                k.plural
            );
        }
    }

    #[test]
    fn deployment_ratio_tone() {
        let k = builtin("deployments").unwrap();
        let d = json!({"metadata": {"name": "d"}, "spec": {"replicas": 3},
            "status": {"readyReplicas": 1, "updatedReplicas": 3, "availableReplicas": 1}});
        let c = cells(&k, &d, NOW);
        assert_eq!(c[2].text, "1/3");
        assert_eq!(c[2].tone, Tone::Warn);
        let none = json!({"metadata": {"name": "d"}, "spec": {"replicas": 2}, "status": {}});
        assert_eq!(cells(&k, &none, NOW)[2].tone, Tone::Bad);
    }

    #[test]
    fn service_and_node_cells() {
        let k = builtin("services").unwrap();
        let svc = json!({"metadata": {"name": "s"}, "spec": {"type": "LoadBalancer", "clusterIP": "10.1.1.1",
            "ports": [{"port": 80, "protocol": "TCP", "nodePort": 30080}, {"port": 443, "protocol": "TCP"}]},
            "status": {"loadBalancer": {}}});
        let c = cells(&k, &svc, NOW);
        assert_eq!(c[4].text, "<pending>");
        assert_eq!(c[5].text, "80:30080/TCP,443/TCP");

        let k = builtin("nodes").unwrap();
        let node = json!({"metadata": {"name": "n", "labels": {"node-role.kubernetes.io/control-plane": ""}},
            "spec": {"unschedulable": true},
            "status": {"conditions": [{"type": "Ready", "status": "True"}],
                "nodeInfo": {"kubeletVersion": "v1.34.1"},
                "addresses": [{"type": "InternalIP", "address": "192.168.1.5"}]}});
        let c = cells(&k, &node, NOW);
        assert_eq!(c[1].text, "Ready,SchedulingDisabled");
        assert_eq!(c[1].tone, Tone::Warn);
        assert_eq!(c[2].text, "control-plane");
        assert_eq!(c[4].text, "192.168.1.5");
    }

    #[test]
    fn job_and_cronjob() {
        let k = builtin("jobs").unwrap();
        let j = json!({"metadata": {"name": "j"}, "spec": {"completions": 2},
            "status": {"succeeded": 1, "startTime": "2026-12-01T10:00:30Z",
                "conditions": []}});
        let c = cells(&k, &j, NOW);
        assert_eq!(c[2].text, "Running");
        assert_eq!(c[3].text, "1/2");
        assert_eq!(c[4].text, "20m");
        let done = json!({"metadata": {"name": "j"}, "status": {"succeeded": 1,
            "conditions": [{"type": "Complete", "status": "True"}]}});
        assert_eq!(cells(&k, &done, NOW)[2].text, "Complete");
    }

    #[test]
    fn json_path_filters_and_wildcards() {
        let v = json!({"status": {"conditions": [
            {"type": "Issuing", "status": "False"},
            {"type": "Ready", "status": "True"}]},
            "spec": {"ports": [{"port": 80}, {"port": 443}], "name": "x"}});
        assert_eq!(
            simple_json_path(&v, r#".status.conditions[?(@.type=="Ready")].status"#),
            "True"
        );
        assert_eq!(
            simple_json_path(&v, ".status.conditions[?(@.type=='Issuing')].status"),
            "False"
        );
        assert_eq!(
            simple_json_path(&v, ".status.conditions[?(@.type==\"Nope\")].status"),
            ""
        );
        assert_eq!(simple_json_path(&v, ".spec.ports[*].port"), "80,443");
        assert_eq!(simple_json_path(&v, ".spec.ports[1].port"), "443");
        assert_eq!(simple_json_path(&v, ".spec.name"), "x");
        assert_eq!(simple_json_path(&v, ".spec.missing.deeper"), "");
    }

    #[test]
    fn crd_printer_columns() {
        use crate::kinds::PrinterCol;
        let k = KindRef {
            group: "example.com".into(),
            version: "v1".into(),
            kind: "Widget".into(),
            plural: "widgets".into(),
            namespaced: true,
            custom: true,
            printer: vec![
                PrinterCol {
                    name: "Phase".into(),
                    json_path: ".status.phase".into(),
                },
                PrinterCol {
                    name: "First".into(),
                    json_path: ".spec.items[0].name".into(),
                },
            ],
        };
        let w = json!({"metadata": {"name": "w", "namespace": "x"}, "status": {"phase": "Ready"},
            "spec": {"items": [{"name": "one"}]}});
        let c = cells(&k, &w, NOW);
        assert_eq!(columns(&k).len(), c.len());
        assert_eq!(c[2].text, "Ready");
        assert_eq!(c[3].text, "one");
    }

    #[test]
    fn events_use_last_seen() {
        let k = builtin("events").unwrap();
        let e = json!({"metadata": {"name": "e", "namespace": "x", "creationTimestamp": "2026-12-01T09:00:00Z"},
            "type": "Warning", "reason": "BackOff", "message": "Back-off restarting\nfailed container",
            "involvedObject": {"kind": "Pod", "name": "web-1"}, "count": 7,
            "lastTimestamp": "2026-12-01T10:20:00Z"});
        let c = cells(&k, &e, NOW);
        assert_eq!(c[1].tone, Tone::Warn);
        assert_eq!(c[3].text, "pod/web-1");
        assert_eq!(c[4].text, "Back-off restarting failed container");
        assert_eq!(c[5].text, "7");
        assert_eq!(c[6].text, "30s");
    }
}
