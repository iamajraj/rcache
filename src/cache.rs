use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use lru::LruCache;
use parking_lot::RwLock;

pub type Bytes = Vec<u8>;

#[derive(Debug, Clone)]
pub struct Entry {
    pub value: Bytes,
    pub expires_at: Option<Instant>,
    pub created_at: Instant,
    pub version: u64,
}

impl Entry {
    pub fn new(value: Bytes) -> Self {
        Self {
            value,
            expires_at: None,
            created_at: Instant::now(),
            version: 1,
        }
    }

    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.expires_at = Some(Instant::now() + ttl);
        self
    }

    pub fn is_expired(&self) -> bool {
        match self.expires_at {
            Some(expires_at) => Instant::now() >= expires_at,
            None => false,
        }
    }

    pub fn ttl_remaining(&self) -> Option<Duration> {
        self.expires_at.map(|exp| {
            let now = Instant::now();
            if now >= exp {
                Duration::ZERO
            } else {
                exp - now
            }
        })
    }
}

pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub expired: u64,
    pub entries: usize,
    pub memory_bytes: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("Key not found")]
    NotFound,

    #[error("Type mismatch: expected {expected}, got {actual}")]
    TypeMismatch { expected: String, actual: String },

    #[error("Value too large: {0} bytes")]
    TooLarge(usize),

    #[error("Memory limit exceeded")]
    MemoryLimitExceeded,

    #[error("Invalid operation: {0}")]
    InvalidOperation(String),
}

pub type CacheResult<T> = Result<T, CacheError>;

pub struct CacheConfig {
    pub max_memory: usize,
    pub max_entries: usize,
    pub default_ttl: Option<Duration>,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_memory: 256 * 1024 * 1024,
            max_entries: 1_000_000,
            default_ttl: None,
        }
    }
}

pub struct Cache {
    data: DashMap<Bytes, Entry>,
    lru: Arc<RwLock<LruCache<Bytes, ()>>>,
    config: CacheConfig,
    stats: CacheStatsInner,
}

struct CacheStatsInner {
    hits: std::sync::atomic::AtomicU64,
    misses: std::sync::atomic::AtomicU64,
    evictions: std::sync::atomic::AtomicU64,
    expired: std::sync::atomic::AtomicU64,
    memory_bytes: std::sync::atomic::AtomicU64,
}

