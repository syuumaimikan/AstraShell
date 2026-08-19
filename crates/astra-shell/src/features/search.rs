//! Filename index and search.
//!
//! Phase 5 scope: a directory walk into an in-memory index. The index lives
//! behind `Arc<RwLock<..>>` and is only ever built on a worker thread, so the
//! UI thread reads a snapshot and never blocks. Swapping this for an NTFS USN
//! journal reader later means replacing `index_roots` alone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::Result;
use astra_core::config::FileSearchConfig;
use astra_core::{Config, Module, ModuleId};
use parking_lot::RwLock;

use crate::fuzzy;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Default)]
struct Index {
    entries: Vec<Entry>,
}

pub struct FileSearch {
    running: bool,
    config: FileSearchConfig,
    index: Arc<RwLock<Index>>,
    indexing: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    indexed: Arc<AtomicUsize>,
}

impl FileSearch {
    pub fn new(config: &Config) -> Self {
        Self {
            running: false,
            config: config.file_search.clone(),
            index: Arc::new(RwLock::new(Index::default())),
            indexing: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            indexed: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn is_indexing(&self) -> bool {
        self.indexing.load(Ordering::Relaxed)
    }

    pub fn indexed_count(&self) -> usize {
        self.indexed.load(Ordering::Relaxed)
    }

    /// Best `limit` matches for `query`, ranked by fuzzy score.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Entry> {
        if query.is_empty() {
            return Vec::new();
        }
        let index = self.index.read();

        let mut hits: Vec<(i32, &Entry)> = index
            .entries
            .iter()
            .filter_map(|entry| Some((fuzzy::score(query, &entry.name)?, entry)))
            .collect();

        hits.sort_by(|a, b| b.0.cmp(&a.0));
        hits.into_iter().take(limit).map(|(_, entry)| entry.clone()).collect()
    }

    /// Kick off a full re-index on a worker thread.
    pub fn reindex(&self) {
        if self.indexing.swap(true, Ordering::SeqCst) {
            return; // already running
        }
        self.cancel.store(false, Ordering::SeqCst);

        let roots = self.roots();
        let ignore = self.config.ignore.clone();
        let max = self.config.max_entries;
        let index = Arc::clone(&self.index);
        let indexing = Arc::clone(&self.indexing);
        let cancel = Arc::clone(&self.cancel);
        let indexed = Arc::clone(&self.indexed);

        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let mut entries = Vec::new();
            for root in roots {
                index_roots(&root, &ignore, max, &cancel, &mut entries);
            }
            let count = entries.len();
            index.write().entries = entries;
            indexed.store(count, Ordering::Relaxed);
            indexing.store(false, Ordering::SeqCst);
            tracing::info!(count, elapsed_ms = started.elapsed().as_millis(), "index built");
        });
    }

    fn roots(&self) -> Vec<PathBuf> {
        if !self.config.roots.is_empty() {
            return self.config.roots.iter().map(PathBuf::from).collect();
        }
        std::env::var_os("USERPROFILE").map(PathBuf::from).into_iter().collect()
    }
}

/// Iterative walk, so deep trees cannot blow the stack.
fn index_roots(
    root: &Path,
    ignore: &[String],
    max: usize,
    cancel: &AtomicBool,
    out: &mut Vec<Entry>,
) {
    let mut queue = vec![root.to_path_buf()];

    while let Some(dir) = queue.pop() {
        if out.len() >= max || cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(read) = std::fs::read_dir(&dir) else { continue };

        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if ignore.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
                continue;
            }
            let is_dir = item.file_type().is_ok_and(|t| t.is_dir());
            if is_dir {
                queue.push(item.path());
            }
            out.push(Entry { name, path: item.path(), is_dir });
        }
    }
}

impl Module for FileSearch {
    fn id(&self) -> ModuleId {
        ModuleId::FileSearch
    }

    fn start(&mut self, config: &Config) -> Result<()> {
        self.config = config.file_search.clone();
        self.running = true;
        self.reindex();
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.cancel.store(true, Ordering::SeqCst);
        self.index.write().entries.clear();
        self.indexed.store(0, Ordering::Relaxed);
        self.running = false;
        Ok(())
    }

    fn reload(&mut self, config: &Config) -> Result<()> {
        self.config = config.file_search.clone();
        if self.running {
            self.reindex();
        }
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.running
    }
}
