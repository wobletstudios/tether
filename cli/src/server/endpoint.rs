use super::socket;
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

pub const FIRST_PORT: u16 = 34900;
pub const PORTS: u16 = 4;

const LONGEST_REQUEST_HEAD: usize = 16 * 1024;
const HEAD_MUST_ARRIVE_WITHIN: Duration = Duration::from_secs(5);

pub struct Endpoint {
    pub port: u16,
}

pub struct Identity {
    pub project: String,
    pub key: u64,
    pub launch: Option<String>,
}

pub enum Event {
    Opened {
        client: u32,
        outbox: Sender<Vec<u8>>,
    },
    Message {
        client: u32,
        bytes: Vec<u8>,
    },
    Closed {
        client: u32,
    },
}

#[derive(Debug, Default, PartialEq)]
struct Request {
    method: String,
    path: String,
    host: String,
    origin: Option<String>,
    socket_key: Option<String>,
}

pub fn start(
    identity: Identity,
    report: impl Fn(Event) + Send + Clone + 'static,
) -> Result<Endpoint, String> {
    let preferred = (identity.key % u64::from(PORTS)) as u16;
    let listener = (0..PORTS)
        .map(|offset| FIRST_PORT + (preferred + offset) % PORTS)
        .find_map(|port| TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).ok())
        .ok_or_else(|| {
            format!(
                "every port from {FIRST_PORT} to {} is taken; is tether already serving {PORTS} projects?",
                FIRST_PORT + PORTS - 1
            )
        })?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();

    let hello = json!({
        "tether": env!("CARGO_PKG_VERSION"),
        "protocol": crate::wire::PROTOCOL,
        "project": identity.project,
        "key": format!("{:016x}", identity.key),
        "launch": identity.launch,
    })
    .to_string();

    thread::spawn(move || {
        for (client, stream) in (1..).zip(listener.incoming().flatten()) {
            let hello = hello.clone();
            let report = report.clone();
            thread::spawn(move || {
                let _ = answer(stream, port, &hello, client, report);
            });
        }
    });
    Ok(Endpoint { port })
}

fn answer(
    mut stream: TcpStream,
    port: u16,
    hello: &str,
    client: u32,
    report: impl Fn(Event),
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(HEAD_MUST_ARRIVE_WITHIN))?;
    stream.set_nodelay(true)?;
    let Some(request) = head(&mut stream) else {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            "not a request",
        );
    };
    if !is_from_this_machine(&request, port) {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            "tether answers only its own plugin",
        );
    }

    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/hello") => respond(&mut stream, "200 OK", "application/json", hello),
        ("GET", "/socket") => {
            let Some(key) = &request.socket_key else {
                return respond(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    "not a socket request",
                );
            };
            write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                socket::accept_key(key)
            )?;
            stream.set_read_timeout(None)?;
            converse(stream, client, report)
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain", "nothing here"),
    }
}

fn converse(mut stream: TcpStream, client: u32, report: impl Fn(Event)) -> std::io::Result<()> {
    let (outbox, outgoing) = mpsc::channel::<Vec<u8>>();
    let mut writing = stream.try_clone()?;
    thread::spawn(move || {
        for message in outgoing {
            if socket::write_message(&mut writing, &message).is_err() {
                break;
            }
        }
        let _ = writing.shutdown(std::net::Shutdown::Both);
    });

    report(Event::Opened { client, outbox });
    while let Ok(Some(bytes)) = socket::read_message(&mut stream) {
        report(Event::Message { client, bytes });
    }
    report(Event::Closed { client });
    Ok(())
}

fn head(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.take(LONGEST_REQUEST_HEAD as u64));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut request = parsed_request_line(&line)?;
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Some(request);
        }
        let (name, value) = line.split_once(':')?;
        let value = value.trim().to_string();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.host = value,
            "origin" => request.origin = Some(value),
            "sec-websocket-key" => request.socket_key = Some(value),
            _ => {}
        }
    }
}

fn parsed_request_line(line: &str) -> Option<Request> {
    let mut words = line.split_whitespace();
    let method = words.next()?.to_string();
    let path = words.next()?.split('?').next()?.to_string();
    words.next()?.starts_with("HTTP/").then_some(Request {
        method,
        path,
        ..Request::default()
    })
}

fn is_from_this_machine(request: &Request, port: u16) -> bool {
    let named_this_machine = [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
        .iter()
        .any(|host| request.host.eq_ignore_ascii_case(host));
    named_this_machine && request.origin.is_none()
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::socket::tests::masked;
    use std::sync::Mutex;
    use std::sync::mpsc::Receiver;

    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    struct Served {
        endpoint: Endpoint,
        events: Receiver<Event>,
    }

    fn served() -> Served {
        let (report, events) = mpsc::channel();
        let endpoint = start(
            Identity {
                project: "game".to_string(),
                key: 5,
                launch: Some("k1".to_string()),
            },
            move |event| {
                let _ = report.send(event);
            },
        )
        .unwrap();
        Served { endpoint, events }
    }

    fn asked(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    #[test]
    fn hello_says_which_project_is_served() {
        let _guard = ONE_AT_A_TIME.lock();
        let served = served();
        let port = served.endpoint.port;

        let reply = asked(
            port,
            &format!("GET /hello HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        );

        assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
        assert!(reply.contains(r#""project":"game""#), "{reply}");
        assert!(reply.contains(r#""launch":"k1""#), "{reply}");
        assert!((FIRST_PORT..FIRST_PORT + PORTS).contains(&port));
    }

    #[test]
    fn a_request_from_a_web_page_or_for_another_host_is_refused() {
        let _guard = ONE_AT_A_TIME.lock();
        let served = served();
        let port = served.endpoint.port;

        let from_a_page = asked(
            port,
            &format!(
                "GET /hello HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://example.com\r\n\r\n"
            ),
        );
        let rebound = asked(
            port,
            "GET /hello HTTP/1.1\r\nHost: evil.example:34900\r\n\r\n",
        );
        let unknown = asked(
            port,
            &format!("GET /other HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        );

        assert!(from_a_page.starts_with("HTTP/1.1 403"), "{from_a_page}");
        assert!(rebound.starts_with("HTTP/1.1 403"), "{rebound}");
        assert!(unknown.starts_with("HTTP/1.1 404"), "{unknown}");
    }

    #[test]
    fn a_socket_carries_messages_both_ways_and_reports_its_end() {
        let _guard = ONE_AT_A_TIME.lock();
        let served = served();
        let port = served.endpoint.port;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "GET /socket HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut head = [0; 129];
        stream.read_exact(&mut head).unwrap();
        assert!(String::from_utf8_lossy(&head).contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        let Ok(Event::Opened { client, outbox }) = served.events.recv() else {
            panic!("the socket did not open");
        };
        stream.write_all(&masked(0x81, b"from the plugin")).unwrap();
        let Ok(Event::Message { bytes, .. }) = served.events.recv() else {
            panic!("no message arrived");
        };
        outbox.send(b"from tether".to_vec()).unwrap();
        let mut reply = [0; 13];
        stream.read_exact(&mut reply).unwrap();
        drop(stream);

        assert_eq!(bytes, b"from the plugin");
        assert_eq!(&reply[2..], b"from tether");
        assert!(matches!(
            served.events.recv(),
            Ok(Event::Closed { client: closed }) if closed == client
        ));
    }
}
