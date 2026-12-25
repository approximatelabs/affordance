//! A connection is used again. Here, where a test can see when the pool has one.
use super::{Exchange, Request, Timing, exchange, net, post_json, post_sse};
use crate::runtime::cancel::CancelToken;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(20);

/// Read one request, head and body; false if the client closed the connection instead.
fn read_request(stream: &mut TcpStream) -> bool {
    let (mut request, mut byte) = (vec![], [0]);
    while !request.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).map_or(true, |n| n == 0) {
            return false;
        }
        request.push(byte[0]);
    }
    let head = String::from_utf8(request).unwrap().to_ascii_lowercase();
    let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap();
    stream.read_exact(&mut vec![0; length.parse().unwrap()]).unwrap();
    true
}

/// A server that gives `answers`, one to each request on its first connection. It returns how many
/// it gave, and whether the client opened no other connection.
fn server(answers: &'static [&'static [u8]]) -> (String, std::thread::JoinHandle<(usize, bool)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/generate", listener.local_addr().unwrap());
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let mut given = 0;
        while given < answers.len() && read_request(&mut stream) {
            stream.write_all(answers[given]).unwrap();
            given += 1;
        }
        listener.set_nonblocking(true).unwrap();
        (given, listener.accept().is_err())
    });
    (url, peer)
}

/// Wait until the pool has a connection to the server of `url`: a moment after a response's end.
fn wait_until_idle(url: &str) {
    let until = Instant::now() + LIMIT;
    while net::idle(url) != 1 {
        assert!(Instant::now() < until, "the connection is not kept");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_finished_request_keeps_its_connection_for_the_next() {
    let (url, peer) = server(&[
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
    ]);
    let cancel = CancelToken::new();
    for i in 0..3 {
        if i > 0 {
            wait_until_idle(&url);
        }
        assert_eq!(post_json(&url, b"{}", &[], LIMIT, &cancel).unwrap(), (200, json!({})));
    }
    assert_eq!(peer.join().unwrap(), (3, true), "three requests on one connection");
    assert!(!cancel.is_cancelled());
}

/// A stream is read to its body's end, past `[DONE]`: that is what returns its connection.
#[test]
fn a_finished_event_stream_keeps_its_connection() {
    // The first event is 19 (0x13) bytes; transfer framing must match its payload.
    const EVENTS: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n13\r\ndata: {\"token\":1}\n\n\r\ne\r\ndata: [DONE]\n\n\r\n0\r\n\r\n";
    let (url, peer) = server(&[EVENTS, EVENTS]);
    let cancel = CancelToken::new();
    for i in 0..2 {
        if i > 0 {
            wait_until_idle(&url);
        }
        let mut events = vec![];
        post_sse(&url, b"{}", &[], LIMIT, &cancel, |e| {
            events.push(e);
            Ok(true)
        })
        .unwrap();
        assert_eq!(events, vec![json!({"token":1})]);
    }
    assert_eq!(peer.join().unwrap(), (2, true), "two streams on one connection");
}

/// A caller that was cancelled, or whose deadline has passed, gets nothing of a response that has
/// arrived in full.
#[test]
fn a_cancelled_or_late_caller_is_not_given_what_has_arrived() {
    const ANSWER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
    let (url, peer) = server(&[ANSWER, ANSWER, ANSWER]);
    // The connection is idle again once the whole body is queued for the caller.
    let arrived = |timing: Timing, cancel: &CancelToken| -> Exchange {
        let request = Request {
            method: "POST",
            url: &url,
            headers: &[],
            body: b"{}".to_vec(),
        };
        let response = exchange(request, timing, cancel).unwrap();
        wait_until_idle(&url);
        response
    };
    let cancel = CancelToken::new();
    let mut response = arrived(Timing::stall(LIMIT), &cancel);
    cancel.cancel("the run is closing");
    assert_eq!(
        response.next_chunk().unwrap_err().message,
        "cancelled: the run is closing"
    );
    let mut response = arrived(Timing::deadline(LIMIT), &CancelToken::new());
    response.deadline = Some(Instant::now());
    let error = response.next_chunk().unwrap_err();
    assert!(error.message.starts_with("timed out"), "{error}");
    let answer = post_json(&url, b"{}", &[], LIMIT, &CancelToken::new());
    assert_eq!(answer.unwrap(), (200, json!({})));
    assert_eq!(peer.join().unwrap(), (3, true), "three requests on one connection");
}
