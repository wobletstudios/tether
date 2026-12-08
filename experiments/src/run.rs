use crate::compare;
use crate::forms;
use crate::generate;
use crate::grafts;
use crate::reflection;
use crate::report;
use crate::socket;
use crate::store;
use rbx_dom_weak::WeakDom;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;
use tiny_http::{Header, Request, Response, Server};

pub const PORT: u16 = 34890;

const STORE: &str = "out/edit";
const MARKER_VARIABLE: &str = "HARNESS_MARKER";

#[derive(Debug, PartialEq, Serialize)]
pub struct Offer {
    pub experiment: String,
    pub arguments: Vec<String>,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct Outcome {
    pub ok: bool,
    pub lines: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct Session {
    offer: Option<Offer>,
    marker: Option<String>,
    pub outcome: Option<Outcome>,
    pub launch: Option<Launch>,
}

pub struct Launch {
    pub key: String,
    pub built: WeakDom,
    pub first_seen: Option<Instant>,
    pub read_on_first_line: bool,
    pub clients: BTreeSet<String>,
    pub uploads: BTreeMap<String, Vec<u8>>,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let Some((experiment, arguments)) = arguments.split_first() else {
        return Err("run needs an experiment".to_string());
    };
    let mut session = Session::new(Offer {
        experiment: experiment.clone(),
        arguments: arguments.to_vec(),
    });
    session.marker = std::env::var(MARKER_VARIABLE)
        .ok()
        .filter(|marker| !marker.is_empty());
    let server =
        Server::http(("127.0.0.1", PORT)).map_err(|error| format!("port {PORT}: {error}"))?;
    eprintln!("waiting for the harness plugin in an open Studio window");

    loop {
        let request = server.recv().map_err(|error| error.to_string())?;
        serve(&mut session, request)?;

        if let Some(outcome) = session.outcome.take() {
            for line in &outcome.lines {
                println!("{line}");
            }
            return if outcome.ok {
                Ok(())
            } else {
                Err(format!("{experiment} failed"))
            };
        }
    }
}

pub fn serve(session: &mut Session, mut request: Request) -> Result<(), String> {
    if let Some(key) = socket_key(&request) {
        let accept = Header::from_bytes("Sec-WebSocket-Accept", socket::accept_key(&key))
            .map_err(|()| "the accept key is not a header value".to_string())?;
        let dropping = request.url() == "/drop";
        let mut stream = request.upgrade("websocket", Response::empty(101).with_header(accept));
        let ended = if dropping {
            socket::drop(&mut stream)
        } else {
            socket::echo(&mut stream)
        };
        if let Err(error) = ended {
            eprintln!("the socket ended: {error}");
        }
        return Ok(());
    }

    let mut body = Vec::new();
    request
        .as_reader()
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;

    let reply = session.answer(request.method().as_str(), request.url(), &body);
    request
        .respond(Response::from_data(reply.body).with_status_code(reply.status))
        .map_err(|error| error.to_string())
}

impl Session {
    pub fn new(offer: Offer) -> Session {
        Session {
            offer: Some(offer),
            marker: None,
            outcome: None,
            launch: None,
        }
    }

    fn next(&mut self, query: &str) -> Reply {
        let value = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|&(key, _)| key == name)
                .map_or("", |(_, value)| value)
        };
        if self
            .marker
            .as_ref()
            .is_some_and(|marker| value("marker") != marker)
        {
            return Reply::empty(204);
        }
        if let Some(launch) = &mut self.launch {
            if value("now") != launch.key {
                return Reply::empty(204);
            }
            launch.clients.insert(value("client").to_string());
            if launch.first_seen.is_none() {
                launch.first_seen = Some(Instant::now());
                launch.read_on_first_line = value("launch") == launch.key;
            }
        }
        match self.offer.take() {
            Some(offer) => Reply::json(&offer),
            None => Reply::empty(204),
        }
    }

