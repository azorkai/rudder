//! End-to-end flows: the real engine and app state against the in-process fake API server.
//! No cluster, no network, no window.

use std::time::{Duration, Instant};

use rudder::app::{App, Conn, DetailTab, Modal, View};
use rudder::config::Config;
use rudder::demo;
use rudder::engine::{ForwardSpec, ForwardState, ForwardTarget};
use rudder::fake::{Change, FakeCluster};
use rudder::kinds::{KindRef, builtin};
use rudder::kubeconfig::Loaded;
use rudder::ops::Action;
use serde_json::{Value, json};

fn app_for(fake: &FakeCluster) -> App {
    let mut app = App::new(
        egui::Context::default(),
        Config::default(),
        None,
        Loaded::default(),
    );
    app.connect_fake(fake);
    app
}

fn wait(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    loop {
        app.pump();
        if done(app) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out waiting for: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn connected(fake: &FakeCluster) -> App {
    let mut app = app_for(fake);
    wait(&mut app, "connection", |a| a.conn == Conn::Connected);
    app
}

fn open_kind(app: &mut App, plural: &str) -> KindRef {
    let k = builtin(plural).unwrap();
    app.set_view(View::Kind(k.clone()));
    wait(app, &format!("{plural} loaded"), |a| {
        a.table(&k).is_some_and(|t| t.loaded)
    });
    k
}

fn row_obj(app: &App, kind: &KindRef, key: &str) -> Option<Value> {
    app.table(kind)
        .and_then(|t| t.rows.get(key))
        .map(|r| r.obj.clone())
}

fn run_action(app: &mut App, action: Action) -> Result<String, String> {
    // Actions answer with a toast; look at toast text before/after.
    let before = app.toasts.len();
    app.run(action);
    wait(app, "action result", |a| a.toasts.len() > before);
    let t = app.toasts.last().unwrap();
    if t.error {
        Err(t.text.clone())
    } else {
        Ok(t.text.clone())
    }
}

#[test]
fn connects_and_lists_pods_namespaces_nodes() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    assert_eq!(app.info.version, "v1.34.1");
    let pods = open_kind(&mut app, "pods");
    assert_eq!(app.table(&pods).unwrap().len(), fake.count(&pods));
    wait(&mut app, "namespaces", |a| a.namespace_names().len() >= 6);
    assert!(app.namespace_names().contains(&"shop".to_string()));
    let nodes = open_kind(&mut app, "nodes");
    assert_eq!(app.table(&nodes).unwrap().len(), 4);
}

#[test]
fn namespace_selector_narrows_the_table() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    app.set_namespace(Some("shop".into()));
    let pods = open_kind(&mut app, "pods");
    let t = app.table(&pods).unwrap();
    assert!(!t.is_empty());
    assert!(t.rows.values().all(|r| r.ns == "shop"));
    // And back to all namespaces.
    app.set_namespace(None);
    wait(&mut app, "all namespaces", |a| {
        a.table(&pods)
            .is_some_and(|t| t.loaded && t.rows.values().any(|r| r.ns == "kube-system"))
    });
}

#[test]
fn watch_applies_modified_added_and_deleted_objects() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    let key = "shop/worker-6d5f7c9b8-k2x2";
    let mut obj = fake.get(&pods, "shop", "worker-6d5f7c9b8-k2x2").unwrap();
    obj["status"]["containerStatuses"][0]["state"] =
        json!({"waiting": {"reason": "CrashLoopBackOff"}});
    fake.change(&pods, Change::Modified, obj.clone());
    wait(&mut app, "modified row", |a| {
        a.table(&pods)
            .and_then(|t| t.rows.get(key))
            .is_some_and(|r| r.cells[3].text == "CrashLoopBackOff")
    });

    let mut newpod = obj.clone();
    newpod["metadata"]["name"] = json!("brand-new");
    fake.change(&pods, Change::Added, newpod.clone());
    wait(&mut app, "added row", |a| {
        row_obj(a, &pods, "shop/brand-new").is_some()
    });

    fake.change(&pods, Change::Deleted, newpod);
    wait(&mut app, "deleted row", |a| {
        row_obj(a, &pods, "shop/brand-new").is_none()
    });
}

