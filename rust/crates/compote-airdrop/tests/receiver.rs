//! What a receiver does with senders that are not compote, most of them hostile.

mod common;

use std::{
    future::pending,
    net::{IpAddr, Ipv6Addr},
    path::{Path, PathBuf},
    time::Duration,
};

use common::*;
use compote_airdrop::{
    Answer, AskForm, AskRequest, AskResponse, Compression, DiscoverRequest, DiscoverResponse,
    Error, Offer, Received, Receiver, Sender, TransferError,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    time::{sleep, timeout},
};
use tokio_rustls::client::TlsStream;

const ID: &str = "A3F34E01-1234-5678-ABCD-EF0123456789";

struct Bench {
    receiver: Receiver,
    into: tempfile::TempDir,
}

fn ask(offer: Offer) -> Vec<u8> {
    AskRequest {
        form: AskForm::Current {
            transfer_id: ID.into(),
        },
        sender_computer_name: "Someone".into(),
        sender_model_name: "Example2,1".into(),
        sender_id: "ba9876543210".into(),
        bundle_id: "com.example.app".into(),
        sender_record: None,
        file_icon: None,
        offer,
    }
    .to_bytes()
}

fn ask_file() -> Vec<u8> {
    post("/Ask", "", &ask(Offer::Files(vec![file("a.txt", 5)])))
}

fn upload_headers() -> String {
    format!("TransferID: {ID}\r\nContent-Type: application/x-dvzip\r\n")
}

fn hello() -> Vec<u8> {
    archive("a.txt", b"hello", Compression::DvZip)
}

impl Bench {
    fn new() -> Self {
        Self {
            receiver: Receiver::new(device("Desk")).unwrap(),
            into: tempfile::tempdir().unwrap(),
        }
    }

    fn yes(&self) -> Answer {
        Answer::Accept {
            into: self.into.path().to_owned(),
            limits: LIMITS,
        }
    }

    /// What the receiver says of one connection, on which `sender` speaks. An hour of the
    /// paused clock is for ever.
    async fn meet<T>(
        &self,
        answer: impl Future<Output = Answer>,
        sender: impl AsyncFnOnce(TlsStream<DuplexStream>) -> T,
    ) -> (Result<Received, TransferError>, T) {
        let (here, there) = pipe();
        let both = async {
            tokio::join!(self.receiver.serve(PEER, here, |_| answer), async {
                sender(raw_sender(there, &rustls::version::TLS13).await).await
            })
        };
        timeout(Duration::from_secs(3600), both)
            .await
            .expect("the connection is held for ever")
    }

    /// Nothing is left of the transfer, and the next one works.
    async fn is_unharmed(&self) {
        assert!(is_empty(self.into.path()), "a file was left");
        let (here, there) = pipe();
        let sender = Sender::new(device("Laptop")).unwrap();
        let (received, sent) = tokio::join!(
            self.receiver.serve(PEER, here, async |_| self.yes()),
            sender.send_files(
                there,
                vec![file("b.txt", 2)],
                Compression::Gzip,
                |archive| { archive.file("./b.txt", 2, std::time::UNIX_EPOCH, &b"ok"[..]) }
            )
        );
        sent.unwrap();
        let path = self.into.path().join("b.txt");
        assert_eq!(received.unwrap(), Received::Files(vec![path.clone()]));
        assert_eq!(std::fs::read(&path).unwrap(), b"ok");
        std::fs::remove_file(path).unwrap();
    }
}

/// Everything the receiver still sends, up to its closing.
async fn rest(mut stream: TlsStream<DuplexStream>) -> Vec<u8> {
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).await.unwrap();
    rest
}

#[tokio::test(start_paused = true)]
async fn a_refusal_is_told() {
    let bench = Bench::new();
    let (received, status) = bench
        .meet(async { Answer::Refuse }, async |mut stream| {
            send(&mut stream, &ask_file()).await;
            let status = status(&mut stream).await;
            assert_eq!(rest(stream).await, b"");
            status
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::Refused)),
        "{received:?}"
    );
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
    bench.is_unharmed().await;
}

