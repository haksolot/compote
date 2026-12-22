//! compote's sender and receiver, one against the other over IPv6 and TLS.

mod common;

use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    net::Ipv6Addr,
    path::Path,
    sync::Arc,
    time::UNIX_EPOCH,
};

use common::{PEER, device, file, is_empty, post, raw_sender, send, status};
use compote_airdrop::{
    Answer, AskForm, AskRequest, Compression, DiscoverResponse, Error, Limits, Offer, Received,
    Receiver, Sender, TransferError,
};
use sha2::{Digest, Sha256};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};

fn sha256(path: &Path) -> String {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path).unwrap(), &mut hash).unwrap();
    format!("{:x}", hash.finalize())
}

/// Half of it does not compress, as a film, and half does.
fn write_film(path: &Path, size: usize) {
    let mut out = BufWriter::new(File::create(path).unwrap());
    let mut state = 1u64;
    for block in 0..size / 1000 {
        let mut bytes = [block as u8; 1000];
        if block / 100 % 2 == 0 {
            for byte in &mut bytes {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                *byte = state as u8;
            }
        }
        out.write_all(&bytes).unwrap();
    }
    out.flush().unwrap();
}

struct Listening {
    port: u16,
    asked: mpsc::UnboundedReceiver<AskRequest>,
    ended: mpsc::UnboundedReceiver<Result<Received, TransferError>>,
    task: JoinHandle<()>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A receiver on loopback whose user takes everything into `into`, but `no.txt`, and has little
/// room for `large.bin`.
async fn listen(into: &Path) -> Listening {
    let listener = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let receiver = Arc::new(Receiver::new(device("Desk")).unwrap());
    let (tell_asked, asked) = mpsc::unbounded_channel();
    let (tell_ended, ended) = mpsc::unbounded_channel();
    let into = into.to_owned();
    let task = tokio::spawn(async move {
        loop {
            let (stream, peer) = listener.accept().await.unwrap();
            let (receiver, into) = (receiver.clone(), into.clone());
            let (tell_asked, tell_ended) = (tell_asked.clone(), tell_ended.clone());
            tokio::spawn(async move {
                let ask = async |request: AskRequest| {
                    let is_for = |name| matches!(&request.offer, Offer::Files(files) if files[0].name == name);
                    if is_for("no.txt") {
                        return Answer::Refuse;
                    }
                    let is_large = is_for("large.bin");
                    tell_asked.send(request).unwrap();
                    Answer::Accept {
                        into,
                        limits: Limits {
                            bytes: if is_large { 100_000 } else { 60_000_000 },
                            entries: 10,
                        },
                    }
                };
                let _ = tell_ended.send(receiver.serve(peer.ip(), stream, ask).await);
            });
        }
    });
    Listening {
        port,
        asked,
        ended,
        task,
    }
}

async fn connect(port: u16) -> TcpStream {
    TcpStream::connect((PEER, port)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_a_file_of_50_mb_and_a_link() {
    let from = tempfile::tempdir().unwrap();
    let into = tempfile::tempdir().unwrap();
    let film = from.path().join("film.mov");
    write_film(&film, 50_000_000);
    let mut listening = listen(into.path()).await;
    let sender = Sender::new(device("Laptop")).unwrap();

    let found = sender.discover(connect(listening.port).await).await;
    assert_eq!(
        found.unwrap(),
        DiscoverResponse {
            status_code: Some(100),
            receiver_computer_name: Some("Desk".into()),
            receiver_model_name: Some("Example1,1".into()),
            receiver_media_capabilities: Some(br#"{"Version":1}"#.to_vec()),
            receiver_record: None,
        }
    );
    assert!(matches!(
        listening.ended.recv().await.unwrap(),
        Ok(Received::Nothing)
    ));

    let source = film.clone();
    sender
        .send_files(
            connect(listening.port).await,
            vec![file("film.mov", 50_000_000)],
            Compression::DvZip,
            move |archive| archive.file("./film.mov", 50_000_000, UNIX_EPOCH, File::open(source)?),
        )
        .await
        .unwrap();
    let asked = listening.asked.recv().await.unwrap();
    assert_eq!(asked.sender_computer_name, "Laptop");
    assert_eq!(asked.sender_id, "0123456789ab");
    assert_eq!(
        asked.offer,
        Offer::Files(vec![file("film.mov", 50_000_000)])
    );
    let AskForm::Current { transfer_id } = asked.form else {
        panic!("the older form was sent");
    };
    assert_eq!(transfer_id.len(), 36);
    assert_eq!(transfer_id, transfer_id.to_uppercase());
    let Ok(Received::Files(paths)) = listening.ended.recv().await.unwrap() else {
        panic!("no file was received");
    };
    assert_eq!(paths, [into.path().join("film.mov")]);
    assert_eq!(sha256(&paths[0]), sha256(&film));
    assert_eq!(std::fs::read_dir(into.path()).unwrap().count(), 1);

    let link = "https://example.com/a?b=c&d=%C3%A9#e";
    sender
        .send_links(connect(listening.port).await, vec![link.into()])
        .await
        .unwrap();
    let Ok(Received::Links(links)) = listening.ended.recv().await.unwrap() else {
        panic!("no link was received");
    };
    assert_eq!(links.len(), 1);
    assert_eq!(Sha256::digest(&links[0]), Sha256::digest(link));
}

/// On sockets, where what was sent can be lost when the other side closes: a refusal, an
/// upload refused while it is coming, and a sender that dies. The receiver serves on.
#[tokio::test(flavor = "multi_thread")]
async fn failures_are_told_on_sockets() {
    let into = tempfile::tempdir().unwrap();
    let mut listening = listen(into.path()).await;
    let sender = Sender::new(device("Laptop")).unwrap();
    let hello = |name: &'static str| {
        let sender = &sender;
        let port = listening.port;
        async move {
            let files = vec![file(name, 5)];
            sender
                .send_files(
                    connect(port).await,
                    files,
                    Compression::DvZip,
                    move |archive| archive.file(&format!("./{name}"), 5, UNIX_EPOCH, &b"hello"[..]),
                )
                .await
        }
    };

    let sent = hello("no.txt").await;
    assert!(matches!(sent, Err(TransferError::Refused)), "{sent:?}");
    let received = listening.ended.recv().await.unwrap();
    assert!(
        matches!(received, Err(TransferError::Refused)),
        "{received:?}"
    );

    let size = 5_000_000;
    let sent = sender
        .send_files(
            connect(listening.port).await,
            vec![file("large.bin", size)],
            Compression::DvZip,
            move |archive| {
                let mut state = 1u64;
                let noise: Vec<u8> = std::iter::repeat_with(|| {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    (state >> 32) as u8
                })
                .take(size as usize)
                .collect();
                archive.file("./large.bin", size, UNIX_EPOCH, &noise[..])
            },
        )
        .await;
    assert!(
        matches!(
            sent,
            Err(TransferError::Status {
                path: "/Upload",
                code: 400
            })
        ),
        "{sent:?}"
    );
    let received = listening.ended.recv().await.unwrap();
    assert!(
        matches!(received, Err(TransferError::Content(Error::TooLarge))),
        "{received:?}"
    );

    // The sender is stopped once a part of the file is on its way.
    let (is_half, half) = std::sync::mpsc::channel::<()>();
    let (tell_half, mut at_half) = mpsc::unbounded_channel();
    let send = sender.send_files(
        connect(listening.port).await,
        vec![file("cut.bin", 2_000_000)],
        Compression::DvZip,
        move |archive| {
            let first = std::io::repeat(1).take(1_000_000);
            let rest = std::iter::once_with(move || {
                tell_half.send(()).unwrap();
                let _ = half.recv();
            });
            archive.file("./cut.bin", 2_000_000, UNIX_EPOCH, first.chain(Then(rest)))
        },
    );
    tokio::select! {
        sent = send => panic!("{sent:?}"),
        _ = at_half.recv() => {}
    }
    drop(is_half);
    let received = listening.ended.recv().await.unwrap();
    assert!(
        matches!(received, Err(TransferError::Closed)),
        "{received:?}"
    );
    assert!(is_empty(into.path()));

    hello("a.txt").await.unwrap();
    assert!(matches!(
        listening.ended.recv().await.unwrap(),
        Ok(Received::Files(_))
    ));
    assert_eq!(std::fs::read(into.path().join("a.txt")).unwrap(), b"hello");
}

/// A sender that only listens once it has said everything still learns what was wrong: the
/// receiver does not close on bytes that are coming.
#[tokio::test(flavor = "multi_thread")]
async fn an_error_reaches_a_sender_that_is_still_talking() {
    let into = tempfile::tempdir().unwrap();
    let mut listening = listen(into.path()).await;
    let mut stream = raw_sender(connect(listening.port).await, &rustls::version::TLS13).await;
    send(&mut stream, &post("/Ask", "", &vec![0; 20_000_000])).await;
    assert_eq!(status(&mut stream).await, "HTTP/1.1 400 Bad Request");
    drop(stream);
    let received = listening.ended.recv().await.unwrap();
    assert!(
        matches!(received, Err(TransferError::Protocol(_))),
        "{received:?}"
    );
}

/// Reads nothing, once this was done.
struct Then<I>(I);

impl<I: Iterator<Item = ()>> Read for Then<I> {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        self.0.next();
        Ok(0)
    }
}

/// The other compression, a folder, and an empty file.
#[tokio::test]
async fn sends_a_folder_in_gzip() {
    let into = tempfile::tempdir().unwrap();
    let mut listening = listen(into.path()).await;
    let mut trip = file("Trip", 5);
    trip.is_directory = true;
    Sender::new(device("Laptop"))
        .unwrap()
        .send_files(
            connect(listening.port).await,
            vec![trip],
            Compression::Gzip,
            |archive| {
                archive.directory("./Trip", UNIX_EPOCH)?;
                archive.file("./Trip/empty", 0, UNIX_EPOCH, &b""[..])?;
                archive.file("./Trip/note.txt", 5, UNIX_EPOCH, &b"hello"[..])
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        listening.ended.recv().await.unwrap(),
        Ok(Received::Files(_))
    ));
    let trip = into.path().join("Trip");
    assert_eq!(std::fs::read(trip.join("note.txt")).unwrap(), b"hello");
    assert_eq!(std::fs::read(trip.join("empty")).unwrap(), b"");
}

/// A file that grew since it was offered: the sender says so, the receiver keeps nothing.
#[tokio::test]
async fn sends_nothing_whole_when_the_source_fails() {
    let into = tempfile::tempdir().unwrap();
    let mut listening = listen(into.path()).await;
    let result = Sender::new(device("Laptop"))
        .unwrap()
        .send_files(
            connect(listening.port).await,
            vec![file("a.txt", 5)],
            Compression::DvZip,
            |archive| archive.file("./a.txt", 5, UNIX_EPOCH, std::io::repeat(0).take(6)),
        )
        .await;
    assert!(
        matches!(&result, Err(TransferError::Content(_))),
        "{result:?}"
    );
    let received = listening.ended.recv().await.unwrap();
    assert!(received.is_err(), "{received:?}");
    assert!(is_empty(into.path()));
}