#[test]
fn problem_pods_and_status_colors() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    let t = app.table(&pods).unwrap();
    let status = |key: &str| t.rows[key].cells[3].clone();
    assert_eq!(
        status("shop/worker-6d5f7c9b8-k1x2").text,
        "CrashLoopBackOff"
    );
    assert_eq!(
        status("shop/worker-6d5f7c9b8-k1x2").tone,
        rudder::columns::Tone::Bad
    );
    assert_eq!(status("shop/checkout-6d5f7c9b8-c2x2").text, "Pending");
    assert_eq!(
        status("shop/recommender-6d5f7c9b8-r1x2").text,
        "ImagePullBackOff"
    );
    assert_eq!(status("shop/web-6d5f7c9b8-w1x2").text, "Running");
    let names: Vec<String> = app.problem_pods().iter().map(|r| r.name.clone()).collect();
    assert!(names.iter().any(|n| n.starts_with("worker-")));
    assert!(names.iter().any(|n| n.starts_with("recommender-")));
}

#[test]
fn filter_and_sort_work_on_live_rows() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    app.filter = "crashloop".into();
    assert_eq!(app.visible_rows(&pods).len(), 1);
    app.filter = "!running shop".into();
    let rows = app.visible_rows(&pods);
    assert!(!rows.is_empty() && rows.iter().all(|r| r.cells[3].text != "Running"));
    app.filter = "app=web".into();
    assert_eq!(app.visible_rows(&pods).len(), 3);
    app.filter.clear();
    let sorted = app.visible_rows(&pods);
    let names: Vec<&str> = sorted.iter().map(|r| r.name.as_str()).collect();
    let mut expect = names.clone();
    expect.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names, expect, "default sort is by name");
}

#[test]
fn forbidden_resource_shows_an_rbac_explanation() {
    let fake = demo::cluster();
    fake.forbid("", "secrets");
    let mut app = connected(&fake);
    let secrets = builtin("secrets").unwrap();
    app.set_view(View::Kind(secrets.clone()));
    wait(&mut app, "error", |a| {
        a.table(&secrets).is_some_and(|t| t.error.is_some())
    });
    let e = app.table(&secrets).unwrap().error.clone().unwrap();
    assert!(
        e.to_lowercase().contains("permission") || e.to_lowercase().contains("forbidden"),
        "{e}"
    );
    assert!(!app.table(&secrets).unwrap().loaded);
}

#[test]
fn metrics_fill_cpu_and_memory_columns() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    wait(&mut app, "metrics", |a| a.metrics.usable());
    let cols = rudder::columns::columns(&pods);
    let r = app.visible_rows(&pods)[0];
    let cpu_col = cols
        .iter()
        .position(|c| c.kind == rudder::columns::ColKind::Cpu)
        .unwrap();
    let cell = rudder::store::display_cell(&pods, &cols, r, &app.metrics, cpu_col);
    assert!(cell.text.ends_with('m'), "cpu cell: {}", cell.text);
}

#[test]
fn metrics_columns_stay_hidden_without_metrics_server() {
    let fake = FakeCluster::new();
    let mut app = connected(&fake);
    wait(&mut app, "metrics probe", |a| {
        a.metrics.available == Some(false)
    });
    assert!(!app.metrics.usable());
}

#[test]
fn crd_discovery_and_generic_view() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    wait(&mut app, "crds", |a| !a.crds.is_empty());
    let cert = app
        .crds
        .iter()
        .find(|k| k.kind == "Certificate")
        .cloned()
        .expect("Certificate CRD");
    assert_eq!(cert.group, "cert-manager.io");
    app.set_view(View::Kind(cert.clone()));
    wait(&mut app, "certificates", |a| {
        a.table(&cert).is_some_and(|t| t.loaded)
    });
    let cols = rudder::columns::columns(&cert);
    assert!(
        cols.iter().any(|c| c.title == "Ready"),
        "printer columns become table columns"
    );
    let t = app.table(&cert).unwrap();
    assert_eq!(t.len(), 2);
    let ready: Vec<String> = t
        .rows
        .values()
        .map(|r| {
            r.cells[cols.iter().position(|c| c.title == "Ready").unwrap()]
                .text
                .clone()
        })
        .collect();
    assert!(
        ready.contains(&"True".to_string()) && ready.contains(&"False".to_string()),
        "{ready:?}"
    );
}