#[tokio::test(start_paused = true)]
async fn no_answer_is_a_refusal() {
    let bench = Bench::new();
    let start = tokio::time::Instant::now();
    let (received, status) = bench
        .meet(pending(), async |mut stream| {
            send(&mut stream, &ask_file()).await;
            status(&mut stream).await
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::NoAnswer)),
        "{received:?}"
    );
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
    // Before the other device gives up, which takes it about 45 s.
    let waited = start.elapsed().as_secs();
    assert!((15..45).contains(&waited), "{waited} s");
    bench.is_unharmed().await;
}

#[tokio::test(start_paused = true)]
async fn files_that_no_one_accepted_are_refused() {
    let bench = Bench::new();
    let upload = post("/Upload", &upload_headers(), &hello());
    let discover = post("/Discover", "", &DiscoverRequest::default().to_bytes());
    for (before, answers) in [(&b""[..], 0), (&discover[..], 1)] {
        let (received, last) = bench
            .meet(async { bench.yes() }, async |mut stream| {
                for _ in 0..answers {
                    send(&mut stream, before).await;
                    let head = read_until(&mut stream, b"\r\n\r\n").await;
                    let length = head.split("Content-Length: ").nth(1).unwrap();
                    let length = length.split("\r\n").next().unwrap().parse().unwrap();
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).await.unwrap();
                }
                send(&mut stream, &upload).await;
                status(&mut stream).await
            })
            .await;
        assert!(
            matches!(received, Err(TransferError::NotAccepted)),
            "{received:?}"
        );
        assert_eq!(last, "HTTP/1.1 401 Unauthorized");
        bench.is_unharmed().await;
    }

    // Sent without waiting for the answer, which is no.
    let (received, last) = bench
        .meet(async { Answer::Refuse }, async |mut stream| {
            send(&mut stream, &[ask_file(), upload.clone()].concat()).await;
            status(&mut stream).await
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::Refused)),
        "{received:?}"
    );
    assert_eq!(last, "HTTP/1.1 401 Unauthorized");
    bench.is_unharmed().await;
}

