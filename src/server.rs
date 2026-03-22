use std::sync::Arc;
use std::time::Duration;

use bytes::BytesMut;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::interval;
use tracing::{debug, info, instrument, warn};

use crate::cache::Cache;
use crate::command::{execute, Command};
use crate::protocol::{Codec, Value};

pub struct Server {
    cache: Arc<Cache>,
    addr: String,
}

impl Server {
    pub fn new(cache: Cache, addr: String) -> Self {
        Self {
            cache: Arc::new(cache),
            addr,
        }
    }

    pub async fn run(&self) -> std::io::Result<()> {
        let listener = TcpListener::bind(&self.addr).await?;
        info!("Server listening on {}", self.addr);

        let cleanup_cache = self.cache.clone();
        tokio::spawn(async move {
            let mut ticker = interval(Duration::from_secs(60));
            loop {
                ticker.tick().await;
                let expired = cleanup_cache.cleanup_expired();
                if expired > 0 {
                    debug!("Cleaned up {} expired keys", expired);
                }
            }
        });

        loop {
            let (socket, peer) = listener.accept().await?;
            let cache = self.cache.clone();

            tokio::spawn(async move {
                debug!("New connection from {}", peer);
                if let Err(e) = handle_connection(socket, cache).await {
                    if e.kind() != std::io::ErrorKind::ConnectionReset 
                        && e.kind() != std::io::ErrorKind::BrokenPipe {
                        warn!("Connection error from {}: {}", peer, e);
                    }
                }
                debug!("Connection closed from {}", peer);
            });
        }
    }
}

#[instrument(skip(socket, cache))]
async fn handle_connection(
    mut socket: TcpStream,
    cache: Arc<Cache>,
) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut buffer = BytesMut::with_capacity(8 * 1024);
    let mut response = BytesMut::with_capacity(8 * 1024);

    loop {
        let mut read_buf = [0u8; 8192];
        let n = socket.read(&mut read_buf).await?;
        
        if n == 0 {
            return Ok(());
        }

        buffer.extend_from_slice(&read_buf[..n]);

        while let Some(value) = Codec::decode(&mut buffer)? {
            response.clear();

            match Command::from_value(value) {
                Some(cmd) => {
                    debug!("Command: {}", cmd.name);
                    
                    let reply = execute(&cache, cmd);
                    Codec::encode(&reply, &mut response);
                }
                None => {
                    let reply = Value::error("Invalid command format");
                    Codec::encode(&reply, &mut response);
                }
            }

            socket.write_all(&response).await?;
        }
    }
}

pub async fn run_server(addr: &str, max_memory: usize, max_entries: usize) -> std::io::Result<()> {
    let config = crate::cache::CacheConfig {
        max_memory,
        max_entries,
        default_ttl: None,
    };
    
    let cache = Cache::new(config);
    let server = Server::new(cache, addr.to_string());
    
    server.run().await
}