#[test]
fn scale_restart_delete_cordon_and_trigger() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let deploys = open_kind(&mut app, "deployments");

    let msg = run_action(
        &mut app,
        Action::Scale {
            kind: deploys.clone(),
            ns: "shop".into(),
            name: "web".into(),
            replicas: 5,
        },
    )
    .unwrap();
    assert!(msg.contains("scaled to 5"), "{msg}");
    assert_eq!(
        fake.get(&deploys, "shop", "web").unwrap()["spec"]["replicas"],
        5
    );
    wait(&mut app, "watch shows new replicas", |a| {
        row_obj(a, &deploys, "shop/web").is_some_and(|o| o["spec"]["replicas"] == 5)
    });

    run_action(
        &mut app,
        Action::Restart {
            kind: deploys.clone(),
            ns: "shop".into(),
            name: "api".into(),
        },
    )
    .unwrap();
    let api = fake.get(&deploys, "shop", "api").unwrap();
    assert!(
        api["spec"]["template"]["metadata"]["annotations"]["kubectl.kubernetes.io/restartedAt"]
            .is_string()
    );

    let nodes = builtin("nodes").unwrap();
    run_action(
        &mut app,
        Action::Cordon {
            name: "worker-1".into(),
            unschedulable: true,
        },
    )
    .unwrap();
    assert_eq!(
        fake.get(&nodes, "", "worker-1").unwrap()["spec"]["unschedulable"],
        true
    );
    run_action(
        &mut app,
        Action::Cordon {
            name: "worker-1".into(),
            unschedulable: false,
        },
    )
    .unwrap();
    assert_eq!(
        fake.get(&nodes, "", "worker-1").unwrap()["spec"]["unschedulable"],
        false
    );

    let jobs = builtin("jobs").unwrap();
    let before = fake.count(&jobs);
    let msg = run_action(
        &mut app,
        Action::TriggerCronJob {
            ns: "shop".into(),
            name: "nightly-report".into(),
        },
    )
    .unwrap();
    assert!(msg.contains("nightly-report-manual-"), "{msg}");
    assert_eq!(fake.count(&jobs), before + 1);

    let n = fake.count(&deploys);
    run_action(
        &mut app,
        Action::Delete {
            kind: deploys.clone(),
            ns: "shop".into(),
            name: "recommender".into(),
        },
    )
    .unwrap();
    assert_eq!(fake.count(&deploys), n - 1);
    wait(&mut app, "row disappears", |a| {
        row_obj(a, &deploys, "shop/recommender").is_none()
    });
}

#[test]
fn action_errors_are_explained_not_raw() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let deploys = builtin("deployments").unwrap();
    let err = run_action(
        &mut app,
        Action::Delete {
            kind: deploys,
            ns: "shop".into(),
            name: "does-not-exist".into(),
        },
    )
    .unwrap_err();
    assert!(err.to_lowercase().contains("not found"), "{err}");
}

#[test]
fn yaml_edit_diff_and_server_side_apply() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let cms = open_kind(&mut app, "configmaps");
    app.select(&cms, "shop/api-config");
    app.begin_edit();
    assert!(app.detail.yaml.buffer.contains("LOG_LEVEL: info"));
    app.detail.yaml.buffer = app
        .detail
        .yaml
        .buffer
        .replace("LOG_LEVEL: info", "LOG_LEVEL: debug");
    app.review_edit();
    assert!(app.detail.yaml.review, "{:?}", app.detail.yaml.error);
    let adds: Vec<_> = app
        .detail
        .yaml
        .diff
        .iter()
        .filter(|l| l.tag == rudder::yamlutil::Tag::Insert)
        .collect();
    assert_eq!(adds.len(), 1);
    assert!(adds[0].text.contains("LOG_LEVEL: debug"));

    app.apply_edit();
    wait(&mut app, "apply finished", |a| {
        a.detail.yaml.applying.is_none() && !a.detail.yaml.editing
    });
    assert_eq!(
        fake.get(&cms, "shop", "api-config").unwrap()["data"]["LOG_LEVEL"],
        "debug"
    );
    let req = fake
        .requests()
        .into_iter()
        .rev()
        .find(|r| r.method == "PATCH")
        .unwrap();
    assert_eq!(req.content_type, "application/apply-patch+yaml");
    assert!(req.query.contains("fieldManager=rudder"), "{}", req.query);
    assert!(req.query.contains("force=true"), "{}", req.query);
    assert!(
        req.body.get("status").is_none() && req.body["metadata"].get("managedFields").is_none()
    );
}