/// Reads the answer to an accepted `/Ask`.
async fn accepted(stream: &mut TlsStream<DuplexStream>) {
    let head = read_until(stream, b"\r\n\r\n").await;
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    let length = head.split("Content-Length: ").nth(1).unwrap();
    let mut body = vec![0; length.split("\r\n").next().unwrap().parse().unwrap()];
    stream.read_exact(&mut body).await.unwrap();
    let response = AskResponse::from_bytes(&body).unwrap();
    assert_eq!(response.receiver_computer_name, "Desk");
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_says_nothing_is_ended() {
    let bench = Bench::new();
    // Before TLS.
    let (here, there) = pipe();
    let served = bench.receiver.serve(PEER, here, async |_| Answer::Refuse);
    let received = timeout(Duration::from_secs(3600), served).await.unwrap();
    assert!(
        matches!(received, Err(TransferError::Stalled)),
        "{received:?}"
    );
    drop(there);
    // And within it, at each place where the receiver waits.
    let half = |bytes: Vec<u8>| bytes[..bytes.len() - 1].to_vec();
    for begun in [
        Vec::new(),
        b"POST /As".to_vec(),
        half(ask_file()),
        half(post("/Discover", "", b"bplist00")),
    ] {
        let (received, ()) = bench
            .meet(async { bench.yes() }, async |mut stream| {
                send(&mut stream, &begun).await;
                rest(stream).await;
            })
            .await;
        assert!(
            matches!(received, Err(TransferError::Stalled)),
            "{received:?}"
        );
        bench.is_unharmed().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_that_drips_is_ended() {
    let bench = Bench::new();
    let start = tokio::time::Instant::now();
    let (received, ()) = bench
        .meet(async { bench.yes() }, async |mut stream| {
            for byte in ask_file() {
                if stream.write_all(&[byte]).await.is_err() || stream.flush().await.is_err() {
                    break;
                }
                sleep(Duration::from_secs(1)).await;
            }
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::Stalled)),
        "{received:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(60));
    bench.is_unharmed().await;
}

#[tokio::test(start_paused = true)]
async fn an_upload_that_stops_or_drips_is_ended() {
    let bench = Bench::new();
    let body = archive("a.txt", &[7; 100_000], Compression::Gzip);
    let headers = "Content-Type: application/x-cpio\r\n";
    let upload = post("/Upload", headers, &body);
    // None of it, its headers, or half of the files.
    for sent in [0, upload.len() - body.len(), upload.len() - body.len() / 2] {
        for drips in [false, true] {
            let start = tokio::time::Instant::now();
            let (received, ()) = bench
                .meet(async { bench.yes() }, async |mut stream| {
                    send(&mut stream, &ask_file()).await;
                    accepted(&mut stream).await;
                    send(&mut stream, &upload[..sent]).await;
                    if drips {
                        loop {
                            sleep(Duration::from_secs(5)).await;
                            let more = stream.write_all(&upload[sent..sent + 1]).await;
                            if more.is_err() || stream.flush().await.is_err() {
                                return;
                            }
                        }
                    }
                    rest(stream).await;
                })
                .await;
            let dripped_wrong = drips && matches!(received, Err(TransferError::Content(_)));
            assert!(
                matches!(received, Err(TransferError::Stalled)) || dripped_wrong,
                "{received:?}"
            );
            assert!(start.elapsed() < Duration::from_secs(60));
            bench.is_unharmed().await;
        }
    }
}

/// Slow, but it moves: it has the time it needs.
#[tokio::test(start_paused = true)]
async fn a_slow_upload_is_received() {
    let bench = Bench::new();
    let mut noise = Vec::new();
    let mut state = 1u64;
    while noise.len() < 400_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        noise.extend(&state.to_be_bytes()[..4]);
    }
    let body = archive("a.txt", &noise, Compression::DvZip);
    let start = tokio::time::Instant::now();
    let (received, status) = bench
        .meet(async { bench.yes() }, async |mut stream| {
            send(&mut stream, &ask_file()).await;
            accepted(&mut stream).await;
            let upload = post("/Upload", &upload_headers(), &body);
            for part in upload.chunks(20_000) {
                sleep(Duration::from_secs(10)).await;
                send(&mut stream, part).await;
            }
            status(&mut stream).await
        })
        .await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    let path = bench.into.path().join("a.txt");
    assert_eq!(received.unwrap(), Received::Files(vec![path.clone()]));
    assert!(std::fs::read(path).unwrap() == noise);
    assert!(start.elapsed() > Duration::from_secs(180));
}

#[tokio::test(start_paused = true)]
async fn a_cut_connection_leaves_no_file() {
    let bench = Bench::new();
    let upload = post("/Upload", &upload_headers(), &hello());
    for sent in [0, 20, upload.len() - 30] {
        let (received, ()) = bench
            .meet(async { bench.yes() }, async |mut stream| {
                send(&mut stream, &ask_file()).await;
                accepted(&mut stream).await;
                send(&mut stream, &upload[..sent]).await;
                // With no goodbye of TLS.
            })
            .await;
        assert!(
            matches!(received, Err(TransferError::Closed)),
            "{received:?}"
        );
        bench.is_unharmed().await;
    }
}

/// The question is taken back when the sender leaves before the answer.
#[tokio::test(start_paused = true)]
async fn a_sender_that_leaves_is_not_waited_for() {
    let bench = Bench::new();
    let start = tokio::time::Instant::now();
    let (received, ()) = bench
        .meet(pending(), async |mut stream| {
            send(&mut stream, &ask_file()).await;
            sleep(Duration::from_secs(3)).await;
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::Closed)),
        "{received:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(10));
    bench.is_unharmed().await;
}

/// The task that serves is stopped in the middle of an upload.
#[tokio::test(start_paused = true)]
async fn stopping_the_receiver_leaves_no_file() {
    let bench = Bench::new();
    let half = bench.meet(async { bench.yes() }, async |mut stream| {
        send(&mut stream, &ask_file()).await;
        accepted(&mut stream).await;
        let upload = post("/Upload", &upload_headers(), &hello());
        send(&mut stream, &upload[..upload.len() - 30]).await;
        pending::<()>().await;
    });
    assert!(timeout(Duration::from_secs(5), half).await.is_err());
    bench.is_unharmed().await;
}

/// Places are few for one peer, so that it leaves some to the others, and come back.
#[tokio::test(start_paused = true)]
async fn connections_at_once_are_counted() {
    let bench = Bench::new();
    let peer = |number| IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, number));
    let serve = |number| {
        let (here, there) = pipe();
        let receiver = &bench.receiver;
        async move {
            let result = receiver
                .serve(peer(number), here, async |_| Answer::Refuse)
                .await;
            drop(there);
            result
        }
    };
    let mut held = Vec::new();
    for number in 1..=4 {
        for _ in 0..4 {
            let mut one = Box::pin(serve(number));
            assert!(
                timeout(Duration::from_millis(1), &mut one).await.is_err(),
                "peer {number} was not served"
            );
            held.push(one);
            if held.len() == 4 {
                let fifth = timeout(Duration::from_millis(1), serve(1)).await;
                assert!(matches!(fifth, Ok(Err(TransferError::Busy))), "{fifth:?}");
                bench.is_unharmed().await;
            }
        }
    }
    let other = timeout(Duration::from_millis(1), serve(5)).await;
    assert!(matches!(other, Ok(Err(TransferError::Busy))), "{other:?}");
    drop(held);
    bench.is_unharmed().await;
}

