//! Headless UI rendering with egui_kittest (wgpu, no window) over the fake demo cluster.
//!
//! `cargo test --test screens` renders every screen and checks it is not blank. With
//! `RUDDER_WRITE_SCREENS=1` the PNGs are written to `docs/screens` for the README.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use rudder::app::{App, Conn, DetailTab, ShellView, View};
use rudder::config::Config;
use rudder::demo;
use rudder::kinds::builtin;
use rudder::kubeconfig::Loaded;
use rudder::term::Terminal;

const SIZE: [f32; 2] = [1400.0, 860.0];

/// The GPU-backed harnesses run one at a time: two wgpu devices created and torn down on
/// parallel test threads can crash the test process at exit on Windows (D3D12).
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn harness<'a>() -> Harness<'a, Option<App>> {
    Harness::builder()
        .with_size(SIZE)
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut Option<App>| {
                if let Some(a) = app {
                    a.frame(ui);
                }
            },
            None,
        )
}

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("screens")
}

fn app_in(h: &Harness<'_, Option<App>>) -> App {
    let mut app = App::new(h.ctx.clone(), Config::default(), None, Loaded::default());
    app.demo = true;
    app.show_memory = false;
    app.connect_fake(&demo::cluster());
    app
}

fn app<'a>(h: &'a mut Harness<'_, Option<App>>) -> &'a mut App {
    h.state_mut().as_mut().expect("app")
}

/// Step the UI until `done` holds (the engine runs on its own threads and posts events).
fn settle(h: &mut Harness<'_, Option<App>>, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let start = Instant::now();
    loop {
        h.run_steps(2);
        if done(app(h)) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(3);
}

fn save(h: &mut Harness<'_, Option<App>>, name: &str) -> image::RgbaImage {
    let mut img = None;
    for attempt in 0..6 {
        match h.render() {
            Ok(i) => {
                img = Some(i);
                break;
            }
            Err(e) => {
                eprintln!("render attempt {attempt} failed: {e}");
                std::thread::sleep(Duration::from_millis(500));
                h.step();
            }
        }
    }
    let mut img = img.expect("render failed repeatedly");
    // The harness draws the UI inside an 8 px frame; crop it so the PNG matches the window.
    let (w, hh) = img.dimensions();
    if w > 16 && hh > 16 {
        img = image::imageops::crop_imm(&img, 8, 8, w - 16, hh - 16).to_image();
    }
    if std::env::var_os("RUDDER_WRITE_SCREENS").is_some() {
        let p = out_dir().join(name);
        std::fs::create_dir_all(out_dir()).ok();
        img.save(&p).expect("save png");
        println!("wrote {}", p.display());
    }
    img
}

/// Not a blank frame: there are many distinct colors.
fn assert_has_content(img: &image::RgbaImage) {
    let mut seen = std::collections::HashSet::new();
    for p in img.pixels().step_by(97) {
        seen.insert(p.0);
    }
    assert!(seen.len() > 20, "frame looks blank ({} colors)", seen.len());
}

fn connected(h: &mut Harness<'_, Option<App>>) {
    *h.state_mut() = Some(app_in(h));
    settle(h, "connection", |a| a.conn == Conn::Connected);
}

#[test]
fn overview() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    app(&mut h).set_view(View::Overview);
    settle(&mut h, "overview data", |a| {
        let nodes = builtin("nodes").unwrap();
        let pods = builtin("pods").unwrap();
        a.table(&nodes).is_some_and(|t| t.loaded)
            && a.table(&pods).is_some_and(|t| t.loaded)
            && a.metrics.usable()
    });
    let img = save(&mut h, "overview.png");
    assert_has_content(&img);
}

#[test]
fn pod_list_with_detail() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    let pods = builtin("pods").unwrap();
    app(&mut h).set_namespace(Some("shop".into()));
    app(&mut h).set_view(View::Kind(pods.clone()));
    settle(&mut h, "pods", |a| {
        a.table(&pods).is_some_and(|t| t.loaded && t.len() > 8) && a.metrics.usable()
    });
    app(&mut h).select(&pods, "shop/worker-6d5f7c9b8-k1x2");
    settle(&mut h, "events", |a| !a.detail.events.items.is_empty());
    let img = save(&mut h, "pods.png");
    assert_has_content(&img);
}

