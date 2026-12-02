//! UI-side data model: live tables fed by watch deltas, metrics, sorting and filtering.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::Value;

use crate::columns::{self, Cell, ColKind, Column, Tone, fmt_usage};
use crate::kinds::KindRef;

#[derive(Clone, Debug)]
pub struct Row {
    /// `namespace/name` (or just `name` for cluster-scoped objects).
    pub key: String,
    pub ns: String,
    pub name: String,
    pub cells: Vec<Cell>,
    pub tone: Tone,
    pub obj: Value,
}

pub fn row_key(ns: &str, name: &str) -> String {
    if ns.is_empty() {
        name.to_string()
    } else {
        format!("{ns}/{name}")
    }
}

/// Build a row from a raw object. Server bookkeeping that is large and never shown is dropped
/// here, once, so tables stay small in memory.
pub fn make_row(kind: &KindRef, mut obj: Value, now: i64) -> Row {
    if let Some(m) = obj.get_mut("metadata").and_then(Value::as_object_mut) {
        m.remove("managedFields");
    }
    let ns = columns::obj_ns(&obj).to_string();
    let name = columns::obj_name(&obj).to_string();
    let cells = columns::cells(kind, &obj, now);
    let tone = columns::row_tone(kind, &cells);
    Row {
        key: row_key(&ns, &name),
        ns,
        name,
        cells,
        tone,
        obj,
    }
}

/// Deltas produced by a watcher task.
#[derive(Clone, Debug)]
pub enum TableMsg {
    /// A (re)list begins: rows collected until `InitDone` replace the table atomically.
    InitStart,
    Upsert(Box<Row>),
    Delete(String),
    InitDone,
    Error(String),
}

#[derive(Default)]
pub struct Table {
    pub rows: HashMap<String, Row>,
    pending: Option<HashMap<String, Row>>,
    pub loaded: bool,
    pub error: Option<String>,
    /// Bumped on every change so cached sorted views can be invalidated cheaply.
    pub version: u64,
}