/// Each is told what is wrong, and nothing is received.
#[tokio::test(start_paused = true)]
async fn malformed_requests_are_refused() {
    let bench = Bench::new();
    let ask = ask(Offer::Files(vec![file("a.txt", 5)]));
    let length = ask.len();
    let with = |headers: &str, body: &[u8]| {
        [
            format!("POST /Ask HTTP/1.1\r\n{headers}\r\n").as_bytes(),
            body,
        ]
        .concat()
    };
    let chunked = "Transfer-Encoding: chunked\r\n";
    for (what, request) in [
        ("garbage", b"\x00\x01\x02\r\n\r\n".to_vec()),
        ("another path", post("/SharedIdentity", "", b"")),
        ("a path in another case", post("/ask", "", &ask)),
        ("another method", with("", b"").replace_method()),
        ("not a plist", post("/Ask", "", b"hello")),
        ("not a plist to /Discover", post("/Discover", "", b"hello")),
        ("nothing", post("/Ask", "", b"")),
        (
            "a long line",
            with(&format!("A: {}\r\n", "a".repeat(20_000)), b""),
        ),
        ("a head with no end", vec![b'a'; 20_000]),
        ("many headers", with(&"A: b\r\n".repeat(100), b"")),
        (
            "two lengths",
            with(&format!("Content-Length: {length}\r\n").repeat(2), &ask),
        ),
        (
            "a length and chunks",
            with(&format!("Content-Length: {length}\r\n{chunked}"), &ask),
        ),
        ("a signed length", with("Content-Length: +5\r\n", b"hello")),
        ("an empty length", with("Content-Length: \r\n", b"")),
        (
            "a huge length",
            with("Content-Length: 99999999999999999999\r\n", b""),
        ),
        (
            "too long",
            with("Content-Length: 5000000\r\n", &vec![0; 5_000_000]),
        ),
        (
            "another encoding",
            with("Transfer-Encoding: gzip, chunked\r\n", b""),
        ),
        ("a signed chunk", with(chunked, b"-1\r\n")),
        ("an empty size", with(chunked, b"\r\n")),
        ("a huge chunk", with(chunked, b"fffffffffffffffff\r\n")),
        ("a chunk that goes on", with(chunked, b"1\r\nabc\r\n")),
        ("a long size", with(chunked, &[b'0'; 3000])),
        (
            "many trailers",
            with(
                chunked,
                format!("0\r\n{}", "A: b\r\n".repeat(5000)).as_bytes(),
            ),
        ),
    ] {
        let (received, status) = bench
            .meet(async { bench.yes() }, async |stream| {
                let (mut read, mut write) = tokio::io::split(stream);
                // The receiver may stop reading before the end.
                let write = async {
                    let _ = write.write_all(&request).await;
                    let _ = write.flush().await;
                };
                tokio::join!(write, status(&mut read)).1
            })
            .await;
        assert!(
            matches!(
                received,
                Err(TransferError::Protocol(_) | TransferError::Content(Error::Message(_)))
            ),
            "{what}: {received:?}"
        );
        assert_eq!(status, "HTTP/1.1 400 Bad Request", "{what}");
    }
    bench.is_unharmed().await;
}

