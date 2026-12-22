//! What a sender does with receivers that are not compote, most of them hostile.

mod common;

use std::{
    io::{Read, repeat},
    time::{Duration, UNIX_EPOCH},
};

use common::*;
use compote_airdrop::{
    AskForm, AskRequest, AskResponse, Compression, DiscoverRequest, DiscoverResponse, Error, Offer,
    Sender, TransferError, Upload,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    time::{Instant, timeout},
};
use tokio_rustls::server::TlsStream;

type Stream = TlsStream<DuplexStream>;

fn sender() -> Sender {
    Sender::new(device("Laptop")).unwrap()
}

fn ok(body: &[u8]) -> Vec<u8> {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

/// The first line of a request, its headers and its body.
async fn request(stream: &mut Stream) -> (String, String, Vec<u8>) {
    let head = read_until(stream, b"\r\n\r\n").await;
    let (line, headers) = head.split_once("\r\n").unwrap();
    let mut body = Vec::new();
    if let Some(length) = headers.split("Content-Length: ").nth(1) {
        body = vec![0; length.split("\r\n").next().unwrap().parse().unwrap()];
        stream.read_exact(&mut body).await.unwrap();
    } else {
        assert!(headers.contains("Transfer-Encoding: chunked\r\n"));
        loop {
            let size = read_until(stream, b"\r\n").await;
            let size = usize::from_str_radix(size.trim_end(), 16).unwrap();
            let mut chunk = vec![0; size + 2];
            stream.read_exact(&mut chunk).await.unwrap();
            assert!(chunk.ends_with(b"\r\n"));
            if size == 0 {
                break;
            }
            body.extend(&chunk[..size]);
        }
    }
    (line.to_owned(), headers.to_owned(), body)
}

/// An hour of the paused clock is for ever.
async fn meet<T, U>(
    sent: impl AsyncFnOnce(DuplexStream) -> T,
    receiver: impl AsyncFnOnce(Stream) -> U,
) -> (T, U) {
    let (here, there) = pipe();
    let both = async {
        tokio::join!(sent(here), async {
            receiver(raw_receiver(there).await).await
        })
    };
    timeout(Duration::from_secs(3600), both)
        .await
        .expect("the sender waits for ever")
}

/// Sends `./a.txt`, of `size` zeros that are not worth compressing.
async fn send_file(stream: DuplexStream, size: u64) -> Result<(), TransferError> {
    sender()
        .send_files(
            stream,
            vec![file("a.txt", size)],
            Compression::DvZip,
            move |archive| {
                let mut state = 1u64;
                let noise = std::iter::repeat_with(move || {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    (state >> 32) as u8
                });
                let noise: Vec<u8> = noise.take(size as usize).collect();
                archive.file("./a.txt", size, UNIX_EPOCH, &noise[..])
            },
        )
        .await
}

/// All that is asked of a receiver, and how.
#[tokio::test(start_paused = true)]
async fn requests_only_the_three_paths() {
    let (found, seen) = meet(
        async |stream| sender().discover(stream).await,
        async |mut stream| {
            let seen = request(&mut stream).await;
            let answer = DiscoverResponse {
                receiver_computer_name: Some("Phone".into()),
                ..Default::default()
            };
            send(&mut stream, &ok(&answer.to_bytes())).await;
            assert_eq!(stream.read_to_end(&mut Vec::new()).await.unwrap(), 0);
            seen
        },
    )
    .await;
    assert_eq!(found.unwrap().receiver_computer_name.unwrap(), "Phone");
    assert_eq!(seen.0, "POST /Discover HTTP/1.1");
    let asked = DiscoverRequest::from_bytes(&seen.2).unwrap();
    assert_eq!(asked.sender_computer_name.unwrap(), "Laptop");

    let (sent, (ask, upload)) = meet(
        async |stream| send_file(stream, 5).await,
        async |mut stream| {
            let ask = request(&mut stream).await;
            send(&mut stream, &ok(&AskResponse::default().to_bytes())).await;
            let upload = request(&mut stream).await;
            send(&mut stream, &ok(b"")).await;
            assert_eq!(stream.read_to_end(&mut Vec::new()).await.unwrap(), 0);
            (ask, upload)
        },
    )
    .await;
    sent.unwrap();
    assert_eq!(ask.0, "POST /Ask HTTP/1.1");
    let asked = AskRequest::from_bytes(&ask.2).unwrap();
    let AskForm::Current { transfer_id } = asked.form else {
        panic!("the older form was sent");
    };
    assert_eq!(upload.0, "POST /Upload HTTP/1.1");
    assert_eq!(
        upload.1,
        format!(
            "User-Agent: AirDrop/1.0\r\nConnection: keep-alive\r\nTransferID: {transfer_id}\r\n\
             TotalBytes: 0\r\nContent-Type: application/x-dvzip\r\n\
             Transfer-Encoding: chunked\r\n\r\n"
        )
    );
    let into = tempfile::tempdir().unwrap();
    let files = [file("a.txt", 5)];
    let mut unpacked = Upload::new(into.path(), &files, Compression::DvZip, LIMITS).unwrap();
    assert!(unpacked.write(&upload.2).unwrap());

    let link = "https://example.com/";
    let (sent, ask) = meet(
        async |stream| sender().send_links(stream, vec![link.into()]).await,
        async |mut stream| {
            let ask = request(&mut stream).await;
            send(&mut stream, &ok(b"")).await;
            // And nothing after it.
            assert_eq!(stream.read_to_end(&mut Vec::new()).await.unwrap(), 0);
            ask
        },
    )
    .await;
    sent.unwrap();
    assert_eq!(ask.0, "POST /Ask HTTP/1.1");
    let asked = AskRequest::from_bytes(&ask.2).unwrap();
    assert_eq!(asked.offer, Offer::Links(vec![link.into()]));
}

#[tokio::test(start_paused = true)]
async fn a_refusal_ends_it() {
    for answer in [
        &b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"[..],
        b"HTTP/1.1 401 Unauthorized\r\n\r\n",
    ] {
        let (sent, ()) = meet(
            async |stream| send_file(stream, 5).await,
            async |mut stream| {
                request(&mut stream).await;
                send(&mut stream, answer).await;
                let more = stream.read_to_end(&mut Vec::new()).await;
                assert!(!matches!(more, Ok(1..)), "files were sent");
            },
        )
        .await;
        assert!(matches!(sent, Err(TransferError::Refused)), "{sent:?}");
    }
    let (sent, ()) = meet(
        async |stream| send_file(stream, 5).await,
        async |mut stream| {
            request(&mut stream).await;
            send(&mut stream, b"HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n").await;
        },
    )
    .await;
    assert!(
        matches!(
            sent,
            Err(TransferError::Status {
                path: "/Ask",
                code: 500
            })
        ),
        "{sent:?}"
    );
}

/// Some receivers say nothing when their user refuses, or hang up.
#[tokio::test(start_paused = true)]
async fn no_answer_ends_it() {
    let start = Instant::now();
    let (sent, ()) = meet(
        async |stream| send_file(stream, 5).await,
        async |mut stream| {
            request(&mut stream).await;
            let more = stream.read_to_end(&mut Vec::new()).await;
            assert!(!matches!(more, Ok(1..)), "files were sent");
        },
    )
    .await;
    assert!(matches!(sent, Err(TransferError::NoAnswer)), "{sent:?}");
    let waited = start.elapsed().as_secs();
    assert!((45..90).contains(&waited), "{waited} s");

    let (sent, ()) = meet(
        async |stream| send_file(stream, 5).await,
        async |mut stream| {
            request(&mut stream).await;
        },
    )
    .await;
    assert!(matches!(sent, Err(TransferError::Closed)), "{sent:?}");
}

#[tokio::test(start_paused = true)]
async fn a_receiver_that_stops_is_not_waited_for() {
    // Before TLS.
    let (here, there) = pipe();
    let found = timeout(Duration::from_secs(3600), sender().discover(here)).await;
    assert!(
        matches!(found, Ok(Err(TransferError::Stalled))),
        "{found:?}"
    );
    drop(there);

    // An answer that does not come, or by drips.
    for drips in [false, true] {
        let (found, ()) = meet(
            async |stream| sender().discover(stream).await,
            async |mut stream| {
                request(&mut stream).await;
                if drips {
                    loop {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        if stream.write_all(b"H").await.is_err() || stream.flush().await.is_err() {
                            return;
                        }
                    }
                }
                let _ = stream.read_to_end(&mut Vec::new()).await;
            },
        )
        .await;
        assert!(
            matches!(
                found,
                Err(TransferError::Stalled | TransferError::Protocol(_))
            ),
            "{found:?}"
        );
    }

    // In the middle of the files, more than fit in what the pipe holds.
    let start = Instant::now();
    let (sent, _stream) = meet(
        async |stream| send_file(stream, 150_000).await,
        async |mut stream| {
            request(&mut stream).await;
            send(&mut stream, &ok(b"")).await;
            stream.read_u8().await.unwrap();
            stream
        },
    )
    .await;
    assert!(matches!(sent, Err(TransferError::Stalled)), "{sent:?}");
    assert!(start.elapsed() < Duration::from_secs(120));

    // After them.
    let (sent, _stream) = meet(
        async |stream| send_file(stream, 5).await,
        async |mut stream| {
            request(&mut stream).await;
            send(&mut stream, &ok(b"")).await;
            request(&mut stream).await;
            stream
        },
    )
    .await;
    assert!(matches!(sent, Err(TransferError::Stalled)), "{sent:?}");
}

#[tokio::test(start_paused = true)]
async fn a_cut_connection_ends_it() {
    let (sent, ()) = meet(
        async |stream| send_file(stream, 1_000_000).await,
        async |mut stream| {
            request(&mut stream).await;
            send(&mut stream, &ok(b"")).await;
            let mut some = vec![0; 100_000];
            stream.read_exact(&mut some).await.unwrap();
        },
    )
    .await;
    assert!(matches!(sent, Err(TransferError::Closed)), "{sent:?}");
}

/// A receiver may answer before the end of the files, but not that it has them.
#[tokio::test(start_paused = true)]
async fn an_early_answer_is_understood() {
    for (answer, is_status) in [
        (&b"HTTP/1.1 507 Full\r\nContent-Length: 0\r\n\r\n"[..], true),
        (&b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"[..], false),
    ] {
        for hangs_up in [false, true] {
            let (sent, _stream) = meet(
                async |stream| send_file(stream, 1_000_000).await,
                async |mut stream| {
                    request(&mut stream).await;
                    send(&mut stream, &ok(b"")).await;
                    let mut some = vec![0; 100_000];
                    stream.read_exact(&mut some).await.unwrap();
                    send(&mut stream, answer).await;
                    (!hangs_up).then_some(stream)
                },
            )
            .await;
            match sent {
                Err(TransferError::Status {
                    path: "/Upload",
                    code: 507,
                }) => assert!(is_status),
                Err(TransferError::Protocol(_)) => assert!(!is_status),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn hostile_answers_are_refused() {
    let long = [
        b"HTTP/1.1 200 OK\r\nContent-Length: 5000000\r\n\r\n",
        &vec![0; 5_000_000][..],
    ]
    .concat();
    let endless = [b"HTTP/1.1 200 OK\r\n\r\n", &vec![0; 5_000_000][..]].concat();
    for (what, answer) in [
        ("garbage", &b"hello\r\n\r\n"[..]),
        ("a head with no end", &[b'a'; 20_000]),
        ("too long", &long),
        ("no length", &endless),
        ("not a plist", &ok(b"hello")),
        ("nothing", &ok(b"")),
        (
            "two lengths",
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
        ),
        (
            "go on, for ever",
            &b"HTTP/1.1 100 Continue\r\n\r\n".repeat(200_000),
        ),
    ] {
        let (found, ()) = meet(
            async |stream| sender().discover(stream).await,
            async |mut stream| {
                request(&mut stream).await;
                let _ = stream.write_all(answer).await;
                let _ = stream.flush().await;
                let _ = stream.read_to_end(&mut Vec::new()).await;
            },
        )
        .await;
        assert!(
            matches!(
                found,
                Err(TransferError::Protocol(_) | TransferError::Content(Error::Message(_)))
            ),
            "{what}: {found:?}"
        );
    }
}

/// A receiver open to its contacts only.
#[tokio::test(start_paused = true)]
async fn a_receiver_that_hides_has_no_name() {
    let (found, ()) = meet(
        async |stream| sender().discover(stream).await,
        async |mut stream| {
            request(&mut stream).await;
            send(&mut stream, b"HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n").await;
        },
    )
    .await;
    let found = found.unwrap();
    assert_eq!(found.status_code, Some(401));
    assert_eq!(found.receiver_computer_name, None);
}

/// Nothing is said to the other device.
#[tokio::test(start_paused = true)]
async fn what_can_not_be_sent_is_not_offered() {
    for (files, links) in [
        (Some(vec![file("../a.txt", 5)]), None),
        (Some(Vec::new()), None),
        (None, Some(Vec::new())),
    ] {
        let (here, mut there) = pipe();
        let sent = match (files, links) {
            (Some(files), _) => {
                sender()
                    .send_files(here, files, Compression::Gzip, |archive| {
                        archive.file("./a.txt", 5, UNIX_EPOCH, repeat(0).take(5))
                    })
                    .await
            }
            (_, links) => sender().send_links(here, links.unwrap()).await,
        };
        assert!(matches!(sent, Err(TransferError::Content(_))), "{sent:?}");
        assert_eq!(there.read_to_end(&mut Vec::new()).await.unwrap(), 0);
    }
}