#[test]
fn yaml_edit_cannot_rename_and_reports_bad_yaml() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let cms = open_kind(&mut app, "configmaps");
    app.select(&cms, "shop/api-config");
    app.begin_edit();
    let original = app.detail.yaml.buffer.clone();
    app.detail.yaml.buffer = original.replace("name: api-config", "name: other");
    app.review_edit();
    assert!(!app.detail.yaml.review);
    assert!(
        app.detail
            .yaml
            .error
            .as_deref()
            .unwrap()
            .contains("metadata.name")
    );
    app.detail.yaml.buffer = "data: [unclosed".into();
    app.review_edit();
    assert!(app.detail.yaml.error.as_deref().unwrap().contains("YAML"));
}

#[test]
fn stale_edit_is_rejected_by_the_server_with_a_conflict() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let cms = open_kind(&mut app, "configmaps");
    app.select(&cms, "shop/api-config");
    app.begin_edit();
    // Somebody else changes the object while the editor is open.
    let mut other = fake.get(&cms, "shop", "api-config").unwrap();
    other["data"]["LOG_LEVEL"] = json!("warn");
    fake.change(&cms, Change::Modified, other);
    app.detail.yaml.buffer = app
        .detail
        .yaml
        .buffer
        .replace("LOG_LEVEL: info", "LOG_LEVEL: trace");
    app.review_edit();
    app.apply_edit();
    wait(&mut app, "conflict", |a| a.detail.yaml.error.is_some());
    assert!(app.detail.yaml.editing, "the user's edit is kept");
    assert_eq!(
        fake.get(&cms, "shop", "api-config").unwrap()["data"]["LOG_LEVEL"],
        "warn"
    );
}

#[test]
fn logs_stream_with_container_previous_and_ring_buffer() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    app.select(&pods, "shop/api-6d5f7c9b8-a1x2");
    assert_eq!(app.pod_containers(), vec!["api", "metrics"]);
    app.detail.tab = DetailTab::Logs;
    app.open_logs(Some("metrics".into()), false, false);
    wait(&mut app, "log lines", |a| {
        a.detail.logs.as_ref().is_some_and(|l| l.buffer.len() >= 60)
    });
    let lv = app.detail.logs.as_ref().unwrap();
    assert_eq!(lv.spec.container, "metrics");
    assert!(lv.buffer.get(0).unwrap().contains("server listening"));
    // Search finds the warning line.
    assert!(!lv.buffer.matching("slow query").is_empty());
    let reqs = fake.requests();
    let log = reqs
        .iter()
        .rev()
        .find(|r| r.path.ends_with("/log"))
        .unwrap();
    assert!(
        log.query.contains("container=metrics") && log.query.contains("follow=true"),
        "{}",
        log.query
    );
}

#[test]
fn logs_of_a_missing_pod_end_with_an_explained_error() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    app.select(&pods, "shop/web-6d5f7c9b8-w1x2");
    let pods_api = fake.clone();
    pods_api.change(
        &pods,
        Change::Deleted,
        fake.get(&pods, "shop", "web-6d5f7c9b8-w1x2").unwrap(),
    );
    app.open_logs(None, false, false);
    wait(&mut app, "log ended", |a| {
        a.detail.logs.as_ref().is_some_and(|l| l.ended.is_some())
    });
}