impl Default for CacheStatsInner {
    fn default() -> Self {
        Self {
            hits: std::sync::atomic::AtomicU64::new(0),
            misses: std::sync::atomic::AtomicU64::new(0),
            evictions: std::sync::atomic::AtomicU64::new(0),
            expired: std::sync::atomic::AtomicU64::new(0),
            memory_bytes: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

impl Cache {
    pub fn new(config: CacheConfig) -> Self {
        let lru = LruCache::new(std::num::NonZeroUsize::new(config.max_entries).unwrap());
        Self {
            data: DashMap::new(),
            lru: Arc::new(RwLock::new(lru)),
            config,
            stats: CacheStatsInner::default(),
        }
    }

    pub fn get(&self, key: &[u8]) -> CacheResult<Bytes> {
        let result = self.data.get(key);

        if let Some(entry) = result {
            if entry.is_expired() {
                self.data.remove(key);
                self.stats
                    .expired
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.stats
                    .misses
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Err(CacheError::NotFound);
            }

            {
                let mut lru = self.lru.write();
                lru.put(key.to_vec(), ());
            }

            self.stats
                .hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(entry.value.clone())
        } else {
            self.stats
                .misses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err(CacheError::NotFound)
        }
    }

    pub fn set(&self, key: Bytes, value: Bytes, ttl: Option<Duration>) -> CacheResult<()> {
        let entry_size = key.len() + value.len() + 64;

        if entry_size > self.config.max_memory {
            return Err(CacheError::TooLarge(entry_size));
        }

        self.evict_if_needed(entry_size);

        let mut entry = Entry::new(value.clone());
        if let Some(duration) = ttl.or(self.config.default_ttl) {
            entry = entry.with_ttl(duration);
        }

        let old_size = self
            .data
            .get(&key)
            .map(|e| e.value.len() + key.len() + 64)
            .unwrap_or(0);

        self.data.insert(key.clone(), entry);
        {
            let mut lru = self.lru.write();
            lru.put(key, ());
        }

        self.stats.memory_bytes.fetch_add(
            (entry_size - old_size) as u64,
            std::sync::atomic::Ordering::Relaxed,
        );

        Ok(())
    }

    pub fn set_nx(&self, key: Bytes, value: Bytes, ttl: Option<Duration>) -> CacheResult<bool> {
        if self.data.contains_key(&key) {
            return Ok(false);
        }
        self.set(key, value, ttl)?;
        Ok(true)
    }

    pub fn delete(&self, key: &[u8]) -> CacheResult<bool> {
        if let Some((k, entry)) = self.data.remove(key) {
            let size = k.len() + entry.value.len() + 64;
            self.stats
                .memory_bytes
                .fetch_sub(size as u64, std::sync::atomic::Ordering::Relaxed);
            {
                let mut lru = self.lru.write();
                lru.pop(&k);
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn exists(&self, key: &[u8]) -> bool {
        if let Some(entry) = self.data.get(key) {
            if entry.is_expired() {
                self.data.remove(key);
                false
            } else {
                true
            }
        } else {
            false
        }
    }

    pub fn incr(&self, key: &[u8], delta: i64) -> CacheResult<i64> {
        let entry = self.data.get(key);

        match entry {
            Some(e) if e.is_expired() => {
                drop(e);
                self.data.remove(key);
                Err(CacheError::NotFound)
            }
            Some(e) => {
                let current = std::str::from_utf8(&e.value)
                    .map_err(|_| CacheError::TypeMismatch {
                        expected: "integer".into(),
                        actual: "string".into(),
                    })?
                    .parse::<i64>()
                    .map_err(|_| CacheError::TypeMismatch {
                        expected: "integer".into(),
                        actual: "string".into(),
                    })?;

                let new_value = current + delta;
                let new_value_str = new_value.to_string();
                let new_bytes: Bytes = new_value_str.as_bytes().to_vec();

                let old_len = e.value.len();
                let new_len = new_bytes.len();

                self.stats.memory_bytes.fetch_add(
                    (new_len as i64 - old_len as i64) as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );

                drop(e);

                if let Some(mut entry_ref) = self.data.get_mut(key) {
                    entry_ref.value = new_bytes;
                    entry_ref.version += 1;
                }

                Ok(new_value)
            }
            None => Err(CacheError::NotFound),
        }
    }

    pub fn append(&self, key: &[u8], value: &[u8]) -> CacheResult<usize> {
        let entry = self.data.get(key);

        match entry {
            Some(e) if e.is_expired() => {
                drop(e);
                self.data.remove(key);
                Err(CacheError::NotFound)
            }
            Some(e) => {
                let mut new_value = e.value.clone();
                new_value.extend_from_slice(value);
                let new_len = new_value.len();

                self.stats
                    .memory_bytes
                    .fetch_add(value.len() as u64, std::sync::atomic::Ordering::Relaxed);

                drop(e);

                if let Some(mut entry_ref) = self.data.get_mut(key) {
                    entry_ref.value = new_value;
                    entry_ref.version += 1;
                }

                Ok(new_len)
            }
            None => Err(CacheError::NotFound),
        }
    }

    pub fn ttl(&self, key: &[u8]) -> CacheResult<Option<Duration>> {
        let entry = self.data.get(key);

        match entry {
            Some(e) if e.is_expired() => {
                self.data.remove(key);
                Err(CacheError::NotFound)
            }
            Some(e) => Ok(e.ttl_remaining()),
            None => Err(CacheError::NotFound),
        }
    }

    pub fn expire(&self, key: &[u8], ttl: Duration) -> CacheResult<bool> {
        let entry = self.data.get(key);

        match entry {
            Some(e) if e.is_expired() => {
                self.data.remove(key);
                Err(CacheError::NotFound)
            }
            Some(_) => {
                if let Some(mut entry_ref) = self.data.get_mut(key) {
                    entry_ref.expires_at = Some(Instant::now() + ttl);
                }
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub fn persist(&self, key: &[u8]) -> CacheResult<bool> {
        let entry = self.data.get(key);

        match entry {
            Some(e) if e.is_expired() => {
                self.data.remove(key);
                Err(CacheError::NotFound)
            }
            Some(_) => {
                if let Some(mut entry_ref) = self.data.get_mut(key) {
                    entry_ref.expires_at = None;
                }
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub fn mget(&self, keys: &[&[u8]]) -> Vec<Option<Bytes>> {
        keys.iter()
            .map(|k| {
                self.data.get(*k).and_then(|e| {
                    if e.is_expired() {
                        self.data.remove(*k);
                        self.stats
                            .expired
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        None
                    } else {
                        Some(e.value.clone())
                    }
                })
            })
            .collect()
    }

    pub fn mset(&self, pairs: &[(Bytes, Bytes)], ttl: Option<Duration>) -> CacheResult<()> {
        for (key, value) in pairs {
            self.set(key.clone(), value.clone(), ttl)?;
        }
        Ok(())
    }

    pub fn keys(&self, pattern: Option<&[u8]>) -> Vec<Bytes> {
        self.data
            .iter()
            .filter(|e| {
                if e.is_expired() {
                    false
                } else if let Some(p) = pattern {
                    matches_pattern(e.key(), p)
                } else {
                    true
                }
            })
            .map(|e| e.key().clone())
            .collect()
    }

    pub fn flush(&self) {
        let mut lru = self.lru.write();
        lru.clear();
        drop(lru);
        self.data.clear();
        self.stats
            .memory_bytes
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.stats.hits.load(std::sync::atomic::Ordering::Relaxed),
            misses: self.stats.misses.load(std::sync::atomic::Ordering::Relaxed),
            evictions: self
                .stats
                .evictions
                .load(std::sync::atomic::Ordering::Relaxed),
            expired: self
                .stats
                .expired
                .load(std::sync::atomic::Ordering::Relaxed),
            entries: self.data.len(),
            memory_bytes: self
                .stats
                .memory_bytes
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    fn evict_if_needed(&self, required: usize) {
        let current = self
            .stats
            .memory_bytes
            .load(std::sync::atomic::Ordering::Relaxed) as usize;

        if current + required > self.config.max_memory {
            let to_free = (current + required).saturating_sub(self.config.max_memory);
            self.evict_lru(to_free);
        }
    }

    fn evict_lru(&self, mut bytes_needed: usize) {
        let mut lru = self.lru.write();

        while bytes_needed > 0 {
            if let Some((key, _)) = lru.pop_lru() {
                if let Some((k, entry)) = self.data.remove(&key) {
                    let freed = k.len() + entry.value.len() + 64;
                    bytes_needed = bytes_needed.saturating_sub(freed);
                    self.stats
                        .memory_bytes
                        .fetch_sub(freed as u64, std::sync::atomic::Ordering::Relaxed);
                    self.stats
                        .evictions
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            } else {
                break;
            }
        }
    }

    pub fn cleanup_expired(&self) -> usize {
        let mut count: usize = 0;
        let expired_keys: Vec<Bytes> = self
            .data
            .iter()
            .filter(|e| e.is_expired())
            .map(|e| e.key().clone())
            .collect();

        for key in expired_keys {
            if let Some((k, entry)) = self.data.remove(&key) {
                let size = k.len() + entry.value.len() + 64;
                self.stats
                    .memory_bytes
                    .fetch_sub(size as u64, std::sync::atomic::Ordering::Relaxed);
                count += 1;
            }
        }

        self.stats
            .expired
            .fetch_add(count as u64, std::sync::atomic::Ordering::Relaxed);
        count
    }
}

fn matches_pattern(key: &[u8], pattern: &[u8]) -> bool {
    let key_str = std::str::from_utf8(key).unwrap_or("");
    let pattern_str = std::str::from_utf8(pattern).unwrap_or("");

    if pattern_str == "*" {
        return true;
    }

    let pattern_chars: Vec<char> = pattern_str.chars().collect();
    let key_chars: Vec<char> = key_str.chars().collect();

    fn match_helper(pattern: &[char], key: &[char]) -> bool {
        match (pattern.first(), key.first()) {
            (None, None) => true,
            (Some('*'), _) => {
                let pattern_rest = &pattern[1..];
                for i in 0..=key.len() {
                    if match_helper(pattern_rest, &key[i..]) {
                        return true;
                    }
                }
                false
            }
            (Some('?'), Some(_)) => match_helper(&pattern[1..], &key[1..]),
            (Some(p), Some(k)) if *p == *k => match_helper(&pattern[1..], &key[1..]),
            _ => false,
        }
    }

    match_helper(&pattern_chars, &key_chars)
}

impl Default for Cache {
    fn default() -> Self {
        Self::new(CacheConfig::default())
    }
}

impl Clone for Cache {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            lru: self.lru.clone(),
            config: CacheConfig {
                max_memory: self.config.max_memory,
                max_entries: self.config.max_entries,
                default_ttl: self.config.default_ttl,
            },
            stats: CacheStatsInner {
                hits: std::sync::atomic::AtomicU64::new(
                    self.stats.hits.load(std::sync::atomic::Ordering::Relaxed),
                ),
                misses: std::sync::atomic::AtomicU64::new(
                    self.stats.misses.load(std::sync::atomic::Ordering::Relaxed),
                ),
                evictions: std::sync::atomic::AtomicU64::new(
                    self.stats
                        .evictions
                        .load(std::sync::atomic::Ordering::Relaxed),
                ),
                expired: std::sync::atomic::AtomicU64::new(
                    self.stats
                        .expired
                        .load(std::sync::atomic::Ordering::Relaxed),
                ),
                memory_bytes: std::sync::atomic::AtomicU64::new(
                    self.stats
                        .memory_bytes
                        .load(std::sync::atomic::Ordering::Relaxed),
                ),
            },
        }
    }
}
