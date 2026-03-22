# rcache - High-Performance Cache Server

A blazing-fast, production-ready in-memory cache server with Redis-compatible protocol written in Rust.

## Features

- **Redis-Compatible Protocol**: Use any Redis client or the included CLI
- **High Performance**: Async I/O with Tokio, lock-free reads with DashMap
- **LRU Eviction**: Automatic eviction when memory limit is reached
- **TTL Support**: Expire keys automatically
- **Atomic Operations**: INCR, DECR, APPEND
- **Bulk Operations**: MGET, MSET
- **Memory Management**: Configurable memory limits
- **Statistics**: Real-time stats on hits, misses, evictions

## Installation

```bash
cd rcache
cargo build --release
```

Binaries:
- `target/release/rcache` - Server
- `target/release/rcache-cli` - CLI client

## Quick Start

```bash
# Start server (default port 6379)
./target/release/rcache

# Start with custom options
./target/release/rcache --bind 0.0.0.0:6380 --max-memory 512

# Use CLI
./target/release/rcache-cli ping
./target/release/rcache-cli set mykey "hello world"
./target/release/rcache-cli get mykey
```

## Server Options

| Flag | Default | Description |
|------|---------|-------------|
| `--bind` | 0.0.0.0:6379 | Bind address |
| `-m, --max-memory` | 256 | Max memory in MB |
| `-e, --max-entries` | 1000000 | Max number of entries |
| `--log-level` | info | Log level (trace/debug/info/warn/error) |

## CLI Commands

### Basic Operations

```bash
rcache-cli set <key> <value> [--ttl <seconds>]
rcache-cli get <key>
rcache-cli del <key> [key2...]
rcache-cli exists <key> [key2...]
```

### Numeric Operations

```bash
rcache-cli incr <key>
rcache-cli decr <key>
```

### TTL Operations

```bash
rcache-cli expire <key> <seconds>
rcache-cli ttl <key>
rcache-cli persist <key>
```

### Bulk Operations

```bash
rcache-cli mget <key1> <key2> ...
rcache-cli mset <key1> <val1> <key2> <val2> ...
```

### Utility

```bash
rcache-cli keys <pattern>
rcache-cli dbsize
rcache-cli info
rcache-cli flushdb
rcache-cli ping
```

## Supported Commands

| Command | Description |
|---------|-------------|
| GET | Get value by key |
| SET | Set key-value with optional TTL (EX, PX, NX, XX) |
| SETNX | Set if not exists |
| DEL | Delete keys |
| EXISTS | Check if keys exist |
| INCR | Increment value |
| INCRBY | Increment by amount |
| DECR | Decrement value |
| DECRBY | Decrement by amount |
| APPEND | Append to value |
| STRLEN | Get value length |
| MGET | Get multiple values |
| MSET | Set multiple values |
| TTL | Get remaining TTL in seconds |
| PTTL | Get remaining TTL in milliseconds |
| EXPIRE | Set TTL in seconds |
| PEXPIRE | Set TTL in milliseconds |
| PERSIST | Remove TTL |
| KEYS | List keys matching pattern |
| DBSIZE | Get number of keys |
| FLUSHDB | Clear all keys |
| INFO | Get server statistics |
| PING | Test connection |
| ECHO | Echo message |

## Performance

- **Lock-free reads**: DashMap enables concurrent reads without blocking
- **Async I/O**: Tokio handles thousands of concurrent connections
- **LRU eviction**: O(1) eviction using LruCache
- **Memory efficient**: Entries stored with minimal overhead

## Architecture

```
src/
├── main.rs      # Server entry point
├── cli.rs       # CLI client
├── cache.rs     # Core cache implementation
├── command.rs   # Command execution
├── protocol.rs  # RESP protocol codec
├── server.rs    # TCP server
└── cli_protocol.rs  # Protocol for CLI
```

## Protocol

Uses RESP (REdis Serialization Protocol):

- Simple Strings: `+OK\r\n`
- Errors: `-ERR message\r\n`
- Integers: `:42\r\n`
- Bulk Strings: `$5\r\nhello\r\n`
- Arrays: `*2\r\n$3\r\nfoo\r\n$3\r\nbar\r\n`

## Integration

Any Redis client can connect to rcache:

```python
import redis
r = redis.Redis(host='localhost', port=6379)
r.set('key', 'value')
print(r.get('key'))
```

```javascript
const redis = require('redis');
const client = redis.createClient({ url: 'redis://localhost:6379' });
await client.connect();
await client.set('key', 'value');
const value = await client.get('key');
```

## Lessons Learned

### Concurrency Patterns
- **DashMap deadlock**: Holding a read reference while trying to get a mutable reference causes deadlock. Always drop read references before acquiring write access.
- **Arc for sharing**: Use `Arc<Cache>` to share cache across async tasks safely.
- **Atomic stats**: Use `AtomicU64` for statistics to avoid locking overhead.

### Async I/O
- **Tokio**: The de-facto standard for async Rust. Use `AsyncReadExt` and `AsyncWriteExt` for TCP.
- **Buffering**: Use `BytesMut` for efficient buffer management with zero-copy reads.

### Protocol Design
- **RESP**: Redis protocol is simple, human-readable, and well-supported.
- **Cursor parsing**: Use `Cursor` to track position when parsing binary protocols.
- **Incomplete reads**: Return `Ok(None)` on `UnexpectedEof` to signal need for more data.

### Memory Management
- **LRU eviction**: Combine DashMap with LruCache for automatic eviction.
- **TTL cleanup**: Background task periodically scans and removes expired keys.
- **Memory tracking**: Track bytes used with atomic counters for eviction decisions.

## Author

**Muhammad Raj | [@iamajraj](https://github.com/iamajraj)**

## License

MIT