use crate::cache::{Bytes, Cache, CacheError, CacheResult};
use crate::protocol::Value;
use std::time::Duration;

pub struct Command {
    pub name: String,
    pub args: Vec<Vec<u8>>,
}

impl Command {
    pub fn new(name: String, args: Vec<Vec<u8>>) -> Self {
        Self { name, args }
    }

    pub fn from_value(value: Value) -> Option<Self> {
        match value {
            Value::Array(Some(items)) if !items.is_empty() => {
                let name = match &items[0] {
                    Value::BulkString(Some(bytes)) => String::from_utf8_lossy(bytes).to_uppercase(),
                    Value::SimpleString(s) => s.to_uppercase(),
                    _ => return None,
                };

                let args = items[1..]
                    .iter()
                    .filter_map(|v| match v {
                        Value::BulkString(Some(bytes)) => Some(bytes.clone()),
                        Value::SimpleString(s) => Some(s.as_bytes().to_vec()),
                        _ => None,
                    })
                    .collect();

                Some(Self { name, args })
            }
            _ => None,
        }
    }

    pub fn arg_str(&self, index: usize) -> Option<&str> {
        self.args
            .get(index)
            .and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn arg_bytes(&self, index: usize) -> Option<&[u8]> {
        self.args.get(index).map(|b| b.as_slice())
    }

    pub fn arg_i64(&self, index: usize) -> Option<i64> {
        self.arg_str(index).and_then(|s| s.parse().ok())
    }
}

pub fn execute(cache: &Cache, cmd: Command) -> Value {
    let result = match cmd.name.as_str() {
        "GET" => cmd_get(cache, &cmd),
        "SET" => cmd_set(cache, &cmd),
        "SETNX" => cmd_setnx(cache, &cmd),
        "DEL" | "UNLINK" => cmd_del(cache, &cmd),
        "EXISTS" => cmd_exists(cache, &cmd),
        "INCR" => cmd_incr(cache, &cmd),
        "INCRBY" => cmd_incrby(cache, &cmd),
        "DECR" => cmd_decr(cache, &cmd),
        "DECRBY" => cmd_decrby(cache, &cmd),
        "APPEND" => cmd_append(cache, &cmd),
        "STRLEN" => cmd_strlen(cache, &cmd),
        "MGET" => cmd_mget(cache, &cmd),
        "MSET" => cmd_mset(cache, &cmd),
        "TTL" => cmd_ttl(cache, &cmd),
        "PTTL" => cmd_pttl(cache, &cmd),
        "EXPIRE" => cmd_expire(cache, &cmd),
        "PEXPIRE" => cmd_pexpire(cache, &cmd),
        "PERSIST" => cmd_persist(cache, &cmd),
        "KEYS" => cmd_keys(cache, &cmd),
        "FLUSHDB" | "FLUSHALL" => cmd_flush(cache, &cmd),
        "DBSIZE" => cmd_dbsize(cache, &cmd),
        "PING" => return Value::simple("PONG"),
        "ECHO" => return cmd_echo(&cmd),
        "INFO" => cmd_info(cache, &cmd),
        "QUIT" => return Value::simple("BYE"),
        "COMMAND" => return Value::ok(),
        _ => return Value::error(&format!("unknown command '{}'", cmd.name)),
    };

    match result {
        Ok(value) => value,
        Err(CacheError::NotFound) => Value::null(),
        Err(e) => Value::error(&e.to_string()),
    }
}

fn cmd_get(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("GET requires a key".into()))?;

    let bytes = cache.get(key)?;
    Ok(Value::bulk(bytes))
}

fn cmd_set(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("SET requires a key".into()))?;
    let value = cmd
        .arg_bytes(1)
        .ok_or_else(|| CacheError::InvalidOperation("SET requires a value".into()))?;

    let mut ttl = None;
    let mut nx = false;
    let mut xx = false;

    let mut i = 2;
    while i < cmd.args.len() {
        let opt = cmd.arg_str(i).map(|s| s.to_uppercase());
        match opt.as_deref() {
            Some("EX") => {
                let secs = cmd
                    .arg_i64(i + 1)
                    .ok_or_else(|| CacheError::InvalidOperation("EX requires seconds".into()))?;
                if secs > 0 {
                    ttl = Some(Duration::from_secs(secs as u64));
                }
                i += 2;
            }
            Some("PX") => {
                let ms = cmd.arg_i64(i + 1).ok_or_else(|| {
                    CacheError::InvalidOperation("PX requires milliseconds".into())
                })?;
                if ms > 0 {
                    ttl = Some(Duration::from_millis(ms as u64));
                }
                i += 2;
            }
            Some("NX") => {
                nx = true;
                i += 1;
            }
            Some("XX") => {
                xx = true;
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    let key: Bytes = key.to_vec().into();
    let value: Bytes = value.to_vec().into();

    if nx {
        if cache.set_nx(key, value, ttl)? {
            Ok(Value::ok())
        } else {
            Ok(Value::null())
        }
    } else if xx {
        if cache.exists(&key) {
            cache.set(key, value, ttl)?;
            Ok(Value::ok())
        } else {
            Ok(Value::null())
        }
    } else {
        cache.set(key, value, ttl)?;
        Ok(Value::ok())
    }
}

fn cmd_setnx(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("SETNX requires a key".into()))?;
    let value = cmd
        .arg_bytes(1)
        .ok_or_else(|| CacheError::InvalidOperation("SETNX requires a value".into()))?;

    let key: Bytes = key.to_vec().into();
    let value: Bytes = value.to_vec().into();

    Ok(Value::integer(if cache.set_nx(key, value, None)? {
        1
    } else {
        0
    }))
}

fn cmd_del(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let mut count = 0;
    for i in 0..cmd.args.len() {
        if let Some(key) = cmd.arg_bytes(i) {
            if cache.delete(key)? {
                count += 1;
            }
        }
    }
    Ok(Value::integer(count))
}

fn cmd_exists(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let mut count = 0;
    for i in 0..cmd.args.len() {
        if let Some(key) = cmd.arg_bytes(i) {
            if cache.exists(key) {
                count += 1;
            }
        }
    }
    Ok(Value::integer(count))
}

fn cmd_incr(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("INCR requires a key".into()))?;
    let result = cache.incr(key, 1)?;
    Ok(Value::integer(result))
}