trait ReplaceMethod {
    fn replace_method(self) -> Vec<u8>;
}

impl ReplaceMethod for Vec<u8> {
    fn replace_method(self) -> Vec<u8> {
        [b"PUT", &self[4..]].concat()
    }
}

/// The user accepted, and what comes is something else.
#[tokio::test(start_paused = true)]
async fn uploads_that_are_not_what_was_accepted_are_refused() {
    let bench = Bench::new();
    let dvzip = "Content-Type: application/x-dvzip\r\n";
    let too_large = archive("a.txt", &vec![0; 3 << 20], Compression::DvZip);
    // Empty deflate blocks: a body that brings nothing and has no end.
    let mut endless = b"\x1f\x8b\x08\0\0\0\0\0\0\x03".to_vec();
    endless.extend([0, 0, 0, 0xff, 0xff].repeat(600_000));
    for (what, request, status_line) in [
        (
            "another file",
            post("/Upload", dvzip, &archive("b.txt", b"", Compression::DvZip)),
            "HTTP/1.1 400 Bad Request",
        ),
        (
            "another transfer",
            post(
                "/Upload",
                &format!("TransferID: B{ID}\r\n{dvzip}"),
                &hello(),
            ),
            "HTTP/1.1 400 Bad Request",
        ),
        (
            "another form",
            post("/Upload", "Content-Type: application/zip\r\n", &hello()),
            "HTTP/1.1 406 Not Acceptable",
        ),
        (
            "no form",
            post("/Upload", "", &hello()),
            "HTTP/1.1 406 Not Acceptable",
        ),
        (
            "too large",
            post("/Upload", dvzip, &too_large),
            "HTTP/1.1 400 Bad Request",
        ),
        (
            "endless",
            post("/Upload", "Content-Type: application/x-cpio\r\n", &endless),
            "HTTP/1.1 400 Bad Request",
        ),
        (
            "an archive with no end",
            post("/Upload", dvzip, &hello()[..60]),
            "HTTP/1.1 400 Bad Request",
        ),
        ("another request", ask_file(), "HTTP/1.1 400 Bad Request"),
    ] {
        let (received, status) = bench
            .meet(async { bench.yes() }, async |mut stream| {
                send(&mut stream, &ask_file()).await;
                accepted(&mut stream).await;
                let (mut read, mut write) = tokio::io::split(stream);
                let write = async {
                    let _ = write.write_all(&request).await;
                    let _ = write.flush().await;
                };
                tokio::join!(write, status(&mut read)).1
            })
            .await;
        assert!(received.is_err(), "{what}: {received:?}");
        assert_eq!(
            matches!(received, Err(TransferError::Content(Error::TooLarge))),
            matches!(what, "too large" | "endless"),
            "{what}: {received:?}"
        );
        assert_eq!(status, status_line, "{what}");
        assert!(is_empty(bench.into.path()), "{what}");
    }
    bench.is_unharmed().await;
}

/// A directory that is not there is this computer's fault, not the sender's.
#[tokio::test(start_paused = true)]
async fn a_failure_here_is_told() {
    let bench = Bench::new();
    let answer = Answer::Accept {
        into: bench.into.path().join("missing"),
        limits: LIMITS,
    };
    let (received, status) = bench
        .meet(async { answer }, async |mut stream| {
            send(&mut stream, &ask_file()).await;
            accepted(&mut stream).await;
            send(&mut stream, &post("/Upload", &upload_headers(), &hello())).await;
            status(&mut stream).await
        })
        .await;
    assert!(
        matches!(received, Err(TransferError::Content(Error::Io(_)))),
        "{received:?}"
    );
    assert_eq!(status, "HTTP/1.1 500 Internal Server Error");
}

fn chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in body.chunks(37) {
        out.extend(format!("{:X};name=value\r\n", part.len()).as_bytes());
        out.extend(part);
        out.extend(b"\r\n");
    }
    out
}

