use serde::{Deserialize, Serialize};
use tiny_http::{Response, Server};

const PORT: u16 = 34890;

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
    outcome: Option<Outcome>,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let Some((experiment, arguments)) = arguments.split_first() else {
        return Err("run needs an experiment".to_string());
    };
    let mut session = Session::new(Offer {
        experiment: experiment.clone(),
        arguments: arguments.to_vec(),
    });
    let server =
        Server::http(("127.0.0.1", PORT)).map_err(|error| format!("port {PORT}: {error}"))?;
    eprintln!("waiting for the harness plugin in an open Studio window");

    loop {
        let mut request = server.recv().map_err(|error| error.to_string())?;
        let mut body = Vec::new();
        request
            .as_reader()
            .read_to_end(&mut body)
            .map_err(|error| error.to_string())?;

        let reply = session.answer(request.method().as_str(), request.url(), &body);
        request
            .respond(Response::from_data(reply.body).with_status_code(reply.status))
            .map_err(|error| error.to_string())?;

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

impl Session {
    pub fn new(offer: Offer) -> Session {
        Session {
            offer: Some(offer),
            outcome: None,
        }
    }

    pub fn answer(&mut self, method: &str, url: &str, body: &[u8]) -> Reply {
        let (path, _query) = url.split_once('?').unwrap_or((url, ""));
        match (method, path) {
            ("GET", "/next") => match self.offer.take() {
                Some(offer) => Reply::json(&offer),
                None => Reply::empty(204),
            },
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
    fn a_result_is_kept_as_the_outcome() {
        let mut session = session();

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
    fn a_result_that_is_not_an_outcome_is_refused() {
        let mut session = session();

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
