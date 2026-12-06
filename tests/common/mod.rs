//! Helperi comuni pentru testele API: embedder fals, mediu cu 3 poze colorate, apeluri prin router (fără rețea).
#![allow(dead_code)]

use pfh::embed::Result;
use axum::{body::Body, extract::ConnectInfo, http::Request, Router};
use http_body_util::BodyExt;
use image::{Rgb, RgbImage};
use pfh::config::Config;
use pfh::embed::Embed;
use pfh::server::{build_router, AppState};
use pfh::store::Store;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

pub const LOCAL: &str = "127.0.0.1:50000";
pub const LAN: &str = "192.168.1.9:50000";

/// Vector 3D = culoarea primului pixel normalizată; textul "red"/"green"/altceva -> axa respectivă.
pub struct Fake;

impl Embed for Fake {
    fn embed_text(&self, q: &str) -> Result<Vec<f32>> {
        Ok(match q {
            "red" => vec![1.0, 0.0, 0.0],
            "green" => vec![0.0, 1.0, 0.0],
            _ => vec![0.0, 0.0, 1.0],
        })
    }
    fn embed_video(&self, frames: &[RgbImage]) -> Result<Vec<f32>> {
        Ok(pfh::embed::mean_normalized(&self.embed_images(frames)?))
    }
    fn embed_images(&self, imgs: &[RgbImage]) -> Result<Vec<Vec<f32>>> {
        Ok(imgs
            .iter()
            .map(|im| {
                let p = im.get_pixel(0, 0);
                let v = [p[0] as f32, p[1] as f32, p[2] as f32];
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1.0);
                v.iter().map(|x| x / n).collect()
            })
            .collect())
    }
}

pub struct Env {
    pub _tmp: tempfile::TempDir,
    pub root: std::path::PathBuf,
    pub app: Router,
    pub state: AppState,
}

pub fn env_with(tweak: impl FnOnce(&mut Config)) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("poze");
    std::fs::create_dir_all(&root).unwrap();
    for (n, c) in [("rosu.png", [250, 5, 5]), ("verde.png", [5, 250, 5]), ("sub/albastru.png", [5, 5, 250])] {
        let p = root.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        RgbImage::from_pixel(64, 48, Rgb(c)).save(p).unwrap();
    }
    let mut cfg = Config::from_env();
    cfg.data_dir = tmp.path().join("data");
    cfg.batch_size = 2;
    cfg.prep_workers = 2;
    cfg.strict_local = true;
    cfg.lan_access = false;
    cfg.allowed_hosts = vec![];
    cfg.access_password = String::new();
    tweak(&mut cfg);
    let cfg = Arc::new(cfg);
    cfg.ensure_dirs().unwrap();
    cfg.set_folders(&[root.to_string_lossy().into_owned()]).unwrap();
    let store = Arc::new(Store::open(cfg.clone()).unwrap());
    let state = AppState::new(cfg, store, Arc::new(Fake));
    let app = build_router(state.clone());
    Env { _tmp: tmp, root, app, state }
}

pub fn env() -> Env {
    env_with(|_| {})
}

pub struct Resp {
    pub status: u16,
    pub headers: axum::http::HeaderMap,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| panic!("nu e JSON: {}", String::from_utf8_lossy(&self.body)))
    }
    pub fn detail(&self) -> String {
        self.json()["detail"].as_str().unwrap_or("").to_string()
    }
}

pub async fn call(app: &Router, method: &str, uri: &str, peer: &str, headers: &[(&str, &str)], body: Option<Value>) -> Resp {
    let host = if peer == LOCAL { "127.0.0.1:8000" } else { "192.168.1.5:8000" };
    let mut b = Request::builder().method(method).uri(uri).header("host", host);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let mut req = match body {
        Some(j) => b.header("content-type", "application/json").body(Body::from(j.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    req.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer.parse().unwrap()));
    let r = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = r.into_parts();
    Resp { status: parts.status.as_u16(), headers: parts.headers, body: body.collect().await.unwrap().to_bytes().to_vec() }
}

pub async fn call_raw(app: &Router, method: &str, uri: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Resp {
    let mut b = Request::builder().method(method).uri(uri).header("host", "127.0.0.1:8000").header("x-pfh", "1");
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let mut req = b.body(Body::from(body)).unwrap();
    req.extensions_mut().insert(ConnectInfo::<SocketAddr>(LOCAL.parse().unwrap()));
    let r = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = r.into_parts();
    Resp { status: parts.status.as_u16(), headers: parts.headers, body: body.collect().await.unwrap().to_bytes().to_vec() }
}

pub async fn get(e: &Env, uri: &str) -> Resp {
    call(&e.app, "GET", uri, LOCAL, &[], None).await
}
pub async fn post(e: &Env, uri: &str, body: Option<Value>) -> Resp {
    call(&e.app, "POST", uri, LOCAL, &[("x-pfh", "1")], body).await
}
pub async fn patch(e: &Env, uri: &str, body: Value) -> Resp {
    call(&e.app, "PATCH", uri, LOCAL, &[("x-pfh", "1")], Some(body)).await
}
pub async fn delete(e: &Env, uri: &str) -> Resp {
    call(&e.app, "DELETE", uri, LOCAL, &[("x-pfh", "1")], None).await
}

pub fn index_all(e: &Env) {
    let st = e.state.indexer.run_blocking();
    assert_eq!((st.error.clone(), st.done), (None, 3), "{st:?}");
}

pub async fn id_of(e: &Env, q: &str) -> i64 {
    get(e, &format!("/api/search?q={q}&k=1")).await.json()["results"][0]["id"].as_i64().unwrap()
}
