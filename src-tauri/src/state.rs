//! アプリ全体の状態

use std::collections::HashMap;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};

use handrail_core::mask::Masker;

use crate::api::Api;
use crate::log_store::LogStore;
use crate::pty::PtySession;
use crate::queue::Queue;
use crate::settings::{self, SettingsStore};

pub struct AppState {
    pub ptys: Mutex<HashMap<u32, Arc<PtySession>>>,
    pub next_pty: AtomicU32,
    pub settings: SettingsStore,
    pub logs: LogStore,
    pub api: Arc<Api>,
    pub queue: Arc<Queue>,
    pub masker: Mutex<Masker>,
}

impl AppState {
    pub fn new() -> Result<Self, String> {
        let s = settings::load();
        let data = settings::data_dir();
        let logs = LogStore::open(s.log_dir(), &data.join("index.sqlite"))?;
        let masker =
            Masker::new(&[], &s.mask_patterns).unwrap_or_else(|_| Masker::new(&[], &[]).unwrap());
        Ok(Self {
            ptys: Mutex::new(HashMap::new()),
            next_pty: AtomicU32::new(1),
            api: Arc::new(Api::new(&s.server_url)),
            settings: SettingsStore(Mutex::new(s)),
            logs,
            queue: Arc::new(Queue::new(data.join("queue"))),
            masker: Mutex::new(masker),
        })
    }
}
