//! サーバ共有状態。プロジェクトごとのリプレイキャッシュを保持する。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::replay::ReplayCache;

pub type SharedState = Arc<AppState>;

pub struct AppState {
    /// .paint 探索のルート(canonicalize済み)
    pub root: PathBuf,
    /// プロジェクトid → リプレイキャッシュ。ハンドラはプロジェクト単位のロックを取る
    caches: Mutex<HashMap<String, Arc<Mutex<ReplayCache>>>>,
}

impl AppState {
    pub fn shared(root: PathBuf) -> SharedState {
        Arc::new(AppState {
            root,
            caches: Mutex::new(HashMap::new()),
        })
    }

    /// プロジェクトのキャッシュエントリを取得(無ければ空で作成)。
    pub fn cache_for(&self, id: &str) -> Arc<Mutex<ReplayCache>> {
        let mut caches = self.caches.lock().expect("cache map lock");
        caches
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(ReplayCache::empty())))
            .clone()
    }
}
