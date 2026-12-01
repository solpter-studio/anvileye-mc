mod analysis_tests;
mod anvil_tests;
mod attack_http_tests;
mod attack_web_tests;
mod exporter_tests;
mod history_tests;
mod metrics_webhook_tests;
mod model_tests;
mod scanner_tests;
mod state_tests;
mod watch_tests;

use crate::model::now_millis;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(super) fn new(prefix: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "anvileye-{prefix}-{}-{}-{}",
            std::process::id(),
            now_millis(),
            id
        ));
        fs::create_dir_all(&path).expect("crear directorio temporal de test");
        Self { path }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(super) fn pick_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind puerto libre");
    listener.local_addr().unwrap().port()
}

pub(super) fn send_raw_http(port: u16, request: &str) -> String {
    let mut last_err = None;
    for _ in 0..20 {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                stream.flush().unwrap();
                let mut resp = String::new();
                stream.read_to_string(&mut resp).unwrap();
                return resp;
            }
            Err(e) => {
                last_err = Some(e);
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    panic!(
        "no se pudo conectar a 127.0.0.1:{port}: {:?}",
        last_err
    );
}

pub(super) fn spawn_one_shot_http_server(
    status_line: &'static str,
) -> (u16, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock webhook");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "mock webhook en 127.0.0.1:{port} nunca recibió conexión"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("accept mock webhook falló: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&raw[..pos]);
                        let content_len: usize = headers
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + content_len {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let response = format!(
            "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
        String::from_utf8_lossy(&raw).into_owned()
    });
    (port, handle)
}

/// Validador sintáctico JSON (RFC 8259) sin dependencias externas para asegurar
/// que el exportador y los webhooks emitan JSON estrictamente válido.
pub(super) fn validate_json_structure(s: &str) -> Result<(), String> {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
            {
                self.pos += 1;
            }
        }
        fn parse_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("EOF inesperado".into());
            }
            match self.bytes[self.pos] {
                b'{' => self.parse_object(),
                b'[' => self.parse_array(),
                b'"' => self.parse_string(),
                b't' => self.expect_lit(b"true"),
                b'f' => self.expect_lit(b"false"),
                b'n' => self.expect_lit(b"null"),
                b'-' | b'0'..=b'9' => self.parse_number(),
                c => Err(format!("token inválido '{}' en pos {}", c as char, self.pos)),
            }
        }
        fn expect_lit(&mut self, lit: &[u8]) -> Result<(), String> {
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("literal inválido en pos {}", self.pos))
            }
        }
        fn parse_string(&mut self) -> Result<(), String> {
            self.pos += 1; // '"'
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b'"' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    b'\\' => {
                        self.pos += 1;
                        if self.pos >= self.bytes.len() {
                            return Err("escape truncado".into());
                        }
                        match self.bytes[self.pos] {
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                                self.pos += 1;
                            }
                            b'u' => {
                                if self.pos + 4 >= self.bytes.len() {
                                    return Err("escape \\u truncado".into());
                                }
                                for h in &self.bytes[self.pos + 1..self.pos + 5] {
                                    if !h.is_ascii_hexdigit() {
                                        return Err(format!(
                                            "dígito hex inválido '{}' en \\uXXXX",
                                            *h as char
                                        ));
                                    }
                                }
                                self.pos += 5;
                            }
                            c => {
                                return Err(format!(
                                    "escape inválido '\\{}' en pos {}",
                                    c as char, self.pos
                                ))
                            }
                        }
                    }
                    0x00..=0x1F => {
                        return Err(format!("char de control sin escapar en pos {}", self.pos))
                    }
                    _ => self.pos += 1,
                }
            }
            Err("string sin cerrar".into())
        }
        fn parse_number(&mut self) -> Result<(), String> {
            if self.bytes[self.pos] == b'-' {
                self.pos += 1;
            }
            let start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == start {
                return Err(format!("número inválido en pos {}", self.pos));
            }
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
                self.pos += 1;
                let fstart = self.pos;
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                if self.pos == fstart {
                    return Err(format!("fracción inválida en pos {}", self.pos));
                }
            }
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
                self.pos += 1;
                if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                    self.pos += 1;
                }
                let estart = self.pos;
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                if self.pos == estart {
                    return Err(format!("exponente inválido en pos {}", self.pos));
                }
            }
            Ok(())
        }
        fn parse_array(&mut self) -> Result<(), String> {
            self.pos += 1; // '['
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.parse_value()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    return Err("array sin cerrar".into());
                }
                match self.bytes[self.pos] {
                    b',' => self.pos += 1,
                    b']' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    c => {
                        return Err(format!(
                            "esperaba ',' o ']', encontré '{}' en pos {}",
                            c as char, self.pos
                        ))
                    }
                }
            }
        }
        fn parse_object(&mut self) -> Result<(), String> {
            self.pos += 1; // '{'
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
                    return Err(format!("esperaba clave string en pos {}", self.pos));
                }
                self.parse_string()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                    return Err(format!("esperaba ':' en pos {}", self.pos));
                }
                self.pos += 1;
                self.parse_value()?;
                self.skip_ws();
                if self.pos >= self.bytes.len() {
                    return Err("objeto sin cerrar".into());
                }
                match self.bytes[self.pos] {
                    b',' => self.pos += 1,
                    b'}' => {
                        self.pos += 1;
                        return Ok(());
                    }
                    c => {
                        return Err(format!(
                            "esperaba ',' o '}}', encontré '{}' en pos {}",
                            c as char, self.pos
                        ))
                    }
                }
            }
        }
    }

    let mut p = Parser {
        bytes: s.as_bytes(),
        pos: 0,
    };
    p.parse_value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(format!("bytes sobrantes tras JSON en pos {}", p.pos));
    }
    Ok(())
}

pub(super) fn assert_valid_json_structure(s: &str) {
    validate_json_structure(s).unwrap_or_else(|e| panic!("JSON inválido ({e}): {s}"));
}

#[test]
fn json_validator_rejects_invalid_escapes_and_accepts_scientific_numbers() {
    assert!(validate_json_structure(r#"{"a":1.5e-3,"b":"ok\u00af\n"}"#).is_ok());
    assert!(validate_json_structure(r#"{"bad":"\q"}"#).is_err());
    assert!(validate_json_structure(r#"{"bad":"\u00ZZ"}"#).is_err());
    assert!(validate_json_structure(r#"{"bad":1e+}"#).is_err());
    assert!(validate_json_structure(r#"{"chunks":[BROKEN"#).is_err());
}
