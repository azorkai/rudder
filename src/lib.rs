//! rudder: a fast, lightweight native Kubernetes desktop GUI.
//!
//! The crate is a library plus a thin `main`, so the engine, the UI and the fake API server can
//! be driven from tests (headless screenshots, list/watch flows against a fake cluster).

pub mod app;
pub mod columns;
pub mod config;
pub mod demo;
pub mod engine;
pub mod errors;
pub mod fake;
pub mod icon;
pub mod kinds;
pub mod kubeconfig;
pub mod logbuf;
pub mod ops;
pub mod quantity;
pub mod store;
pub mod summary;
pub mod sysinfo;
pub mod term;
pub mod timefmt;
pub mod ui;
pub mod yamlutil;
