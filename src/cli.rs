use clap::{Parser, Subcommand};
use std::io::{self, BufRead, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

mod cli_protocol;

use cli_protocol::{Codec, Value};

#[derive(Parser)]
#[command(name = "rcache-cli")]
#[command(about = "Command-line client for rcache", long_about = None)]
#[command(version)]
struct Cli {
    #[arg(short, long, default_value = "127.0.0.1:6379")]
    host: String,

    #[command(subcommand)]
    command: Option<Commands>,

    #[arg(short, long, default_value = "5000")]
    timeout: u64,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "Get a value")]
    Get { key: String },

    #[command(about = "Set a value")]
    Set {
        key: String,
        value: String,
        #[arg(short, long)]
        ttl: Option<u64>,
    },

    #[command(about = "Delete keys")]
    Del { keys: Vec<String> },

    #[command(about = "Check if keys exist")]
    Exists { keys: Vec<String> },

    #[command(about = "Increment a value")]
    Incr { key: String },

    #[command(about = "Decrement a value")]
    Decr { key: String },

    #[command(about = "Set TTL on a key")]
    Expire { key: String, seconds: u64 },

    #[command(about = "Get TTL of a key")]
    Ttl { key: String },

    #[command(about = "Remove TTL from a key")]
    Persist { key: String },

    #[command(about = "Find keys matching pattern")]
    Keys { pattern: String },

    #[command(about = "Get multiple values")]
    Mget { keys: Vec<String> },

    #[command(about = "Set multiple values")]
    Mset { pairs: Vec<String> },

    #[command(about = "Flush all keys")]
    Flushdb,

    #[command(about = "Get database size")]
    Dbsize,

    #[command(about = "Get server info")]
    Info,

    #[command(about = "Ping server")]
    Ping,
}

fn main() -> io::Result<()> {
    let cli = Cli::parse();

    let addr = cli
        .host
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid host address"))?;

    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(cli.timeout))?;
    stream.set_nodelay(true)?;

    match cli.command {
        Some(cmd) => {
            let value = build_command(&cmd);
            send_and_receive(&mut stream, &value)?;
        }
        None => {
            interactive_mode(&mut stream)?;
        }
    }

    Ok(())
}

fn build_command(cmd: &Commands) -> Value {
    match cmd {
        Commands::Get { key } => Value::array(vec![Value::bulk_str("GET"), Value::bulk_str(key)]),
        Commands::Set { key, value, ttl } => {
            let mut args = vec![
                Value::bulk_str("SET"),
                Value::bulk_str(key),
                Value::bulk_str(value),
            ];
            if let Some(t) = ttl {
                args.push(Value::bulk_str("EX"));
                args.push(Value::bulk_str(&t.to_string()));
            }
            Value::array(args)
        }
        Commands::Del { keys } => {
            let mut args = vec![Value::bulk_str("DEL")];
            args.extend(keys.iter().map(|k| Value::bulk_str(k)));
            Value::array(args)
        }
        Commands::Exists { keys } => {
            let mut args = vec![Value::bulk_str("EXISTS")];
            args.extend(keys.iter().map(|k| Value::bulk_str(k)));
            Value::array(args)
        }
        Commands::Incr { key } => Value::array(vec![Value::bulk_str("INCR"), Value::bulk_str(key)]),
        Commands::Decr { key } => Value::array(vec![Value::bulk_str("DECR"), Value::bulk_str(key)]),
        Commands::Expire { key, seconds } => Value::array(vec![
            Value::bulk_str("EXPIRE"),
            Value::bulk_str(key),
            Value::bulk_str(&seconds.to_string()),
        ]),
        Commands::Ttl { key } => Value::array(vec![Value::bulk_str("TTL"), Value::bulk_str(key)]),
        Commands::Persist { key } => {
            Value::array(vec![Value::bulk_str("PERSIST"), Value::bulk_str(key)])
        }
        Commands::Keys { pattern } => {
            Value::array(vec![Value::bulk_str("KEYS"), Value::bulk_str(pattern)])
        }
        Commands::Mget { keys } => {
            let mut args = vec![Value::bulk_str("MGET")];
            args.extend(keys.iter().map(|k| Value::bulk_str(k)));
            Value::array(args)
        }
        Commands::Mset { pairs } => {
            if pairs.len() % 2 != 0 {
                return Value::error("MSET requires an even number of arguments");
            }
            let mut args = vec![Value::bulk_str("MSET")];
            args.extend(pairs.iter().map(|k| Value::bulk_str(k)));
            Value::array(args)
        }
        Commands::Flushdb => Value::array(vec![Value::bulk_str("FLUSHDB")]),
        Commands::Dbsize => Value::array(vec![Value::bulk_str("DBSIZE")]),
        Commands::Info => Value::array(vec![Value::bulk_str("INFO")]),
        Commands::Ping => Value::array(vec![Value::bulk_str("PING")]),
    }
}