    pub fn answer(&mut self, method: &str, url: &str, body: &[u8]) -> Reply {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        match (method, path) {
            ("GET", "/next") => self.next(query),
            ("POST", "/compare") => match &mut self.launch {
                Some(launch) => {
                    launch.uploads.insert(query.to_string(), body.to_vec());
                    Reply {
                        status: 200,
                        body: compare::against(&launch.built, query, body)
                            .join("\n")
                            .into_bytes(),
                    }
                }
                None => Reply::refusal(404, "nothing was built to compare with"),
            },
            ("POST", "/forms") => match recipe(query) {
                Ok(recipe) => Reply {
                    status: 200,
                    body: forms::changes(&recipe, body).join("\n").into_bytes(),
                },
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("GET", "/generate.rbxm") => {
                match recipe(query).and_then(|recipe| generate::model(&recipe)) {
                    Ok(body) => Reply { status: 200, body },
                    Err(refusal) => Reply::refusal(400, &refusal),
                }
            }
            ("POST", "/report") => Reply {
                status: 200,
                body: report::describe(body).join("\n").into_bytes(),
            },
            ("GET", "/properties") => {
                let classes: Vec<&str> =
                    query.split('&').filter(|class| !class.is_empty()).collect();
                Reply::json(&reflection::properties(&classes))
            }
            ("GET", "/unwritable") => Reply::json(&reflection::unwritable()),
            ("POST", "/store") => match store::put(Path::new(STORE), query, body) {
                Ok(said) => Reply {
                    status: 200,
                    body: said.into_bytes(),
                },
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("GET", "/stored") => match store::get(Path::new(STORE), query) {
                Ok(body) => Reply { status: 200, body },
                Err(refusal) => Reply::refusal(404, &refusal),
            },
            ("POST", "/graft") => match grafts::put(query, body) {
                Ok(said) => Reply {
                    status: 200,
                    body: said.into_bytes(),
                },
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("GET", "/graft") => match grafts::get(query) {
                Ok(body) => Reply { status: 200, body },
                Err(refusal) => Reply::refusal(404, &refusal),
            },
            ("GET", "/spliced.rbxm") => match grafts::model(query) {
                Ok(body) => Reply { status: 200, body },
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("POST", "/dump") => Reply::json(&report::dump(body)),
            ("POST", "/rewrite") => match report::rewritten(body) {
                Ok(body) => Reply { status: 200, body },
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("POST", "/echo") => Reply {
                status: 200,
                body: body.to_vec(),
            },
            ("POST", "/floats") => match float_bits(body) {
                Ok(halves) => Reply::json(&halves),
                Err(refusal) => Reply::refusal(400, &refusal),
            },
            ("POST", "/result") if self.offer.is_some() => {
                Reply::refusal(409, "the experiment has not been handed out")
            }
            ("POST", "/result") => match serde_json::from_slice(body) {
                Ok(outcome) => {
                    self.outcome = Some(outcome);
                    Reply::empty(200)
                }
                Err(error) => {
                    Reply::refusal(400, &format!("the result is not an outcome: {error}"))
                }
            },
            _ => Reply::refusal(404, &format!("nothing answers {method} {path}")),
        }
    }
}

fn recipe(query: &str) -> Result<generate::Recipe, String> {
    let words: Vec<String> = query
        .split('&')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    generate::parse_recipe(&words)
}

fn socket_key(request: &Request) -> Option<String> {
    if request.url() != "/socket" && request.url() != "/drop" {
        return None;
    }
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Sec-WebSocket-Key"))
        .map(|header| header.value.as_str().to_string())
}

fn float_bits(body: &[u8]) -> Result<Vec<Option<[u32; 2]>>, String> {
    let values: Vec<serde_json::Value> =
        serde_json::from_slice(body).map_err(|error| error.to_string())?;
    Ok(values
        .iter()
        .map(|value| {
            let bits = value.as_f64()?.to_bits();
            Some([bits as u32, (bits >> 32) as u32])
        })
        .collect())
}

impl Reply {
    fn json<T: Serialize>(value: &T) -> Reply {
        match serde_json::to_vec(value) {
            Ok(body) => Reply { status: 200, body },
            Err(error) => Reply::refusal(500, &error.to_string()),
        }
    }

    fn empty(status: u16) -> Reply {
        Reply {
            status,
            body: Vec::new(),
        }
    }

    fn refusal(status: u16, message: &str) -> Reply {
        Reply {
            status,
            body: message.as_bytes().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunks::{self, Compression};

    fn session() -> Session {
        Session::new(Offer {
            experiment: "load".to_string(),
            arguments: vec!["Part=3".to_string()],
        })
    }

    #[test]
    fn the_experiment_is_handed_out_once() {
        let mut session = session();

        let first = session.answer("GET", "/next", b"");
        let second = session.answer("GET", "/next", b"");

        assert_eq!(first.status, 200);
        assert_eq!(
            String::from_utf8(first.body).unwrap(),
            r#"{"experiment":"load","arguments":["Part=3"]}"#
        );
        assert_eq!(second, Reply::empty(204));
    }

    #[test]
    fn a_launch_hands_the_experiment_only_to_the_window_holding_its_key() {
        let mut session = session();
        session.launch = Some(Launch {
            key: "abc".to_string(),
            built: WeakDom::new(rbx_dom_weak::InstanceBuilder::new("DataModel")),
            first_seen: None,
            read_on_first_line: false,
            clients: BTreeSet::new(),
            uploads: BTreeMap::new(),
        });

        let other = session.answer("GET", "/next?launch=&now=&client=one", b"");
        let launched = session.answer("GET", "/next?launch=abc&now=abc&client=two", b"");

        assert_eq!(other, Reply::empty(204));
        assert_eq!(launched.status, 200);
        let launch = session.launch.unwrap();
        assert!(launch.read_on_first_line);
        assert_eq!(launch.clients.into_iter().collect::<Vec<String>>(), ["two"]);
    }

    #[test]
    fn a_generated_model_holds_the_classes_asked_for() {
        let reply = session().answer("GET", "/generate.rbxm?Part=3&Script=2", b"");

        assert_eq!(reply.status, 200);
        let dom = rbx_binary::from_reader(reply.body.as_slice()).unwrap();
        let folder = dom.get_by_ref(dom.root().children()[0]).unwrap();
        assert_eq!(folder.children().len(), 5);
    }

    #[test]
    fn a_generated_model_takes_the_compression_asked_for() {
        let reply = session().answer("GET", "/generate.rbxm?compression=zstd&Part=1", b"");

        let chunks = chunks::list(&reply.body).unwrap();
        assert!(
            chunks
                .iter()
                .any(|chunk| chunk.compression == Compression::Zstd)
        );
    }

    #[test]
    fn a_generated_model_with_a_bad_count_is_refused() {
        let reply = session().answer("GET", "/generate.rbxm?Part=many", b"");

        assert_eq!(reply.status, 400);
        assert_eq!(
            String::from_utf8(reply.body).unwrap(),
            "`Part=many` is not Class=count, as in Part=1000"
        );
    }

    #[test]
    fn posted_bytes_are_answered_with_their_description() {
        let model = session().answer("GET", "/generate.rbxm?Part=2", b"").body;

        let reply = session().answer("POST", "/report", &model);

        assert_eq!(reply.status, 200);
        let description = String::from_utf8(reply.body).unwrap();
        assert_eq!(
            description.lines().last(),
            Some("rbx_binary read 3 instances: Folder x1, Part x2")
        );
    }

    #[test]
    fn floats_are_answered_as_the_two_halves_of_their_bits() {
        let reply = session().answer("POST", "/floats", b"[1.0, -0.0, \"text\"]");

        assert_eq!(
            String::from_utf8(reply.body).unwrap(),
            "[[0,1072693248],[0,2147483648],null]"
        );
    }

    #[test]
    fn an_echo_answers_with_the_bytes_it_was_sent() {
        let reply = session().answer("POST", "/echo", &[0, 255, 128]);

        assert_eq!(reply.body, [0, 255, 128]);
    }

    #[test]
    fn a_result_is_kept_as_the_outcome() {
        let mut session = session();
        session.answer("GET", "/next", b"");

        let reply = session.answer(
            "POST",
            "/result",
            br#"{"ok":true,"lines":["deserialize: 4.0 ms"]}"#,
        );

        assert_eq!(reply, Reply::empty(200));
        assert_eq!(
            session.outcome,
            Some(Outcome {
                ok: true,
                lines: vec!["deserialize: 4.0 ms".to_string()]
            })
        );
    }

    #[test]
    fn a_result_for_an_experiment_not_handed_out_is_refused() {
        let mut session = session();

        let reply = session.answer("POST", "/result", br#"{"ok":true,"lines":[]}"#);

        assert_eq!(reply.status, 409);
        assert_eq!(session.outcome, None);
    }

    #[test]
    fn a_result_that_is_not_an_outcome_is_refused() {
        let mut session = session();
        session.answer("GET", "/next", b"");

        let reply = session.answer("POST", "/result", b"done");

        assert_eq!(reply.status, 400);
        assert_eq!(session.outcome, None);
    }

    #[test]
    fn an_unknown_route_is_refused() {
        let reply = session().answer("GET", "/nowhere", b"");

        assert_eq!(reply.status, 404);
        assert_eq!(
            String::from_utf8(reply.body).unwrap(),
            "nothing answers GET /nowhere"
        );
    }
}