/// As other senders write them: TLS 1.2, /Discover and /Ask on one connection, chunks, a
/// `100 Continue` to wait for, an upload whose end never comes.
#[tokio::test(start_paused = true)]
async fn other_ways_to_send_are_understood() {
    let bench = Bench::new();
    let (here, there) = pipe();
    let discover = DiscoverRequest::default().to_bytes();
    let sender = async {
        let mut stream = raw_sender(there, &rustls::version::TLS12).await;
        send(
            &mut stream,
            &post("/Discover", "Accept: */*\r\n", &discover),
        )
        .await;
        let head = read_until(&mut stream, b"\r\n\r\n").await;
        let length = head.split("Content-Length: ").nth(1).unwrap();
        let mut body = vec![0; length.split("\r\n").next().unwrap().parse().unwrap()];
        stream.read_exact(&mut body).await.unwrap();
        let found = DiscoverResponse::from_bytes(&body).unwrap();
        assert_eq!(found.receiver_computer_name.as_deref(), Some("Desk"));

        let request = [
            b"POST /Ask HTTP/1.1\r\ntransfer-encoding: Chunked\r\n\r\n",
            &chunked(&ask(Offer::Files(vec![file("a.txt", 5)])))[..],
            b"0\r\nTrailer: x\r\n\r\n",
        ]
        .concat();
        send(&mut stream, &request).await;
        accepted(&mut stream).await;

        let headers = upload_headers();
        let head = format!(
            "POST /Upload HTTP/1.1\r\n{headers}Expect: 100-continue\r\n\
             Transfer-Encoding: chunked\r\n\r\n"
        );
        send(&mut stream, head.as_bytes()).await;
        assert_eq!(status(&mut stream).await, "HTTP/1.1 100 Continue");
        send(&mut stream, &chunked(&hello())).await;
        let head = read_until(&mut stream, b"\r\n\r\n").await;
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains("\r\nContent-Length: 0\r\n"), "{head}");
        assert!(head.contains("\r\nConnection: close\r\n"), "{head}");
    };
    let served = bench.receiver.serve(PEER, here, async |request| {
        assert_eq!(request.sender_computer_name, "Someone");
        bench.yes()
    });
    let received = timeout(Duration::from_secs(3600), async {
        tokio::join!(served, sender).0
    });
    let path = bench.into.path().join("a.txt");
    assert_eq!(
        received.await.unwrap().unwrap(),
        Received::Files(vec![path.clone()])
    );
    assert_eq!(std::fs::read(path).unwrap(), b"hello");
}

/// `/Upload` sent before the answer to `/Ask` is only looked at after it.
#[tokio::test(start_paused = true)]
async fn an_upload_sent_early_waits_for_the_user() {
    let bench = Bench::new();
    let into: &Path = bench.into.path();
    let answer = async {
        sleep(Duration::from_secs(5)).await;
        assert!(is_empty(into));
        bench.yes()
    };
    let (received, ()) = bench
        .meet(answer, async |mut stream| {
            let upload = post("/Upload", &upload_headers(), &hello());
            send(&mut stream, &[ask_file(), upload].concat()).await;
            accepted(&mut stream).await;
            assert_eq!(status(&mut stream).await, "HTTP/1.1 200 OK");
        })
        .await;
    let path: PathBuf = into.join("a.txt");
    assert_eq!(received.unwrap(), Received::Files(vec![path]));
}

/// A second `/Discover` on a connection, and one that is left open after the first.
#[tokio::test(start_paused = true)]
async fn discover_is_answered_once() {
    let bench = Bench::new();
    let discover = post("/Discover", "", &DiscoverRequest::default().to_bytes());
    for again in [false, true] {
        let (received, ()) = bench
            .meet(async { bench.yes() }, async |mut stream| {
                send(&mut stream, &discover).await;
                if again {
                    send(&mut stream, &discover).await;
                }
                rest(stream).await;
            })
            .await;
        match again {
            false => assert_eq!(received.unwrap(), Received::Nothing),
            true => assert!(
                matches!(received, Err(TransferError::Protocol(_))),
                "{received:?}"
            ),
        }
    }
}