fn send_and_receive(stream: &mut TcpStream, value: &Value) -> io::Result<()> {
    use std::io::{Read, Write};

    let mut buf = bytes::BytesMut::new();
    Codec::encode(value, &mut buf);

    stream.write_all(&buf)?;
    stream.flush()?;

    let mut response_buf = [0u8; 8192];
    let n = stream.read(&mut response_buf)?;

    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Server closed connection",
        ));
    }

    let mut response = bytes::BytesMut::from(&response_buf[..n]);
    match Codec::decode(&mut response) {
        Ok(Some(reply)) => print_value(&reply),
        Ok(None) => eprintln!("Error: Incomplete response"),
        Err(e) => eprintln!("Error decoding response: {}", e),
    }

    Ok(())
}

fn print_value(value: &Value) {
    match value {
        Value::SimpleString(s) => println!("{}", s),
        Value::Error(s) => println!("(error) {}", s),
        Value::Integer(i) => println!("(integer) {}", i),
        Value::BulkString(Some(bytes)) => match std::str::from_utf8(bytes) {
            Ok(s) => println!("\"{}\"", s),
            Err(_) => println!("{:?}", bytes),
        },
        Value::BulkString(None) => println!("(nil)"),
        Value::Array(Some(items)) => {
            for (i, item) in items.iter().enumerate() {
                print!("{}) ", i + 1);
                print_value_inline(item);
            }
        }
        Value::Array(None) => println!("(nil)"),
    }
}

fn print_value_inline(value: &Value) {
    match value {
        Value::SimpleString(s) => println!("{}", s),
        Value::Error(s) => println!("(error) {}", s),
        Value::Integer(i) => println!("(integer) {}", i),
        Value::BulkString(Some(bytes)) => match std::str::from_utf8(bytes) {
            Ok(s) => println!("\"{}\"", s),
            Err(_) => println!("{:?}", bytes),
        },
        Value::BulkString(None) => println!("(nil)"),
        Value::Array(Some(items)) => {
            print!("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    print!(", ");
                }
                print_value_compact(item);
            }
            println!("]");
        }
        Value::Array(None) => println!("(nil)"),
    }
}

fn print_value_compact(value: &Value) {
    match value {
        Value::SimpleString(s) => print!("\"{}\"", s),
        Value::Error(s) => print!("(error) {}", s),
        Value::Integer(i) => print!("{}", i),
        Value::BulkString(Some(bytes)) => match std::str::from_utf8(bytes) {
            Ok(s) => print!("\"{}\"", s),
            Err(_) => print!("{:?}", bytes),
        },
        Value::BulkString(None) => print!("nil"),
        Value::Array(Some(items)) => {
            print!("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    print!(", ");
                }
                print_value_compact(item);
            }
            print!("]");
        }
        Value::Array(None) => print!("nil"),
    }
}

fn interactive_mode(stream: &mut TcpStream) -> io::Result<()> {
    use std::io::Read;

    println!("rcache-cli 0.1.0");
    println!("Type 'quit' to exit.\n");

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    loop {
        print!("rcache> ");
        stdout.flush()?;

        let mut line = String::new();
        stdin.lock().read_line(&mut line)?;
        let line = line.trim();

        if line.is_empty() {
            continue;
        }

        if line == "quit" || line == "exit" {
            println!("Bye!");
            break;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }

        let value = parse_inline_command(&parts);
        let mut buf = bytes::BytesMut::new();
        Codec::encode(&value, &mut buf);

        stream.write_all(&buf)?;
        stream.flush()?;

        let mut response_buf = [0u8; 8192];
        let n = stream.read(&mut response_buf)?;

        let mut response = bytes::BytesMut::from(&response_buf[..n]);
        if let Some(reply) = Codec::decode(&mut response)? {
            print_value(&reply);
        }
    }

    Ok(())
}

fn parse_inline_command(parts: &[&str]) -> Value {
    let args: Vec<Value> = parts.iter().map(|s| Value::bulk_str(s)).collect();
    Value::array(args)
}
