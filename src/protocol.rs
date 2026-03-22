use bytes::{Buf, BufMut, BytesMut};
use std::io::{self, Cursor};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    SimpleString(String),
    Error(String),
    Integer(i64),
    BulkString(Option<Vec<u8>>),
    Array(Option<Vec<Value>>),
}

impl Value {
    pub fn simple(s: &str) -> Self {
        Value::SimpleString(s.to_string())
    }

    pub fn error(s: &str) -> Self {
        Value::Error(s.to_string())
    }

    pub fn integer(i: i64) -> Self {
        Value::Integer(i)
    }

    pub fn bulk(bytes: Vec<u8>) -> Self {
        Value::BulkString(Some(bytes))
    }

    pub fn bulk_str(s: &str) -> Self {
        Value::BulkString(Some(s.as_bytes().to_vec()))
    }

    pub fn null_bulk() -> Self {
        Value::BulkString(None)
    }

    pub fn array(values: Vec<Value>) -> Self {
        Value::Array(Some(values))
    }

    pub fn null_array() -> Self {
        Value::Array(None)
    }

    pub fn null() -> Self {
        Value::BulkString(None)
    }

    pub fn ok() -> Self {
        Value::SimpleString("OK".to_string())
    }
}

pub struct Codec;

impl Codec {
    pub fn encode(value: &Value, dst: &mut BytesMut) {
        match value {
            Value::SimpleString(s) => {
                dst.put_u8(b'+');
                dst.put_slice(s.as_bytes());
                dst.put_slice(b"\r\n");
            }
            Value::Error(s) => {
                dst.put_u8(b'-');
                dst.put_slice(s.as_bytes());
                dst.put_slice(b"\r\n");
            }
            Value::Integer(i) => {
                dst.put_u8(b':');
                dst.put_slice(i.to_string().as_bytes());
                dst.put_slice(b"\r\n");
            }
            Value::BulkString(data) => {
                dst.put_u8(b'$');
                match data {
                    Some(bytes) => {
                        dst.put_slice(bytes.len().to_string().as_bytes());
                        dst.put_slice(b"\r\n");
                        dst.put_slice(bytes);
                        dst.put_slice(b"\r\n");
                    }
                    None => {
                        dst.put_slice(b"-1\r\n");
                    }
                }
            }
            Value::Array(items) => {
                dst.put_u8(b'*');
                match items {
                    Some(values) => {
                        dst.put_slice(values.len().to_string().as_bytes());
                        dst.put_slice(b"\r\n");
                        for v in values {
                            Self::encode(v, dst);
                        }
                    }
                    None => {
                        dst.put_slice(b"-1\r\n");
                    }
                }
            }
        }
    }

    pub fn decode(src: &mut BytesMut) -> io::Result<Option<Value>> {
        if src.is_empty() {
            return Ok(None);
        }

        let mut cursor = Cursor::new(&src[..]);
        match Self::parse_value(&mut cursor) {
            Ok(value) => {
                let len = cursor.position() as usize;
                src.advance(len);
                Ok(Some(value))
            }
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn parse_value(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let prefix = Self::read_byte(cursor)?;

        match prefix {
            b'+' => Self::parse_simple_string(cursor),
            b'-' => Self::parse_error(cursor),
            b':' => Self::parse_integer(cursor),
            b'$' => Self::parse_bulk_string(cursor),
            b'*' => Self::parse_array(cursor),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid prefix: {}", prefix as char),
            )),
        }
    }

    fn parse_simple_string(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let line = Self::read_line(cursor)?;
        Ok(Value::SimpleString(
            String::from_utf8_lossy(line).into_owned(),
        ))
    }

    fn parse_error(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let line = Self::read_line(cursor)?;
        Ok(Value::Error(String::from_utf8_lossy(line).into_owned()))
    }

    fn parse_integer(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let line = Self::read_line(cursor)?;
        let num = String::from_utf8_lossy(line)
            .parse::<i64>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid integer"))?;
        Ok(Value::Integer(num))
    }

    fn parse_bulk_string(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let line = Self::read_line(cursor)?;
        let len = String::from_utf8_lossy(line)
            .parse::<isize>()
            .map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid bulk string length")
            })?;

        if len < 0 {
            return Ok(Value::BulkString(None));
        }

        let len = len as usize;
        let data = Self::read_bytes(cursor, len)?;
        Self::read_bytes(cursor, 2)?;

        Ok(Value::BulkString(Some(data.to_vec())))
    }

    fn parse_array(cursor: &mut Cursor<&[u8]>) -> io::Result<Value> {
        let line = Self::read_line(cursor)?;
        let count = String::from_utf8_lossy(line)
            .parse::<isize>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid array length"))?;

        if count < 0 {
            return Ok(Value::Array(None));
        }

        let mut items = Vec::with_capacity(count as usize);
        for _ in 0..count {
            items.push(Self::parse_value(cursor)?);
        }

        Ok(Value::Array(Some(items)))
    }

    fn read_byte(cursor: &mut Cursor<&[u8]>) -> io::Result<u8> {
        if !cursor.has_remaining() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "No more data"));
        }
        Ok(cursor.get_u8())
    }

    fn read_line<'a>(cursor: &mut Cursor<&'a [u8]>) -> io::Result<&'a [u8]> {
        let start = cursor.position() as usize;
        let data = cursor.get_ref();
        let end = data.len();

        for i in start..end.saturating_sub(1) {
            if data[i] == b'\r' && data[i + 1] == b'\n' {
                let line = &data[start..i];
                cursor.set_position((i + 2) as u64);
                return Ok(line);
            }
        }

        Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Incomplete line",
        ))
    }

    fn read_bytes<'a>(cursor: &mut Cursor<&'a [u8]>, len: usize) -> io::Result<&'a [u8]> {
        if cursor.remaining() < len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Not enough bytes",
            ));
        }
        let start = cursor.position() as usize;
        let end = start + len;
        let data = &cursor.get_ref()[start..end];
        cursor.set_position(end as u64);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_simple_string() {
        let mut buf = BytesMut::new();
        Codec::encode(&Value::simple("OK"), &mut buf);
        assert_eq!(&buf[..], b"+OK\r\n");
    }

    #[test]
    fn test_encode_bulk_string() {
        let mut buf = BytesMut::new();
        Codec::encode(&Value::bulk_str("hello"), &mut buf);
        assert_eq!(&buf[..], b"$5\r\nhello\r\n");
    }

    #[test]
    fn test_decode_bulk_string() {
        let mut buf = BytesMut::from(&b"$5\r\nhello\r\n"[..]);
        let value = Codec::decode(&mut buf).unwrap().unwrap();
        assert_eq!(value, Value::bulk_str("hello"));
    }

    #[test]
    fn test_encode_array() {
        let mut buf = BytesMut::new();
        Codec::encode(
            &Value::array(vec![Value::simple("OK"), Value::integer(42)]),
            &mut buf,
        );
        assert_eq!(&buf[..], b"*2\r\n+OK\r\n:42\r\n");
    }
}