#[test]
fn logs_tab() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    let pods = builtin("pods").unwrap();
    app(&mut h).set_namespace(Some("shop".into()));
    app(&mut h).set_view(View::Kind(pods.clone()));
    settle(&mut h, "pods", |a| {
        a.table(&pods).is_some_and(|t| t.loaded && t.len() > 8)
    });
    app(&mut h).select(&pods, "shop/api-6d5f7c9b8-a1x2");
    app(&mut h).detail.tab = DetailTab::Logs;
    app(&mut h).open_logs(None, false, false);
    settle(&mut h, "log lines", |a| {
        a.detail.logs.as_ref().is_some_and(|l| l.buffer.len() >= 20)
    });
    let img = save(&mut h, "logs.png");
    assert_has_content(&img);
}

#[test]
fn yaml_edit_diff() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    let cms = builtin("configmaps").unwrap();
    app(&mut h).set_namespace(Some("shop".into()));
    app(&mut h).set_view(View::Kind(cms.clone()));
    settle(&mut h, "configmaps", |a| {
        a.table(&cms).is_some_and(|t| t.loaded && t.len() >= 2)
    });
    app(&mut h).select(&cms, "shop/api-config");
    app(&mut h).detail.tab = DetailTab::Yaml;
    h.run_steps(2);
    app(&mut h).begin_edit();
    let a = app(&mut h);
    a.detail.yaml.buffer = a
        .detail
        .yaml
        .buffer
        .replace("LOG_LEVEL: info", "LOG_LEVEL: debug");
    a.review_edit();
    assert!(a.detail.yaml.review, "{:?}", a.detail.yaml.error);
    h.run_steps(3);
    let img = save(&mut h, "yaml-diff.png");
    assert_has_content(&img);
}

#[test]
fn shell_terminal() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    let pods = builtin("pods").unwrap();
    app(&mut h).set_namespace(Some("shop".into()));
    app(&mut h).set_view(View::Kind(pods.clone()));
    settle(&mut h, "pods", |a| {
        a.table(&pods).is_some_and(|t| t.loaded && t.len() > 8)
    });
    app(&mut h).select(&pods, "shop/web-6d5f7c9b8-w1x2");
    let a = app(&mut h);
    // The fake API has no exec endpoint, so the screen is fed with a recorded session.
    let mut term = Terminal::new(24, 100);
    term.feed(
        b"\x1b[1;32mroot@web-6d5f7c9b8-w1x2\x1b[0m:\x1b[1;34m/app\x1b[0m# ls -la\r\n\
total 28\r\n\
drwxr-xr-x 1 root root 4096 Dec  1 09:14 \x1b[1;34m.\x1b[0m\r\n\
drwxr-xr-x 1 root root 4096 Dec  1 09:14 \x1b[1;34m..\x1b[0m\r\n\
-rwxr-xr-x 1 root root 9812 Nov 28 16:02 \x1b[1;32mserver\x1b[0m\r\n\
-rw-r--r-- 1 root root  412 Nov 28 16:02 config.yaml\r\n\
drwxr-xr-x 2 root root 4096 Nov 28 16:02 \x1b[1;34mstatic\x1b[0m\r\n\
\x1b[1;32mroot@web-6d5f7c9b8-w1x2\x1b[0m:\x1b[1;34m/app\x1b[0m# curl -s localhost:8080/healthz\r\n\
{\"status\":\"ok\",\"uptime\":\"3d4h\"}\r\n\
\x1b[1;32mroot@web-6d5f7c9b8-w1x2\x1b[0m:\x1b[1;34m/app\x1b[0m# ",
    );
    let handle = a.engine.detached_exec();
    a.detail.shell = Some(ShellView {
        handle,
        term,
        container: "web".into(),
        ended: None,
        size_sent: (24, 100),
    });
    a.detail.tab = DetailTab::Shell;
    h.run_steps(4);
    let img = save(&mut h, "shell.png");
    assert_has_content(&img);
}

#[test]
fn light_theme_renders() {
    let _gpu = gpu_lock();
    let mut h = harness();
    connected(&mut h);
    app(&mut h).toggle_theme();
    app(&mut h).set_view(View::Overview);
    settle(&mut h, "overview data", |a| {
        let nodes = builtin("nodes").unwrap();
        let pods = builtin("pods").unwrap();
        a.table(&nodes).is_some_and(|t| t.loaded)
            && a.table(&pods).is_some_and(|t| t.loaded)
            && a.metrics.usable()
    });
    let img = save(&mut h, "overview-light.png");
    assert_has_content(&img);
}