impl Table {
    pub fn apply(&mut self, msg: TableMsg) {
        self.version += 1;
        match msg {
            TableMsg::InitStart => self.pending = Some(HashMap::new()),
            TableMsg::Upsert(row) => {
                self.error = None;
                match self.pending.as_mut() {
                    Some(p) => {
                        p.insert(row.key.clone(), *row);
                    }
                    None => {
                        self.rows.insert(row.key.clone(), *row);
                    }
                }
            }
            TableMsg::Delete(key) => {
                if let Some(p) = self.pending.as_mut() {
                    p.remove(&key);
                } else {
                    self.rows.remove(&key);
                }
            }
            TableMsg::InitDone => {
                if let Some(p) = self.pending.take() {
                    self.rows = p;
                }
                self.loaded = true;
                self.error = None;
            }
            TableMsg::Error(e) => self.error = Some(e),
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub cpu_milli: f64,
    pub mem_bytes: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    /// `None` until the first poll answered; `Some(false)` hides the columns for good.
    pub available: Option<bool>,
    pub pods: HashMap<String, Usage>,
    pub nodes: HashMap<String, Usage>,
}

impl Metrics {
    pub fn usable(&self) -> bool {
        self.available == Some(true)
    }

    pub fn usage_for(&self, kind: &KindRef, row: &Row) -> Option<Usage> {
        match kind.plural.as_str() {
            "pods" if kind.group.is_empty() => self.pods.get(&row.key).copied(),
            "nodes" if kind.group.is_empty() => self.nodes.get(&row.name).copied(),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub col: usize,
    pub desc: bool,
}

/// Natural, case-insensitive comparison (`pod-2` < `pod-10`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let (na, nb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Cell for column `i` of `row`, with CPU / memory filled in from metrics.
pub fn display_cell(
    kind: &KindRef,
    cols: &[Column],
    row: &Row,
    metrics: &Metrics,
    i: usize,
) -> Cell {
    match cols.get(i).map(|c| c.kind) {
        Some(ColKind::Cpu) | Some(ColKind::Mem) => {
            let u = metrics.usage_for(kind, row);
            let (cpu, mem) = fmt_usage(u.map(|u| u.cpu_milli), u.map(|u| u.mem_bytes));
            if cols[i].kind == ColKind::Cpu {
                cpu
            } else {
                mem
            }
        }
        _ => row.cells.get(i).cloned().unwrap_or_default(),
    }
}

/// Search terms: space separated, all must match (case-insensitive) somewhere in the row's name,
/// namespace or cell text. A leading `!` negates a term; `key=value` matches a label.
pub fn matches_filter(row: &Row, filter: &str) -> bool {
    for term in filter.split_whitespace() {
        let (neg, t) = match term.strip_prefix('!') {
            Some(t) => (true, t),
            None => (false, term),
        };
        if t.is_empty() {
            continue;
        }
        let t = t.to_lowercase();
        let hit = if let Some((k, v)) = t.split_once('=') {
            row.obj
                .pointer("/metadata/labels")
                .and_then(Value::as_object)
                .is_some_and(|m| {
                    m.iter().any(|(lk, lv)| {
                        lk.to_lowercase() == k
                            && lv.as_str().is_some_and(|x| x.to_lowercase().contains(v))
                    })
                })
        } else {
            row.name.to_lowercase().contains(&t)
                || row.ns.to_lowercase().contains(&t)
                || row.cells.iter().any(|c| c.text.to_lowercase().contains(&t))
        };
        if hit == neg {
            return false;
        }
    }
    true
}

/// Visible rows: namespace filter, text filter, then sort.
pub fn view<'a>(
    kind: &KindRef,
    table: &'a Table,
    cols: &[Column],
    metrics: &Metrics,
    namespace: Option<&str>,
    filter: &str,
    sort: Sort,
) -> Vec<&'a Row> {
    let mut rows: Vec<&Row> = table
        .rows
        .values()
        .filter(|r| namespace.is_none_or(|n| r.ns == n))
        .filter(|r| matches_filter(r, filter))
        .collect();
    rows.sort_by(|a, b| {
        let (ca, cb) = (
            display_cell(kind, cols, a, metrics, sort.col),
            display_cell(kind, cols, b, metrics, sort.col),
        );
        let o = match (ca.num, cb.num) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
            // Empty cells (no metrics yet) always sort last.
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => natural_cmp(&ca.text, &cb.text),
        };
        let o = if sort.desc { o.reverse() } else { o };
        o.then_with(|| natural_cmp(&a.key, &b.key))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::builtin;
    use serde_json::json;

    fn pod(ns: &str, name: &str, phase: &str, created: &str) -> Value {
        json!({"metadata": {"name": name, "namespace": ns, "creationTimestamp": created,
                "labels": {"app": name.split('-').next().unwrap()}, "managedFields": [{"x": 1}]},
            "spec": {"containers": [{"name": "c"}]},
            "status": {"phase": phase}})
    }

    fn table_with(kind: &KindRef, objs: Vec<Value>) -> Table {
        let mut t = Table::default();
        t.apply(TableMsg::InitStart);
        for o in objs {
            t.apply(TableMsg::Upsert(Box::new(make_row(kind, o, 1_796_120_430))));
        }
        t.apply(TableMsg::InitDone);
        t
    }

    #[test]
    fn init_replaces_rows_atomically_and_deltas_apply() {
        let k = builtin("pods").unwrap();
        let mut t = table_with(&k, vec![pod("a", "x-1", "Running", "2026-12-01T10:00:00Z")]);
        assert!(t.loaded);
        assert_eq!(t.len(), 1);
        // A relist: old rows stay visible until InitDone.
        t.apply(TableMsg::InitStart);
        assert_eq!(t.len(), 1);
        t.apply(TableMsg::Upsert(Box::new(make_row(
            &k,
            pod("a", "y-1", "Pending", "2026-12-01T10:00:00Z"),
            0,
        ))));
        assert!(t.rows.contains_key("a/x-1"));
        t.apply(TableMsg::InitDone);
        assert!(t.rows.contains_key("a/y-1") && !t.rows.contains_key("a/x-1"));
        t.apply(TableMsg::Upsert(Box::new(make_row(
            &k,
            pod("a", "z-1", "Running", "2026-12-01T10:00:00Z"),
            0,
        ))));
        t.apply(TableMsg::Delete("a/y-1".into()));
        assert_eq!(t.len(), 1);
        t.apply(TableMsg::Error("boom".into()));
        assert_eq!(t.error.as_deref(), Some("boom"));
        t.apply(TableMsg::Upsert(Box::new(make_row(
            &k,
            pod("a", "w-1", "Running", "2026-12-01T10:00:00Z"),
            0,
        ))));
        assert!(t.error.is_none(), "a fresh object clears the error");
    }

    #[test]
    fn rows_drop_managed_fields() {
        let k = builtin("pods").unwrap();
        let r = make_row(&k, pod("a", "x", "Running", "2026-12-01T10:00:00Z"), 0);
        assert!(r.obj.pointer("/metadata/managedFields").is_none());
        assert_eq!(r.key, "a/x");
    }

    #[test]
    fn filter_terms() {
        let k = builtin("pods").unwrap();
        let r = make_row(
            &k,
            pod("prod", "web-1", "Running", "2026-12-01T10:00:00Z"),
            0,
        );
        assert!(matches_filter(&r, ""));
        assert!(matches_filter(&r, "web"));
        assert!(matches_filter(&r, "WEB prod"));
        assert!(matches_filter(&r, "running"));
        assert!(!matches_filter(&r, "db"));
        assert!(!matches_filter(&r, "!web"));
        assert!(matches_filter(&r, "!db web"));
        assert!(matches_filter(&r, "app=web"));
        assert!(!matches_filter(&r, "app=db"));
    }

    #[test]
    fn natural_order_and_sorting() {
        assert_eq!(natural_cmp("pod-2", "pod-10"), Ordering::Less);
        assert_eq!(natural_cmp("Pod-a", "pod-A"), Ordering::Equal);
        let k = builtin("pods").unwrap();
        let cols = columns::columns(&k);
        let t = table_with(
            &k,
            vec![
                pod("a", "w-10", "Running", "2026-12-01T10:00:00Z"),
                pod("a", "w-2", "Pending", "2026-12-01T10:10:00Z"),
                pod("b", "w-1", "Running", "2026-12-01T10:05:00Z"),
            ],
        );
        let m = Metrics::default();
        let names = |s: Sort, ns: Option<&str>, f: &str| -> Vec<String> {
            view(&k, &t, &cols, &m, ns, f, s)
                .iter()
                .map(|r| r.key.clone())
                .collect()
        };
        assert_eq!(
            names(
                Sort {
                    col: 0,
                    desc: false
                },
                None,
                ""
            ),
            ["b/w-1", "a/w-2", "a/w-10"]
        );
        assert_eq!(
            names(Sort { col: 0, desc: true }, None, ""),
            ["a/w-10", "a/w-2", "b/w-1"]
        );
        assert_eq!(
            names(
                Sort {
                    col: 0,
                    desc: false
                },
                Some("a"),
                ""
            ),
            ["a/w-2", "a/w-10"]
        );
        assert_eq!(
            names(
                Sort {
                    col: 0,
                    desc: false
                },
                None,
                "pending"
            ),
            ["a/w-2"]
        );
        // Age column: ascending = youngest first (largest creation time first).
        assert_eq!(
            names(
                Sort {
                    col: 9,
                    desc: false
                },
                None,
                ""
            )[0],
            "a/w-2"
        );
    }

    #[test]
    fn metrics_fill_cpu_and_memory_columns() {
        let k = builtin("pods").unwrap();
        let cols = columns::columns(&k);
        let t = table_with(&k, vec![pod("a", "x-1", "Running", "2026-12-01T10:00:00Z")]);
        let mut m = Metrics {
            available: Some(true),
            ..Default::default()
        };
        m.pods.insert(
            "a/x-1".into(),
            Usage {
                cpu_milli: 120.0,
                mem_bytes: 64.0 * 1024.0 * 1024.0,
            },
        );
        let row = &t.rows["a/x-1"];
        assert_eq!(display_cell(&k, &cols, row, &m, 5).text, "120m");
        assert_eq!(display_cell(&k, &cols, row, &m, 6).text, "64.0Mi");
        let none = Metrics::default();
        assert_eq!(display_cell(&k, &cols, row, &none, 5).text, "");
    }
}
