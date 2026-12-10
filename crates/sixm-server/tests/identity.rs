//! Player keys over real sockets: the challenge, the proof in `hello`, the
//! `key:` identifier, and the server's settings for them.

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sixm_client::{Client, ClientListener, ClientOptions, Identity};
use sixm_protocol::identity::{Proof, CHALLENGE_HEADER};
use sixm_protocol::PROTOCOL_VERSION;
use sixm_server::{ConnectDecision, ConnectInfo, Logger, Server, ServerHandler, ServerOptions};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async {
        timeout(Duration::from_secs(30), test)
            .await
            .expect("test timed out");
    });
}

fn options() -> ServerOptions {
    ServerOptions {
        port: 0,
        host: "127.0.0.1".to_string(),
        logger: Logger::silent(),
        ..ServerOptions::default()
    }
}

/// Keeps the identifiers of everyone who tried to join.
#[derive(Default)]
struct Seen(RefCell<Vec<Vec<String>>>);

impl ServerHandler for Seen {
    fn player_connecting(&self, info: &ConnectInfo) -> ConnectDecision {
        self.0.borrow_mut().push(info.identifiers.clone());
        ConnectDecision::Accept
    }
}

async fn start(options: ServerOptions) -> (Server, u16, Rc<Seen>) {
    let server = Server::new(options).unwrap();
    let port = server.start().await.unwrap();
    let seen = Rc::new(Seen::default());
    server.set_handler(seen.clone());
    (server, port, seen)
}

struct Quiet;
impl ClientListener for Quiet {}

async fn join(port: u16, identity: Option<Identity>) -> Result<Client, String> {
    let options = ClientOptions {
        port,
        name: "Alice".to_string(),
        identity,
        ..ClientOptions::default()
    };
    Client::connect(options, Rc::new(Quiet)).await
}

fn alice() -> Identity {
    Identity::from_secret(&[42; 32])
}

type Ws = tokio_tungstenite::WebSocketStream<TcpStream>;
type Response = tokio_tungstenite::tungstenite::handshake::client::Response;

async fn open(port: u16) -> (Ws, Response) {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .unwrap();
    tokio_tungstenite::client_async(request, stream)
        .await
        .unwrap()
}

/// The reason a join was refused.
async fn refusal(port: u16, identity: Option<Identity>) -> String {
    match join(port, identity).await {
        Ok(_) => panic!("joined"),
        Err(reason) => reason,
    }
}

/// Opens a WebSocket by hand, lets `prove` turn the challenge into the hello's
/// `proof` field, and gives the server's answer: `welcome` or `reject`.
async fn answer_to(port: u16, prove: impl FnOnce(&str) -> Value) -> Value {
    let (mut ws, response) = open(port).await;
    let challenge = response.headers()[CHALLENGE_HEADER].to_str().unwrap();
    let hello = json!({
        "t": "hello",
        "proto": PROTOCOL_VERSION,
        "name": "Mallory",
        "proof": prove(challenge),
    });
    ws.send(Message::text(hello.to_string())).await.unwrap();
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
            Some(Ok(_)) => {}
            other => panic!("no answer: {other:?}"),
        }
    }
}

fn proof_json(proof: &Proof) -> Value {
    serde_json::to_value(proof).unwrap()
}

#[test]
fn a_player_with_a_key_is_known_by_it_beside_the_address() {
    run(async {
        let (_server, port, seen) = start(options()).await;
        let _client = join(port, Some(alice())).await.unwrap();
        assert_eq!(
            *seen.0.borrow(),
            [vec!["ip:127.0.0.1".to_string(), alice().identifier()]]
        );
    });
}

#[test]
fn a_player_without_a_key_joins_by_address_unless_the_server_requires_a_key() {
    run(async {
        let (_server, port, seen) = start(options()).await;
        let _client = join(port, None).await.unwrap();
        assert_eq!(*seen.0.borrow(), [vec!["ip:127.0.0.1".to_string()]]);

        let (_strict, port, seen) = start(ServerOptions {
            require_player_key: true,
            ..options()
        })
        .await;
        let refused = refusal(port, None).await;
        assert_eq!(refused, "this server requires a player key");
        assert!(seen.0.borrow().is_empty());
        assert!(join(port, Some(alice())).await.is_ok());
    });
}

#[test]
fn a_proof_of_another_challenge_or_with_a_changed_key_is_refused() {
    run(async {
        let (_server, port, seen) = start(options()).await;
        let host = format!("127.0.0.1:{port}");

        let stale = answer_to(port, |_| proof_json(&alice().prove("00ff", &host))).await;
        assert_eq!(stale["t"], "reject");
        assert_eq!(stale["reason"], "invalid player key proof");

        let borrowed = answer_to(port, |challenge| {
            let mut proof = alice().prove(challenge, &host);
            proof.key = Identity::from_secret(&[1; 32]).public_hex();
            proof_json(&proof)
        })
        .await;
        assert_eq!(borrowed["reason"], "invalid player key proof");

        let garbage = answer_to(port, |_| json!({ "key": 5 })).await;
        assert_eq!(garbage["reason"], "invalid player key proof");

        assert!(seen.0.borrow().is_empty(), "nobody got as far as joining");
        let fine = answer_to(port, |challenge| {
            proof_json(&alice().prove(challenge, &host))
        })
        .await;
        assert_eq!(fine["t"], "welcome");
    });
}

#[test]
fn a_proof_made_for_another_host_is_refused() {
    run(async {
        // What a server in the middle would pass on: a proof the player made
        // for that server's address, not this one's.
        let (_server, port, _) = start(options()).await;
        let relayed = answer_to(port, |challenge| {
            proof_json(&alice().prove(challenge, "relay.example.com:30120"))
        })
        .await;
        assert_eq!(relayed["reason"], "player key proof is for another server");
    });
}

#[test]
fn with_player_key_hosts_set_only_those_hosts_are_accepted() {
    run(async {
        let (_server, port, seen) = start(ServerOptions {
            player_key_hosts: vec!["play.example.com".to_string()],
            ..options()
        })
        .await;
        // The client dialled 127.0.0.1, which is not in the list.
        assert_eq!(
            refusal(port, Some(alice())).await,
            "player key proof is for another server"
        );
        // Through a proxy at play.example.com, on any port.
        let through_proxy = answer_to(port, |challenge| {
            proof_json(&alice().prove(challenge, "Play.Example.com:443"))
        })
        .await;
        assert_eq!(through_proxy["t"], "welcome");
        assert_eq!(seen.0.borrow()[0][1], alice().identifier());
    });
}

#[test]
fn a_key_ban_keeps_that_key_out_from_any_address() {
    run(async {
        let (server, port, _) = start(options()).await;
        assert_eq!(
            server.ban_identifier(&alice().identifier(), "cheating"),
            Ok(true)
        );
        assert_eq!(refusal(port, Some(alice())).await, "banned: cheating");
        // Same address, another key: only the key was banned.
        assert!(join(port, Some(Identity::from_secret(&[3; 32])))
            .await
            .is_ok());
    });
}

#[test]
fn each_connection_gets_its_own_challenge() {
    run(async {
        let (_server, port, _) = start(options()).await;
        let mut challenges = Vec::new();
        for _ in 0..2 {
            let (_ws, response) = open(port).await;
            challenges.push(
                response.headers()[CHALLENGE_HEADER]
                    .to_str()
                    .unwrap()
                    .to_string(),
            );
        }
        assert_eq!(challenges[0].len(), 32);
        assert_ne!(challenges[0], challenges[1]);
    });
}