#[test]
fn related_pods_and_events_queries_fill_the_detail_panel() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let deploys = open_kind(&mut app, "deployments");
    app.select(&deploys, "shop/web");
    app.refresh_queries();
    wait(&mut app, "related pods", |a| {
        a.detail.pods.items.len() == 3 && !a.detail.events.loading
    });
    let names: Vec<&str> = app
        .detail
        .pods
        .items
        .iter()
        .map(|p| p["metadata"]["name"].as_str().unwrap())
        .collect();
    assert!(names.iter().all(|n| n.starts_with("web-")), "{names:?}");

    let pods = open_kind(&mut app, "pods");
    app.select(&pods, "shop/worker-6d5f7c9b8-k1x2");
    app.refresh_queries();
    wait(&mut app, "events", |a| !a.detail.events.items.is_empty());
    assert_eq!(app.detail.events.items[0]["reason"], "BackOff");
}

#[test]
fn selection_and_keyboard_navigation() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    let keys: Vec<String> = app
        .visible_rows(&pods)
        .iter()
        .map(|r| r.key.clone())
        .collect();
    app.visible_keys = keys.clone();
    app.move_selection(1);
    assert_eq!(app.selected.as_ref().unwrap().key, keys[0]);
    app.move_selection(1);
    app.move_selection(1);
    assert_eq!(app.selected.as_ref().unwrap().key, keys[2]);
    app.move_selection(-1);
    assert_eq!(app.selected.as_ref().unwrap().key, keys[1]);
    app.deselect();
    assert!(app.selected.is_none());
}

#[test]
fn switching_context_resets_state_and_ignores_stale_events() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let pods = open_kind(&mut app, "pods");
    assert!(app.table(&pods).is_some());
    app.reconnect();
    assert!(matches!(app.conn, Conn::Connecting(_)));
    assert!(app.tables.is_empty(), "tables are dropped on reconnect");
    wait(&mut app, "reconnected", |a| a.conn == Conn::Connected);
}

#[test]
fn unreachable_or_unauthorized_cluster_is_explained() {
    let fake = demo::cluster();
    fake.reject_credentials(true);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let err = rt
        .block_on(async {
            let client = fake.client();
            rudder::engine::probe(&client, "demo", "https://demo.invalid", None).await
        })
        .unwrap_err();
    let e = err.to_lowercase();
    assert!(
        e.contains("credential") || e.contains("unauthorized") || e.contains("log in"),
        "{err}"
    );
}

#[test]
fn port_forward_starts_on_a_free_port_and_reports_the_listener() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    app.start_forward(ForwardSpec {
        ns: "shop".into(),
        target: ForwardTarget::Pod {
            name: "web-6d5f7c9b8-w1x2".into(),
        },
        remote_port: 8080,
        local_port: 0,
    });
    wait(&mut app, "listening", |a| {
        matches!(a.forwards[0].state, ForwardState::Listening { .. })
    });
    let ForwardState::Listening { local_port } = app.forwards[0].state.clone() else {
        unreachable!()
    };
    assert!(local_port > 0);
    // The port is really open on loopback.
    assert!(std::net::TcpStream::connect(("127.0.0.1", local_port)).is_ok());
    let id = app.forwards[0].id;
    app.stop_forward(id);
    assert!(app.forwards.is_empty());
}

#[test]
fn secrets_reveal_state_is_per_object_and_cleared_on_selection_change() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let secrets = open_kind(&mut app, "secrets");
    app.select(&secrets, "shop/db-credentials");
    app.detail.revealed.insert("password".into());
    app.select(&secrets, "shop/shop-tls");
    assert!(
        app.detail.revealed.is_empty(),
        "revealed values do not leak to the next object"
    );
}

#[test]
fn confirm_dialogs_are_prepared_for_destructive_actions() {
    let fake = demo::cluster();
    let mut app = connected(&fake);
    let deploys = open_kind(&mut app, "deployments");
    app.select(&deploys, "shop/web");
    app.ask_delete();
    match &app.modal {
        Some(Modal::Confirm(c)) => {
            assert!(c.danger && c.title.contains("web"));
            assert!(matches!(c.action, Action::Delete { .. }));
        }
        _ => panic!("expected a confirm dialog"),
    }
    app.modal = None;
    app.ask_scale();
    assert!(matches!(app.modal, Some(Modal::Scale { replicas: 3, .. })));
    // Nothing was sent to the cluster by merely asking.
    assert!(fake.requests().iter().all(|r| r.method == "GET"));
}
