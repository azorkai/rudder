<p align="center">
  <img src="docs/art/banner.png" width="800" alt="rudder, a fast native Kubernetes desktop GUI in Rust: the cluster overview with nodes, failing pods and warnings">
</p>

# rudder

A fast, lightweight native Kubernetes desktop GUI written in Rust: an Electron-free Lens alternative (and Freelens alternative) that starts quickly, stays small in memory and ships as a single binary for Windows, macOS and Linux.

rudder reads your existing kubeconfig, watches your cluster live and lets you browse, inspect, edit and operate workloads without a browser engine, a web view or a background service. Everything is drawn natively with [egui](https://github.com/emilk/egui) and talks to the API server directly through [kube-rs](https://github.com/kube-rs/kube).

![Cluster overview](docs/screens/overview.png)

| Pods with live status | Logs |
| --- | --- |
| ![Pod list](docs/screens/pods.png) | ![Logs](docs/screens/logs.png) |

| YAML edit and diff | Terminal |
| --- | --- |
| ![YAML diff](docs/screens/yaml-diff.png) | ![Shell](docs/screens/shell.png) |

![Cluster overview, light theme](docs/screens/overview-light.png)

The screenshots are rendered headless from a realistic fake cluster that ships with rudder (`rudder --demo`), so you can try every screen without a cluster.

## Features

- **Contexts and namespaces.** Every context from `KUBECONFIG` (several files, as kubectl merges them) or `~/.kube/config`; switch with one click. All namespaces or a single one. Exec-plugin auth (EKS, GKE, AKS, OIDC helpers) works through kube-rs.
- **Live tables.** Pods, Deployments, StatefulSets, DaemonSets, ReplicaSets, Jobs, CronJobs, Services, Ingresses, ConfigMaps, Secrets, PVCs, PVs, Nodes, Namespaces and Events, all kept up to date by watch streams with backoff and relist.
- **CRDs.** Custom resources are discovered and shown in a generic table that uses the CRD's printer columns.
- **Fast triage.** Sort any column, filter as you type (`!word` excludes, `key=value` matches labels), kubectl-accurate pod status (`CrashLoopBackOff`, `ImagePullBackOff`, `OOMKilled`, `Terminating`, ...) with colors, restart counts and ages.
- **Detail panel.** Summary, conditions, events, labels, annotations, owner references (click to jump), related pods of a workload.
- **YAML.** View any object, edit it, review a line diff, then apply with server-side apply. The server's `resourceVersion` is kept, so a concurrent change is reported as a conflict instead of being overwritten.
- **Logs.** Container picker, follow, previous container, timestamps, search with match highlighting, a memory-capped ring buffer (50k lines / 16 MB), ANSI colors stripped.
- **Exec shell.** A real terminal (`vt100`) in the UI with window-size forwarding.
- **Port forwarding.** Start and stop forwards to pods or services, pick the local port or let rudder choose a free one, see the live list.
- **Actions.** Scale a Deployment or StatefulSet, rollout restart, delete (confirmed), cordon and uncordon nodes, trigger a Job from a CronJob.
- **Metrics.** CPU and memory columns appear when metrics-server is installed and stay hidden quietly when it is not.
- **Cluster overview.** Nodes, pod counts by phase, problem pods at a glance.
- **Keyboard first.** `/` focuses the filter, `j`/`k` move the selection, `Ctrl+K` opens a command palette, `?` lists the shortcuts. Light and dark themes.
- **Understandable errors.** A 403 from RBAC is explained per resource instead of dumping a raw status; an unreachable cluster or expired credentials get their own screen with a retry button.

## Install

Download the archive for your platform from the [releases page](https://github.com/azorkai/rudder/releases), unpack it and run `rudder` (`rudder.exe` on Windows). There is no installer and nothing else to install.

With a Rust toolchain:

```sh
cargo install --git https://github.com/azorkai/rudder
```

Try it without a cluster:

```sh
rudder --demo
```

## Build from source

Requires Rust 1.95 or newer.

```sh
git clone https://github.com/azorkai/rudder
cd rudder
cargo build --release
./target/release/rudder
```

On Linux you need the usual windowing libraries (`libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`, `libgl1-mesa-dev` on Debian and Ubuntu).

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests run the real engine and UI state against an in-process fake Kubernetes API (list, watch, logs, patch, RBAC errors, conflicts, metrics, CRDs), so they need no cluster and no network.

## Memory use compared with Electron-based tools

rudder has no Chromium, no Node.js and no bundled web runtime. The numbers below are the resident memory of each app after connecting to the same cluster and opening the pod list. Only measured values are listed; the rest are marked as such.

| App | Runtime | Working set after connecting | Binary / install size |
| --- | --- | --- | --- |
| rudder | Rust, native (egui) | to be measured | to be measured |
| Lens | Electron | to be measured | to be measured |
| Freelens | Electron | to be measured | to be measured |

To reproduce the measurement on Windows, run `scripts/measure.ps1` (it samples the working set and CPU of a process for a time window):

```powershell
.\scripts\measure.ps1 -Process rudder
.\scripts\measure.ps1 -Process Lens
```

rudder also shows its own working set in the status bar.

## rudder and k9s

[k9s](https://k9scli.io/) is an excellent terminal UI and the right tool when you live in a shell or on a jump host. rudder is for people who want a desktop window: mouse and keyboard, side-by-side detail panels, a diff view before applying YAML, a terminal and a log viewer in the same place, multiple contexts a click away. Both are native, fast and use your kubeconfig as it is. rudder does not replace `kubectl` either; it is meant to make the common inspect, debug and operate loop quicker.

## FAQ

**Does rudder change my kubeconfig?**
No. It only reads it. Context switching inside rudder is local to the app and is never written back, so a `kubectl` session in another terminal is not affected.

**Does it work with exec-plugin auth such as `aws eks get-token` or `gke-gcloud-auth-plugin`?**
Yes. Authentication is handled by kube-rs, which runs the plugin from the kubeconfig the way `kubectl` does.

**Are secrets shown on screen?**
Not by default. Secret values are masked everywhere (tables, detail, YAML) and revealed one value at a time on click. Revealed values are forgotten when you select another object.

**What happens when I edit YAML?**
rudder shows a line diff against the live object. Only after you confirm it sends a server-side apply with field manager `rudder`. If somebody else changed the object in the meantime the server answers with a conflict and your edit stays in the editor.

**Why do some columns say nothing for CPU and memory?**
Those come from metrics-server. If it is not installed or you are not allowed to read it, the columns are hidden instead of showing errors.

**Is this a replacement for Lens or Freelens?**
It covers the daily inspect, debug and operate workflows listed above with a much smaller footprint. It is not a plugin platform and does not try to be one.

**Which platforms are supported?**
Windows, macOS and Linux (X11 and Wayland), built and tested by CI on all three.

## Security

- rudder never writes to your kubeconfig and never sends it anywhere.
- All cluster traffic goes straight from your machine to the API server using the credentials in your kubeconfig. There is no telemetry and no update check.
- Secret values are masked by default and are not copied into logs.
- Destructive actions (delete, scale to zero, apply) always ask for confirmation first.
- Config (theme and last context) is the only thing rudder stores: a small JSON file in your user config directory.

Please report vulnerabilities privately through GitHub security advisories.

## Status and limitations

rudder is young. It has been developed against the Kubernetes API semantics with an in-process fake API server and has not yet been run against a broad range of real clusters, cloud providers or Kubernetes versions. Bug reports with the Kubernetes version and provider are very welcome. Helm releases, multi-cluster dashboards and plugins are out of scope for now.

## Disclaimer

rudder is an independent open source project. It is not affiliated with, endorsed by or sponsored by the Cloud Native Computing Foundation (CNCF), the Kubernetes project, Mirantis, Lens or Freelens. Kubernetes is a trademark of The Linux Foundation; Lens is a trademark of Mirantis, Inc.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