fn cmd_incrby(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("INCRBY requires a key".into()))?;
    let delta = cmd
        .arg_i64(1)
        .ok_or_else(|| CacheError::InvalidOperation("INCRBY requires a delta".into()))?;
    let result = cache.incr(key, delta)?;
    Ok(Value::integer(result))
}

fn cmd_decr(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("DECR requires a key".into()))?;
    let result = cache.incr(key, -1)?;
    Ok(Value::integer(result))
}

fn cmd_decrby(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("DECRBY requires a key".into()))?;
    let delta = cmd
        .arg_i64(1)
        .ok_or_else(|| CacheError::InvalidOperation("DECRBY requires a delta".into()))?;
    let result = cache.incr(key, -delta)?;
    Ok(Value::integer(result))
}

fn cmd_append(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("APPEND requires a key".into()))?;
    let value = cmd
        .arg_bytes(1)
        .ok_or_else(|| CacheError::InvalidOperation("APPEND requires a value".into()))?;
    let len = cache.append(key, value)?;
    Ok(Value::integer(len as i64))
}

fn cmd_strlen(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("STRLEN requires a key".into()))?;
    let bytes = cache.get(key)?;
    Ok(Value::integer(bytes.len() as i64))
}

fn cmd_mget(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let keys: Vec<&[u8]> = (0..cmd.args.len())
        .filter_map(|i| cmd.arg_bytes(i))
        .collect();

    let results = cache.mget(&keys);
    let values: Vec<Value> = results
        .into_iter()
        .map(|opt| match opt {
            Some(bytes) => Value::bulk(bytes.to_vec()),
            None => Value::null(),
        })
        .collect();

    Ok(Value::array(values))
}

fn cmd_mset(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    if cmd.args.len() % 2 != 0 {
        return Err(CacheError::InvalidOperation(
            "MSET requires an even number of arguments".into(),
        ));
    }

    let pairs: Vec<(Bytes, Bytes)> = (0..cmd.args.len())
        .step_by(2)
        .filter_map(|i| {
            let key = cmd.arg_bytes(i)?;
            let value = cmd.arg_bytes(i + 1)?;
            Some((key.to_vec().into(), value.to_vec().into()))
        })
        .collect();

    cache.mset(&pairs, None)?;
    Ok(Value::ok())
}

fn cmd_ttl(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("TTL requires a key".into()))?;

    match cache.ttl(key)? {
        Some(duration) => Ok(Value::integer(duration.as_secs() as i64)),
        None => Ok(Value::integer(-1)),
    }
}

fn cmd_pttl(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("PTTL requires a key".into()))?;

    match cache.ttl(key)? {
        Some(duration) => Ok(Value::integer(duration.as_millis() as i64)),
        None => Ok(Value::integer(-1)),
    }
}

fn cmd_expire(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("EXPIRE requires a key".into()))?;
    let secs = cmd
        .arg_i64(1)
        .ok_or_else(|| CacheError::InvalidOperation("EXPIRE requires seconds".into()))?;

    let result = cache.expire(key, Duration::from_secs(secs as u64))?;
    Ok(Value::integer(if result { 1 } else { 0 }))
}

fn cmd_pexpire(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("PEXPIRE requires a key".into()))?;
    let ms = cmd
        .arg_i64(1)
        .ok_or_else(|| CacheError::InvalidOperation("PEXPIRE requires milliseconds".into()))?;

    let result = cache.expire(key, Duration::from_millis(ms as u64))?;
    Ok(Value::integer(if result { 1 } else { 0 }))
}

fn cmd_persist(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let key = cmd
        .arg_bytes(0)
        .ok_or_else(|| CacheError::InvalidOperation("PERSIST requires a key".into()))?;

    let result = cache.persist(key)?;
    Ok(Value::integer(if result { 1 } else { 0 }))
}

fn cmd_keys(cache: &Cache, cmd: &Command) -> CacheResult<Value> {
    let pattern = cmd.arg_bytes(0);
    let keys = cache.keys(pattern);

    let values: Vec<Value> = keys.into_iter().map(|k| Value::bulk(k.to_vec())).collect();

    Ok(Value::array(values))
}

fn cmd_flush(cache: &Cache, _cmd: &Command) -> CacheResult<Value> {
    cache.flush();
    Ok(Value::ok())
}

fn cmd_dbsize(cache: &Cache, _cmd: &Command) -> CacheResult<Value> {
    Ok(Value::integer(cache.len() as i64))
}

fn cmd_echo(cmd: &Command) -> Value {
    match cmd.arg_bytes(0) {
        Some(bytes) => Value::bulk(bytes.to_vec()),
        None => Value::null(),
    }
}

fn cmd_info(cache: &Cache, _cmd: &Command) -> CacheResult<Value> {
    let stats = cache.stats();
    let info = format!(
        "# Stats\n\
         hits:{}\n\
         misses:{}\n\
         evictions:{}\n\
         expired:{}\n\
         keys:{}\n\
         memory_bytes:{}\n",
        stats.hits, stats.misses, stats.evictions, stats.expired, stats.entries, stats.memory_bytes,
    );
    Ok(Value::bulk_str(&info))
}
